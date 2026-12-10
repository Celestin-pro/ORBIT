"""Jaquettes des jeux : trouvées sur le PC fixe, téléchargées si besoin, gardées en cache.

Ordre de recherche pour une image (cover = jaquette verticale, hero = grande bannière,
header = bandeau horizontal) :
  1. le cache local du client Steam (images déjà affichées par Steam) ;
  2. le cache de l'agent (DATA/art), rempli par les téléchargements précédents ;
  3. un téléchargement depuis le CDN de Steam. Pour un jeu qui ne vient pas de Steam
     (Epic, Rockstar, Ubisoft, GOG, perso), on cherche d'abord son numéro Steam par son nom
     dans la boutique Steam : la plupart des jeux y existent, et leurs images sont les mêmes.

Le téléchargement se fait ici, sur le PC fixe (Ethernet), et pas dans l'appli du portable :
- Steam a changé l'adresse de ses images en 2024 (dossier store_item_assets, parfois avec
  une empreinte dans le chemin) ; l'ancienne adresse cdn.cloudflare.steamstatic.com/steam/apps
  renvoie 404 pour beaucoup de jeux récents. On essaie donc plusieurs adresses, et en dernier
  recours l'adresse exacte donnée par l'API de la boutique (champ header_image).
- une image trouvée une fois est gardée : l'appli du portable la reçoit ensuite instantanément.
"""
import json
import re
import threading
import time
import urllib.parse
import urllib.request
from pathlib import Path

KINDS = ("cover", "hero", "header")
FILES = {"cover": "library_600x900.jpg", "hero": "library_hero.jpg", "header": "header.jpg"}
CDN_BASES = (
    "https://shared.fastly.steamstatic.com/store_item_assets/steam/apps/{appid}/{file}",
    "https://shared.akamai.steamstatic.com/store_item_assets/steam/apps/{appid}/{file}",
    "https://cdn.cloudflare.steamstatic.com/steam/apps/{appid}/{file}",
    "https://cdn.akamai.steamstatic.com/steam/apps/{appid}/{file}",
)
SEARCH_URL = "https://store.steampowered.com/api/storesearch/?term={term}&l=english&cc=US"
DETAILS_URL = "https://store.steampowered.com/api/appdetails?appids={appid}&filters=basic"
TIMEOUT = 4               # secondes par requête : l'appli attend la réponse
RETRY_MISS = 3600         # une image introuvable est recherchée à nouveau au bout d'une heure
RETRY_LOOKUP = 7 * 86400  # un nom introuvable dans la boutique : nouvel essai au bout de 7 jours


def norm_name(name):
    """Nom simplifié pour comparer deux titres : minuscules, sans ™ ® ni ponctuation."""
    name = re.sub(r"[™®©]", "", name.lower())
    return " ".join(re.findall(r"[a-z0-9]+", name))


def pick_steam_app(name, items):
    """Choisit, dans les résultats de recherche de la boutique, le jeu qui porte ce nom.
    Nom identique d'abord ; sinon un titre qui commence par ce nom suivi de mots sans chiffre
    (ex. « Grand Theft Auto V » -> « Grand Theft Auto V Enhanced »). Rien sinon : mieux vaut pas d'image qu'une mauvaise."""
    wanted = norm_name(name)
    if not wanted:
        return None
    apps = [it for it in items if it.get("type", "app") == "app" and it.get("id")]
    for it in apps:
        if norm_name(it.get("name", "")) == wanted:
            return int(it["id"])
    for it in apps:
        other = norm_name(it.get("name", ""))
        # Le reste du titre ne doit pas contenir de chiffre : « Far Cry » ne doit pas devenir
        # « Far Cry 5 », mais « Grand Theft Auto V » peut devenir « … V Enhanced ».
        if other.startswith(wanted + " ") and not re.search(r"\d", other[len(wanted):]):
            return int(it["id"])
    return None


def image_ext(data):
    """Extension selon le contenu (JPEG / PNG / WebP), None si ce n'est pas une image."""
    if data[:3] == b"\xff\xd8\xff":
        return ".jpg"
    if data[:8] == b"\x89PNG\r\n\x1a\n":
        return ".png"
    if data[:4] == b"RIFF" and data[8:12] == b"WEBP":
        return ".webp"
    return None


def http_get(url):
    """GET simple ; None en cas d'erreur (404, pas de réseau, délai dépassé)."""
    req = urllib.request.Request(url, headers={"User-Agent": "ORBIT-agent"})
    try:
        with urllib.request.urlopen(req, timeout=TIMEOUT) as r:
            return r.read()
    except Exception:
        return None


class ArtResolver:
    def __init__(self, cache_dir: Path, fetch=http_get):
        self.dir = cache_dir
        self.fetch = fetch
        self.lookup_file = cache_dir / "steam_lookup.json"
        self.misses = {}            # (appid, kind) -> date du dernier échec
        self.locks = {}             # une requête à la fois par image
        self.guard = threading.Lock()
        self.lookup = {}
        try:
            self.lookup = json.loads(self.lookup_file.read_text("utf-8"))
        except (OSError, ValueError):
            pass

    # ------------------------------------------------------------ numéro Steam
    def steam_appid(self, game):
        if game["source"] == "steam":
            return int(game["id"].split(":", 1)[1])
        key = norm_name(game["name"])
        hit = self.lookup.get(key)
        if hit and (hit.get("appid") or time.time() - hit.get("ts", 0) < RETRY_LOOKUP):
            return hit.get("appid") or None
        data = self.fetch(SEARCH_URL.format(term=urllib.parse.quote(game["name"])))
        if data is None:
            return None             # pas de réseau : on ne mémorise rien, nouvel essai plus tard
        try:
            items = json.loads(data).get("items", [])
        except ValueError:
            items = []
        appid = pick_steam_app(game["name"], items)
        with self.guard:
            self.lookup[key] = {"appid": appid or 0, "ts": int(time.time())}
            try:
                self.dir.mkdir(parents=True, exist_ok=True)
                self.lookup_file.write_text(json.dumps(self.lookup, indent=1), "utf-8")
            except OSError:
                pass
        return appid

    # ------------------------------------------------------------ image
    def path_for(self, game, kind):
        """Chemin d'un fichier image pour ce jeu, ou None s'il n'y en a pas."""
        local = game["local_art"].get(kind)
        if local and Path(local).is_file():
            return Path(local)
        if kind not in KINDS:
            return None
        appid = self.steam_appid(game)
        if not appid:
            return None
        with self.guard:
            lock = self.locks.setdefault((appid, kind), threading.Lock())
        with lock:
            for ext in (".jpg", ".png", ".webp"):
                cached = self.dir / f"{appid}_{kind}{ext}"
                if cached.is_file():
                    return cached
            if time.time() - self.misses.get((appid, kind), 0) < RETRY_MISS:
                return None
            data = self._download(appid, kind)
            if not data:
                self.misses[(appid, kind)] = time.time()
                return None
            self.dir.mkdir(parents=True, exist_ok=True)
            path = self.dir / f"{appid}_{kind}{image_ext(data)}"
            path.write_bytes(data)
            return path

    def _download(self, appid, kind):
        for base in CDN_BASES:
            data = self.fetch(base.format(appid=appid, file=FILES[kind]))
            if data and image_ext(data):
                return data
        if kind == "header":
            # Dernier recours : l'adresse exacte (avec empreinte) donnée par la boutique
            raw = self.fetch(DETAILS_URL.format(appid=appid))
            try:
                url = json.loads(raw)[str(appid)]["data"]["header_image"] if raw else None
            except (ValueError, KeyError, TypeError):
                url = None
            data = self.fetch(url) if url else None
            if data and image_ext(data):
                return data
        return None
