//! Sortie Windows : `SendInput` pour le clavier et la souris, manette Xbox 360 virtuelle par
//! le pilote ViGEmBus.
//!
//! Les touches sont injectées par **scancode** : les jeux (DirectInput, Raw Input) les voient
//! comme un vrai clavier, et la disposition AZERTY du PC fixe s'applique normalement.
//!
//! Limite de Windows : un programme lancé sans droits admin ne peut pas injecter d'entrées
//! dans une fenêtre lancée en administrateur.

use vigem_client::{Client, TargetId, XButtons, XGamepad, Xbox360Wired};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBD_EVENT_FLAGS, KEYBDINPUT,
    KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, KEYEVENTF_SCANCODE, MOUSE_EVENT_FLAGS,
    MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP,
    MOUSEEVENTF_MOVE, MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_WHEEL,
    MOUSEEVENTF_XDOWN, MOUSEEVENTF_XUP, MOUSEINPUT, SendInput, VIRTUAL_KEY,
};

use crate::injection::Sortie;
use crate::paquets::EtatPad;

/// `XBUTTON1` / `XBUTTON2` dans `mouseData`.
const XBUTTON1: u32 = 1;
const XBUTTON2: u32 = 2;

/// État de la manette virtuelle.
enum Manette {
    /// Pas encore branchée : on attend un premier appui pour ne pas créer une manette fantôme
    /// quand le portable n'en a pas.
    EnAttente,
    Branchee(Xbox360Wired<Client>),
    /// Pilote ViGEmBus absent ou en erreur : clavier et souris seulement.
    Indisponible,
}

/// Sortie vers le système Windows.
pub struct SortieWindows {
    entrees: Vec<INPUT>,
    manette: Manette,
}

impl SortieWindows {
    pub fn nouvelle() -> Self {
        Self { entrees: Vec::with_capacity(32), manette: Manette::EnAttente }
    }

    fn souris(&mut self, dx: i32, dy: i32, data: u32, flags: MOUSE_EVENT_FLAGS) {
        self.entrees.push(INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 {
                mi: MOUSEINPUT { dx, dy, mouseData: data, dwFlags: flags, time: 0, dwExtraInfo: 0 },
            },
        });
    }

    /// Branche la manette virtuelle au premier besoin.
    fn brancher(&mut self) {
        let resultat = Client::connect().and_then(|client| {
            let mut cible = Xbox360Wired::new(client, TargetId::XBOX360_WIRED);
            cible.plugin()?;
            cible.wait_ready()?;
            Ok(cible)
        });
        self.manette = match resultat {
            Ok(cible) => {
                log::info!("Manette Xbox 360 virtuelle branchée (ViGEmBus).");
                Manette::Branchee(cible)
            }
            Err(erreur) => {
                log::warn!(
                    "Manette virtuelle impossible ({erreur:?}) : installez le pilote ViGEmBus \
                     (une fois, en administrateur). Clavier et souris restent actifs."
                );
                Manette::Indisponible
            }
        };
    }
}

impl Sortie for SortieWindows {
    fn touche(&mut self, index: u16, enfoncee: bool) {
        let mut flags = KEYEVENTF_SCANCODE;
        if index >= 256 {
            flags |= KEYEVENTF_EXTENDEDKEY;
        }
        if !enfoncee {
            flags |= KEYEVENTF_KEYUP;
        }
        self.entrees.push(INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VIRTUAL_KEY(0),
                    wScan: index & 0xFF,
                    dwFlags: KEYBD_EVENT_FLAGS(flags.0),
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        });
    }

    fn bouton(&mut self, bit: u8, enfonce: bool) {
        let (bas, haut, data) = match bit {
            0x01 => (MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, 0),
            0x02 => (MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, 0),
            0x04 => (MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP, 0),
            0x08 => (MOUSEEVENTF_XDOWN, MOUSEEVENTF_XUP, XBUTTON1),
            0x10 => (MOUSEEVENTF_XDOWN, MOUSEEVENTF_XUP, XBUTTON2),
            _ => return,
        };
        self.souris(0, 0, data, if enfonce { bas } else { haut });
    }

    fn deplacement(&mut self, dx: i32, dy: i32) {
        self.souris(dx, dy, 0, MOUSEEVENTF_MOVE);
    }

    fn molette(&mut self, unites: i32) {
        // mouseData est un DWORD qui porte une valeur signée.
        self.souris(0, 0, unites as u32, MOUSEEVENTF_WHEEL);
    }

    fn manette(&mut self, pad: &EtatPad) {
        if matches!(self.manette, Manette::EnAttente) {
            if *pad == EtatPad::default() {
                return;
            }
            self.brancher();
        }
        if let Manette::Branchee(cible) = &mut self.manette {
            let rapport = XGamepad {
                buttons: XButtons { raw: pad.buttons },
                left_trigger: pad.lt,
                right_trigger: pad.rt,
                thumb_lx: pad.lx,
                thumb_ly: pad.ly,
                thumb_rx: pad.rx,
                thumb_ry: pad.ry,
            };
            if let Err(erreur) = cible.update(&rapport) {
                log::warn!("Manette virtuelle : mise à jour refusée ({erreur:?})");
            }
        }
    }

    fn valider(&mut self) {
        if self.entrees.is_empty() {
            return;
        }
        // SAFETY: `entrees` est une tranche valide d'INPUT entièrement initialisés, et la
        // taille passée est celle de la structure, comme l'exige SendInput.
        let envoyees = unsafe { SendInput(&self.entrees, size_of::<INPUT>() as i32) };
        if envoyees as usize != self.entrees.len() {
            // Typiquement : fenêtre au premier plan lancée en administrateur (UIPI), ou
            // bureau sécurisé (UAC, écran de verrouillage).
            log::debug!("SendInput : {envoyees}/{} entrées acceptées", self.entrees.len());
        }
        self.entrees.clear();
    }
}
