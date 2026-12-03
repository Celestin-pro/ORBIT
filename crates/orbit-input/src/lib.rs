//! Réception des entrées ORBIT sur le PC fixe : écoute UDP (5001 par défaut) des paquets
//! « CG » (manette) et « KM » (clavier + souris) envoyés par orbit-player, et les rejoue
//! localement. Remplace `host/input_receiver.py`, sans Python.
//!
//! Utilisation (depuis orbit-sender) :
//! ```ignore
//! let entrees = orbit_input::InputReceiver::demarrer(ip_du_portable, 5001)?;
//! // ... garder `entrees` vivant tant que la session dure ; à la destruction, tout est relâché.
//! ```
//!
//! Sécurité : seuls les paquets venant de l'IP du portable sont acceptés. Si le portable se
//! tait 0,5 s, tout est relâché (aucune touche coincée après une coupure Wi-Fi).

mod injection;
mod paquets;
#[cfg(windows)]
mod windows;

use std::io::ErrorKind;
use std::net::{IpAddr, SocketAddr, UdpSocket};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::injection::{Injecteur, Sortie};
use crate::paquets::{Paquet, seq_plus_recent};

/// Silence du portable au-delà duquel tout est relâché.
const DELAI_SILENCE: Duration = Duration::from_millis(500);

/// Attente maximale d'une lecture : borne le délai d'arrêt du thread.
const ATTENTE_LECTURE: Duration = Duration::from_millis(100);

/// Réception des entrées en cours. La détruire arrête le thread et relâche tout.
pub struct InputReceiver {
    arret: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl InputReceiver {
    /// Écoute `port` sur toutes les interfaces et rejoue les entrées venant de `client`.
    pub fn demarrer(client: IpAddr, port: u16) -> std::io::Result<Self> {
        let socket = UdpSocket::bind(SocketAddr::new([0, 0, 0, 0].into(), port))?;
        socket.set_read_timeout(Some(ATTENTE_LECTURE))?;
        let arret = Arc::new(AtomicBool::new(false));
        let arret_thread = Arc::clone(&arret);
        let thread = std::thread::Builder::new().name("entrées".to_owned()).spawn(move || {
            let mut injecteur = Injecteur::nouveau(sortie_systeme());
            boucle(&socket, client, &mut injecteur, &arret_thread);
            injecteur.relacher_tout();
        })?;
        log::info!("Entrées : écoute UDP {port}, seule IP acceptée : {client}");
        Ok(Self { arret, thread: Some(thread) })
    }

    /// Arrête la réception ; tout est relâché avant le retour.
    pub fn arreter(&mut self) {
        self.arret.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take()
            && thread.join().is_err()
        {
            log::error!("Entrées : le thread de réception a paniqué");
        }
    }
}

impl Drop for InputReceiver {
    fn drop(&mut self) {
        self.arreter();
    }
}

#[cfg(windows)]
fn sortie_systeme() -> windows::SortieWindows {
    windows::SortieWindows::nouvelle()
}

/// Hors Windows (tests, développement) : rien n'est injecté, on journalise seulement.
#[cfg(not(windows))]
fn sortie_systeme() -> SortieJournal {
    SortieJournal
}

#[cfg(not(windows))]
struct SortieJournal;

#[cfg(not(windows))]
impl Sortie for SortieJournal {
    fn touche(&mut self, index: u16, enfoncee: bool) {
        log::debug!("touche {index:#x} {enfoncee}");
    }
    fn bouton(&mut self, bit: u8, enfonce: bool) {
        log::debug!("bouton {bit} {enfonce}");
    }
    fn deplacement(&mut self, dx: i32, dy: i32) {
        log::trace!("souris {dx} {dy}");
    }
    fn molette(&mut self, unites: i32) {
        log::debug!("molette {unites}");
    }
    fn manette(&mut self, pad: &paquets::EtatPad) {
        log::debug!("manette {pad:?}");
    }
    fn valider(&mut self) {}
}

fn boucle<S: Sortie>(
    socket: &UdpSocket,
    client: IpAddr,
    injecteur: &mut Injecteur<S>,
    arret: &AtomicBool,
) {
    let mut tampon = [0u8; 256];
    let mut seq_pad: Option<u32> = None;
    let mut seq_km: Option<u32> = None;
    let mut dernier_paquet: Option<Instant> = None;
    let mut refusees: u64 = 0;

    while !arret.load(Ordering::Relaxed) {
        let (taille, source) = match socket.recv_from(&mut tampon) {
            Ok(lu) => lu,
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {
                if dernier_paquet.is_some_and(|t| t.elapsed() >= DELAI_SILENCE) {
                    injecteur.relacher_tout();
                    dernier_paquet = None;
                    // Un player relancé repart de seq = 1 : on oublie les anciens numéros.
                    seq_pad = None;
                    seq_km = None;
                    log::info!("Entrées : plus de paquets du portable, tout est relâché.");
                }
                continue;
            }
            // Bruit ICMP de Windows (WSAECONNRESET) et autres erreurs passagères.
            Err(e) => {
                log::debug!("Entrées : lecture UDP : {e}");
                continue;
            }
        };
        if source.ip() != client {
            refusees += 1;
            if refusees % 1000 == 1 {
                log::warn!("Entrées : paquet refusé de {} ({refusees} au total)", source.ip());
            }
            continue;
        }
        let Some(paquet) = paquets::decoder(&tampon[..taille]) else {
            continue;
        };
        if dernier_paquet.is_none() {
            log::info!("Entrées : le portable a pris le contrôle.");
        }
        dernier_paquet = Some(Instant::now());
        match paquet {
            Paquet::Pad { seq, etat } => {
                if seq_pad.is_none_or(|ancien| seq_plus_recent(seq, ancien)) {
                    seq_pad = Some(seq);
                    injecteur.appliquer_pad(&etat);
                }
            }
            Paquet::Km { seq, etat } => {
                if seq_km.is_none_or(|ancien| seq_plus_recent(seq, ancien)) {
                    seq_km = Some(seq);
                    injecteur.appliquer_km(&etat);
                }
            }
        }
    }
}
