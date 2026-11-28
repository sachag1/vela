//! Import depuis Zen : espaces, « Essentials », onglets épinglés et ouverts
//! (avec leurs icônes), historique et favoris.
//!
//! Rien n'est modifié dans Zen, qui peut rester ouvert : ses fichiers sont
//! copiés avant d'être lus. Les mots de passe ne sont pas lus (WebView2
//! n'offre aucun moyen d'en importer).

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

fn zen_root() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("APPDATA")?).join("zen"))
}

/// Le dossier du profil par défaut de Zen, lu dans `profiles.ini`.
fn profile() -> Option<PathBuf> {
    let root = zen_root()?;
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
    folder.join("zen-sessions.jsonlz4").exists().then_some(folder)
}

pub fn available() -> bool {
    profile().is_some()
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

fn session(profile: &Path, work: &Path) -> Result<(Vec<SavedSpace>, Vec<SavedTab>), String> {
    let copy = work.join("zen-sessions.jsonlz4");
    fs::copy(profile.join("zen-sessions.jsonlz4"), &copy).map_err(|error| error.to_string())?;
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
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    let first_space = spaces.first().map(|space| space.id.clone()).unwrap_or_default();

    let mut tabs = Vec::new();
    for (number, tab) in value["tabs"].as_array().into_iter().flatten().enumerate() {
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
            icon: save_icon(image, &format!("zen-{number}")),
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

/// Lit le profil par défaut de Zen. Bloquant : à appeler hors du fil de
/// l'interface.
pub fn run() -> Result<Imported, String> {
    let profile = profile().ok_or("Zen est introuvable sur cet ordinateur")?;
    let work = std::env::temp_dir().join(format!("vela-import-{}", std::process::id()));
    let _ = fs::remove_dir_all(&work);
    fs::create_dir_all(&work).map_err(|error| error.to_string())?;
    let result = (|| {
        let (spaces, tabs) = session(&profile, &work)?;
        // L'historique manquant n'empêche pas de reprendre les onglets.
        let (history, bookmarks) = places(&profile, &work).unwrap_or_default();
        Ok(Imported {
            spaces,
            tabs,
            history,
            bookmarks,
        })
    })();
    let _ = fs::remove_dir_all(&work);
    result
}
