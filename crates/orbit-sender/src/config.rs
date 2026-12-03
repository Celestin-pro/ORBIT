//! Arguments de la ligne de commande (PROTOCOL.md, « orbit-sender »).

use std::net::IpAddr;
use std::path::PathBuf;

use clap::{Parser, ValueEnum};

/// Émetteur vidéo OVP : capture + encodage (moteur intégré ou ffmpeg), puis FEC et pacing.
#[derive(Debug, Clone, Parser)]
#[command(name = "orbit-sender", version)]
pub struct Config {
    /// IP du PC portable (destination de la vidéo ; seule IP acceptée sur le port retour).
    #[arg(long)]
    pub client: IpAddr,

    /// Port vidéo du portable.
    #[arg(long, default_value_t = 5000)]
    pub port: u16,

    /// Port local du canal retour (paquets "OF").
    #[arg(long, default_value_t = 5003)]
    pub feedback_port: u16,

    #[arg(long, value_enum, default_value_t = CodecArg::H264)]
    pub codec: CodecArg,

    #[arg(long, default_value_t = 60)]
    pub fps: u32,

    /// Débit vidéo. 12 Mbit/s (+ FEC) reste sous le plafond mesuré du Wi-Fi 2,4 GHz du
    /// portable (~16-19 Mbit/s) ; au-delà, les pertes en rafale gèlent l'image en jeu.
    #[arg(long, default_value_t = 12.0)]
    pub bitrate_mbps: f64,

    /// Moteur intégré : garde le débit fixe. Par défaut il baisse quand le portable signale
    /// des pertes que la FEC ne couvre pas, puis remonte lentement jusqu'à --bitrate-mbps.
    #[arg(long)]
    pub no_adaptive_bitrate: bool,

    /// Résolution de sortie : `LxH` (ex. 1920x1080) ou `native`.
    #[arg(long, default_value = "1920x1080")]
    pub scale: String,

    /// Intervalle entre images clés, en secondes. Avec le rafraîchissement intra (défaut en
    /// NVENC), c'est seulement l'image IDR de secours, rare.
    #[arg(long, default_value_t = 1.0)]
    pub keyframe_interval_s: f64,

    /// Désactive le rafraîchissement intra de NVENC et revient aux images clés périodiques.
    #[arg(long)]
    pub no_intra_refresh: bool,

    /// Durée d'une vague de rafraîchissement intra, en secondes : après une perte, l'image est
    /// entièrement réparée en au plus ~2 vagues.
    #[arg(long, default_value_t = 0.5)]
    pub intra_refresh_period_s: f64,

    /// Avec le rafraîchissement intra : intervalle des images IDR de secours, en secondes.
    #[arg(long, default_value_t = 10.0)]
    pub safety_idr_interval_s: f64,

    /// Pourcentage de parité FEC (0 = aucune parité).
    #[arg(long, default_value_t = 20, value_parser = clap::value_parser!(u8).range(0..=100))]
    pub fec_percent: u8,

    /// Plancher de fragments de parité par bloc quand --fec-percent > 0.
    #[arg(long, default_value_t = 2)]
    pub fec_min_parity: u8,

    /// Débit de pacing = facteur × débit vidéo (au minimum de quoi tenir 75 % d'un intervalle).
    #[arg(long, default_value_t = 1.5)]
    pub pacing_factor: f64,

    /// Paquets par micro-rafale.
    #[arg(long, default_value_t = 4, value_parser = clap::value_parser!(u32).range(1..=64))]
    pub burst: u32,

    /// Envoi en rafale, sans pacing (pour comparer).
    #[arg(long)]
    pub no_pacing: bool,

    /// Découpage des images : `silence` (dès que ffmpeg se tait) ou `aud` (attendre l'AUD
    /// suivant, une image de latence en plus).
    #[arg(long, value_enum, default_value_t = SplitMode::Silence)]
    pub split: SplitMode,

    /// Durée de silence de ffmpeg qui termine une image (mode `silence`), en µs.
    #[arg(long, default_value_t = 1000)]
    pub split_silence_us: u64,

    /// Moteur de capture et d'encodage : `integrated` (DXGI + NVENC sur le GPU, sans
    /// ffmpeg.exe) ou `ffmpeg` (ancien moteur, ffmpeg CLI ; mire et autres encodeurs).
    #[arg(long, value_enum, default_value_t = EngineArg::Integrated)]
    pub engine: EngineArg,

    /// Moteur intégré : numéro de l'écran capturé (liste affichée au démarrage).
    #[arg(long, default_value_t = 0)]
    pub display: u32,

    /// Moteur intégré : ne pas dessiner le pointeur de la souris sur l'image.
    #[arg(long)]
    pub no_cursor: bool,

    /// Source du moteur ffmpeg (le moteur intégré capture toujours le bureau).
    #[arg(long, value_enum, default_value_t = SourceArg::Desktop)]
    pub source: SourceArg,

    /// Encodeur (le moteur intégré n'accepte que `nvenc`). `nvenc` sur le PC fixe ; `qsv`, `mf` ou `openh264` pour développer
    /// sur une machine sans NVIDIA (avec --source test).
    #[arg(long, value_enum, default_value_t = EncoderArg::Nvenc)]
    pub encoder: EncoderArg,

    /// Chemin de ffmpeg (sinon : celui du PATH).
    #[arg(long, default_value = "ffmpeg")]
    pub ffmpeg: PathBuf,

    /// Jette volontairement ce pourcentage de paquets à l'envoi (tests FEC).
    #[arg(long, default_value_t = 0.0)]
    pub simulate_loss: f64,

    /// Graine du tirage de --simulate-loss (reproductible).
    #[arg(long, default_value_t = 1)]
    pub seed: u64,

    /// Envoyer sans attendre le premier HELLO du portable (tests sans canal retour).
    #[arg(long)]
    pub no_feedback_wait: bool,

    /// Arrêt automatique après cette durée, en secondes (mesures comparatives, tests).
    #[arg(long)]
    pub duration_s: Option<f64>,

    /// Port local des entrées du portable (clavier, souris, manette ; paquets "CG"/"KM").
    #[arg(long, default_value_t = 5001)]
    pub input_port: u16,

    /// Ne pas recevoir ni rejouer les entrées du portable.
    #[arg(long)]
    pub no_input: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum CodecArg {
    H264,
    Hevc,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum EngineArg {
    Integrated,
    Ffmpeg,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum SplitMode {
    Silence,
    Aud,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum SourceArg {
    /// Capture de l'écran (ddagrab).
    Desktop,
    /// Mire testsrc2, pour développer sans capture.
    Test,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum EncoderArg {
    Nvenc,
    Qsv,
    Mf,
    Openh264,
}

impl Config {
    /// Vérifie que les options demandées existent pour le moteur choisi.
    pub fn check_engine(&self) -> anyhow::Result<()> {
        if self.engine == EngineArg::Integrated {
            anyhow::ensure!(
                self.source == SourceArg::Desktop,
                "--source test n'existe qu'avec --engine ffmpeg"
            );
            anyhow::ensure!(
                self.encoder == EncoderArg::Nvenc,
                "le moteur intégré n'encode qu'avec NVENC : --engine ffmpeg pour {:?}",
                self.encoder
            );
        }
        Ok(())
    }

    /// Longueur du GOP en images (durée d'une vague en rafraîchissement intra).
    pub fn gop(&self) -> u32 {
        let periode_s = if self.intra_refresh() {
            self.intra_refresh_period_s
        } else {
            self.keyframe_interval_s
        };
        ((f64::from(self.fps) * periode_s).round() as u32).max(2)
    }

    /// Vrai si l'encodage se fait en rafraîchissement intra (NVENC seulement).
    pub fn intra_refresh(&self) -> bool {
        self.encoder == EncoderArg::Nvenc && !self.no_intra_refresh
    }

    /// Résolution demandée, `None` pour `native`.
    pub fn scale_size(&self) -> anyhow::Result<Option<(u32, u32)>> {
        parse_scale(&self.scale)
    }
}

pub fn parse_scale(s: &str) -> anyhow::Result<Option<(u32, u32)>> {
    if s.eq_ignore_ascii_case("native") {
        return Ok(None);
    }
    let (l, h) = s
        .split_once(['x', 'X'])
        .ok_or_else(|| anyhow::anyhow!("--scale attend LxH ou native, reçu « {s} »"))?;
    let l: u32 = l.trim().parse()?;
    let h: u32 = h.trim().parse()?;
    anyhow::ensure!(
        l >= 16 && h >= 16 && l % 2 == 0 && h % 2 == 0,
        "--scale : dimensions paires ≥ 16"
    );
    Ok(Some((l, h)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn echelle() {
        assert_eq!(parse_scale("1920x1080").unwrap(), Some((1920, 1080)));
        assert_eq!(parse_scale("native").unwrap(), None);
        assert!(parse_scale("1920").is_err());
        assert!(parse_scale("1921x1080").is_err());
    }

    #[test]
    fn valeurs_par_defaut() {
        let c = Config::parse_from(["orbit-sender", "--client", "192.168.1.72"]);
        assert_eq!(c.port, 5000);
        assert_eq!(c.feedback_port, 5003);
        assert_eq!(c.fec_percent, 20);
        assert_eq!(c.fec_min_parity, 2);
        assert_eq!(c.split, SplitMode::Silence);
        assert!(!c.no_pacing);
        assert_eq!(c.engine, EngineArg::Integrated);
        assert_eq!(c.gop(), 30); // vague de rafraîchissement intra de 0,5 s à 60 i/s
    }

    #[test]
    fn options_selon_le_moteur() {
        let c = |a: &[&str]| {
            let mut v = vec!["orbit-sender", "--client", "127.0.0.1"];
            v.extend_from_slice(a);
            Config::parse_from(v)
        };
        assert!(c(&[]).check_engine().is_ok());
        assert!(c(&["--source", "test"]).check_engine().is_err());
        assert!(c(&["--encoder", "qsv"]).check_engine().is_err());
        assert!(
            c(&["--engine", "ffmpeg", "--source", "test", "--encoder", "qsv"])
                .check_engine()
                .is_ok()
        );
        assert_eq!(c(&["--no-intra-refresh"]).gop(), 60);
    }
}
