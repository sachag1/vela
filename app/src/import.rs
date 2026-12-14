//! Import depuis un autre navigateur.
//!
//! - Zen : espaces, « Essentials », onglets épinglés et ouverts (avec leurs
//!   icônes), historique et favoris ;
//! - Firefox : onglets ouverts et épinglés, historique et favoris ;
//! - Chrome, Edge, Brave, Vivaldi : historique et favoris.
//!
//! Rien n'est modifié dans le navigateur d'origine, qui peut rester ouvert :
//! ses fichiers sont copiés avant d'être lus. Les mots de passe ne sont
//! jamais lus (WebView2 n'offre de toute façon aucun moyen d'en importer).

use std::{
    fs,
    path::{Path, PathBuf},
};

use crate::store::{self, Kind, SavedSpace, SavedTab};

pub struct Imported {
    pub spaces: Vec<SavedSpace>,
    /// Les identifiants sont provisoires : la fenêtre en donne de définitifs.
    pub tabs: Vec<SavedTab>,
    /// Adresse, titre, nombre de visites, dernière visite (secondes Unix).
    pub history: Vec<(String, String, u32, u64)>,
    pub bookmarks: Vec<(String, String)>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Zen,
    Firefox,
    Chrome,
    Edge,
    Brave,
    Vivaldi,
}

const SOURCES: [Source; 6] = [
    Source::Zen,
    Source::Firefox,
    Source::Chrome,
    Source::Edge,
    Source::Brave,
    Source::Vivaldi,
];

fn roaming(path: &str) -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("APPDATA")?).join(path))
}

fn local(path: &str) -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join(path))
}

impl Source {
    pub fn name(self) -> &'static str {
        match self {
            Source::Zen => "Zen",
            Source::Firefox => "Firefox",
            Source::Chrome => "Chrome",
            Source::Edge => "Edge",
            Source::Brave => "Brave",
            Source::Vivaldi => "Vivaldi",
        }
    }

    /// Reprend-on aussi les onglets, ou seulement l'historique et les favoris ?
    pub fn has_tabs(self) -> bool {
        matches!(self, Source::Zen | Source::Firefox)
    }

    /// Le dossier du profil à lire, si ce navigateur est sur cet ordinateur.
    fn profile(self) -> Option<PathBuf> {
        match self {
            Source::Zen => gecko_profile(roaming("zen")?),
            Source::Firefox => gecko_profile(roaming(r"Mozilla\Firefox")?),
            Source::Chrome => chromium_profile(local(r"Google\Chrome\User Data")?),
            Source::Edge => chromium_profile(local(r"Microsoft\Edge\User Data")?),
            Source::Brave => chromium_profile(local(r"BraveSoftware\Brave-Browser\User Data")?),
            Source::Vivaldi => chromium_profile(local(r"Vivaldi\User Data")?),
        }
    }
}

/// Les navigateurs trouvés sur cet ordinateur.
pub fn detected() -> Vec<Source> {
    SOURCES.into_iter().filter(|source| source.profile().is_some()).collect()
}

/// Le profil par défaut d'un navigateur de la famille Firefox, lu dans son
/// `profiles.ini`.
fn gecko_profile(root: PathBuf) -> Option<PathBuf> {
    let ini = fs::read_to_string(root.join("profiles.ini")).ok()?;
    let mut section = String::new();
    let (mut installed, mut default, mut path) = (None, None, None::<String>);
    let mut is_default = false;
    for line in ini.lines().chain(std::iter::once("[fin]")) {
        let line = line.trim();
        if line.starts_with('[') {
            if section.starts_with("Profile") && is_default {
                default = path.take();
            }
            section = line.trim_matches(['[', ']']).to_string();
            path = None;
            is_default = false;
        } else if let Some((key, value)) = line.split_once('=') {
            match (section.starts_with("Install"), key) {
                (true, "Default") => installed = Some(value.to_string()),
                (false, "Path") => path = Some(value.to_string()),
                (false, "Default") => is_default = value == "1",
                _ => {}
            }
        }
    }
    let relative = installed.or(default)?;
    let folder = root.join(relative.replace('/', "\\"));
    folder.join("places.sqlite").exists().then_some(folder)
}

/// Le profil d'un navigateur de la famille Chromium : « Default », sinon le
/// premier « Profile N ».
fn chromium_profile(root: PathBuf) -> Option<PathBuf> {
    let default = root.join("Default");
    if default.join("History").exists() {
        return Some(default);
    }
    fs::read_dir(&root).ok()?.flatten().map(|entry| entry.path()).find(|path| {
        path.file_name().is_some_and(|name| name.to_string_lossy().starts_with("Profile "))
            && path.join("History").exists()
    })
}

/// Un bloc LZ4 (le format des fichiers `.jsonlz4` de Firefox, après leur
/// en-tête de douze octets).
fn lz4_block(data: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(data.len() * 4);
    let mut at = 0;
    while at < data.len() {
        let token = data[at];
        at += 1;
        let mut length = (token >> 4) as usize;
        if length == 15 {
            loop {
                let extra = *data.get(at)?;
                at += 1;
                length += extra as usize;
                if extra != 255 {
                    break;
                }
            }
        }
        out.extend_from_slice(data.get(at..at + length)?);
        at += length;
        if at >= data.len() {
            break;
        }
        let offset = u16::from_le_bytes([*data.get(at)?, *data.get(at + 1)?]) as usize;
        at += 2;
        let mut length = (token & 15) as usize;
        if length == 15 {
            loop {
                let extra = *data.get(at)?;
                at += 1;
                length += extra as usize;
                if extra != 255 {
                    break;
                }
            }
        }
        length += 4;
        let start = out.len().checked_sub(offset)?;
        for index in 0..length {
            out.push(*out.get(start + index)?);
        }
    }
    Some(out)
}

fn base64(text: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len() * 3 / 4);
    let (mut buffer, mut bits) = (0u32, 0u32);
    for byte in text.bytes() {
        let value = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            _ => continue,
        };
        buffer = (buffer << 6) | value as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buffer >> bits) as u8);
        }
    }
    out
}

/// « (5) YouTube » -> « YouTube » : le compteur n'est pas le nom.
fn without_badge(title: &str) -> &str {
    let Some(rest) = title.strip_prefix('(') else {
        return title;
    };
    match rest.split_once(')') {
        Some((count, name)) if count.trim_end_matches('+').chars().all(|c| c.is_ascii_digit()) => {
            name.trim_start()
        }
        _ => title,
    }
}

/// Écrit l'icône d'un onglet (une adresse `data:`) dans le dossier des
/// icônes. Les SVG sont laissés : Vela montre une initiale à la place.
fn save_icon(data_url: &str, name: &str) -> Option<String> {
    let rest = data_url.strip_prefix("data:image/")?;
    let (kind, encoded) = rest.split_once(";base64,")?;
    let extension = match kind {
        "png" => "png",
        "jpeg" => "jpg",
        "x-icon" | "vnd.microsoft.icon" => "ico",
        _ => return None,
    };
    let folder = store::data_dir().join("icons");
    fs::create_dir_all(&folder).ok()?;
    let file = format!("{name}.{extension}");
    fs::write(folder.join(&file), base64(encoded)).ok()?;
    Some(format!("icons/{file}"))
}

fn session(file: &Path, work: &Path) -> Result<(Vec<SavedSpace>, Vec<SavedTab>), String> {
    let copy = work.join("session.jsonlz4");
    fs::copy(file, &copy).map_err(|error| error.to_string())?;
    let raw = fs::read(&copy).map_err(|error| error.to_string())?;
    if raw.len() < 12 || &raw[..8] != b"mozLz40\0" {
        return Err("fichier de session inattendu".into());
    }
    let json = lz4_block(&raw[12..]).ok_or("fichier de session illisible")?;
    let value: serde_json::Value = serde_json::from_slice(&json).map_err(|error| error.to_string())?;

    let spaces: Vec<SavedSpace> = value["spaces"]
        .as_array()
        .map(|spaces| {
            spaces
                .iter()
                .filter_map(|space| {
                    Some(SavedSpace {
                        id: space["uuid"].as_str()?.to_string(),
                        name: space["name"].as_str().unwrap_or("Zen").to_string(),
                        icon: String::new(),
                        color: String::new(),
                        folded: false,
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    let first_space = spaces.first().map(|space| space.id.clone()).unwrap_or_default();

    let mut tabs = Vec::new();
    // Zen range ses onglets à la racine, Firefox dans chacune de ses fenêtres.
    let mut listed: Vec<&serde_json::Value> = value["tabs"].as_array().into_iter().flatten().collect();
    for window in value["windows"].as_array().into_iter().flatten() {
        listed.extend(window["tabs"].as_array().into_iter().flatten());
    }
    for (number, tab) in listed.into_iter().enumerate() {
        let entries = tab["entries"].as_array().cloned().unwrap_or_default();
        if tab["zenIsEmpty"].as_bool() == Some(true) || entries.is_empty() {
            continue;
        }
        let index = (tab["index"].as_u64().unwrap_or(1).max(1) as usize).min(entries.len()) - 1;
        let entry = &entries[index];
        let kind = if tab["zenEssential"].as_bool() == Some(true) {
            Kind::Essential
        } else if tab["pinned"].as_bool() == Some(true) {
            Kind::Pinned
        } else {
            Kind::Normal
        };
        // Un onglet épinglé rouvre là où il a été épinglé.
        let pinned_at = tab["_zenPinnedInitialState"]["entry"]["url"].as_str();
        let url = entry["url"].as_str().unwrap_or("");
        let home = match (kind, pinned_at) {
            (Kind::Normal, _) | (_, None) => url,
            (_, Some(pinned_at)) => pinned_at,
        };
        if !home.starts_with("http://") && !home.starts_with("https://") {
            continue;
        }
        let title = without_badge(entry["title"].as_str().unwrap_or("").trim());
        let image = tab["image"]
            .as_str()
            .or(tab["_zenPinnedInitialState"]["image"].as_str())
            .unwrap_or("");
        let space = tab["zenWorkspace"]
            .as_str()
            .filter(|id| spaces.iter().any(|space| space.id == *id))
            .unwrap_or(&first_space);
        tabs.push(SavedTab {
            id: number as u64,
            space: space.to_string(),
            kind,
            title: if title.is_empty() { home.to_string() } else { title.to_string() },
            url: home.to_string(),
            home: home.to_string(),
            icon: save_icon(image, &format!("import-{number}")),
            uid: String::new(),
            name: String::new(),
            folder: String::new(),
        });
    }
    Ok((spaces, tabs))
}

type Places = (Vec<(String, String, u32, u64)>, Vec<(String, String)>);

fn places(profile: &Path, work: &Path) -> Result<Places, String> {
    for name in ["places.sqlite", "places.sqlite-wal"] {
        if profile.join(name).exists() {
            fs::copy(profile.join(name), work.join(name)).map_err(|error| error.to_string())?;
        }
    }
    let database = rusqlite::Connection::open(work.join("places.sqlite")).map_err(|error| error.to_string())?;
    let clean = |text: Option<String>| text.unwrap_or_default().replace(['\t', '\r', '\n'], " ");

    let mut history = Vec::new();
    {
        let mut statement = database
            .prepare(
                "select url, title, visit_count, last_visit_date from moz_places \
                 where visit_count > 0 and hidden = 0 and url like 'http%' \
                 order by last_visit_date desc limit 25000",
            )
            .map_err(|error| error.to_string())?;
        let rows = statement
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, Option<String>>(1)?,
                    row.get::<_, i64>(2)?,
                    row.get::<_, Option<i64>>(3)?,
                ))
            })
            .map_err(|error| error.to_string())?;
        for (url, title, visits, last) in rows.flatten() {
            // (Zen compte en microsecondes)
            history.push((url, clean(title), visits.max(1) as u32, (last.unwrap_or(0) / 1_000_000).max(0) as u64));
        }
    }
    let mut bookmarks = Vec::new();
    {
        let mut statement = database
            .prepare(
                "select p.url, b.title from moz_bookmarks b join moz_places p on p.id = b.fk \
                 where b.type = 1 and p.url like 'http%'",
            )
            .map_err(|error| error.to_string())?;
        let rows = statement
            .query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?)))
            .map_err(|error| error.to_string())?;
        for (url, title) in rows.flatten() {
            bookmarks.push((url, clean(title)));
        }
    }
    Ok((history, bookmarks))
}

/// L'historique et les favoris d'un navigateur de la famille Chromium.
fn chromium(profile: &Path, work: &Path) -> Result<Places, String> {
    fs::copy(profile.join("History"), work.join("History")).map_err(|error| error.to_string())?;
    let database = rusqlite::Connection::open(work.join("History")).map_err(|error| error.to_string())?;
    let mut history = Vec::new();
    {
        let mut statement = database
            .prepare(
                "select url, title, visit_count, last_visit_time from urls \
                 where hidden = 0 and url like 'http%' order by last_visit_time desc limit 25000",
            )
            .map_err(|error| error.to_string())?;
        let rows = statement
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, Option<String>>(1)?,
                    row.get::<_, i64>(2)?,
                    row.get::<_, i64>(3)?,
                ))
            })
            .map_err(|error| error.to_string())?;
        for (url, title, visits, last) in rows.flatten() {
            // (Chromium compte en microsecondes depuis 1601)
            let seconds = (last / 1_000_000 - 11_644_473_600).max(0) as u64;
            let title = title.unwrap_or_default().replace(['\t', '\r', '\n'], " ");
            history.push((url, title, visits.max(1) as u32, seconds));
        }
    }

    let mut bookmarks = Vec::new();
    if let Ok(text) = fs::read_to_string(profile.join("Bookmarks")) {
        if let Ok(value) = serde_json::from_str::<serde_json::Value>(&text) {
            fn walk(node: &serde_json::Value, out: &mut Vec<(String, String)>) {
                if node["type"].as_str() == Some("url") {
                    if let Some(url) = node["url"].as_str().filter(|url| url.starts_with("http")) {
                        let name = node["name"].as_str().unwrap_or("").replace(['\t', '\r', '\n'], " ");
                        out.push((url.to_string(), name));
                    }
                }
                for child in node["children"].as_array().into_iter().flatten() {
                    walk(child, out);
                }
            }
            for root in value["roots"].as_object().into_iter().flat_map(|roots| roots.values()) {
                walk(root, &mut bookmarks);
            }
        }
    }
    Ok((history, bookmarks))
}

/// Lit le profil par défaut de ce navigateur. Bloquant : à appeler hors du
/// fil de l'interface.
pub fn run(source: Source) -> Result<Imported, String> {
    let profile = source.profile().ok_or("navigateur introuvable sur cet ordinateur")?;
    let work = std::env::temp_dir().join(format!("vela-import-{}", std::process::id()));
    let _ = fs::remove_dir_all(&work);
    fs::create_dir_all(&work).map_err(|error| error.to_string())?;
    let result = (|| match source {
        Source::Zen | Source::Firefox => {
            // Zen a son propre fichier de session ; Firefox garde la sienne
            // dans une sauvegarde tant qu'il est ouvert.
            let candidates = [
                profile.join("zen-sessions.jsonlz4"),
                profile.join("sessionstore-backups").join("recovery.jsonlz4"),
                profile.join("sessionstore.jsonlz4"),
            ];
            let (spaces, tabs) = candidates
                .iter()
                .find(|file| file.exists())
                .and_then(|file| session(file, &work).ok())
                .unwrap_or_default();
            // L'historique manquant n'empêche pas de reprendre les onglets.
            let (history, bookmarks) = places(&profile, &work).unwrap_or_default();
            Ok(Imported {
                spaces,
                tabs,
                history,
                bookmarks,
            })
        }
        _ => {
            let (history, bookmarks) = chromium(&profile, &work)?;
            Ok(Imported {
                spaces: Vec::new(),
                tabs: Vec::new(),
                history,
                bookmarks,
            })
        }
    })();
    let _ = fs::remove_dir_all(&work);
    result
}
