// Interroge une page ouverte dans un navigateur à base de Chromium, par son
// port DevTools, sur ce que le moteur sait faire : codecs, DRM, passkeys.
// Le même script sert pour les deux prototypes et pour Chrome, en référence.
//
//   node probe.mjs <port> [fragment de l'adresse de la page, défaut example.com]

const port = process.argv[2];
const wanted = process.argv[3] ?? "example.com";
if (!port) {
  console.error("usage: node probe.mjs <port> [fragment d'adresse]");
  process.exit(2);
}

const PROBE = `(async () => {
  const out = {};
  out.userAgent = navigator.userAgent;
  out.brands = navigator.userAgentData
    ? navigator.userAgentData.brands.map((b) => b.brand + " " + b.version)
    : null;

  const video = document.createElement("video");
  const types = {
    h264: 'video/mp4; codecs="avc1.42E01E"',
    h264_high: 'video/mp4; codecs="avc1.640028"',
    aac: 'audio/mp4; codecs="mp4a.40.2"',
    hevc: 'video/mp4; codecs="hvc1.1.6.L93.B0"',
    vp9: 'video/webm; codecs="vp9"',
    av1: 'video/mp4; codecs="av01.0.05M.08"',
    opus: 'audio/webm; codecs="opus"',
    mp3: "audio/mpeg",
  };
  out.codecs = {};
  for (const [name, type] of Object.entries(types)) {
    const mse = !!(window.MediaSource && MediaSource.isTypeSupported(type));
    out.codecs[name] = (video.canPlayType(type) || "non") + (mse ? " / MSE oui" : " / MSE non");
  }

  const config = [{
    initDataTypes: ["cenc"],
    videoCapabilities: [
      { contentType: 'video/mp4; codecs="avc1.42E01E"' },
      { contentType: 'video/webm; codecs="vp9"' },
    ],
  }];
  out.drm = {};
  for (const system of [
    "com.widevine.alpha",
    "com.microsoft.playready.recommendation",
    "com.microsoft.playready",
    "org.w3.clearkey",
  ]) {
    try {
      const access = await navigator.requestMediaKeySystemAccess(system, config);
      out.drm[system] = "oui : " + access.getConfiguration().videoCapabilities
        .map((c) => c.contentType).join(" | ");
    } catch (error) {
      out.drm[system] = "non (" + error.name + ")";
    }
  }

  out.passkeys = { api: !!window.PublicKeyCredential };
  if (window.PublicKeyCredential) {
    try {
      out.passkeys.windowsHello =
        await PublicKeyCredential.isUserVerifyingPlatformAuthenticatorAvailable();
    } catch (error) { out.passkeys.windowsHello = "erreur " + error.name; }
    try {
      out.passkeys.remplissageAuto =
        await PublicKeyCredential.isConditionalMediationAvailable?.();
    } catch (error) {}
    try {
      out.passkeys.capacites = await PublicKeyCredential.getClientCapabilities?.();
    } catch (error) {}
  }

  out.lectureH264 = await new Promise((resolve) => {
    const player = document.createElement("video");
    player.muted = true;
    player.src = "https://interactive-examples.mdn.mozilla.net/media/cc0-videos/flower.mp4";
    const timer = setTimeout(() => resolve("délai dépassé, readyState=" + player.readyState), 15000);
    player.onloadeddata = () => {
      clearTimeout(timer);
      resolve("oui, " + player.videoWidth + "x" + player.videoHeight);
    };
    player.onerror = () => {
      clearTimeout(timer);
      resolve("non, erreur " + (player.error && player.error.code) + " " + (player.error && player.error.message));
    };
    document.body.appendChild(player);
    player.play().catch(() => {});
  });

  out.imageDansImage = document.pictureInPictureEnabled;
  return JSON.stringify(out);
})()`;

async function main() {
  let targets;
  for (let attempt = 0; attempt < 40; attempt++) {
    try {
      targets = await (await fetch(`http://127.0.0.1:${port}/json/list`)).json();
      if (targets.some((t) => t.type === "page" && t.url.includes(wanted))) break;
    } catch {}
    await new Promise((r) => setTimeout(r, 500));
  }
  const target = targets?.find((t) => t.type === "page" && t.url.includes(wanted));
  if (!target) {
    console.error("page introuvable sur le port", port, targets?.map((t) => t.url));
    process.exit(1);
  }

  const socket = new WebSocket(target.webSocketDebuggerUrl);
  await new Promise((resolve, reject) => {
    socket.onopen = resolve;
    socket.onerror = reject;
  });
  const reply = new Promise((resolve) => {
    socket.onmessage = (event) => {
      const message = JSON.parse(event.data);
      if (message.id === 1) resolve(message);
    };
  });
  socket.send(JSON.stringify({
    id: 1,
    method: "Runtime.evaluate",
    params: { expression: PROBE, awaitPromise: true, returnByValue: true, userGesture: true },
  }));
  const message = await reply;
  socket.close();
  if (message.result?.exceptionDetails) {
    console.error(JSON.stringify(message.result.exceptionDetails, null, 2));
    process.exit(1);
  }
  console.log(JSON.stringify(JSON.parse(message.result.result.value), null, 2));
}

main();
