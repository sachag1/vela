// Traduit les textes du site : node tools/site_i18n.mjs [--redo] [langue…]
// Le texte anglais des pages est la source. Chaque langue donne un fichier
// site/i18n/<langue>.json ; seuls les textes nouveaux ou changés sont demandés
// au traducteur. Les corrections faites à la main sont dans
// tools/site_i18n/<langue>.json (texte anglais → traduction) et l'emportent.
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { fileURLToPath } from "node:url";

const LANGUAGES = `af am ar as az be bg bn br bs ca ckb co cs cy da de dv el eo es et eu fa fi fo fr fy ga gd gl gu
ha haw he hi hr ht hu hy id ig is it ja jv ka kk km kn ko ku ky la lb lo lt lv mg mi mk ml mn mr ms mt my ne nl no ny
oc om or pa pl ps pt pt-PT qu ro ru rw sa sd si sk sl sm sn so sq sr st su sv sw ta te tg th ti tk tl tn tr tt ug uk
ur uz vi wo xh yi yo zh-CN zh-TW zu`.split(/\s+/);
const REMOTE = { he: "iw", jv: "jw" };   // les codes du traducteur
const NAMES = /\b(uBlock Origin Lite|Big Buck Bunny|Chrome Web Store|SmartScreen|WebView2|DirectX 11|Windows Hello|Poly Haven|SignPath Foundation|SignPath\.io|Sacha Ganem|Microsoft Edge|GitHub|LinkedIn|Wikipedia|Wikivoyage|Wikibooks|Vivaldi|Firefox|Chrome|Brave|Twitch|Markdown|Geist|Orbit|Vela|Rust|Edge|Zen|Zed|Arc|MDN|NASA|gpui)\b/g;
const EXTRA = ["Pause the film", "Play the film"];   // dits par main.js

// Des formules que le traducteur prend au pied de la lettre (« under the hood »
// devenait le capot d'une voiture) : on lui demande la phrase claire à la place.
// Après un changement ici : node tools/site_i18n.mjs --redo
const CLEAR = {
  "Pause the film": "Pause the video",
  "Play the film": "Play the video",
  "Vela · A quiet browser for Windows": "Vela · A discreet web browser for Windows",
  "Main": "Main menu",
  "The browser": "The web browser",
  "Under the hood": "How it is built",
  "Mute": "Turn off the sound",
  "The video comes along.": "The video follows you.",
  "Coming from Arc": "Switching from Arc",
  "First time": "First launch",
  "Dark, and quiet about it.": "Dark and discreet.",
  "Ads blocked. Nothing sent home.": "Ads are blocked. No data is sent.",
  "Peek at a link, keep your place.": "Preview a link without leaving the page.",
  "Downloads, in plain sight.": "Downloads, easy to see.",
  "Bring your browser with you.": "Import your data from your current browser.",
  "Keyboard first.": "Designed for the keyboard.",
  "Rust,<br>all the way to the glass.": "Written in Rust,<br>from start to finish.",
  "Shell": "User interface",
  "Engine": "Web engine",
  "Page": "Web page",
  "Start": "Startup",
  "Weight": "File size",
  "Source": "Source code",
  "Said frankly": "To be honest",
  "Get Vela.": "Try Vela.",
  "Elsewhere": "Other links",
  "Home": "Home page",
  "The small print": "Legal information",
  "The browser itself": "The web browser itself",
  "Not on the chart · Vela": "Page not found · Vela",
  "This page is not on the chart.": "This page does not exist.",
};

const site = new URL("../site/", import.meta.url);
const read = (url) => readFileSync(url, "utf8");
const clean = (text) => text.replace(/\s+/g, " ").trim();
// La même empreinte que dans site/js/i18n.js.
function key(text) {
  let hash = 0x811c9dc5;
  for (let i = 0; i < text.length; i++) hash = Math.imul(hash ^ text.charCodeAt(i), 0x01000193) >>> 0;
  return hash.toString(36);
}

// ---------- les textes des pages ----------
const VOID = new Set(["meta", "link", "img", "br", "source", "input", "hr"]);
function parse(html) {
  const top = { tag: "", attrs: "", children: [] };
  const open = [top];
  for (const [token] of html.replace(/<!--[\s\S]*?-->|<!doctype[^>]*>/gi, "").matchAll(/<script[\s\S]*?<\/script>|<[^>]+>|[^<]+/g)) {
    const here = open.at(-1);
    if (token.startsWith("<script")) continue;
    if (token.startsWith("</")) { here.end = token; open.pop(); continue; }
    if (!token.startsWith("<")) { here.children.push(token); continue; }
    const tag = /^<([\w-]+)/.exec(token)[1];
    const node = { tag, start: token, end: "", children: [] };
    here.children.push(node);
    if (!VOID.has(tag) && !token.endsWith("/>")) open.push(node);
  }
  return top;
}
const outer = (node) => (typeof node === "string" ? node : node.start + node.children.map(outer).join("") + node.end);
const has = (node, tag) => node.children.some((child) => child.tag === tag || (child.children && has(child, tag)));
const attribute = (node, name) => new RegExp(`\\s${name}="([^"]*)"`).exec(node.start ?? "")?.[1];

function collect(node, found) {
  if (["style", "canvas"].includes(node.tag) || /\sdata-keep[\s>]/.test(node.start ?? "")) return;
  for (const name of ["aria-label", "alt"]) if (attribute(node, name)) found.add(clean(attribute(node, name)));
  if (node.tag === "meta" && attribute(node, "name") === "description") found.add(clean(attribute(node, "content")));
  if (node.tag === "svg") return;
  const texts = node.children.filter((child) => typeof child === "string" && child.trim());
  if (texts.length && !has(node, "svg")) { found.add(clean(node.children.map(outer).join(""))); return; }
  for (const text of texts) found.add(clean(text));
  for (const child of node.children) if (typeof child !== "string") collect(child, found);
}

const redo = process.argv.includes("--redo");
const found = new Set(EXTRA);
for (const page of ["index.html", "legal.html", "404.html"]) collect(parse(read(new URL(page, site))), found);
const SAME = /^(Vela|Vela 1\.0|GitHub|LinkedIn)$/;
const sources = [...found].filter((text) => !SAME.test(text));
for (const text of Object.keys(CLEAR)) if (!found.has(text)) console.log(`phrase claire sans texte : ${text}`);

// ---------- le traducteur ----------
const tags = (html) => (html.match(/<[^>]+>/g) ?? []).sort().join("");
const guard = (html) => html.split(/(<[^>]+>)/).map((part, i) => (i % 2 ? part : part.replace(NAMES, '<span class="notranslate">$1</span>'))).join("")
  .replace(/<(kbd|code)>/g, '<$1 class="notranslate">');
const unguard = (html) => html.replace(/<span class="notranslate">([^<]*)<\/span>/g, "$1").replace(/ class="notranslate"/g, "");
// Le traducteur isole les noms protégés par des espaces : « Vela , » → « Vela, ».
const tidy = (html, lang) => html.replace(/ +(?=(?:<\/\w+>)*[.,)\]\u060c\u3002\uff0c\u3001])/g, "").replace(/([(\[]) +/g, "$1")
  .replace(/ +(?=[:;!?](?:\s|<|$))/g, lang === "fr" ? "\u00a0" : "");
const decode = (text) => text.replace(/&#39;/g, "'").replace(/&quot;/g, '"').replace(/&lt;/g, "<").replace(/&gt;/g, ">").replace(/&amp;/g, "&");
const wait = (ms) => new Promise((done) => setTimeout(done, ms));

async function ask(texts, lang) {
  const body = new URLSearchParams(texts.map((text) => ["q", guard(CLEAR[text] ?? text)]));
  for (let attempt = 0; attempt < 6; attempt++) {
    const response = await fetch(`https://translate.googleapis.com/translate_a/t?client=gtx&sl=en&tl=${REMOTE[lang] ?? lang}&format=html`, { method: "POST", body }).catch(() => null);
    if (response?.ok) return (await response.json()).map((item) => (Array.isArray(item) ? item[0] : item));
    await wait(3000 * 2 ** attempt);
  }
  throw new Error(`${lang} : le traducteur ne répond pas`);
}

async function translate(lang) {
  const file = new URL(`i18n/${lang}.json`, site);
  const known = existsSync(file) ? JSON.parse(read(file)) : {};
  const own = new URL(`site_i18n/${lang}.json`, import.meta.url);
  const fixed = existsSync(own) ? JSON.parse(read(own)) : {};
  for (const text of Object.keys(fixed)) if (!found.has(text)) console.log(`${lang} : correction sans texte : ${text.slice(0, 60)}`);
  const result = {};
  const missing = [];
  for (const text of sources) {
    const value = fixed[text] ?? (redo && CLEAR[text] ? undefined : known[key(text)]);
    if (value === undefined) missing.push(text);
    else if (tags(value) !== tags(text)) console.log(`${lang} : balises différentes : ${text.slice(0, 60)}`);
    else result[key(text)] = value;
  }
  const refused = [];
  for (let i = 0; i < missing.length; i += 24) {
    const part = missing.slice(i, i + 24);
    const answers = await ask(part, lang);
    part.forEach((text, j) => {
      let value = tidy(clean(unguard(answers[j])), lang);
      if (!/[<&]/.test(text)) value = decode(value);
      // Une balise perdue ou inventée : la phrase reste en anglais.
      if (value && tags(value) === tags(text)) result[key(text)] = value;
      else refused.push(text.slice(0, 50));
    });
    await wait(120);
  }
  const ordered = sources.filter((text) => key(text) in result).map((text) => `${JSON.stringify(key(text))}:${JSON.stringify(result[key(text)])}`);
  writeFileSync(file, `{\n${ordered.join(",\n")}\n}\n`);
  if (refused.length) console.log(`${lang} : ${refused.length} en anglais : ${refused.join(" | ")}`);
}

if (new Set(sources.map(key)).size !== sources.length) throw new Error("deux textes ont la même empreinte");
mkdirSync(new URL("i18n/", site), { recursive: true });
const script = new URL("js/i18n.js", site);
writeFileSync(script, read(script).replace(/const LANGUAGES = "[^"]*"/, `const LANGUAGES = "${LANGUAGES.join(" ")}"`));
if (process.argv[2] === "--sources") { console.log(sources.join("\n")); process.exit(); }
const wanted = process.argv.slice(2).filter((word) => word !== "--redo");
const unknown = wanted.filter((word) => !LANGUAGES.includes(word));
if (unknown.length) { console.error(`Langue inconnue : ${unknown.join(", ")}`); process.exit(1); }
const queue = wanted.length ? wanted : [...LANGUAGES];
console.log(`${sources.length} textes, ${queue.length} langues`);
await Promise.all([1, 2, 3].map(async () => { while (queue.length) await translate(queue.shift()); }));
