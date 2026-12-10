# ORBIT – interface console (PC portable)

```
orbit/
├─ src/            interface React (écrans, navigation manette)
├─ src-tauri/      coque Tauri 2 (fenêtre + lancement du pont)
└─ bridge/         pont local Python : parle à l'agent du PC fixe, lance orbit-player (vidéo + contrôles) et le son
```

L'interface n'appelle que le pont (`http://127.0.0.1:47900`, protégé par un jeton généré
à chaque lancement). Le pont réutilise `cgclient.py` : détection mDNS, appairage SPAKE2,
HTTPS avec empreinte épinglée, Wake-on-LAN.

## 0. Installer sans rien compiler

Le plus simple : `ORBIT-Recepteur-Setup.exe` (publications GitHub du dépôt, ou construit par
`installeur/`, voir `installeur/README.md`). Il installe l'appli, le lecteur et son propre
Python : les sections 1 à 3 ne servent que pour développer.

## 1. Prérequis (une seule fois, sur le portable)

1. **Python 3.11+** (déjà installé) puis, dans le dossier `bridge` :
   ```powershell
   python -m pip install -r requirements.txt
   ```
2. **orbit-player** (lecteur vidéo + contrôles, décodage par la carte graphique) : compilé
   depuis la racine du dépôt avec `cargo build --release` (voir le README principal).
   Le pont le cherche dans `target\release\orbit-player.exe`, dans `bridge\player\`
   (appli installée), ou au chemin donné par la variable `ORBIT_PLAYER`.
   Paramètres > « Lecteur vidéo » indique s'il est trouvé.
3. **Node.js LTS** : `winget install OpenJS.NodeJS.LTS`
4. **Rust + outils de compilation Microsoft** (pour Tauri) :
   ```powershell
   winget install Microsoft.VisualStudio.2022.BuildTools --override "--wait --passive --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended"
   winget install Rustlang.Rustup
   ```
   Ferme puis rouvre le terminal. WebView2 est déjà présent sous Windows 10/11.
5. Dans le dossier `orbit` :
   ```powershell
   npm install
   ```

## 2. Lancer en mode développement

```powershell
npm run tauri dev
```
La première compilation Rust prend quelques minutes, les suivantes quelques secondes.
Le pont Python est lancé automatiquement par Tauri.

Sans Tauri (navigateur, pratique pour retoucher l'interface) :
```powershell
cd bridge; python bridge.py --token dev      # terminal 1
npm run dev                                   # terminal 2 -> http://localhost:5173
```

## 3. Construire l'exécutable

```powershell
npm run tauri build
```
Installeur : `src-tauri\target\release\bundle\nsis\ORBIT_0.1.0_x64-setup.exe`.
L'installeur n'embarque pas encore orbit-player : copier `orbit-player.exe` et ses DLL
(FFmpeg LGPL, SDL3, depuis `target\release\`) dans le dossier `bridge\player\` de
l'installation, ou indiquer son chemin dans la variable `ORBIT_PLAYER`.
Les fichiers du pont sont copiés dans l'installation ; Python et les bibliothèques de
`requirements.txt` doivent rester installés sur le portable.
Si `python` n'est pas dans le PATH : variable d'environnement `ORBIT_PYTHON` (ex. `py`).

## Utilisation

| Manette | Clavier | Action |
|---|---|---|
| Croix / stick gauche | Flèches | Se déplacer |
| A | Entrée / clic | Valider |
| B | Échap | Retour / terminer la session |
| LB / RB | Page préc. / Page suiv. | Changer d'onglet |
| – | F11 | Plein écran de l'interface |

- **Premier lancement** : écran « Choisir un PC » : le PC fixe détecté apparaît, choisis-le
  et entre le code qui s'affiche sur le fixe (pavé numérique à la manette ou clavier).
- **Jouer** : l'écran de lancement montre les étapes (réveil, agent, flux, jeu). La vidéo
  s'ouvre dans la fenêtre de streaming (plein écran par défaut, réglable dans Paramètres).
  Ctrl+Alt+Shift+Z capture / rend le clavier et la souris.
- **Fin** : maintiens le bouton Accueil de la manette (Xbox / PS, ou Select + Start), fais Ctrl+Alt+Shift+Q, ferme la fenêtre de streaming ou choisis « Terminer la session ». ORBIT revient au premier plan sur l'accueil.
- **Réseau** : la vidéo passe par le protocole ORBIT (correction d'erreurs, envoi étalé).
  Le débit réglé est un maximum : le PC fixe le baisse tout seul si le Wi-Fi perd des paquets.
  Réglage conseillé : 12 Mbps, résolution native, Windows et le jeu en 1080p.
- **Une session ne démarre pas** : une vieille fenêtre du player restée ouverte bloque les
  ports ; le pont ferme celles qui traînent avant chaque session.

## Réveil à distance (Wake-on-LAN)

ORBIT réveille le PC fixe s'il est éteint ou en veille, à condition :
- que le PC fixe ait été **appairé avec cette version** (l'agent donne son adresse MAC) :
  sinon « Oublier ce PC » puis ré-appairer ;
- que le Wake-on-LAN soit activé dans le **BIOS** du fixe (souvent « Power On by PCI-E »)
  et dans Windows : propriétés de la carte réseau > Avancé > *Wake on Magic Packet* ;
- que le fixe soit en **Ethernet** (le réveil par Wi-Fi est rarement supporté) ;
- que le *Démarrage rapide* de Windows soit désactivé (Options d'alimentation).

## Fichiers à retoucher pour personnaliser

| Fichier | Contenu |
|---|---|
| `src/styles.css` | couleurs, tailles, mise en page (variables en haut) |
| `src/screens/*.jsx` | un fichier par écran |
| `src/nav.js` | navigation spatiale + mapping manette |
| `src/api.js` | appels au pont |
| `bridge/bridge.py` | routes du pont, déroulé d'une session (`Runner`) |
