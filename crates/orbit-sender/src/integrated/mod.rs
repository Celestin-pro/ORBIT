//! Moteur intégré : capture DXGI → conversion NV12 sur le GPU → NVENC (libavcodec), le tout
//! sur un seul device Direct3D 11, sans ffmpeg.exe et sans aucune image côté CPU.
//!
//! ```text
//! thread « moteur » : AcquireNextFrame ─► CopyResource ─► VideoProcessorBlt (NV12, échelle)
//!                     ─► avcodec_send_frame (h264_nvenc) ─► FramePreparer (FEC) ─► envoi
//! ```
//!
//! Par rapport au moteur ffmpeg, il sait aussi produire une image clé à la demande du
//! portable (KEYFRAME_REQUEST) et à la reprise de l'envoi.

// Hors Windows, seul le squelette compile (tests de la cadence) : le reste paraît inutilisé.
#![cfg_attr(not(windows), allow(dead_code))]

pub mod cadence;
#[cfg(windows)]
mod capture;
#[cfg(windows)]
mod convert;
#[cfg(windows)]
mod cursor;
mod cursor_shape;
#[cfg(windows)]
mod nvenc;
pub mod rate;

use std::sync::Arc;
use std::time::Duration;

use orbit_protocol::Codec;

use crate::pipeline::{FramePreparer, Shared};

/// Délai minimal entre deux IDR forcées (une demande répétée du portable pendant que l'IDR
/// précédente est en route ne doit pas en produire une rafale).
pub const MIN_IDR_SPACING: Duration = Duration::from_millis(250);

/// Réglages du moteur intégré.
#[derive(Debug, Clone)]
pub struct EngineSettings {
    pub codec: Codec,
    pub fps: u32,
    pub bitrate_bps: u64,
    /// `None` : taille du bureau.
    pub out_size: Option<(u32, u32)>,
    pub display: u32,
    pub intra_refresh: bool,
    /// Dessine le pointeur de la souris sur l'image.
    pub draw_cursor: bool,
    /// Débit adaptatif d'après les STATS du portable (plafond : `bitrate_bps`).
    pub adaptive_bitrate: bool,
    /// Longueur du GOP (ou d'une vague de rafraîchissement intra), en images.
    pub gop: u32,
    /// Avec le rafraîchissement intra : intervalle des IDR de secours.
    pub safety_idr_interval: Option<Duration>,
}

/// Corps du thread moteur. Renvoie une erreur si l'initialisation (ou l'encodeur) échoue ;
/// le thread principal l'affiche et arrête le programme.
#[cfg(windows)]
pub fn run_engine(
    settings: EngineSettings,
    preparer: FramePreparer,
    shared: Arc<Shared>,
) -> anyhow::Result<()> {
    windows_impl::run(settings, preparer, shared)
}

#[cfg(not(windows))]
pub fn run_engine(
    _settings: EngineSettings,
    _preparer: FramePreparer,
    _shared: Arc<Shared>,
) -> anyhow::Result<()> {
    anyhow::bail!("le moteur intégré n'existe que sous Windows (utiliser --engine ffmpeg)")
}

#[cfg(windows)]
mod windows_impl {
    use std::sync::Arc;
    use std::sync::atomic::Ordering::Relaxed;
    use std::time::{Duration, Instant};

    use anyhow::Context;
    use orbit_protocol::Codec;
    use orbit_protocol::annexb::{AccessUnit, has_recovery_point};

    use super::cadence::{Action, Cadence};
    use super::capture::{DesktopCapture, Grab};
    use super::convert::{Destination, GpuConverter, Source};
    use super::cursor::CursorPainter;
    use super::nvenc::{EncodedPacket, EncoderParams, NvencEncoder};
    use super::rate::{RateController, RateParams, Window};
    use super::{EngineSettings, MIN_IDR_SPACING};
    use crate::pipeline::{FramePreparer, Shared};
    use crate::timer::raise_current_thread_priority;

    /// Fenêtre d'évaluation du débit adaptatif (4 STATS du portable).
    const FENETRE_DEBIT: Duration = Duration::from_secs(1);

    pub fn run(
        s: EngineSettings,
        mut preparer: FramePreparer,
        shared: Arc<Shared>,
    ) -> anyhow::Result<()> {
        if !raise_current_thread_priority() {
            log::warn!("thread moteur : priorité haute refusée");
        }
        let (gpu, mut capture) = DesktopCapture::open(s.display)?;
        let out_size = s.out_size.unwrap_or_else(|| {
            let (l, h) = capture.size();
            (l & !1, h & !1) // NV12 : dimensions paires
        });
        let mut converter = GpuConverter::new(&gpu, s.fps)?;
        let mut encoder = NvencEncoder::new(
            &gpu,
            &EncoderParams {
                hevc: s.codec == Codec::Hevc,
                width: out_size.0,
                height: out_size.1,
                fps: s.fps,
                bitrate_bps: s.bitrate_bps,
                gop: s.gop,
                intra_refresh: s.intra_refresh,
            },
        )
        .context("encodeur NVENC")?;

        let mut pointeur = if s.draw_cursor {
            match CursorPainter::new(&gpu) {
                Ok(p) => Some(p),
                Err(e) => {
                    log::warn!("pointeur non dessiné : {e:#}");
                    None
                }
            }
        } else {
            None
        };

        let c = &shared.counters;
        let mut debit = RateController::new(RateParams::new(s.bitrate_bps));
        let mut prochaine_fenetre = Instant::now() + FENETRE_DEBIT;
        shared.gauges.eng_bitrate_bps.store(debit.current(), Relaxed);
        let mut cadence = Cadence::new(s.fps);
        let mut paquets: Vec<EncodedPacket> = Vec::new();
        let mut derniere_idr: Option<Instant> = None;
        let mut demande_en_attente = false;
        let mut capture_perdue_depuis: Option<Instant> = None;
        let mut capture_t: Option<Instant> = None;

        while !shared.stop.load(Relaxed) {
            let now = Instant::now();
            let budget = cadence.wait_budget(now);
            let timeout_ms = budget.as_millis().min(1000) as u32;

            let action = match capture.grab(&gpu, timeout_ms) {
                Ok(Grab::NewImage) => {
                    c.add(&c.eng_captured, 1);
                    capture_perdue_depuis = None;
                    let t = Instant::now();
                    capture_t = Some(t);
                    cadence.on_new_image(t)
                }
                // Le pointeur a bougé : réencoder dès que possible (écran sinon figé).
                Ok(Grab::PointerOnly) => cadence.on_new_image(Instant::now()),
                Ok(Grab::Timeout) => cadence.on_idle(Instant::now()),
                Ok(Grab::Lost) => {
                    let depuis = *capture_perdue_depuis.get_or_insert_with(Instant::now);
                    if depuis.elapsed() > Duration::from_secs(2) {
                        log::warn!("capture perdue depuis 2 s (bureau sécurisé, verrouillage ?)");
                        capture_perdue_depuis = Some(Instant::now());
                    }
                    match capture.restart(&gpu) {
                        Ok(()) => {
                            log::info!("capture du bureau relancée");
                            c.add(&c.eng_restarts, 1);
                        }
                        Err(e) => {
                            log::debug!("DuplicateOutput : {e}");
                            std::thread::sleep(Duration::from_millis(50));
                        }
                    }
                    // Pendant la perte, la dernière image continue d'être envoyée.
                    cadence.on_idle(Instant::now())
                }
                Err(e) => {
                    log::warn!("capture : {e:#}");
                    std::thread::sleep(Duration::from_millis(10));
                    cadence.on_idle(Instant::now())
                }
            };
            if s.adaptive_bitrate && Instant::now() >= prochaine_fenetre {
                prochaine_fenetre = Instant::now() + FENETRE_DEBIT;
                let a = &shared.abr;
                let w = Window {
                    reports: a.reports.swap(0, Relaxed),
                    frames_lost: a.frames_lost.swap(0, Relaxed),
                    shards_received: a.shards_received.swap(0, Relaxed),
                    shards_lost: a.shards_lost.swap(0, Relaxed),
                };
                if let Some(b) = debit.on_window(&w, Instant::now()) {
                    log::info!(
                        "débit adaptatif : {:.1} Mbit/s (fragments perdus {:.1} %, images \
                         perdues {})",
                        b as f64 / 1e6,
                        w.loss_ratio() * 100.0,
                        w.frames_lost
                    );
                    encoder.set_bitrate(b, s.fps);
                    shared.gauges.eng_bitrate_bps.store(b, Relaxed);
                }
            }
            if action == Action::Wait {
                continue;
            }
            let Some(propre) = capture.texture().cloned() else { continue };
            // Pointeur : nouvelle forme à téléverser, puis composition si visible.
            let texture = match pointeur.as_mut() {
                Some(peintre) => {
                    if let Some(img) = capture.pointer.new_shape.take()
                        && let Err(e) = peintre.set_shape(&gpu, &img)
                    {
                        log::warn!("forme du pointeur : {e:#}");
                    }
                    match peintre.compose(
                        &gpu,
                        &propre,
                        capture.size(),
                        capture.generation(),
                        &capture.pointer,
                    ) {
                        Ok(Some(t)) => t,
                        Ok(None) => propre,
                        Err(e) => {
                            log::warn!("pointeur désactivé : {e:#}");
                            pointeur = None;
                            propre
                        }
                    }
                }
                None => propre,
            };

            // Image clé : demande du portable ou de la porte d'envoi, ou IDR de secours.
            demande_en_attente |= shared.take_keyframe_request();
            let now = Instant::now();
            let espacement_ok = derniere_idr.is_none_or(|t| now - t >= MIN_IDR_SPACING);
            let secours =
                s.safety_idr_interval.is_some_and(|iv| derniere_idr.is_some_and(|t| now - t >= iv));
            let forcer = (demande_en_attente && espacement_ok) || secours;

            let surface = encoder.surface()?;
            let (sortie, index) = surface.texture()?;
            let src = Source {
                texture: &texture,
                size: capture.size(),
                generation: capture.generation(),
            };
            let dst = Destination {
                texture: &sortie,
                index,
                size: out_size,
                is_array: encoder.array_pool(),
            };
            if let Err(e) = converter.convert(&src, &dst) {
                c.add(&c.eng_errors, 1);
                log::warn!("conversion : {e:#}");
                cadence.encoded(now);
                continue;
            }
            let t_enc = Instant::now();
            encoder.encode(surface, forcer, &mut paquets)?;
            let fin = Instant::now();
            cadence.encoded(now);
            if forcer {
                derniere_idr = Some(now);
                demande_en_attente = false;
                c.add(&c.eng_forced_idr, 1);
            } else if derniere_idr.is_none() {
                derniere_idr = Some(now);
            }
            if action == Action::Repeat {
                c.add(&c.eng_repeated, 1);
            }
            let us = (fin - t_enc).as_micros() as u64;
            c.add(&c.eng_encode_sum_us, us);
            c.max(&c.eng_encode_max_us, us);
            if let Some(t) = capture_t.take() {
                let us = (fin - t).as_micros() as u64;
                c.add(&c.eng_latency_sum_us, us);
                c.add(&c.eng_latency_n, 1);
            }

            for p in paquets.drain(..) {
                c.add(&c.eng_encoded, 1);
                let keyframe = p.keyframe || has_recovery_point(s.codec, &p.data);
                if !preparer.push(AccessUnit { data: p.data, keyframe }, &shared) {
                    return Ok(()); // thread d'envoi arrêté
                }
            }
        }
        Ok(())
    }
}
