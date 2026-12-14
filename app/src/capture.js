// Évalué par `capture.rs` dans un monde isolé de la page, le temps d'une
// capture entière. `op` :
//   view     les mesures de la partie visible, sans rien changer ;
//   prepare  fait défiler la page jusqu'en bas pour que tout se charge, la
//            remonte, puis fige ce qui se répéterait, et rend ses mesures ;
//   at:1200  (très grande page, prise écran par écran) défile jusque-là,
//            cache ce qui resterait accroché à l'écran, et dit où l'on est ;
//   restore  remet tout comme avant.
((op) => {
  const root = document.scrollingElement || document.documentElement;
  const wait = (time) => new Promise((done) => setTimeout(done, time));
  const key = '__velaCapture';

  const measure = () => ({
    width: document.documentElement.clientWidth,
    height: document.documentElement.clientHeight,
    ratio: devicePixelRatio,
    pageWidth: root.scrollWidth,
    pageHeight: Math.max(root.scrollHeight, document.documentElement.clientHeight),
  });

  if (op === 'view') return measure();

  if (op === 'restore') {
    const kept = globalThis[key];
    if (!kept) return false;
    delete globalThis[key];
    // (à rebours : un élément touché deux fois retrouve son premier état)
    for (const [element, style] of kept.styles.reverse()) {
      // (lu d'abord : sinon le moteur laisse un attribut vide)
      if (style === null && element.getAttribute('style') !== null) element.removeAttribute('style');
      else if (style !== null) element.setAttribute('style', style);
    }
    for (const image of kept.lazy || []) image.loading = 'lazy';
    scrollTo({ left: kept.x, top: kept.y, behavior: 'instant' });
    return true;
  }

  const everything = function* (from) {
    for (const element of from.querySelectorAll('*')) {
      yield element;
      if (element.shadowRoot) yield* everything(element.shadowRoot);
    }
  };

  const keep = (element, changes) => {
    globalThis[key].styles.push([element, element.getAttribute('style')]);
    for (const [name, value] of changes) element.style.setProperty(name, value, 'important');
  };
  const hide = (element) => keep(element, [['visibility', 'hidden'], ['opacity', '0'], ['transition', 'none']]);

  // (une page cachée ne redessine plus : on ne l'attend pas sans fin)
  const drawn = () => Promise.race([new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(done))), wait(400)]);

  // Un repère dans ce qu'on voit : certaines pages se décalent de quelques
  // pixels au premier défilement (un titre qui devient une barre).
  const anchor = (kept) => {
    kept.anchor = null;
    for (const y of [0.9, 0.8, 0.7, 0.6, 0.5]) {
      const element = document.elementFromPoint(innerWidth * 0.4, innerHeight * y);
      const box = element && element.getBoundingClientRect();
      if (!box || box.height > innerHeight) continue;
      kept.anchor = { element, top: box.top + scrollY };
      return;
    }
  };

  const at = async (top) => {
    const kept = globalThis[key];
    // (l'onglet a été quitté : il ne se dessine plus)
    if (!kept || document.hidden) return null;
    scrollTo({ left: 0, top: top + kept.shift, behavior: 'instant' });
    await drawn();
    if (top > 0) {
      const stuck = [];
      let seen = 0;
      for (const element of document.querySelectorAll('*')) {
        if (++seen > 60000) break;
        if (kept.hidden.has(element) || !/fixed|sticky/.test(getComputedStyle(element).position)) continue;
        kept.hidden.add(element);
        stuck.push(element);
      }
      stuck.forEach(hide);
      const moved = kept.anchor && kept.anchor.element.isConnected
        ? Math.round(kept.anchor.element.getBoundingClientRect().top + scrollY - kept.anchor.top) : 0;
      if (moved && Math.abs(moved) < innerHeight / 2) {
        kept.shift += moved;
        scrollBy({ top: moved, behavior: 'instant' });
      }
      if (stuck.length || moved) await drawn();
    }
    anchor(kept);
    return { y: scrollY - kept.shift };
  };
  if (op.startsWith('at:')) return at(Number(op.slice(3)));

  const prepare = async () => {
    const kept = { x: scrollX, y: scrollY, styles: [], hidden: new Set(), shift: 0 };
    globalThis[key] = kept;
    const started = performance.now();

    // Le contenu qui attend d'être vu pour se charger. (borné : certaines
    // pages s'allongent sans fin)
    kept.lazy = [...document.querySelectorAll('img[loading="lazy"]')];
    for (const image of kept.lazy) image.loading = 'eager';
    const step = Math.max(200, innerHeight * 0.8);
    for (let at = 0, turn = 0; at < root.scrollHeight && turn < 80 && performance.now() - started < 10000; at += step, turn++) {
      scrollTo({ top: at, behavior: 'instant' });
      await wait(60);
    }
    scrollTo({ top: root.scrollHeight, behavior: 'instant' });
    await wait(150);
    scrollTo({ left: 0, top: 0, behavior: 'instant' });
    const pending = [...document.images].filter((image) => !image.complete);
    await Promise.race([Promise.all(pending.map((image) => image.decode().catch(() => {}))), wait(2500)]);
    // (les apparitions au défilement finissent leur mouvement)
    await wait(350);

    // Un élément fixe ne doit paraître qu'une fois, à sa place : l'en-tête
    // reste en haut, ce qui est accroché au bas de l'écran disparaît. Un
    // élément collant reprend sa place dans la page.
    let inner = null;
    let seen = 0;
    for (const element of everything(document)) {
      if (++seen > 30000) break;
      const style = getComputedStyle(element);
      if (style.position === 'fixed') {
        const box = element.getBoundingClientRect();
        if (box.width && box.height && box.top >= innerHeight * 0.5) hide(element);
      } else if (style.position === 'sticky') {
        keep(element, [['position', 'relative'], ['top', 'auto'], ['bottom', 'auto'], ['left', 'auto'], ['right', 'auto'], ['transition', 'none']]);
      } else if (
        element.scrollHeight > element.clientHeight * 1.5 &&
        element.clientWidth * element.clientHeight > innerWidth * innerHeight * 0.4 &&
        /auto|scroll/.test(style.overflowY) &&
        element !== root && element !== document.body && element !== document.documentElement
      ) {
        inner = element;
      }
    }
    await drawn();
    const size = measure();
    // Une page qui défile dans un cadre à elle : la page n'a qu'un écran.
    return { ...size, elements: seen, inner: !!inner && size.pageHeight < innerHeight * 1.2 };
  };
  return prepare();
})
