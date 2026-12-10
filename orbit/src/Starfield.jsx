// Fond étoilé animé (thème « Orbite »).
//
// Un seul <canvas> fixe derrière toute l'interface. Les étoiles dérivent lentement de
// droite à gauche sur trois plans (parallaxe) et scintillent un peu.
//
// Économie de ressources : l'animation est limitée à ~30 images/s, s'arrête quand la
// fenêtre est cachée, et s'arrête complètement pendant une session de jeu (`paused`) :
// le portable a alors besoin de toute sa puissance pour décoder la vidéo.
// Si Windows demande de réduire les animations, on dessine une seule image fixe.
import { useEffect, useRef } from "react";

const LAYERS = [
  // [nombre d'étoiles pour 1 Mpx, vitesse en px/s, rayon max]
  [90, 2, 0.8],
  [40, 5, 1.2],
  [12, 10, 1.7],
];

function makeStars(w, h) {
  const area = (w * h) / 1e6;
  const stars = [];
  LAYERS.forEach(([density, speed, rmax], layer) => {
    const n = Math.round(density * area);
    for (let i = 0; i < n; i++) {
      stars.push({
        x: Math.random() * w,
        y: Math.random() * h,
        r: 0.3 + Math.random() * rmax,
        speed,
        layer,
        phase: Math.random() * Math.PI * 2,
        twinkle: 0.4 + Math.random() * 1.6,
      });
    }
  });
  return stars;
}

export default function Starfield({ paused = false }) {
  const ref = useRef(null);

  useEffect(() => {
    const canvas = ref.current;
    const ctx = canvas.getContext("2d");
    const reduce = window.matchMedia?.("(prefers-reduced-motion: reduce)").matches;
    let w = 0;
    let h = 0;
    let stars = [];
    let raf = 0;
    let last = 0;

    const resize = () => {
      const dpr = Math.min(window.devicePixelRatio || 1, 2);
      w = window.innerWidth;
      h = window.innerHeight;
      canvas.width = Math.round(w * dpr);
      canvas.height = Math.round(h * dpr);
      ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
      stars = makeStars(w, h);
      draw(0, performance.now());
    };

    const draw = (dt, now) => {
      ctx.clearRect(0, 0, w, h);
      for (const s of stars) {
        s.x -= s.speed * dt;
        if (s.x < -2) {
          s.x = w + 2;
          s.y = Math.random() * h;
        }
        const a = 0.35 + 0.45 * (0.5 + 0.5 * Math.sin(now / 1000 * s.twinkle + s.phase));
        ctx.globalAlpha = a * (0.55 + s.layer * 0.2);
        ctx.fillStyle = s.layer === 2 ? "#cfefff" : "#ffffff";
        ctx.beginPath();
        ctx.arc(s.x, s.y, s.r, 0, Math.PI * 2);
        ctx.fill();
      }
      ctx.globalAlpha = 1;
    };

    const loop = (now) => {
      raf = requestAnimationFrame(loop);
      if (document.hidden) {
        last = now;
        return;
      }
      if (now - last < 33) return; // ~30 images/s suffisent largement
      const dt = last ? Math.min((now - last) / 1000, 0.1) : 0;
      last = now;
      draw(dt, now);
    };

    resize();
    window.addEventListener("resize", resize);
    if (!paused && !reduce) raf = requestAnimationFrame(loop);
    return () => {
      cancelAnimationFrame(raf);
      window.removeEventListener("resize", resize);
    };
  }, [paused]);

  return <canvas ref={ref} className="starfield" aria-hidden="true" />;
}
