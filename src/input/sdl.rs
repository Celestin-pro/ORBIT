//! Raccord entre les événements SDL3 du thread principal et l'état des entrées.
//!
//! `main.rs` ne fait que transmettre les événements et signaler le focus et le raccourci de
//! capture ; tout le reste (souris relative, manette ouverte, thread d'envoi) vit ici.

use std::net::SocketAddr;
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result};
use sdl3::GamepadSubsystem;
use sdl3::event::Event;
use sdl3::gamepad::Gamepad;
use sdl3::mouse::{MouseUtil, MouseWheelDirection};
use sdl3::video::Window;

use crate::input::capture::{EtatEntrees, lire_pad};
use crate::input::sender::{EtatPartage, InputSender, verrouiller};
use crate::net::protocol::EtatPad;

/// Entrées du player : capture locale + envoi à l'hôte.
pub struct Entrees {
    etat: EtatPartage,
    envoi: InputSender,
    souris: MouseUtil,
    manettes: Option<GamepadSubsystem>,
    manette: Option<Gamepad>,
    /// La fenêtre a le focus clavier.
    focus: bool,
    /// Capture demandée par l'utilisateur (Ctrl+Alt+Shift+Z) ; vraie au démarrage.
    demandee: bool,
}

impl Entrees {
    /// Démarre l'envoi vers `destination`. La manette est facultative : si le sous-système
    /// manque, clavier et souris fonctionnent quand même.
    pub fn demarrer(sdl: &sdl3::Sdl, destination: SocketAddr) -> Result<Self> {
        let etat: EtatPartage = Arc::new(Mutex::new(EtatEntrees::default()));
        let envoi = InputSender::demarrer(destination, Arc::clone(&etat))
            .context("ouverture du socket des entrées")?;
        let manettes = match sdl.gamepad() {
            Ok(sous_systeme) => Some(sous_systeme),
            Err(erreur) => {
                log::warn!("Manettes indisponibles ({erreur}) : clavier et souris seulement.");
                None
            }
        };
        let mut entrees = Self {
            etat,
            envoi,
            souris: sdl.mouse(),
            manettes,
            manette: None,
            focus: false,
            demandee: true,
        };
        entrees.ouvrir_une_manette();
        Ok(entrees)
    }

    /// Vrai quand les entrées partent à l'hôte.
    pub fn capture_active(&self) -> bool {
        self.focus && self.demandee
    }

    /// Ctrl+Alt+Shift+Z : libère ou reprend la souris (et le clavier).
    pub fn basculer_capture(&mut self, fenetre: &mut Window) {
        self.demandee = !self.demandee;
        self.appliquer(fenetre);
        log::info!(
            "Capture des entrées : {}",
            if self.demandee { "reprise" } else { "libérée (Ctrl+Alt+Shift+Z pour reprendre)" }
        );
    }

    /// Focus clavier de la fenêtre gagné ou perdu.
    pub fn regler_focus(&mut self, fenetre: &mut Window, focus: bool) {
        self.focus = focus;
        self.appliquer(fenetre);
    }

    /// Met la souris relative, la saisie du clavier et l'état partagé en accord avec
    /// `capture_active()`.
    fn appliquer(&mut self, fenetre: &mut Window) {
        let actif = self.capture_active();
        // Souris relative : curseur caché et bloqué, déplacements bruts (comme un jeu).
        self.souris.set_relative_mouse_mode(fenetre, actif);
        // Saisie du clavier : Alt+Tab, touche Windows... partent à l'hôte. Ctrl+Alt+Suppr
        // reste au portable (Windows ne le laisse jamais passer).
        fenetre.set_keyboard_grab(actif);
        verrouiller(&self.etat).regler_actif(actif);
        if actif {
            // Les boutons déjà tenus pendant le changement de focus sont relus.
            self.relire_manette();
        }
    }

    /// Traite un événement SDL qui concerne les entrées. Les touches réservées ont déjà été
    /// filtrées par l'appelant.
    pub fn traiter(&mut self, evenement: &Event) {
        match evenement {
            Event::KeyDown { scancode: Some(scancode), repeat: false, .. } => {
                verrouiller(&self.etat).touche(*scancode, true);
            }
            Event::KeyUp { scancode: Some(scancode), .. } => {
                verrouiller(&self.etat).touche(*scancode, false);
            }
            Event::MouseMotion { xrel, yrel, .. } => {
                verrouiller(&self.etat).mouvement_souris(*xrel, *yrel);
            }
            Event::MouseButtonDown { mouse_btn, .. } => {
                verrouiller(&self.etat).bouton_souris(*mouse_btn, true);
            }
            Event::MouseButtonUp { mouse_btn, .. } => {
                verrouiller(&self.etat).bouton_souris(*mouse_btn, false);
            }
            Event::MouseWheel { y, direction, .. } => {
                let crans = match direction {
                    MouseWheelDirection::Flipped => -*y,
                    _ => *y,
                };
                verrouiller(&self.etat).molette(crans);
            }
            Event::GamepadAdded { .. } if self.manette.is_none() => self.ouvrir_une_manette(),
            Event::GamepadRemoved { which, .. } if self.id_manette() == Some(*which) => {
                log::info!("Manette débranchée.");
                self.manette = None;
                verrouiller(&self.etat).regler_pad(EtatPad::default());
                self.ouvrir_une_manette();
            }
            Event::GamepadAxisMotion { which, .. }
            | Event::GamepadButtonDown { which, .. }
            | Event::GamepadButtonUp { which, .. }
                if self.id_manette() == Some(*which) =>
            {
                self.relire_manette();
            }
            _ => {}
        }
    }

    /// Arrête l'envoi (5 paquets « tout relâché »).
    pub fn arreter(&mut self) {
        self.envoi.arreter();
    }

    fn id_manette(&self) -> Option<sdl3::joystick::JoystickId> {
        self.manette.as_ref().and_then(|m| m.id().ok())
    }

    /// Ouvre la première manette disponible, s'il y en a une.
    fn ouvrir_une_manette(&mut self) {
        let Some(sous_systeme) = &self.manettes else {
            return;
        };
        let ids = match sous_systeme.gamepads() {
            Ok(ids) => ids,
            Err(erreur) => {
                log::warn!("Liste des manettes illisible : {erreur}");
                return;
            }
        };
        for id in ids {
            match sous_systeme.open(id) {
                Ok(manette) => {
                    log::info!(
                        "Manette : {}",
                        manette.name().unwrap_or_else(|| "sans nom".to_owned())
                    );
                    self.manette = Some(manette);
                    self.relire_manette();
                    return;
                }
                Err(erreur) => log::warn!("Ouverture de la manette impossible : {erreur}"),
            }
        }
    }

    /// Relit l'état complet de la manette ouverte (boutons et axes).
    fn relire_manette(&mut self) {
        if let Some(manette) = &self.manette {
            let pad = lire_pad(|b| manette.button(b), |a| manette.axis(a));
            verrouiller(&self.etat).regler_pad(pad);
        }
    }
}
