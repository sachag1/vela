// Évalué à la demande par `pip.rs`, dans un monde isolé de la page (elle ne
// voit rien de ce qui se passe ici). `op` :
//   look   dit quelle vidéo mérite de flotter, sans rien changer ;
//   enter  la fait flotter ;
//   wait   attend qu'elle cesse de flotter et dit comment ;
//   exit   la remet à sa place.
// `manual` : demandé par l'utilisateur, donc sans les filtres de l'automatique.
((op, manual) => {
  const AD = 'ins.adsbygoogle, [id^="google_ads"], [id^="div-gpt-ad"], [data-ad-slot]';

  const videos = () => {
    const found = [...document.querySelectorAll('video')];
    if (found.length) return found;
    // Certains lecteurs cachent la leur dans un composant.
    const search = (root) => {
      for (const element of root.querySelectorAll('*')) {
        if (!element.shadowRoot) continue;
        found.push(...element.shadowRoot.querySelectorAll('video'));
        search(element.shadowRoot);
      }
    };
    search(document);
    return found;
  };

  // La valeur d'une vidéo : rien si elle ne doit pas sortir, sinon sa surface,
  // loin derrière toute vidéo qu'on entend.
  const weigh = (video) => {
    const box = video.getBoundingClientRect();
    const area = box.width * box.height;
    if (!video.videoWidth || video.readyState < 1) return null;
    const style = getComputedStyle(video);
    const shown = area > 0 && style.visibility !== 'hidden' && style.display !== 'none';
    const audible = !video.muted && video.volume > 0 && video.webkitAudioDecodedByteCount !== 0;
    const playing = !video.paused && !video.ended;
    const result = { audible: audible && playing, score: area + (playing ? 1e8 : 0) + (audible && playing ? 1e9 : 0) };
    if (manual) return shown || playing ? result : null;
    if (!playing || !shown || box.width < 200 || box.height < 110 || video.closest(AD)) return null;
    if (audible) return result;
    // Muette : seulement une vraie vidéo principale, pas un décor.
    const across = Math.min(box.right, innerWidth) - Math.max(box.left, 0);
    const down = Math.min(box.bottom, innerHeight) - Math.max(box.top, 0);
    const seen = across > 0 && down > 0 ? across * down : 0;
    const decor = video.loop || (video.autoplay && video.muted && !video.controls && video.duration < 300);
    const main = box.width >= 480 && seen >= innerWidth * innerHeight * 0.3 && video.duration >= 60;
    return main && !decor ? result : null;
  };

  const best = () => {
    let chosen = null;
    let forbidden = false;
    for (const video of videos()) {
      const worth = weigh(video);
      if (!worth) continue;
      if (!manual && video.disablePictureInPicture) {
        forbidden = true;
        continue;
      }
      if (!chosen || worth.score > chosen.score) chosen = { video, ...worth };
    }
    return { chosen, forbidden };
  };

  if (op === 'look') {
    const frames = [...document.querySelectorAll('iframe')].filter((frame) => {
      const box = frame.getBoundingClientRect();
      return box.width >= 200 && box.height >= 110;
    }).length;
    const { chosen, forbidden } = best();
    return {
      floating: !!document.pictureInPictureElement,
      allowed: document.pictureInPictureEnabled,
      forbidden,
      score: chosen ? chosen.score : 0,
      audible: !!chosen && chosen.audible,
      frames,
    };
  }

  if (op === 'enter') {
    if (document.pictureInPictureElement) return true;
    const { chosen } = best();
    if (!chosen) return false;
    const video = chosen.video;
    // (interdit par la page, mais demandé par l'utilisateur)
    const refused = video.disablePictureInPicture;
    if (refused) video.disablePictureInPicture = false;
    return video.requestPictureInPicture().then(
      () => true,
      (error) => {
        if (refused) video.disablePictureInPicture = true;
        throw error;
      },
    );
  }

  if (op === 'wait') {
    const video = document.pictureInPictureElement;
    if (!video) return { paused: false, early: true };
    return new Promise((done) => {
      video.addEventListener(
        'leavepictureinpicture',
        // (fermer la petite fenêtre met en pause, revenir à l'onglet non ; la
        // pause peut arriver juste après)
        () => setTimeout(() => done({ paused: video.paused, early: false }), 120),
        { once: true },
      );
    });
  }

  if (op === 'exit') {
    return document.pictureInPictureElement ? document.exitPictureInPicture().then(() => true) : false;
  }
  return null;
})
