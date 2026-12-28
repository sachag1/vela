// Vela, le site : le ciel étoilé, la constellation qui se trace, l'horizon animé
// de l'arrivée et son fondu, les apparitions et la démonstration du panneau latéral.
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
  const arrivalFilm = document.getElementById("arrival-film");
  const departureFilm = document.getElementById("departure-film");
  let faded = false;   // le film de l'arrivée est devenu invisible
  function measure() {
    scrollY = window.scrollY;
    const view = window.innerHeight;

    // L'arrivée : le texte s'efface d'abord, puis le film se fond dans le ciel.
    const p = clamp(scrollY / Math.max(1, arrival.offsetHeight - view));
    arrival.style.setProperty("--p", p.toFixed(4));
    arrival.style.setProperty("--text", (1 - smooth(clamp(p / 0.3))).toFixed(4));
    arrival.style.setProperty("--fade", (1 - smooth(clamp((p - 0.32) / 0.6))).toFixed(4));
    arrivalFilm.rise = p;
    const last = departureFilm.getBoundingClientRect();
    departureFilm.rise = clamp((view - last.top) / Math.max(1, last.height));
    if (p >= 0.92 !== faded) { faded = !faded; arrivalFilm.dispatchEvent(new Event("fade")); }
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
  // Un astre sombre, son arête de lumière, un halo qui part en poussière et le
  // soleil qui se lève derrière quand on descend dans la page. Dessiné par la
  // carte graphique au rythme de l'écran. L'image fixe reste dessous : elle
  // seule se voit sans WebGL, sur petit écran ou quand on préfère le calme.
  const WATER_START = 40;   // l'instant que montrent les images fixes, en secondes
  const WATER = `
precision highp float;
uniform vec2 size;
uniform float time;
uniform float seed;
uniform float rise;
uniform vec3 pointer;   // la souris : sa place, et sa présence de 0 à 1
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
  if (seed > 0.5) { p.x = -p.x; mouse.x = -mouse.x; }
  float t = time * 0.05;
  // La souris : tout le décor se décale un peu, et la lumière vient à elle.
  p += mouse * 0.02 * pointer.z;
  vec2 reach = p - mouse;
  float near = exp(-dot(reach, reach) * 11.0) * pointer.z;
  // Le bord de l'astre : un très grand cercle qui respire, ondule à peine, et
  // monte dans le cadre à mesure qu'on descend dans la page.
  float radius = 1.58;
  vec2 centre = vec2(0.62 + 0.09 * sin(t * 1.3) - 0.10 * rise, -1.52 + 0.06 * sin(t * 1.7) + 0.34 * rise);
  vec2 from = p - centre;
  float d = length(from) - radius;
  d += 0.022 * sin(p.x * 2.6 + t * 2.4) + 0.012 * sin(p.x * 5.2 - t * 1.8);
  d -= 0.03 * near;   // le bord se soulève vers la souris
  // La poussière scintille : chaque grain passe doucement d'une valeur à l'autre.
  float beat = time * 1.6;
  float dust = mix(hash(gl_FragCoord.xy + floor(beat) * 13.0), hash(gl_FragCoord.xy + (floor(beat) + 1.0) * 13.0), smoothstep(0.0, 1.0, fract(beat)));
  vec3 colour = vec3(0.012, 0.016, 0.034) + vec3(0.0, 0.006, 0.02) * (0.5 - p.y);
  float sky = smoothstep(-0.0015, 0.0015, d);
  // Les étoiles sont plus loin : elles glissent moins vite que l'astre.
  colour += stars(p + vec2(t * 0.03, -0.12 * rise)) * sky * smoothstep(0.02, 0.3, d) * (1.0 + 2.5 * near);
  // Le soleil, encore caché : un point du bord qui s'éclaire et se déplace.
  float angle = atan(from.x, from.y);
  float where = -0.20 + 0.07 * sin(t * 1.1) + 0.16 * rise;
  float sun = exp(-pow((angle - where) / (0.09 + 0.05 * rise), 2.0));
  float dawn = 0.35 + 0.65 * smoothstep(0.0, 0.7, rise);
  // Le halo : dense au bord, puis une poussière de plus en plus rare.
  float far = max(d, 0.0);
  float halo = exp(-far * (5.5 - 2.2 * rise)) * (1.0 + 0.7 * sun * dawn + 0.9 * near);
  float specks = smoothstep(0.0, 0.3, min(halo, 1.0) * 1.25 - dust);
  vec3 blue = mix(vec3(0.03, 0.12, 0.72), vec3(0.20, 0.52, 1.0), exp(-far * 13.0));
  colour += sky * blue * (0.30 * halo + 0.95 * halo * specks);
  // L'arête : un trait blanc, puis une frange chaude, comme un lever de soleil vu de l'espace.
  colour += sky * vec3(1.0, 0.97, 0.92) * exp(-far * 420.0) * (1.2 + 2.6 * sun * dawn + 2.0 * near);
  colour += sky * vec3(0.55, 0.78, 1.0) * exp(-far * 60.0) * (0.55 + 0.8 * sun * dawn);
  float inner = max(-d, 0.0);
  float side = 0.5 + 0.5 * sin(p.x * 1.7 + t * 1.5 + 0.6);
  vec3 warm = mix(vec3(1.0, 0.56, 0.16), vec3(1.0, 0.26, 0.42), side);
  float glowIn = exp(-inner * 16.0);
  colour += (1.0 - sky) * warm * (exp(-inner * 95.0) * 0.95 + glowIn * 0.22 * smoothstep(0.0, 0.3, glowIn * 1.2 - dust)) * (1.0 + 0.9 * sun * dawn + 1.2 * near);
  // L'éclat du soleil : un cœur chaud et un long trait horizontal.
  vec2 spot = p - (centre + radius * vec2(sin(where), cos(where)));
  float core = exp(-dot(spot, spot) * 90.0) + 0.45 * exp(-length(spot) * 7.0);
  float streak = exp(-abs(spot.y) * 130.0) * exp(-abs(spot.x) * 3.2);
  colour += vec3(1.0, 0.86, 0.66) * (core * (0.1 + 0.9 * sky) + streak * 0.8 * (0.3 + 0.7 * sky)) * dawn * 0.75;
  // Un second arc, plus loin, à peine visible.
  float arc = abs(length(p - vec2(-1.35, 1.25 - 0.2 * rise)) - 1.42 - 0.01 * sin(p.y * 3.0 + t * 2.0));
  float mist = exp(-arc * 12.0);
  colour += vec3(0.45, 0.35, 1.0) * (exp(-arc * 300.0) * 0.35 + mist * 0.10 * smoothstep(0.0, 0.3, mist - dust)) * smoothstep(0.0, 0.25, d);
  colour += (hash(gl_FragCoord.xy) - 0.5) * 0.02;
  gl_FragColor = vec4(colour, 1.0);
}`;

  function water(film) {
    const canvas = film.querySelector(".film__water");
    const gl = canvas.getContext("webgl", { alpha: false, antialias: false, powerPreference: "low-power" });
    if (!gl) return null;
    const program = gl.createProgram();
    for (const [kind, source] of [[gl.VERTEX_SHADER, "attribute vec2 at; void main() { gl_Position = vec4(at, 0.0, 1.0); }"], [gl.FRAGMENT_SHADER, WATER]]) {
      const shader = gl.createShader(kind);
      gl.shaderSource(shader, source);
      gl.compileShader(shader);
      gl.attachShader(program, shader);
    }
    gl.bindAttribLocation(program, 0, "at");
    gl.linkProgram(program);
    if (!gl.getProgramParameter(program, gl.LINK_STATUS)) return null;
    gl.useProgram(program);
    gl.bindBuffer(gl.ARRAY_BUFFER, gl.createBuffer());
    gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([-1, -1, 3, -1, -1, 3]), gl.STATIC_DRAW);
    gl.enableVertexAttribArray(0);
    gl.vertexAttribPointer(0, 2, gl.FLOAT, false, 0, 0);
    const size = gl.getUniformLocation(program, "size");
    const time = gl.getUniformLocation(program, "time");
    const rise = gl.getUniformLocation(program, "rise");
    const pointer = gl.getUniformLocation(program, "pointer");
    gl.uniform1f(gl.getUniformLocation(program, "seed"), Number(canvas.dataset.seed || 0));

    let running = false, lost = false, began = 0, elapsed = 0, risen = film.rise || 0, last = 0;
    const mouse = [0, 0, 0];   // où la lumière en est, en route vers la souris
    function frame(now) {
      if (!running || lost) return;
      // Un point de l'écran suffit : au-delà, la finesse ne se verrait pas.
      const wide = Math.max(1, Math.round(canvas.clientWidth)), high = Math.max(1, Math.round(canvas.clientHeight));
      if (canvas.width !== wide || canvas.height !== high) { canvas.width = wide; canvas.height = high; gl.viewport(0, 0, wide, high); }
      if (!began) began = now - elapsed;
      elapsed = now - began;
      gl.uniform2f(size, wide, high);
      gl.uniform1f(time, WATER_START + elapsed / 1000);
      // La montée suit le défilement avec un peu de retard, sans à-coup.
      risen += ((film.rise || 0) - risen) * (last ? 1 - Math.exp(-(now - last) / 140) : 1);
      const aim = film.pointer || [mouse[0], mouse[1], 0];
      const step = last ? 1 - Math.exp(-(now - last) / 220) : 1;
      for (let k = 0; k < 3; k++) mouse[k] += (aim[k] - mouse[k]) * step;
      last = now;
      gl.uniform1f(rise, risen);
      gl.uniform3f(pointer, mouse[0], mouse[1], mouse[2]);
      gl.drawArrays(gl.TRIANGLES, 0, 3);
      film.classList.add("is-playing");
      requestAnimationFrame(frame);
    }
    canvas.addEventListener("webglcontextlost", (event) => { event.preventDefault(); lost = true; film.classList.remove("is-playing"); });
    return (on) => {
      if (on === running) return;
      running = on;
      began = 0;   // le temps reprend où il s'était arrêté
      last = 0;
      if (on) requestAnimationFrame(frame);
    };
  }

  // Lancé seulement à l'approche, sur grand écran, et arrêté hors champ.
  function films() {
    const connection = navigator.connection;
    if (calm.matches || narrow.matches || (connection && connection.saveData)) return;
    const runs = new Map();
    const watcher = new IntersectionObserver((entries) => {
      for (const entry of entries) {
        const film = entry.target;
        film.near = entry.isIntersecting;
        if (!runs.has(film)) runs.set(film, entry.isIntersecting ? water(film) : undefined);
        const run = runs.get(film);
        if (run === undefined) runs.delete(film);
        else if (run) run(entry.isIntersecting && !(film === arrivalFilm && faded));
      }
    });
    document.querySelectorAll(".film").forEach((film) => watcher.observe(film));
    // La souris : sa place dans le cadre de chaque horizon, comme le dessin la compte.
    window.addEventListener("pointermove", (event) => {
      if (event.pointerType === "touch") return;
      for (const film of runs.keys()) {
        if (!film.near) continue;
        const box = film.getBoundingClientRect();
        const inside = event.clientX >= box.left && event.clientX <= box.right && event.clientY >= box.top && event.clientY <= box.bottom;
        let x = (event.clientX - box.left) / box.width - 0.5;
        if (root.dir === "rtl") x = -x;
        film.pointer = [x * box.width / box.height, 0.5 - (event.clientY - box.top) / box.height, inside ? 1 : 0];
      }
    }, { passive: true });
    root.addEventListener("pointerleave", () => { for (const film of runs.keys()) if (film.pointer) film.pointer[2] = 0; });
    // Fondu dans le ciel, l'horizon de l'arrivée ne tourne plus pour rien.
    arrivalFilm.addEventListener("fade", () => {
      const run = runs.get(arrivalFilm);
      if (run) run(!faded && arrivalFilm.near);
    });
    calm.addEventListener("change", () => {
      if (!calm.matches) return;
      for (const [film, run] of runs) if (run) { run(false); film.classList.remove("is-playing"); }
    });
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
          clip.play().catch(() => {});
        } else if (clip.dataset.loaded) {
          clip.pause();
        }
      }
    }, { rootMargin: "20% 0px" });
    document.querySelectorAll(".bar__clip").forEach((clip) => watcher.observe(clip));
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
    const still = arrival.querySelector(".film__still");
    let done = false;
    const ready = () => {
      if (done) return;
      done = true;
      requestAnimationFrame(() => root.classList.add("is-ready"));
      start(films);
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
    window.addEventListener("resize", () => { resize(); measure(); draw(performance.now()); });
    calm.addEventListener("change", animate);
    animate();
  }

  start(reveals);
  start(measure);
  window.addEventListener("scroll", onScroll, { passive: true });
  start(entrance);
  window.velaReady = true;   // sinon la page se montre seule (index.html)
  start(heavens);
  if (!context) window.addEventListener("resize", measure);
  start(windowDemo);
  start(clips);
  start(player);
})();
