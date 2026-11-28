// Le bloqueur de publicité fait-il son travail ? Depuis la page ouverte dans
// Vela, demande quelques adresses de régies publicitaires et de pisteurs, et
// une adresse ordinaire en témoin.
//   node adblock_probe.mjs <port DevTools>
const port = process.argv[2];
const URLS = [
  ["témoin (doit charger)", "https://www.wikipedia.org/static/favicon/wikipedia.ico"],
  ["DoubleClick (identifiant pub)", "https://googleads.g.doubleclick.net/pagead/id"],
  ["DoubleClick (annonce)", "https://ad.doubleclick.net/ddm/adj/N1234.vela/B1;sz=300x250"],
  ["Google Ads (mesure)", "https://pagead2.googlesyndication.com/pagead/gen_204?id=vela"],
  ["Xandr / AppNexus", "https://ib.adnxs.com/ut/v3/prebid"],
  ["PubMatic", "https://ads.pubmatic.com/AdServer/js/pwt/1/1/pwt.js"],
  ["Criteo", "https://bidder.criteo.com/cdb?profileId=1"],
  ["Taboola", "https://cdn.taboola.com/libtrc/loader.js"],
  ["Facebook (pixel)", "https://www.facebook.com/tr?id=1&ev=PageView"],
];
const PROBE = `(async () => {
  const out = {};
  for (const [name, url] of ${JSON.stringify(URLS)}) {
    try { await fetch(url, { mode: "no-cors", cache: "no-store" }); out[name] = "chargé"; }
    catch (error) { out[name] = "bloqué"; }
  }
  return JSON.stringify(out);
})()`;

let targets;
for (let attempt = 0; attempt < 40; attempt++) {
  try {
    targets = await (await fetch(`http://127.0.0.1:${port}/json/list`)).json();
    if (targets.some((t) => t.type === "page" && t.url.startsWith("https://example.com"))) break;
  } catch {}
  await new Promise((r) => setTimeout(r, 500));
}
const target = targets?.find((t) => t.type === "page" && t.url.startsWith("https://example.com"));
if (!target) { console.error("page introuvable"); process.exit(1); }
console.log("extensions vues par DevTools :", targets.filter((t) => t.url.startsWith("chrome-extension://") || t.type === "service_worker").map((t) => t.type + " " + (t.title || t.url).slice(0, 50)));
const socket = new WebSocket(target.webSocketDebuggerUrl);
await new Promise((resolve, reject) => { socket.onopen = resolve; socket.onerror = reject; });
const reply = new Promise((resolve) => {
  socket.onmessage = (event) => { const m = JSON.parse(event.data); if (m.id === 1) resolve(m); };
});
socket.send(JSON.stringify({ id: 1, method: "Runtime.evaluate", params: { expression: PROBE, awaitPromise: true, returnByValue: true } }));
const message = await reply;
socket.close();
console.log(JSON.stringify(JSON.parse(message.result.result.value), null, 2));
