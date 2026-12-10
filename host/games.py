"""Détection des jeux installés sur le PC fixe + lancement / suivi / arrêt.

Sources : Steam, Epic Games, GOG, Ubisoft Connect, Rockstar Games Launcher, Riot Games,
Battle.net, Xbox / Microsoft Store, lanceurs Minecraft (Prism, Lunar, Paladium…),
jeux perso (custom_games.json).
Chaque jeu a un id stable "<source>:<identifiant>" que l'interface utilise.
"""
import json
import os
import re
import time
from pathlib import Path

from art import KINDS as ART_KINDS

try:
    import winreg
except ImportError:          # permet de tester le module hors Windows
    winreg = None

STEAM_TOOLS = {228980, 1070560, 1391110, 1628350, 1493710, 1826330, 2180100, 961940}
STEAM_TOOL_WORDS = ("Steamworks", "Redistributable", "Proton", "Steam Linux Runtime",
                    "Soundtrack", "Dedicated Server", "SDK")
STEAM_CDN = "https://cdn.cloudflare.steamstatic.com/steam/apps/{appid}/{file}"


# ============================================================ utilitaires
def reg_get(root, path, name):
    if winreg is None:
        return None
    for view in (winreg.KEY_WOW64_64KEY, winreg.KEY_WOW64_32KEY):
        try:
            with winreg.OpenKey(root, path, 0, winreg.KEY_READ | view) as k:
                return winreg.QueryValueEx(k, name)[0]
        except OSError:
            continue
    return None


def reg_subkeys(root, path):
    """Renvoie {nom_sous_clé: {valeur: donnée}} (vide si la clé n'existe pas)."""
    out = {}
    if winreg is None:
        return out
    for view in (winreg.KEY_WOW64_32KEY, winreg.KEY_WOW64_64KEY):
        try:
            with winreg.OpenKey(root, path, 0, winreg.KEY_READ | view) as k:
                i = 0
                while True:
                    try:
                        sub = winreg.EnumKey(k, i)
                    except OSError:
                        break
                    i += 1
                    vals = {}
                    with winreg.OpenKey(k, sub) as sk:
                        j = 0
                        while True:
                            try:
                                n, v, _ = winreg.EnumValue(sk, j)
                            except OSError:
                                break
                            vals[n] = v
                            j += 1
                    out.setdefault(sub, vals)
        except OSError:
            continue
    return out


def parse_vdf(text):
    """Parseur minimal du format KeyValues de Valve (fichiers .vdf / .acf)."""
    tokens = re.findall(r'"((?:[^"\\]|\\.)*)"|([{}])', text)
    pos = 0

    def parse_obj():
        nonlocal pos
        obj = {}
        while pos < len(tokens):
            s, brace = tokens[pos]
            pos += 1
            if brace == "}":
                return obj
            key = s
            s2, brace2 = tokens[pos]
            pos += 1
            obj[key] = parse_obj() if brace2 == "{" else s2.replace("\\\\", "\\")
        return obj

    return parse_obj()


def slug(s):
    return re.sub(r"[^a-z0-9]+", "-", s.lower()).strip("-")[:60]


# ============================================================ Steam
def steam_root():
    p = reg_get(winreg.HKEY_CURRENT_USER, r"Software\Valve\Steam", "SteamPath") if winreg else None
    p = p or reg_get(winreg.HKEY_LOCAL_MACHINE, r"SOFTWARE\Valve\Steam", "InstallPath") if winreg else p
    return Path(p) if p else None


def steam_art(root, appid):
    """Images en cache local de Steam (anciennes et nouvelles dispositions du dossier)."""
    cache = root / "appcache" / "librarycache"
    found = {}
    # Plusieurs noms possibles par image : Steam nomme maintenant la jaquette verticale
    # « library_capsule » pour une partie des jeux (ex. MECCHA CHAMELEON).
    wanted = {"cover": ("library_600x900", "library_capsule"), "hero": ("library_hero",),
              "logo": ("logo",), "header": ("header", "library_header")}
    sub = cache / str(appid)
    for kind, stems in wanted.items():
        for stem in stems:
            old = cache / f"{appid}_{stem}.jpg"
            if old.exists():
                found[kind] = str(old)
                break
            if sub.is_dir():
                # « library_hero.jpg » avant « library_hero_blur.jpg » : nom exact d'abord
                hits = [h for ext in ("jpg", "png") for h in sorted(sub.rglob(f"{stem}*.{ext}"))]
                hits.sort(key=lambda h: (h.stem != stem, len(h.stem)))
                if hits:
                    found[kind] = str(hits[0])
                    break
    return found


def steam_games(root=None):
    root = root or steam_root()
    if not root or not root.exists():
        return []
    libs = [root]
    lf = root / "steamapps" / "libraryfolders.vdf"
    if lf.exists():
        data = parse_vdf(lf.read_text("utf-8", errors="replace")).get("libraryfolders", {})
        for v in data.values():
            if isinstance(v, dict) and v.get("path"):
                libs.append(Path(v["path"]))
    games, seen = [], set()
    for lib in libs:
        apps = lib / "steamapps"
        for acf in apps.glob("appmanifest_*.acf"):
            st = parse_vdf(acf.read_text("utf-8", errors="replace")).get("AppState", {})
            try:
                appid = int(st.get("appid", 0))
            except ValueError:
                continue
            name = st.get("name", "")
            flags = int(st.get("StateFlags", "0") or 0)
            if (appid in seen or appid in STEAM_TOOLS or not flags & 4
                    or any(w.lower() in name.lower() for w in STEAM_TOOL_WORDS)):
                continue
            seen.add(appid)
            games.append(dict(
                id=f"steam:{appid}", name=name, source="steam",
                install_dir=str(apps / "common" / st.get("installdir", "")),
                launch=f"steam://rungameid/{appid}",
                local_art=steam_art(root, appid),
                remote_art={"cover": STEAM_CDN.format(appid=appid, file="library_600x900.jpg"),
                            "hero": STEAM_CDN.format(appid=appid, file="library_hero.jpg"),
                            "header": STEAM_CDN.format(appid=appid, file="header.jpg")},
                last_played=int(st.get("LastPlayed", "0") or 0),
            ))
    return games


def steam_running_appid():
    v = reg_get(winreg.HKEY_CURRENT_USER, r"Software\Valve\Steam", "RunningAppID") if winreg else None
    return int(v) if v else 0


# ============================================================ Epic
def epic_games(manifests=None):
    manifests = manifests or Path(os.environ.get("PROGRAMDATA", r"C:\ProgramData")) / \
        "Epic" / "EpicGamesLauncher" / "Data" / "Manifests"
    games = []
    if not manifests.exists():
        return games
    for item in manifests.glob("*.item"):
        try:
            m = json.loads(item.read_text("utf-8", errors="replace"))
        except json.JSONDecodeError:
            continue
        if m.get("bIsIncompleteInstall") or "games" not in m.get("AppCategories", ["games"]):
            continue
        if m.get("MainGameAppName") and m.get("MainGameAppName") != m.get("AppName"):
            continue   # DLC
        ns, cat, app = m.get("CatalogNamespace"), m.get("CatalogItemId"), m.get("AppName")
        games.append(dict(
            id=f"epic:{app}", name=m.get("DisplayName", app), source="epic",
            install_dir=m.get("InstallLocation", ""),
            launch=f"com.epicgames.launcher://apps/{ns}%3A{cat}%3A{app}?action=launch&silent=true",
            local_art={}, remote_art={}, last_played=0,
        ))
    return games


# ============================================================ GOG
def gog_games():
    games = []
    if winreg is None:
        return games
    for gid, v in reg_subkeys(winreg.HKEY_LOCAL_MACHINE, r"SOFTWARE\GOG.com\Games").items():
        exe, path = v.get("exe") or v.get("launchCommand"), v.get("path", "")
        if not exe or not v.get("gameName"):
            continue
        games.append(dict(id=f"gog:{gid}", name=v["gameName"], source="gog", install_dir=path,
                          launch=exe, local_art={}, remote_art={}, last_played=0))
    return games


# ============================================================ Ubisoft
def ubisoft_games():
    games = []
    if winreg is None:
        return games
    for uid, v in reg_subkeys(winreg.HKEY_LOCAL_MACHINE, r"SOFTWARE\Ubisoft\Launcher\Installs").items():
        d = v.get("InstallDir")
        if not d or not Path(d).exists():
            continue
        games.append(dict(id=f"ubi:{uid}", name=Path(d.rstrip("/\\")).name, source="ubisoft",
                          install_dir=d, launch=f"uplay://launch/{uid}/0",
                          local_art={}, remote_art={}, last_played=0))
    return games


# ============================================================ Rockstar
ROCKSTAR_NOT_GAMES = {"launcher", "social club", "rockstar games social club", "steam", "epic"}


def rockstar_games():
    r"""Chaque jeu installé par le Rockstar Games Launcher a sa clé
    HKLM\SOFTWARE\(WOW6432Node\)Rockstar Games\<Titre> avec une valeur InstallFolder.
    Lancement : LauncherPatcher.exe -launchTitleInFolder "<dossier du jeu>"."""
    games = []
    if winreg is None:
        return games
    base = r"SOFTWARE\Rockstar Games"
    launcher_dir = reg_get(winreg.HKEY_LOCAL_MACHINE, base + r"\Launcher", "InstallFolder")
    patcher = Path(launcher_dir) / "LauncherPatcher.exe" if launcher_dir else None
    if not patcher or not patcher.exists():
        return games
    for title, v in reg_subkeys(winreg.HKEY_LOCAL_MACHINE, base).items():
        folder = v.get("InstallFolder")
        if title.lower() in ROCKSTAR_NOT_GAMES or not folder or not Path(folder).is_dir():
            continue
        # la clé peut être abrégée (« GTAV Enhanced ») : le dossier porte le nom complet
        full = Path(folder.rstrip("/\\")).name
        games.append(dict(
            id=f"rockstar:{slug(title)}", name=full if len(full) > len(title) else title,
            source="rockstar", install_dir=folder, search_names=[title, full],
            launch=str(patcher), launch_cmd=[str(patcher), "-launchTitleInFolder", folder],
            local_art={}, remote_art={}, last_played=0,
        ))
    return games


# ============================================================ Riot Games
RIOT_PRODUCTS = {"league_of_legends": "League of Legends", "valorant": "VALORANT",
                 "teamfighttactics": "Teamfight Tactics", "bacon": "Legends of Runeterra",
                 "lion": "2XKO"}


def riot_games(root=None):
    r"""Riot Client : C:\ProgramData\Riot Games\RiotClientInstalls.json donne le client,
    et chaque jeu a un fichier Metadata\<produit>.<branche>\<produit>.<branche>.product_settings.yaml
    (clé product_install_full_path ; le dossier peut ne plus exister, ex. PBE désinstallé). Lancement : RiotClientServices.exe --launch-product=…"""
    root = root or Path(os.environ.get("PROGRAMDATA", r"C:\ProgramData")) / "Riot Games"
    try:
        installs = json.loads((root / "RiotClientInstalls.json").read_text("utf-8", errors="replace"))
    except (OSError, ValueError):
        return []
    client = installs.get("rc_default") or installs.get("rc_live")
    if not client or not Path(client).is_file():
        return []
    games = []
    for meta in sorted((root / "Metadata").glob("*/*.yaml")):
        # « valorant.live.product_settings » ; on ignore les branches de test (pbe)
        m = re.fullmatch(r"([a-z0-9_]+)\.(live)(?:\.product_settings)?", meta.stem)
        if not m or m.group(1) == "riot_client":
            continue
        product, patchline = m.groups()
        hit = re.search(r'product_install_full_path:\s*"?([^"\r\n]+)', meta.read_text("utf-8", errors="replace"))
        folder = hit.group(1).strip() if hit else ""
        if not folder or not Path(folder).is_dir():
            continue
        name = RIOT_PRODUCTS.get(product, product.replace("_", " ").title())
        cmd = [client, f"--launch-product={product}", f"--launch-patchline={patchline}"]
        games.append(dict(id=f"riot:{product}", name=name, source="riot", install_dir=folder,
                          launch=client, launch_cmd=cmd, local_art={}, remote_art={}, last_played=0))
    return games


# ============================================================ programmes installés (Windows)
UNINSTALL = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall"


def uninstall_entries():
    """Programmes de « Applications installées » : {clé: valeurs}, machine puis utilisateur."""
    if winreg is None:
        return {}
    out = dict(reg_subkeys(winreg.HKEY_LOCAL_MACHINE, UNINSTALL))
    for k, v in reg_subkeys(winreg.HKEY_CURRENT_USER, UNINSTALL).items():
        out.setdefault(k, v)
    return out


def exe_from(value):
    r"""'"C:\x\y.exe",0' -> Path('C:\x\y.exe') si c'est un .exe qui existe, sinon None."""
    if not value:
        return None
    p = str(value).split(",")[0].strip().strip('"')
    return Path(p) if p.lower().endswith(".exe") and Path(p).is_file() else None


# ============================================================ Battle.net
# --uid de la désinstallation Blizzard -> code de lancement de Battle.net (--exec="launch <code>")
BNET_CODES = {"prometheus": "Pro", "wow": "WoW", "wow_classic": "WoWC", "fenris": "Fen",
              "diablo3": "D3", "hs_beta": "WTCG", "heroes": "Hero", "s2": "S2", "s1": "S1",
              "w3": "W3", "osi": "OSI", "rtro": "RTRO", "anbs": "ANBS", "odin": "ODIN",
              "viper": "VIPR", "lazarus": "LAZR", "zeus": "ZEUS", "fore": "Fore", "auks": "AUKS"}


def battlenet_games(entries=None):
    entries = uninstall_entries() if entries is None else entries
    bnet = None
    for v in entries.values():
        if v.get("DisplayName") == "Battle.net":
            bnet = exe_from(v.get("DisplayIcon")) or (
                Path(v.get("InstallLocation", "")) / "Battle.net.exe" if v.get("InstallLocation") else None)
    bnet = bnet if bnet and bnet.is_file() else Path(r"C:\Program Files (x86)\Battle.net\Battle.net.exe")
    if not bnet.is_file():
        return []
    games = []
    for v in entries.values():
        m = re.search(r"Blizzard Uninstaller\.exe.*--uid=(\S+)", v.get("UninstallString", ""), re.I)
        folder = v.get("InstallLocation", "")
        if not m or not v.get("DisplayName") or not folder or not Path(folder).is_dir():
            continue
        uid = m.group(1).strip('"')
        if uid.lower() in ("battle.net", "bna") or v["DisplayName"] == "Battle.net":
            continue                       # le lanceur lui-même, pas un jeu
        code = BNET_CODES.get(uid)
        cmd = [str(bnet), f"--exec=launch {code}"] if code else [str(bnet)]
        games.append(dict(id=f"battlenet:{uid}", name=v["DisplayName"], source="battlenet",
                          install_dir=folder, launch=str(bnet), launch_cmd=cmd,
                          local_art={}, remote_art={}, last_played=0))
    return games


# ============================================================ lanceurs Minecraft & co
# Programmes qui ne passent par aucune boutique : reconnus par leur nom dans « Applications
# installées ». art_name : nom sous lequel chercher une jaquette (celle de Minecraft ici).
KNOWN_APPS = {"prism launcher": "Minecraft", "lunar client": "Minecraft", "paladium": "Minecraft",
              "multimc": "Minecraft", "polymc": "Minecraft", "atlauncher": "Minecraft",
              "modrinth app": "Minecraft", "badlion client": "Minecraft", "feather launcher": "Minecraft"}


def app_games(entries=None):
    entries = uninstall_entries() if entries is None else entries
    games, seen = [], set()
    for v in entries.values():
        name = v.get("DisplayName", "")
        key = next((k for k in KNOWN_APPS if k in name.lower()), None)
        if not key or key in seen:
            continue
        name = re.sub(r"\s+(version\s+)?v?\d+(\.\d+)+.*$", "", name, flags=re.I)  # sans n° de version
        name = re.sub(r"^(uninstall|désinstaller)\s+", "", name, flags=re.I)  # « Uninstall Lunar Client »
        exe = exe_from(v.get("DisplayIcon"))
        # DisplayIcon peut être un dossier (Lunar Client) ; InstallLocation peut être vide
        # (ou un .ico dans le dossier du programme)
        icon = str(v.get("DisplayIcon") or "").split(",")[0].strip().strip('"')
        cands = [v.get("InstallLocation", "").strip('"'), icon, str(Path(icon).parent) if icon else ""]
        folders = [Path(f) for f in cands if f and Path(f).is_dir()]
        if not exe and folders:
            exes = [e for e in sorted(folders[0].glob("*.exe")) if "unins" not in e.name.lower()]
            # de préférence l'exe dont le nom ressemble au programme (« Lunar Client.exe »)
            words = name.lower().split()
            exes.sort(key=lambda e: -sum(w in e.stem.lower() for w in words))
            exe = exes[0] if exes else None
        if not exe:
            continue
        seen.add(key)
        games.append(dict(id=f"app:{slug(key)}", name=name, source="app",
                          install_dir=str(exe.parent), launch=str(exe), launch_cmd=[str(exe)],
                          art_name=KNOWN_APPS[key],
                          local_art={}, remote_art={}, last_played=0))
    return games


# ============================================================ Xbox / Microsoft Store
# Les jeux du Microsoft Store et du Game Pass (format GDK) ont un MicrosoftGame.config à la racine
# de leur paquet. Le Minecraft Launcher est ajouté par son nom de paquet. PowerShell donne le
# nom affiché (menu Démarrer) et l'identifiant de lancement (AUMID).
XBOX_PS = r"""
$ErrorActionPreference = 'SilentlyContinue'
$start = @{}; Get-StartApps | ForEach-Object { $start[$_.AppID] = $_.Name }
$out = foreach ($p in Get-AppxPackage) {
  if ($p.IsFramework -or -not $p.InstallLocation) { continue }
  $cfg = Test-Path (Join-Path $p.InstallLocation 'MicrosoftGame.config')
  if (-not $cfg -and $p.Name -notmatch '4297127D64EC6|MinecraftUWP') { continue }
  $m = Get-AppxPackageManifest $p
  foreach ($a in @($m.Package.Applications.Application)) {
    $id = "$($p.PackageFamilyName)!$($a.Id)"
    if ($start[$id]) { [pscustomobject]@{ aumid = $id; name = $start[$id]; dir = $p.InstallLocation } }
  }
}
ConvertTo-Json -Compress -InputObject @($out)
"""
XBOX_SKIP = ("xbox", "gaming services", "game bar")
_xbox_cache = {"at": 0.0, "games": []}


def xbox_logo(folder):
    """Logo carré déclaré dans MicrosoftGame.config, s'il existe."""
    try:
        cfg = (Path(folder) / "MicrosoftGame.config").read_text("utf-8", errors="replace")
    except OSError:
        return {}
    for attr in ("Square480x480Logo", "Square150x150Logo", "StoreLogo"):
        m = re.search(attr + r'="([^"]+)"', cfg)
        if m and (Path(folder) / m.group(1)).is_file():
            return {"cover": str(Path(folder) / m.group(1))}
    return {}


def xbox_games(force=False):
    if os.name != "nt":
        return []
    if not force and time.time() - _xbox_cache["at"] < 600:   # PowerShell est lent : 10 min
        return _xbox_cache["games"]
    import subprocess
    r = subprocess.run(["powershell", "-NoProfile", "-NonInteractive", "-Command", XBOX_PS],
                       capture_output=True, text=True, timeout=60,
                       creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0))
    try:
        items = json.loads(r.stdout or "[]")
    except ValueError:
        items = []
    games = []
    for it in items if isinstance(items, list) else [items]:
        name = it.get("name") or ""
        if not name or any(w in name.lower() for w in XBOX_SKIP):
            continue
        # Les jeux GDK ont aussi leurs exe dans <lecteur>:\XboxGames\<nom>\Content
        extra = [str(d) for d in (Path(f"{c}:\\XboxGames") / name / "Content" for c in "CDEFGH")
                 if d.is_dir()]
        games.append(dict(id=f"xbox:{slug(it['aumid'])}", name=name, source="xbox",
                          install_dir=it.get("dir", ""), extra_dirs=extra, launch=f"shell:AppsFolder\\{it['aumid']}",
                          launch_cmd=["explorer.exe", f"shell:AppsFolder\\{it['aumid']}"],
                          local_art=xbox_logo(it.get("dir", "")), remote_art={}, last_played=0))
    _xbox_cache.update(at=time.time(), games=games)
    return games


# ============================================================ jeux perso
def custom_games(store: Path):
    if not store.exists():
        return []
    out = []
    for g in json.loads(store.read_text("utf-8")):
        exe = Path(g["exe"])
        out.append(dict(id=f"custom:{slug(g['name'])}", name=g["name"], source="custom",
                        install_dir=str(exe.parent), launch=str(exe), args=g.get("args", ""),
                        local_art={"cover": g["cover"]} if g.get("cover") else {},
                        remote_art={}, last_played=0))
    return out


def add_custom(store: Path, name, exe, args="", cover=None):
    exe = Path(exe).resolve()
    if not exe.is_file() or exe.suffix.lower() not in (".exe", ".bat", ".lnk", ".url"):
        raise ValueError(f"fichier introuvable ou type non pris en charge : {exe}")
    items = json.loads(store.read_text("utf-8")) if store.exists() else []
    items = [g for g in items if slug(g["name"]) != slug(name)]
    items.append(dict(name=name, exe=str(exe), args=args, cover=cover))
    store.write_text(json.dumps(items, indent=2, ensure_ascii=False), "utf-8")
    return f"custom:{slug(name)}"


def remove_custom(store: Path, game_id):
    if not store.exists():
        return False
    items = json.loads(store.read_text("utf-8"))
    kept = [g for g in items if f"custom:{slug(g['name'])}" != game_id]
    store.write_text(json.dumps(kept, indent=2, ensure_ascii=False), "utf-8")
    return len(kept) != len(items)


# ============================================================ catalogue
class Library:
    """Cache des jeux détectés + lancement / suivi du jeu en cours."""

    def __init__(self, custom_store: Path):
        self.custom_store = custom_store
        self.games, self.scanned_at = {}, 0.0
        self.current = None            # id du dernier jeu lancé par l'agent

    def scan(self, force=False):
        if force or not self.games or time.time() - self.scanned_at > 60:
            found = []
            for fn in (steam_games, epic_games, gog_games, ubisoft_games, rockstar_games,
                       riot_games, battlenet_games, app_games, lambda: xbox_games(force),
                       lambda: custom_games(self.custom_store)):
                try:
                    found += fn()
                except Exception as e:             # un launcher cassé ne bloque pas les autres
                    print(f"[jeux] erreur de détection ({fn}) : {e}", flush=True)
            # Un jeu Rockstar acheté sur Steam/Epic apparaît aussi dans le registre Rockstar :
            # on garde la version Steam/Epic (lancée par son propre launcher).
            norm = lambda d: os.path.normcase(os.path.abspath(d)) if d else ""  # noqa: E731
            others = {norm(g["install_dir"]) for g in found if g["source"] != "rockstar"}
            found = [g for g in found if g["source"] != "rockstar" or norm(g["install_dir"]) not in others]
            self.games = {g["id"]: g for g in sorted(found, key=lambda g: g["name"].lower())}
            self.scanned_at = time.time()
        return self.games

    def public_list(self):
        out = []
        for g in self.scan().values():
            out.append(dict(id=g["id"], name=g["name"], source=g["source"],
                            # cover / hero / header sont toujours annoncées : si le cache Steam
                            # du PC fixe ne les a pas, l'agent les télécharge (voir art.py).
                            art={k: f"/games/{g['id']}/art/{k}"
                                 for k in sorted(set(g["local_art"]) | set(ART_KINDS))},
                            remote_art=g["remote_art"], last_played=g["last_played"]))
        return out

    def get(self, game_id):
        return self.scan().get(game_id)

    def launch(self, game_id):
        g = self.get(game_id)
        if not g:
            raise KeyError(game_id)
        if g.get("launch_cmd"):
            import subprocess
            subprocess.Popen(g["launch_cmd"])
        elif g.get("args"):
            import subprocess
            subprocess.Popen(f'"{g["launch"]}" {g["args"]}', cwd=g["install_dir"] or None)
        else:
            os.startfile(g["launch"])   # gère les .exe ET les URI (steam://, uplay://...)
        self.current = game_id
        return g

    def _game_processes(self, g):
        """Processus du jeu : ceux dont l'exe est dans un de ses dossiers, plus tous leurs
        descendants (ex. le Java lancé par Prism Launcher ou Paladium, installé ailleurs)."""
        import psutil
        roots = []
        for d in [g["install_dir"]] + list(g.get("extra_dirs", [])):
            r = os.path.normcase(os.path.abspath(d)) if d else ""
            if len(r) >= 8:                # évite de considérer "C:\" comme un dossier de jeu
                roots.append(r + os.sep)
        if not roots:
            return []
        procs = {}
        for p in psutil.process_iter(["exe"]):
            exe = p.info.get("exe")
            if exe and os.path.normcase(exe).startswith(tuple(roots)):
                procs[p.pid] = p
        for p in list(procs.values()):
            try:
                for child in p.children(recursive=True):
                    procs.setdefault(child.pid, child)
            except psutil.Error:
                pass
        return list(procs.values())

    def running(self):
        """Jeu en cours : Steam le dit directement, sinon on cherche un processus
        dont l'exécutable est dans le dossier du jeu."""
        appid = steam_running_appid()
        if appid:
            return f"steam:{appid}"
        if self.current:
            g = self.get(self.current)
            if g and self._game_processes(g):
                return self.current
        return None

    def stop(self, game_id):
        g = self.get(game_id)
        if not g:
            raise KeyError(game_id)
        procs = self._game_processes(g)
        for p in procs:
            try:
                p.terminate()
            except Exception:
                pass
        return len(procs)
