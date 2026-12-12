//! Ce que Vela garde sur le disque : la session (espaces et onglets),
//! l'historique et les favoris. Tout est dans `%LOCALAPPDATA%\Vela`
//! (`VELA_DATA_DIR` pour un autre dossier, par exemple pendant les essais).

use std::{
    collections::{HashMap, HashSet},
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
    /// Son identité d'un ordinateur à l'autre (16 hexadécimaux), vide tant qu'elle
    /// n'a pas été tirée.
    #[serde(default)]
    pub uid: String,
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
    /// Les pages changées ici et pas encore envoyées au compte.
    pending: HashSet<String>,
    /// Combien en contenait le fichier `history-pending.txt` la dernière fois.
    pending_saved: usize,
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
        // Les pages pas encore envoyées au compte quand l'application s'est fermée.
        if let Ok(text) = fs::read_to_string(dir.join("history-pending.txt")) {
            for url in text.lines() {
                if history.by_url.contains_key(url) {
                    history.pending.insert(url.to_string());
                }
            }
        }
        history.pending_saved = history.pending.len();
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

    /// Une page de l'historique du compte : on garde le plus grand nombre de
    /// visites et la visite la plus récente ; un titre vide ne remplace pas
    /// celui d'ici. Rend vrai si cette page est nouvelle ici.
    pub fn merge_remote(&mut self, url: &str, title: &str, visits: u32, last: u64) -> bool {
        // (une adresse qui donne un accès n'entre pas ici, même venue du compte)
        if !crate::sync::model::shareable(url) || url.len() > 2000 {
            return false;
        }
        match self.by_url.get(url) {
            Some(&index) => {
                let known = &mut self.visits[index];
                // Ce qu'on a de plus que le compte lui sera renvoyé.
                if known.visits > visits || known.last > last {
                    self.pending.insert(url.to_string());
                }
                let title_changed = !title.is_empty() && (known.title.is_empty() || last >= known.last) && title != known.title;
                if title_changed {
                    known.title = title.to_string();
                    known.haystack = format!("{} {}", url.to_lowercase(), title.to_lowercase());
                }
                let changed = known.visits < visits || known.last < last;
                known.visits = known.visits.max(visits);
                known.last = known.last.max(last);
                self.dirty |= changed || title_changed;
                false
            }
            None => {
                self.insert(Visit::new(url.to_string(), title.to_string(), visits.max(1), last, false));
                self.dirty = true;
                true
            }
        }
    }

    /// Ce qui a changé ici depuis le dernier envoi, par lots : (adresse,
    /// titre, visites, dernière visite).
    pub fn take_pending(&mut self, max: usize) -> Vec<(String, String, u32, u64)> {
        let urls: Vec<String> = self.pending.iter().take(max).cloned().collect();
        let mut rows = Vec::new();
        for url in urls {
            self.pending.remove(&url);
            if let Some(&index) = self.by_url.get(&url) {
                let visit = &self.visits[index];
                if visit.last > 0 && crate::sync::model::shareable(&visit.url) {
                    rows.push((visit.url.clone(), visit.title.clone(), visit.visits, visit.last));
                }
            }
        }
        rows
    }

    /// Un lot qui n'est pas parti : à renvoyer.
    pub fn requeue(&mut self, rows: &[(String, String, u32, u64)]) {
        self.pending.extend(rows.iter().map(|row| row.0.clone()));
    }

    pub fn has_pending(&self) -> bool {
        !self.pending.is_empty()
    }

    /// Les `max` pages les plus récentes (première synchronisation).
    pub fn recent(&self, max: usize) -> Vec<(String, String, u32, u64)> {
        let mut rows: Vec<&Visit> = self.visits.iter().filter(|visit| visit.last > 0 && visit.url.len() <= 2000 && crate::sync::model::shareable(&visit.url)).collect();
        rows.sort_by_key(|visit| std::cmp::Reverse(visit.last));
        rows.into_iter().take(max).map(|visit| (visit.url.clone(), visit.title.clone(), visit.visits, visit.last)).collect()
    }

    /// L'historique a été effacé sur un autre ordinateur à cette date : les
    /// pages d'avant disparaissent d'ici aussi (les favoris restent).
    pub fn clear_before(&mut self, cleared: u64) {
        let before = self.visits.len();
        self.visits.retain(|visit| visit.bookmark || visit.last >= cleared);
        // (un favori d'avant reste, mais n'est plus une page visitée)
        for visit in self.visits.iter_mut().filter(|visit| visit.last < cleared) {
            visit.visits = 1;
            visit.last = 0;
        }
        if self.visits.len() != before {
            self.by_url = self.visits.iter().enumerate().map(|(index, visit)| (visit.url.clone(), index)).collect();
            self.pending.retain(|url| self.by_url.contains_key(url));
            self.dirty = true;
        }
    }

    /// Les favoris : (adresse, titre).
    /// Les favoris, les plus récemment visités d'abord.
    pub fn bookmarks_recent(&self) -> Vec<(String, String)> {
        let mut found: Vec<&Visit> = self.visits.iter().filter(|visit| visit.bookmark).collect();
        found.sort_by_key(|visit| std::cmp::Reverse(visit.last));
        found.into_iter().map(|visit| (visit.url.clone(), visit.title.clone())).collect()
    }

    pub fn bookmarks(&self) -> Vec<(String, String)> {
        self.visits.iter().filter(|visit| visit.bookmark).map(|visit| (visit.url.clone(), visit.title.clone())).collect()
    }

    /// Met ou retire un favori (la page est créée, sans visite, si besoin).
    pub fn set_bookmark(&mut self, url: &str, title: &str, on: bool) {
        match self.by_url.get(url) {
            Some(&index) => self.visits[index].bookmark = on,
            None if on => self.insert(Visit::new(url.to_string(), title.to_string(), 1, 0, true)),
            None => {}
        }
        self.dirty = true;
    }

    /// Oublie tout l'historique, sur le disque aussi (sauf les favoris).
    pub fn clear(&mut self) {
        // (les favoris restent : ils ne sont pas de l'historique)
        self.visits.retain(|visit| visit.bookmark);
        for visit in &mut self.visits {
            visit.visits = 1;
            visit.last = 0;
        }
        self.by_url = self.visits.iter().enumerate().map(|(index, visit)| (visit.url.clone(), index)).collect();
        self.pending.clear();
        let _ = fs::remove_file(data_dir().join("history.tsv"));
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
                self.pending.insert(url.to_string());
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
            None => {
                self.pending.insert(url.to_string());
                self.insert(Visit::new(url.to_string(), title.to_string(), 1, now(), false));
            }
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
        if self.pending.len() != self.pending_saved {
            // Ce qui reste à envoyer survit à la fermeture : renvoyé au prochain démarrage.
            self.pending_saved = self.pending.len();
            let dir = data_dir();
            if self.pending.is_empty() {
                let _ = fs::remove_file(dir.join("history-pending.txt"));
            } else {
                let _ = fs::create_dir_all(&dir);
                let text: String = self.pending.iter().filter(|url| !url.contains(['\n', '\r'])).map(|url| format!("{url}\n")).collect();
                let temporary = dir.join("history-pending.txt.tmp");
                if fs::write(&temporary, text).is_ok() {
                    let _ = fs::rename(&temporary, dir.join("history-pending.txt"));
                }
            }
        }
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
        // Les favoris, relus au démarrage (ceux reçus d'un autre ordinateur
        // n'ont pas de visite à garder).
        let marks: Vec<&Visit> = self.visits.iter().filter(|visit| visit.bookmark).collect();
        if marks.is_empty() {
            let _ = fs::remove_file(dir.join("bookmarks.tsv"));
        } else {
            let text: String = marks.iter().map(|visit| format!("{}\t{}\n", visit.url, visit.title.replace(['\t', '\n', '\r'], " "))).collect();
            // (écrit à côté, puis renommé : un arrêt en plein milieu ne laisse
            // jamais un fichier tronqué)
            let temporary = dir.join("bookmarks.tsv.tmp");
            if fs::write(&temporary, text).is_ok() {
                let _ = fs::rename(&temporary, dir.join("bookmarks.tsv"));
            }
        }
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

#[cfg(test)]
mod history_sync_tests {
    use super::*;

    #[test]
    fn remote_rows_merge_by_greatest_and_keep_a_local_title() {
        let mut history = History::default();
        history.merge_remote("https://a.example/", "Mine", 3, 100);
        history.take_pending(10);
        // Le compte a moins de visites et une date plus ancienne, sans titre : rien ne baisse.
        history.merge_remote("https://a.example/", "", 1, 50);
        let rows = history.recent(10);
        assert_eq!(rows, vec![("https://a.example/".to_string(), "Mine".to_string(), 3, 100)]);
        // Ce qu'on a de plus que le compte lui est renvoyé.
        assert_eq!(history.take_pending(10).len(), 1);
        // Plus de visites ailleurs : on prend le plus grand.
        history.merge_remote("https://a.example/", "", 7, 200);
        assert_eq!(history.recent(10)[0].2, 7);
        assert_eq!(history.recent(10)[0].3, 200);
    }

    #[test]
    fn visits_not_yet_sent_survive_a_restart() {
        let dir = std::env::temp_dir().join(format!("vela-pending-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        // (la variable ne sert qu'à ce test : les autres tests n'écrivent pas sur le disque)
        unsafe { std::env::set_var("VELA_DATA_DIR", &dir) };
        let mut history = History::default();
        history.record("https://a.example/", "A", true);
        history.record("https://b.example/", "B", true);
        history.save_if_dirty();
        let mut again = History::load();
        let mut sent: Vec<String> = again.take_pending(10).into_iter().map(|row| row.0).collect();
        sent.sort();
        assert_eq!(sent, vec!["https://a.example/".to_string(), "https://b.example/".to_string()]);
        // Une fois envoyé, plus rien n'est à refaire au démarrage suivant.
        again.save_if_dirty();
        assert!(!History::load().has_pending());
        unsafe { std::env::remove_var("VELA_DATA_DIR") };
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn addresses_that_give_access_never_leave_and_never_come_in() {
        let secrets = [
            "https://a.example/cb?token=SECRETVALUE",
            "https://a.example/reset?reset=SECRETVALUE",
            "https://user:SECRETVALUE@a.example/",
            "https://a.example/#access_token=SECRETVALUE",
        ];
        let mut history = History::default();
        for url in secrets {
            history.record(url, "Secret", true);
        }
        history.record("https://fine.example/", "Fine", true);
        let sent: Vec<String> = history.take_pending(100).into_iter().map(|row| row.0).collect();
        assert_eq!(sent, vec!["https://fine.example/".to_string()], "outgoing batches");
        let first: Vec<String> = history.recent(100).into_iter().map(|row| row.0).collect();
        assert_eq!(first, vec!["https://fine.example/".to_string()], "first upload");
        for url in secrets {
            assert!(!history.merge_remote(url, "Secret", 1, 10), "{url}");
        }
        assert_eq!(history.recent(100).len(), 1, "nothing came in from the account");
    }

    #[test]
    fn clearing_before_a_date_keeps_bookmarks_and_newer_pages() {
        let mut history = History::default();
        history.merge_remote("https://old.example/", "Old", 1, 10);
        history.merge_remote("https://new.example/", "New", 1, 500);
        history.set_bookmark("https://old.example/", "Old", true);
        history.clear_before(100);
        let urls: Vec<String> = history.recent(10).into_iter().map(|row| row.0).collect();
        assert_eq!(urls, vec!["https://new.example/".to_string()]);
        assert_eq!(history.bookmarks().len(), 1, "the bookmark stays");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_account_row_we_already_have_does_not_make_the_history_dirty() {
        let mut history = History::default();
        assert!(history.merge_remote("https://a.example/", "A", 3, 1_000));
        history.dirty = false;
        // (relue après un recul du curseur : rien de neuf)
        assert!(!history.merge_remote("https://a.example/", "A", 3, 1_000));
        assert!(!history.merge_remote("https://a.example/", "A", 2, 900));
        assert!(!history.dirty, "nothing changed, nothing to write");
        assert!(!history.merge_remote("https://a.example/", "A", 4, 1_000));
        assert!(history.dirty, "a real change is written");
    }
}
