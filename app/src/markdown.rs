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

/// Le texte Markdown mis en HTML. Le HTML brut du fichier est montré comme
/// du texte, jamais exécuté, et les liens `javascript:` sont neutralisés.
pub fn to_html(source: &str) -> String {
    let options = Options::ENABLE_TABLES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_HEADING_ATTRIBUTES;
    let events = Parser::new_ext(source, options).map(|event| match event {
        Event::Html(text) | Event::InlineHtml(text) => Event::Text(text),
        Event::Start(Tag::Link { link_type, dest_url, title, id }) if is_script(&dest_url) => {
            Event::Start(Tag::Link { link_type, dest_url: "#".into(), title, id })
        }
        Event::Start(Tag::Image { link_type, dest_url, title, id }) if is_script(&dest_url) => {
            Event::Start(Tag::Image { link_type, dest_url: "".into(), title, id })
        }
        other => other,
    });
    let mut body = String::new();
    html::push_html(&mut body, events);
    body
}

fn is_script(url: &str) -> bool {
    let compact: String = url.chars().filter(|c| !c.is_whitespace() && !c.is_control()).collect();
    let lower = compact.to_lowercase();
    lower.starts_with("javascript:") || lower.starts_with("vbscript:") || lower.starts_with("data:text/html")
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
}
