// Remplit et envoie le formulaire de la page de connexion d'essai, par le port
// DevTools, comme le ferait un clavier (Input.insertText, touche Entrée).
//   node login.mjs <port> <identifiant> <mot de passe>
const [port, user, secret] = process.argv.slice(2);

let targets;
for (let attempt = 0; attempt < 40; attempt++) {
  try {
    targets = await (await fetch(`http://127.0.0.1:${port}/json/list`)).json();
    if (targets.some((t) => t.type === "page" && t.url.includes("login.html"))) break;
  } catch {}
  await new Promise((r) => setTimeout(r, 500));
}
const target = targets?.find((t) => t.type === "page" && t.url.includes("login.html"));
if (!target) {
  console.error("page de connexion introuvable");
  process.exit(1);
}

const socket = new WebSocket(target.webSocketDebuggerUrl);
await new Promise((resolve, reject) => { socket.onopen = resolve; socket.onerror = reject; });
let next = 0;
const waiting = new Map();
socket.onmessage = (event) => {
  const message = JSON.parse(event.data);
  waiting.get(message.id)?.(message);
};
const send = (method, params = {}) => new Promise((resolve) => {
  const id = ++next;
  waiting.set(id, resolve);
  socket.send(JSON.stringify({ id, method, params }));
});
const evaluate = (expression) => send("Runtime.evaluate", { expression, userGesture: true });

await evaluate(`document.getElementById("user").focus()`);
await send("Input.insertText", { text: user });
await evaluate(`document.getElementById("pass").focus()`);
await send("Input.insertText", { text: secret });
const enter = { key: "Enter", code: "Enter", windowsVirtualKeyCode: 13, nativeVirtualKeyCode: 13 };
await send("Input.dispatchKeyEvent", { type: "rawKeyDown", ...enter });
await send("Input.dispatchKeyEvent", { type: "char", text: "\r", ...enter });
await send("Input.dispatchKeyEvent", { type: "keyUp", ...enter });
await new Promise((r) => setTimeout(r, 1500));
socket.close();
console.log("formulaire envoyé");
