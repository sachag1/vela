//! Les retouches : ce que l'utilisateur change à un site (éléments masqués,
//! couleurs, texte, CSS libre), gardé par domaine dans `tweaks.json`.
//!
//! Ici : le format, le rangement par domaine, la feuille de style produite et
//! les contrôles de ce qui vient de la page. Rien de ce fichier ne touche au
//! moteur : `engine/tweaks.rs` pose le script (`tweaks.js`) dans un monde
//! isolé de chaque page, `browser/tweaks_panel.rs` dessine le panneau.
//!
//! Sécurité, en bref : la page ne voit ni ce fichier, ni le script, ni le
//! canal qui remonte les clics du mode Masquer (Vela vient les chercher dans
//! le monde isolé, où la page n'a pas accès). Ce qui remonte reste traité comme douteux : un
//! sélecteur est borné et vérifié (`valid_selector`), un libellé est nettoyé
//! (`clean_label`), et le site concerné est toujours celui que le moteur
//! connaît, jamais celui que dirait un message.

use std::{collections::BTreeMap, fs, path::PathBuf};

use serde::{Deserialize, Serialize};

use crate::store;

/// La version du format écrit. Un fichier plus récent n'est jamais réécrit.
pub const VERSION: u32 = 1;
/// Le script posé dans chaque page ; `/*DATA*/null` y est remplacé.
const SCRIPT: &str = include_str!("tweaks.js");
/// Le nom du monde isolé où vit le script.
pub const WORLD: &str = "vela-tweaks";

/// Les polices proposées : toutes livrées avec Windows. La première entrée
/// (vide) rend celle du site.
pub const FONTS: [(&str, &str); 7] = [
    ("", "sans-serif"),
    ("Segoe UI", "sans-serif"),
    ("Arial", "sans-serif"),
    ("Verdana", "sans-serif"),
    ("Georgia", "serif"),
    ("Cambria", "serif"),
    ("Consolas", "monospace"),
];

pub const HUE: (i32, i32, i32) = (-180, 180, 15);
pub const PERCENT: (i32, i32, i32) = (50, 150, 5);
pub const TEXT_SIZE: (i32, i32, i32) = (80, 200, 10);
const MAX_HIDES: usize = 200;
const MAX_CSS: usize = 20_000;

/// Le sombre forcé pour un site : comme le réglage général, toujours, jamais.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Dark {
    #[default]
    Auto,
    On,
    Off,
}

/// Un élément masqué : son sélecteur et, s'il vit dans un shadow DOM ouvert,
/// les sélecteurs des hôtes à traverser, du plus extérieur au plus proche.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Hide {
    pub selector: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub hosts: Vec<String>,
    /// Ce qu'on en dit dans la liste (un bout de son texte).
    pub label: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Site {
    /// L'interrupteur du site : éteint, rien n'est appliqué, rien n'est perdu.
    pub on: bool,
    pub hides: Vec<Hide>,
    pub dark: Dark,
    /// Teinte en degrés, contraste et luminosité en pour cent.
    pub hue: i32,
    pub contrast: i32,
    pub brightness: i32,
    /// Une police de [`FONTS`], ou vide.
    pub font: String,
    /// Taille du texte en pour cent.
    pub text_size: i32,
    pub css: String,
    /// Le CSS libre peut charger des adresses d'autres sites (dit et accepté
    /// dans le panneau).
    pub external: bool,
}

impl Default for Site {
    fn default() -> Self {
        Self {
            on: true,
            hides: Vec::new(),
            dark: Dark::Auto,
            hue: 0,
            contrast: 100,
            brightness: 100,
            font: String::new(),
            text_size: 100,
            css: String::new(),
            external: false,
        }
    }
}

impl Site {
    /// Plus rien à garder ? (l'interrupteur seul ne compte pas.)
    pub fn is_empty(&self) -> bool {
        let blank = Site { on: self.on, ..Site::default() };
        *self == blank
    }

    pub fn colors_changed(&self) -> bool {
        self.hue != 0 || self.contrast != 100 || self.brightness != 100
    }

    /// Ramène chaque valeur dans ses bornes (fichier écrit à la main, autre version).
    fn tidy(&mut self) {
        self.hue = self.hue.clamp(HUE.0, HUE.1);
        self.contrast = self.contrast.clamp(PERCENT.0, PERCENT.1);
        self.brightness = self.brightness.clamp(PERCENT.0, PERCENT.1);
        self.text_size = self.text_size.clamp(TEXT_SIZE.0, TEXT_SIZE.1);
        if !FONTS.iter().any(|(name, _)| *name == self.font) {
            self.font.clear();
        }
        self.hides.retain(|hide| valid_selector(&hide.selector) && hide.hosts.iter().all(|host| valid_selector(host)));
        self.hides.truncate(MAX_HIDES);
        if self.css.len() > MAX_CSS {
            self.css = clip(&self.css, MAX_CSS);
        }
    }

    /// En quelques mots, pour la liste des réglages : « 3 masqués · sombre · CSS ».
    pub fn summary(&self, french: bool) -> String {
        let mut parts = Vec::new();
        match (self.hides.len(), french) {
            (0, _) => {}
            (1, true) => parts.push("1 masqué".to_string()),
            (count, true) => parts.push(format!("{count} masqués")),
            (count, false) => parts.push(format!("{count} hidden")),
        }
        match self.dark {
            Dark::On => parts.push(if french { "sombre" } else { "dark" }.to_string()),
            Dark::Off => parts.push(if french { "jamais sombre" } else { "never dark" }.to_string()),
            Dark::Auto => {}
        }
        if self.colors_changed() {
            parts.push(if french { "couleurs" } else { "colours" }.to_string());
        }
        if !self.font.is_empty() || self.text_size != 100 {
            parts.push(if french { "texte" } else { "text" }.to_string());
        }
        if !self.css.trim().is_empty() {
            parts.push("CSS".to_string());
        }
        if !self.on {
            parts.push(if french { "en pause" } else { "paused" }.to_string());
        }
        parts.join(" · ")
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Tweaks {
    pub version: u32,
    /// Le réglage général : forcer le sombre sur tous les sites clairs.
    pub dark_all: bool,
    pub sites: BTreeMap<String, Site>,
    /// Fenêtre privée, ou fichier d'une version plus récente : on ne l'écrit pas.
    #[serde(skip)]
    frozen: bool,
}

/// Ce qui a empêché de relire le fichier.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoadError {
    /// Illisible : une copie `tweaks.json.bad` est gardée, on repart de zéro.
    Broken,
    /// Écrit par une version plus récente de Vela : lu au mieux, jamais réécrit.
    Newer,
}

fn path() -> PathBuf {
    store::data_dir().join("tweaks.json")
}

impl Tweaks {
    /// `private` : lit les retouches existantes, n'écrira jamais rien.
    pub fn load(private: bool) -> (Self, Option<LoadError>) {
        let Ok(bytes) = fs::read(path()) else {
            return (Self { version: VERSION, frozen: private, ..Self::default() }, None);
        };
        let (mut tweaks, error) = Self::parse(&bytes);
        if error == Some(LoadError::Broken) && !private {
            let _ = fs::copy(path(), path().with_extension("json.bad"));
        }
        tweaks.frozen |= private;
        (tweaks, error)
    }

    fn parse(bytes: &[u8]) -> (Self, Option<LoadError>) {
        match serde_json::from_slice::<Tweaks>(bytes) {
            Ok(mut tweaks) => {
                for site in tweaks.sites.values_mut() {
                    site.tidy();
                }
                tweaks.sites.retain(|key, _| valid_key(key));
                if tweaks.version > VERSION {
                    tweaks.frozen = true;
                    (tweaks, Some(LoadError::Newer))
                } else {
                    tweaks.version = VERSION;
                    (tweaks, None)
                }
            }
            Err(_) => (Self { version: VERSION, ..Self::default() }, Some(LoadError::Broken)),
        }
    }

    /// Le texte à écrire, ou rien si ce n'est pas à écrire (fenêtre privée).
    /// L'écriture elle-même se fait hors du fil de l'interface ([`write`]).
    pub fn to_save(&self) -> Option<Vec<u8>> {
        if self.frozen {
            return None;
        }
        serde_json::to_vec_pretty(self).ok()
    }

    /// La clé sous laquelle ranger les retouches de cet hôte : l'entrée qui
    /// le couvre déjà (lui-même ou un domaine parent), sinon lui-même.
    pub fn key_for(&self, host: &str) -> String {
        self.covering(host).last().map_or_else(|| host.to_string(), |(key, _)| (*key).clone())
    }

    /// Les entrées qui couvrent cet hôte, de la plus générale à la plus précise.
    pub fn covering(&self, host: &str) -> Vec<(&String, &Site)> {
        let mut found: Vec<_> = self.sites.iter().filter(|(key, _)| covers(key, host)).collect();
        found.sort_by_key(|(key, _)| key.len());
        found
    }

    pub fn site(&self, key: &str) -> Site {
        self.sites.get(key).cloned().unwrap_or_default()
    }

    /// Change les retouches d'un site ; une entrée redevenue vide disparaît.
    pub fn edit(&mut self, key: &str, change: impl FnOnce(&mut Site)) {
        if !valid_key(key) {
            return;
        }
        let site = self.sites.entry(key.to_string()).or_default();
        change(site);
        site.tidy();
        if site.is_empty() && site.on {
            self.sites.remove(key);
        }
    }

    /// Faut-il forcer le sombre à cette adresse ?
    pub fn dark_policy(&self) -> DarkPolicy {
        let mut policy = DarkPolicy { all: self.dark_all, on: Vec::new(), off: Vec::new() };
        for (key, site) in &self.sites {
            match site.dark {
                Dark::On if site.on => policy.on.push(key.clone()),
                Dark::Off => policy.off.push(key.clone()),
                _ => {}
            }
        }
        policy
    }

    /// Le script à poser dans chaque page, avec ce qu'il doit appliquer.
    pub fn script(&self) -> String {
        SCRIPT.replacen("/*DATA*/null", &self.payload(), 1)
    }

    /// Ce que le script reçoit : par domaine, la feuille produite, le CSS
    /// libre et les éléments masqués. Les sites en pause n'y sont pas.
    fn payload(&self) -> String {
        let sites: serde_json::Map<String, serde_json::Value> = self
            .sites
            .iter()
            .filter(|(_, site)| site.on)
            .filter_map(|(key, site)| {
                let css = generated_css(site);
                if css.is_empty() && site.css.trim().is_empty() && site.hides.is_empty() && site.text_size == 100 {
                    return None;
                }
                let hides: Vec<_> =
                    site.hides.iter().map(|hide| serde_json::json!({ "s": hide.selector, "h": hide.hosts })).collect();
                Some((
                    key.clone(),
                    serde_json::json!({ "css": css, "user": site.css, "ext": site.external, "size": site.text_size, "hides": hides }),
                ))
            })
            .collect();
        // (« < » échappé : le texte ne doit jamais pouvoir fermer un bloc de script)
        serde_json::json!({ "v": VERSION, "sites": sites }).to_string().replace('<', "\\u003c")
    }
}

/// Au lancement, avant la première page : s'il existe des retouches, elles
/// partent au moteur pour que cette page naisse déjà retouchée. Sans
/// retouche (le cas courant), on ne lit qu'un fichier absent.
pub fn startup(engine: &crate::engine::Engine) {
    let (tweaks, _) = Tweaks::load(false);
    if !tweaks.sites.is_empty() || tweaks.dark_all {
        engine.send(crate::engine::Cmd::Tweaks(crate::engine::tweaks::TweakCmd::Update {
            script: tweaks.script(),
            dark: tweaks.dark_policy(),
        }));
    }
}

/// Écrit le fichier (appelé hors du fil de l'interface) : d'abord à côté,
/// puis à sa place, pour ne jamais laisser un fichier à moitié écrit.
pub fn write(bytes: &[u8]) -> std::io::Result<()> {
    let target = path();
    if let Some(dir) = target.parent() {
        fs::create_dir_all(dir)?;
    }
    let temporary = target.with_extension("json.tmp");
    fs::write(&temporary, bytes)?;
    fs::rename(&temporary, &target)
}

/// Qui doit être en sombre forcé : le réglage général et les exceptions.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DarkPolicy {
    pub all: bool,
    pub on: Vec<String>,
    pub off: Vec<String>,
}

impl DarkPolicy {
    /// L'entrée la plus précise décide ; sans entrée, le réglage général.
    pub fn wants(&self, url: &str) -> bool {
        let Some(host) = host_of(url) else { return false };
        let best = |keys: &[String]| keys.iter().filter(|key| covers(key, &host)).map(String::len).max();
        match (best(&self.on), best(&self.off)) {
            (Some(on), Some(off)) => on > off,
            (Some(_), None) => true,
            (None, Some(_)) => false,
            (None, None) => self.all,
        }
    }
}

/// L'hôte d'une adresse http(s), en minuscules, sans port ni `www.`.
/// Rien pour les autres adresses (fichiers, pages internes, extensions).
pub fn host_of(url: &str) -> Option<String> {
    let rest = url.strip_prefix("https://").or_else(|| url.strip_prefix("http://"))?;
    let authority = rest.split(['/', '?', '#']).next()?;
    let host = authority.rsplit('@').next()?;
    let host = if let Some(end) = host.find(']') { &host[..=end] } else { host.split(':').next()? };
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    let host = host.strip_prefix("www.").unwrap_or(&host).to_string();
    valid_key(&host).then_some(host)
}

fn valid_key(key: &str) -> bool {
    !key.is_empty()
        && key.len() <= 253
        && key.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '[' | ']' | ':'))
}

/// `key` couvre-t-il `host` ? Lui-même, ou un de ses sous-domaines.
pub fn covers(key: &str, host: &str) -> bool {
    host == key || host.strip_suffix(key).is_some_and(|rest| rest.ends_with('.'))
}

fn clip(text: &str, max: usize) -> String {
    let mut end = max.min(text.len());
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_string()
}

/// Un sélecteur remonté par la page est-il acceptable ? Il ne doit pouvoir
/// ni fermer la règle où on le pose, ni en ouvrir une autre.
pub fn valid_selector(selector: &str) -> bool {
    let selector = selector.trim();
    !selector.is_empty()
        && selector.len() <= 600
        && !selector.contains("/*")
        && !selector.chars().any(|c| matches!(c, '{' | '}' | ';' | '@' | '<') || c.is_control())
}

/// Un libellé venu de la page : une ligne, courte, sans caractère de contrôle
/// ni marque de sens d'écriture.
pub fn clean_label(label: &str) -> String {
    let mut clean = String::new();
    let mut space = false;
    for c in label.chars() {
        if c.is_whitespace() || c.is_control() {
            space = !clean.is_empty();
            continue;
        }
        if matches!(c, '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' | '\u{FEFF}') {
            continue;
        }
        if space {
            clean.push(' ');
            space = false;
        }
        clean.push(c);
        if clean.chars().count() >= 60 {
            clean.push('…');
            break;
        }
    }
    clean
}

/// Un message du script, une fois vérifié.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PageMessage {
    /// Un clic en mode Masquer.
    Hide(Hide),
    /// Ctrl+Z tapé dans la page.
    Undo,
    /// Échap tapé dans la page.
    Done,
    /// Le script a essayé d'appliquer les retouches : `false` s'il n'a pas pu.
    Applied(bool),
}

/// Lit ce que le script avait à dire (une liste de messages). Tout ce qui n'a
/// pas la forme attendue est jeté.
pub fn parse_messages(payload: &str) -> Vec<PageMessage> {
    if payload.len() > 60_000 {
        return Vec::new();
    }
    let list: Vec<serde_json::Value> = serde_json::from_str(payload).unwrap_or_default();
    list.iter().take(50).filter_map(|message| parse_message(&message.to_string())).collect()
}

/// Lit un message du script.
pub fn parse_message(payload: &str) -> Option<PageMessage> {
    if payload.len() > 4000 {
        return None;
    }
    let value: serde_json::Value = serde_json::from_str(payload).ok()?;
    match value.get("t")?.as_str()? {
        "hide" => {
            let selector = value.get("s")?.as_str()?.trim().to_string();
            let hosts: Vec<String> = match value.get("h") {
                Some(serde_json::Value::Array(list)) => {
                    list.iter().map(|host| host.as_str().map(|host| host.trim().to_string())).collect::<Option<_>>()?
                }
                _ => Vec::new(),
            };
            if !valid_selector(&selector) || hosts.len() > 6 || !hosts.iter().all(|host| valid_selector(host)) {
                return None;
            }
            let label = clean_label(value.get("label").and_then(|label| label.as_str()).unwrap_or(""));
            Some(PageMessage::Hide(Hide { selector, hosts, label }))
        }
        "undo" => Some(PageMessage::Undo),
        "done" => Some(PageMessage::Done),
        "applied" => Some(PageMessage::Applied(value.get("ok")?.as_bool()?)),
        _ => None,
    }
}

fn ratio(percent: i32) -> String {
    let value = format!("{:.3}", f64::from(percent) / 100.0);
    value.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// La feuille produite par les réglages de couleurs et de texte.
pub fn generated_css(site: &Site) -> String {
    let mut css = String::new();
    if site.colors_changed() {
        // Le filtre est posé sur la racine (la seule place où il ne déplace
        // pas les éléments fixes) ; les images et les vidéos reçoivent le
        // filtre inverse, appliqué avant : elles ressortent intactes.
        let (hue, contrast, brightness) = (site.hue, site.contrast, site.brightness);
        css.push_str(&format!(
            "html{{filter:hue-rotate({hue}deg) contrast({}) brightness({})!important}}\n",
            ratio(contrast),
            ratio(brightness),
        ));
        css.push_str(&format!(
            "img,video,canvas,iframe,embed,object,svg image{{filter:brightness({}) contrast({}) hue-rotate({}deg)!important}}\n",
            ratio((10_000.0 / f64::from(brightness)).round() as i32),
            ratio((10_000.0 / f64::from(contrast)).round() as i32),
            -hue,
        ));
    }
    if let Some((name, family)) = FONTS.iter().find(|(name, _)| !name.is_empty() && *name == site.font) {
        // Tout le texte, sauf ce qui dessine des icônes avec une police, et
        // le code (sauf si l'on a justement choisi une police à chasse fixe).
        let code = if *family == "monospace" { "" } else { ":not(code,pre,kbd,samp,code *,pre *)" };
        css.push_str(&format!(
            "html,body,body *:not(svg,svg *,i,[class*=\"icon\" i],[class*=\"fa-\"],[class^=\"fa \"],[class*=\"symbol\" i],[class*=\"glyph\" i],[aria-hidden=\"true\"]){code}{{font-family:\"{name}\",{family}!important}}\n"
        ));
    }
    // (La taille du texte n'est pas ici : le script la règle sur la taille de
    // base que la page s'est donnée, qu'il doit d'abord mesurer.)
    css
}

/// Retire les commentaires et résout les échappements, pour chercher dans un
/// CSS ce qu'un moteur y lirait (`u\72l(` est `url(`).
fn plain_css(css: &str) -> String {
    let mut out = String::with_capacity(css.len());
    let mut chars = css.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '/' && chars.peek() == Some(&'*') {
            chars.next();
            let mut last = ' ';
            for next in chars.by_ref() {
                if last == '*' && next == '/' {
                    break;
                }
                last = next;
            }
            continue;
        }
        if c == '\\' {
            let mut hex = String::new();
            while hex.len() < 6 && chars.peek().is_some_and(char::is_ascii_hexdigit) {
                hex.push(chars.next().unwrap_or('0'));
            }
            if hex.is_empty() {
                match chars.next() {
                    Some('\n') | None => {}
                    Some(next) => out.push(next),
                }
            } else {
                if chars.peek().is_some_and(|next| next.is_whitespace()) {
                    chars.next();
                }
                out.push(u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32).unwrap_or('\u{FFFD}'));
            }
            continue;
        }
        out.push(c);
    }
    out
}

/// Les sites qu'un CSS libre irait chercher (images, polices, `@import`) :
/// leurs hôtes, sans doublon. Les adresses `data:` et relatives n'en sont pas.
pub fn external_hosts(css: &str) -> Vec<String> {
    let plain = plain_css(css);
    let lower = plain.to_ascii_lowercase();
    let mut targets: Vec<String> = Vec::new();
    // `url(...)` et `src(...)` : l'adresse est entre les parenthèses.
    for opener in ["url(", "src("] {
        let mut from = 0;
        while let Some(found) = lower[from..].find(opener) {
            let start = from + found + opener.len();
            let end = plain[start..].find(')').map_or(plain.len(), |end| start + end);
            targets.push(plain[start..end].trim().trim_matches(['"', '\'']).trim().to_string());
            from = start;
        }
    }
    // `@import "..."` et `image-set("...")` : l'adresse peut être une simple chaîne.
    for opener in ["@import", "image-set("] {
        let mut from = 0;
        while let Some(found) = lower[from..].find(opener) {
            let start = from + found + opener.len();
            let end = plain[start..].find([';', '{', '}']).map_or(plain.len(), |end| start + end);
            let mut rest = &plain[start..end];
            while let Some(quote) = rest.find(['"', '\'']) {
                let mark = rest[quote..].chars().next().unwrap_or('"');
                let Some(close) = rest[quote + 1..].find(mark) else { break };
                targets.push(rest[quote + 1..quote + 1 + close].trim().to_string());
                rest = &rest[quote + 2 + close..];
            }
            from = start;
        }
    }
    let mut hosts: Vec<String> = Vec::new();
    for target in targets {
        let lower = target.to_ascii_lowercase();
        let host = if let Some(rest) = lower.strip_prefix("//") {
            rest.split(['/', '?', '#']).next().unwrap_or("").to_string()
        } else if let Some(scheme) = lower.find(':').filter(|at| lower[..*at].chars().all(|c| c.is_ascii_alphanumeric() || c == '+')) {
            if matches!(&lower[..scheme], "data" | "about" | "blob") {
                continue;
            }
            lower[scheme + 1..].trim_start_matches('/').split(['/', '?', '#']).next().unwrap_or("").to_string()
        } else {
            continue;
        };
        let host = if host.is_empty() { "?".to_string() } else { clip(&host, 80) };
        if !hosts.contains(&host) {
            hosts.push(host);
        }
    }
    hosts
}

/// Le CSS libre remis en lignes pour l'aperçu du panneau (une déclaration
/// par ligne), sans rien changer à ce qui est appliqué.
pub fn pretty_css(css: &str) -> Vec<String> {
    let mut lines = Vec::new();
    let mut line = String::new();
    let mut depth = 0usize;
    let flush = |line: &mut String, depth: usize, lines: &mut Vec<String>| {
        let text = line.trim();
        if !text.is_empty() {
            lines.push(format!("{}{}", "  ".repeat(depth), text));
        }
        line.clear();
    };
    for c in css.chars() {
        match c {
            '{' => {
                line.truncate(line.trim_end().len());
                line.push_str(" {");
                flush(&mut line, depth, &mut lines);
                depth += 1;
            }
            '}' => {
                flush(&mut line, depth, &mut lines);
                depth = depth.saturating_sub(1);
                lines.push(format!("{}}}", "  ".repeat(depth)));
            }
            ';' => {
                line.push(';');
                flush(&mut line, depth, &mut lines);
            }
            c if c.is_whitespace() => {
                if !line.ends_with(' ') && !line.is_empty() {
                    line.push(' ');
                }
            }
            c => line.push(c),
        }
    }
    flush(&mut line, depth, &mut lines);
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_ignores_www_port_and_case() {
        assert_eq!(host_of("https://www.YouTube.com/watch?v=1").as_deref(), Some("youtube.com"));
        assert_eq!(host_of("http://localhost:9441/a").as_deref(), Some("localhost"));
        assert_eq!(host_of("https://user:pw@m.example.org./x").as_deref(), Some("m.example.org"));
        assert_eq!(host_of("https://[::1]:8080/").as_deref(), Some("[::1]"));
        assert_eq!(host_of("file:///C:/a.html"), None);
        assert_eq!(host_of("chrome-extension://abc/x.html"), None);
        assert_eq!(host_of("https://"), None);
    }

    #[test]
    fn a_domain_covers_its_subdomains_only() {
        assert!(covers("youtube.com", "youtube.com"));
        assert!(covers("youtube.com", "music.youtube.com"));
        assert!(!covers("youtube.com", "notyoutube.com"));
        assert!(!covers("music.youtube.com", "youtube.com"));
    }

    #[test]
    fn tweaks_go_to_the_entry_that_already_covers_the_host() {
        let mut tweaks = Tweaks::default();
        assert_eq!(tweaks.key_for("music.youtube.com"), "music.youtube.com");
        tweaks.edit("youtube.com", |site| site.hue = 30);
        assert_eq!(tweaks.key_for("music.youtube.com"), "youtube.com");
        tweaks.edit("music.youtube.com", |site| site.hue = 60);
        assert_eq!(tweaks.key_for("music.youtube.com"), "music.youtube.com");
        assert_eq!(tweaks.covering("music.youtube.com").len(), 2);
        assert_eq!(tweaks.covering("youtube.com").len(), 1);
    }

    #[test]
    fn an_entry_back_to_nothing_is_dropped_but_a_paused_one_stays() {
        let mut tweaks = Tweaks::default();
        tweaks.edit("a.com", |site| site.text_size = 120);
        tweaks.edit("a.com", |site| site.text_size = 100);
        assert!(tweaks.sites.is_empty());
        tweaks.edit("a.com", |site| {
            site.text_size = 120;
            site.on = false;
        });
        tweaks.edit("a.com", |site| site.text_size = 100);
        assert_eq!(tweaks.sites.len(), 1);
    }

    #[test]
    fn dark_policy_most_specific_entry_wins() {
        let mut tweaks = Tweaks::default();
        assert!(!tweaks.dark_policy().wants("https://a.com/"));
        tweaks.dark_all = true;
        tweaks.edit("a.com", |site| site.dark = Dark::Off);
        tweaks.edit("dark.a.com", |site| site.dark = Dark::On);
        let policy = tweaks.dark_policy();
        assert!(policy.wants("https://b.com/"));
        assert!(!policy.wants("https://www.a.com/x"));
        assert!(policy.wants("https://dark.a.com/x"));
        assert!(!policy.wants("file:///C:/x.html"));
        // Un site en pause ne force plus le sombre, mais garde son « jamais ».
        tweaks.dark_all = false;
        tweaks.edit("dark.a.com", |site| site.on = false);
        assert!(!tweaks.dark_policy().wants("https://dark.a.com/"));
    }

    #[test]
    fn selectors_cannot_break_out_of_their_rule() {
        assert!(valid_selector("ytd-rich-shelf-renderer[is-shorts]"));
        assert!(valid_selector("#nav > li:nth-child(3):has(a[href=\"/shorts\"])"));
        assert!(!valid_selector("a{background:url(http://x)} b"));
        assert!(!valid_selector("a;b"));
        assert!(!valid_selector("a /* x */"));
        assert!(!valid_selector("@import 'x'"));
        assert!(!valid_selector(""));
        assert!(!valid_selector(&"a".repeat(601)));
        assert!(!valid_selector("a\nb"));
    }

    #[test]
    fn page_messages_are_checked() {
        assert_eq!(
            parse_message(r#"{"t":"hide","s":" div.ad ","h":["x-app"],"label":"  Pub\n\u202e du jour  "}"#),
            Some(PageMessage::Hide(Hide {
                selector: "div.ad".into(),
                hosts: vec!["x-app".into()],
                label: "Pub du jour".into()
            }))
        );
        assert_eq!(parse_message(r#"{"t":"hide","s":"a{}"}"#), None);
        assert_eq!(parse_message(r#"{"t":"hide","s":"a","h":["b{"]}"#), None);
        assert_eq!(parse_message(r#"{"t":"hide","s":"a","h":[1]}"#), None);
        assert_eq!(parse_message(r#"{"t":"undo"}"#), Some(PageMessage::Undo));
        assert_eq!(parse_message(r#"{"t":"done"}"#), Some(PageMessage::Done));
        assert_eq!(parse_message(r#"{"t":"applied","ok":false}"#), Some(PageMessage::Applied(false)));
        assert_eq!(parse_message(r#"{"t":"css","css":"x"}"#), None);
        assert_eq!(
            parse_messages(r#"[{"t":"undo"},{"t":"nope"},3,{"t":"done"}]"#),
            vec![PageMessage::Undo, PageMessage::Done]
        );
        assert!(parse_messages(r#"{"t":"undo"}"#).is_empty());
        assert_eq!(parse_message("pas du json"), None);
        assert_eq!(parse_message(&format!(r#"{{"t":"done","x":"{}"}}"#, "a".repeat(5000))), None);
        assert_eq!(clean_label(&"é".repeat(100)).chars().count(), 61);
    }

    #[test]
    fn colour_filter_is_undone_on_images_in_reverse_order() {
        let site = Site { hue: 90, contrast: 125, brightness: 80, ..Site::default() };
        let css = generated_css(&site);
        assert!(css.contains("html{filter:hue-rotate(90deg) contrast(1.25) brightness(0.8)!important}"));
        assert!(css.contains("svg image{filter:brightness(1.25) contrast(0.8) hue-rotate(-90deg)!important}"));
        assert_eq!(generated_css(&Site::default()), "");
    }

    #[test]
    fn font_must_be_one_of_the_list() {
        let mut site = Site { font: "Georgia".into(), text_size: 130, ..Site::default() };
        let css = generated_css(&site);
        assert!(css.contains("font-family:\"Georgia\",serif!important"));
        site.font = "x\";}body{display:none".into();
        site.tidy();
        assert_eq!(site.font, "");
        assert!(!generated_css(&site).contains("font-family"));
    }

    #[test]
    fn external_addresses_are_found_even_disguised() {
        assert_eq!(external_hosts("a{background:url(https://Evil.example/x.png)}"), vec!["evil.example"]);
        assert_eq!(external_hosts("a{background:u\\72l( '//cdn.x.io/a' )}"), vec!["cdn.x.io"]);
        assert_eq!(external_hosts("a{background:U\\52 L(\"http://h.test/a\")}"), vec!["h.test"]);
        assert_eq!(external_hosts("@import 'https://fonts.test/css';"), vec!["fonts.test"]);
        assert_eq!(external_hosts("a{background:image-set(\"https://i.test/a.png\" 1x)}"), vec!["i.test"]);
        assert_eq!(external_hosts("@font-face{font-family:x;src:url(https://f.test/a.woff2)}"), vec!["f.test"]);
        assert_eq!(external_hosts("a{background:url(/* x */https://c.test/a)}"), vec!["c.test"]);
        assert!(external_hosts("a{background:url(data:image/png;base64,AAAA)}").is_empty());
        assert!(external_hosts("a{background:url(/local/a.png)} b{color:red}").is_empty());
        assert!(external_hosts("/* url(https://x.test) */ a{color:red}").is_empty());
        assert_eq!(external_hosts("a{background:url(https://a.test/1),url(https://a.test/2)}"), vec!["a.test"]);
    }

    #[test]
    fn payload_skips_paused_sites_and_cannot_close_a_script() {
        let mut tweaks = Tweaks::default();
        tweaks.edit("a.com", |site| site.css = "a::after{content:\"</script>\"}".into());
        tweaks.edit("b.com", |site| {
            site.hides.push(Hide { selector: "div.ad".into(), hosts: vec![], label: "Pub".into() });
            site.on = false;
        });
        let payload = tweaks.payload();
        assert!(payload.contains("a.com"));
        assert!(!payload.contains("b.com"));
        assert!(!payload.contains('<'));
        let script = tweaks.script();
        assert!(!script.contains("/*DATA*/null"));
        assert!(script.contains("\"a.com\""));
    }

    #[test]
    fn old_and_odd_files_are_read_without_loss() {
        // Un fichier 1.0 minimal, avec des champs manquants et un inconnu.
        let (tweaks, error) = Tweaks::parse(br#"{"version":1,"sites":{"a.com":{"hides":[{"selector":"div.ad"}],"future":1}}}"#);
        assert_eq!(error, None);
        assert!(tweaks.sites["a.com"].on);
        assert_eq!(tweaks.sites["a.com"].hides.len(), 1);
        assert!(tweaks.to_save().is_some());
        // Valeurs hors bornes, sélecteur piégé, clé invalide : nettoyés.
        let (tweaks, _) = Tweaks::parse(
            br#"{"version":1,"sites":{"a.com":{"hue":999,"contrast":1,"hides":[{"selector":"a{}"}]},"bad key/":{"hue":10}}}"#,
        );
        assert_eq!(tweaks.sites.len(), 1);
        assert_eq!((tweaks.sites["a.com"].hue, tweaks.sites["a.com"].contrast), (180, 50));
        assert!(tweaks.sites["a.com"].hides.is_empty());
        // Une version plus récente : lue, jamais réécrite.
        let (tweaks, error) = Tweaks::parse(br#"{"version":2,"sites":{"a.com":{"hue":30}}}"#);
        assert_eq!(error, Some(LoadError::Newer));
        assert_eq!(tweaks.sites["a.com"].hue, 30);
        assert!(tweaks.to_save().is_none());
        // Illisible : on repart de zéro.
        let (tweaks, error) = Tweaks::parse(b"{{{");
        assert_eq!(error, Some(LoadError::Broken));
        assert!(tweaks.sites.is_empty());
    }

    #[test]
    fn private_window_never_writes() {
        let (mut tweaks, _) = Tweaks::parse(br#"{"version":1,"sites":{"a.com":{"hue":30}}}"#);
        tweaks.frozen = true;
        tweaks.edit("a.com", |site| site.hue = 45);
        assert_eq!(tweaks.sites["a.com"].hue, 45);
        assert!(tweaks.to_save().is_none());
    }

    #[test]
    fn summary_and_preview_wording() {
        let site = Site {
            hides: vec![Hide::default(), Hide::default()],
            dark: Dark::On,
            css: "a{color:red}".into(),
            ..Site::default()
        };
        assert_eq!(site.summary(true), "2 masqués · sombre · CSS");
        assert_eq!(site.summary(false), "2 hidden · dark · CSS");
        assert_eq!(pretty_css("a{color:red;margin:0}  b { x:y }"), vec!["a {", "  color:red;", "  margin:0", "}", "b {", "  x:y", "}"]);
    }
}
