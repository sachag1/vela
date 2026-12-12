// Où l'on en est dans la page : la hauteur de défilement et, s'il y a une
// vidéo ou un son, son instant. C'est ce qui permet de reprendre la page au
// même endroit sur un autre appareil du compte. Rien du contenu de la page
// n'est lu : seulement ces deux nombres.
(() => {
  if (window.top !== window || window.__velaPosition) return;
  window.__velaPosition = true;
  let last = '';
  let timer = 0;

  const media = () => {
    let best = null;
    for (const element of document.querySelectorAll('video, audio')) {
      if (!isFinite(element.duration) || element.duration < 60) continue;
      if (!best || (!element.paused && best.paused) || element.duration > best.duration) best = element;
    }
    return best;
  };

  const report = () => {
    timer = 0;
    try {
      const page = document.scrollingElement || document.documentElement;
      const room = page.scrollHeight - window.innerHeight;
      const scroll = room > 40 ? Math.min(1, Math.max(0, window.scrollY / room)) : 0;
      const playing = media();
      const message = {
        vela: 'position',
        scroll: Math.round(scroll * 10000) / 10000,
        time: playing ? Math.floor(playing.currentTime) : -1,
        duration: playing ? Math.floor(playing.duration) : -1,
      };
      const text = JSON.stringify(message);
      if (text === last) return;
      last = text;
      window.chrome.webview.postMessage(message);
    } catch (error) {}
  };

  // Au plus un envoi par seconde ; tout de suite quand la page passe derrière.
  const soon = () => {
    if (!timer) timer = setTimeout(report, 1000);
  };
  window.addEventListener('scroll', soon, { passive: true, capture: true });
  for (const name of ['pause', 'seeked', 'ended']) document.addEventListener(name, soon, true);
  document.addEventListener('visibilitychange', () => {
    if (document.visibilityState === 'hidden') report();
  });
  window.addEventListener('pagehide', report);
  // Quelque chose a été écrit dans la page : un signal, jamais le contenu.
  let typed = false;
  window.addEventListener('input', () => {
    if (typed) return;
    typed = true;
    try { window.chrome.webview.postMessage({ vela: 'dirty' }); } catch (error) {}
  }, { passive: true, capture: true });
  // Une lecture en cours avance sans aucun événement.
  setInterval(() => {
    const playing = media();
    if (playing && !playing.paused) report();
  }, 5000);

  // Reprendre là où un autre appareil en était. `scroll` : la part de la page
  // déjà défilée ; `time` : l'instant de la vidéo, ou un nombre négatif.
  window.__velaRestore = (scroll, time) => {
    try {
      let moved = false;
      const stop = () => { moved = true; };
      for (const name of ['wheel', 'keydown', 'touchstart', 'mousedown']) {
        window.addEventListener(name, stop, { passive: true, capture: true, once: true });
      }
      // La page grandit en se chargeant : on réessaie quelques secondes, et
      // on s'arrête dès que la personne prend la main.
      let tries = 0;
      const place = () => {
        if (moved || scroll <= 0) return;
        const page = document.scrollingElement || document.documentElement;
        const room = page.scrollHeight - window.innerHeight;
        const wanted = Math.round(room * scroll);
        if (Math.abs(window.scrollY - wanted) > 4) window.scrollTo(0, wanted);
        if (++tries < 16) setTimeout(place, 400);
      };
      place();

      if (time > 0) {
        let waited = 0;
        const seek = () => {
          const playing = media();
          if (playing && playing.readyState >= 1) {
            if (time < playing.duration - 5 && Math.abs(playing.currentTime - time) > 3) playing.currentTime = time;
            return;
          }
          if (++waited < 40) setTimeout(seek, 500);
        };
        seek();
      }
    } catch (error) {}
  };
})();
