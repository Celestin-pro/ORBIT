import { useCallback, useEffect, useState } from "react";
import { api, toggleFullscreen } from "../api.js";
import { focusFirst } from "../nav.js";
import { Hints, Spinner } from "../ui.jsx";

const DEPS = [
  ["orbit_sender", "Émetteur ORBIT (capture + encodage + contrôles)", "orbit-sender"],
  ["vigembus", "Pilote manette virtuelle (ViGEmBus)", "vigembus"],
  ["pyaudiowpatch", "Capture du son", "python-deps"],
  ["psutil", "Suivi des jeux", "python-deps"],
];

function Choice({ label, options, value, onChange }) {
  return (
    <div className="setting">
      <span className="setting-label">{label}</span>
      <div className="filters">
        {options.map(([v, text]) => (
          <button key={String(v)} data-nav className={`pill ${value === v ? "is-on" : ""}`} aria-pressed={value === v} onClick={() => onChange(v)}>
            {text}
          </button>
        ))}
      </div>
    </div>
  );
}

export default function Settings({ host, prefs, setPrefs, onRefreshGames, onChangeHost, onUnpaired }) {
  const [status, setStatus] = useState(null);
  const [video, setVideo] = useState(null);
  const [error, setError] = useState(null);
  const [confirmUnpair, setConfirmUnpair] = useState(false);
  const [player, setPlayer] = useState(null);
  useEffect(() => {
    api("/player").then(setPlayer).catch(() => {});
  }, []);

  const load = useCallback(async () => {
    try {
      const [st, cfg] = await Promise.all([api(`/hosts/${host.id}/status`), api(`/hosts/${host.id}/config`)]);
      setStatus(st);
      setVideo(cfg.video);
      setError(null);
    } catch (e) {
      setError(e.message);
    }
  }, [host.id]);

  useEffect(() => {
    load();
  }, [load]);
  useEffect(() => {
    if (video) focusFirst(".settings .card [data-nav]");
  }, [video === null]); // eslint-disable-line react-hooks/exhaustive-deps

  // Rafraîchit pendant une installation
  useEffect(() => {
    const running = status && Object.values(status.installs || {}).some((j) => j.state === "running");
    if (!running) return;
    const t = setInterval(load, 2000);
    return () => clearInterval(t);
  }, [status, load]);

  const patch = async (change) => {
    try {
      setVideo(await api(`/hosts/${host.id}/config/video`, { method: "PATCH", body: change }));
    } catch (e) {
      setError(e.message);
    }
  };

  const install = async (component) => {
    try {
      await api(`/hosts/${host.id}/install/${component}`, { method: "POST" });
      load();
    } catch (e) {
      setError(e.message);
    }
  };

  const unpair = async () => {
    await api(`/hosts/${host.id}`, { method: "DELETE" });
    onUnpaired();
  };

  return (
    <main className="settings">
      <h1>Paramètres</h1>
      {error && <p className="error-msg">{error}</p>}

      <div className="settings-cols">
        <section className="card">
          <h2>Streaming</h2>
          {!video ? (
            <p className="muted">
              <Spinner /> Chargement…
            </p>
          ) : (
            <>
              <Choice label="Images par seconde" value={video.fps} onChange={(fps) => patch({ fps })} options={[[30, "30"], [60, "60"]]} />
              <Choice
                label="Débit"
                value={video.bitrate_mbps}
                onChange={(bitrate_mbps) => patch({ bitrate_mbps })}
                options={[[8, "8 Mbps"], [10, "10"], [12, "12"], [15, "15"], [20, "20"]]}
              />
              <Choice label="Codec" value={video.codec} onChange={(codec) => patch({ codec })} options={[["h264", "H.264"], ["hevc", "HEVC"]]} />
              <Choice
                label="Résolution envoyée"
                value={video.scale || ""}
                onChange={(scale) => patch({ scale })}
                options={[["", "Native"], ["1920x1080", "1080p"], ["1280x720", "720p"]]}
              />
              <p className="muted small">
                Le débit est un maximum : le PC fixe le baisse tout seul si le Wi-Fi perd des paquets. Réglage conseillé : 12 Mbps, résolution native (Windows et le jeu en 1080p).
              </p>
            </>
          )}
        </section>

        <section className="card">
          <h2>Ce PC portable</h2>
          <Choice
            label="Fenêtre de jeu"
            value={prefs.fullscreen}
            onChange={(fullscreen) => setPrefs({ ...prefs, fullscreen })}
            options={[[true, "Plein écran"], [false, "Fenêtrée"]]}
          />
          <div className="setting">
            <span className="setting-label">Lecteur vidéo</span>
            {player?.name ? (
              <span className="small">
                <span className="status-dot on inline" aria-hidden="true" /> orbit-player · décodage par la carte graphique
              </span>
            ) : (
              <span className="small">
                <span className="status-dot off inline" aria-hidden="true" /> orbit-player introuvable :{" "}
                <code>{player?.install_hint}</code>
              </span>
            )}
          </div>
          <div className="setting">
            <span className="setting-label">Interface ORBIT</span>
            <div className="filters">
              <button data-nav className="pill" onClick={toggleFullscreen}>
                Basculer plein écran (F11)
              </button>
            </div>
          </div>
        </section>

        <section className="card">
          <h2>PC fixe · {host.name}</h2>
          <ul className="deps">
            {DEPS.map(([key, label, comp]) => {
              const ok = status?.deps?.[key];
              const job = status?.installs?.[comp];
              return (
                <li key={key}>
                  <span className={`status-dot ${ok ? "on" : "off"}`} aria-hidden="true" />
                  <span className="dep-label">{label}</span>
                  {status && !ok && (
                    <button data-nav className="pill" disabled={job?.state === "running"} onClick={() => install(comp)}>
                      {job?.state === "running" ? "Installation…" : job?.state === "failed" ? "Réessayer" : "Installer"}
                    </button>
                  )}
                  {ok && <span className="muted small">OK</span>}
                </li>
              );
            })}
          </ul>
          <p className="muted small">Après l'installation de ViGEmBus, redémarre le PC fixe.</p>
          <div className="card-actions">
            <button data-nav className="pill" onClick={onRefreshGames}>
              Actualiser les jeux
            </button>
            <button data-nav className="pill" onClick={onChangeHost}>
              Changer de PC
            </button>
            {!confirmUnpair ? (
              <button data-nav className="pill pill-danger" onClick={() => setConfirmUnpair(true)}>
                Oublier ce PC
              </button>
            ) : (
              <button data-nav className="pill pill-danger is-on" onClick={unpair}>
                Confirmer : oublier {host.name}
              </button>
            )}
          </div>
        </section>
      </div>

      <Hints items={[["A", "Choisir"], ["LB", "Onglet"], ["RB", "Onglet"], ["B", "Retour"]]} />
    </main>
  );
}
