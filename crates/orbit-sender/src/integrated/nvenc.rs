//! Encodeur NVENC de libavcodec (`h264_nvenc` / `hevc_nvenc`) alimenté en textures D3D11 NV12
//! de **notre** device : l'image ne quitte jamais le GPU.
//!
//! Mêmes réglages que le moteur ffmpeg (`ffmpeg.rs`) pour produire un flux identique côté
//! portable, avec deux possibilités en plus :
//! - forcer une IDR sur une image donnée (`pict_type = I` avec `forced-idr=1`, voir
//!   `nvenc.c`, `nvenc_send_frame`) ;
//! - changer le débit à chaud (`bit_rate` relu à chaque image par `reconfig_encoder` si le GPU
//!   annonce `NV_ENC_CAPS_SUPPORT_DYN_BITRATE_CHANGE`). Attention : FFmpeg force alors une IDR.
//!
//! Références : `libavcodec/nvenc.c`, `libavutil/hwcontext_d3d11va.h`,
//! `doc/examples/vaapi_encode.c` (schéma hw_frames_ctx + av_hwframe_get_buffer).

use std::ffi::{CStr, CString, c_int, c_void};
use std::ptr;

use anyhow::{Context, anyhow};
use ffmpeg_sys_next as ff;
use windows::Win32::Graphics::Direct3D11::{D3D11_BIND_RENDER_TARGET, ID3D11Texture2D};
use windows::core::Interface;

use super::capture::Gpu;

/// `AVD3D11VADeviceContext` de `libavutil/hwcontext_d3d11va.h` (non généré par
/// `ffmpeg-sys-next`, voir la même redéclaration dans le player, `src/video/avcodec_decoder.rs`).
#[repr(C)]
struct AVD3D11VADeviceContext {
    device: *mut c_void,
    device_context: *mut c_void,
    video_device: *mut c_void,
    video_context: *mut c_void,
    lock: Option<unsafe extern "C" fn(*mut c_void)>,
    unlock: Option<unsafe extern "C" fn(*mut c_void)>,
    lock_ctx: *mut c_void,
    bind_flags: u32,
    misc_flags: u32,
}

/// `AVD3D11VAFramesContext` du même en-tête.
#[repr(C)]
struct AVD3D11VAFramesContext {
    texture: *mut c_void,
    bind_flags: u32,
    misc_flags: u32,
    texture_infos: *mut c_void,
}

/// Réglages de l'encodeur.
#[derive(Debug, Clone)]
pub struct EncoderParams {
    pub hevc: bool,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub bitrate_bps: u64,
    /// Longueur du GOP en images (durée d'une vague en rafraîchissement intra).
    pub gop: u32,
    pub intra_refresh: bool,
}

/// Paquet compressé sorti de l'encodeur (une image, Annex B).
pub struct EncodedPacket {
    pub data: Vec<u8>,
    pub keyframe: bool,
}

/// Surface NV12 du pool de l'encodeur, à remplir avant [`NvencEncoder::encode`].
pub struct Surface {
    frame: *mut ff::AVFrame,
}

impl Surface {
    /// Texture et tranche à remplir (la texture est empruntée, sans changer son compteur).
    pub fn texture(&self) -> anyhow::Result<(ID3D11Texture2D, u32)> {
        // SAFETY: `frame` vient d'av_hwframe_get_buffer sur un pool D3D11 : data[0] est un
        // ID3D11Texture2D* valide tant que l'image vit, data[1] l'index de tranche.
        unsafe {
            let brut = (*self.frame).data[0].cast::<c_void>();
            let index = (*self.frame).data[1] as usize;
            let t = ID3D11Texture2D::from_raw_borrowed(&brut)
                .ok_or_else(|| anyhow!("surface sans texture"))?
                .clone();
            Ok((t, u32::try_from(index).unwrap_or(0)))
        }
    }
}

impl Drop for Surface {
    fn drop(&mut self) {
        // SAFETY: image allouée par av_frame_alloc, libérée une seule fois.
        unsafe { ff::av_frame_free(&raw mut self.frame) };
    }
}

pub struct NvencEncoder {
    codec: *mut ff::AVCodecContext,
    frames: *mut ff::AVBufferRef,
    packet: *mut ff::AVPacket,
    pts: i64,
    /// Le pool est-il un tableau de textures (tranches) ou des textures séparées ?
    array_pool: bool,
    name: &'static str,
}

impl NvencEncoder {
    pub fn new(gpu: &Gpu, p: &EncoderParams) -> anyhow::Result<Self> {
        let name: &'static str = if p.hevc { "hevc_nvenc" } else { "h264_nvenc" };
        let mut enc = NvencEncoder {
            codec: ptr::null_mut(),
            frames: ptr::null_mut(),
            packet: ptr::null_mut(),
            pts: 0,
            array_pool: false,
            name,
        };
        let device = creer_device_ffmpeg(gpu)?;
        // `device` est relâché en fin de fonction : le contexte d'images en garde sa référence.
        let r = enc.ouvrir(device, p);
        // SAFETY: référence obtenue de creer_device_ffmpeg, relâchée une fois.
        unsafe {
            let mut d = device;
            ff::av_buffer_unref(&raw mut d);
        }
        r?;
        Ok(enc)
    }

    fn ouvrir(&mut self, device: *mut ff::AVBufferRef, p: &EncoderParams) -> anyhow::Result<()> {
        let nom = CString::new(self.name)?;
        // SAFETY: chaîne C valide pendant l'appel.
        let codec = unsafe { ff::avcodec_find_encoder_by_name(nom.as_ptr()) };
        if codec.is_null() {
            return Err(anyhow!("encodeur {} absent de ce build FFmpeg", self.name));
        }
        let largeur = c_int::try_from(p.width)?;
        let hauteur = c_int::try_from(p.height)?;

        // Pool de surfaces NV12 sur notre device, utilisables comme cible du processeur vidéo.
        // SAFETY: `device` est un contexte D3D11VA initialisé.
        self.frames = unsafe { ff::av_hwframe_ctx_alloc(device) };
        if self.frames.is_null() {
            return Err(anyhow!("av_hwframe_ctx_alloc"));
        }
        // SAFETY: `frames` est un AVHWFramesContext D3D11VA tout juste alloué, non initialisé :
        // on renseigne ses champs avant av_hwframe_ctx_init, comme le demande l'en-tête.
        unsafe {
            let fc = (*self.frames).data.cast::<ff::AVHWFramesContext>();
            (*fc).format = ff::AVPixelFormat::AV_PIX_FMT_D3D11;
            (*fc).sw_format = ff::AVPixelFormat::AV_PIX_FMT_NV12;
            (*fc).width = largeur;
            (*fc).height = hauteur;
            // 0 : textures séparées créées à la demande et recyclées par le pool (NVENC en
            // garde quelques-unes pendant l'encodage).
            (*fc).initial_pool_size = 0;
            let hw = (*fc).hwctx.cast::<AVD3D11VAFramesContext>();
            (*hw).bind_flags = D3D11_BIND_RENDER_TARGET.0 as u32;
        }
        // SAFETY: contexte renseigné ci-dessus.
        verifier(unsafe { ff::av_hwframe_ctx_init(self.frames) }, "av_hwframe_ctx_init")?;
        // SAFETY: pool initialisé ; `texture` est non nul seulement pour un pool en tableau.
        self.array_pool = unsafe {
            let fc = (*self.frames).data.cast::<ff::AVHWFramesContext>();
            !(*(*fc).hwctx.cast::<AVD3D11VAFramesContext>()).texture.is_null()
        };

        // SAFETY: `codec` est un encodeur valide.
        self.codec = unsafe { ff::avcodec_alloc_context3(codec) };
        if self.codec.is_null() {
            return Err(anyhow!("avcodec_alloc_context3"));
        }
        let bufsize_bits = Self::bufsize_bits(p.bitrate_bps, p.fps);
        // SAFETY: contexte alloué, pas encore ouvert : tous ses champs sont modifiables.
        unsafe {
            let c = self.codec;
            (*c).width = largeur;
            (*c).height = hauteur;
            (*c).pix_fmt = ff::AVPixelFormat::AV_PIX_FMT_D3D11;
            (*c).time_base = ff::AVRational { num: 1, den: p.fps as c_int };
            (*c).framerate = ff::AVRational { num: p.fps as c_int, den: 1 };
            (*c).bit_rate = p.bitrate_bps as i64;
            (*c).rc_max_rate = p.bitrate_bps as i64;
            (*c).rc_buffer_size = bufsize_bits;
            (*c).gop_size = p.gop as c_int;
            (*c).max_b_frames = 0;
            (*c).color_primaries = ff::AVColorPrimaries::AVCOL_PRI_BT709;
            (*c).color_trc = ff::AVColorTransferCharacteristic::AVCOL_TRC_BT709;
            (*c).colorspace = ff::AVColorSpace::AVCOL_SPC_BT709;
            (*c).color_range = ff::AVColorRange::AVCOL_RANGE_MPEG;
            (*c).hw_frames_ctx = ff::av_buffer_ref(self.frames);
            if (*c).hw_frames_ctx.is_null() {
                return Err(anyhow!("av_buffer_ref(hw_frames_ctx)"));
            }
        }

        // Options privées : identiques au moteur ffmpeg (ffmpeg.rs).
        let mut options = Dictionnaire::default();
        for (k, v) in [
            ("preset", "p1"),
            ("tune", "ull"),
            ("zerolatency", "1"),
            ("delay", "0"),
            ("rc", "cbr"),
            ("forced-idr", "1"),
            ("aud", "1"),
        ] {
            options.set(k, v)?;
        }
        if p.intra_refresh {
            options.set("intra-refresh", "1")?;
        }
        // SAFETY: contexte renseigné, encodeur valide, dictionnaire possédé.
        let code = unsafe { ff::avcodec_open2(self.codec, codec, options.pointeur_mut()) };
        verifier(code, &format!("ouverture de {}", self.name))?;
        for k in options.cles_restantes() {
            log::warn!("{} : option ignorée « {k} »", self.name);
        }

        // SAFETY: allocation simple, vérifiée.
        self.packet = unsafe { ff::av_packet_alloc() };
        if self.packet.is_null() {
            return Err(anyhow!("av_packet_alloc"));
        }
        log::info!(
            "{} : {}x{} {} i/s, {:.1} Mbit/s CBR, GOP {} images{}",
            self.name,
            p.width,
            p.height,
            p.fps,
            p.bitrate_bps as f64 / 1e6,
            p.gop,
            if p.intra_refresh { " (rafraîchissement intra)" } else { "" }
        );
        Ok(())
    }

    /// Tampon de débit de 2 images, comme le moteur ffmpeg.
    fn bufsize_bits(bitrate_bps: u64, fps: u32) -> c_int {
        let b = (bitrate_bps.saturating_mul(2) / u64::from(fps.max(1))).max(1);
        c_int::try_from(b).unwrap_or(c_int::MAX)
    }

    pub fn array_pool(&self) -> bool {
        self.array_pool
    }

    /// Prend une surface libre du pool.
    pub fn surface(&mut self) -> anyhow::Result<Surface> {
        // SAFETY: allocation simple, vérifiée.
        let frame = unsafe { ff::av_frame_alloc() };
        if frame.is_null() {
            return Err(anyhow!("av_frame_alloc"));
        }
        let s = Surface { frame };
        // SAFETY: `frames` est un pool initialisé ; `frame` est vide.
        verifier(unsafe { ff::av_hwframe_get_buffer(self.frames, s.frame, 0) }, "surface NV12")?;
        Ok(s)
    }

    /// Change le débit cible (pris en compte à l'image suivante ; FFmpeg force une IDR).
    pub fn set_bitrate(&mut self, bitrate_bps: u64, fps: u32) {
        // SAFETY: contexte ouvert ; nvenc relit ces champs à chaque image (reconfig_encoder),
        // depuis ce même thread.
        unsafe {
            (*self.codec).bit_rate = bitrate_bps as i64;
            (*self.codec).rc_max_rate = bitrate_bps as i64;
            (*self.codec).rc_buffer_size = Self::bufsize_bits(bitrate_bps, fps);
        }
    }

    /// Encode une surface remplie ; les paquets produits sont ajoutés à `out`.
    pub fn encode(
        &mut self,
        surface: Surface,
        force_idr: bool,
        out: &mut Vec<EncodedPacket>,
    ) -> anyhow::Result<()> {
        // SAFETY: `surface.frame` est une image D3D11 du pool de ce contexte.
        unsafe {
            (*surface.frame).pts = self.pts;
            (*surface.frame).pict_type = if force_idr {
                ff::AVPictureType::AV_PICTURE_TYPE_I
            } else {
                ff::AVPictureType::AV_PICTURE_TYPE_NONE
            };
        }
        self.pts += 1;
        // SAFETY: contexte ouvert ; l'encodeur prend sa propre référence sur l'image.
        let code = unsafe { ff::avcodec_send_frame(self.codec, surface.frame) };
        drop(surface);
        verifier(code, "avcodec_send_frame")?;
        loop {
            // SAFETY: contexte ouvert, paquet alloué.
            let code = unsafe { ff::avcodec_receive_packet(self.codec, self.packet) };
            if code == ff::AVERROR(ff::EAGAIN) || code == ff::AVERROR_EOF {
                return Ok(());
            }
            verifier(code, "avcodec_receive_packet")?;
            // SAFETY: paquet rempli par l'encodeur : `data` contient `size` octets.
            unsafe {
                let p = &*self.packet;
                let data = std::slice::from_raw_parts(p.data, p.size.max(0) as usize).to_vec();
                out.push(EncodedPacket { data, keyframe: p.flags & ff::AV_PKT_FLAG_KEY != 0 });
                ff::av_packet_unref(self.packet);
            }
        }
    }
}

impl Drop for NvencEncoder {
    fn drop(&mut self) {
        // SAFETY: chaque pointeur est nul ou alloué par la fonction FFmpeg correspondante ;
        // les fonctions de libération acceptent un pointeur nul.
        unsafe {
            ff::av_packet_free(&raw mut self.packet);
            ff::avcodec_free_context(&raw mut self.codec);
            ff::av_buffer_unref(&raw mut self.frames);
        }
    }
}

/// Contexte matériel D3D11VA de FFmpeg construit **sur notre device** (une seule instance de
/// device pour la capture, la conversion et l'encodage).
fn creer_device_ffmpeg(gpu: &Gpu) -> anyhow::Result<*mut ff::AVBufferRef> {
    // SAFETY: allocation simple, vérifiée.
    let mut hw = unsafe { ff::av_hwdevice_ctx_alloc(ff::AVHWDeviceType::AV_HWDEVICE_TYPE_D3D11VA) };
    if hw.is_null() {
        return Err(anyhow!("ce build FFmpeg n'a pas le support D3D11VA"));
    }
    // Références COM transférées à FFmpeg, qui les relâchera avec le contexte.
    let device = gpu.device.clone().into_raw();
    let context = gpu.context.clone().into_raw();
    // SAFETY: `hw` est un contexte D3D11VA alloué ; `hwctx` pointe sur un
    // AVD3D11VADeviceContext. `lock` nul : FFmpeg crée son propre verrou (le device est en
    // plus protégé par SetMultithreadProtected).
    unsafe {
        let dc = (*hw).data.cast::<ff::AVHWDeviceContext>();
        let d = (*dc).hwctx.cast::<AVD3D11VADeviceContext>();
        (*d).device = device;
        (*d).device_context = context;
    }
    // SAFETY: contexte renseigné.
    let code = unsafe { ff::av_hwdevice_ctx_init(hw) };
    if code < 0 {
        // SAFETY: libère aussi les références COM transférées.
        unsafe { ff::av_buffer_unref(&raw mut hw) };
        return Err(anyhow!("av_hwdevice_ctx_init(D3D11VA) : {}", message_erreur(code)));
    }
    Ok(hw)
}

fn verifier(code: c_int, quoi: &str) -> anyhow::Result<()> {
    if code < 0 { Err(anyhow!("{quoi} : {}", message_erreur(code))) } else { Ok(()) }
}

/// Traduit un code `AVERROR` en message lisible.
fn message_erreur(code: c_int) -> String {
    let mut tampon = [0 as std::ffi::c_char; ff::AV_ERROR_MAX_STRING_SIZE];
    // SAFETY: tampon de la taille annoncée ; av_strerror y écrit une chaîne terminée par nul.
    unsafe {
        ff::av_strerror(code, tampon.as_mut_ptr(), tampon.len());
        CStr::from_ptr(tampon.as_ptr()).to_string_lossy().into_owned()
    }
}

/// `AVDictionary` possédé, libéré automatiquement.
#[derive(Default)]
struct Dictionnaire(Option<ptr::NonNull<ff::AVDictionary>>);

impl Dictionnaire {
    fn set(&mut self, k: &str, v: &str) -> anyhow::Result<()> {
        let k = CString::new(k)?;
        let v = CString::new(v)?;
        let mut p = self.brut();
        // SAFETY: chaînes valides pendant l'appel (copiées par av_dict_set).
        let code = unsafe { ff::av_dict_set(&raw mut p, k.as_ptr(), v.as_ptr(), 0) };
        self.0 = ptr::NonNull::new(p);
        verifier(code, "av_dict_set").context("options de l'encodeur")
    }

    fn brut(&self) -> *mut ff::AVDictionary {
        self.0.map_or(ptr::null_mut(), ptr::NonNull::as_ptr)
    }

    /// Pointeur à passer à avcodec_open2 ; à n'utiliser que pendant l'appel.
    fn pointeur_mut(&mut self) -> *mut *mut ff::AVDictionary {
        // `Option<NonNull<T>>` a la représentation d'un `*mut T` (garanti par la doc de
        // NonNull), donc l'adresse du champ est un `*mut *mut AVDictionary` valide.
        (&raw mut self.0).cast()
    }

    /// Clés non consommées par l'encodeur (options inconnues).
    fn cles_restantes(&self) -> Vec<String> {
        let mut cles = Vec::new();
        let mut e: *const ff::AVDictionaryEntry = ptr::null();
        let vide = c"";
        loop {
            // SAFETY: parcours standard d'un dictionnaire (clé vide + IGNORE_SUFFIX).
            e = unsafe {
                ff::av_dict_get(self.brut(), vide.as_ptr(), e, ff::AV_DICT_IGNORE_SUFFIX as c_int)
            };
            if e.is_null() {
                return cles;
            }
            // SAFETY: entrée valide renvoyée par av_dict_get.
            cles.push(unsafe { CStr::from_ptr((*e).key) }.to_string_lossy().into_owned());
        }
    }
}

impl Drop for Dictionnaire {
    fn drop(&mut self) {
        let mut p = self.brut();
        // SAFETY: dictionnaire possédé (ou nul), libéré une fois.
        unsafe { ff::av_dict_free(&raw mut p) };
    }
}
