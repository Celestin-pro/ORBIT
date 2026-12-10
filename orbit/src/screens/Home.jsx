// Accueil « Orbite » : les jeux tournent sur un arc, le jeu sélectionné est au centre.
//
// Navigation : gauche / droite font tourner l'orbite (manette, flèches, molette),
// A ou clic sur la jaquette centrale = jouer, bas = boutons sous le titre.
// Les jaquettes bougent pendant l'animation : la navigation spatiale générique (nav.js)
// ne convient pas ici, on intercepte donc l'événement « orbit-nav » pour gauche / droite.
import { useEffect, useMemo, useRef, useState } from "react";
import { focusFirst } from "../nav.js";
import { GameArt, Glyph, Hints, SOURCE_LABEL } from "../ui.jsx";

// Nombre de jaquettes visibles de chaque côté du jeu sélectionné
const SIDE = 4;

function lastPlayedText(ts) {
  if (!ts) return "Jamais lancé";
  const days = Math.floor((Date.now() / 1000 - ts) / 86400);
  if (days <= 0) return "Joué aujourd'hui";
  if (days === 1) return "Joué hier";
  if (days < 30) return `Joué il y a ${days} jours`;
  return `Joué le ${new Date(ts * 1000).toLocaleDateString("fr-FR")}`;
}

/** Décalage signé le plus court entre i et sel sur un cercle de n éléments. */
function offset(i, sel, n) {
  let k = i - sel;
  if (k > n / 2) k -= n;
  if (k < -n / 2) k += n;
  return k;
}

export default function Home({ hostId, games, onPlay, onOpenLibrary }) {
  // Les jeux joués récemment d'abord, puis le reste par ordre alphabétique
  const list = useMemo(
    () => [...games].sort((a, b) => (b.last_played || 0) - (a.last_played || 0) || a.name.localeCompare(b.name)),
    [games],
  );
  const n = list.length;
  const [sel, setSel] = useState(0);
  const cards = useRef([]);
  const stage = useRef(null);
  const launchBtn = useRef(null);
  const info = useRef(null);
  const game = list[sel];

  const move = (delta) => setSel((s) => (s + delta + n) % n);

  useEffect(() => {
    focusFirst();
  }, []);

  // Quand l'orbite tourne depuis le clavier ou la manette, le focus suit la jaquette centrale
  useEffect(() => {
    if (stage.current?.contains(document.activeElement)) cards.current[sel]?.focus({ preventScroll: true });
  }, [sel]);

  // Gauche / droite : on fait tourner l'orbite au lieu de chercher l'élément voisin
  useEffect(() => {
    const el = stage.current;
    const box = info.current;
    if (!el) return;
    const onNav = (e) => {
      if (e.detail === "left" || e.detail === "right") {
        e.preventDefault();
        if (n > 1) move(e.detail === "left" ? -1 : 1);
      } else if (e.detail === "down") {
        // Sous la jaquette : le bouton « Lancer » (et pas celui de droite)
        e.preventDefault();
        launchBtn.current?.focus();
      }
    };
    let wheelAt = 0;
    const onWheel = (e) => {
      const now = performance.now();
      if (now - wheelAt < 120) return;
      wheelAt = now;
      move((e.deltaY || e.deltaX) > 0 ? 1 : -1);
    };
    // Haut depuis les boutons : retour à la jaquette centrale (pas aux onglets)
    const onInfoNav = (e) => {
      if (e.detail === "up") {
        e.preventDefault();
        el.querySelector(".orbit-card.is-selected")?.focus({ preventScroll: true });
      }
    };
    box?.addEventListener("orbit-nav", onInfoNav);
    el.addEventListener("orbit-nav", onNav);
    el.addEventListener("wheel", onWheel, { passive: true });
    return () => {
      el.removeEventListener("orbit-nav", onNav);
      box?.removeEventListener("orbit-nav", onInfoNav);
      el.removeEventListener("wheel", onWheel);
    };
  }, [n]); // eslint-disable-line react-hooks/exhaustive-deps

  if (!game) {
    return (
      <main className="empty">
        <h1>Aucun jeu détecté sur ce PC</h1>
        <p>Installe un jeu Steam, Epic, GOG, Ubisoft ou Rockstar sur le PC fixe, puis actualise dans Paramètres.</p>
      </main>
    );
  }

  return (
    <main className="home">
      {/* Halo : l'image du jeu sélectionné, très floutée, derrière l'orbite */}
      <div className="aura" key={game.id} aria-hidden="true">
        <GameArt hostId={hostId} game={game} kind="hero" showTitle={false} />
      </div>
      <div className="planet" aria-hidden="true" />

      <section className="orbit" ref={stage} aria-label="Jeux">
        {list.map((g, i) => {
          const k = offset(i, sel, n);
          const a = Math.abs(k);
          const hidden = a > SIDE;
          return (
            <button
              key={g.id}
              ref={(el) => (cards.current[i] = el)}
              // Seule la jaquette centrale est « navigable » : gauche / droite font tourner l'orbite
              data-nav={k === 0 ? true : undefined}
              {...(k === 0 ? { "data-autofocus": true } : {})}
              tabIndex={k === 0 ? 0 : -1}
              className={`orbit-card ${k === 0 ? "is-selected" : ""}`}
              style={{ "--k": k, "--a": a, "--drop": a ** 1.7, opacity: hidden ? 0 : 1 - a * 0.17, zIndex: 20 - a, visibility: hidden ? "hidden" : "visible" }}
              aria-label={k === 0 ? `Jouer à ${g.name}` : g.name}
              aria-current={k === 0}
              onClick={() => (k === 0 ? onPlay(g) : setSel(i))}
            >
              <GameArt hostId={hostId} game={g} kind="cover" />
            </button>
          );
        })}
      </section>

      <section className="orbit-info" aria-live="polite" ref={info}>
        <h1 key={game.id}>{game.name}</h1>
        <p className="muted">
          {SOURCE_LABEL[game.source] || game.source} · {lastPlayedText(game.last_played)}
        </p>
        <div className="hero-actions">
          <button ref={launchBtn} data-nav className="btn btn-launch" onClick={() => onPlay(game)}>
            <Glyph k="A" /> Lancer
          </button>
          <button data-nav className="btn btn-ghost" onClick={onOpenLibrary}>
            Bibliothèque · {n} jeux
          </button>
        </div>
      </section>

      <Hints items={[["A", "Jouer"], ["LB", "Onglet"], ["RB", "Onglet"], ["B", "Retour"]]} />
    </main>
  );
}
