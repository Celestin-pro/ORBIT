//! État des entrées à envoyer à l'hôte, mis à jour par le thread principal (événements SDL)
//! et lu par le thread d'envoi.
//!
//! Tout ici est pur (aucun appel SDL) : les événements arrivent déjà décodés, ce qui rend
//! les conversions testables sans fenêtre ni manette.

use sdl3::gamepad::{Axis, Button};
use sdl3::keyboard::Scancode;
use sdl3::mouse::MouseButton;

use crate::input::scancodes::vers_set1;
use crate::net::protocol::{EtatKm, EtatPad, bouton_pad, bouton_souris};

/// Unités de molette Windows par cran (`WHEEL_DELTA`).
const UNITES_PAR_CRAN: f64 = 120.0;

/// État complet partagé entre le thread principal et le thread d'envoi.
#[derive(Debug, Clone, Default)]
pub struct EtatEntrees {
    /// Vrai quand les entrées partent à l'hôte : fenêtre au premier plan **et** capture
    /// demandée (Ctrl+Alt+Shift+Z). Sinon tout est relâché et rien ne bouge.
    pub actif: bool,
    pub km: EtatKm,
    pub pad: EtatPad,
    /// Restes fractionnaires du déplacement et de la molette : SDL rapporte des flottants
    /// (mise à l'échelle, molettes fines), le protocole des entiers. Rien n'est perdu.
    reste_x: f64,
    reste_y: f64,
    reste_molette: f64,
}

impl EtatEntrees {
    /// Active ou désactive l'envoi. En désactivant, tout est relâché (touches, boutons,
    /// manette) ; les compteurs de souris restent tels quels.
    pub fn regler_actif(&mut self, actif: bool) {
        if !actif {
            self.km.relacher_tout();
            self.pad = EtatPad::default();
            self.reste_x = 0.0;
            self.reste_y = 0.0;
            self.reste_molette = 0.0;
        }
        self.actif = actif;
    }

    /// Touche enfoncée ou relâchée. Ignorée si la capture est inactive ou si la touche n'a
    /// pas d'équivalent set 1.
    pub fn touche(&mut self, scancode: Scancode, enfoncee: bool) {
        if !self.actif && enfoncee {
            return;
        }
        if let Some(indice) = vers_set1(scancode) {
            self.km.regler_touche(indice, enfoncee);
        }
    }

    /// Bouton de souris enfoncé ou relâché.
    pub fn bouton_souris(&mut self, bouton: MouseButton, enfonce: bool) {
        if !self.actif && enfonce {
            return;
        }
        let bit = match bouton {
            MouseButton::Left => bouton_souris::GAUCHE,
            MouseButton::Right => bouton_souris::DROIT,
            MouseButton::Middle => bouton_souris::MILIEU,
            MouseButton::X1 => bouton_souris::X1,
            MouseButton::X2 => bouton_souris::X2,
            MouseButton::Unknown => return,
        };
        if enfonce {
            self.km.mbuttons |= bit;
        } else {
            self.km.mbuttons &= !bit;
        }
    }

    /// Déplacement relatif de la souris, en pixels (flottants SDL).
    pub fn mouvement_souris(&mut self, dx: f32, dy: f32) {
        if !self.actif {
            return;
        }
        let pas_x = prendre_entier(&mut self.reste_x, f64::from(dx));
        let pas_y = prendre_entier(&mut self.reste_y, f64::from(dy));
        self.km.mx = self.km.mx.wrapping_add_signed(pas_x);
        self.km.my = self.km.my.wrapping_add_signed(pas_y);
    }

    /// Molette verticale en crans (positif = vers l'avant, comme Windows), déjà corrigée du
    /// sens « inversé » éventuel de SDL.
    pub fn molette(&mut self, crans: f32) {
        if !self.actif {
            return;
        }
        let unites = prendre_entier(&mut self.reste_molette, f64::from(crans) * UNITES_PAR_CRAN);
        self.km.mw = self.km.mw.wrapping_add_signed(unites);
    }

    /// Remplace l'état de la manette (lu en entier sur la manette SDL). Ignoré si inactif.
    pub fn regler_pad(&mut self, pad: EtatPad) {
        if self.actif {
            self.pad = pad;
        }
    }
}

/// Ajoute `valeur` au reste accumulé et en retire la partie entière (vers zéro).
fn prendre_entier(reste: &mut f64, valeur: f64) -> i32 {
    if !valeur.is_finite() {
        return 0;
    }
    *reste += valeur;
    let entier = reste.trunc().clamp(f64::from(i32::MIN), f64::from(i32::MAX));
    *reste -= entier;
    entier as i32
}

/// Bit XInput d'un bouton SDL, selon la disposition standard (South = A, etc.).
pub fn bit_xinput(bouton: Button) -> Option<u16> {
    use bouton_pad as b;
    Some(match bouton {
        Button::South => b::A,
        Button::East => b::B,
        Button::West => b::X,
        Button::North => b::Y,
        Button::Back => b::BACK,
        Button::Guide => b::GUIDE,
        Button::Start => b::START,
        Button::LeftStick => b::LEFT_THUMB,
        Button::RightStick => b::RIGHT_THUMB,
        Button::LeftShoulder => b::LEFT_SHOULDER,
        Button::RightShoulder => b::RIGHT_SHOULDER,
        Button::DPadUp => b::DPAD_UP,
        Button::DPadDown => b::DPAD_DOWN,
        Button::DPadLeft => b::DPAD_LEFT,
        Button::DPadRight => b::DPAD_RIGHT,
        _ => return None,
    })
}

/// Boutons SDL transmis à l'hôte (ceux qui ont un équivalent XInput).
///
/// Le bouton Accueil (`Guide`) n'en fait pas partie : il est réservé au retour à l'accueil
/// ORBIT (voir `retour_accueil.rs`) et n'est jamais envoyé à l'hôte, où il ouvrirait la
/// Xbox Game Bar par-dessus le jeu.
pub const BOUTONS_TRANSMIS: [Button; 14] = [
    Button::South,
    Button::East,
    Button::West,
    Button::North,
    Button::Back,
    Button::Start,
    Button::LeftStick,
    Button::RightStick,
    Button::LeftShoulder,
    Button::RightShoulder,
    Button::DPadUp,
    Button::DPadDown,
    Button::DPadLeft,
    Button::DPadRight,
];

/// Axe vertical SDL (bas = positif) vers XInput (haut = positif) : `-y - 1`, qui envoie
/// exactement -32768..32767 sur 32767..-32768 sans débordement.
pub fn inverser_y(y: i16) -> i16 {
    -1 - y
}

/// Gâchette SDL (0..32767) vers XInput (0..255).
pub fn gachette(valeur: i16) -> u8 {
    let v = i32::from(valeur.max(0));
    // Arrondi au plus proche : 32767 -> 255, 0 -> 0.
    ((v * 255 + 16_383) / 32_767) as u8
}

/// Construit l'état XInput à partir d'une fonction qui lit la manette SDL (boutons, axes).
pub fn lire_pad(bouton: impl Fn(Button) -> bool, axe: impl Fn(Axis) -> i16) -> EtatPad {
    let mut buttons = 0u16;
    for b in BOUTONS_TRANSMIS {
        if bouton(b) {
            buttons |= bit_xinput(b).unwrap_or(0);
        }
    }
    EtatPad {
        buttons,
        lx: axe(Axis::LeftX),
        ly: inverser_y(axe(Axis::LeftY)),
        rx: axe(Axis::RightX),
        ry: inverser_y(axe(Axis::RightY)),
        lt: gachette(axe(Axis::TriggerLeft)),
        rt: gachette(axe(Axis::TriggerRight)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn actif() -> EtatEntrees {
        let mut e = EtatEntrees::default();
        e.regler_actif(true);
        e
    }

    #[test]
    fn inactif_rien_ne_part() {
        let mut e = EtatEntrees::default();
        e.touche(Scancode::W, true);
        e.bouton_souris(MouseButton::Left, true);
        e.mouvement_souris(10.0, 10.0);
        e.molette(1.0);
        e.regler_pad(EtatPad { buttons: 1, ..EtatPad::default() });
        assert_eq!(e.km, EtatKm::default());
        assert_eq!(e.pad, EtatPad::default());
    }

    #[test]
    fn perte_du_focus_relache_tout_sans_toucher_aux_compteurs() {
        let mut e = actif();
        e.touche(Scancode::W, true);
        e.bouton_souris(MouseButton::Right, true);
        e.mouvement_souris(5.0, -3.0);
        e.regler_pad(EtatPad { buttons: bouton_pad::A, lt: 200, ..EtatPad::default() });
        e.regler_actif(false);
        assert!(!e.km.touche(0x11));
        assert_eq!(e.km.mbuttons, 0);
        assert_eq!(e.pad, EtatPad::default());
        assert_eq!(e.km.mx, 5);
        assert_eq!(e.km.my, (-3i32) as u32);
    }

    #[test]
    fn un_relachement_passe_meme_inactif() {
        // Une touche relâchée après la perte de capture ne doit jamais rester enfoncée.
        let mut e = actif();
        e.touche(Scancode::A, true);
        e.actif = false; // simulation : seul le drapeau change
        e.touche(Scancode::A, false);
        assert!(!e.km.touche(0x1E));
    }

    #[test]
    fn touches_et_boutons() {
        let mut e = actif();
        e.touche(Scancode::Up, true);
        assert!(e.km.touche(256 + 0x48));
        e.touche(Scancode::Up, false);
        assert!(!e.km.touche(256 + 0x48));
        e.bouton_souris(MouseButton::X2, true);
        e.bouton_souris(MouseButton::Left, true);
        assert_eq!(e.km.mbuttons, bouton_souris::X2 | bouton_souris::GAUCHE);
        e.bouton_souris(MouseButton::X2, false);
        assert_eq!(e.km.mbuttons, bouton_souris::GAUCHE);
    }

    #[test]
    fn fractions_de_pixel_cumulees() {
        let mut e = actif();
        for _ in 0..4 {
            e.mouvement_souris(0.5, -0.25);
        }
        assert_eq!(e.km.mx, 2);
        assert_eq!(e.km.my, (-1i32) as u32);
    }

    #[test]
    fn compteurs_modulo_2_32() {
        let mut e = actif();
        e.km.mx = u32::MAX;
        e.mouvement_souris(2.0, 0.0);
        assert_eq!(e.km.mx, 1);
        e.mouvement_souris(-3.0, 0.0);
        assert_eq!(e.km.mx, u32::MAX - 1);
    }

    #[test]
    fn molette_en_unites_de_120() {
        let mut e = actif();
        e.molette(1.0);
        assert_eq!(e.km.mw, 120);
        e.molette(-2.0);
        assert_eq!(e.km.mw, (-120i32) as u32);
        e.molette(0.5);
        e.molette(0.5);
        assert_eq!(e.km.mw, 0);
    }

    #[test]
    fn axes_xinput() {
        assert_eq!(inverser_y(0), -1);
        assert_eq!(inverser_y(-32768), 32767);
        assert_eq!(inverser_y(32767), -32768);
        assert_eq!(gachette(0), 0);
        assert_eq!(gachette(-5), 0);
        assert_eq!(gachette(32767), 255);
        assert_eq!(gachette(16384), 128);
    }

    #[test]
    fn lecture_complete_d_une_manette() {
        let pad = lire_pad(
            |b| matches!(b, Button::South | Button::DPadLeft | Button::Guide),
            |a| match a {
                Axis::LeftX => 1000,
                Axis::LeftY => -32768, // stick gauche poussé vers le haut
                Axis::RightX => -2,
                Axis::RightY => 32767,
                Axis::TriggerLeft => 32767,
                Axis::TriggerRight => 0,
            },
        );
        // Le bouton Accueil est réservé à ORBIT : il n'apparaît pas dans le paquet.
        assert_eq!(pad.buttons, bouton_pad::A | bouton_pad::DPAD_LEFT);
        assert_eq!((pad.lx, pad.ly), (1000, 32767));
        assert_eq!((pad.rx, pad.ry), (-2, -32768));
        assert_eq!((pad.lt, pad.rt), (255, 0));
    }

    #[test]
    fn tous_les_boutons_transmis_ont_un_bit_distinct() {
        let mut cumul = 0u16;
        for b in BOUTONS_TRANSMIS {
            let bit = bit_xinput(b).unwrap_or(0);
            assert_ne!(bit, 0, "{b:?}");
            assert_eq!(cumul & bit, 0, "{b:?}");
            cumul |= bit;
        }
    }
}
