//! Coque Tauri d'ORBIT : fenêtre + démarrage du pont Python (bridge.py).
//!
//! Tout le travail réseau / système est dans le pont : ce fichier ne fait que
//!   1. générer un jeton aléatoire,
//!   2. lancer `python bridge.py` (Python embarqué par l'installeur, sinon celui du PATH) :
//!      `python bridge.py --port 47900 --token <jeton> --parent-pid <pid>`,
//!   3. donner l'adresse et le jeton à l'interface (commande `bridge_info`).
//! Le pont surveille notre PID : quand ORBIT se ferme, il termine la session proprement et s'arrête.

use std::path::PathBuf;
use std::process::{Child, Command};
use std::sync::Mutex;
use tauri::{Manager, State};

const BRIDGE_PORT: u16 = 47900;

struct Bridge {
    token: String,
    child: Mutex<Option<Child>>,
}

#[derive(serde::Serialize)]
struct BridgeInfo {
    url: String,
    token: String,
}

#[tauri::command]
fn bridge_info(bridge: State<Bridge>) -> BridgeInfo {
    BridgeInfo {
        url: format!("http://127.0.0.1:{}", BRIDGE_PORT),
        token: bridge.token.clone(),
    }
}

#[tauri::command]
fn toggle_fullscreen(window: tauri::WebviewWindow) -> Result<(), String> {
    let full = window.is_fullscreen().map_err(|e| e.to_string())?;
    window.set_fullscreen(!full).map_err(|e| e.to_string())
}

/// Ramène la fenêtre ORBIT au premier plan (fin d'une session : le joueur a quitté la
/// fenêtre de jeu et doit retrouver l'accueil sans chercher la fenêtre).
#[tauri::command]
fn show_main(window: tauri::WebviewWindow) -> Result<(), String> {
    let _ = window.unminimize();
    window.show().map_err(|e| e.to_string())?;
    window.set_focus().map_err(|e| e.to_string())
}

/// Dossier du pont : à côté de l'appli installée (ressources), sinon le dossier du projet (dev).
fn bridge_dir(app: &tauri::App) -> PathBuf {
    if let Ok(res) = app.path().resource_dir() {
        let packaged = res.join("bridge");
        if packaged.join("bridge.py").exists() {
            return packaged;
        }
    }
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..").join("bridge")
}

/// Interpréteur Python du pont, par ordre de priorité :
///   1. variable ORBIT_PYTHON (ex. "py" ou un chemin complet) ;
///   2. le Python embarqué par l'installeur (`python\python.exe` à côté de l'appli) ;
///   3. `python` du PATH (mode développement).
fn python_path(app: &tauri::App) -> PathBuf {
    if let Ok(forced) = std::env::var("ORBIT_PYTHON") {
        return PathBuf::from(forced);
    }
    if let Ok(res) = app.path().resource_dir() {
        let embedded = res.join("python").join("python.exe");
        if embedded.exists() {
            return embedded;
        }
    }
    PathBuf::from("python")
}

fn spawn_bridge(python: &PathBuf, dir: &PathBuf, token: &str) -> std::io::Result<Child> {
    let mut cmd = Command::new(python);
    cmd.current_dir(dir)
        .arg(dir.join("bridge.py"))
        .args(["--port", &BRIDGE_PORT.to_string()])
        .args(["--token", token])
        .args(["--parent-pid", &std::process::id().to_string()]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW : pas de console qui s'ouvre
    }
    cmd.spawn()
}

pub fn run() {
    let token = uuid::Uuid::new_v4().simple().to_string();

    tauri::Builder::default()
        .manage(Bridge { token: token.clone(), child: Mutex::new(None) })
        .setup(move |app| {
            let dir = bridge_dir(app);
            let python = python_path(app);
            match spawn_bridge(&python, &dir, &token) {
                Ok(child) => {
                    *app.state::<Bridge>().child.lock().unwrap() = Some(child);
                }
                Err(e) => eprintln!(
                    "Impossible de lancer le pont ({} avec {}) : {}",
                    dir.display(),
                    python.display(),
                    e
                ),
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![bridge_info, toggle_fullscreen, show_main])
        .run(tauri::generate_context!())
        .expect("erreur au démarrage d'ORBIT");
}
