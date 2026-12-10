//! Retour à l'accueil ORBIT depuis la fenêtre de jeu.
//!
//! À la manette : **maintenir le bouton Accueil** (Xbox / PS, « Guide » pour SDL), ou
//! Select (Back) + Start pour les manettes dont Windows intercepte le bouton Accueil
//! (Xbox Game Bar). Au clavier : Ctrl+Alt+Shift+Q (touche réservée existante). Dans les deux cas le player se ferme avec
//! le code 0 : `bridge.py` termine alors la session proprement et l'appli ORBIT revient
//! d'elle-même à l'accueil.
//!
//! Le maintien évite les sorties accidentelles : un appui bref ne fait rien. Pendant le maintien, une jauge s'affiche (overlay).
//!
//! Module pur (aucun type SDL) : testable sans fenêtre ni manette.

use std::time::{Duration, Instant};

/// Durée de maintien (Accueil, ou Select + Start) avant de quitter.
pub const DUREE_MAINTIEN: Duration = Duration::from_millis(800);

/// Durée d'affichage du rappel des raccourcis, à partir de la première image.
pub const DUREE_AIDE: Duration = Duration::from_secs(6);

/// Suit l'état des boutons du retour à l'accueil.
#[derive(Debug, Default)]
pub struct ComboRetour {
    guide: bool,
    select: bool,
    start: bool,
    /// Instant où le retour a commencé à être demandé (Accueil, ou Select + Start).
    depuis: Option<Instant>,
}

impl ComboRetour {
    /// Bouton Accueil (Xbox / PS). Il n'est jamais transmis à l'hôte.
    pub fn guide(&mut self, enfonce: bool, quand: Instant) {
        self.guide = enfonce;
        self.recalculer(quand);
    }

    pub fn select(&mut self, enfonce: bool, quand: Instant) {
        self.select = enfonce;
        self.recalculer(quand);
    }

    pub fn start(&mut self, enfonce: bool, quand: Instant) {
        self.start = enfonce;
        self.recalculer(quand);
    }

    /// Perte du focus ou manette débranchée : on oublie tout, la jauge disparaît.
    pub fn relacher_tout(&mut self) {
        *self = Self::default();
    }

    fn recalculer(&mut self, quand: Instant) {
        if self.guide || (self.select && self.start) {
            // On garde l'instant de départ si la demande était déjà en cours.
            self.depuis.get_or_insert(quand);
        } else {
            self.depuis = None;
        }
    }

    /// Avancement du maintien entre 0 et 1, ou `None` si la combinaison n'est pas tenue.
    pub fn progression(&self, maintenant: Instant) -> Option<f32> {
        let depuis = self.depuis?;
        let ecoule = maintenant.saturating_duration_since(depuis);
        Some((ecoule.as_secs_f32() / DUREE_MAINTIEN.as_secs_f32()).min(1.0))
    }

    /// Vrai quand la combinaison a été tenue assez longtemps.
    pub fn declenche(&self, maintenant: Instant) -> bool {
        self.progression(maintenant).is_some_and(|p| p >= 1.0)
    }
}

/// Lignes de l'overlay pendant le maintien : un titre et une jauge textuelle.
pub fn lignes_progression(progression: f32) -> Vec<String> {
    const CASES: usize = 20;
    let pleines = ((progression.clamp(0.0, 1.0) * CASES as f32).round() as usize).min(CASES);
    vec![
        "Retour à l'accueil ORBIT…".to_owned(),
        format!("[{}{}]", "#".repeat(pleines), "-".repeat(CASES - pleines)),
        "Relâcher pour annuler".to_owned(),
    ]
}

/// Rappel affiché quelques secondes au début du jeu.
pub fn lignes_aide() -> Vec<String> {
    vec![
        "Retour à l'accueil :".to_owned(),
        "  manette : maintenir le bouton Accueil (ou Select + Start)".to_owned(),
        "  clavier : Ctrl+Alt+Shift+Q".to_owned(),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn un_seul_bouton_ne_fait_rien() {
        let t0 = Instant::now();
        let mut c = ComboRetour::default();
        c.start(true, t0);
        assert_eq!(c.progression(t0 + Duration::from_secs(5)), None);
        assert!(!c.declenche(t0 + Duration::from_secs(5)));
    }

    #[test]
    fn maintien_complet_declenche() {
        let t0 = Instant::now();
        let mut c = ComboRetour::default();
        c.select(true, t0);
        c.start(true, t0 + Duration::from_millis(100));
        // Le chrono part quand les deux sont enfoncés (t0 + 100 ms).
        assert!(!c.declenche(t0 + Duration::from_millis(800)));
        assert!(c.declenche(t0 + Duration::from_millis(900)));
    }

    #[test]
    fn relacher_annule() {
        let t0 = Instant::now();
        let mut c = ComboRetour::default();
        c.select(true, t0);
        c.start(true, t0);
        c.start(false, t0 + Duration::from_millis(800));
        assert!(!c.declenche(t0 + Duration::from_secs(2)));
        // Nouvel appui : le chrono repart de zéro.
        c.start(true, t0 + Duration::from_secs(2));
        assert!(!c.declenche(t0 + Duration::from_millis(2500)));
        assert!(c.declenche(t0 + Duration::from_millis(2800)));
    }

    #[test]
    fn rappui_du_meme_bouton_ne_relance_pas_le_chrono() {
        let t0 = Instant::now();
        let mut c = ComboRetour::default();
        c.select(true, t0);
        c.start(true, t0);
        c.select(true, t0 + Duration::from_millis(500));
        assert!(c.declenche(t0 + Duration::from_millis(800)));
    }

    #[test]
    fn bouton_accueil_seul() {
        let t0 = Instant::now();
        let mut c = ComboRetour::default();
        c.guide(true, t0);
        assert!(!c.declenche(t0 + Duration::from_millis(300)));
        assert!(c.declenche(t0 + Duration::from_millis(800)));
        // Appui bref : rien
        let mut c = ComboRetour::default();
        c.guide(true, t0);
        c.guide(false, t0 + Duration::from_millis(200));
        assert!(!c.declenche(t0 + Duration::from_secs(2)));
    }

    #[test]
    fn accueil_puis_combo_garde_le_chrono() {
        let t0 = Instant::now();
        let mut c = ComboRetour::default();
        c.guide(true, t0);
        c.select(true, t0 + Duration::from_millis(100));
        c.start(true, t0 + Duration::from_millis(200));
        c.guide(false, t0 + Duration::from_millis(300));
        assert!(c.declenche(t0 + Duration::from_millis(800)));
    }

    #[test]
    fn perte_de_focus_oublie_tout() {
        let t0 = Instant::now();
        let mut c = ComboRetour::default();
        c.select(true, t0);
        c.start(true, t0);
        c.relacher_tout();
        assert_eq!(c.progression(t0 + Duration::from_secs(2)), None);
    }

    #[test]
    fn jauge() {
        assert_eq!(lignes_progression(0.0)[1], format!("[{}]", "-".repeat(20)));
        assert_eq!(lignes_progression(0.5)[1], format!("[{}{}]", "#".repeat(10), "-".repeat(10)));
        assert_eq!(lignes_progression(2.0)[1], format!("[{}]", "#".repeat(20)));
    }
}
