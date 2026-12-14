// Les retouches, côté page. Ce script est posé par le moteur dans un MONDE
// ISOLÉ de chaque document (protocole DevTools, `worldName`), avant le premier
// affichage : la page ne peut ni le lire, ni appeler ses fonctions. Ce qu'il
// a à dire à Vela attend dans une file que Vela vient relever ici même. Il ne
// lance jamais de code venu d'ailleurs : il pose des feuilles de style, c'est tout.
//
// Deux rôles :
//  - appliquer les retouches du site (feuilles « construites », hors d'atteinte
//    de la CSP de la page), y compris dans les shadow DOM ouverts ;
//  - le mode Masquer : entourer l'élément survolé, trouver un sélecteur qui
//    tiendra après rechargement, et le dire à Vela au clic.
//
// `DATA` : { v, sites: { "domaine": { css, user, ext, size, hides: [{ s, h }] } } }.
(function (DATA) {
  'use strict';
  const G = globalThis;
  try {
    if (G.__velaTweaks) {
      G.__velaTweaks.update(DATA);
      return;
    }
    if (G.top !== G) return; // cadre principal seulement
    if (!/^https?:$/.test(location.protocol)) return;
  } catch (_) {
    return;
  }

  const HIDE = '{display:none!important}';
  // Ce qu'on a à dire à Vela, qu'il relève par `drain` (file bornée).
  const outbox = [];
  const send = (message) => {
    if (outbox.length < 50) outbox.push(message);
  };
  const all = (root, selector) => {
    try {
      return Array.from(root.querySelectorAll(selector));
    } catch (_) {
      return [];
    }
  };

  // ---------- ce qui s'applique à ce document ----------

  const host = location.hostname.toLowerCase().replace(/\.$/, '').replace(/^www\./, '');
  const covers = (key) => host === key || host.endsWith('.' + key);
  // Ce que Vela demande, plus ce qu'on vient de masquer et qu'il n'a pas
  // encore confirmé (pour que le clic se voie tout de suite).
  let wanted = { css: '', users: [], hides: [], size: 100 };
  let local = [];

  const read = (data) => {
    const sites = (data && data.sites) || {};
    const keys = Object.keys(sites).filter(covers).sort((a, b) => a.length - b.length);
    const next = { css: '', users: [], hides: [], size: 100 };
    for (const key of keys) {
      const site = sites[key];
      next.css += site.css || '';
      if (site.user) next.users.push({ css: site.user, ext: !!site.ext });
      if (site.size >= 50 && site.size <= 300) next.size = site.size;
      for (const hide of site.hides || []) next.hides.push(hide);
    }
    return next;
  };

  // ---------- adresses externes dans le CSS libre ----------

  // Une adresse qui sort du site ? (`data:` et le site lui-même n'en sortent pas.)
  const external = (target) => {
    try {
      const url = new URL(target.trim(), document.baseURI);
      if (/^(data|blob|about):$/.test(url.protocol)) return false;
      return url.origin !== location.origin;
    } catch (_) {
      return true;
    }
  };
  const leaks = (value) => {
    if (!/url\(|src\(|image-set\(/i.test(value)) return false;
    const targets = [];
    value.replace(/(?:url|src)\(\s*(?:"([^"]*)"|'([^']*)'|([^)]*))\)/gi, (_, a, b, c) => targets.push(a || b || c || ''));
    if (/image-set\(/i.test(value)) value.replace(/"([^"]*)"|'([^']*)'/g, (_, a, b) => targets.push(a || b || ''));
    return targets.some(external);
  };
  // Retire d'une feuille tout ce qui irait chercher une adresse externe.
  const scrub = (owner) => {
    const rules = owner.cssRules;
    for (let i = rules.length - 1; i >= 0; i--) {
      const rule = rules[i];
      try {
        if (rule.style) {
          for (let j = rule.style.length - 1; j >= 0; j--) {
            const name = rule.style[j];
            if (leaks(rule.style.getPropertyValue(name))) rule.style.removeProperty(name);
          }
        }
        if (rule.cssRules && rule.cssRules.length) scrub(rule);
        const nested = rule.cssRules && rule.cssRules.length;
        if (rule instanceof CSSImportRule || (!nested && leaks(rule.cssText))) owner.deleteRule(i);
      } catch (_) {
        try {
          owner.deleteRule(i);
        } catch (_) {}
      }
    }
  };

  // ---------- les feuilles ----------

  let mine = []; // nos feuilles dans le document, dans l'ordre
  let fallback = null; // l'élément <style> de secours, si les feuilles construites manquent
  let failed = false;
  const shadowSheets = new Map(); // chaîne d'hôtes → { hosts, sheet }
  let observer = null;
  let observed = new WeakSet();
  let sweep = 0;
  let guard = 0;

  const addHide = (sheet, selector) => {
    try {
      const at = sheet.insertRule(selector + HIDE, sheet.cssRules.length);
      const rule = sheet.cssRules[at];
      // Une seule règle, une seule déclaration : sinon ce n'était pas un sélecteur.
      if (!(rule instanceof CSSStyleRule) || rule.style.length !== 1) sheet.deleteRule(at);
    } catch (_) {}
  };

  const adopt = (root, sheets, old) => {
    const kept = root.adoptedStyleSheets.filter((sheet) => !old.includes(sheet) && !sheets.includes(sheet));
    root.adoptedStyleSheets = kept.concat(sheets);
  };

  const hidesNow = () => {
    const seen = new Set();
    return wanted.hides.concat(local).filter((hide) => {
      const key = JSON.stringify([hide.s, hide.h || []]);
      if (seen.has(key)) return false;
      seen.add(key);
      return true;
    });
  };

  const apply = () => {
    const hides = hidesNow();
    const nothing = !wanted.css && !wanted.users.length && !hides.length && wanted.size === 100 && !mine.length && !shadowSheets.size;
    if (nothing) return;
    try {
      const sheets = [];
      const base = new CSSStyleSheet();
      base.replaceSync(wanted.css);
      for (const hide of hides) if (!(hide.h && hide.h.length)) addHide(base, hide.s);
      sheets.push(base);
      for (const user of wanted.users) {
        const sheet = new CSSStyleSheet();
        sheet.replaceSync(user.css);
        if (!user.ext) scrub(sheet);
        sheets.push(sheet);
      }
      if (wanted.size !== 100) {
        if (!sizeSheet) sizeSheet = new CSSStyleSheet();
        sheets.push(sizeSheet);
      }
      adopt(document, sheets, mine);
      mine = sheets;
      failed = false;
      resize();
    } catch (_) {
      applyFallback(hides);
    }
    // Les éléments masqués dans un shadow DOM : une feuille par chaîne d'hôtes.
    for (const entry of shadowSheets.values()) {
      try {
        entry.sheet.replaceSync('');
      } catch (_) {}
    }
    let shadows = false;
    for (const hide of hides) {
      if (!(hide.h && hide.h.length)) continue;
      shadows = true;
      const key = JSON.stringify(hide.h);
      let entry = shadowSheets.get(key);
      if (!entry) {
        try {
          entry = { hosts: hide.h, sheet: new CSSStyleSheet() };
          shadowSheets.set(key, entry);
        } catch (_) {
          continue;
        }
      }
      addHide(entry.sheet, hide.s);
    }
    if (shadows) {
      watch(document);
      reach();
    }
    // Une page peut remplacer d'un coup `adoptedStyleSheets` : on y revient.
    if (!guard && mine.length) {
      guard = setInterval(() => {
        try {
          if (mine.length && !mine.every((sheet) => document.adoptedStyleSheets.includes(sheet))) adopt(document, mine, mine);
        } catch (_) {}
      }, 3000);
    }
  };

  // La taille du texte : la taille de base que la page s'est donnée (mesurée
  // sans notre règle), multipliée. Le texte grossit, pas les images. Les sites
  // qui fixent toutes leurs tailles en pixels ne suivent pas.
  let sizeSheet = null;
  let sizeWatch = false;
  let sizeTimer = 0;
  const resize = () => {
    if (!sizeSheet || wanted.size === 100 || !document.documentElement) return;
    try {
      sizeSheet.replaceSync('');
      const base = parseFloat(getComputedStyle(document.documentElement).fontSize) || 16;
      sizeSheet.replaceSync('html{font-size:' + ((base * wanted.size) / 100).toFixed(2) + 'px!important}');
    } catch (_) {}
    if (!sizeWatch) {
      sizeWatch = true;
      // Les feuilles de la page arrivent après nous, et la base peut suivre la fenêtre.
      const later = () => {
        clearTimeout(sizeTimer);
        sizeTimer = setTimeout(resize, 150);
      };
      document.addEventListener('DOMContentLoaded', resize);
      G.addEventListener('load', resize);
      G.addEventListener('resize', later);
    }
  };

  // Secours : un élément <style> (une CSP stricte peut le refuser ; on le dit).
  const applyFallback = (hides) => {
    try {
      let text = wanted.css;
      for (const hide of hides) if (!(hide.h && hide.h.length)) text += hide.s + HIDE + '\n';
      if (!fallback) fallback = document.createElement('style');
      fallback.textContent = text;
      if (!fallback.isConnected) (document.head || document.documentElement).appendChild(fallback);
      // (le CSS libre et la taille du texte ne passent pas par ce chemin)
      const ok = !!fallback.sheet;
      if (!ok && !failed) send({ t: 'applied', ok: false });
      failed = !ok;
    } catch (_) {
      if (!failed) send({ t: 'applied', ok: false });
      failed = true;
    }
  };

  // Les racines que désigne une chaîne d'hôtes (shadow DOM ouverts seulement).
  const rootsOf = (hosts) => {
    let roots = [document];
    for (const selector of hosts || []) {
      const next = [];
      for (const root of roots) for (const element of all(root, selector)) if (element.shadowRoot) next.push(element.shadowRoot);
      roots = next;
    }
    return roots;
  };

  const reach = () => {
    sweep = 0;
    for (const entry of shadowSheets.values()) {
      for (const root of rootsOf(entry.hosts)) {
        try {
          if (!root.adoptedStyleSheets.includes(entry.sheet)) root.adoptedStyleSheets = root.adoptedStyleSheets.concat([entry.sheet]);
          watch(root);
        } catch (_) {}
      }
    }
  };

  // Du contenu arrive (défilement, application à page unique) : les nouveaux
  // hôtes reçoivent leur feuille. Rien n'est surveillé sans shadow DOM à suivre.
  const watch = (root) => {
    if (observed.has(root)) return;
    observed.add(root);
    if (!observer) {
      observer = new MutationObserver(() => {
        if (!sweep) sweep = setTimeout(reach, 120);
      });
    }
    try {
      observer.observe(root, { childList: true, subtree: true });
    } catch (_) {}
  };

  // ---------- trouver un sélecteur qui tient ----------

  const esc = (text) => CSS.escape(text);
  const STATE = /^(is-|has-|ng-|js-focus)|^(active|selected|current|open|opened|closed|visible|hidden|show|shown|hide|focus|focused|hover|hovered|expanded|collapsed|disabled|enabled|loaded|loading|ready|sticky|fixed|pinned|first|last|odd|even|dark|light|in|out|on|off|fade|animated?|animating|lazyloaded|lazyload)$/i;

  // Un nom fabriqué par un outil (CSS-in-JS, classes atomiques, identifiants
  // de rendu) change d'une version du site à l'autre : on ne s'y fie pas.
  const generated = (token) => {
    if (token.length > 40 || token.length < 2) return true;
    if (/^\d/.test(token) || /\d{3,}/.test(token)) return true;
    if (/[:\[\]\/\\(),.%!@#&*+=~'"<>{}|;?$^ ]/.test(token)) return true;
    if (/^(css|sc|jsx|jss|svelte|astro|emotion|styled|chakra|mui|makeStyles|tw|tss|stylex|x)-[a-z0-9]{4,}$/i.test(token)) return true;
    if (/^[a-z]{1,3}-[a-z0-9]*\d[a-z0-9]*$/i.test(token) && token.length >= 7) return true;
    const bare = token.replace(/[-_]/g, '');
    if (/^_?[a-z0-9]{5,10}$/i.test(token) && /\d/.test(bare) && /[a-z]/i.test(bare)) return true;
    if (bare.length >= 5 && !/[aeiouy]/i.test(bare)) return true;
    if (!/[-_]/.test(token) && /[a-z]/.test(token) && /[A-Z]/.test(token)) {
      // Du camelCase a des morceaux lisibles ; un hachage (« bdVaJa », « gLFyf ») non.
      const parts = token.split(/(?=[A-Z])/);
      if (parts.some((part) => part.length <= 2)) return true;
    }
    return false;
  };
  // Module CSS : « Button_root__3xK9a » garde un début stable.
  const moduleStem = (token) => {
    const found = /^([A-Za-z][\w-]*?(?:__|--|_))[A-Za-z0-9]{5,}$/.exec(token);
    if (!found || generated(found[1].replace(/[-_]+$/, ''))) return null;
    const tail = token.slice(found[1].length);
    return /\d/.test(tail) || (/[a-z]/.test(tail) && /[A-Z]/.test(tail)) ? found[1] : null;
  };
  const plainValue = (value) => value.length <= 64 && !/[{};@<>\\\n\r"]/.test(value) && !/\d{4,}/.test(value);
  const attr = (name, value, operator) => '[' + name + (operator || '=') + '"' + value + '"]';

  const SKIP = /^(id|class|style|hidden|tabindex|draggable|dir|lang|width|height|loading|decoding|srcset|sizes|value|checked|disabled|contenteditable|spellcheck|slot|part|nonce|integrity|crossorigin|autocomplete|target|src|href|title|alt|role|name|type|for)$/;
  const DATA_NOISE = /^data-(v-|react|ved|hveid|jsl|jsarwt|gtm|ga-|track|analytics|impression|lazy|ll-|was-|src|url|href|bg|original|state|active|selected|loaded|visible|pos|offset|scroll|width|height|time|ts|count|index|idx|key|id$|uid|uuid)|-(id|uid|key|index|idx|time|token|nonce|hash)$/;
  const ELEMENT_STATE = /^(active|selected|focused|hover|open|opened|expanded|collapsed|visible|loading|loaded|disabled|checked|pressed|dark|light|mini|scrolled|at-top|.*-visible|.*-hidden|.*-loaded|.*-loading)$/;

  // Ce qui peut désigner un élément, du plus sûr au moins sûr.
  const features = (element) => {
    const sure = [];
    const fair = [];
    const weak = [];
    const get = (name) => element.getAttribute(name);
    for (const { name, value } of Array.from(element.attributes)) {
      if (name.startsWith('data-')) {
        if (DATA_NOISE.test(name) || !/^[a-z][a-z0-9-]*$/.test(name)) continue;
        if (value === '') fair.push('[' + name + ']');
        else if (plainValue(value) && !(/^\S+$/.test(value) && generated(value) && !/^[a-z-]+$/.test(value))) {
          (/test|qa|cy$|component|module|section|widget|block|name|type|role|area/.test(name) ? sure : fair).push(attr(name, value));
        }
      } else if (name === 'aria-label') {
        if (value && plainValue(value)) fair.push(attr(name, value));
      } else if (element.localName.includes('-') && !SKIP.test(name) && !name.startsWith('aria-') && !ELEMENT_STATE.test(name) && /^[a-z][a-z0-9_-]*$/.test(name)) {
        // Un composant porte souvent son genre en attribut (« is-shorts »).
        if (value === '') fair.push('[' + name + ']');
        else if (value.length <= 24 && /^[a-z][a-z-]*$/i.test(value)) weak.push(attr(name, value));
      }
    }
    const role = get('role');
    if (role && !/^(presentation|none|generic)$/.test(role) && /^[a-z]+$/.test(role)) fair.push(attr('role', role));
    for (const name of ['name', 'itemprop', 'itemtype', 'title', 'alt', 'placeholder']) {
      const value = get(name);
      if (value && plainValue(value) && value.length <= 48) fair.push(attr(name, value));
    }
    const href = element.localName === 'a' || element.localName === 'area' ? get('href') : null;
    if (href && !/^(#|javascript:)/i.test(href) && href.length > 1) {
      const stem = href.split(/[?#]/)[0];
      if (stem.length > 1 && plainValue(stem)) fair.push(stem === href ? attr('href', href) : attr('href', stem, '^='));
    }
    if (/^(iframe|embed|script)$/.test(element.localName)) {
      try {
        const source = new URL(get('src') || '', document.baseURI);
        if (/^https?:$/.test(source.protocol) && source.host !== location.host) fair.push(attr('src', source.host, '*='));
      } catch (_) {}
    }
    for (const token of Array.from(element.classList)) {
      if (STATE.test(token)) continue;
      // (le module CSS d'abord : « borderGrid__VCnF9i » a l'air d'un vrai nom)
      const stem = moduleStem(token);
      if (stem) weak.push(attr('class', stem, '*='));
      else if (!generated(token)) weak.push('.' + esc(token));
    }
    return sure.concat(fair, weak);
  };

  const PLAIN_TAG = /^(div|span|section|article|p|a|li|ul|ol|aside|b|i|em|strong|img|button|td|tr|table|form|h[1-6])$/;

  const LANDMARK = /^(header|footer|main|nav|aside|dialog|.+-.+)$/;

  const stableId = (element) => {
    const id = element.id;
    return id && !generated(id) && !STATE.test(id) ? '#' + esc(id) : null;
  };

  // Le meilleur portrait de l'élément seul : sa balise, puis ce qui resserre
  // vraiment le nombre d'éléments désignés (trois ajouts au plus).
  const describe = (element, root) => {
    const tag = esc(element.localName);
    const id = stableId(element);
    if (id && all(root, id).length === 1) return { selector: tag + id, count: 1 };
    let selector = tag;
    let count = all(root, selector).length;
    let added = 0;
    const list = features(element);
    for (const feature of list) {
      if (count <= 1 || added >= 3) break;
      const found = all(root, selector + feature);
      if (found.length < count && found.includes(element)) {
        selector += feature;
        count = found.length;
        added++;
      }
    }
    // Une balise passe-partout seule (« div », « span ») désignerait demain
    // n'importe quoi : on lui garde un signe distinctif quand il y en a un.
    if (!added && PLAIN_TAG.test(tag) && list.length) {
      const found = all(root, selector + list[0]);
      if (found.includes(element)) {
        selector += list[0];
        count = found.length;
      }
    }
    return { selector, count };
  };

  // Les éléments désignés forment-ils une liste (la majorité de leurs voisins) ?
  // Alors le sélecteur emporterait trop : il faut désigner celui-là seul.
  const isList = (element, matches) => {
    const parent = element.parentNode;
    if (parent && parent.children) {
      const same = matches.filter((match) => match.parentNode === parent).length;
      if (same >= 2 && same / parent.children.length > 0.5) return true;
    }
    let common = element.parentNode;
    while (common && !matches.every((match) => common.contains(match))) common = common.parentNode || (common.host ? common.host : null);
    if (!common || !common.children) return false;
    const lanes = Array.from(common.children).filter((child) => matches.some((match) => child === match || child.contains(match)));
    return lanes.length >= 2 && lanes.length / common.children.length > 0.5;
  };

  // Un élément d'une liste : on le reconnaît à ce qu'il contient (son lien, son titre).
  const byContent = (element, root, base) => {
    const inside = all(element, 'a[href],[aria-label],[title],img[alt],[data-testid],[itemprop]').slice(0, 14);
    for (const child of inside) {
      for (const feature of features(child).slice(0, 4)) {
        if (feature.startsWith('.')) continue;
        const selector = base + ':has(' + esc(child.localName) + feature + ')';
        const found = all(root, selector);
        if (found.length === 1 && found[0] === element) return selector;
      }
    }
    return null;
  };

  // Un pas dans l'arbre : l'élément parmi ses frères, par son portrait si
  // possible, par son rang en dernier recours.
  const step = (element) => {
    const parent = element.parentNode;
    const siblings = parent && parent.children ? Array.from(parent.children) : [element];
    const matching = (selector) => siblings.filter((sibling) => {
      try {
        return sibling.matches(selector);
      } catch (_) {
        return false;
      }
    });
    let selector = esc(element.localName);
    const id = stableId(element);
    if (id) return selector + id;
    let count = matching(selector).length;
    let added = 0;
    for (const feature of features(element)) {
      if (count <= 1 || added >= 2) break;
      const found = matching(selector + feature);
      if (found.length < count && found.includes(element)) {
        selector += feature;
        count = found.length;
        added++;
      }
    }
    // Sans rien de distinctif, la place parmi les frères évite d'emporter un
    // autre bloc sur une autre page du site (une bannière est souvent la dernière).
    if (count > 1 || (!added && PLAIN_TAG.test(selector) && siblings.length > 1)) {
      const index = siblings.indexOf(element);
      selector += index === siblings.length - 1 && count <= 1 ? ':last-child' : ':nth-child(' + (index + 1) + ')';
    }
    return selector;
  };

  const only = (root, selector, element) => {
    const found = all(root, selector);
    return found.length === 1 && found[0] === element;
  };

  // Le sélecteur d'un élément dans sa racine (document ou shadow DOM).
  const selectorFor = (element) => {
    const root = element.getRootNode();
    const own = describe(element, root);
    if (own.count === 1) return own.selector;
    const matches = all(root, own.selector);
    // (un composant nommé — « grid-shelf-view-model » — se suffit ; « div » non)
    const named = own.selector !== esc(element.localName) || element.localName.includes('-');
    if (named && matches.length <= 60 && !isList(element, matches)) return own.selector;
    const content = byContent(element, root, own.selector);
    if (content) return content;
    // Remonter jusqu'à un ancêtre sans équivoque, puis redescendre.
    let path = step(element);
    let current = element.parentElement;
    for (let depth = 0; depth < 12 && current && current !== document.body && current !== document.documentElement; depth++) {
      const anchor = describe(current, root);
      // (une balise nue ne sert d'appui que si elle a un sens : « header », un composant)
      if (anchor.count === 1 && (anchor.selector !== esc(current.localName) || LANDMARK.test(current.localName))) {
        if (only(root, anchor.selector + ' ' + own.selector, element)) return anchor.selector + ' ' + own.selector;
        if (only(root, anchor.selector + ' > ' + path, element)) return anchor.selector + ' > ' + path;
      }
      path = step(current) + ' > ' + path;
      current = current.parentElement;
    }
    const top = root === document ? (current === document.body ? 'body > ' + path : path) : path;
    return all(root, top).includes(element) ? top : null;
  };

  // Sélecteur complet : les hôtes à traverser, puis le sélecteur dans la
  // dernière racine. `null` si l'on ne sait pas le désigner sûrement.
  const locate = (element) => {
    try {
      const hosts = [];
      let node = element;
      for (;;) {
        const root = node.getRootNode();
        if (root === document) break;
        if (!(root instanceof ShadowRoot) || !root.host || root.host.shadowRoot !== root) return null;
        const selector = selectorFor(root.host);
        if (!selector) return null;
        hosts.unshift(selector);
        node = root.host;
      }
      const selector = selectorFor(element);
      if (!selector) return null;
      let matches = [];
      for (const root of rootsOf(hosts)) matches = matches.concat(all(root, selector));
      if (!matches.includes(element)) return null;
      return { s: selector, h: hosts, matches };
    } catch (_) {
      return null;
    }
  };

  const labelOf = (element) => {
    let text = element.getAttribute('aria-label') || element.getAttribute('title') || element.getAttribute('alt') || '';
    if (!text) {
      const heading = element.querySelector('h1,h2,h3,h4,[role="heading"],[id="title"]');
      text = heading ? heading.textContent : '';
    }
    if (!text.trim()) text = element.innerText || element.textContent || '';
    text = text.replace(/\s+/g, ' ').trim().slice(0, 80);
    return text || '<' + element.localName + '>';
  };

  // ---------- le mode Masquer ----------

  let pick = null;

  const parentOf = (element) => {
    if (element.parentElement) return element.parentElement;
    const root = element.getRootNode();
    return root instanceof ShadowRoot ? root.host : null;
  };
  const whole = (element) => element === document.body || element === document.documentElement;
  const rectOf = (element) => element.getBoundingClientRect();
  // Presque toute la page : la masquer serait tout emporter.
  const tooBig = (rect) => {
    const width = Math.max(document.documentElement.clientWidth, 1);
    const height = Math.max(document.documentElement.scrollHeight, G.innerHeight, 1);
    return rect.width >= width * 0.98 && rect.height >= height * 0.9;
  };
  const sameBox = (a, b) => Math.abs(a.left - b.left) < 1.5 && Math.abs(a.top - b.top) < 1.5 && Math.abs(a.width - b.width) < 1.5 && Math.abs(a.height - b.height) < 1.5;

  const deepest = (x, y) => {
    let element = document.elementFromPoint(x, y);
    for (let depth = 0; element && element.shadowRoot && depth < 20; depth++) {
      const inner = element.shadowRoot.elementFromPoint(x, y);
      if (!inner || inner === element || !element.shadowRoot.contains(inner)) break;
      element = inner;
    }
    return element;
  };

  // De l'élément survolé vers ses ancêtres : un cran par boîte visiblement
  // différente. Des boîtes identiques, ou à peine plus grandes (les couches
  // d'emballage d'un composant), on ne garde que la plus extérieure : sinon
  // il faudrait six crans de molette pour passer d'un titre à son bloc.
  const chainFrom = (target) => {
    const chain = [];
    let element = target;
    let box = null; // la dernière boîte vue
    let base = 0; // la surface de la première boîte du cran en cours
    while (element && !whole(element) && element !== pick.ui) {
      const rect = rectOf(element);
      if (tooBig(rect)) break;
      if (rect.width >= 4 && rect.height >= 4) {
        const area = rect.width * rect.height;
        if (box && (sameBox(box, rect) || (chain.length > 1 && area <= base * 1.3))) chain[chain.length - 1] = element;
        else {
          chain.push(element);
          base = area;
        }
        box = rect;
      }
      element = parentOf(element);
    }
    return chain;
  };

  const buildUi = (accent) => {
    const ui = document.createElement('vela-tweaks');
    ui.setAttribute('aria-hidden', 'true');
    ui.style.cssText =
      'all:initial!important;position:fixed!important;inset:0!important;width:100vw!important;height:100vh!important;max-width:none!important;max-height:none!important;margin:0!important;padding:0!important;border:0!important;background:transparent!important;pointer-events:none!important;z-index:2147483647!important;overflow:visible!important;display:block!important;opacity:1!important;visibility:visible!important;transform:none!important;filter:none!important';
    const root = ui.attachShadow({ mode: 'closed' });
    const sheet = new CSSStyleSheet();
    sheet.replaceSync(
      '.box,.more,.chip{position:fixed;box-sizing:border-box;pointer-events:none;display:none}' +
        '.box{border:2px solid ' + accent + ';background:' + accent + '24;border-radius:7px;box-shadow:0 0 0 1px rgba(0,0,0,.45),inset 0 0 0 1px rgba(0,0,0,.25);transition:left .09s ease-out,top .09s ease-out,width .09s ease-out,height .09s ease-out,opacity .16s ease-out,transform .16s ease-out}' +
        '.box.gone{opacity:0;transform:scale(.97)}' +
        '.more{border:1.5px dashed ' + accent + ';background:' + accent + '14;border-radius:7px}' +
        '.chip{font:500 12px/1 "Segoe UI",system-ui,sans-serif;color:#ededf0;background:#1c1c1f;border:1px solid rgba(255,255,255,.14);border-radius:8px;padding:6px 9px;white-space:nowrap;box-shadow:0 4px 14px rgba(0,0,0,.4);letter-spacing:.1px}' +
        '@media (prefers-reduced-motion:reduce){.box{transition:none}}'
    );
    root.adoptedStyleSheets = [sheet];
    const box = document.createElement('div');
    box.className = 'box';
    const chip = document.createElement('div');
    chip.className = 'chip';
    const more = document.createElement('div');
    root.append(more, box, chip);
    return { ui, box, chip, more };
  };

  const place = (node, rect) => {
    node.style.left = rect.left + 'px';
    node.style.top = rect.top + 'px';
    node.style.width = rect.width + 'px';
    node.style.height = rect.height + 'px';
    node.style.display = 'block';
  };

  const draw = () => {
    if (!pick) return;
    pick.frame = 0;
    const { box, chip, more } = pick.parts;
    const element = pick.chain[pick.index];
    more.replaceChildren();
    if (!element || !element.isConnected) {
      box.style.display = 'none';
      chip.style.display = 'none';
      pick.found = null;
      return;
    }
    if (!pick.found || pick.found.element !== element) {
      const found = locate(element);
      pick.found = found ? { element, s: found.s, h: found.h, matches: found.matches } : { element, s: null, matches: [element] };
    }
    const rect = rectOf(element);
    box.classList.remove('gone');
    place(box, rect);
    const others = pick.found.matches.filter((match) => match !== element && match.isConnected).slice(0, 40);
    let shown = 0;
    for (const other of others) {
      const area = rectOf(other);
      if (area.width < 2 || area.height < 2 || area.bottom < 0 || area.top > G.innerHeight) continue;
      const mark = document.createElement('div');
      mark.className = 'more';
      place(mark, area);
      more.appendChild(mark);
      shown++;
    }
    const total = pick.found.matches.length;
    const text = !pick.found.s ? pick.labels.unsure : total > 1 ? total + ' ' + pick.labels.similar : '';
    if (text) {
      chip.textContent = text;
      chip.style.display = 'block';
      chip.style.left = Math.max(6, Math.min(rect.left, G.innerWidth - 220)) + 'px';
      chip.style.top = (rect.top >= 34 ? rect.top - 30 : Math.min(rect.bottom + 6, G.innerHeight - 30)) + 'px';
    } else {
      chip.style.display = 'none';
    }
  };
  const redraw = () => {
    if (pick && !pick.frame) pick.frame = requestAnimationFrame(draw);
  };

  const hover = (x, y) => {
    const target = deepest(x, y);
    if (!target || target === pick.target) return;
    pick.target = target;
    pick.chain = chainFrom(target);
    pick.index = 0;
    pick.found = null;
    redraw();
  };

  const widen = (by) => {
    if (!pick.chain.length) return;
    const next = Math.max(0, Math.min(pick.chain.length - 1, pick.index + by));
    if (next !== pick.index) {
      pick.index = next;
      pick.found = null;
      redraw();
    }
  };

  const hideCurrent = () => {
    const element = pick.chain[pick.index];
    if (!element || !element.isConnected) return;
    const found = locate(element);
    if (!found) return;
    const hide = { s: found.s, h: found.h };
    local.push(hide);
    send({ t: 'hide', s: found.s, h: found.h, label: labelOf(element) });
    pick.parts.box.classList.add('gone');
    pick.parts.chip.style.display = 'none';
    pick.parts.more.replaceChildren();
    pick.chain = [];
    pick.target = null;
    pick.found = null;
    apply();
  };

  // Tout ce que fait la souris pendant le choix est pour nous : la page ne
  // reçoit rien (pas de lien suivi par mégarde). Seuls les vrais gestes de
  // l'utilisateur comptent (`isTrusted`) : la page ne peut pas cliquer à sa place.
  const swallow = (event) => {
    event.preventDefault();
    event.stopImmediatePropagation();
  };
  const onMouse = (event) => {
    if (!pick || !event.isTrusted) return;
    // Le survol ne parvient pas à la page : sinon elle ouvre ses aperçus et
    // ses infobulles sous le pointeur, et c'est eux qu'on désignerait.
    if (QUIET.includes(event.type)) {
      event.stopImmediatePropagation();
      if (event.type === 'mousemove') {
        pick.at = [event.clientX, event.clientY];
        hover(event.clientX, event.clientY);
      }
      return;
    }
    swallow(event);
    if (event.type === 'click' && event.button === 0) {
      hover(event.clientX, event.clientY);
      hideCurrent();
    }
  };
  const onWheel = (event) => {
    if (!pick || !event.isTrusted) return;
    // Maj+molette défile ; la molette seule élargit ou réduit la sélection.
    swallow(event);
    if (event.shiftKey || event.ctrlKey) {
      G.scrollBy({ top: event.deltaY || event.deltaX, behavior: 'instant' });
      return;
    }
    const now = Date.now();
    if (now - pick.wheeled < 110) return;
    pick.wheeled = now;
    widen(event.deltaY < 0 ? 1 : -1);
  };
  const onKey = (event) => {
    if (!pick || !event.isTrusted) return;
    const key = event.key;
    if (key === 'Escape') {
      swallow(event);
      ended = pick.n;
      stopPick();
      send({ t: 'done' });
    } else if (key === 'ArrowUp' || key === 'ArrowDown') {
      swallow(event);
      widen(key === 'ArrowUp' ? 1 : -1);
    } else if (key === 'Enter') {
      swallow(event);
      hideCurrent();
    } else if ((key === 'z' || key === 'Z') && event.ctrlKey && !event.shiftKey && !event.altKey) {
      swallow(event);
      send({ t: 'undo' });
    }
  };
  const onMove = () => {
    if (!pick) return;
    if (pick.at) {
      pick.target = null;
      hover(pick.at[0], pick.at[1]);
    }
    redraw();
  };
  let ended = 0;
  const QUIET = ['mousemove', 'pointermove', 'mouseover', 'mouseout', 'mouseenter', 'mouseleave', 'pointerover', 'pointerout', 'pointerenter', 'pointerleave'];
  const MOUSE = QUIET.concat(['mousedown', 'mouseup', 'click', 'dblclick', 'auxclick', 'contextmenu', 'pointerdown', 'pointerup']);

  const startPick = (options) => {
    const labels = {
      similar: String((options && options.similar) || 'elements').slice(0, 40),
      unsure: String((options && options.unsure) || '?').slice(0, 60),
    };
    // (le choix terminé par Échap ne repart pas tout seul : Vela redemande
    // le même numéro tant qu'il n'a pas lu « fini »)
    const n = Number(options && options.n) || 0;
    if (n && n === ended) return;
    if (pick) {
      pick.labels = labels;
      pick.n = n;
      return;
    }
    const accent = options && /^#[0-9a-f]{6}$/i.test(options.accent) ? options.accent : '#8fb4ff';
    const parts = buildUi(accent);
    const cursor = new CSSStyleSheet();
    cursor.replaceSync('*{cursor:crosshair!important}iframe,embed,object{pointer-events:none!important}');
    pick = { ui: parts.ui, parts, cursor, labels, n, chain: [], index: 0, target: null, found: null, frame: 0, wheeled: 0, at: null };
    (document.documentElement || document).appendChild(parts.ui);
    try {
      // (la couche du dessus : au-dessus des fenêtres modales de la page)
      parts.ui.popover = 'manual';
      parts.ui.showPopover();
    } catch (_) {}
    try {
      document.adoptedStyleSheets = document.adoptedStyleSheets.concat([cursor]);
    } catch (_) {}
    for (const name of MOUSE) G.addEventListener(name, onMouse, true);
    G.addEventListener('wheel', onWheel, { capture: true, passive: false });
    G.addEventListener('keydown', onKey, true);
    G.addEventListener('scroll', onMove, true);
    G.addEventListener('resize', onMove, true);
  };

  const stopPick = () => {
    if (!pick) return;
    for (const name of MOUSE) G.removeEventListener(name, onMouse, true);
    G.removeEventListener('wheel', onWheel, { capture: true });
    G.removeEventListener('keydown', onKey, true);
    G.removeEventListener('scroll', onMove, true);
    G.removeEventListener('resize', onMove, true);
    try {
      const cursor = pick.cursor;
      document.adoptedStyleSheets = document.adoptedStyleSheets.filter((sheet) => sheet !== cursor);
    } catch (_) {}
    if (pick.frame) cancelAnimationFrame(pick.frame);
    pick.ui.remove();
    pick = null;
  };

  // ---------- ce que Vela peut demander ----------

  G.__velaTweaks = {
    update(data) {
      wanted = read(data);
      local = [];
      apply();
      if (pick) {
        pick.found = null;
        redraw();
      }
    },
    // `options` : { similar, unsure, accent } pour commencer, rien pour finir.
    pick(options) {
      if (options) startPick(options);
      else stopPick();
    },
    // Ce qui attend Vela, en une liste JSON (vide : rien à dire).
    drain() {
      return outbox.length ? JSON.stringify(outbox.splice(0)) : '';
    },
    // Les touches reçues par Vela quand le clavier n'est pas dans la page.
    key(name) {
      if (!pick) return;
      if (name === 'up') widen(1);
      else if (name === 'down') widen(-1);
      else if (name === 'enter') hideCurrent();
    },
  };

  wanted = read(DATA);
  apply();
})(/*DATA*/null);
