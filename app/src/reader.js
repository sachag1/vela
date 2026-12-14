// Le mode lecture de Vela : lancé à la demande sur la page affichée (jamais
// posé d'avance). Il cherche le bloc d'article (densité de texte), en refait
// une copie propre, nœud par nœud, depuis une liste blanche (pas d'innerHTML),
// et l'affiche dans un shadow DOM par-dessus la page. L'adresse ne change pas.
// Rappelé une seconde fois, il ferme la vue. Tout est dans des try/catch : ce
// script ne doit jamais déranger la page.
(() => {
  try {
    const options = window.__velaReaderOptions || {};
    delete window.__velaReaderOptions;
    if (window !== window.top) return;
    if (window.__velaReader && options.extract !== true) {
      window.__velaReader.close();
      return;
    }
    const dark = options.dark === true;
    const french = options.fr === true;
    const say = (fr, en) => (french ? fr : en);

    // ---------- 1. trouver l'article ----------
    const NEGATIVE = /comment|sidebar|footer|nav|menu|banner|promo|advert|share|social|related|cookie|popup|modal|subscribe|newsletter|breadcrumb|widget/i;
    const SKIPPED = 'nav,aside,footer,form,[role=navigation],[role=complementary],[hidden],[aria-hidden=true]';
    const named = (element) => {
      const klass = typeof element.className === 'string' ? element.className : '';
      return NEGATIVE.test(klass + ' ' + (element.id || ''));
    };
    const scores = new Map();
    const bump = (element, amount) => {
      if (element && element.nodeType === 1) scores.set(element, (scores.get(element) || 0) + amount);
    };
    const paragraphs = document.querySelectorAll('p,pre,blockquote');
    for (let index = 0; index < paragraphs.length && index < 4000; index++) {
      const paragraph = paragraphs[index];
      if (paragraph.closest(SKIPPED)) continue;
      const text = (paragraph.textContent || '').trim();
      if (text.length < 40) continue;
      const points = 1 + Math.min(text.length / 100, 3) + (text.match(/[,;.]/g) || []).length * 0.2;
      let level = paragraph.parentElement;
      for (let depth = 0; level && depth < 3; depth++, level = level.parentElement) {
        bump(level, points / (depth + 1));
      }
    }
    let best = null;
    let bestScore = 0;
    scores.forEach((score, element) => {
      const total = (element.textContent || '').length || 1;
      let linked = 0;
      element.querySelectorAll('a').forEach((link) => (linked += (link.textContent || '').length));
      let value = score * (1 - Math.min(linked / total, 0.9));
      if (named(element)) value *= 0.3;
      if (element.tagName === 'ARTICLE' || element.tagName === 'MAIN') value *= 1.2;
      if (value > bestScore) {
        bestScore = value;
        best = element;
      }
    });
    if (bestScore < 10) best = null;

    // ---------- 2. la copie propre ----------
    const KEEP = new Set(['H1', 'H2', 'H3', 'H4', 'H5', 'H6', 'P', 'UL', 'OL', 'LI', 'BLOCKQUOTE', 'PRE', 'CODE', 'EM', 'STRONG', 'B', 'I', 'A', 'IMG', 'FIGURE', 'FIGCAPTION', 'BR', 'HR', 'SUB', 'SUP', 'TABLE', 'THEAD', 'TBODY', 'TR', 'TD', 'TH']);
    const DROP = new Set(['SCRIPT', 'STYLE', 'IFRAME', 'FORM', 'INPUT', 'BUTTON', 'SELECT', 'TEXTAREA', 'NAV', 'ASIDE', 'FOOTER', 'SVG', 'CANVAS', 'NOSCRIPT', 'TEMPLATE', 'OBJECT', 'EMBED', 'VIDEO', 'AUDIO', 'LINK', 'META', 'DIALOG', 'MATH']);

    // ---------- le texte seul, pour « Dans vos pages » ----------
    // Rien n'est ajouté ni changé dans la page : on lit ce qui est affiché, et
    // jamais ce qui est saisi. Une page de connexion ou de paiement rend null.
    if (options.extract === true) {
      const seen = (element) => (element.checkVisibility ? element.checkVisibility({ visibilityProperty: true }) : element.offsetParent !== null);
      for (const field of document.querySelectorAll('input[type=password],[autocomplete^=cc-],[autocomplete*=" cc-"],[autocomplete=one-time-code]')) {
        if (seen(field)) return null;
      }
      for (const frame of document.querySelectorAll('iframe[src]')) {
        if (/^https:\/\/([^/]*\.)?(js\.stripe\.com\/v3\/(elements|embedded-checkout)|checkout\.|payments?\.|adyen\.com|braintreegateway\.com)/i.test(frame.src) && seen(frame)) return null;
      }
      const article = best && (best.closest('article,[itemprop=articleBody],main') || best);
      const from = article || document.querySelector('main,[role=main]') || document.body;
      if (!from) return null;
      const total = (from.textContent || '').length || 1;
      const deadline = performance.now() + 40;
      const FIELDS = '[contenteditable=""],[contenteditable=true],[contenteditable=plaintext-only],[role=textbox],[role=searchbox],[role=combobox]';
      const blocks = [];
      let line = '';
      let size = 0;
      let nodes = 0;
      const flush = () => {
        const text = line.replace(/\s+/g, ' ').trim();
        line = '';
        if (!text) return;
        blocks.push(text);
        size += text.length + 1;
      };
      const full = () => size + line.length > 60000 || nodes > 20000 || performance.now() > deadline;
      const walk = (parent, depth) => {
        for (let child = parent.firstChild; child && !full(); child = child.nextSibling) {
          nodes++;
          if (child.nodeType === 3) {
            line += child.nodeValue.slice(0, 60000);
            continue;
          }
          if (child.nodeType !== 1 || depth > 60) continue;
          const tag = child.tagName.toUpperCase();
          if (tag === 'BR') {
            line += ' ';
            continue;
          }
          if (DROP.has(tag) || child.matches(SKIPPED) || child.matches(FIELDS)) continue;
          // (un bloc nommé « sidebar » ou « share », sauf s'il tient toute la page)
          if (named(child) && !KEEP.has(tag) && (child.textContent || '').length < total * 0.4) continue;
          const display = getComputedStyle(child).display;
          if (display === 'none' || !seen(child) && display !== 'contents') continue;
          const inline = display.startsWith('inline') || display === 'contents';
          if (!inline) flush();
          walk(child, depth + 1);
          if (!inline) flush();
        }
      };
      walk(from, 0);
      flush();
      return { url: location.href, title: (document.title || '').slice(0, 500), text: blocks.join('\n').slice(0, 60000) };
    }

    let budget = 6000; // nombre de nœuds, pour borner une page démesurée
    let characters = 400000;
    const web = (value) => {
      try {
        const url = new URL(String(value).trim(), document.baseURI);
        return url.protocol === 'http:' || url.protocol === 'https:' ? url.href : null;
      } catch (_) {
        return null;
      }
    };
    const copy = (source, target, depth) => {
      if (depth > 40) return;
      for (let child = source.firstChild; child && budget > 0 && characters > 0; child = child.nextSibling) {
        if (child.nodeType === 3) {
          const text = child.nodeValue.slice(0, characters);
          if (!text.trim() && !target.lastChild) continue;
          characters -= text.length;
          budget--;
          target.appendChild(document.createTextNode(text));
          continue;
        }
        if (child.nodeType !== 1) continue;
        const tag = child.tagName.toUpperCase();
        if (DROP.has(tag) || child.hidden || child.getAttribute('aria-hidden') === 'true') continue;
        if (child !== best && named(child) && !KEEP.has(tag)) continue;
        if (!KEEP.has(tag)) {
          copy(child, target, depth + 1); // (balise inconnue : on garde son contenu)
          continue;
        }
        let node;
        if (tag === 'IMG') {
          const address = web(child.currentSrc || child.getAttribute('src') || child.getAttribute('data-src') || '');
          if (!address) continue;
          node = document.createElement('img');
          node.setAttribute('src', address);
          node.setAttribute('alt', (child.getAttribute('alt') || '').slice(0, 300));
          node.setAttribute('referrerpolicy', 'no-referrer');
          node.setAttribute('loading', 'lazy');
        } else if (tag === 'A') {
          node = document.createElement('a');
          const address = web(child.getAttribute('href') || '');
          if (address) {
            node.setAttribute('href', address);
            node.setAttribute('rel', 'noopener noreferrer nofollow');
          }
        } else {
          node = document.createElement(tag.toLowerCase());
        }
        budget--;
        target.appendChild(node);
        if (tag !== 'IMG' && tag !== 'BR' && tag !== 'HR') copy(child, node, depth + 1);
      }
    };

    // ---------- 3. la vue ----------
    const host = document.createElement('div');
    const root = host.attachShadow({ mode: 'closed' });
    const colors = dark
      ? { back: '#17181b', text: '#e6e6e8', dim: '#9a9aa2', link: '#8ab4ff', line: '#33353a', code: '#222428' }
      : { back: '#fbfaf7', text: '#1f1f22', dim: '#6a6a72', link: '#1a55c4', line: '#dcdad4', code: '#efede8' };
    let size = 19;
    const style = document.createElement('style');
    const paint = () => {
      style.textContent = `
        :host { all: initial; }
        .view { position: fixed; inset: 0; z-index: 2147483647; overflow: auto; background: ${colors.back}; color: ${colors.text};
          font: ${size}px/1.7 Georgia, 'Times New Roman', serif; }
        .bar { position: sticky; top: 0; display: flex; justify-content: flex-end; gap: 6px; padding: 10px 14px;
          background: ${colors.back}; border-bottom: 1px solid ${colors.line}; font: 14px system-ui, sans-serif; }
        .bar button { all: unset; cursor: pointer; padding: 5px 11px; border-radius: 8px; color: ${colors.dim};
          border: 1px solid ${colors.line}; }
        .bar button:hover { color: ${colors.text}; }
        .page { max-width: 42em; margin: 0 auto; padding: 28px 22px 90px; }
        h1, h2, h3, h4, h5, h6 { line-height: 1.25; margin: 1.4em 0 0.5em; font-family: system-ui, sans-serif; }
        h1 { font-size: 1.7em; margin-top: 0.4em; }
        p, ul, ol, blockquote, pre, figure, table { margin: 0 0 1em; }
        a { color: ${colors.link}; }
        img { max-width: 100%; height: auto; border-radius: 6px; display: block; margin: 1em auto; }
        blockquote { margin-left: 0; padding-left: 1em; border-left: 3px solid ${colors.line}; color: ${colors.dim}; }
        pre, code { font: 0.85em Consolas, monospace; background: ${colors.code}; border-radius: 5px; }
        pre { padding: 12px 14px; overflow: auto; } code { padding: 1px 5px; } pre code { padding: 0; background: none; }
        figcaption { color: ${colors.dim}; font-size: 0.8em; text-align: center; }
        table { border-collapse: collapse; } td, th { border: 1px solid ${colors.line}; padding: 4px 8px; }
        hr { border: 0; border-top: 1px solid ${colors.line}; }
        .none { text-align: center; color: ${colors.dim}; padding-top: 18vh; font-family: system-ui, sans-serif; }`;
    };
    paint();
    const view = document.createElement('div');
    view.className = 'view';
    view.tabIndex = -1;
    const bar = document.createElement('div');
    bar.className = 'bar';
    const button = (label, action, title) => {
      const control = document.createElement('button');
      control.textContent = label;
      control.title = title;
      control.addEventListener('click', (event) => {
        event.preventDefault();
        action();
      });
      bar.appendChild(control);
    };
    const page = document.createElement('div');
    page.className = 'page';
    const content = document.createElement('div');
    if (best) {
      copy(best, content, 0);
      const title = (document.title || '').trim().slice(0, 300);
      if (title && !content.querySelector('h1')) {
        const heading = document.createElement('h1');
        heading.textContent = title;
        content.insertBefore(heading, content.firstChild);
      }
    }
    // (trop peu de texte une fois nettoyé : pas un article)
    const readable = best && (content.textContent || '').trim().length > 200;
    if (readable) {
      page.appendChild(content);
    } else {
      const none = document.createElement('div');
      none.className = 'none';
      none.textContent = say('Aucun article à lire sur cette page.', 'No article to read on this page.');
      page.appendChild(none);
    }

    const scrollTop = document.scrollingElement ? document.scrollingElement.scrollTop : 0;
    const overflow = document.documentElement.style.overflow;
    const onKey = (event) => {
      if (event.key === 'Escape') {
        event.preventDefault();
        event.stopPropagation();
        close();
      }
    };
    const close = () => {
      window.removeEventListener('keydown', onKey, true);
      host.remove();
      document.documentElement.style.overflow = overflow;
      if (document.scrollingElement) document.scrollingElement.scrollTop = scrollTop;
      delete window.__velaReader;
    };
    if (readable) {
      button('A\u2212', () => { size = Math.max(14, size - 2); paint(); }, say('Texte plus petit', 'Smaller text'));
      button('A+', () => { size = Math.min(32, size + 2); paint(); }, say('Texte plus grand', 'Larger text'));
    }
    button('\u00d7', close, say('Fermer (Échap)', 'Close (Esc)'));
    view.appendChild(bar);
    view.appendChild(page);
    root.appendChild(style);
    root.appendChild(view);
    document.documentElement.style.overflow = 'hidden';
    document.documentElement.appendChild(host);
    window.addEventListener('keydown', onKey, true);
    view.focus();
    window.__velaReader = { close };

    // Essai : ce que la copie contient (étiquettes, attributs, liens), sans le texte.
    if (options.probe === true) {
      const tags = {};
      const attributes = {};
      const stack = [content];
      while (stack.length) {
        const element = stack.pop();
        for (const child of element.children) {
          tags[child.tagName] = (tags[child.tagName] || 0) + 1;
          for (const attribute of child.attributes) attributes[attribute.name] = (attributes[attribute.name] || 0) + 1;
          stack.push(child);
        }
      }
      const links = Array.from(content.querySelectorAll('a[href]')).map((link) => link.getAttribute('href'));
      return JSON.stringify({ readable: !!readable, tags, attributes, links, text: (content.textContent || '').length });
    }
  } catch (error) {
    try {
      return 'error: ' + error;
    } catch (_) {}
  }
})();
