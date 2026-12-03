//! Décodage des paquets « CG » (manette) et « KM » (clavier + souris), format figé de
//! CLAUDE.md, identique à `host/protocol.py`. Tout en little-endian, `VERSION = 1`.

/// Version du protocole d'entrées.
pub const VERSION: u8 = 1;
const TAILLE_PAD: usize = 19;
const TAILLE_KM: usize = 84;

/// État complet d'une manette, convention XInput.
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
    pub keys: [u8; 64],
    /// bit0 gauche, bit1 droit, bit2 milieu, bit3 X1, bit4 X2.
    pub mbuttons: u8,
    /// Compteurs cumulés (déplacement X, Y, molette en unités de 120), modulo 2^32.
    pub mx: u32,
    pub my: u32,
    pub mw: u32,
}

impl Default for EtatKm {
    fn default() -> Self {
        Self { keys: [0; 64], mbuttons: 0, mx: 0, my: 0, mw: 0 }
    }
}

/// Paquet d'entrées décodé.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Paquet {
    Pad { seq: u32, etat: EtatPad },
    Km { seq: u32, etat: EtatKm },
}

fn u16_le(o: &[u8], i: usize) -> u16 {
    u16::from_le_bytes([o[i], o[i + 1]])
}

fn i16_le(o: &[u8], i: usize) -> i16 {
    i16::from_le_bytes([o[i], o[i + 1]])
}

fn u32_le(o: &[u8], i: usize) -> u32 {
    u32::from_le_bytes([o[i], o[i + 1], o[i + 2], o[i + 3]])
}

/// Décode un datagramme, ou `None` s'il n'est pas un paquet d'entrées valide.
pub fn decoder(o: &[u8]) -> Option<Paquet> {
    if o.len() < 3 || o[2] != VERSION {
        return None;
    }
    match (&o[0..2], o.len()) {
        (b"CG", TAILLE_PAD) => Some(Paquet::Pad {
            seq: u32_le(o, 3),
            etat: EtatPad {
                buttons: u16_le(o, 7),
                lx: i16_le(o, 9),
                ly: i16_le(o, 11),
                rx: i16_le(o, 13),
                ry: i16_le(o, 15),
                lt: o[17],
                rt: o[18],
            },
        }),
        (b"KM", TAILLE_KM) => {
            let mut keys = [0u8; 64];
            keys.copy_from_slice(&o[7..71]);
            Some(Paquet::Km {
                seq: u32_le(o, 3),
                etat: EtatKm {
                    keys,
                    mbuttons: o[71],
                    mx: u32_le(o, 72),
                    my: u32_le(o, 76),
                    mw: u32_le(o, 80),
                },
            })
        }
        _ => None,
    }
}

/// Vrai si `a` est plus récent que `b` (compteur 32 bits qui reboucle).
pub fn seq_plus_recent(a: u32, b: u32) -> bool {
    a != b && a.wrapping_sub(b) < 0x8000_0000
}

/// Recul de `seq` au-delà duquel on considère que l'émetteur a redémarré (il repart de 1)
/// plutôt qu'un paquet arrivé en retard : à 250 Hz, 1000 paquets = 4 s, bien plus que tout
/// désordre réseau réel.
const RECUL_REDEMARRAGE: u32 = 1000;

/// Vrai si le paquet `seq` doit être appliqué après `ancien` : plus récent, ou recul si grand
/// qu'il ne peut venir que d'un player relancé (sinon ce dernier serait ignoré tant que
/// l'ancien numéro n'est pas rattrapé).
pub fn seq_acceptable(seq: u32, ancien: u32) -> bool {
    seq_plus_recent(seq, ancien) || ancien.wrapping_sub(seq) > RECUL_REDEMARRAGE
}

/// Différence signée entre deux compteurs cumulés 32 bits.
pub fn delta32(nouveau: u32, ancien: u32) -> i32 {
    nouveau.wrapping_sub(ancien) as i32
}

#[cfg(test)]
mod tests {
    use super::*;

    fn octets(hex: &str) -> Vec<u8> {
        (0..hex.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap_or(0))
            .collect()
    }

    #[test]
    fn pad_produit_par_protocol_py() {
        // P.pack_pad(0x01020304, 0x9013, -32768, 32767, 1, -2, 255, 7)
        let p = decoder(&octets("4347010403020113900080ff7f0100feffff07"));
        let attendu =
            EtatPad { buttons: 0x9013, lx: -32768, ly: 32767, rx: 1, ry: -2, lt: 255, rt: 7 };
        assert_eq!(p, Some(Paquet::Pad { seq: 0x0102_0304, etat: attendu }));
    }

    #[test]
    fn km_produit_par_protocol_py() {
        // keys avec 0x1E et 256+0x48 ; P.pack_km(0xFFFFFFFF + 5, keys, 0b10101, -3, 70000, -120)
        let hex = "4b4d01040000000000004000000000000000000000000000000000000000000000000000\
                   000000000000000000000000010000000000000000000000000000000000000000000015\
                   fdffffff7011010088ffffff";
        let Some(Paquet::Km { seq, etat }) = decoder(&octets(hex)) else {
            panic!("KM non reconnu");
        };
        assert_eq!(seq, 4);
        assert_eq!(etat.keys[0x1E / 8], 1 << (0x1E % 8));
        assert_eq!(etat.keys[(256 + 0x48) / 8], 1 << ((256 + 0x48) % 8));
        assert_eq!(etat.mbuttons, 0b10101);
        assert_eq!(delta32(etat.mx, 0), -3);
        assert_eq!(etat.my, 70_000);
        assert_eq!(delta32(etat.mw, 0), -120);
    }

    #[test]
    fn paquets_invalides() {
        assert_eq!(decoder(b""), None);
        assert_eq!(decoder(b"CG"), None);
        let mut pad = octets("4347010403020113900080ff7f0100feffff07");
        pad[2] = 2; // mauvaise version
        assert_eq!(decoder(&pad), None);
        pad[2] = 1;
        pad.push(0); // mauvaise taille
        assert_eq!(decoder(&pad), None);
        assert_eq!(decoder(&[b'O', b'F', 1, 0, 0]), None);
    }

    #[test]
    fn numeros_de_sequence() {
        assert!(seq_plus_recent(2, 1));
        assert!(!seq_plus_recent(1, 2));
        assert!(!seq_plus_recent(5, 5));
        assert!(seq_plus_recent(3, u32::MAX - 2)); // rebouclage
        assert_eq!(delta32(1, u32::MAX), 2);
        // Retard réseau : ignoré. Player relancé (seq repart de 1) : accepté.
        assert!(!seq_acceptable(99, 100));
        assert!(seq_acceptable(1, 190_000));
        assert!(seq_acceptable(101, 100));
        assert_eq!(delta32(u32::MAX, 1), -2);
    }
}
