//! Entrées (v0.2) : clavier, souris relative et manette, capturés par SDL3 sur le thread
//! principal et envoyés à l'hôte à 250 Hz (format figé « CG » / « KM », voir
//! `net/protocol.rs`).

pub mod capture;
pub mod scancodes;
pub mod sdl;
pub mod sender;
