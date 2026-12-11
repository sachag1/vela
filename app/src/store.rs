//! Ce que Vela garde sur le disque : la session (espaces et onglets),
//! l'historique et les favoris. Tout est dans `%LOCALAPPDATA%\Vela`
//! (`VELA_DATA_DIR` pour un autre dossier, par exemple pendant les essais).

use std::{
    collections::HashMap,
    fs,
    io::Write,
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize};

pub fn data_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("VELA_DATA_DIR") {
        return PathBuf::from(dir);
    }
    std::env::var_os("LOCALAPPDATA")
        .map_or_else(std::env::temp_dir, PathBuf::from)
        .join("Vela")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// Toujours là, dans tous les espaces, en tuile.
    Essential,
    Pinned,
    Normal,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SavedTab {
    pub id: u64,
    #[serde(default)]
    pub space: String,
    pub kind: Kind,
    pub title: String,
    pub url: String,
    /// Où un onglet épinglé revient quand on le ferme.
    #[serde(default)]
    pub home: String,
    #[serde(default)]
    pub icon: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SavedSpace {
    pub id: String,
    pub name: String,
    /// Le glyphe de l'espace dans la barre latérale (vide : celui de son rang).
    #[serde(default)]
    pub icon: String,
    /// Ses onglets épinglés repliés sous son nom, dans la barre latérale.
    #[serde(default)]
    pub folded: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Session {
    #[serde(default)]
    pub spaces: Vec<SavedSpace>,
    #[serde(default)]
    pub current_space: usize,
    #[serde(default)]
    pub tabs: Vec<SavedTab>,
    #[serde(default)]
    pub active: Option<u64>,
    #[serde(default)]
    pub next_id: u64,
    #[serde(default)]
    pub sidebar_docked: bool,
}

impl Session {
    pub fn load() -> Self {
        let mut session: Session = fs::read(data_dir().join("session.json"))
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        if session.spaces.is_empty() {
            session.spaces.push(SavedSpace {
                id: "vela".into(),
                name: "Vela".into(),
                icon: String::new(),
                folded: false,
            });
        }
        session.current_space = session.current_space.min(session.spaces.len() - 1);
        let highest = session.tabs.iter().map(|tab| tab.id).max().unwrap_or(0);
        session.next_id = session.next_id.max(highest + 1);
        session
    }

    pub fn save(&self) {
        let dir = data_dir();
        let _ = fs::create_dir_all(&dir);
        if let Ok(json) = serde_json::to_vec_pretty(self) {
            // Écrit à côté puis renommé : jamais de session à moitié écrite.
            let temporary = dir.join("session.json.tmp");
            if fs::write(&temporary, json).is_ok() {
                let _ = fs::rename(&temporary, dir.join("session.json"));
            }
        }
    }
}

#[cfg(test)]
mod space_tests {
    use super::*;

    #[test]
    fn an_old_session_without_icons_still_loads() {
        let old = r#"{"spaces":[{"id":"vela","name":"Vela"}],"tabs":[]}"#;
        let session: Session = serde_json::from_str(old).unwrap();
        assert_eq!(session.spaces[0].icon, "");
    }
}

pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}

#[derive(Clone, Debug)]
pub struct Visit {
    pub url: String,
    pub title: String,
    pub visits: u32,
    pub last: u64,
    pub bookmark: bool,
    /// Adresse et titre en minuscules, pour chercher.
    haystack: String,
}

impl Visit {
    fn new(url: String, title: String, visits: u32, last: u64, bookmark: bool) -> Self {
        let haystack = format!("{} {}", url.to_lowercase(), title.to_lowercase());
        Self {
            url,
            title,
            visits,
            last,
            bookmark,
            haystack,
        }
    }

    /// Fréquence et fraîcheur : chaque visite compte, et son poids est divisé
    /// par deux tous les 14 jours (le classement d'Orbit).
    fn score(&self, now: u64) -> f32 {
        let age_days = now.saturating_sub(self.last) as f32 / 86_400.0;
        let fresh = 0.5f32.powf(age_days / 14.0);
        (1.0 + self.visits as f32).ln() * (0.15 + fresh) + if self.bookmark { 1.5 } else { 0.0 }
    }
}

/// L'historique et les favoris, en mémoire.
#[derive(Default)]
pub struct History {
    visits: Vec<Visit>,
    by_url: HashMap<String, usize>,
    dirty: bool,
}

impl History {
    /// Lit `history.tsv` et `bookmarks.tsv`. Appelé hors du fil de l'interface.
    pub fn load() -> Self {
        let mut history = History::default();
        let dir = data_dir();
        if let Ok(text) = fs::read_to_string(dir.join("history.tsv")) {
            for line in text.lines() {
                let mut fields = line.splitn(4, '\t');
                let (Some(last), Some(visits), Some(url)) =
                    (fields.next(), fields.next(), fields.next())
                else {
                    continue;
                };
                let title = fields.next().unwrap_or("").to_string();
                history.insert(Visit::new(
                    url.to_string(),
                    title,
                    visits.parse().unwrap_or(1),
                    last.parse().unwrap_or(0),
                    false,
                ));
            }
        }
        if let Ok(text) = fs::read_to_string(dir.join("bookmarks.tsv")) {
            for line in text.lines() {
                let mut fields = line.splitn(2, '\t');
                let Some(url) = fields.next() else { continue };
                let title = fields.next().unwrap_or("").to_string();
                match history.by_url.get(url) {
                    Some(&index) => history.visits[index].bookmark = true,
                    None => history.insert(Visit::new(url.to_string(), title, 1, 0, true)),
                }
            }
        }
        history.dirty = false;
        history
    }

    fn insert(&mut self, visit: Visit) {
        match self.by_url.get(&visit.url) {
            Some(&index) => {
                let known = &mut self.visits[index];
                known.visits += visit.visits;
                known.last = known.last.max(visit.last);
            }
            None => {
                self.by_url.insert(visit.url.clone(), self.visits.len());
                self.visits.push(visit);
            }
        }
    }

    /// Ajoute ce qui vient d'un autre navigateur.
    pub fn import(&mut self, history: Vec<(String, String, u32, u64)>, bookmarks: Vec<(String, String)>) {
        for (url, title, visits, last) in history {
            if !self.by_url.contains_key(&url) {
                self.insert(Visit::new(url, title, visits, last, false));
            }
        }
        for (url, title) in bookmarks {
            match self.by_url.get(&url) {
                Some(&index) => self.visits[index].bookmark = true,
                // (une date : sans elle, un favori ne serait pas gardé sur le disque)
                None => self.insert(Visit::new(url, title, 1, now(), true)),
            }
        }
        self.dirty = true;
    }

    /// Oublie tout l'historique, sur le disque aussi.
    pub fn clear(&mut self) {
        self.visits.clear();
        self.by_url.clear();
        let dir = data_dir();
        let _ = fs::remove_file(dir.join("history.tsv"));
        let _ = fs::remove_file(dir.join("bookmarks.tsv"));
        self.dirty = false;
    }

    /// Note une visite (ou seulement le titre d'une page déjà notée).
    pub fn record(&mut self, url: &str, title: &str, counts: bool) {
        if !url.starts_with("http") {
            return;
        }
        self.dirty = true;
        match self.by_url.get(url) {
            Some(&index) => {
                let known = &mut self.visits[index];
                if counts {
                    known.visits += 1;
                }
                known.last = now();
                if !title.is_empty() && title != known.title {
                    known.title = title.to_string();
                    known.haystack = format!("{} {}", url.to_lowercase(), title.to_lowercase());
                }
            }
            None => self.insert(Visit::new(url.to_string(), title.to_string(), 1, now(), false)),
        }
    }

    /// Les pages dont l'adresse ou le titre contient tous les mots, les
    /// meilleures d'abord.
    pub fn search(&self, query: &str, limit: usize) -> Vec<&Visit> {
        let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
        if words.is_empty() {
            return Vec::new();
        }
        let now = now();
        let mut found: Vec<(f32, &Visit)> = self
            .visits
            .iter()
            .filter(|visit| words.iter().all(|word| visit.haystack.contains(word.as_str())))
            .map(|visit| (visit.score(now), visit))
            .collect();
        found.sort_by(|a, b| b.0.total_cmp(&a.0));
        found.into_iter().take(limit).map(|(_, visit)| visit).collect()
    }

    /// La meilleure adresse qui commence par ce qui est tapé, pour la
    /// complétion (« you » propose « youtube.com »).
    pub fn completion(&self, typed: &str) -> Option<String> {
        let typed = typed.to_lowercase();
        if typed.len() < 2 || typed.contains(' ') {
            return None;
        }
        let now = now();
        self.visits
            .iter()
            .filter_map(|visit| {
                let host = host_of(&visit.url);
                let host = host.strip_prefix("www.").unwrap_or(host);
                host.starts_with(&typed)
                    .then(|| (visit.score(now), host.to_string()))
            })
            .max_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, host)| host)
    }

    pub fn save_if_dirty(&mut self) {
        if !self.dirty {
            return;
        }
        self.dirty = false;
        let dir = data_dir();
        let _ = fs::create_dir_all(&dir);
        let temporary = dir.join("history.tsv.tmp");
        let Ok(mut file) = fs::File::create(&temporary) else {
            return;
        };
        for visit in self.visits.iter().filter(|visit| visit.last > 0) {
            let _ = writeln!(
                file,
                "{}\t{}\t{}\t{}",
                visit.last,
                visit.visits,
                visit.url,
                visit.title.replace(['\t', '\n', '\r'], " ")
            );
        }
        drop(file);
        let _ = fs::rename(&temporary, dir.join("history.tsv"));
    }
}

/// L'hôte d'une adresse : « https://www.exemple.fr/a » -> « www.exemple.fr ».
pub fn host_of(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    // (la barre oblique inversée finit l'hôte elle aussi : le moteur la lit
    // comme une barre oblique, et `https://faux.example\@banque.example`
    // mène bien à faux.example)
    let end = rest.find(['/', '?', '#', '\\']).unwrap_or(rest.len());
    let host = &rest[..end];
    host.rsplit_once('@').map_or(host, |(_, host)| host)
}

/// L'hôte tel qu'on l'affiche : sans « www. ».
pub fn display_host(url: &str) -> &str {
    let host = host_of(url);
    host.strip_prefix("www.").unwrap_or(host)
}

/// Les genres d'adresse qu'on peut taper dans la barre ou recevoir d'un autre
/// programme. (`edge` et `chrome` : les pages internes du moteur)
const NAVIGABLE: &[&str] = &["http", "https", "file", "view-source", "edge", "chrome", "chrome-extension"];

fn is_scheme(text: &str) -> bool {
    text.starts_with(|c: char| c.is_ascii_alphabetic())
        && text.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
}

/// Cette adresse vient-elle du web (ou d'un fichier, si `files`) ? Pour tout
/// ce qui n'est pas tapé par la personne : une page qui ouvre un onglet, un
/// autre programme, un onglet reçu d'un autre appareil.
pub fn is_web_address(url: &str, files: bool) -> bool {
    let lower = url.trim_start().to_ascii_lowercase();
    lower.starts_with("https://") || lower.starts_with("http://") || (files && lower.starts_with("file:///"))
}

/// Ce qui est tapé est-il une adresse (et non une recherche) ? Les règles
/// d'Orbit : un schéma, ou un hôte sans espace (pointé, ou local).
pub fn as_address(typed: &str) -> Option<String> {
    let typed = typed.trim();
    if typed.is_empty() || typed.contains(char::is_whitespace) {
        return None;
    }
    // Une adresse complète n'est suivie que si son genre est connu : tout
    // autre (`javascript://…`, un programme extérieur comme `ms-msdt://…`)
    // part en recherche ou est lu comme un hôte.
    if let Some((scheme, _)) = typed.split_once(':') {
        let scheme = scheme.to_ascii_lowercase();
        if scheme == "about" || (typed.contains("://") && NAVIGABLE.contains(&scheme.as_str())) {
            return Some(typed.to_string());
        }
        if is_scheme(&scheme) && typed[scheme.len()..].starts_with("://") {
            return None;
        }
    }
    let host = typed.split(['/', '?', '#']).next().unwrap_or(typed);
    let name = host.split(':').next().unwrap_or(host);
    if name == "localhost" || name == "127.0.0.1" || host.starts_with("[::1]") {
        return Some(format!("http://{typed}"));
    }
    let last = name.rsplit('.').next().unwrap_or("");
    (name.contains('.') && !last.is_empty() && !name.starts_with('.'))
        .then(|| format!("https://{typed}"))
}

pub fn encode(text: &str) -> String {
    let mut out = String::new();
    for byte in text.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char)
            }
            b' ' => out.push('+'),
            other => out.push_str(&format!("%{other:02X}")),
        }
    }
    out
}

/// L'adresse sans ses paramètres de pistage (la liste d'Orbit).
pub fn without_trackers(url: &str) -> String {
    const EXACT: &[&str] = &[
        "fbclid", "gclid", "dclid", "gbraid", "wbraid", "msclkid", "yclid", "twclid", "igshid",
        "mc_cid", "mc_eid", "_hsenc", "_hsmi", "mkt_tok", "oly_anon_id", "oly_enc_id", "vero_id",
        "__s", "ref_src",
    ];
    let (before_fragment, fragment) = match url.split_once('#') {
        Some((before, fragment)) => (before, Some(fragment)),
        None => (url, None),
    };
    let Some((base, query)) = before_fragment.split_once('?') else {
        return url.to_string();
    };
    let host = host_of(base);
    let media = host.contains("youtube.") || host.contains("youtu.be") || host.contains("spotify.");
    let kept: Vec<&str> = query
        .split('&')
        .filter(|pair| {
            let name = pair.split('=').next().unwrap_or("");
            !(name.starts_with("utm_") || EXACT.contains(&name) || (media && name == "si"))
        })
        .collect();
    let mut clean = base.to_string();
    if !kept.is_empty() {
        clean.push('?');
        clean.push_str(&kept.join("&"));
    }
    if let Some(fragment) = fragment {
        clean.push('#');
        clean.push_str(fragment);
    }
    clean
}

/// Un calcul tapé dans la barre : « 12*(3+4) » -> 84. Il faut un opérateur et
/// un résultat fini (les règles d'Orbit).
pub fn calculate(input: &str) -> Option<String> {
    let text: String = input
        .trim()
        .replace(['x', '×'], "*")
        .replace('÷', "/")
        .replace(',', ".");
    if text.len() > 200 || !text.contains(['+', '-', '*', '/', '%', '^']) {
        return None;
    }
    let tokens: Vec<char> = text.chars().filter(|c| !c.is_whitespace()).collect();
    let mut parser = Parser { tokens: &tokens, at: 0 };
    let value = parser.sum()?;
    if parser.at != tokens.len() || !value.is_finite() {
        return None;
    }
    let rounded = format!("{value:.10}");
    let rounded = rounded.trim_end_matches('0').trim_end_matches('.');
    Some(if rounded.is_empty() || rounded == "-" { "0".into() } else { rounded.to_string() })
}

struct Parser<'a> {
    tokens: &'a [char],
    at: usize,
}

impl Parser<'_> {
    fn peek(&self) -> Option<char> {
        self.tokens.get(self.at).copied()
    }

    fn sum(&mut self) -> Option<f64> {
        let mut value = self.product()?;
        while let Some(operator @ ('+' | '-')) = self.peek() {
            self.at += 1;
            let right = self.product()?;
            value = if operator == '+' { value + right } else { value - right };
        }
        Some(value)
    }

    fn product(&mut self) -> Option<f64> {
        let mut value = self.power()?;
        while let Some(operator @ ('*' | '/' | '%')) = self.peek() {
            self.at += 1;
            let right = self.power()?;
            value = match operator {
                '*' => value * right,
                '/' => value / right,
                _ => value % right,
            };
        }
        Some(value)
    }

    fn power(&mut self) -> Option<f64> {
        let base = self.unary()?;
        if self.peek() == Some('^') {
            self.at += 1;
            return Some(base.powf(self.power()?));
        }
        Some(base)
    }

    fn unary(&mut self) -> Option<f64> {
        match self.peek()? {
            '-' => {
                self.at += 1;
                Some(-self.unary()?)
            }
            '(' => {
                self.at += 1;
                let value = self.sum()?;
                (self.peek() == Some(')')).then(|| self.at += 1)?;
                Some(value)
            }
            _ => {
                let start = self.at;
                while self.peek().is_some_and(|c| c.is_ascii_digit() || c == '.') {
                    self.at += 1;
                }
                self.tokens[start..self.at].iter().collect::<String>().parse().ok()
            }
        }
    }
}

#[cfg(test)]
mod address_tests {
    use super::*;

    #[test]
    fn typed_addresses() {
        assert_eq!(as_address("example.com").as_deref(), Some("https://example.com"));
        assert_eq!(as_address("localhost:3000/x").as_deref(), Some("http://localhost:3000/x"));
        assert_eq!(as_address("https://example.com/a").as_deref(), Some("https://example.com/a"));
        assert_eq!(as_address("HTTPS://example.com").as_deref(), Some("HTTPS://example.com"));
        assert_eq!(as_address("file:///C:/a.html").as_deref(), Some("file:///C:/a.html"));
        assert_eq!(as_address("about:blank").as_deref(), Some("about:blank"));
        assert_eq!(as_address("view-source:https://example.com").as_deref(), Some("view-source:https://example.com"));
        assert_eq!(as_address("edge://gpu").as_deref(), Some("edge://gpu"));
        // Un port, puis une adresse en paramètre : un hôte, pas un genre d'adresse.
        assert_eq!(as_address("example.com:8080/?u=http://a.example").as_deref(), Some("https://example.com:8080/?u=http://a.example"));
        assert_eq!(as_address("deux mots"), None);
    }

    #[test]
    fn unknown_schemes_are_never_navigated() {
        for typed in [
            "javascript://example.com/%0aalert(1)",
            "JavaScript://x/%0aalert(1)",
            "javascript:alert(1)",
            "vbscript://x",
            "ms-msdt://x",
            "search-ms://query=x",
            "data:text/html,<script>alert(1)</script>",
        ] {
            assert_eq!(as_address(typed), None, "{typed}");
        }
    }

    #[test]
    fn web_addresses() {
        assert!(is_web_address("https://example.com", false));
        assert!(is_web_address(" HTTP://example.com", false));
        assert!(!is_web_address("file:///C:/a.html", false));
        assert!(is_web_address("file:///C:/a.html", true));
        assert!(!is_web_address("file://serveur/partage/a.html", true));
        for refused in ["javascript:alert(1)", "edge://settings", "chrome-extension://a/b.html", "about:blank", "data:text/html,x", ""] {
            assert!(!is_web_address(refused, true), "{refused}");
        }
    }

    #[test]
    fn shown_host_is_the_real_one() {
        assert_eq!(host_of("https://example.com/a"), "example.com");
        assert_eq!(host_of("https://user:pass@example.com:8080/a"), "example.com:8080");
        assert_eq!(host_of("https://banque.example@faux.example/"), "faux.example");
        assert_eq!(host_of("https://faux.example\\@banque.example/"), "faux.example");
        assert_eq!(display_host("https://www.example.com?x=@autre.example"), "example.com");
    }
}
