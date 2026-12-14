//! Import depuis un autre navigateur.
//!
//! - Arc : voir `import_arc.rs` ;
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

use crate::{
    import_arc,
    store::{self, Kind, SavedSpace, SavedTab},
};

pub struct Imported {
    pub spaces: Vec<SavedSpace>,
    /// Les identifiants sont provisoires : la fenêtre en donne de définitifs.
    pub tabs: Vec<SavedTab>,
    /// Adresse, titre, nombre de visites, dernière visite (secondes Unix).
    pub history: Vec<(String, String, u32, u64)>,
    pub bookmarks: Vec<ImportedMark>,
    /// Les espaces, dossiers et onglets d'Arc, rangés à part (`browser/arc_import.rs`).
    pub arc: Option<import_arc::Sidebar>,
}

/// Un favori importé ; `folder: None` = en vrac (barre, « Autres favoris »,
/// « Favoris sur mobile »). Un seul niveau : « Parent / Enfant ».
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct ImportedMark {
    pub url: String,
    pub title: String,
    pub folder: Option<String>,
    /// Icône du site, comme `SavedTab.icon` (relative au dossier des données).
    pub icon: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Arc,
    Zen,
    Firefox,
    Chrome,
    Edge,
    Brave,
    Vivaldi,
}

const SOURCES: [Source; 7] = [
    Source::Arc,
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
            Source::Arc => "Arc",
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
        matches!(self, Source::Arc | Source::Zen | Source::Firefox)
    }

    /// Le dossier du profil à lire, si ce navigateur est sur cet ordinateur.
    fn profile(self) -> Option<PathBuf> {
        match self {
            Source::Arc => import_arc::folder(),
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
    write_icon_file(&store::data_dir().join("icons"), &format!("{name}.{extension}"), &base64(encoded))
}

/// Écrit une icône dans le dossier des icônes ; rend son nom relatif.
fn write_icon_file(folder: &Path, file: &str, bytes: &[u8]) -> Option<String> {
    fs::create_dir_all(folder).ok()?;
    fs::write(folder.join(file), bytes).ok()?;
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

/// Longueur maximale du nom d'un dossier dans Vela.
const FOLDER_MAX: usize = 80;

fn clean_text(text: &str) -> String {
    text.replace(['\t', '\r', '\n'], " ")
}

/// « Parent / Enfant » : noms rognés, vides ignorés, 80 caractères au plus.
pub(crate) fn join_path(parts: &[&str]) -> Option<String> {
    let parts: Vec<&str> = parts.iter().map(|part| part.trim()).filter(|part| !part.is_empty()).collect();
    if parts.is_empty() {
        return None;
    }
    let joined = parts.join(" / ");
    // (coupe sur une frontière de caractère)
    Some(joined.chars().take(FOLDER_MAX).collect::<String>().trim_end().to_string())
}

/// Une même adresse : la première occurrence avec un dossier, sinon la première.
fn dedup(marks: Vec<ImportedMark>) -> Vec<ImportedMark> {
    let mut out: Vec<ImportedMark> = Vec::new();
    let mut seen: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    for mark in marks {
        match seen.get(&mark.url) {
            Some(&at) => {
                if out[at].folder.is_none() && mark.folder.is_some() {
                    out[at] = mark;
                }
            }
            None => {
                seen.insert(mark.url.clone(), out.len());
                out.push(mark);
            }
        }
    }
    out
}

/// Les favoris d'un fichier `Bookmarks` de Chromium : barre, autres, mobile.
fn chromium_marks(value: &serde_json::Value) -> Vec<ImportedMark> {
    fn walk(node: &serde_json::Value, path: &mut Vec<String>, out: &mut Vec<ImportedMark>) {
        if node["type"].as_str() == Some("url") {
            if let Some(url) = node["url"].as_str().filter(|url| url.starts_with("http")) {
                let parts: Vec<&str> = path.iter().map(String::as_str).collect();
                out.push(ImportedMark {
                    url: url.to_string(),
                    title: clean_text(node["name"].as_str().unwrap_or("")),
                    folder: join_path(&parts),
                    icon: None,
                });
            }
            return;
        }
        let is_folder = node["type"].as_str() == Some("folder");
        if is_folder {
            path.push(node["name"].as_str().unwrap_or("").to_string());
        }
        for child in node["children"].as_array().into_iter().flatten() {
            walk(child, path, out);
        }
        if is_folder {
            path.pop();
        }
    }
    let mut out = Vec::new();
    for root in ["bookmark_bar", "other", "synced"] {
        let node = &value["roots"][root];
        // (le nom de la racine ne compte pas dans le chemin)
        for child in node["children"].as_array().into_iter().flatten() {
            walk(child, &mut Vec::new(), &mut out);
        }
    }
    dedup(out)
}

/// Les favoris de `moz_bookmarks` (Firefox, Zen), dossiers compris.
fn firefox_marks(database: &rusqlite::Connection) -> Result<Vec<ImportedMark>, String> {
    struct Node {
        kind: i64,
        parent: i64,
        title: String,
        guid: String,
        position: i64,
        url: Option<String>,
    }
    let mut statement = database
        .prepare(
            "select b.id, b.type, b.parent, b.title, b.guid, b.position, p.url \
             from moz_bookmarks b left join moz_places p on p.id = b.fk",
        )
        .map_err(|error| error.to_string())?;
    let rows = statement
        .query_map([], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                Node {
                    kind: row.get(1)?,
                    parent: row.get::<_, Option<i64>>(2)?.unwrap_or(0),
                    title: row.get::<_, Option<String>>(3)?.unwrap_or_default(),
                    guid: row.get::<_, Option<String>>(4)?.unwrap_or_default(),
                    position: row.get::<_, Option<i64>>(5)?.unwrap_or(0),
                    url: row.get(6)?,
                },
            ))
        })
        .map_err(|error| error.to_string())?;
    let nodes: std::collections::HashMap<i64, Node> = rows.flatten().collect();

    // (rang de la racine, positions de haut en bas, favori)
    let mut found: Vec<(usize, Vec<i64>, ImportedMark)> = Vec::new();
    for node in nodes.values() {
        let Some(url) = node.url.as_ref().filter(|url| node.kind == 1 && url.starts_with("http")) else {
            continue;
        };
        let mut names = Vec::new();
        let mut positions = vec![node.position];
        let (mut rank, mut tagged) = (4, false);
        let mut seen = std::collections::HashSet::new();
        let mut current = node.parent;
        // (le garde-fou `seen` coupe les cycles de parents)
        while seen.insert(current) {
            let Some(parent) = nodes.get(&current) else { break };
            if let Some(known) = ["toolbar_____", "menu________", "unfiled_____", "mobile______"]
                .iter()
                .position(|guid| *guid == parent.guid)
            {
                rank = known;
                break;
            }
            if parent.guid == "tags________" {
                tagged = true;
                break;
            }
            if parent.kind == 2 {
                names.push(parent.title.as_str());
            }
            positions.push(parent.position);
            current = parent.parent;
        }
        if tagged {
            continue;
        }
        names.reverse();
        positions.reverse();
        found.push((
            rank,
            positions,
            ImportedMark { url: url.clone(), title: clean_text(&node.title), folder: join_path(&names), icon: None },
        ));
    }
    found.sort_by(|a, b| (a.0, &a.1).cmp(&(b.0, &b.1)));
    Ok(dedup(found.into_iter().map(|(_, _, mark)| mark).collect()))
}

/// Taille maximale d'une icône gardée.
const ICON_MAX_BYTES: usize = 200 * 1024;

/// Requêtes d'une base d'icônes : (adresse de page, id, largeur) pour tout
/// choisir en une lecture, puis l'image d'un id.
struct IconQueries {
    candidates: &'static str,
    blob: &'static str,
}

const CHROMIUM_ICONS: IconQueries = IconQueries {
    candidates: "select m.page_url, b.id, b.width from icon_mapping m \
                 join favicon_bitmaps b on b.icon_id = m.icon_id",
    blob: "select image_data from favicon_bitmaps where id = ?1",
};

const GECKO_ICONS: IconQueries = IconQueries {
    candidates: "select p.page_url, i.id, i.width from moz_pages_w_icons p \
                 join moz_icons_to_pages t on t.page_id = p.id join moz_icons i on i.id = t.icon_id",
    blob: "select data from moz_icons where id = ?1",
};

/// L'hôte d'une adresse, en minuscules.
fn host_of(url: &str) -> Option<String> {
    let rest = url.split_once("://")?.1;
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let host = rest[..end].rsplit('@').next()?.to_lowercase();
    (!host.is_empty()).then_some(host)
}

/// Écrit une icône sous un nom tiré de son contenu (même image, même fichier).
/// Seuls les formats que le décodeur d'icônes de Vela lit sont gardés.
fn write_icon(bytes: &[u8], folder: &Path) -> Option<String> {
    use sha2::{Digest, Sha256};
    if bytes.is_empty() || bytes.len() > ICON_MAX_BYTES {
        return None;
    }
    let extension = if bytes.starts_with(b"\x89PNG") {
        "png"
    } else if bytes.starts_with(&[0, 0, 1, 0]) {
        "ico"
    } else if bytes.starts_with(&[0xFF, 0xD8]) {
        "jpg"
    } else if bytes.starts_with(b"BM") {
        "bmp"
    } else {
        return None;
    };
    let hash: String = Sha256::digest(bytes).iter().take(16).map(|byte| format!("{byte:02x}")).collect();
    let file = format!("fav-{hash}.{extension}");
    if folder.join(&file).exists() {
        return Some(format!("icons/{file}"));
    }
    write_icon_file(folder, &file, bytes)
}

/// Meilleur bitmap : le plus grand jusqu'à 64 px, sinon le plus petit au-dessus.
fn icon_rank(width: i64) -> (bool, i64) {
    if width <= 64 { (false, -width) } else { (true, width) }
}

fn keep_best<K: std::hash::Hash + Eq>(map: &mut std::collections::HashMap<K, ((bool, i64), i64)>, key: K, rank: (bool, i64), id: i64) {
    let entry = map.entry(key).or_insert((rank, id));
    if rank < entry.0 {
        *entry = (rank, id);
    }
}

/// Pose l'icône de chaque favori : adresse exacte, sinon une page du même
/// hôte. Une seule lecture groupée de la base, puis une lecture par image.
fn load_icons(
    database: &rusqlite::Connection,
    queries: &IconQueries,
    marks: &mut [ImportedMark],
    icons_dir: &Path,
) -> Result<(), String> {
    use std::collections::{HashMap, HashSet};
    let wanted: HashSet<&str> = marks.iter().map(|mark| mark.url.as_str()).collect();
    let hosts: HashSet<String> = marks.iter().filter_map(|mark| host_of(&mark.url)).collect();
    if wanted.is_empty() {
        return Ok(());
    }
    let (mut exact, mut by_host) = (HashMap::new(), HashMap::new());
    let mut statement = database.prepare(queries.candidates).map_err(|error| error.to_string())?;
    let rows = statement
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?, row.get::<_, Option<i64>>(2)?.unwrap_or(0)))
        })
        .map_err(|error| error.to_string())?;
    for (page, id, width) in rows.flatten() {
        // (65535 : le SVG de Firefox, que Vela ne décode pas)
        if !(0..65535).contains(&width) {
            continue;
        }
        let rank = icon_rank(width);
        let host = host_of(&page).filter(|host| hosts.contains(host));
        if let Some(host) = host {
            keep_best(&mut by_host, host, rank, id);
        }
        if wanted.contains(page.as_str()) {
            keep_best(&mut exact, page, rank, id);
        }
    }
    let mut blob = database.prepare(queries.blob).map_err(|error| error.to_string())?;
    let mut written: HashMap<i64, Option<String>> = HashMap::new();
    for mark in marks.iter_mut() {
        let id = exact
            .get(&mark.url)
            .or_else(|| host_of(&mark.url).and_then(|host| by_host.get(&host)))
            .map(|entry| entry.1);
        let Some(id) = id else { continue };
        mark.icon = written
            .entry(id)
            .or_insert_with(|| {
                let bytes = blob.query_row([id], |row| row.get::<_, Vec<u8>>(0)).ok()?;
                write_icon(&bytes, icons_dir)
            })
            .clone();
    }
    Ok(())
}

/// Copie la base d'icônes (le navigateur peut être ouvert) et la lit. Base
/// absente, verrouillée ou cassée : pas d'icône, jamais d'échec de l'import.
fn add_icons(marks: &mut [ImportedMark], file: &Path, work: &Path, queries: &IconQueries, icons_dir: &Path) {
    let Some(name) = file.file_name().map(|name| name.to_os_string()) else { return };
    for suffix in ["", "-wal"] {
        let (mut from, mut to) = (file.as_os_str().to_owned(), name.clone());
        from.push(suffix);
        to.push(suffix);
        if fs::copy(&from, work.join(&to)).is_err() && suffix.is_empty() {
            return;
        }
    }
    if let Ok(database) = rusqlite::Connection::open(work.join(&name)) {
        let _ = load_icons(&database, queries, marks, icons_dir);
    }
}

type Places = (Vec<(String, String, u32, u64)>, Vec<ImportedMark>);

/// Les icônes des sites, prises dans un profil de la famille Chromium.
pub(crate) fn add_chromium_icons(marks: &mut [ImportedMark], profile: &Path, work: &Path) {
    add_icons(marks, &profile.join("Favicons"), work, &CHROMIUM_ICONS, &store::data_dir().join("icons"));
}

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
    let mut bookmarks = firefox_marks(&database)?;
    add_icons(&mut bookmarks, &profile.join("favicons.sqlite"), work, &GECKO_ICONS, &store::data_dir().join("icons"));
    Ok((history, bookmarks))
}

/// L'historique et les favoris d'un navigateur de la famille Chromium.
pub(crate) fn chromium(profile: &Path, work: &Path) -> Result<Places, String> {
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
            bookmarks = chromium_marks(&value);
            add_icons(&mut bookmarks, &profile.join("Favicons"), work, &CHROMIUM_ICONS, &store::data_dir().join("icons"));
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
        Source::Arc => import_arc::run(&profile, &work),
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
                arc: None,
            })
        }
        _ => {
            let (history, bookmarks) = chromium(&profile, &work)?;
            Ok(Imported {
                spaces: Vec::new(),
                tabs: Vec::new(),
                history,
                bookmarks,
                arc: None,
            })
        }
    })();
    let _ = fs::remove_dir_all(&work);
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn mark(url: &str, folder: Option<&str>) -> ImportedMark {
        ImportedMark { url: url.into(), title: String::new(), folder: folder.map(String::from), icon: None }
    }

    #[test]
    fn chromium_nests_flattens_and_orders() {
        let value = json!({"roots": {
            "synced": {"name": "Mobile", "type": "folder", "children": [
                {"type": "url", "url": "https://m.example/", "name": "M"}]},
            "other": {"name": "Autres", "type": "folder", "children": [
                {"type": "url", "url": "https://o.example/", "name": "O"}]},
            "bookmark_bar": {"name": "Barre", "type": "folder", "children": [
                {"type": "url", "url": "https://loose.example/", "name": "L\nx"},
                {"type": "folder", "name": " Parent ", "children": [
                    {"type": "folder", "name": "Enfant", "children": [
                        {"type": "url", "url": "https://deep.example/", "name": "D"}]},
                    {"type": "folder", "name": "  ", "children": [
                        {"type": "url", "url": "https://blank.example/", "name": "B"}]},
                    {"type": "url", "url": "ftp://no.example/", "name": "F"}]}]}
        }});
        let marks = chromium_marks(&value);
        let got: Vec<(&str, Option<&str>)> = marks.iter().map(|m| (m.url.as_str(), m.folder.as_deref())).collect();
        assert_eq!(
            got,
            vec![
                ("https://loose.example/", None),
                ("https://deep.example/", Some("Parent / Enfant")),
                ("https://blank.example/", Some("Parent")),
                ("https://o.example/", None),
                ("https://m.example/", None),
            ]
        );
        assert_eq!(marks[0].title, "L x");
    }

    #[test]
    fn chromium_duplicate_loose_then_folder_keeps_folder() {
        let value = json!({"roots": {"bookmark_bar": {"type": "folder", "children": [
            {"type": "url", "url": "https://a.example/", "name": "A"},
            {"type": "folder", "name": "Dossier", "children": [
                {"type": "url", "url": "https://a.example/", "name": "A2"},
                {"type": "url", "url": "https://a.example/", "name": "A3"}]}]}}});
        let marks = chromium_marks(&value);
        assert_eq!(marks.len(), 1);
        assert_eq!(marks[0].folder.as_deref(), Some("Dossier"));
        assert_eq!(marks[0].title, "A2");
    }

    #[test]
    fn dedup_keeps_first_folder_or_first() {
        let out = dedup(vec![mark("u", Some("A")), mark("u", Some("B")), mark("v", None), mark("v", None)]);
        assert_eq!(out, vec![mark("u", Some("A")), mark("v", None)]);
    }

    #[test]
    fn folder_path_is_bounded_on_char_boundary() {
        let long = "é".repeat(100);
        let path = join_path(&[&long]).unwrap();
        assert_eq!(path.chars().count(), FOLDER_MAX);
        assert_eq!(join_path(&["", "  "]), None);
    }

    fn firefox_db(rows: &[(i64, i64, i64, Option<i64>, &str, &str, i64)], places: &[(i64, &str)]) -> rusqlite::Connection {
        let db = rusqlite::Connection::open_in_memory().unwrap();
        db.execute_batch(
            "create table moz_places (id integer primary key, url text);
             create table moz_bookmarks (id integer primary key, type integer, parent integer,
                 fk integer, title text, guid text, position integer);",
        )
        .unwrap();
        for (id, url) in places {
            db.execute("insert into moz_places (id, url) values (?1, ?2)", (id, url)).unwrap();
        }
        for (id, kind, parent, fk, title, guid, position) in rows {
            db.execute(
                "insert into moz_bookmarks (id, type, parent, fk, title, guid, position) values (?1,?2,?3,?4,?5,?6,?7)",
                (id, kind, parent, fk, title, guid, position),
            )
            .unwrap();
        }
        db
    }

    #[test]
    fn firefox_folders_tags_and_order() {
        let db = firefox_db(
            &[
                (1, 2, 0, None, "", "root________", 0),
                (2, 2, 1, None, "menu", "menu________", 0),
                (3, 2, 1, None, "toolbar", "toolbar_____", 1),
                (4, 2, 1, None, "tags", "tags________", 2),
                (5, 2, 1, None, "other", "unfiled_____", 3),
                (6, 2, 1, None, "mobile", "mobile______", 4),
                (10, 2, 2, None, "Parent", "g10", 0),
                (11, 2, 10, None, "Enfant", "g11", 0),
                (12, 1, 11, Some(1), "Deep", "b12", 0),
                (13, 1, 2, Some(2), "Menu loose", "b13", 1),
                (14, 1, 3, Some(3), "Bar", "b14", 0),
                (15, 1, 5, Some(4), "Other", "b15", 0),
                (16, 1, 6, Some(5), "Mobile", "b16", 0),
                (17, 2, 4, None, "etiquette", "g17", 0),
                (18, 1, 17, Some(2), "Tagged", "b18", 0),
                (19, 1, 17, Some(6), "Only tag", "b19", 1),
                (20, 1, 3, Some(7), "Not http", "b20", 1),
            ],
            &[
                (1, "https://deep.example/"),
                (2, "https://menu.example/"),
                (3, "https://bar.example/"),
                (4, "https://other.example/"),
                (5, "https://mobile.example/"),
                (6, "https://tagonly.example/"),
                (7, "file:///x"),
            ],
        );
        let marks = firefox_marks(&db).unwrap();
        let got: Vec<(&str, Option<&str>)> = marks.iter().map(|m| (m.url.as_str(), m.folder.as_deref())).collect();
        assert_eq!(
            got,
            vec![
                ("https://bar.example/", None),
                ("https://deep.example/", Some("Parent / Enfant")),
                ("https://menu.example/", None),
                ("https://other.example/", None),
                ("https://mobile.example/", None),
            ]
        );
    }

    #[test]
    fn firefox_parent_cycle_terminates() {
        let db = firefox_db(
            &[
                (10, 2, 11, None, "A", "g10", 0),
                (11, 2, 10, None, "B", "g11", 0),
                (12, 1, 10, Some(1), "Loop", "b12", 0),
            ],
            &[(1, "https://loop.example/")],
        );
        let marks = firefox_marks(&db).unwrap();
        assert_eq!(marks.len(), 1);
        assert_eq!(marks[0].url, "https://loop.example/");
    }

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("vela-import-test-{}-{tag}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn png(tail: &[u8]) -> Vec<u8> {
        [b"\x89PNG\r\n\x1a\n".as_slice(), tail].concat()
    }

    fn chromium_icons_db() -> rusqlite::Connection {
        let db = rusqlite::Connection::open_in_memory().unwrap();
        db.execute_batch(
            "create table icon_mapping (id integer primary key, page_url text, icon_id integer);
             create table favicon_bitmaps (id integer primary key, icon_id integer, image_data blob, width integer);",
        )
        .unwrap();
        let pages = [(1, "https://a.example/page", 1), (2, "https://b.example/x", 2), (3, "https://c.example/", 3)];
        for (id, url, icon) in pages {
            db.execute("insert into icon_mapping values (?1, ?2, ?3)", (id, url, icon)).unwrap();
        }
        // icône 1 : 16, 32 et 128 px ; icônes 2 et 3 : même image
        let bitmaps = [(1, 1, png(b"16"), 16), (2, 1, png(b"32"), 32), (3, 1, png(b"128"), 128), (4, 2, png(b"same"), 32), (5, 3, png(b"same"), 32)];
        for (id, icon, data, width) in bitmaps {
            db.execute("insert into favicon_bitmaps values (?1, ?2, ?3, ?4)", (id, icon, data, width)).unwrap();
        }
        db
    }

    fn marks_of(urls: &[&str]) -> Vec<ImportedMark> {
        urls.iter().map(|url| mark(url, None)).collect()
    }

    #[test]
    fn icons_exact_host_fallback_and_shared_file() {
        let dir = temp_dir("icons");
        let mut marks = marks_of(&["https://a.example/page", "https://a.example/other", "https://b.example/x", "https://c.example/", "https://z.example/"]);
        load_icons(&chromium_icons_db(), &CHROMIUM_ICONS, &mut marks, &dir.join("icons")).unwrap();
        // la meilleure taille <= 64 px : 32 px
        let first = marks[0].icon.clone().unwrap();
        assert_eq!(fs::read(dir.join(&first)).unwrap(), png(b"32"));
        // repli sur une page du même hôte
        assert_eq!(marks[1].icon, marks[0].icon);
        // même image : un seul fichier
        assert!(marks[2].icon.is_some());
        assert_eq!(marks[2].icon, marks[3].icon);
        assert_eq!(fs::read_dir(dir.join("icons")).unwrap().count(), 2);
        // hôte inconnu
        assert_eq!(marks[4].icon, None);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn icons_only_above_64_picks_smallest_and_skips_big_or_svg() {
        let dir = temp_dir("icons-big");
        let db = rusqlite::Connection::open_in_memory().unwrap();
        db.execute_batch(
            "create table moz_pages_w_icons (id integer primary key, page_url text);
             create table moz_icons_to_pages (page_id integer, icon_id integer);
             create table moz_icons (id integer primary key, icon_url text, width integer, data blob);",
        )
        .unwrap();
        db.execute("insert into moz_pages_w_icons values (1, 'https://a.example/'), (2, 'https://big.example/'), (3, 'https://svg.example/')", []).unwrap();
        db.execute("insert into moz_icons_to_pages values (1, 1), (1, 2), (2, 3), (3, 4)", []).unwrap();
        let huge = png(&vec![0u8; ICON_MAX_BYTES]);
        for (id, width, data) in [(1, 128, png(b"128")), (2, 256, png(b"256")), (3, 32, huge), (4, 65535, b"<svg/>".to_vec())] {
            db.execute("insert into moz_icons values (?1, '', ?2, ?3)", (id, width, data)).unwrap();
        }
        let mut marks = marks_of(&["https://a.example/", "https://big.example/", "https://svg.example/"]);
        load_icons(&db, &GECKO_ICONS, &mut marks, &dir.join("icons")).unwrap();
        assert_eq!(fs::read(dir.join(marks[0].icon.as_ref().unwrap())).unwrap(), png(b"128"));
        assert_eq!(marks[1].icon, None);
        assert_eq!(marks[2].icon, None);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn icons_missing_or_broken_database_gives_none() {
        let dir = temp_dir("icons-missing");
        let mut marks = marks_of(&["https://a.example/"]);
        add_icons(&mut marks, &dir.join("absent").join("Favicons"), &dir, &CHROMIUM_ICONS, &dir.join("icons"));
        assert_eq!(marks[0].icon, None);
        fs::write(dir.join("Favicons"), b"not a database at all").unwrap();
        let work = temp_dir("icons-work");
        add_icons(&mut marks, &dir.join("Favicons"), &work, &CHROMIUM_ICONS, &dir.join("icons"));
        assert_eq!(marks[0].icon, None);
        let _ = fs::remove_dir_all(&dir);
        let _ = fs::remove_dir_all(&work);
    }

    #[test]
    fn icons_read_from_a_real_file_copy() {
        let dir = temp_dir("icons-file");
        let profile = dir.join("profile");
        fs::create_dir_all(&profile).unwrap();
        let file = profile.join("Favicons");
        {
            let db = rusqlite::Connection::open(&file).unwrap();
            db.execute_batch(
                "create table icon_mapping (id integer primary key, page_url text, icon_id integer);
                 create table favicon_bitmaps (id integer primary key, icon_id integer, image_data blob, width integer);",
            )
            .unwrap();
            db.execute("insert into icon_mapping values (1, 'https://a.example/', 1)", []).unwrap();
            db.execute("insert into favicon_bitmaps values (1, 1, ?1, 16)", [png(b"x")]).unwrap();
        }
        let work = dir.join("work");
        fs::create_dir_all(&work).unwrap();
        let mut marks = marks_of(&["https://a.example/"]);
        add_icons(&mut marks, &file, &work, &CHROMIUM_ICONS, &dir.join("icons"));
        assert!(marks[0].icon.is_some());
        let _ = fs::remove_dir_all(&dir);
    }
}
