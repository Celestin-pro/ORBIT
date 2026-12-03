//! Thread d'envoi des entrées : à 250 Hz, un paquet CG **et** un paquet KM (même `seq`)
//! vers `hôte:5001`. À l'arrêt, 5 paquets « tout relâché » pour ne rien laisser enfoncé.

use std::net::{SocketAddr, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::input::capture::EtatEntrees;
use crate::net::protocol::{EtatKm, EtatPad, encoder_km, encoder_pad};

/// Période d'envoi : 250 Hz.
const PERIODE: Duration = Duration::from_millis(4);

/// Nombre de paquets « tout relâché » envoyés à la fermeture.
const PAQUETS_FINAUX: usize = 5;

/// État partagé entre le thread principal (écriture) et le thread d'envoi (lecture).
pub type EtatPartage = Arc<Mutex<EtatEntrees>>;

/// Verrouille l'état sans jamais paniquer : un verrou « empoisonné » (panique d'un autre
/// thread pendant l'écriture) contient quand même un état complet et utilisable.
pub fn verrouiller(etat: &EtatPartage) -> MutexGuard<'_, EtatEntrees> {
    etat.lock().unwrap_or_else(|empoisonne| empoisonne.into_inner())
}

/// Thread d'envoi en cours d'exécution.
pub struct InputSender {
    arret: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl InputSender {
    /// Ouvre le socket et démarre le thread d'envoi vers `destination`.
    pub fn demarrer(destination: SocketAddr, etat: EtatPartage) -> std::io::Result<Self> {
        let liaison: SocketAddr =
            if destination.is_ipv4() { ([0, 0, 0, 0], 0).into() } else { ([0u16; 8], 0).into() };
        let socket = UdpSocket::bind(liaison)?;
        socket.connect(destination)?;
        let arret = Arc::new(AtomicBool::new(false));
        let arret_thread = Arc::clone(&arret);
        let thread = std::thread::Builder::new()
            .name("entrées".to_owned())
            .spawn(move || boucle(&socket, &etat, &arret_thread))?;
        log::info!("Entrées : envoi à 250 Hz vers {destination}");
        Ok(Self { arret, thread: Some(thread) })
    }

    /// Arrête le thread : il envoie ses paquets « tout relâché » avant de rendre la main.
    pub fn arreter(&mut self) {
        self.arret.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            if thread.join().is_err() {
                log::error!("Entrées : le thread d'envoi a paniqué");
            }
        }
    }
}

impl Drop for InputSender {
    fn drop(&mut self) {
        self.arreter();
    }
}

fn boucle(socket: &UdpSocket, etat: &EtatPartage, arret: &AtomicBool) {
    let mut seq: u32 = 0;
    let mut prochaine = Instant::now();
    let mut erreurs: u64 = 0;
    // Dernier état connu : son clavier relâché sert pour les paquets finaux.
    let mut km = EtatKm::default();

    while !arret.load(Ordering::Relaxed) {
        let pad;
        {
            let e = verrouiller(etat);
            km = e.km;
            pad = e.pad;
        }
        seq = seq.wrapping_add(1);
        if !envoyer(socket, seq, &pad, &km) {
            erreurs += 1;
            // Hôte injoignable (Wi-Fi coupé, ICMP « port fermé ») : on continue, le
            // prochain paquet réussira peut-être. Une ligne de journal toutes les 1000.
            if erreurs % 1000 == 1 {
                log::warn!("Entrées : envoi impossible ({erreurs} échec(s) au total)");
            }
        }

        // Cadence fixe sans dérive : on vise l'instant suivant, et si on a pris du retard
        // (machine chargée), on repart de maintenant plutôt que d'envoyer en rafale.
        prochaine += PERIODE;
        let maintenant = Instant::now();
        if prochaine > maintenant {
            std::thread::sleep(prochaine - maintenant);
        } else {
            prochaine = maintenant;
        }
    }

    // Fermeture : 5 paquets « tout relâché », compteurs inchangés.
    km.relacher_tout();
    let pad = EtatPad::default();
    for _ in 0..PAQUETS_FINAUX {
        seq = seq.wrapping_add(1);
        envoyer(socket, seq, &pad, &km);
        std::thread::sleep(PERIODE);
    }
    log::info!("Entrées : arrêt, tout relâché côté hôte");
}

/// Envoie la paire CG + KM. Vrai si les deux sont partis.
fn envoyer(socket: &UdpSocket, seq: u32, pad: &EtatPad, km: &EtatKm) -> bool {
    let a = socket.send(&encoder_pad(seq, pad)).is_ok();
    let b = socket.send(&encoder_km(seq, km)).is_ok();
    a && b
}
