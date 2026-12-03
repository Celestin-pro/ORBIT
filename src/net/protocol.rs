//! Paquets d'entrées « CG » (manette) et « KM » (clavier + souris), portable -> fixe:5001.
//!
//! Format **figé** (CLAUDE.md, règle 7), identique à `host/protocol.py` : tout en
//! little-endian, `VERSION = 1`. Chaque paquet transporte un **état complet**, jamais un
//! événement : un paquet perdu est corrigé par le suivant, aucune touche ne reste coincée.
//!
//! Les tests comparent l'encodage, octet par octet, à des vecteurs produits par
//! `host/protocol.py` (`pack_pad` / `pack_km`).

/// Version du protocole d'entrées.
pub const VERSION: u8 = 1;

/// Taille d'un paquet manette « CG ».
pub const TAILLE_PAD: usize = 19;

/// Taille d'un paquet clavier + souris « KM ».
pub const TAILLE_KM: usize = 84;

/// Nombre d'octets du tableau de touches : 512 bits.
pub const OCTETS_TOUCHES: usize = 64;

/// Boutons de la manette, bits XInput (`XINPUT_GAMEPAD_*`).
pub mod bouton_pad {
    pub const DPAD_UP: u16 = 0x0001;
    pub const DPAD_DOWN: u16 = 0x0002;
    pub const DPAD_LEFT: u16 = 0x0004;
    pub const DPAD_RIGHT: u16 = 0x0008;
    pub const START: u16 = 0x0010;
    pub const BACK: u16 = 0x0020;
    pub const LEFT_THUMB: u16 = 0x0040;
    pub const RIGHT_THUMB: u16 = 0x0080;
    pub const LEFT_SHOULDER: u16 = 0x0100;
    pub const RIGHT_SHOULDER: u16 = 0x0200;
    pub const GUIDE: u16 = 0x0400;
    pub const A: u16 = 0x1000;
    pub const B: u16 = 0x2000;
    pub const X: u16 = 0x4000;
    pub const Y: u16 = 0x8000;
}

/// Boutons de la souris (champ `mbuttons`).
pub mod bouton_souris {
    pub const GAUCHE: u8 = 0x01;
    pub const DROIT: u8 = 0x02;
    pub const MILIEU: u8 = 0x04;
    pub const X1: u8 = 0x08;
    pub const X2: u8 = 0x10;
}

/// État complet d'une manette, convention XInput (Y vers le haut = positif).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct EtatPad {
    pub buttons: u16,
    pub lx: i16,
    pub ly: i16,
    pub rx: i16,
    pub ry: i16,
    pub lt: u8,
    pub rt: u8,
}

/// État complet du clavier et de la souris.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EtatKm {
    /// Bit `i` = touche enfoncée, `i = scancode set 1 + 256 si étendue (E0)`.
    pub keys: [u8; OCTETS_TOUCHES],
    /// Boutons de la souris (voir [`bouton_souris`]).
    pub mbuttons: u8,
    /// Compteurs **cumulés** depuis le démarrage, modulo 2^32 : déplacement X, Y, et molette
    /// en unités de 120. L'hôte applique la différence avec le dernier paquet reçu.
    pub mx: u32,
    pub my: u32,
    pub mw: u32,
}

impl Default for EtatKm {
    fn default() -> Self {
        Self { keys: [0; OCTETS_TOUCHES], mbuttons: 0, mx: 0, my: 0, mw: 0 }
    }
}

impl EtatKm {
    /// Enfonce ou relâche la touche d'indice `index` (0..512). Un indice hors limites est
    /// ignoré : il ne peut venir que d'une table de scancodes erronée.
    pub fn regler_touche(&mut self, index: u16, enfoncee: bool) {
        let index = usize::from(index);
        let Some(octet) = self.keys.get_mut(index / 8) else {
            return;
        };
        let masque = 1u8 << (index % 8);
        if enfoncee {
            *octet |= masque;
        } else {
            *octet &= !masque;
        }
    }

    /// Vrai si la touche d'indice `index` est enfoncée (utilisé par les tests).
    #[cfg(test)]
    pub fn touche(&self, index: u16) -> bool {
        let index = usize::from(index);
        self.keys.get(index / 8).is_some_and(|octet| octet & (1 << (index % 8)) != 0)
    }

    /// Relâche toutes les touches et tous les boutons. Les compteurs ne bougent pas : l'hôte
    /// ne doit voir aucun déplacement fantôme.
    pub fn relacher_tout(&mut self) {
        self.keys = [0; OCTETS_TOUCHES];
        self.mbuttons = 0;
    }
}

/// Encode un paquet manette « CG » (19 octets).
pub fn encoder_pad(seq: u32, pad: &EtatPad) -> [u8; TAILLE_PAD] {
    let mut p = [0u8; TAILLE_PAD];
    p[0..2].copy_from_slice(b"CG");
    p[2] = VERSION;
    p[3..7].copy_from_slice(&seq.to_le_bytes());
    p[7..9].copy_from_slice(&pad.buttons.to_le_bytes());
    p[9..11].copy_from_slice(&pad.lx.to_le_bytes());
    p[11..13].copy_from_slice(&pad.ly.to_le_bytes());
    p[13..15].copy_from_slice(&pad.rx.to_le_bytes());
    p[15..17].copy_from_slice(&pad.ry.to_le_bytes());
    p[17] = pad.lt;
    p[18] = pad.rt;
    p
}

/// Encode un paquet clavier + souris « KM » (84 octets).
pub fn encoder_km(seq: u32, km: &EtatKm) -> [u8; TAILLE_KM] {
    let mut p = [0u8; TAILLE_KM];
    p[0..2].copy_from_slice(b"KM");
    p[2] = VERSION;
    p[3..7].copy_from_slice(&seq.to_le_bytes());
    p[7..71].copy_from_slice(&km.keys);
    p[71] = km.mbuttons;
    p[72..76].copy_from_slice(&km.mx.to_le_bytes());
    p[76..80].copy_from_slice(&km.my.to_le_bytes());
    p[80..84].copy_from_slice(&km.mw.to_le_bytes());
    p
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(octets: &[u8]) -> String {
        octets.iter().map(|o| format!("{o:02x}")).collect()
    }

    #[test]
    fn pad_identique_a_protocol_py() {
        // python : P.pack_pad(0x01020304, 0x9013, -32768, 32767, 1, -2, 255, 7).hex()
        let pad = EtatPad { buttons: 0x9013, lx: -32768, ly: 32767, rx: 1, ry: -2, lt: 255, rt: 7 };
        assert_eq!(hex(&encoder_pad(0x0102_0304, &pad)), "4347010403020113900080ff7f0100feffff07");
    }

    #[test]
    fn km_identique_a_protocol_py() {
        // python : keys avec les bits 0x1E (A) et 256+0x48 (flèche haut) ;
        // P.pack_km(0xFFFFFFFF + 5, keys, 0b10101, -3, 70000, -120).hex()
        let mut km = EtatKm::default();
        km.regler_touche(0x1E, true);
        km.regler_touche(256 + 0x48, true);
        km.mbuttons = 0b10101;
        km.mx = (-3i32) as u32;
        km.my = 70_000;
        km.mw = (-120i32) as u32;
        let seq = 0xFFFF_FFFFu32.wrapping_add(5);
        let attendu = "4b4d01040000000000004000000000000000000000000000000000000000000000000000\
                       000000000000000000000000010000000000000000000000000000000000000000000015\
                       fdffffff7011010088ffffff";
        assert_eq!(hex(&encoder_km(seq, &km)), attendu);
    }

    #[test]
    fn relacher_tout_garde_les_compteurs() {
        let mut km = EtatKm::default();
        km.regler_touche(511, true);
        km.mbuttons = bouton_souris::GAUCHE;
        km.mx = 42;
        km.mw = 120;
        assert!(km.touche(511));
        km.relacher_tout();
        assert!(!km.touche(511));
        assert_eq!(km.mbuttons, 0);
        assert_eq!((km.mx, km.mw), (42, 120));
    }

    #[test]
    fn indice_hors_limites_ignore() {
        let mut km = EtatKm::default();
        km.regler_touche(512, true);
        km.regler_touche(u16::MAX, true);
        assert_eq!(km, EtatKm::default());
        assert!(!km.touche(600));
    }
}
