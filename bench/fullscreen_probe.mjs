// Demande à la page ouverte dans Vela de passer en plein écran, comme le
// bouton d'un lecteur vidéo, puis d'en sortir.
//   node fullscreen_probe.mjs <port DevTools>
const port = process.argv[2];
let targets;
for (let attempt = 0; attempt < 40; attempt++) {
  try {
    targets = await (await fetch(`http://127.0.0.1:${port}/json/list`)).json();
    if (targets.some((t) => t.type === "page" && t.url.startsWith("https://example.com"))) break;
  } catch {}
  await new Promise((r) => setTimeout(r, 500));
}
const target = targets.find((t) => t.type === "page" && t.url.startsWith("https://example.com"));
const socket = new WebSocket(target.webSocketDebuggerUrl);
await new Promise((resolve, reject) => { socket.onopen = resolve; socket.onerror = reject; });
let next = 0;
const waiting = new Map();
socket.onmessage = (event) => { const m = JSON.parse(event.data); waiting.get(m.id)?.(m); };
const run = (expression) => new Promise((resolve) => {
  const id = ++next;
  waiting.set(id, (m) => resolve(m.result?.result?.value ?? JSON.stringify(m.result?.exceptionDetails ?? m)));
  socket.send(JSON.stringify({ id, method: "Runtime.evaluate", params: { expression, awaitPromise: true, returnByValue: true, userGesture: true } }));
});
console.log("entrée :", await run(`document.documentElement.requestFullscreen().then(() => "acceptée, " + innerWidth + "x" + innerHeight).catch((e) => "refusée : " + e.message)`));
await new Promise((r) => setTimeout(r, 1200));
console.log("sortie :", await run(`document.exitFullscreen().then(() => "faite").catch((e) => "refusée : " + e.message)`));
await new Promise((r) => setTimeout(r, 800));
socket.close();
