//! Débit adaptatif du moteur intégré (logique pure, testée).
//!
//! Entrée : les STATS du portable (toutes les 250 ms), cumulées par fenêtre d'une seconde.
//! Sortie : le débit d'encodage, entre `min` et `max` (`--bitrate-mbps`).
//!
//! Règles (AIMD, comme TCP) :
//! - **baisse** dès qu'une fenêtre montre des pertes que la FEC n'a pas couvertes (image
//!   perdue) ou plus de `loss_high` de fragments perdus : × `decrease` ;
//! - **hausse** lente après `clean_windows` fenêtres propres d'affilée : + `step` × max ;
//! - au moins `min_change_interval` entre deux changements, et `increase_interval` entre deux
//!   hausses : chaque changement coûte une image IDR (FFmpeg réinitialise NVENC), il faut
//!   donc en faire peu ;
//! - pas de STATS dans la fenêtre : rien ne change.

use std::time::{Duration, Instant};

/// Cumul des STATS sur une fenêtre.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Window {
    pub reports: u64,
    pub frames_lost: u64,
    pub shards_received: u64,
    pub shards_lost: u64,
}

impl Window {
    /// Part de fragments perdus (avant FEC), 0 sans données.
    pub fn loss_ratio(&self) -> f64 {
        let total = self.shards_received + self.shards_lost;
        if total == 0 { 0.0 } else { self.shards_lost as f64 / total as f64 }
    }
}

#[derive(Debug, Clone)]
pub struct RateParams {
    pub min_bps: u64,
    pub max_bps: u64,
    pub decrease: f64,
    pub step: f64,
    pub loss_high: f64,
    pub loss_clean: f64,
    pub clean_windows: u32,
    pub min_change_interval: Duration,
    pub increase_interval: Duration,
}

impl RateParams {
    /// Réglages par défaut, plafond = débit demandé.
    pub fn new(max_bps: u64) -> Self {
        RateParams {
            min_bps: (max_bps / 4).max(2_000_000).min(max_bps),
            max_bps,
            decrease: 0.75,
            step: 0.05,
            loss_high: 0.05,
            loss_clean: 0.005,
            clean_windows: 5,
            min_change_interval: Duration::from_secs(2),
            increase_interval: Duration::from_secs(10),
        }
    }
}

#[derive(Debug, Clone)]
pub struct RateController {
    p: RateParams,
    current: u64,
    clean_streak: u32,
    last_change: Option<Instant>,
}

impl RateController {
    pub fn new(p: RateParams) -> Self {
        RateController { current: p.max_bps, p, clean_streak: 0, last_change: None }
    }

    pub fn current(&self) -> u64 {
        self.current
    }

    /// Traite une fenêtre ; renvoie le nouveau débit s'il change.
    pub fn on_window(&mut self, w: &Window, now: Instant) -> Option<u64> {
        if w.reports == 0 {
            return None;
        }
        let depuis = self.last_change.map(|t| now.saturating_duration_since(t));
        let perte = w.loss_ratio();
        if w.frames_lost > 0 || perte > self.p.loss_high {
            self.clean_streak = 0;
            if depuis.is_some_and(|d| d < self.p.min_change_interval) {
                return None;
            }
            let cible = ((self.current as f64 * self.p.decrease) as u64).max(self.p.min_bps);
            return self.apply(cible, now);
        }
        if perte <= self.p.loss_clean {
            self.clean_streak += 1;
        } else {
            self.clean_streak = 0;
        }
        if self.clean_streak >= self.p.clean_windows
            && self.current < self.p.max_bps
            && depuis.is_none_or(|d| d >= self.p.increase_interval)
        {
            let pas = (self.p.max_bps as f64 * self.p.step) as u64;
            let cible = (self.current + pas).min(self.p.max_bps);
            self.clean_streak = 0;
            return self.apply(cible, now);
        }
        None
    }

    fn apply(&mut self, cible: u64, now: Instant) -> Option<u64> {
        if cible == self.current {
            return None;
        }
        self.current = cible;
        self.last_change = Some(now);
        Some(cible)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const M: u64 = 1_000_000;

    fn propre() -> Window {
        Window { reports: 4, frames_lost: 0, shards_received: 1000, shards_lost: 0 }
    }

    fn mauvaise() -> Window {
        Window { reports: 4, frames_lost: 3, shards_received: 900, shards_lost: 100 }
    }

    #[test]
    fn baisse_sur_pertes_puis_espacement() {
        let t0 = Instant::now();
        let mut r = RateController::new(RateParams::new(12 * M));
        assert_eq!(r.on_window(&mauvaise(), t0), Some(9 * M));
        // Moins de 2 s après : pas de nouvelle baisse.
        assert_eq!(r.on_window(&mauvaise(), t0 + Duration::from_secs(1)), None);
        assert_eq!(r.on_window(&mauvaise(), t0 + Duration::from_secs(2)), Some(6_750_000));
    }

    #[test]
    fn plancher() {
        let t0 = Instant::now();
        let mut r = RateController::new(RateParams::new(12 * M));
        for i in 0..20 {
            r.on_window(&mauvaise(), t0 + Duration::from_secs(3 * i));
        }
        assert_eq!(r.current(), 3 * M);
    }

    #[test]
    fn remontee_lente_jusqu_au_plafond() {
        let t0 = Instant::now();
        let mut r = RateController::new(RateParams::new(12 * M));
        r.on_window(&mauvaise(), t0);
        assert_eq!(r.current(), 9 * M);
        // Fenêtres propres : hausse seulement 10 s après le dernier changement.
        let mut hausses = Vec::new();
        for s in 1..=60 {
            if let Some(b) = r.on_window(&propre(), t0 + Duration::from_secs(s)) {
                hausses.push((s, b));
            }
        }
        assert_eq!(hausses[0], (10, 9_600_000));
        assert_eq!(hausses[1].0, 20);
        assert_eq!(r.current(), 12 * M);
    }

    #[test]
    fn rien_sans_stats_ni_au_plafond() {
        let t0 = Instant::now();
        let mut r = RateController::new(RateParams::new(12 * M));
        assert_eq!(r.on_window(&Window::default(), t0), None);
        for s in 0..30 {
            assert_eq!(r.on_window(&propre(), t0 + Duration::from_secs(s)), None);
        }
    }

    #[test]
    fn pertes_moderees_couvertes_par_la_fec() {
        // 2 % de fragments perdus, aucune image perdue : ni baisse ni hausse.
        let t0 = Instant::now();
        let mut r = RateController::new(RateParams::new(12 * M));
        r.on_window(&mauvaise(), t0);
        let w = Window { reports: 4, frames_lost: 0, shards_received: 980, shards_lost: 20 };
        for s in 1..60 {
            assert_eq!(r.on_window(&w, t0 + Duration::from_secs(s)), None);
        }
    }
}
