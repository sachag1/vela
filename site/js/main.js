// Vela, le site : le ciel étoilé, la constellation qui se trace, l'horizon animé
// qui va de la nuit au jour avec la page, la carte du ciel, les boutons, les
// apparitions et la démonstration du panneau latéral.
(() => {
  "use strict";

  const root = document.documentElement;
  const calm = window.matchMedia("(prefers-reduced-motion: reduce)");
  const narrow = window.matchMedia("(max-width: 45rem)");
  const clamp = (value, low = 0, high = 1) => Math.min(high, Math.max(low, value));
  const smooth = (t) => t * t * (3 - 2 * t);

  const arrival = document.getElementById("arrival");
  const sky = document.getElementById("sky");
  const skyText = sky.querySelector(".sky__text");
  const chart = document.getElementById("chart");
  const topBar = document.getElementById("top-bar");

  // ---------- les étoiles de Vela (positions réelles) ----------
  // Ascension droite en heures, déclinaison en degrés, magnitude.
  const STARS = {
    gam: { letter: "γ", name: "Regor", ra: 8.1589, dec: -47.337, mag: 1.75 },
    del: { letter: "δ", name: "Alsephina", ra: 8.745, dec: -54.708, mag: 1.95 },
    lam: { letter: "λ", name: "Suhail", ra: 9.1333, dec: -43.433, mag: 2.21 },
    kap: { letter: "κ", name: "Markeb", ra: 9.3686, dec: -55.011, mag: 2.48 },
    mu: { letter: "μ", name: "", ra: 10.7795, dec: -49.42, mag: 2.69 },
    phi: { letter: "φ", name: "", ra: 9.9478, dec: -54.568, mag: 3.52 },
    psi: { letter: "ψ", name: "", ra: 9.5117, dec: -40.467, mag: 3.6 },
    q: { letter: "q", name: "", ra: 10.2456, dec: -42.122, mag: 3.85 },
    // Hors du tracé, pour la justesse du ciel autour.
    omi: { letter: "ο", name: "", ra: 8.6717, dec: -52.922, mag: 3.6, loose: true },
    n: { letter: "N", name: "", ra: 9.5203, dec: -57.034, mag: 3.16, loose: true },
    p: { letter: "p", name: "", ra: 10.6217, dec: -48.226, mag: 3.84, loose: true },
  };
  const RING = ["gam", "lam", "psi", "q", "mu", "phi", "kap", "del", "gam"];

  // Projection du ciel sur un plan, centrée sur la constellation : le nord
  // en haut, l'est à gauche, comme sur une carte du ciel.
  (() => {
    const rad = Math.PI / 180;
    const ra0 = 9.47 * 15 * rad;
    const dec0 = -48.6 * rad;
    for (const star of Object.values(STARS)) {
      const ra = star.ra * 15 * rad;
      const dec = star.dec * rad;
      star.x = -Math.cos(dec) * Math.sin(ra - ra0);
      star.y = -(Math.cos(dec0) * Math.sin(dec) - Math.sin(dec0) * Math.cos(dec) * Math.cos(ra - ra0));
    }
    const all = Object.values(STARS);
    const minX = Math.min(...all.map((s) => s.x));
    const maxX = Math.max(...all.map((s) => s.x));
    const minY = Math.min(...all.map((s) => s.y));
    const maxY = Math.max(...all.map((s) => s.y));
    for (const star of all) {
      star.u = (star.x - minX) / (maxX - minX);
      star.v = (star.y - minY) / (maxY - minY);
    }
    STARS.aspect = (maxX - minX) / (maxY - minY);
  })();
  const aspect = STARS.aspect;
  delete STARS.aspect;

  // ---------- le champ d'étoiles ----------
  const canvas = document.getElementById("stars");
  const context = canvas.getContext("2d");
  let width = 0;
  let height = 0;
  let field = [];
  const TILE = 1.7;   // hauteur du champ, en hauteurs d'écran : il défile en boucle

  function random(seed) {
    return () => {
      seed |= 0;
      seed = (seed + 0x6d2b79f5) | 0;
      let t = Math.imul(seed ^ (seed >>> 15), 1 | seed);
      t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
      return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
    };
  }

  function resize() {
    const ratio = Math.min(window.devicePixelRatio || 1, 2);
    // La toile a la taille du grand écran (100lvh) : quand la barre d'adresse
    // d'un téléphone se replie, rien ne change et les étoiles restent en place.
    const wide = canvas.clientWidth || window.innerWidth;
    const high = canvas.clientHeight || window.innerHeight;
    if (field.length && wide === width && high === height && canvas.width === Math.round(wide * ratio)) return;
    width = wide;
    height = high;
    canvas.width = Math.round(width * ratio);
    canvas.height = Math.round(height * ratio);
    context.setTransform(ratio, 0, 0, ratio, 0, 0);

    const next = random(1752);   // l'année où Argo Navis fut partagée
    const count = Math.round(clamp((width * height) / 1500, 260, 1300));
    field = [];
    for (let index = 0; index < count; index++) {
      const magnitude = Math.pow(next(), 3.2);   // beaucoup de faibles, peu de brillantes
      const warm = next();
      field.push({
        x: next(),
        y: next() * TILE,
        radius: 0.35 + magnitude * 1.25,
        alpha: 0.3 + magnitude * 0.7,
        depth: 0.35 + magnitude * 0.65,
        phase: next() * Math.PI * 2,
        speed: 0.35 + next() * 0.9,
        twinkles: magnitude > 0.18,
        color: warm > 0.86 ? "rgb(255, 226, 190)" : warm < 0.3 ? "rgb(196, 216, 255)" : "rgb(236, 240, 247)",
      });
    }
    // Couleur par couleur : le pinceau n'en change que trois fois par image.
    field.sort((a, b) => (a.color < b.color ? -1 : a.color > b.color ? 1 : 0));
  }

  let scrollY = 0;
  let starAlpha = 0;
  let drawn = 0;       // avancée du tracé de la constellation, de 0 à 1

  function drawField(time) {
    const drift = scrollY * 0.05;
    let color = "";
    for (const star of field) {
      let y = (star.y * height - drift * star.depth) % (TILE * height);
      if (y < 0) y += TILE * height;
      if (y > height + 2) continue;
      const flicker = star.twinkles && !calm.matches ? 0.78 + 0.22 * Math.sin(time * 0.001 * star.speed + star.phase) : 1;
      if (star.color !== color) context.fillStyle = color = star.color;
      context.globalAlpha = starAlpha * star.alpha * flicker;
      const x = star.x * width;
      if (star.radius < 0.8) {
        context.fillRect(x, y, star.radius * 1.6, star.radius * 1.6);
      } else {
        context.beginPath();
        context.arc(x, y, star.radius, 0, Math.PI * 2);
        context.fill();
      }
    }
  }

  function drawConstellation() {
    const box = chart.getBoundingClientRect();
    if (box.bottom < 0 || box.top > height || box.width < 40) return;
    // La constellation tient dans le cadre, sans être déformée.
    // (sur les côtés, la place des noms d'étoiles)
    const padY = Math.min(box.width, box.height) * 0.11;
    const padX = Math.max(padY, 84);
    let w = box.width - 2 * padX;
    let h = w / aspect;
    if (h > box.height - 2 * padY) {
      h = box.height - 2 * padY;
      w = h * aspect;
    }
    const left = box.left + (box.width - w) / 2;
    const top = box.top + (box.height - h) / 2;
    const place = (star) => [left + star.u * w, top + star.v * h];
    const unit = clamp(w / 520, 0.6, 1.5);

    // Le tracé : il avance d'étoile en étoile avec le défilement.
    const points = RING.map((id) => place(STARS[id]));
    const lengths = [];
    let total = 0;
    for (let index = 1; index < points.length; index++) {
      const length = Math.hypot(points[index][0] - points[index - 1][0], points[index][1] - points[index - 1][1]);
      lengths.push(length);
      total += length;
    }
    let remaining = drawn * total;
    const reached = { [RING[0]]: clamp(drawn * 14) };
    context.lineWidth = 1;
    context.lineCap = "round";
    context.strokeStyle = "rgba(236, 240, 247, 0.5)";
    context.beginPath();
    context.moveTo(points[0][0], points[0][1]);
    for (let index = 0; index < lengths.length; index++) {
      const part = clamp(remaining / lengths[index]);
      if (part <= 0) break;
      const [x0, y0] = points[index];
      const [x1, y1] = points[index + 1];
      context.lineTo(x0 + (x1 - x0) * part, y0 + (y1 - y0) * part);
      if (part >= 1) reached[RING[index + 1]] = Math.max(reached[RING[index + 1]] || 0, clamp((remaining - lengths[index]) / 40 + 0.25));
      remaining -= lengths[index];
    }
    context.stroke();

    const cx = left + w / 2;
    const cy = top + h / 2;
    context.textBaseline = "middle";
    for (const [id, star] of Object.entries(STARS)) {
      const [x, y] = place(star);
      const lit = star.loose ? clamp((drawn - 0.5) * 2.5) * 0.7 : reached[id] || 0;
      const size = (1.5 + (4.2 - star.mag) * 1.25) * unit;
      // Le halo, puis le cœur de l'étoile.
      if (lit > 0.01) {
        const halo = context.createRadialGradient(x, y, 0, x, y, size * 7);
        halo.addColorStop(0, `rgba(214, 228, 255, ${(0.34 * lit).toFixed(3)})`);
        halo.addColorStop(1, "rgba(214, 228, 255, 0)");
        context.fillStyle = halo;
        context.beginPath();
        context.arc(x, y, size * 7, 0, Math.PI * 2);
        context.fill();
      }
      context.fillStyle = `rgba(244, 247, 252, ${(0.3 + 0.7 * lit).toFixed(3)})`;
      context.beginPath();
      context.arc(x, y, size * (0.55 + 0.45 * lit), 0, Math.PI * 2);
      context.fill();

      // Son nom, à l'extérieur du tracé.
      if (star.loose || lit < 0.05 || (w < 300 && !star.name)) continue;
      const angle = Math.atan2(y - cy, x - cx);
      const gap = size + 12 * unit;
      const lx = x + Math.cos(angle) * gap;
      const ly = y + Math.sin(angle) * gap;
      context.textAlign = Math.cos(angle) < -0.25 ? "right" : Math.cos(angle) > 0.25 ? "left" : "center";
      // Jamais hors de l'écran : le nom passe de l'autre côté de l'étoile.
      if (context.textAlign === "left" && lx + 84 > width) context.textAlign = "right";
      if (context.textAlign === "right" && lx - 84 < 0) context.textAlign = "left";
      const shift = Math.abs(Math.cos(angle)) <= 0.25 ? Math.sign(Math.sin(angle)) * 8 : 0;
      context.font = `500 ${Math.round(13 * Math.max(unit, 0.92))}px Geist, "Segoe UI", sans-serif`;
      context.fillStyle = `rgba(236, 240, 247, ${(0.92 * lit).toFixed(3)})`;
      context.fillText(`${star.letter} Velorum`, lx, ly + shift);
      if (star.name) {
        context.font = `400 ${Math.round(11.5 * Math.max(unit, 0.92))}px Geist, "Segoe UI", sans-serif`;
        context.fillStyle = `rgba(170, 184, 208, ${(0.9 * lit).toFixed(3)})`;
        context.fillText(star.name, lx, ly + shift + 16 * Math.max(unit, 0.92));
      }
    }
  }

  let cleared = false;
  function draw(time) {
    if (starAlpha <= 0.004 && cleared) return;
    context.clearRect(0, 0, width, height);
    cleared = starAlpha <= 0.004;
    if (cleared) return;
    drawField(time);
    context.globalAlpha = starAlpha;
    drawConstellation();
    context.globalAlpha = 1;
  }

  // ---------- le défilement ----------
  function measure() {
    scrollY = window.scrollY;
    const view = window.innerHeight;

    // L'arrivée : le texte s'efface, puis le voile qui le portait.
    const p = clamp(scrollY / Math.max(1, arrival.offsetHeight - view));
    arrival.style.setProperty("--text", (1 - smooth(clamp(p / 0.3))).toFixed(4));
    arrival.style.setProperty("--fade", (1 - smooth(clamp((p - 0.32) / 0.6))).toFixed(4));
    journey();
    mapMove();
    arrival.classList.toggle("is-gone", p > 0.31);   // le texte effacé ne se clique plus
    starAlpha = smooth(clamp((p - 0.3) / 0.55));
    topBar.classList.toggle("is-solid", scrollY > arrival.offsetHeight - view * 0.6);

    // Le ciel : le texte arrive, puis la constellation se trace.
    const box = sky.getBoundingClientRect();
    const q = clamp(-box.top / Math.max(1, box.height - view));
    skyText.style.setProperty("--in", smooth(clamp(1 - box.top / (view * 0.45))).toFixed(4));
    drawn = calm.matches ? 1 : smooth(clamp((q - 0.04) / 0.74));
  }

  let queued = false;
  function onScroll() {
    if (queued) return;
    queued = true;
    requestAnimationFrame(() => {
      queued = false;
      measure();
      if (calm.matches && context) draw(0);
    });
  }

  // À chaque image pendant le défilement ; une image sur deux (30 par seconde)
  // quand seules les étoiles scintillent.
  let last = 0;
  let lastScroll = -1;
  function loop(time) {
    if (calm.matches) { looping = false; draw(0); return; }
    if (scrollY !== lastScroll || time - last > 30) {
      last = time;
      lastScroll = scrollY;
      draw(time);
    }
    requestAnimationFrame(loop);
  }
  let looping = false;
  function animate() {
    if (looping) return;
    looping = true;
    requestAnimationFrame(loop);
  }

  // ---------- l'horizon ----------
  // Derrière toute la page : un astre sombre, son arête de lumière, un halo qui
  // part en poussière. La page est un tour autour de lui : on part de la nuit,
  // le soleil se lève pendant la descente et sort tout entier à « Get Vela ».
  // Dessiné par la carte graphique au rythme de l'écran. L'image fixe reste
  // dessous : elle seule se voit sans WebGL, sur petit écran ou au calme.
  const HORIZON_START = 40;   // l'instant que montre l'image fixe, en secondes
  const HORIZON = `
precision highp float;
uniform vec2 size;
uniform float time;
uniform vec3 astre;     // le centre de l'astre et son rayon
uniform vec3 sunrise;   // où le soleil touche le bord, le jour de 0 à 1, sa hauteur au-dessus du bord
uniform vec3 pointer;   // la souris : sa place, et sa présence de 0 à 1
uniform vec2 travel;    // le chemin parcouru dans la page, et l'éclat d'un clic
float hash(vec2 p) {
  vec3 q = fract(vec3(p.xyx) * 0.1031);
  q += dot(q, q.yzx + 33.33);
  return fract((q.x + q.y) * q.z);
}
vec3 stars(vec2 p) {
  vec3 sum = vec3(0.0);
  for (int layer = 0; layer < 2; layer++) {
    float cell = layer == 0 ? 26.0 : 11.0;
    vec2 g = p * cell, id = floor(g), f = fract(g) - 0.5;
    float chosen = hash(id + float(layer) * 19.0);
    vec2 at = (vec2(hash(id + 3.1), hash(id + 7.7)) - 0.5) * 0.7;
    vec2 d = (f - at) / cell;
    float lit = step(layer == 0 ? 0.80 : 0.93, chosen);
    float twinkle = 0.62 + 0.38 * sin(time * (0.7 + 2.0 * hash(id + 1.3)) + 40.0 * chosen);
    float core = exp(-dot(d, d) * (layer == 0 ? 900000.0 : 260000.0));
    float cross = layer == 1 ? exp(-abs(d.x) * 2600.0) * exp(-abs(d.y) * 160.0) + exp(-abs(d.y) * 2600.0) * exp(-abs(d.x) * 160.0) : 0.0;
    sum += lit * twinkle * (core * (layer == 0 ? 0.75 : 1.4) + cross * 0.55) * mix(vec3(0.75, 0.84, 1.0), vec3(1.0, 0.9, 0.78), hash(id + 5.5));
  }
  return sum;
}
void main() {
  vec2 p = (gl_FragCoord.xy - 0.5 * size) / size.y;
  vec2 mouse = pointer.xy;
  float t = time * 0.05;
  float day = clamp(sunrise.y + travel.y * 0.5, 0.0, 1.3);
  // La souris : tout le décor se décale un peu, et la lumière vient à elle.
  p += mouse * 0.02 * pointer.z;
  vec2 reach = p - mouse;
  float near = exp(-dot(reach, reach) * 11.0) * pointer.z;
  // Le bord de l'astre : un très grand cercle qui respire et ondule à peine.
  float radius = astre.z;
  vec2 centre = astre.xy + vec2(0.05 * sin(t * 1.3), 0.035 * sin(t * 1.7));
  vec2 from = p - centre;
  float d = length(from) - radius;
  float angle = atan(from.x, from.y);
  float along = angle * radius;   // la distance le long du bord
  d += 0.02 * sin(along * 2.6 + t * 2.4) + 0.011 * sin(along * 5.2 - t * 1.8);
  d -= 0.03 * near;   // le bord se soulève vers la souris
  // La poussière scintille : chaque grain passe doucement d'une valeur à l'autre.
  float beat = time * 1.6;
  float dust = mix(hash(gl_FragCoord.xy + floor(beat) * 13.0), hash(gl_FragCoord.xy + (floor(beat) + 1.0) * 13.0), smoothstep(0.0, 1.0, fract(beat)));
  vec3 colour = vec3(0.012, 0.016, 0.034) + vec3(0.0, 0.006, 0.02) * (0.5 - p.y);
  float sky = smoothstep(-0.0015, 0.0015, d);
  // Les étoiles sont plus loin : elles glissent moins vite que la page.
  colour += stars(p + vec2(t * 0.03, travel.x * 0.07)) * sky * smoothstep(0.02, 0.3, d) * (1.0 + 2.5 * near) * (1.0 - 0.5 * min(day, 1.0));
  // Le soleil : d'abord un point du bord qui s'éclaire, puis un disque qui en sort.
  float where = sunrise.x + 0.05 * sin(t * 1.1);
  float sun = exp(-pow((angle - where) * radius / (0.14 + 0.11 * day), 2.0));
  float dawn = 0.35 + 0.65 * smoothstep(0.0, 0.8, day);
  // Le halo : dense au bord, puis une poussière de plus en plus rare.
  float far = max(d, 0.0);
  float halo = exp(-far * (5.5 - 2.4 * min(day, 1.0))) * (1.0 + 0.7 * sun * dawn + 0.9 * near);
  float specks = smoothstep(0.0, 0.3, min(halo, 1.0) * 1.25 - dust);
  vec3 blue = mix(vec3(0.03, 0.12, 0.72), vec3(0.20, 0.52, 1.0), exp(-far * 13.0));
  colour += sky * blue * (0.30 * halo + 0.95 * halo * specks);
  // L'arête : un trait blanc, puis une frange chaude, comme un lever de soleil vu de l'espace.
  colour += sky * vec3(1.0, 0.97, 0.92) * exp(-far * 420.0) * (1.2 + 2.6 * sun * dawn + 2.0 * near);
  colour += sky * vec3(0.55, 0.78, 1.0) * exp(-far * 60.0) * (0.55 + 0.8 * sun * dawn);
  float inner = max(-d, 0.0);
  float side = 0.5 + 0.5 * sin(along * 1.7 + t * 1.5 + 0.6);
  vec3 warm = mix(vec3(1.0, 0.56, 0.16), vec3(1.0, 0.26, 0.42), side);
  float glowIn = exp(-inner * 16.0);
  colour += (1.0 - sky) * warm * (exp(-inner * 95.0) * 0.95 + glowIn * 0.22 * smoothstep(0.0, 0.3, glowIn * 1.2 - dust)) * (1.0 + 0.9 * sun * dawn + 1.2 * near);
  // L'éclat du soleil : un cœur chaud, un long trait horizontal, et le ciel qui se réchauffe autour.
  vec2 spot = p - (centre + (radius + sunrise.z) * vec2(sin(where), cos(where)));
  float away = length(spot);
  float core = exp(-away * away * 90.0) + 0.45 * exp(-away * 7.0);
  float disc = smoothstep(0.05, 0.028, away) * smoothstep(0.0, 0.04, sunrise.z);
  float streak = exp(-abs(spot.y) * 130.0) * exp(-abs(spot.x) * 3.2);
  colour += vec3(1.0, 0.86, 0.66) * (core * (0.1 + 0.9 * sky) + streak * 0.8 * (0.3 + 0.7 * sky)) * dawn * 0.75;
  colour += sky * (vec3(1.0, 0.95, 0.86) * disc * 1.2 + vec3(1.0, 0.58, 0.28) * exp(-away * 3.4) * 0.3 * smoothstep(0.4, 1.0, day));
  // Un second arc, plus loin, à peine visible.
  float arc = abs(length(p - vec2(-1.35, 1.25 - travel.x * 0.05)) - 1.42 - 0.01 * sin(p.y * 3.0 + t * 2.0));
  float mist = exp(-arc * 12.0);
  colour += vec3(0.45, 0.35, 1.0) * (exp(-arc * 300.0) * 0.35 + mist * 0.10 * smoothstep(0.0, 0.3, mist - dust)) * smoothstep(0.0, 0.25, d);
  colour += (hash(gl_FragCoord.xy) - 0.5) * 0.02;
  gl_FragColor = vec4(colour, 1.0);
}`;

  // Les étapes du voyage. Pour chacune : de quel côté est l'astre (0 : en bas,
  // un quart de tour : à gauche), la distance de son centre, son rayon, où le
  // soleil touche son bord, le jour de 0 à 1, et la hauteur du soleil au-dessus
  // du bord. Dans les sections à lire, l'astre remplit l'écran et seul un
  // liseré de lumière reste en haut : le texte est sur du sombre. À la fin,
  // l'astre a tourné : il porte le texte à gauche, le soleil est sorti à droite.
  const STAGES = [
    { of: arrival, at: 0, look: [-0.387, 1.642, 1.58, 0.187, 0, 0] },
    { of: sky, at: 0.5, look: [-0.175, 2.011, 1.58, 0.225, 0.12, 0] },
    { of: sky, at: 0.9, look: [-0.175, 2.011, 1.58, 0.225, 0.12, 0] },
    { of: document.getElementById("browser"), at: 0.04, look: [0, 3.74, 4.2, -0.14, 0.3, 0] },
    { of: document.getElementById("hood"), at: 0.5, look: [0, 3.74, 4.2, 0.06, 0.55, 0] },
    { of: document.getElementById("limits"), at: 0.5, look: [-0.026, 3.781, 4.2, 0.116, 0.75, 0] },
    { of: document.getElementById("download"), at: 0.5, look: [1.371, 4.03, 4.2, 0.05, 1, 0.07] },
  ];
  const aim = STAGES[0].look.slice();   // ce que le dessin doit montrer, selon le défilement
  let path = 0;                         // le chemin parcouru, en hauteurs d'écran
  function journey() {
    const view = window.innerHeight;
    const middle = window.scrollY + view / 2;
    const end = Math.max(view / 2 + 1, document.documentElement.scrollHeight - view / 2);
    path = window.scrollY / Math.max(1, view);
    let before = STAGES[0], beforeAt = view / 2;
    for (let index = 1; index < STAGES.length; index++) {
      const stage = STAGES[index];
      const top = stage.of.getBoundingClientRect().top + window.scrollY;
      const stageAt = Math.min(end, Math.max(beforeAt + 1, top + stage.of.offsetHeight * stage.at));
      if (middle <= stageAt || index === STAGES.length - 1) {
        const part = smooth(clamp((middle - beforeAt) / (stageAt - beforeAt)));
        for (let k = 0; k < aim.length; k++) aim[k] = before.look[k] + (stage.look[k] - before.look[k]) * part;
        return;
      }
      before = stage;
      beforeAt = stageAt;
    }
  }

  const horizonBox = document.getElementById("horizon");
  let flare = 0;   // l'éclat d'un clic sur un bouton, qui retombe
  function horizon() {
    const connection = navigator.connection;
    if (connection && connection.saveData) return;
    const canvas = horizonBox.querySelector("canvas");
    const gl = canvas.getContext("webgl", { alpha: false, antialias: false });
    if (!gl) return;
    let place = null;
    // Le programme du dessin : à refaire si la carte graphique reprend la main.
    function setup() {
      const program = gl.createProgram();
      for (const [kind, source] of [[gl.VERTEX_SHADER, "attribute vec2 at; void main() { gl_Position = vec4(at, 0.0, 1.0); }"], [gl.FRAGMENT_SHADER, HORIZON]]) {
        const shader = gl.createShader(kind);
        gl.shaderSource(shader, source);
        gl.compileShader(shader);
        gl.attachShader(program, shader);
      }
      gl.bindAttribLocation(program, 0, "at");
      gl.linkProgram(program);
      if (!gl.getProgramParameter(program, gl.LINK_STATUS)) return false;
      gl.useProgram(program);
      gl.bindBuffer(gl.ARRAY_BUFFER, gl.createBuffer());
      gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([-1, -1, 3, -1, -1, 3]), gl.STATIC_DRAW);
      gl.enableVertexAttribArray(0);
      gl.vertexAttribPointer(0, 2, gl.FLOAT, false, 0, 0);
      gl.viewport(0, 0, canvas.width, canvas.height);
      place = Object.fromEntries(["size", "time", "astre", "sunrise", "pointer", "travel"].map((name) => [name, gl.getUniformLocation(program, name)]));
      return true;
    }
    if (!setup()) return;

    const shown = aim.slice();        // ce que le dessin montre, en route vers « aim »
    const mouse = [0, 0, 0];          // où la lumière en est, en route vers la souris
    const wanted = [0, 0, 0];
    let went = path, began = 0, last = 0, lost = false, running = false;
    let scale = 1, slow = 0, counted = 0, tired = 0, quit = false;   // un dessin moins fin si la machine peine
    function frame(now) {
      if (lost || quit || calm.matches || narrow.matches) { running = false; last = 0; root.classList.remove("is-live"); return; }
      if (!began) began = now;
      const pause = last ? Math.min(now - last, 100) : 0;
      // Un point de l'écran suffit ; moins encore si les images tardent.
      if (pause) {
        counted++;
        if (pause > 24) slow++;
        if (counted >= 50) {
          // À la taille la plus petite, si la machine peine encore, l'image fixe revient.
          if (slow > 30 && scale <= 0.5) { if (++tired >= 2) quit = true; } else tired = 0;
          if (slow > 12 && scale > 0.5) scale = Math.max(0.5, scale - 0.17);
          counted = slow = 0;
        }
      }
      // Jamais plus de deux millions de points, même sur un très grand écran.
      const fit = scale * Math.min(1, Math.sqrt(2.1e6 / Math.max(1, canvas.clientWidth * canvas.clientHeight)));
      const wide = Math.max(1, Math.round(canvas.clientWidth * fit)), high = Math.max(1, Math.round(canvas.clientHeight * fit));
      if (canvas.width !== wide || canvas.height !== high) { canvas.width = wide; canvas.height = high; gl.viewport(0, 0, wide, high); }
      // Le dessin suit le défilement et la souris avec un peu de retard, sans à-coup.
      const step = last ? 1 - Math.exp(-pause / 150) : 1;
      for (let k = 0; k < shown.length; k++) shown[k] += (aim[k] - shown[k]) * step;
      went += (path - went) * step;
      const glide = last ? 1 - Math.exp(-pause / 220) : 1;
      for (let k = 0; k < 3; k++) mouse[k] += (wanted[k] - mouse[k]) * glide;
      flare *= Math.exp(-pause / 500);
      last = now;
      gl.uniform2f(place.size, wide, high);
      gl.uniform1f(place.time, HORIZON_START + (now - began) / 1000);
      gl.uniform3f(place.astre, -shown[1] * Math.sin(shown[0]), -shown[1] * Math.cos(shown[0]), shown[2]);
      gl.uniform3f(place.sunrise, shown[0] + shown[3], shown[4], shown[5]);
      gl.uniform3f(place.pointer, mouse[0], mouse[1], mouse[2]);
      gl.uniform2f(place.travel, went, flare);
      gl.drawArrays(gl.TRIANGLES, 0, 3);
      root.classList.add("is-live");
      requestAnimationFrame(frame);
    }
    // Le dessin ne tourne que s'il a lieu d'être : mouvement accepté, écran assez large.
    function run() {
      if (running || lost || quit || calm.matches || narrow.matches) return;
      running = true;
      requestAnimationFrame(frame);
    }
    canvas.addEventListener("webglcontextlost", (event) => { event.preventDefault(); lost = true; root.classList.remove("is-live"); });
    canvas.addEventListener("webglcontextrestored", () => { if (setup()) { lost = false; run(); } });
    calm.addEventListener("change", run);
    narrow.addEventListener("change", run);
    // La souris : sa place à l'écran, comme le dessin la compte.
    window.addEventListener("pointermove", (event) => {
      if (event.pointerType === "touch") return;
      let x = event.clientX / window.innerWidth - 0.5;
      if (root.dir === "rtl") x = -x;   // l'image est retournée pour ces langues
      wanted[0] = x * window.innerWidth / window.innerHeight;
      wanted[1] = 0.5 - event.clientY / window.innerHeight;
      wanted[2] = 1;
    }, { passive: true });
    root.addEventListener("pointerleave", () => { wanted[2] = 0; });
    run();
  }

  // ---------- la lueur des menus ----------
  // Dans le menu du haut et celui du pied de page, une seule lueur d'étoile
  // glisse d'un lien à l'autre, sous la souris comme au clavier.
  function glows() {
    for (const nav of document.querySelectorAll(".top__nav, .foot nav")) {
      const glow = document.createElement("span");
      glow.className = "glow";
      glow.setAttribute("aria-hidden", "true");
      nav.prepend(glow);
      const links = [...nav.querySelectorAll("a:not(.button)")];
      const to = (link) => {
        if (!nav.classList.contains("is-lit")) { nav.classList.add("is-still"); }
        glow.style.setProperty("--gx", link.offsetLeft + "px");
        glow.style.setProperty("--gy", link.offsetTop + "px");
        glow.style.setProperty("--gw", link.offsetWidth + "px");
        glow.style.setProperty("--gh", link.offsetHeight + "px");
        if (nav.classList.contains("is-still")) { void glow.offsetWidth; nav.classList.remove("is-still"); }
        nav.classList.add("is-lit");
      };
      const away = (event) => {
        // Au clavier, la lueur glisse vers le lien suivant au lieu de s'éteindre.
        if (event && links.includes(event.relatedTarget)) return;
        const held = nav.querySelector("a:not(.button):hover") || nav.querySelector("a:not(.button):focus-visible");
        if (held && held !== (event && event.target)) to(held); else nav.classList.remove("is-lit");
      };
      for (const link of links) {
        link.addEventListener("pointerenter", (event) => { if (event.pointerType !== "touch") to(link); });
        link.addEventListener("focus", () => { if (link.matches(":focus-visible")) to(link); });
        link.addEventListener("blur", away);
      }
      nav.addEventListener("pointerleave", () => {
        const held = nav.querySelector("a:not(.button):focus-visible");
        if (held) to(held); else nav.classList.remove("is-lit");
      });
      window.addEventListener("resize", () => nav.classList.remove("is-lit"), { passive: true });
      nav.classList.add("has-glow");
    }
  }

  // ---------- les boutons ----------
  // Le trait de lumière qui borde un bouton se rassemble sous la souris, et un
  // clic fait monter un petit lever de soleil, dans le bouton et à l'horizon.
  function buttons() {
    const lit = ".button, .quiet-link";
    document.addEventListener("pointermove", (event) => {
      const button = event.target.closest && event.target.closest(lit);
      if (!button) return;
      const box = button.getBoundingClientRect();
      button.style.setProperty("--mx", (event.clientX - box.left).toFixed(1) + "px");
      button.style.setProperty("--my", (event.clientY - box.top).toFixed(1) + "px");
    }, { passive: true });
    document.addEventListener("click", (event) => {
      const button = event.target.closest && event.target.closest(".button");
      if (!button) return;
      flare = 1;
      if (calm.matches) return;
      button.classList.remove("is-dawn");
      void button.offsetWidth;   // relance l'animation si on reclique
      button.classList.add("is-dawn");
    });
    document.addEventListener("animationend", (event) => { if (event.animationName === "dawn") event.target.classList.remove("is-dawn"); });
  }

  // ---------- la carte du ciel ----------
  // Le long du bord, la constellation en petit : une étoile par section, celle
  // où l'on se trouve allumée, et un point qui suit le tracé avec la page.
  const mapBox = document.getElementById("map");
  let mapSpots = [];
  function skyMap() {
    const sections = [arrival, ...document.querySelectorAll("main > section[aria-labelledby]")];
    const ns = "http://www.w3.org/2000/svg";
    const W = 64, H = W / aspect, pad = 10;
    const at = (id) => [pad + STARS[id].u * W, pad + STARS[id].v * H];
    const drawing = document.createElementNS(ns, "svg");
    drawing.setAttribute("viewBox", `0 0 ${W + 2 * pad} ${H + 2 * pad}`);
    drawing.setAttribute("aria-hidden", "true");
    const line = document.createElementNS(ns, "polyline");
    line.setAttribute("points", RING.map((id) => at(id).map((n) => n.toFixed(1)).join(",")).join(" "));
    const dot = document.createElementNS(ns, "circle");
    dot.setAttribute("r", "1.6");
    drawing.append(line, dot);
    mapBox.append(drawing);
    mapBox.style.setProperty("--ratio", ((W + 2 * pad) / (H + 2 * pad)).toFixed(4));
    mapSpots = sections.map((section, index) => {
      const [x, y] = at(RING[index % (RING.length - 1)]);
      const link = document.createElement("a");
      link.href = "#" + section.id;
      link.dataset.keep = "";   // son nom vient du titre de la section, déjà traduit
      link.style.setProperty("--x", (x / (W + 2 * pad) * 100).toFixed(2) + "%");
      link.style.setProperty("--y", (y / (H + 2 * pad) * 100).toFixed(2) + "%");
      const name = document.createElement("span");
      link.append(name);
      mapBox.append(link);
      return { section, link, name, x, y };
    });
    mapSpots.at(-1).link.classList.add("is-lantern");
    mapSpots.dot = dot;
    mapNames();
    mapBox.hidden = false;
  }
  function mapNames() {
    for (const spot of mapSpots) {
      const title = spot.section === arrival ? document.querySelector(".brand span") : document.getElementById(spot.section.getAttribute("aria-labelledby"));
      spot.name.textContent = title ? title.innerHTML.replace(/<br\s*\/?>/gi, " ").replace(/<[^>]+>/g, "").replace(/\s+/g, " ").trim().replace(/\.$/, "") : "";
    }
  }
  function mapMove() {
    if (!mapSpots.length) return;
    const middle = window.scrollY + window.innerHeight / 2;
    let here = 0, along = 0;
    mapSpots.forEach((spot, index) => {
      const top = spot.section.getBoundingClientRect().top + window.scrollY;
      if (middle >= top) { here = index; along = clamp((middle - top) / Math.max(1, spot.section.offsetHeight)); }
    });
    if (here !== mapSpots.here) {
      mapSpots.forEach((spot, index) => {
        if (index === here) spot.link.setAttribute("aria-current", "true");
        else spot.link.removeAttribute("aria-current");
      });
      mapSpots.here = here;
      // Le menu du haut marque aussi la section où l'on est, d'une petite étoile.
      const id = "#" + mapSpots[here].section.id;
      for (const link of topBar.querySelectorAll('.top__nav a[href^="#"]')) {
        if (link.getAttribute("href") === id) link.setAttribute("aria-current", "true");
        else link.removeAttribute("aria-current");
      }
    }
    const from = mapSpots[here], to = mapSpots[Math.min(here + 1, mapSpots.length - 1)];
    mapSpots.dot.setAttribute("cx", (from.x + (to.x - from.x) * along).toFixed(2));
    mapSpots.dot.setAttribute("cy", (from.y + (to.y - from.y) * along).toFixed(2));
  }

  // ---------- les extraits ----------
  // Un court film muet (l'aperçu Glance) : chargé à l'approche, lu en boucle
  // tant qu'il est visible. L'image d'affiche suffit pour qui préfère le calme.
  function clips() {
    const connection = navigator.connection;
    if (calm.matches || (connection && connection.saveData)) return;
    const watcher = new IntersectionObserver((entries) => {
      for (const entry of entries) {
        const clip = entry.target;
        if (entry.isIntersecting) {
          if (!clip.dataset.loaded) {
            clip.dataset.loaded = "1";
            clip.src = clip.dataset.src;
          }
          clip.turns = 0;
          if (!clip.held) clip.play().catch(() => {});
        } else if (clip.dataset.loaded) {
          clip.pause();
        }
      }
    }, { rootMargin: "20% 0px" });
    document.querySelectorAll(".bar__clip").forEach((clip) => {
      watcher.observe(clip);
      // Une boucle s'arrête d'elle-même après trois tours, et un clic la met
      // en pause ou la relance : rien ne bouge sans fin.
      let before = 0;
      clip.addEventListener("timeupdate", () => {
        if (clip.currentTime < before && ++clip.turns >= 3) clip.pause();
        before = clip.currentTime;
      });
      clip.addEventListener("click", () => {
        if (clip.paused) { clip.held = false; clip.turns = 0; clip.play().catch(() => {}); }
        else { clip.held = true; clip.pause(); }
      });
    });
    calm.addEventListener("change", () => { if (calm.matches) document.querySelectorAll(".bar__clip").forEach((clip) => clip.pause()); });
  }

  // ---------- le film de la 1.0 ----------
  // Un clic sur l'image lit ou met en pause, un bouton coupe le son. Sans ce
  // script, la vidéo garde les commandes du navigateur.
  function player() {
    const frame = document.querySelector(".release-film__frame");
    const video = frame.querySelector("video");
    const toggle = frame.querySelector(".player__toggle");
    const mute = frame.querySelector(".player__mute");
    // Au doigt, les commandes du téléphone font mieux : avancer, plein écran.
    if (window.matchMedia("(pointer: coarse)").matches) return;
    video.controls = false;
    toggle.hidden = false;
    mute.hidden = false;

    const show = () => {
      const playing = !video.paused && !video.ended;
      frame.classList.toggle("is-playing", playing);
      toggle.setAttribute("aria-label", window.velaText(playing ? "Pause the film" : "Play the film"));
    };
    toggle.addEventListener("click", () => {
      if (video.paused) video.play().catch(show);
      else video.pause();
    });
    mute.addEventListener("click", () => { video.muted = !video.muted; });
    video.addEventListener("volumechange", () => mute.setAttribute("aria-pressed", String(video.muted)));
    video.addEventListener("play", show);
    video.addEventListener("pause", show);
    // À la fin, l'affiche revient, prête pour une nouvelle lecture.
    video.addEventListener("ended", () => { video.load(); show(); });
  }

  // ---------- les apparitions ----------
  function reveals() {
    const items = document.querySelectorAll("[data-reveal]");
    if (!("IntersectionObserver" in window)) {
      items.forEach((item) => item.classList.add("is-in"));
      return;
    }
    const watcher = new IntersectionObserver((entries) => {
      let order = 0;
      for (const entry of entries) {
        if (!entry.isIntersecting) continue;
        entry.target.style.setProperty("--i", order++);
        entry.target.classList.add("is-in");
        watcher.unobserve(entry.target);
      }
    }, { threshold: 0.14, rootMargin: "0px 0px -7% 0px" });
    items.forEach((item) => watcher.observe(item));
  }

  // ---------- le panneau latéral qui glisse ----------
  function windowDemo() {
    const demo = document.getElementById("window-demo");
    const frame = demo.querySelector(".window");
    const captions = [...demo.querySelectorAll("li")];
    const steps = [["page", 2600], ["side", 3800], ["strip", 3800]];
    let timer = 0;
    let index = 0;

    function show(step, hold) {
      frame.dataset.state = step;
      for (const caption of captions) {
        const on = caption.dataset.step === step;
        caption.classList.remove("is-on");
        if (on) {
          caption.style.setProperty("--hold", `${hold}ms`);
          void caption.offsetWidth;   // relance le trait qui se remplit
          caption.classList.add("is-on");
        }
      }
    }

    function next() {
      const [step, hold] = steps[index % steps.length];
      index++;
      show(step, hold);
      timer = window.setTimeout(next, hold);
    }

    if (calm.matches) {
      frame.dataset.state = "strip";
      captions.forEach((caption) => caption.classList.add("is-on"));
      return;
    }
    new IntersectionObserver(([entry]) => {
      window.clearTimeout(timer);
      if (entry.isIntersecting) {
        index = 0;
        next();
      } else {
        frame.dataset.state = "page";
        captions.forEach((caption) => caption.classList.remove("is-on"));
      }
    }, { threshold: 0.45 }).observe(frame);
  }

  // ---------- mise en route ----------
  // D'abord ce qui rend la page lisible, puis le décor : si l'un des morceaux
  // échoue, les autres vont au bout et aucun texte ne reste caché.
  function start(part) {
    try { part(); } catch (error) { console.error(error); }
  }

  // L'entrée en scène : le texte se lève seul (style.css), l'horizon derrière lui
  // dès que son image est prête. Le dessin animé ne démarre qu'ensuite, pour ne pas la retarder.
  function entrance() {
    const still = horizonBox.querySelector("img");
    let done = false;
    const ready = () => {
      if (done) return;
      done = true;
      requestAnimationFrame(() => root.classList.add("is-ready"));
      start(horizon);
    };
    if (still.complete) ready();
    else {
      still.addEventListener("load", ready, { once: true });
      still.addEventListener("error", ready, { once: true });
      window.setTimeout(ready, 2500);
    }
  }

  function heavens() {
    if (!context) return;
    resize();
    window.addEventListener("resize", () => { resize(); mapNames(); measure(); draw(performance.now()); });
    calm.addEventListener("change", animate);
    animate();
  }

  start(reveals);
  start(skyMap);
  start(measure);
  start(buttons); start(glows);
  window.addEventListener("scroll", onScroll, { passive: true });
  start(entrance);
  window.velaReady = true;   // sinon la page se montre seule (index.html)
  start(heavens);
  if (!context) window.addEventListener("resize", measure);
  start(windowDemo);
  start(clips);
  start(player);
})();
