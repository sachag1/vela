//! Les fichiers Markdown (.md) ouverts dans Vela.
//!
//! Le moteur affiche un .md local comme du texte brut. Une fois la page
//! chargée, Vela lit le fichier, le met en forme et remplace le texte par le
//! document mis en page. L'adresse reste celle du fichier : recharger relit le
//! fichier, et les liens et images relatifs restent valables.

use pulldown_cmark::{html, Event, Options, Parser, Tag};

/// Le chemin du fichier Markdown local derrière cette adresse, s'il y en a un.
pub fn local_file(url: &str) -> Option<std::path::PathBuf> {
    let rest = url.strip_prefix("file:///")?;
    let rest = rest.split(['?', '#']).next().unwrap_or(rest);
    let lower = rest.to_lowercase();
    if !(lower.ends_with(".md") || lower.ends_with(".markdown")) {
        return None;
    }
    Some(std::path::PathBuf::from(percent_decode(rest)))
}

fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() && bytes[i + 1].is_ascii_hexdigit() && bytes[i + 2].is_ascii_hexdigit() {
            if let Ok(byte) = u8::from_str_radix(&text[i + 1..i + 3], 16) {
                out.push(byte);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Le texte Markdown mis en HTML. Rien de ce que contient le fichier ne doit
/// pouvoir s'exécuter : le HTML brut est montré comme du texte, les titres ne
/// gardent que leur ancre et leurs classes (un attribut libre comme
/// `{onmouseover=…}` serait du script), et un lien ou une image ne passe que
/// si son adresse est d'un genre connu.
pub fn to_html(source: &str) -> String {
    let options = Options::ENABLE_TABLES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_HEADING_ATTRIBUTES;
    let events = Parser::new_ext(source, options).map(|event| match event {
        Event::Html(text) | Event::InlineHtml(text) => Event::Text(text),
        Event::Start(Tag::Heading { level, id, classes, .. }) => {
            Event::Start(Tag::Heading { level, id, classes, attrs: Vec::new() })
        }
        Event::Start(Tag::Link { link_type, dest_url, title, id }) if !is_safe_link(&dest_url, false) => {
            Event::Start(Tag::Link { link_type, dest_url: "#".into(), title, id })
        }
        Event::Start(Tag::Image { link_type, dest_url, title, id }) if !is_safe_link(&dest_url, true) => {
            Event::Start(Tag::Image { link_type, dest_url: "".into(), title, id })
        }
        other => other,
    });
    let mut body = String::new();
    html::push_html(&mut body, events);
    body
}

/// Cette adresse peut-elle servir de lien (ou d'image) dans un document ?
/// Une adresse relative, ou d'un des genres admis ; tout le reste
/// (`javascript:`, `vbscript:`, `data:text/html`…) est refusé. Les blancs et
/// caractères de contrôle sont ôtés d'abord, comme le fait le moteur.
fn is_safe_link(url: &str, image: bool) -> bool {
    let compact: String = url.chars().filter(|c| !c.is_whitespace() && !c.is_control()).collect();
    let lower = compact.to_lowercase();
    let Some((scheme, _)) = lower.split_once(':') else {
        return true;
    };
    // Un deux-points après `/`, `?` ou `#` n'annonce pas un genre d'adresse.
    let named = scheme.starts_with(|c: char| c.is_ascii_alphabetic())
        && scheme.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'));
    if !named {
        return true;
    }
    match scheme {
        "http" | "https" | "file" => true,
        "mailto" | "tel" => !image,
        "data" => {
            image && ["data:image/png", "data:image/jpeg", "data:image/gif", "data:image/webp"]
                .iter()
                .any(|kind| lower.starts_with(kind))
        }
        // Une lettre seule : un lecteur de Windows (`C:/notes/plan.md`).
        _ => scheme.len() == 1,
    }
}

/// Le script qui remplace le texte brut par le document mis en page.
pub fn script(path: &std::path::Path) -> Option<String> {
    let source = std::fs::read_to_string(path).ok()?;
    let body = to_html(&source);
    let title = path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
    let body = serde_json::to_string(&body).ok()?;
    let title = serde_json::to_string(&title).ok()?;
    let style = serde_json::to_string(STYLE).ok()?;
    Some(format!(
        r#"(() => {{
  if (document.documentElement.dataset.velaMarkdown) return;
  document.documentElement.dataset.velaMarkdown = "1";
  const style = document.createElement("style");
  style.textContent = {style};
  document.head.replaceChildren(style);
  // Deuxième barrière : même si du script passait la mise en forme, la page
  // n'a le droit d'en exécuter aucun.
  const policy = document.createElement("meta");
  policy.httpEquiv = "Content-Security-Policy";
  policy.content = "script-src 'none'; object-src 'none'; base-uri 'none'; form-action 'none'";
  document.head.append(policy);
  const meta = document.createElement("meta");
  meta.name = "color-scheme";
  meta.content = "light dark";
  document.head.append(meta);
  document.title = {title};
  const article = document.createElement("article");
  article.innerHTML = {body};
  document.body.replaceChildren(article);
}})();"#
    ))
}

/// La mise en page : une colonne de lecture, aux couleurs du thème de Windows.
const STYLE: &str = "
:root { color-scheme: light dark; --fg: #1d1d22; --muted: #5d5d68; --bg: #fbfbfa; --line: #e3e3e0; --code: #f1f1ee; --link: #3b5bdb; }
@media (prefers-color-scheme: dark) { :root { --fg: #e6e6ea; --muted: #a0a0aa; --bg: #17171b; --line: #2c2c33; --code: #222228; --link: #8ea6ff; } }
html { background: var(--bg); color: var(--fg); }
body { margin: 0; font: 16px/1.65 'Segoe UI Variable Text', 'Segoe UI', system-ui, sans-serif; }
article { max-width: 72ch; margin: 0 auto; padding: 56px 28px 96px; }
h1, h2, h3, h4 { line-height: 1.25; margin: 1.8em 0 .6em; font-family: 'Segoe UI Variable Display', 'Segoe UI', system-ui, sans-serif; }
h1 { font-size: 2.1em; margin-top: 0; } h2 { font-size: 1.5em; padding-bottom: .3em; border-bottom: 1px solid var(--line); } h3 { font-size: 1.2em; }
a { color: var(--link); text-underline-offset: 2px; }
code, pre { font-family: 'Cascadia Code', Consolas, monospace; font-size: .9em; background: var(--code); border-radius: 6px; }
code { padding: .15em .35em; }
pre { padding: 14px 16px; overflow-x: auto; line-height: 1.5; } pre code { padding: 0; background: none; }
blockquote { margin: 1em 0; padding: .2em 1em; color: var(--muted); border: 1px solid var(--line); border-radius: 8px; }
table { border-collapse: collapse; margin: 1em 0; display: block; overflow-x: auto; }
th, td { border: 1px solid var(--line); padding: 6px 12px; text-align: left; } th { background: var(--code); }
img { max-width: 100%; } hr { border: 0; border-top: 1px solid var(--line); margin: 2em 0; }
li + li { margin-top: .25em; } input[type=checkbox] { margin-right: .4em; }
";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_local_markdown_files() {
        assert_eq!(local_file("file:///C:/notes/A%20b.md#x"), Some("C:/notes/A b.md".into()));
        assert_eq!(local_file("file:///C:/notes/readme.MARKDOWN"), Some("C:/notes/readme.MARKDOWN".into()));
        assert_eq!(local_file("file:///C:/notes/page.html"), None);
        assert_eq!(local_file("https://example.com/readme.md"), None);
    }

    #[test]
    fn raw_html_is_shown_as_text() {
        let html = to_html("# Titre\n\n<img src=x onerror=alert(1)>\n\n| a | b |\n|---|---|\n| 1 | 2 |\n");
        assert!(html.contains("<h1>Titre</h1>"));
        assert!(html.contains("&lt;img"));
        assert!(html.contains("<table>"));
        assert!(!to_html("[x](javascript:alert(1))").contains("javascript"));
    }

    #[test]
    fn headings_keep_no_free_attribute() {
        let html = to_html("# Titre {#ancre .note onmouseover=alert(1) style=x}\n");
        assert!(html.contains("id=\"ancre\""));
        assert!(html.contains("class=\"note\""));
        assert!(!html.contains("onmouseover"));
        assert!(!html.contains("style"));
    }

    #[test]
    fn links_are_allowed_by_kind() {
        for safe in ["https://example.com/a", "http://example.com", "page.md#titre", "../a/b.md", "#ancre", "mailto:a@example.com", "C:/notes/plan.md", "file:///C:/a.md", "a/b?x=1:2"] {
            assert!(is_safe_link(safe, false), "{safe}");
        }
        for unsafe_ in ["javascript:alert(1)", "JaVa\tScript:alert(1)", " javascript:alert(1)", "vbscript:x", "data:text/html,<script>1</script>", "data:image/png;base64,AAAA", "ms-settings:x", "edge://settings", "chrome-extension://abc/x.html"] {
            assert!(!is_safe_link(unsafe_, false), "{unsafe_}");
        }
        assert!(is_safe_link("data:image/png;base64,AAAA", true));
        assert!(!is_safe_link("data:image/svg+xml,<svg onload=alert(1)>", true));
        assert!(!is_safe_link("javascript:alert(1)", true));
        let html = to_html("[a](javascript:alert(1)) ![b](vbscript:x) [c](https://example.com)");
        assert!(!html.contains("javascript") && !html.contains("vbscript"));
        assert!(html.contains("https://example.com"));
    }
}
