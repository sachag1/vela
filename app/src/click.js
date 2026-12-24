// Dit au moteur avec quoi l'on vient de cliquer dans la page : bouton, touches
// tenues, endroit. WebView2 ne le dit pas quand une page demande une nouvelle
// fenêtre ; c'est ce qui permet de distinguer un clic ordinaire sur un lien
// (aperçu flottant) d'un clic du milieu ou d'un Ctrl+clic (onglet derrière).
(() => {
  if (window.__velaClick) return;
  window.__velaClick = true;
  const post = (event) => {
    try {
      window.chrome.webview.postMessage({
        vela: "click",
        kind: event.type,
        button: event.button,
        held: event.ctrlKey || event.metaKey || event.shiftKey,
        top: window === window.top,
        x: event.clientX,
        y: event.clientY,
      });
    } catch (_) {}
  };
  for (const kind of ["mousedown", "click", "auxclick", "contextmenu"]) {
    window.addEventListener(kind, post, true);
  }
  // Entrée sur un lien : une navigation voulue, comme un clic.
  window.addEventListener("keydown", (event) => {
    if (event.key !== "Enter" || !event.isTrusted) return;
    try {
      window.chrome.webview.postMessage({ vela: "enter" });
    } catch (_) {}
  }, true);
})();
