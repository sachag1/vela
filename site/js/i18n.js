// Vela, le site : la page dans la langue de l'ordinateur. Le texte anglais est
// dans le HTML ; les traductions sont des fichiers du site (i18n/<langue>.json,
// faits par tools/site_i18n.mjs). Aucun service extérieur n'est appelé.
// « ?lang=xx » force une langue ; rien n'est gardé d'une visite à l'autre.
(() => {
  "use strict";

  const LANGUAGES = "af am ar as az be bg bn br bs ca ckb co cs cy da de dv el eo es et eu fa fi fo fr fy ga gd gl gu ha haw he hi hr ht hu hy id ig is it ja jv ka kk km kn ko ku ky la lb lo lt lv mg mi mk ml mn mr ms mt my ne nl no ny oc om or pa pl ps pt pt-PT qu ro ru rw sa sd si sk sl sm sn so sq sr st su sv sw ta te tg th ti tk tl tn tr tt ug uk ur uz vi wo xh yi yo zh-CN zh-TW zu".split(" ");
  const RTL = new Set(["ar", "ckb", "dv", "fa", "he", "ps", "sd", "ug", "ur", "yi"]);
  // Écritures qui demandent plus de hauteur et aucun resserrement.
  const TALL = new Set("am ar as bn ckb dv fa gu he hi ja ka km kn ko lo ml mr my ne or pa ps sa sd si ta te th ti ug ur yi zh-CN zh-TW".split(" "));
  const ALIASES = { iw: "he", in: "id", ji: "yi", jw: "jv", nb: "no", nn: "no", fil: "tl", mo: "ro", sh: "sr" };
  const root = document.documentElement;

  function match(tag) {
    const parts = tag.toLowerCase().replace(/_/g, "-").split("-");
    if (parts[0] === "zh" || parts[0] === "yue") {
      const traditional = parts[0] === "yue" || parts.some((part) => ["hant", "tw", "hk", "mo"].includes(part));
      return traditional && !parts.includes("hans") ? "zh-TW" : "zh-CN";
    }
    if (parts[0] === "pt" && parts[1] && parts[1] !== "br") return "pt-PT";
    const base = ALIASES[parts[0]] ?? parts[0];
    return base === "en" || LANGUAGES.includes(base) ? base : null;
  }

  const forced = new URLSearchParams(location.search).get("lang");
  const wanted = forced ? [forced] : (navigator.languages?.length ? navigator.languages : [navigator.language || "en"]);
  let lang = "en";
  for (const tag of wanted) {
    const found = match(tag);
    if (found) { lang = found; break; }
  }

  let words = {};
  const clean = (text) => text.replace(/\s+/g, " ").trim();
  // Empreinte FNV-1a du texte anglais : la même que dans tools/site_i18n.mjs.
  function key(text) {
    let hash = 0x811c9dc5;
    for (let i = 0; i < text.length; i++) hash = Math.imul(hash ^ text.charCodeAt(i), 0x01000193) >>> 0;
    return hash.toString(36);
  }
  const translate = (text) => words[key(clean(text))] ?? text;
  window.velaText = translate;

  // Un choix fait par l'adresse suit d'une page du site à l'autre.
  function keepChoice() {
    if (!forced) return;
    for (const link of document.querySelectorAll('a[href="/"], a[href="legal"]')) {
      link.setAttribute("href", `${link.getAttribute("href")}?lang=${encodeURIComponent(forced)}`);
    }
  }

  if (lang === "en") {
    document.addEventListener("DOMContentLoaded", keepChoice);
    return;
  }

  // La page attend ses mots un court instant, plutôt que de changer de langue
  // sous les yeux ; si le fichier tarde, l'anglais s'affiche.
  root.classList.add("is-translating");
  const release = () => root.classList.remove("is-translating");
  window.setTimeout(release, 2000);

  const parsed = new Promise((done) => {
    if (document.readyState === "loading") document.addEventListener("DOMContentLoaded", done, { once: true });
    else done();
  });
  const loaded = fetch(`/i18n/${lang}.json`).then((response) => {
    if (!response.ok) throw new Error(String(response.status));
    return response.json();
  });

  Promise.all([loaded, parsed]).then(([dictionary]) => {
    words = dictionary;
    root.lang = lang;
    root.dir = RTL.has(lang) ? "rtl" : "ltr";
    root.classList.add("is-translated");
    root.classList.toggle("is-tall", TALL.has(lang));
    apply(document.body);
    // Sur téléphone, un « Télécharger » trop long prend la place du lien GitHub.
    root.classList.toggle("is-long", translate("Download").length > 12);
    document.title = translate(document.title);
    const description = document.querySelector('meta[name="description"]');
    if (description) description.content = translate(description.content);
    for (const notice of document.querySelectorAll(".foot__lang")) notice.hidden = false;
    // Les hauteurs ont changé : main.js refait ses mesures.
    window.dispatchEvent(new Event("resize"));
  }).catch(() => {}).then(() => { keepChoice(); release(); });

  // Une phrase = le premier élément qui contient directement du texte ; ses
  // liens et ses touches voyagent avec elle. Un bouton qui porte un dessin
  // garde son dessin : seul son texte change.
  function apply(element) {
    if (/^(SCRIPT|STYLE|CANVAS)$/i.test(element.tagName) || element.dataset?.keep !== undefined) return;
    for (const name of ["aria-label", "alt"]) {
      const value = element.getAttribute(name);
      if (value) element.setAttribute(name, translate(value));
    }
    if (element instanceof SVGElement) return;
    const texts = [...element.childNodes].filter((node) => node.nodeType === 3 && node.data.trim());
    if (texts.length && !element.querySelector("svg")) {
      const html = words[key(clean(element.innerHTML))];
      // Un raccourci garde l'ordre des touches, même dans une phrase lue de droite à gauche.
      if (html) element.innerHTML = html.replace(/<kbd>[^<]*<\/kbd>(?:[\s….]*<kbd>[^<]*<\/kbd>)*/g, '<span class="combo" dir="ltr">$&</span>');
      return;
    }
    for (const node of texts) {
      const text = words[key(clean(node.data))];
      if (text) node.data = text;
    }
    for (const child of [...element.children]) apply(child);
  }
})();
