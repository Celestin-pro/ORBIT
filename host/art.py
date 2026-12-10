"""Jaquettes des jeux : trouvées sur le PC fixe, téléchargées si besoin, gardées en cache.

Ordre de recherche pour une image (cover = jaquette verticale, hero = grande bannière,
header = bandeau horizontal) :
  1. le cache local du client Steam (images déjà affichées par Steam) ;
  2. le cache de l'agent (DATA/art), rempli par les téléchargements précédents ;
  3. un téléchargement depuis le CDN de Steam. Pour un jeu qui ne vient pas de Steam
     (Epic, Rockstar, Ubisoft, GOG, perso), on cherche d'abord son numéro Steam par son nom
     dans la boutique Steam : la plupart des jeux y existent, et leurs images sont les mêmes ;
  4. pour la jaquette d'un jeu absent de Steam (Fortnite, League of Legends, VALORANT…) :
     l'image de l'article Wikipédia (anglais) du jeu.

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
# pilicense=any : les jaquettes sont des images non libres, exclues par défaut par l'API
WIKI_TITLE_URL = ("https://en.wikipedia.org/w/api.php?action=query&format=json&redirects=1"
                  "&titles={term}&prop=pageimages&piprop=thumbnail&pithumbsize=600&pilicense=any")
WIKI_URL = ("https://en.wikipedia.org/w/api.php?action=query&format=json&redirects=1"
            "&generator=search&gsrlimit=5&gsrsearch={term}&prop=pageimages"
            "&piprop=thumbnail&pithumbsize=600&pilicense=any")
TIMEOUT = 4               # secondes par requête : l'appli attend la réponse
RETRY_MISS = 3600         # une image introuvable est recherchée à nouveau au bout d'une heure
RETRY_LOOKUP = 7 * 86400  # un nom introuvable dans la boutique : nouvel essai au bout de 7 jours


def norm_name(name):
    """Nom simplifié pour comparer deux titres : minuscules, sans ™ ® ni ponctuation."""
    name = re.sub(r"[™®©]", "", name.lower())
    return " ".join(re.findall(r"[a-z0-9]+", name))


EDITION_WORDS = {"enhanced", "legacy", "remastered", "remaster", "definitive", "complete", "deluxe",
                 "ultimate", "standard", "gold", "goty", "game", "of", "the", "year", "edition",
                 "anniversary", "directors", "cut", "hd", "redux"}


def pick_steam_app(name, items):
    """Choisit, dans les résultats de recherche de la boutique, le jeu qui porte ce nom.
    Nom identique d'abord ; sinon ce nom suivi seulement de mots d'édition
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
        # Le reste du titre ne peut être qu'un mot d'édition : « Grand Theft Auto V » peut devenir
        # « … V Enhanced », mais « Minecraft » ne doit pas devenir « Minecraft Legends ».
        if other.startswith(wanted + " ") and set(other[len(wanted):].split()) <= EDITION_WORDS:
            return int(it["id"])
    return None


def pick_wiki_image(name, pages):
    """Parmi les articles trouvés (dans l'ordre de la recherche), le premier dont le titre
    porte le nom du jeu et qui a une image ; à défaut le nom suivi d'un numéro
    (« Overwatch » -> « Overwatch 2 »)."""
    wanted = norm_name(name)
    if not wanted:
        return None
    found = []
    for page in sorted(pages, key=lambda p: p.get("index", 0)):
        title = norm_name(re.sub(r"\(.*?\)", "", page.get("title", "")))
        thumb = (page.get("thumbnail") or {}).get("source")
        if thumb:
            found.append((title, thumb))
    for title, thumb in found:
        if title == wanted:
            return thumb
    for title, thumb in found:
        # suite autorisée : un numéro seul (« Overwatch 2 »), jamais un autre jeu (« Minecraft Legends »)
        if title.startswith(wanted + " ") and re.fullmatch(r"\d+|[ivx]+", title[len(wanted) + 1:]):
            return thumb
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
        self.misses = {}            # nom du fichier en cache -> date du dernier échec
        self.locks = {}             # une requête à la fois par image
        self.guard = threading.Lock()
        self.lookup = {}
        try:
            self.lookup = json.loads(self.lookup_file.read_text("utf-8"))
        except (OSError, ValueError):
            pass

    # ------------------------------------------------------------ numéro Steam
    def art_names(self, game):
        """Noms sous lesquels chercher les images : nom affiché, puis noms de secours fournis
        par la détection (ex. dossier « Grand Theft Auto V Enhanced » pour « GTAV Enhanced »)."""
        names = [game.get("art_name") or game["name"]] + list(game.get("search_names", []))
        return [n for i, n in enumerate(names) if n and n not in names[:i]]

    def steam_appid(self, game):
        if game["source"] == "steam":
            return int(game["id"].split(":", 1)[1])
        for name in self.art_names(game):
            appid = self._steam_lookup(name)
            if appid:
                return appid
        return None

    def _steam_lookup(self, name):
        key = "steam2:" + norm_name(name)
        hit = self.lookup.get(key)
        if hit and (hit.get("appid") or time.time() - hit.get("ts", 0) < RETRY_LOOKUP):
            return hit.get("appid") or None
        data = self.fetch(SEARCH_URL.format(term=urllib.parse.quote(name)))
        if data is None:
            return None             # pas de réseau : on ne mémorise rien, nouvel essai plus tard
        try:
            items = json.loads(data).get("items", [])
        except ValueError:
            items = []
        appid = pick_steam_app(name, items)
        self._remember(key, {"appid": appid or 0, "ts": int(time.time())})
        return appid

    def _remember(self, key, value):
        with self.guard:
            self.lookup[key] = value
            try:
                self.dir.mkdir(parents=True, exist_ok=True)
                self.lookup_file.write_text(json.dumps(self.lookup, indent=1), "utf-8")
            except OSError:
                pass

    def _wiki_image_url(self, game):
        """Adresse de l'image Wikipédia du jeu (mémorisée), ou None."""
        for name in self.art_names(game):
            key = "wiki2:" + norm_name(name)
            hit = self.lookup.get(key)
            if hit and (hit.get("url") or time.time() - hit.get("ts", 0) < RETRY_LOOKUP):
                if hit.get("url"):
                    return hit["url"]
                continue
            url = None
            # 1. l'article qui porte exactement ce nom ; 2. une recherche « <nom> video game »
            for tpl, term in ((WIKI_TITLE_URL, name), (WIKI_URL, f"{name} video game")):
                data = self.fetch(tpl.format(term=urllib.parse.quote(term)))
                if data is None:
                    return None     # pas de réseau : nouvel essai plus tard
                try:
                    pages = list(json.loads(data).get("query", {}).get("pages", {}).values())
                except (ValueError, AttributeError):
                    pages = []
                if tpl is WIKI_TITLE_URL:
                    # après une redirection (VALORANT -> Valorant), le titre peut différer
                    pages = [dict(pg, title=name) for pg in pages if "missing" not in pg]
                url = pick_wiki_image(name, pages)
                if url:
                    break
            self._remember(key, {"url": url or "", "ts": int(time.time())})
            if url:
                return url
        return None

    # ------------------------------------------------------------ image
    def path_for(self, game, kind):
        """Chemin d'un fichier image pour ce jeu, ou None s'il n'y en a pas."""
        local = game["local_art"].get(kind)
        if local and Path(local).is_file():
            return Path(local)
        if kind not in KINDS:
            return None
        appid = self.steam_appid(game)
        if appid:
            path = self._cached(f"{appid}_{kind}", lambda: self._download(appid, kind))
            if path:
                return path
        if kind == "cover" and game["source"] != "steam":
            stem = "wiki2_" + re.sub(r"[^a-z0-9]+", "-", norm_name(self.art_names(game)[0]))
            return self._cached(stem + "_cover", lambda: self._download_wiki(game))
        return None

    def _cached(self, stem, download):
        """Fichier <stem>.<ext> du cache ; sinon download() une fois (échec retenu une heure)."""
        with self.guard:
            lock = self.locks.setdefault(stem, threading.Lock())
        with lock:
            for ext in (".jpg", ".png", ".webp"):
                cached = self.dir / f"{stem}{ext}"
                if cached.is_file():
                    return cached
            if time.time() - self.misses.get(stem, 0) < RETRY_MISS:
                return None
            data = download()
            if not data:
                self.misses[stem] = time.time()
                return None
            self.dir.mkdir(parents=True, exist_ok=True)
            path = self.dir / f"{stem}{image_ext(data)}"
            path.write_bytes(data)
            return path

    def _download_wiki(self, game):
        url = self._wiki_image_url(game)
        data = self.fetch(url) if url else None
        return data if data and image_ext(data) else None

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
