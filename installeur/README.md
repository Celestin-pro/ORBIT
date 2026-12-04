# Installeurs Windows d'ORBIT

| Fichier | PC | Contenu | Outil |
|---|---|---|---|
| `ORBIT-Recepteur-Setup.exe` | portable | appli ORBIT (Tauri), pont Python, orbit-player + DLL (FFmpeg LGPL, SDL3), Python embarqué | bundler NSIS de Tauri |
| `ORBIT-Hote-Setup.exe` | fixe | agent (host/*.py), orbit-sender + DLL FFmpeg LGPL, Python embarqué, tâche planifiée, pare-feu | Inno Setup 6 |
| `ORBIT-Windows.zip` | les deux | les deux installeurs + `LISEZMOI-zip.txt` ; ajouté aux publications, c'est le fichier que télécharge le site | `Compress-Archive` |

Rien d'autre à installer : ni Python, ni Rust, ni FFmpeg. Chaque installeur apporte son
propre Python (`python\` dans le dossier d'installation) avec les bibliothèques déjà en
place. Aucun composant GPL.

## Ce que font les installeurs

**Portable** (`C:\Program Files\ORBIT`, droits administrateur demandés une fois) :
- copie l'appli, le pont, le lecteur et le Python embarqué ;
- ouvre le pare-feu (profils Privé/Domaine) pour `orbit-player.exe` (vidéo) et le Python
  embarqué (son, détection du PC fixe) ;
- raccourci menu Démarrer + bureau ; désinstallation par « Ajouter ou supprimer des programmes ».

**Fixe** (`C:\Program Files\ORBIT Hote`, droits administrateur) :
- arrête l'agent déjà installé (y compris une installation à la main avec `host_setup.ps1`) ;
- copie l'agent, orbit-sender et le Python embarqué ;
- règles du pare-feu (TCP 47800, UDP 5001, 5003, 5353 ; profils Privé/Domaine) ;
- tâche planifiée `CloudGamingAgent` (ouverture de session de l'utilisateur, droits élevés),
  puis démarrage de l'agent ;
- en option : pilote manette ViGEmBus (via winget), passage du réseau en profil Privé.
- La désinstallation retire tâche et règles. Les données de l'agent (`%APPDATA%\CloudGamingAgent` :
  appairages, certificat, réglages) sont gardées : une réinstallation n'oblige pas à ré-appairer.
- Journal de la configuration : `%ProgramData%\ORBIT\hote-config.log`.

## Construire

**Automatique (recommandé)** : `.github/workflows/installeurs.yml` construit les deux
installeurs sur un runner Windows de GitHub.
- À chaque poussée sur `main` (ou Actions > Installeurs > Run workflow) : téléchargeables dans
  les « Artifacts » du run.
- **Publier une version** : mettre le numéro dans `orbit/src-tauri/tauri.conf.json` (et
  `orbit/package.json`), puis créer une publication sur GitHub (Releases > Draft a new release,
  étiquette `v0.4.0` par exemple) et la publier. Le workflow ajoute les deux `.exe` et `ORBIT-Windows.zip` à la
  publication en une vingtaine de minutes ; le site les trouve tout seul.

**À la main** (PC Windows avec Rust MSVC, LLVM, Python 3.12, Node.js LTS, Inno Setup 6) :
```powershell
powershell -ExecutionPolicy Bypass -File scripts\setup.ps1
powershell -ExecutionPolicy Bypass -File installeur\construire.ps1
```
Résultat dans `installeur\sortie\`.

## Fichiers

| Fichier | Rôle |
|---|---|
| `construire.ps1` | enchaîne tout : cargo, regroupement exe + DLL (avec test de démarrage), Python embarqués, `tauri build`, `iscc` |
| `python-embarque.ps1` | copie une installation CPython + `pip install` + test d'import |
| `requirements-hote.txt` | bibliothèques Python de l'agent (celles du pont : `orbit/bridge/requirements.txt`) |
| `hote.iss` | script Inno Setup du fixe |
| `hote-config.ps1` | pare-feu + tâche planifiée + démarrage, appelé par l'installeur du fixe (et à la désinstallation) |
| `LISEZMOI-licences.txt` | notice des licences copiée dans `licences\` |
| `LISEZMOI-zip.txt` | notice de `ORBIT-Windows.zip` : quel installeur sur quel PC |
| `../orbit/src-tauri/tauri.installeur.conf.json` | ajouts à la config Tauri pour l'installeur (ressources, mode machine, français) |
| `../orbit/src-tauri/installeur-hooks.nsh` | règles du pare-feu du portable (NSIS) |

## Limites connues

- Les installeurs ne sont pas signés : Windows SmartScreen affiche « Windows a protégé votre
  ordinateur » au premier lancement (« Informations complémentaires » > « Exécuter quand même »).
  Une signature de code (certificat payant, ou SignPath gratuit pour les projets open source)
  supprimerait l'alerte.
- Profil réseau Public : le portable ne trouve pas le fixe. L'installeur du fixe propose de
  passer le réseau en Privé (case à cocher).
