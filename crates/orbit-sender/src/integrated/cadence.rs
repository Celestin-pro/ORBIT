//! Cadence d'encodage du moteur intégré (logique pure, testée).
//!
//! La duplication de bureau DXGI ne livre une image que lorsque l'écran change. Le moteur doit
//! pourtant encoder à cadence régulière :
//! - une image nouvelle est encodée **tout de suite** si la précédente date d'au moins
//!   `min_gap` (latence minimale) ;
//! - sinon elle attend l'échéance (`last + interval`), et une plus récente peut la remplacer
//!   entre-temps (on n'encode jamais plus vite que `--fps`) ;
//! - si l'écran ne change pas, la dernière image est réencodée à l'échéance : le
//!   rafraîchissement intra progresse et le portable ne croit pas le signal perdu.

use std::time::{Duration, Instant};

/// État de la cadence.
#[derive(Debug, Clone)]
pub struct Cadence {
    interval: Duration,
    min_gap: Duration,
    last: Option<Instant>,
    /// Une image nouvelle attend l'échéance.
    pending: bool,
}

/// Ce que le moteur doit faire maintenant.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// Rien : attendre la prochaine image ou l'échéance.
    Wait,
    /// Encoder l'image nouvelle (ou en attente).
    EncodeNew,
    /// Réencoder la dernière image (écran inchangé).
    Repeat,
}

impl Cadence {
    /// `fps` > 0. `min_gap` = 80 % de l'intervalle : un écran à 60 Hz capturé à 60 i/s
    /// n'attend jamais, un écran à 75 Hz est ramené à 60 i/s.
    pub fn new(fps: u32) -> Self {
        let interval = Duration::from_secs_f64(1.0 / f64::from(fps.max(1)));
        Cadence { interval, min_gap: interval.mul_f64(0.8), last: None, pending: false }
    }

    #[cfg(test)]
    pub fn interval(&self) -> Duration {
        self.interval
    }

    /// Temps d'attente maximal d'une image avant de devoir agir (échéance), au plus un
    /// intervalle.
    pub fn wait_budget(&self, now: Instant) -> Duration {
        match self.last {
            None => self.interval,
            Some(last) => (last + self.interval).saturating_duration_since(now),
        }
    }

    /// Une image nouvelle vient d'être capturée.
    pub fn on_new_image(&mut self, now: Instant) -> Action {
        match self.last {
            Some(last) if now.saturating_duration_since(last) < self.min_gap => {
                self.pending = true;
                Action::Wait
            }
            _ => Action::EncodeNew,
        }
    }

    /// Pas d'image nouvelle (délai écoulé) : encoder si l'échéance est passée.
    pub fn on_idle(&mut self, now: Instant) -> Action {
        let Some(last) = self.last else {
            // Rien encore capturé : rien à réencoder.
            return Action::Wait;
        };
        if now < last + self.interval {
            Action::Wait
        } else if self.pending {
            Action::EncodeNew
        } else {
            Action::Repeat
        }
    }

    /// Une image a été encodée à `now`.
    pub fn encoded(&mut self, now: Instant) {
        self.pending = false;
        self.last = Some(now);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    #[test]
    fn premiere_image_encodee_tout_de_suite() {
        let t0 = Instant::now();
        let mut c = Cadence::new(60);
        assert_eq!(c.on_idle(t0), Action::Wait);
        assert_eq!(c.on_new_image(t0), Action::EncodeNew);
    }

    #[test]
    fn ecran_plus_rapide_ramene_a_la_cadence() {
        let t0 = Instant::now();
        let mut c = Cadence::new(60); // 16,67 ms, écart minimal 13,3 ms
        c.encoded(t0);
        // Image à 75 Hz (13,33 ms) : trop tôt, elle attend l'échéance.
        assert_eq!(c.on_new_image(t0 + Duration::from_micros(13_000)), Action::Wait);
        assert_eq!(c.on_idle(t0 + ms(15)), Action::Wait);
        assert_eq!(c.on_idle(t0 + ms(17)), Action::EncodeNew);
        c.encoded(t0 + ms(17));
        assert_eq!(c.wait_budget(t0 + ms(17)), c.interval());
    }

    #[test]
    fn ecran_fige_reencode_a_cadence() {
        let t0 = Instant::now();
        let mut c = Cadence::new(60);
        c.encoded(t0);
        assert_eq!(c.wait_budget(t0 + ms(10)).as_micros(), 6_666);
        assert_eq!(c.on_idle(t0 + ms(10)), Action::Wait);
        assert_eq!(c.on_idle(t0 + ms(17)), Action::Repeat);
        assert_eq!(c.wait_budget(t0 + ms(30)), Duration::ZERO);
    }

    #[test]
    fn image_a_60hz_jamais_retardee() {
        let t0 = Instant::now();
        let mut c = Cadence::new(60);
        c.encoded(t0);
        // Légère gigue de l'écran : 15 ms après, au-dessus de l'écart minimal.
        assert_eq!(c.on_new_image(t0 + ms(15)), Action::EncodeNew);
    }
}
