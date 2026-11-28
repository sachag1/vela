// Que deviennent les requêtes publicitaires de Google avec le bloqueur ?
// uBlock ne les fait pas toujours échouer : il peut les détourner vers une
// réponse vide. On regarde donc, par le protocole DevTools, où chaque requête
// aboutit réellement.
//   node adblock_google.mjs <port DevTools>
const port = process.argv[2];
const URLS = [
  "https://googleads.g.doubleclick.net/pagead/id",
  "https://ad.doubleclick.net/ddm/adj/N1234.vela/B1;sz=300x250",
  "https://pagead2.googlesyndication.com/pagead/gen_204?id=vela",
  "https://pagead2.googlesyndication.com/pagead/js/adsbygoogle.js",
];
const targets = await (await fetch(`http://127.0.0.1:${port}/json/list`)).json();
const target = targets.find((t) => t.type === "page" && t.url.startsWith("https://example.com"));
const socket = new WebSocket(target.webSocketDebuggerUrl);
await new Promise((resolve, reject) => { socket.onopen = resolve; socket.onerror = reject; });
let next = 0;
const waiting = new Map();
const seen = [];
socket.onmessage = (event) => {
  const m = JSON.parse(event.data);
  if (m.id) return waiting.get(m.id)?.(m);
  if (m.method === "Network.requestWillBeSent") {
    seen.push(`demande  ${m.params.request.url.slice(0, 90)}` + (m.params.redirectResponse ? `   (détournée, ${m.params.redirectResponse.status} ${m.params.redirectResponse.statusText})` : ""));
  } else if (m.method === "Network.responseReceived") {
    const r = m.params.response;
    seen.push(`réponse  ${r.url.slice(0, 90)}   ${r.status} depuis ${r.remoteIPAddress || "aucun serveur"}`);
  } else if (m.method === "Network.loadingFailed") {
    seen.push(`échec    ${m.params.errorText}` + (m.params.blockedReason ? ` (${m.params.blockedReason})` : ""));
  }
};
const send = (method, params = {}) => new Promise((resolve) => {
  const id = ++next; waiting.set(id, resolve); socket.send(JSON.stringify({ id, method, params }));
});
await send("Network.enable");
for (const url of URLS) {
  await send("Runtime.evaluate", { expression: `fetch(${JSON.stringify(url)}, {mode: "no-cors", cache: "no-store"}).catch(() => {})`, awaitPromise: true });
}
await new Promise((r) => setTimeout(r, 1500));
socket.close();
console.log(seen.join("\n"));
