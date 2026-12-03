//! Traduction des états reçus en actions à rejouer : on compare chaque état au précédent et
//! on n'envoie que les changements (touches, boutons) et les déplacements (différence des
//! compteurs cumulés). Pur et testable : la sortie réelle (Windows) est derrière [`Sortie`].

use crate::paquets::{EtatKm, EtatPad, delta32};

/// Ce que l'injecteur sait faire rejouer au système.
pub trait Sortie {
    /// Touche d'indice `index` (scancode set 1, +256 si étendue) enfoncée ou relâchée.
    fn touche(&mut self, index: u16, enfoncee: bool);
    /// Bouton de souris (bit du champ `mbuttons`) enfoncé ou relâché.
    fn bouton(&mut self, bit: u8, enfonce: bool);
    /// Déplacement relatif de la souris.
    fn deplacement(&mut self, dx: i32, dy: i32);
    /// Molette verticale, en unités de 120 par cran.
    fn molette(&mut self, unites: i32);
    /// Nouvel état de la manette virtuelle.
    fn manette(&mut self, pad: &EtatPad);
    /// Envoie au système ce qui a été accumulé depuis le dernier appel.
    fn valider(&mut self);
}

/// Bits des boutons de souris, dans l'ordre du protocole.
const BOUTONS: [u8; 5] = [0x01, 0x02, 0x04, 0x08, 0x10];

/// Rejoue les états reçus en ne gardant que ce qui change.
pub struct Injecteur<S: Sortie> {
    sortie: S,
    km: EtatKm,
    /// Compteurs du dernier paquet KM appliqué ; `None` avant le premier (qui ne sert que de
    /// référence : le portable peut avoir bougé la souris longtemps avant).
    compteurs: Option<(u32, u32, u32)>,
    pad: EtatPad,
}

impl<S: Sortie> Injecteur<S> {
    pub fn nouveau(sortie: S) -> Self {
        Self { sortie, km: EtatKm::default(), compteurs: None, pad: EtatPad::default() }
    }

    /// Applique un état clavier + souris.
    pub fn appliquer_km(&mut self, nouveau: &EtatKm) {
        for (i, (&avant, &apres)) in self.km.keys.iter().zip(nouveau.keys.iter()).enumerate() {
            let diff = avant ^ apres;
            if diff == 0 {
                continue;
            }
            for bit in 0..8u16 {
                if diff & (1 << bit) != 0 {
                    let index = i as u16 * 8 + bit;
                    self.sortie.touche(index, apres & (1 << bit) != 0);
                }
            }
        }

        if let Some((mx, my, mw)) = self.compteurs {
            let dx = delta32(nouveau.mx, mx);
            let dy = delta32(nouveau.my, my);
            if dx != 0 || dy != 0 {
                self.sortie.deplacement(dx, dy);
            }
            let dw = delta32(nouveau.mw, mw);
            if dw != 0 {
                self.sortie.molette(dw);
            }
        }
        self.compteurs = Some((nouveau.mx, nouveau.my, nouveau.mw));

        let changes = self.km.mbuttons ^ nouveau.mbuttons;
        for bit in BOUTONS {
            if changes & bit != 0 {
                self.sortie.bouton(bit, nouveau.mbuttons & bit != 0);
            }
        }

        self.km = *nouveau;
        self.sortie.valider();
    }

    /// Applique un état de manette (seulement s'il a changé).
    pub fn appliquer_pad(&mut self, nouveau: &EtatPad) {
        if *nouveau != self.pad {
            self.pad = *nouveau;
            self.sortie.manette(nouveau);
            self.sortie.valider();
        }
    }

    /// Relâche tout (touches, boutons, manette) sans bouger la souris. Utilisé quand le
    /// portable se tait, et à l'arrêt.
    pub fn relacher_tout(&mut self) {
        let mut vide = self.km;
        vide.keys = [0; 64];
        vide.mbuttons = 0;
        // Les compteurs restent ceux du dernier paquet : aucun déplacement fantôme.
        self.appliquer_km(&vide);
        self.appliquer_pad(&EtatPad::default());
    }

    #[cfg(test)]
    pub fn sortie(&self) -> &S {
        &self.sortie
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Journal(Vec<String>);

    impl Sortie for Journal {
        fn touche(&mut self, index: u16, enfoncee: bool) {
            self.0.push(format!("touche {index:#x} {enfoncee}"));
        }
        fn bouton(&mut self, bit: u8, enfonce: bool) {
            self.0.push(format!("bouton {bit} {enfonce}"));
        }
        fn deplacement(&mut self, dx: i32, dy: i32) {
            self.0.push(format!("dep {dx} {dy}"));
        }
        fn molette(&mut self, unites: i32) {
            self.0.push(format!("molette {unites}"));
        }
        fn manette(&mut self, pad: &EtatPad) {
            self.0.push(format!("pad {:#x}", pad.buttons));
        }
        fn valider(&mut self) {}
    }

    fn km(touches: &[u16], mbuttons: u8, mx: u32, my: u32, mw: u32) -> EtatKm {
        let mut e = EtatKm { mbuttons, mx, my, mw, ..EtatKm::default() };
        for &t in touches {
            e.keys[usize::from(t / 8)] |= 1 << (t % 8);
        }
        e
    }

    #[test]
    fn premier_paquet_sert_de_reference_pour_la_souris() {
        let mut inj = Injecteur::nouveau(Journal::default());
        inj.appliquer_km(&km(&[], 0, 1000, 2000, 360));
        assert!(inj.sortie().0.is_empty());
        inj.appliquer_km(&km(&[], 0, 1005, 1990, 480));
        assert_eq!(inj.sortie().0, ["dep 5 -10", "molette 120"]);
    }

    #[test]
    fn seuls_les_changements_sont_rejoues() {
        let mut inj = Injecteur::nouveau(Journal::default());
        inj.appliquer_km(&km(&[0x11, 0x148], 0x01, 0, 0, 0));
        inj.appliquer_km(&km(&[0x11, 0x148], 0x01, 0, 0, 0));
        inj.appliquer_km(&km(&[0x11], 0x03, 0, 0, 0));
        assert_eq!(
            inj.sortie().0,
            [
                "touche 0x11 true",
                "touche 0x148 true",
                "bouton 1 true",
                "touche 0x148 false",
                "bouton 2 true",
            ]
        );
    }

    #[test]
    fn compteurs_qui_rebouclent() {
        let mut inj = Injecteur::nouveau(Journal::default());
        inj.appliquer_km(&km(&[], 0, u32::MAX, 0, 0));
        inj.appliquer_km(&km(&[], 0, 2, 0, 0));
        assert_eq!(inj.sortie().0, ["dep 3 0"]);
    }

    #[test]
    fn relacher_tout_ne_bouge_pas_la_souris() {
        let mut inj = Injecteur::nouveau(Journal::default());
        inj.appliquer_km(&km(&[0x1E], 0x10, 50, 60, 0));
        inj.appliquer_pad(&EtatPad { buttons: 0x1000, ..EtatPad::default() });
        inj.relacher_tout();
        assert_eq!(
            inj.sortie().0,
            [
                "touche 0x1e true",
                "bouton 16 true",
                "pad 0x1000",
                "touche 0x1e false",
                "bouton 16 false",
                "pad 0x0",
            ]
        );
        // Deuxième appel : plus rien à relâcher.
        inj.relacher_tout();
        assert_eq!(inj.sortie().0.len(), 6);
    }
}
