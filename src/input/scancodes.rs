//! Conversion des scancodes SDL (positions USB HID) vers les scancodes PS/2 « set 1 » de
//! Windows, attendus par l'hôte (`SendInput` avec `KEYEVENTF_SCANCODE`).
//!
//! Un scancode désigne une **position physique** : la touche étiquetée « A » sur un clavier
//! AZERTY a le scancode du Q américain, et c'est bien ce que l'hôte doit rejouer (sa propre
//! disposition AZERTY la retraduira en « A »). C'est aussi ce que lisent les jeux.
//!
//! Indice envoyé : `scancode set 1 + 256` si la touche est « étendue » (préfixe E0).
//! Les valeurs suivent la table de Microsoft (« Keyboard scan code specification ») et ce
//! que rapportait l'ancien client Python (hook clavier bas niveau), pour deux cas ambigus :
//! - Verr. Num. = `0x45` étendu, Pause = `0x45` non étendu (convention Windows/AutoHotkey) ;
//! - Impr. écran = `0x37` étendu.

use sdl3::keyboard::Scancode;

/// Indice du bit « étendu » ajouté au scancode set 1.
const E0: u16 = 256;

/// Traduit un scancode SDL en indice de touche du paquet KM, ou `None` pour une touche que
/// l'hôte ne sait pas rejouer (touches multimédia exotiques, claviers spéciaux).
pub fn vers_set1(scancode: Scancode) -> Option<u16> {
    use Scancode as S;
    let code = match scancode {
        // Lettres (positions QWERTY).
        S::A => 0x1E,
        S::B => 0x30,
        S::C => 0x2E,
        S::D => 0x20,
        S::E => 0x12,
        S::F => 0x21,
        S::G => 0x22,
        S::H => 0x23,
        S::I => 0x17,
        S::J => 0x24,
        S::K => 0x25,
        S::L => 0x26,
        S::M => 0x32,
        S::N => 0x31,
        S::O => 0x18,
        S::P => 0x19,
        S::Q => 0x10,
        S::R => 0x13,
        S::S => 0x1F,
        S::T => 0x14,
        S::U => 0x16,
        S::V => 0x2F,
        S::W => 0x11,
        S::X => 0x2D,
        S::Y => 0x15,
        S::Z => 0x2C,

        // Rangée des chiffres.
        S::_1 => 0x02,
        S::_2 => 0x03,
        S::_3 => 0x04,
        S::_4 => 0x05,
        S::_5 => 0x06,
        S::_6 => 0x07,
        S::_7 => 0x08,
        S::_8 => 0x09,
        S::_9 => 0x0A,
        S::_0 => 0x0B,

        S::Return => 0x1C,
        S::Escape => 0x01,
        S::Backspace => 0x0E,
        S::Tab => 0x0F,
        S::Space => 0x39,
        S::Minus => 0x0C,
        S::Equals => 0x0D,
        S::LeftBracket => 0x1A,
        S::RightBracket => 0x1B,
        S::Backslash => 0x2B,
        // Touche « * µ » à gauche d'Entrée sur un clavier ISO : même code que Backslash.
        S::NonUsHash => 0x2B,
        S::Semicolon => 0x27,
        S::Apostrophe => 0x28,
        S::Grave => 0x29,
        S::Comma => 0x33,
        S::Period => 0x34,
        S::Slash => 0x35,
        S::CapsLock => 0x3A,
        // Touche « < > » à gauche du W sur un clavier AZERTY (ISO).
        S::NonUsBackslash => 0x56,

        // Touches de fonction.
        S::F1 => 0x3B,
        S::F2 => 0x3C,
        S::F3 => 0x3D,
        S::F4 => 0x3E,
        S::F5 => 0x3F,
        S::F6 => 0x40,
        S::F7 => 0x41,
        S::F8 => 0x42,
        S::F9 => 0x43,
        S::F10 => 0x44,
        S::F11 => 0x57,
        S::F12 => 0x58,
        S::F13 => 0x64,
        S::F14 => 0x65,
        S::F15 => 0x66,
        S::F16 => 0x67,
        S::F17 => 0x68,
        S::F18 => 0x69,
        S::F19 => 0x6A,
        S::F20 => 0x6B,
        S::F21 => 0x6C,
        S::F22 => 0x6D,
        S::F23 => 0x6E,
        S::F24 => 0x76,

        S::PrintScreen => E0 + 0x37,
        S::ScrollLock => 0x46,
        S::Pause => 0x45,

        // Bloc d'édition et flèches : toutes étendues.
        S::Insert => E0 + 0x52,
        S::Home => E0 + 0x47,
        S::PageUp => E0 + 0x49,
        S::Delete => E0 + 0x53,
        S::End => E0 + 0x4F,
        S::PageDown => E0 + 0x51,
        S::Right => E0 + 0x4D,
        S::Left => E0 + 0x4B,
        S::Down => E0 + 0x50,
        S::Up => E0 + 0x48,

        // Pavé numérique.
        S::NumLockClear => E0 + 0x45,
        S::KpDivide => E0 + 0x35,
        S::KpMultiply => 0x37,
        S::KpMinus => 0x4A,
        S::KpPlus => 0x4E,
        S::KpEnter => E0 + 0x1C,
        S::Kp1 => 0x4F,
        S::Kp2 => 0x50,
        S::Kp3 => 0x51,
        S::Kp4 => 0x4B,
        S::Kp5 => 0x4C,
        S::Kp6 => 0x4D,
        S::Kp7 => 0x47,
        S::Kp8 => 0x48,
        S::Kp9 => 0x49,
        S::Kp0 => 0x52,
        S::KpPeriod => 0x53,
        S::KpEquals => 0x59,

        // Modificateurs.
        S::LCtrl => 0x1D,
        S::LShift => 0x2A,
        S::LAlt => 0x38,
        S::LGui => E0 + 0x5B,
        S::RCtrl => E0 + 0x1D,
        S::RShift => 0x36,
        S::RAlt => E0 + 0x38,
        S::RGui => E0 + 0x5C,
        S::Application => E0 + 0x5D,

        // Claviers japonais / brésiliens.
        S::International1 => 0x73,
        S::International2 => 0x70,
        S::International3 => 0x7D,
        S::International4 => 0x79,
        S::International5 => 0x7B,

        // Multimédia courant.
        S::Mute => E0 + 0x20,
        S::VolumeUp => E0 + 0x30,
        S::VolumeDown => E0 + 0x2E,
        S::MediaPlayPause => E0 + 0x22,
        S::MediaStop => E0 + 0x24,
        S::MediaNextTrack => E0 + 0x19,
        S::MediaPreviousTrack => E0 + 0x10,

        _ => return None,
    };
    Some(code)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn touches_de_jeu_courantes() {
        // ZQSD sur AZERTY = positions W, A, S, D du QWERTY.
        assert_eq!(vers_set1(Scancode::W), Some(0x11));
        assert_eq!(vers_set1(Scancode::A), Some(0x1E));
        assert_eq!(vers_set1(Scancode::S), Some(0x1F));
        assert_eq!(vers_set1(Scancode::D), Some(0x20));
        assert_eq!(vers_set1(Scancode::Space), Some(0x39));
        assert_eq!(vers_set1(Scancode::Escape), Some(0x01));
        assert_eq!(vers_set1(Scancode::LShift), Some(0x2A));
        assert_eq!(vers_set1(Scancode::LCtrl), Some(0x1D));
        assert_eq!(vers_set1(Scancode::_1), Some(0x02));
        assert_eq!(vers_set1(Scancode::_0), Some(0x0B));
    }

    #[test]
    fn touches_etendues() {
        assert_eq!(vers_set1(Scancode::Up), Some(256 + 0x48));
        assert_eq!(vers_set1(Scancode::Down), Some(256 + 0x50));
        assert_eq!(vers_set1(Scancode::Left), Some(256 + 0x4B));
        assert_eq!(vers_set1(Scancode::Right), Some(256 + 0x4D));
        assert_eq!(vers_set1(Scancode::RCtrl), Some(256 + 0x1D));
        assert_eq!(vers_set1(Scancode::RAlt), Some(256 + 0x38));
        assert_eq!(vers_set1(Scancode::KpEnter), Some(256 + 0x1C));
        assert_eq!(vers_set1(Scancode::Delete), Some(256 + 0x53));
        assert_eq!(vers_set1(Scancode::LGui), Some(256 + 0x5B));
    }

    #[test]
    fn cas_ambigus_selon_la_convention_windows() {
        assert_eq!(vers_set1(Scancode::Pause), Some(0x45));
        assert_eq!(vers_set1(Scancode::NumLockClear), Some(256 + 0x45));
        assert_eq!(vers_set1(Scancode::PrintScreen), Some(256 + 0x37));
        // Même position physique côté Windows pour les deux variantes de la touche « \ ».
        assert_eq!(vers_set1(Scancode::NonUsHash), vers_set1(Scancode::Backslash));
        // La touche « < > » de l'AZERTY ne doit pas être perdue.
        assert_eq!(vers_set1(Scancode::NonUsBackslash), Some(0x56));
    }

    #[test]
    fn pas_de_collision_et_indices_valides() {
        // Toute la plage des scancodes SDL : chaque indice produit tient dans les 512 bits,
        // et deux touches différentes ne partagent jamais un indice (sauf le doublon voulu).
        let mut vus = std::collections::HashMap::new();
        for brut in 0..512 {
            let Some(scancode) = Scancode::from_i32(brut) else {
                continue;
            };
            let Some(indice) = vers_set1(scancode) else {
                continue;
            };
            assert!(indice < 512, "{scancode:?} -> {indice}");
            if let Some(autre) = vus.insert(indice, scancode) {
                let doublon_voulu = [autre, scancode].contains(&Scancode::NonUsHash);
                assert!(doublon_voulu, "{autre:?} et {scancode:?} -> {indice:#x}");
            }
        }
        assert!(vus.len() > 100, "table trop courte : {}", vus.len());
    }

    #[test]
    fn touche_inconnue() {
        assert_eq!(vers_set1(Scancode::Unknown), None);
        assert_eq!(vers_set1(Scancode::AcBookmarks), None);
    }
}
