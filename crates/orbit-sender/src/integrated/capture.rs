//! Device Direct3D 11 et capture du bureau par DXGI Desktop Duplication.
//!
//! L'image capturée reste une texture BGRA sur le GPU : elle est copiée (GPU → GPU) dans une
//! texture à nous, qui sert d'entrée à la conversion NV12. Aucune lecture de pixels côté CPU.
//!
//! Référence : « Desktop Duplication API » (learn.microsoft.com, IDXGIOutputDuplication).

use anyhow::{Context, anyhow};
use windows::Win32::Foundation::HMODULE;
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_UNKNOWN, D3D_FEATURE_LEVEL_11_0};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE, D3D11_CREATE_DEVICE_BGRA_SUPPORT,
    D3D11_CREATE_DEVICE_VIDEO_SUPPORT, D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC,
    D3D11_USAGE_DEFAULT, D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Multithread,
    ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC;
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, DXGI_ERROR_ACCESS_LOST, DXGI_ERROR_NOT_FOUND, DXGI_ERROR_WAIT_TIMEOUT,
    DXGI_OUTDUPL_FRAME_INFO, DXGI_OUTDUPL_POINTER_SHAPE_INFO, IDXGIAdapter1, IDXGIDevice,
    IDXGIFactory1, IDXGIOutput1, IDXGIOutputDuplication, IDXGIResource,
};
use windows::core::Interface;

use super::cursor::PointerState;
use super::cursor_shape::convert_shape;

/// Device D3D11 créé sur le GPU qui affiche l'écran capturé (partagé avec l'encodeur).
pub struct Gpu {
    pub device: ID3D11Device,
    pub context: ID3D11DeviceContext,
    pub adapter_name: String,
}

/// Un écran trouvé à l'énumération.
struct Ecran {
    adapter: IDXGIAdapter1,
    adapter_name: String,
    output: IDXGIOutput1,
    name: String,
    width: u32,
    height: u32,
}

/// Liste les écrans branchés au bureau, dans l'ordre des GPU puis des sorties.
fn enumerer_ecrans() -> anyhow::Result<Vec<Ecran>> {
    // SAFETY: appel COM sans pré-condition ; le résultat est vérifié.
    let factory: IDXGIFactory1 = unsafe { CreateDXGIFactory1() }.context("CreateDXGIFactory1")?;
    let mut ecrans = Vec::new();
    for a in 0.. {
        // SAFETY: énumération COM ; DXGI_ERROR_NOT_FOUND marque la fin.
        let adapter = match unsafe { factory.EnumAdapters1(a) } {
            Ok(x) => x,
            Err(e) if e.code() == DXGI_ERROR_NOT_FOUND => break,
            Err(e) => return Err(anyhow!("EnumAdapters1({a}) : {e}")),
        };
        // SAFETY: `adapter` est valide.
        let adapter_name = unsafe { adapter.GetDesc1() }
            .map(|d| utf16(&d.Description))
            .unwrap_or_else(|_| format!("GPU {a}"));
        for o in 0.. {
            // SAFETY: énumération COM ; DXGI_ERROR_NOT_FOUND marque la fin.
            let output = match unsafe { adapter.EnumOutputs(o) } {
                Ok(x) => x,
                Err(e) if e.code() == DXGI_ERROR_NOT_FOUND => break,
                Err(e) => return Err(anyhow!("EnumOutputs({o}) : {e}")),
            };
            // SAFETY: `output` est valide.
            let Ok(desc) = (unsafe { output.GetDesc() }) else { continue };
            if !desc.AttachedToDesktop.as_bool() {
                continue;
            }
            let Ok(output) = output.cast::<IDXGIOutput1>() else { continue };
            let r = desc.DesktopCoordinates;
            ecrans.push(Ecran {
                adapter: adapter.clone(),
                adapter_name: adapter_name.clone(),
                output,
                name: utf16(&desc.DeviceName),
                width: (r.right - r.left).unsigned_abs(),
                height: (r.bottom - r.top).unsigned_abs(),
            });
        }
    }
    Ok(ecrans)
}

fn utf16(s: &[u16]) -> String {
    let fin = s.iter().position(|&c| c == 0).unwrap_or(s.len());
    String::from_utf16_lossy(&s[..fin])
}

/// Capture d'un écran par duplication de bureau.
pub struct DesktopCapture {
    output: IDXGIOutput1,
    duplication: Option<IDXGIOutputDuplication>,
    /// Copie de la dernière image (BGRA), entrée de la conversion.
    texture: Option<ID3D11Texture2D>,
    size: (u32, u32),
    /// Incrémenté à chaque nouvelle texture (changement de taille).
    generation: u64,
    /// Position, visibilité et forme du pointeur, mises à jour à chaque capture.
    pub pointer: PointerState,
    /// Tampon de la forme du pointeur (données du pointeur, pas de l'image).
    shape_buf: Vec<u8>,
}

/// Résultat d'une tentative de capture.
pub enum Grab {
    /// Une image nouvelle est dans [`DesktopCapture::texture`].
    NewImage,
    /// Seul le pointeur a bougé ou changé de forme (l'image du bureau est inchangée).
    PointerOnly,
    /// Rien de neuf pendant le délai.
    Timeout,
    /// Duplication perdue (changement de mode, bureau sécurisé, jeu plein écran…) : à
    /// recréer.
    Lost,
}

impl DesktopCapture {
    /// Trouve l'écran `display`, crée le device D3D11 sur son GPU et démarre la duplication.
    pub fn open(display: u32) -> anyhow::Result<(Gpu, DesktopCapture)> {
        let ecrans = enumerer_ecrans()?;
        for (i, e) in ecrans.iter().enumerate() {
            log::info!(
                "écran {i} : {} {}x{} sur « {} »",
                e.name,
                e.width,
                e.height,
                e.adapter_name
            );
        }
        let ecran = ecrans.into_iter().nth(display as usize).ok_or_else(|| {
            anyhow!("écran {display} introuvable (--display) : voir la liste ci-dessus")
        })?;

        let mut device = None;
        let mut context = None;
        // VIDEO_SUPPORT : processeur vidéo (conversion NV12) ; BGRA : format du bureau.
        let flags = D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT;
        // SAFETY: les pointeurs de sortie désignent des Option locales ; l'adaptateur est
        // valide et le type de pilote est UNKNOWN comme l'exige un adaptateur explicite.
        unsafe {
            D3D11CreateDevice(
                &ecran.adapter,
                D3D_DRIVER_TYPE_UNKNOWN,
                HMODULE::default(),
                flags,
                Some(&[D3D_FEATURE_LEVEL_11_0]),
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )
        }
        .context("D3D11CreateDevice")?;
        let device = device.context("D3D11CreateDevice : device absent")?;
        let context = context.context("D3D11CreateDevice : contexte absent")?;
        // Protection multithread : l'encodeur NVENC peut utiliser le device depuis ses
        // propres appels (règle 2 de CLAUDE.md, appliquée aussi à l'émetteur).
        if let Ok(mt) = context.cast::<ID3D11Multithread>() {
            // SAFETY: interface valide ; l'appel ne fait que changer un drapeau.
            unsafe {
                let _ = mt.SetMultithreadProtected(true);
            }
        }
        // Priorité GPU maximale : sous la charge d'un jeu, la conversion et la copie passent
        // devant ses travaux de rendu. Les valeurs positives peuvent être refusées sans droits
        // particuliers : ce n'est qu'une préférence.
        if let Ok(dxgi) = device.cast::<IDXGIDevice>() {
            // SAFETY: interface valide ; 7 est la valeur maximale documentée.
            match unsafe { dxgi.SetGPUThreadPriority(7) } {
                Ok(()) => log::info!("priorité GPU du device : 7 (maximale)"),
                Err(e) => log::info!("priorité GPU élevée refusée ({e}), priorité normale"),
            }
        }
        let gpu = Gpu { device, context, adapter_name: ecran.adapter_name.clone() };
        log::info!(
            "capture de l'écran {display} ({}, {}x{}) sur « {} »",
            ecran.name,
            ecran.width,
            ecran.height,
            gpu.adapter_name
        );

        let mut capture = DesktopCapture {
            output: ecran.output,
            duplication: None,
            texture: None,
            size: (ecran.width, ecran.height),
            generation: 0,
            pointer: PointerState::default(),
            shape_buf: Vec::new(),
        };
        capture.restart(&gpu).context(
            "DuplicateOutput : l'écran doit être branché sur le GPU NVIDIA et la session \
             Windows ouverte (pas l'écran de verrouillage)",
        )?;
        Ok((gpu, capture))
    }

    /// (Re)crée la duplication après une perte.
    pub fn restart(&mut self, gpu: &Gpu) -> anyhow::Result<()> {
        self.duplication = None;
        // SAFETY: `output` et `device` sont valides.
        let dup = unsafe { self.output.DuplicateOutput(&gpu.device) }?;
        // SAFETY: `dup` est valide.
        let desc = unsafe { dup.GetDesc() };
        let size = (desc.ModeDesc.Width, desc.ModeDesc.Height);
        if size != self.size {
            log::info!("taille du bureau : {}x{}", size.0, size.1);
            self.size = size;
            self.texture = None;
        }
        self.duplication = Some(dup);
        Ok(())
    }

    pub fn size(&self) -> (u32, u32) {
        self.size
    }

    /// Dernière image capturée (None avant la première).
    pub fn texture(&self) -> Option<&ID3D11Texture2D> {
        self.texture.as_ref()
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// Attend une image au plus `timeout_ms` et la copie dans notre texture.
    pub fn grab(&mut self, gpu: &Gpu, timeout_ms: u32) -> anyhow::Result<Grab> {
        let Some(dup) = self.duplication.clone() else { return Ok(Grab::Lost) };
        let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
        let mut resource: Option<IDXGIResource> = None;
        // SAFETY: pointeurs de sortie locaux ; une image acquise est toujours relâchée
        // (ReleaseFrame) avant le prochain AcquireNextFrame, quelle que soit l'issue.
        match unsafe { dup.AcquireNextFrame(timeout_ms, &mut info, &mut resource) } {
            Ok(()) => {}
            Err(e) if e.code() == DXGI_ERROR_WAIT_TIMEOUT => return Ok(Grab::Timeout),
            Err(e) if e.code() == DXGI_ERROR_ACCESS_LOST => {
                self.duplication = None;
                return Ok(Grab::Lost);
            }
            Err(e) => {
                // Autres erreurs (E_ACCESSDENIED sur le bureau sécurisé, etc.) : on recrée.
                log::debug!("AcquireNextFrame : {e}");
                self.duplication = None;
                return Ok(Grab::Lost);
            }
        }
        let pointeur = self.lire_pointeur(&dup, &info);
        let resultat = self.copier(gpu, &info, resource);
        // SAFETY: une image a été acquise juste au-dessus.
        if let Err(e) = unsafe { dup.ReleaseFrame() } {
            log::debug!("ReleaseFrame : {e}");
        }
        match resultat {
            Ok(Grab::Timeout) if pointeur => Ok(Grab::PointerOnly),
            r => r,
        }
    }

    /// Met à jour l'état du pointeur ; vrai s'il a bougé ou changé de forme.
    fn lire_pointeur(
        &mut self,
        dup: &IDXGIOutputDuplication,
        info: &DXGI_OUTDUPL_FRAME_INFO,
    ) -> bool {
        let mut change = false;
        if info.LastMouseUpdateTime != 0 {
            let pos = info.PointerPosition;
            let visible = pos.Visible.as_bool();
            change = visible != self.pointer.visible
                || (visible
                    && (pos.Position.x, pos.Position.y) != (self.pointer.x, self.pointer.y));
            self.pointer.visible = visible;
            self.pointer.x = pos.Position.x;
            self.pointer.y = pos.Position.y;
        }
        if info.PointerShapeBufferSize > 0 {
            self.shape_buf.resize(info.PointerShapeBufferSize as usize, 0);
            let mut requis = 0u32;
            let mut forme = DXGI_OUTDUPL_POINTER_SHAPE_INFO::default();
            // SAFETY: tampon de la taille annoncée par DXGI, sorties locales ; appelé entre
            // AcquireNextFrame et ReleaseFrame comme l'exige l'API.
            let r = unsafe {
                dup.GetFramePointerShape(
                    self.shape_buf.len() as u32,
                    self.shape_buf.as_mut_ptr().cast(),
                    &mut requis,
                    &mut forme,
                )
            };
            match r {
                Ok(()) => {
                    let n = (requis as usize).min(self.shape_buf.len());
                    match convert_shape(
                        forme.Type,
                        forme.Width,
                        forme.Height,
                        forme.Pitch,
                        &self.shape_buf[..n],
                    ) {
                        Some(img) => {
                            self.pointer.new_shape = Some(img);
                            change = true;
                        }
                        None => log::debug!("forme de pointeur non gérée (type {})", forme.Type),
                    }
                }
                Err(e) => log::debug!("GetFramePointerShape : {e}"),
            }
        }
        change
    }

    fn copier(
        &mut self,
        gpu: &Gpu,
        info: &DXGI_OUTDUPL_FRAME_INFO,
        resource: Option<IDXGIResource>,
    ) -> anyhow::Result<Grab> {
        // LastPresentTime nul : seule la souris a bougé, l'image n'a pas changé.
        if info.LastPresentTime == 0 && self.texture.is_some() {
            return Ok(Grab::Timeout);
        }
        let source: ID3D11Texture2D =
            resource.context("AcquireNextFrame sans image")?.cast().context("image DXGI")?;
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        // SAFETY: `source` est valide ; `desc` est un tampon local.
        unsafe { source.GetDesc(&mut desc) };

        let a_recreer = match &self.texture {
            None => true,
            Some(t) => {
                let mut d = D3D11_TEXTURE2D_DESC::default();
                // SAFETY: texture valide, tampon local.
                unsafe { t.GetDesc(&mut d) };
                d.Width != desc.Width || d.Height != desc.Height || d.Format != desc.Format
            }
        };
        if a_recreer {
            let ma_desc = D3D11_TEXTURE2D_DESC {
                Width: desc.Width,
                Height: desc.Height,
                MipLevels: 1,
                ArraySize: 1,
                Format: desc.Format,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
                CPUAccessFlags: 0,
                MiscFlags: 0,
            };
            let mut t = None;
            // SAFETY: description locale valide, pointeur de sortie local.
            unsafe { gpu.device.CreateTexture2D(&ma_desc, None, Some(&mut t)) }
                .context("texture de capture")?;
            self.texture = Some(t.context("texture de capture absente")?);
            self.size = (desc.Width, desc.Height);
            self.generation += 1;
            log::info!(
                "texture de capture {}x{} (format {})",
                desc.Width,
                desc.Height,
                desc.Format.0
            );
        }
        let Some(dest) = &self.texture else { return Ok(Grab::Timeout) };
        // SAFETY: mêmes dimensions et format (vérifié ci-dessus) ; copie GPU → GPU (règle 1).
        unsafe { gpu.context.CopyResource(dest, &source) };
        Ok(Grab::NewImage)
    }
}
