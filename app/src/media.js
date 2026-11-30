// Injecté dans chaque page à sa création (voir `engine.rs`). Il dit à Vela ce
// que la page joue (titre, lecture ou pause) pour le lecteur de la barre
// latérale, et sait appuyer sur ses boutons (lecture, précédent, suivant).
// Cadre principal seulement ; tout est dans des try/catch : ce script ne doit
// jamais déranger la page.
(() => {
  try {
    if (window !== window.top || window.__velaMedia) return;

    // Les gestionnaires que la page donne à `mediaSession` : c'est par eux que
    // YouTube, Spotify et les autres savent passer au morceau suivant.
    const handlers = {};
    const session = navigator.mediaSession;
    if (session && typeof session.setActionHandler === 'function') {
      const original = session.setActionHandler.bind(session);
      session.setActionHandler = function (action, handler) {
        // (d'abord l'original : s'il refuse l'action, rien n'est retenu)
        const result = original(action, handler);
        try {
          handlers[action] = handler || null;
        } catch (_) {}
        return result;
      };
    }

    let last = null; // le dernier élément audio ou vidéo actif
    let sent = 0;
    let timer = 0;
    let previous = '';
    let polling = 0;

    const playing = () => !!last && !last.paused && !last.ended;

    const post = () => {
      timer = 0;
      if (!last) return;
      try {
        const meta = session && session.metadata;
        const message = {
          vela: 'media',
          playing: playing(),
          title: (meta && meta.title) || document.title || '',
          artist: (meta && meta.artist) || '',
          next: !!handlers.nexttrack,
          previous: !!handlers.previoustrack,
        };
        // Rien si rien n'a changé depuis le dernier message.
        const json = JSON.stringify(message);
        if (json === previous) return;
        previous = json;
        sent = Date.now();
        window.chrome.webview.postMessage(message);
      } catch (_) {}
    };

    // Au plus un message toutes les 250 ms.
    const schedule = () => {
      if (timer) return;
      timer = setTimeout(post, Math.max(0, 250 - (Date.now() - sent)));
    };

    const track = (event) => {
      try {
        const element = event.target;
        if (!element || (element.tagName !== 'AUDIO' && element.tagName !== 'VIDEO')) return;
        // Une vidéo d'ambiance (muette, en boucle) n'est pas de la musique.
        if (element.tagName === 'VIDEO' && element.muted && element.loop) return;
        if (event.type === 'emptied' && element !== last) return;
        last = element;
        schedule();
        // Le titre peut changer sans événement (morceau suivant) : on le
        // relit une fois par seconde, tant qu'un média a joué.
        if (!polling) polling = setInterval(schedule, 1000);
      } catch (_) {}
    };
    for (const name of ['play', 'pause', 'ended', 'emptied']) {
      document.addEventListener(name, track, true);
    }

    window.__velaMedia = (action) => {
      try {
        if (action === 'toggle') {
          const handler = handlers[playing() ? 'pause' : 'play'];
          if (handler) {
            handler({ action: playing() ? 'pause' : 'play' });
          } else if (last) {
            if (playing()) last.pause();
            else last.play();
          }
        } else if (action === 'next') {
          if (handlers.nexttrack) handlers.nexttrack({ action: 'nexttrack' });
        } else if (action === 'previous') {
          if (handlers.previoustrack) handlers.previoustrack({ action: 'previoustrack' });
          else if (last) last.currentTime = 0;
        }
        schedule();
      } catch (_) {}
    };
  } catch (_) {}
})();
