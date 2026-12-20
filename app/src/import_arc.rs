//! Reprise de ce qu'Arc garde : espaces, favoris du haut, onglets épinglés
//! (dossiers compris) et onglets ordinaires.
//!
//! Deux fichiers se lisent :
//! - `StorableSidebar.json`, la barre latérale telle qu'Arc l'écrit, la même
//!   sous Windows et sur Mac ;
//! - `Arc Data Export.md`, ce que donne « Export Spaces and tabs » dans Arc.
//!
//! Aucun des deux n'a de description officielle. La forme suivie ici est celle
//! que lisent plusieurs projets publics (Zen, Helium, Magnetite, arc-export,
//! blanc). Tout champ peut donc manquer ou avoir changé de place : ce qui ne se
//! comprend pas est compté comme laissé de côté, jamais une erreur.

use std::{
    collections::{HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
    time::Duration,
};

use serde_json::Value;

use crate::{
    dev::t,
    import::{self, Imported, ImportedMark},
    settings::SPACE_COLORS,
    store::{is_web_address, Kind, SavedFolder, SavedSpace, SavedTab},
    sync::folders::place_key,
};

const SIDEBAR: &str = "StorableSidebar.json";
/// Au-delà, ce n'est pas une barre latérale.
const MAX_BYTES: u64 = 256 * 1024 * 1024;
/// Dossiers l'un dans l'autre : une garde, personne n'en a autant.
const MAX_DEPTH: usize = 32;
const NAME_MAX: usize = 100;

/// Ce qu'un fichier d'Arc contient, dans l'ordre d'Arc. Les onglets des
/// dossiers portent l'identifiant de leur dossier.
#[derive(Debug, Default)]
pub struct Sidebar {
    pub spaces: Vec<SavedSpace>,
    pub folders: Vec<SavedFolder>,
    pub tabs: Vec<SavedTab>,
    /// Ce que Vela ne sait pas reprendre : notes, easels, pages internes d'Arc.
    pub skipped: usize,
}

// ---------- où est Arc ----------

/// Le dossier d'Arc sur cet ordinateur. C'est une application du Store : son
/// `%LOCALAPPDATA%` est à part, sous `Packages`.
pub fn folder() -> Option<PathBuf> {
    folder_in(&PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("Packages"))
}

fn folder_in(packages: &Path) -> Option<PathBuf> {
    fs::read_dir(packages)
        .ok()?
        .flatten()
        .filter(|entry| entry.file_name().to_string_lossy().starts_with("TheBrowserCompany.Arc_"))
        .map(|entry| entry.path().join("LocalCache").join("Local").join("Arc"))
        .filter_map(|folder| {
            let written = fs::metadata(folder.join(SIDEBAR)).and_then(|file| file.modified()).ok();
            (written.is_some() || !profiles(&folder).is_empty()).then_some((written, folder))
        })
        .max_by_key(|(written, _)| *written)
        .map(|(_, folder)| folder)
}

/// Les profils d'Arc, des profils Chromium ordinaires : « Default » d'abord.
fn profiles(folder: &Path) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = fs::read_dir(folder.join("User Data"))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            name == "Default" || name.starts_with("Profile ")
        })
        .map(|entry| entry.path())
        .filter(|path| path.join("History").exists())
        .collect();
    found.sort();
    found
}

// ---------- lire ----------

/// Tout ce qu'Arc garde sur cet ordinateur. Un profil illisible n'empêche pas
/// de reprendre les onglets, ni l'inverse.
pub fn run(folder: &Path, work: &Path) -> Result<Imported, String> {
    let profiles = profiles(folder);
    let sidebar = read(&folder.join(SIDEBAR));
    let (mut history, mut bookmarks) = (Vec::new(), Vec::new());
    for (index, profile) in profiles.iter().enumerate() {
        let own = work.join(format!("profil-{index}"));
        if fs::create_dir_all(&own).is_err() {
            continue;
        }
        if let Ok((visits, marks)) = import::chromium(profile, &own) {
            history.extend(visits);
            bookmarks.extend(marks);
        }
    }
    let mut sidebar = match sidebar {
        Ok(sidebar) => sidebar,
        Err(error) if history.is_empty() && bookmarks.is_empty() => return Err(error),
        Err(_) => Sidebar::default(),
    };
    for (index, profile) in profiles.iter().enumerate() {
        let own = work.join(format!("icones-{index}"));
        if fs::create_dir_all(&own).is_ok() {
            add_tab_icons(&mut sidebar.tabs, profile, &own);
        }
    }
    Ok(imported(sidebar, history, bookmarks))
}

/// Un fichier choisi à la main, de cet ordinateur ou d'un Mac.
pub fn run_file(path: &Path) -> Result<Imported, String> {
    Ok(imported(read(path)?, Vec::new(), Vec::new()))
}

fn imported(sidebar: Sidebar, history: Vec<(String, String, u32, u64)>, bookmarks: Vec<ImportedMark>) -> Imported {
    Imported { spaces: Vec::new(), tabs: Vec::new(), history, bookmarks, arc: Some(sidebar) }
}

/// L'icône des onglets qui n'en ont pas encore, prise dans ce profil.
fn add_tab_icons(tabs: &mut [SavedTab], profile: &Path, work: &Path) {
    let without: Vec<usize> = (0..tabs.len()).filter(|&index| tabs[index].icon.is_none()).collect();
    let mut marks: Vec<ImportedMark> =
        without.iter().map(|&index| ImportedMark { url: tabs[index].url.clone(), ..Default::default() }).collect();
    import::add_chromium_icons(&mut marks, profile, work);
    for (index, mark) in without.into_iter().zip(marks) {
        tabs[index].icon = mark.icon;
    }
}

/// Arc réécrit sa barre latérale pendant qu'il tourne : une lecture tombée au
/// mauvais moment est refaite.
fn read(path: &Path) -> Result<Sidebar, String> {
    let mut last = String::new();
    for attempt in 0..3 {
        if attempt > 0 {
            std::thread::sleep(Duration::from_millis(250));
        }
        let size = match fs::metadata(path) {
            Ok(file) if file.is_file() => file.len(),
            _ => {
                last = t("fichier introuvable", "file not found").into();
                continue;
            }
        };
        if size > MAX_BYTES {
            return Err(t("ce fichier est trop gros pour venir d'Arc", "this file is too big to come from Arc").into());
        }
        match fs::read(path) {
            Ok(bytes) => match parse(&bytes) {
                Ok(sidebar) => return Ok(sidebar),
                Err(error) => last = error,
            },
            Err(_) => last = t("ce fichier ne s'ouvre pas", "this file cannot be opened").into(),
        }
    }
    Err(last)
}

/// Le contenu décide, pas le nom du fichier.
fn parse(bytes: &[u8]) -> Result<Sidebar, String> {
    let text = String::from_utf8_lossy(bytes);
    let text = text.trim_start_matches('\u{feff}').trim_start();
    let sidebar = if text.starts_with('{') {
        let value = serde_json::from_str::<Value>(text)
            .or_else(|_| serde_json::from_str(&repair(text)))
            .map_err(|_| t("ce fichier est abîmé ou incomplet", "this file is damaged or incomplete"))?;
        from_json(&value)
    } else {
        from_markdown(text)
    };
    if sidebar.spaces.is_empty() && sidebar.tabs.is_empty() {
        return Err(t("ni espaces ni onglets d'Arc dans ce fichier", "no Arc spaces or tabs in this file").into());
    }
    Ok(sidebar)
}

/// Certaines versions pour Windows laissent passer des chemins `C:\…` sans
/// doubler leurs barres : on les double.
fn repair(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 64);
    let mut letters = text.chars().peekable();
    while let Some(letter) = letters.next() {
        out.push(letter);
        if letter != '\\' {
            continue;
        }
        match letters.peek().copied() {
            Some('u') => {
                let mut ahead = letters.clone();
                ahead.next();
                if ahead.take(4).filter(char::is_ascii_hexdigit).count() < 4 {
                    out.push('\\');
                } else {
                    out.extend(letters.next());
                }
            }
            Some('"' | '\\' | '/' | 'b' | 'f' | 'n' | 'r' | 't') => out.extend(letters.next()),
            _ => out.push('\\'),
        }
    }
    out
}

fn clean(text: &str) -> String {
    let text: String = text.chars().map(|letter| if letter.is_control() { ' ' } else { letter }).collect();
    text.trim().chars().take(NAME_MAX).collect::<String>().trim_end().to_string()
}

fn saved_tab(space: &str, folder: &str, kind: Kind, url: &str, title: &str, name: &str) -> SavedTab {
    SavedTab {
        id: 0,
        space: space.into(),
        kind,
        title: clean(title),
        url: url.into(),
        home: url.into(),
        icon: None,
        uid: String::new(),
        name: clean(name),
        folder: folder.into(),
    }
}

// ---------- StorableSidebar.json ----------

/// Les dictionnaires d'Arc s'écrivent à plat, `[identifiant, objet, …]`. On
/// accepte aussi une liste d'objets seuls et un vrai dictionnaire.
fn entries(value: &Value) -> Vec<(&str, &Value)> {
    match value {
        Value::Array(list) => {
            let mut out = Vec::with_capacity(list.len() / 2);
            let mut before = None;
            for item in list {
                match item {
                    Value::String(id) => before = Some(id.as_str()),
                    Value::Object(_) => {
                        if let Some(id) = item["id"].as_str().or(before).filter(|id| !id.is_empty()) {
                            out.push((id, item));
                        }
                        before = None;
                    }
                    _ => before = None,
                }
            }
            out
        }
        Value::Object(map) => map.iter().filter(|(_, item)| item.is_object()).map(|(id, item)| (id.as_str(), item)).collect(),
        _ => Vec::new(),
    }
}

struct Reader<'a> {
    items: HashMap<&'a str, &'a Value>,
    /// Les enfants retrouvés par leur parent, pour qui ne liste pas les siens.
    by_parent: HashMap<&'a str, Vec<&'a str>>,
    /// Ceux qu'une liste cite : leur place est là, pas chez leur parent.
    listed: HashSet<&'a str>,
    /// Chaque élément n'est lu qu'une fois : une boucle ne tourne pas.
    seen: HashSet<&'a str>,
    out: Sidebar,
}

fn from_json(root: &Value) -> Sidebar {
    let (mut out, mut seen) = (Sidebar::default(), HashSet::new());
    let mut claimed = HashSet::new();
    let mut before = &Value::Null;
    let mut containers = Vec::new();
    for container in root["sidebar"]["containers"].as_array().into_iter().flatten() {
        // Le contenu suit son étiquette. Celui de « Little Arc », la petite
        // fenêtre volante, n'est pas un espace.
        if !container["items"].is_null() && before["littleBrowser"].is_null() && container["littleBrowser"].is_null() {
            containers.push(container);
        }
        before = container;
    }
    // Si la barre y est deux fois, la copie la plus complète passe d'abord.
    containers.sort_by_key(|container| std::cmp::Reverse(entries(&container["items"]).len()));
    for container in containers {
        (out, seen) = read_container(container, out, seen, &mut claimed);
    }
    out
}

fn read_container<'a>(container: &'a Value, out: Sidebar, seen: HashSet<&'a str>, claimed: &mut HashSet<String>) -> (Sidebar, HashSet<&'a str>) {
    let all = entries(&container["items"]);
    let mut by_parent: HashMap<&str, Vec<&str>> = HashMap::new();
    for &(id, item) in &all {
        if let Some(parent) = item["parentID"].as_str() {
            by_parent.entry(parent).or_default().push(id);
        }
    }
    let listed = all.iter().filter_map(|(_, item)| item["childrenIds"].as_array()).flatten().filter_map(Value::as_str).collect();
    let mut reader = Reader { items: all.iter().copied().collect(), by_parent, listed, seen, out };

    // Les favoris du haut : une liste par profil, une seule chez Vela.
    let mut top: Vec<&str> = container["topAppsContainerIDs"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    top.extend(all.iter().filter(|(_, item)| !item["data"]["itemContainer"]["containerType"]["topApps"].is_null()).map(|(id, _)| *id));
    for id in top {
        reader.walk(id, "", "", Kind::Essential, &[], 0);
    }

    for (id, space) in entries(&container["spaces"]) {
        let key = format!("arc-{}", place_key(id));
        if !claimed.insert(key.clone()) {
            continue;
        }
        let name = clean(space["title"].as_str().unwrap_or_default());
        reader.out.spaces.push(SavedSpace {
            id: key.clone(),
            name: if name.is_empty() { format!("{} {}", t("Espace", "Space"), reader.out.spaces.len() + 1) } else { name },
            icon: icon(&space["customInfo"]["iconType"]),
            color: color(&space["customInfo"]["windowTheme"]),
            folded: false,
        });
        for (kind, list) in lists(space) {
            reader.walk(list, &key, "", kind, &[], 0);
        }
    }
    (reader.out, reader.seen)
}

/// Les deux listes d'un espace, `["pinned", id, "unpinned", id]` ou, plus
/// récent, `[{"pinned": {}}, id, …]`.
fn lists(space: &Value) -> Vec<(Kind, &str)> {
    for field in ["containerIDs", "newContainerIDs"] {
        let mut found = Vec::new();
        let mut kind = None;
        for part in space[field].as_array().into_iter().flatten() {
            let marker = part.as_str().or_else(|| part.as_object().and_then(|object| object.keys().next()).map(String::as_str));
            match (marker, kind.take()) {
                (Some("pinned"), _) => kind = Some(Kind::Pinned),
                (Some("unpinned"), _) => kind = Some(Kind::Normal),
                (Some(id), Some(kind)) if part.is_string() => found.push((kind, id)),
                _ => {}
            }
        }
        if !found.is_empty() {
            return found;
        }
    }
    Vec::new()
}

impl<'a> Reader<'a> {
    /// Un élément et ce qu'il contient. `path` : les noms des dossiers
    /// traversés, pour n'en garder qu'un niveau (« Parent / Enfant »).
    fn walk(&mut self, id: &'a str, space: &str, folder: &str, kind: Kind, path: &[String], depth: usize) {
        if !self.seen.insert(id) {
            return;
        }
        if depth > MAX_DEPTH {
            self.out.skipped += 1;
            return;
        }
        let item = self.items.get(id).copied().unwrap_or(&Value::Null);
        let data = &item["data"];
        if !data["tab"].is_null() {
            let address = |field: &str| data["tab"][field].as_str().map(str::trim).filter(|url| !url.is_empty());
            let url = address("savedURL").or_else(|| address("currentURL")).unwrap_or_default();
            if !is_web_address(url, false) {
                self.out.skipped += 1;
                return;
            }
            let title = data["tab"]["savedTitle"].as_str().unwrap_or_default();
            let name = item["title"].as_str().unwrap_or_default();
            self.out.tabs.push(saved_tab(space, folder, kind, url, title, if name == title { "" } else { name }));
            return;
        }
        // La liste d'Arc, puis ceux qui se disent d'ici sans qu'aucune liste
        // ne les cite.
        let mut children: Vec<&'a str> = item["childrenIds"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
        children.extend(self.by_parent.get(id).into_iter().flatten().filter(|child| !self.listed.contains(*child)));
        let is_folder = !data["list"].is_null() || !data["tabGroup"].is_null();
        if is_folder && kind != Kind::Essential {
            let mut path = path.to_vec();
            let name = clean(item["title"].as_str().unwrap_or_default());
            path.push(if name.is_empty() { t("Dossier", "Folder").into() } else { name });
            let names: Vec<&str> = path.iter().map(String::as_str).collect();
            let own = folder_id(id);
            let info = if data["list"].is_null() { &data["tabGroup"] } else { &data["list"] };
            self.out.folders.push(SavedFolder {
                id: own.clone(),
                space: space.into(),
                kind,
                name: import::join_path(&names).unwrap_or_default(),
                collapsed: true,
                color: String::new(),
                icon: icon(&info["customInfo"]["iconType"]),
            });
            for child in children {
                self.walk(child, space, &own, kind, &path, depth + 1);
            }
            // Un dossier vide (ou qui ne tenait que des sous-dossiers) n'apporte rien.
            if !self.out.tabs.iter().any(|tab| tab.folder == own) {
                self.out.folders.retain(|folder| folder.id != own);
            }
            return;
        }
        // Une liste, ou une vue partagée : ses onglets, à leur place.
        let is_list = is_folder || !data["splitView"].is_null() || !data["itemContainer"].is_null() || depth == 0;
        if !is_list && !item.is_null() {
            self.out.skipped += 1;
        }
        for child in children {
            self.walk(child, space, folder, kind, path, depth + 1);
        }
    }
}

fn folder_id(key: &str) -> String {
    format!("a{}", place_key(&format!("arc\n{key}")))
}

// ---------- icônes et couleurs ----------

/// Les icônes d'Arc sont des noms (« briefcase ») ou des emojis. Les noms
/// reçoivent le glyphe de Vela le plus proche ; un emoji reste lui-même.
fn icon(kind: &Value) -> String {
    let inner = |value: &'_ Value| -> Value { if value["_0"].is_null() { value.clone() } else { value["_0"].clone() } };
    if let Some(emoji) = inner(&kind["emoji_v2"]).as_str() {
        if let Some(emoji) = emoji_icon(emoji) {
            return emoji;
        }
    }
    let old = inner(&kind["emoji"]);
    if let Some(emoji) = old.as_u64().and_then(|code| char::from_u32(code as u32)).map(String::from).or_else(|| old.as_str().map(String::from)) {
        if let Some(emoji) = emoji_icon(&emoji) {
            return emoji;
        }
    }
    let name = inner(&kind["icon"]).as_str().unwrap_or_default().to_lowercase();
    let known = [
        ("home", "\u{E80F}"),
        ("briefcase", "\u{E821}"),
        ("business", "\u{E821}"),
        ("construct", "\u{E90F}"),
        ("build", "\u{E90F}"),
        ("hammer", "\u{E90F}"),
        ("settings", "\u{E90F}"),
        ("code", "\u{E943}"),
        ("terminal", "\u{E943}"),
        ("game", "\u{E7FC}"),
        ("music", "\u{E8D6}"),
        ("headset", "\u{E8D6}"),
        ("video", "\u{E714}"),
        ("film", "\u{E714}"),
        ("cart", "\u{E7BF}"),
        ("bag", "\u{E7BF}"),
        ("heart", "\u{EB51}"),
        ("star", "\u{E734}"),
        ("planet", "\u{E774}"),
        ("globe", "\u{E774}"),
        ("earth", "\u{E774}"),
        ("book", "\u{E736}"),
        ("library", "\u{E736}"),
        ("mail", "\u{E715}"),
        ("chat", "\u{E8BD}"),
        ("camera", "\u{E722}"),
        ("image", "\u{E722}"),
        ("airplane", "\u{E709}"),
        ("people", "\u{E716}"),
        ("person", "\u{E716}"),
        ("calendar", "\u{E787}"),
        ("bulb", "\u{EA80}"),
        ("flash", "\u{EA80}"),
        ("lock", "\u{E72E}"),
        ("key", "\u{E72E}"),
        ("flag", "\u{E7C1}"),
        ("school", "\u{E7BE}"),
        ("palette", "\u{E790}"),
        ("brush", "\u{E790}"),
        ("car", "\u{E804}"),
        ("cafe", "\u{EC32}"),
        ("card", "\u{E8C7}"),
        ("wallet", "\u{E8C7}"),
        ("location", "\u{E707}"),
        ("map", "\u{E707}"),
        ("sunny", "\u{E706}"),
    ];
    // (« cart » contient « car », « card » aussi : le plus long nom l'emporte)
    known
        .iter()
        .filter(|(word, _)| name.contains(word))
        .max_by_key(|(word, _)| word.len())
        .map(|(_, glyph)| glyph.to_string())
        .unwrap_or_default()
}

/// Un emoji, sans le sélecteur de présentation qui ne se dessine pas ; rien si
/// c'est autre chose (un mot, une lettre).
fn emoji_icon(text: &str) -> Option<String> {
    let text: String = text.trim().chars().filter(|&letter| letter != '\u{fe0f}').collect();
    let fits = !text.is_empty() && text.chars().count() <= 8 && text.chars().all(|letter| letter as u32 >= 0x2000);
    fits.then_some(text)
}

/// La couleur de Vela la plus proche du thème de l'espace ; vide si le thème
/// est gris ou illisible.
fn color(theme: &Value) -> String {
    let mut found = Vec::new();
    colors(&theme["background"], &mut found, 0);
    if found.is_empty() {
        colors(&theme["primaryColorPalette"]["midTone"], &mut found, 0);
    }
    if found.is_empty() {
        colors(theme, &mut found, 0);
    }
    let Some((hue, strength)) = found.into_iter().filter_map(hue).max_by(|a, b| a.1.total_cmp(&b.1)) else { return String::new() };
    if strength < 0.12 {
        return String::new();
    }
    let away = |rgb: u32| {
        let parts = [16, 8, 0].map(|shift| f64::from((rgb >> shift) & 0xff) / 255.);
        let gap = hue_of(parts).map_or(180., |(other, _)| (other - hue).abs());
        gap.min(360. - gap)
    };
    SPACE_COLORS.iter().min_by(|a, b| away(a.rgb).total_cmp(&away(b.rgb))).map(|color| color.id.to_string()).unwrap_or_default()
}

fn colors(value: &Value, found: &mut Vec<[f64; 3]>, depth: usize) {
    if depth > 16 {
        return;
    }
    match value {
        Value::Object(map) => {
            if let (Some(red), Some(green), Some(blue)) = (value["red"].as_f64(), value["green"].as_f64(), value["blue"].as_f64()) {
                found.push([red, green, blue]);
                return;
            }
            map.values().for_each(|inner| colors(inner, found, depth + 1));
        }
        Value::Array(list) => list.iter().for_each(|inner| colors(inner, found, depth + 1)),
        _ => {}
    }
}

fn hue(rgb: [f64; 3]) -> Option<(f64, f64)> {
    // (l'espace étendu d'Apple sort un peu de 0..1)
    hue_of(rgb.map(|part| if part.is_finite() { part.clamp(0., 1.) } else { 0. }))
}

/// La teinte en degrés, et la force de la couleur (0 : un gris).
fn hue_of([red, green, blue]: [f64; 3]) -> Option<(f64, f64)> {
    let (high, low) = (red.max(green).max(blue), red.min(green).min(blue));
    let spread = high - low;
    if spread <= 0. {
        return None;
    }
    let turn = if high == red {
        ((green - blue) / spread).rem_euclid(6.)
    } else if high == green {
        (blue - red) / spread + 2.
    } else {
        (red - green) / spread + 4.
    };
    Some((turn * 60., spread))
}

// ---------- Arc Data Export.md ----------

/// `# Espace`, `## Favorites` (tout ce qui n'est pas dans un dossier), puis
/// `## Dossier`, `### Sous-dossier`, et des lignes `- adresse`. Arc n'y met ni
/// titres, ni icônes, ni ce qui était épinglé ou non : tout devient épinglé.
fn from_markdown(text: &str) -> Sidebar {
    let mut out = Sidebar::default();
    let mut names: HashMap<String, usize> = HashMap::new();
    let mut path: Vec<(usize, String)> = Vec::new();
    let (mut space, mut folder) = (String::new(), String::new());
    let mut loose_seen = false;

    let mut open_space = |out: &mut Sidebar, name: &str| {
        let name = clean(name);
        let name = if name.is_empty() { format!("{} {}", t("Espace", "Space"), out.spaces.len() + 1) } else { name };
        // (deux espaces du même nom restent deux espaces)
        let rank = names.entry(name.to_lowercase()).or_default();
        *rank += 1;
        let id = format!("arc-{}", place_key(&format!("md\n{}\n{rank}", name.to_lowercase())));
        out.spaces.push(SavedSpace { id: id.clone(), name, icon: String::new(), color: String::new(), folded: false });
        id
    };

    for line in text.lines() {
        let line = line.trim();
        let level = line.chars().take_while(|&letter| letter == '#').count();
        let heading = &line[level..];
        if level > 0 && (heading.is_empty() || heading.starts_with(char::is_whitespace)) {
            folder.clear();
            if level == 1 {
                space = open_space(&mut out, heading);
                path.clear();
                loose_seen = false;
                continue;
            }
            path.retain(|(other, _)| *other < level);
            let name = clean(heading);
            if level == 2 && !loose_seen && name.eq_ignore_ascii_case("favorites") {
                loose_seen = true;
                continue;
            }
            path.push((level, if name.is_empty() { t("Dossier", "Folder").into() } else { name }));
            let names: Vec<&str> = path.iter().map(|(_, name)| name.as_str()).collect();
            let name = import::join_path(&names).unwrap_or_default();
            if space.is_empty() {
                space = open_space(&mut out, "Arc");
            }
            folder = folder_id(&format!("{space}\n{}", out.folders.len()));
            out.folders.push(SavedFolder {
                id: folder.clone(),
                space: space.clone(),
                kind: Kind::Pinned,
                name,
                collapsed: true,
                color: String::new(),
                icon: String::new(),
            });
            continue;
        }
        let Some(entry) = line.strip_prefix(['-', '*', '+']).map(str::trim).filter(|entry| !entry.is_empty()) else { continue };
        let (title, url) = link(entry);
        if !is_web_address(url, false) || url.contains(char::is_whitespace) {
            out.skipped += 1;
            continue;
        }
        if space.is_empty() {
            space = open_space(&mut out, "Arc");
        }
        let tab = saved_tab(&space, &folder, Kind::Pinned, url, title, "");
        out.tabs.push(tab);
    }
    // Un fichier sans une seule adresse n'est pas un export d'Arc.
    if out.tabs.is_empty() {
        return Sidebar::default();
    }
    let used: HashSet<&str> = out.tabs.iter().map(|tab| tab.folder.as_str()).collect();
    out.folders.retain(|folder| used.contains(folder.id.as_str()));
    out
}

/// `adresse`, `<adresse>` ou `[titre](adresse)`.
fn link(entry: &str) -> (&str, &str) {
    if let Some((title, url)) = entry.strip_prefix('[').and_then(|rest| rest.split_once("](")) {
        return (title, url.strip_suffix(')').unwrap_or(url).trim());
    }
    ("", entry.trim_start_matches('<').trim_end_matches('>'))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use serde_json::json;

    fn tab(id: &str, parent: &str, url: &str, saved: &str, title: Value) -> Value {
        json!({"id": id, "parentID": parent, "childrenIds": [], "title": title, "createdAt": 731000000.5, "isUnread": false,
            "originatingDevice": "d", "data": {"tab": {"savedURL": url, "savedTitle": saved, "timeLastActiveAt": 731000001.25, "savedMuteStatus": "allowAudio"}}})
    }

    fn holder(id: &str, parent: Value, children: &[&str], title: Value, data: Value) -> Value {
        json!({"id": id, "parentID": parent, "childrenIds": children, "title": title, "data": data})
    }

    /// Une barre latérale dans la forme que décrivent les projets publics.
    pub(crate) fn sample() -> Value {
        let items = vec![
            holder("TOP", Value::Null, &["e1", "e2"], Value::Null, json!({"itemContainer": {"containerType": {"topApps": {"_0": {"default": true}}}}})),
            tab("e1", "TOP", "https://mail.example.com/", "Mail", Value::Null),
            tab("e2", "TOP", "arc://boosts", "Boosts", Value::Null),
            holder("P1", Value::Null, &["t1", "f1", "split", "note"], Value::Null, json!({"itemContainer": {"containerType": {"spaceItems": {"_0": "S1"}}}})),
            tab("t1", "P1", "https://github.com/", "GitHub", json!("Mon code")),
            holder("f1", json!("P1"), &["t2", "f2"], json!("Clients"), json!({"list": {"customInfo": {"iconType": {"icon": "briefcase"}}}})),
            tab("t2", "f1", "https://client.example.com/a", "Client A", Value::Null),
            holder("f2", json!("f1"), &["t3", "f1"], json!("Devis"), json!({"list": {}})),
            tab("t3", "f2", "https://client.example.com/devis", "Devis", Value::Null),
            holder("split", json!("P1"), &["t4", "t5"], Value::Null, json!({"splitView": {"layoutOrientation": "horizontal", "itemWidthFactors": [0.5, 0.5]}})),
            tab("t4", "split", "https://docs.example.com/", "Docs", Value::Null),
            tab("t5", "split", "https://sheets.example.com/", "Sheets", Value::Null),
            holder("note", json!("P1"), &[], json!("Idées"), json!({"easel": {"easelID": "x"}})),
            holder("U1", Value::Null, &["t6"], Value::Null, json!({"itemContainer": {"containerType": {"spaceItems": {"_0": "S1"}}}})),
            tab("t6", "U1", "https://news.example.com/", "News", Value::Null),
            holder("U2", Value::Null, &["t7"], Value::Null, json!({"itemContainer": {}})),
            tab("t7", "U2", "https://maison.example.com/", "Maison", Value::Null),
        ];
        let mut flat = Vec::new();
        for item in items {
            flat.push(item["id"].clone());
            flat.push(item);
        }
        let shade = |red: f64, green: f64, blue: f64| json!({"red": red, "green": green, "blue": blue, "alpha": 1, "colorSpace": "extendedSRGB"});
        json!({
            "version": 1,
            "firebaseSyncState": {},
            "sidebarSyncState": {"items": []},
            "sidebar": {"containers": [
                {"global": {}},
                {
                    "items": flat,
                    "spaces": [
                        "thebrowser.company.defaultPersonalSpaceID",
                        {
                            "id": "thebrowser.company.defaultPersonalSpaceID", "title": "Travail", "profile": {"default": true},
                            "containerIDs": ["unpinned", "U1", "pinned", "P1"],
                            "newContainerIDs": [{"unpinned": {"_0": {"shared": {}}}}, "U1", {"pinned": {}}, "P1"],
                            "customInfo": {
                                "iconType": {"emoji_v2": "🚀", "emoji": 128640},
                                "windowTheme": {"background": {"single": {"_0": {"style": {"color": {"_0": {"blendedSingleColor": {"_0": {"color": shade(0.25, 0.45, 0.95), "modifiers": {"intensityFactor": 0.5}}}}}}}}}}
                            }
                        },
                        "S2",
                        {
                            "id": "S2", "profile": {"custom": {"_0": {"directoryBasename": "Profile 1", "machineID": "m"}}},
                            "newContainerIDs": [{"pinned": {}}, "P2", {"unpinned": {"_0": {"shared": {}}}}, "U2"],
                            "customInfo": {"iconType": {"icon": "home"}}
                        }
                    ],
                    "topAppsContainerIDs": [{"default": true}, "TOP"]
                }
            ]}
        })
    }

    fn brief(tab: &SavedTab) -> (Kind, &str, &str) {
        (tab.kind, tab.url.as_str(), tab.name.as_str())
    }

    #[test]
    fn json_gives_spaces_tabs_and_flat_folders() {
        let got = parse(sample().to_string().as_bytes()).unwrap();
        assert_eq!(got.spaces.len(), 2);
        let (work, home) = (&got.spaces[0], &got.spaces[1]);
        assert_eq!((work.name.as_str(), work.icon.as_str(), work.color.as_str()), ("Travail", "🚀", "blue"));
        assert_eq!((home.icon.as_str(), home.color.as_str()), ("\u{E80F}", ""));
        assert!(home.name.ends_with(" 2"));
        let urls: Vec<_> = got.tabs.iter().map(brief).collect();
        assert_eq!(
            urls,
            [
                (Kind::Essential, "https://mail.example.com/", ""),
                (Kind::Normal, "https://news.example.com/", ""),
                (Kind::Pinned, "https://github.com/", "Mon code"),
                (Kind::Pinned, "https://client.example.com/a", ""),
                (Kind::Pinned, "https://client.example.com/devis", ""),
                (Kind::Pinned, "https://docs.example.com/", ""),
                (Kind::Pinned, "https://sheets.example.com/", ""),
                (Kind::Normal, "https://maison.example.com/", ""),
            ]
        );
        let folders: Vec<_> = got.folders.iter().map(|folder| (folder.name.as_str(), folder.icon.as_str())).collect();
        assert_eq!(folders, [("Clients", "\u{E821}"), ("Clients / Devis", "")]);
        assert_eq!(got.tabs[3].folder, got.folders[0].id);
        assert_eq!(got.tabs[4].folder, got.folders[1].id);
        assert!(got.tabs[5].folder.is_empty());
        // (une page d'Arc et un easel)
        assert_eq!(got.skipped, 2);
        // Relu, ce sont les mêmes identifiants : rien ne se double.
        assert_eq!(parse(sample().to_string().as_bytes()).unwrap().spaces[0].id, work.id);
    }

    #[test]
    fn odd_shapes_do_not_break() {
        for text in ["{}", "", "bonjour", "[1,2]", r#"{"sidebar":{"containers":5}}"#, r#"{"sidebar":{"containers":[{"items":[]}]}}"#, "{\"sidebar\":"] {
            assert!(parse(text.as_bytes()).is_err(), "{text}");
        }
        // Sans `childrenIds`, les enfants se retrouvent par leur parent ; un
        // dictionnaire ordinaire vaut la liste à plat ; un champ du mauvais
        // genre est passé.
        let value = json!({"sidebar": {"containers": [{
            "items": {
                "P": {"data": {"itemContainer": {}}},
                "a": {"parentID": "P", "title": 12, "data": {"tab": {"savedURL": "https://a.example/"}}},
                "b": {"parentID": "P", "data": {"tab": {"savedURL": null}}},
                "c": {"parentID": "P", "data": null}
            },
            "spaces": [{"id": "S", "title": null, "containerIDs": ["pinned", "P", "unpinned"], "customInfo": {"iconType": 4, "windowTheme": []}}]
        }]}});
        let got = parse(value.to_string().as_bytes()).unwrap();
        assert_eq!(got.tabs.iter().map(brief).collect::<Vec<_>>(), [(Kind::Pinned, "https://a.example/", "")]);
        assert_eq!(got.skipped, 2);
    }

    #[test]
    fn children_missing_from_the_list_are_kept() {
        let value = json!({"sidebar": {"containers": [{
            "items": [
                holder("P", Value::Null, &["a"], Value::Null, json!({"itemContainer": {}})),
                holder("f", json!("P"), &[], json!("Dossier oublié"), json!({"list": {}})),
                tab("a", "P", "https://a.example/", "A", Value::Null),
                tab("b", "f", "https://b.example/", "B", Value::Null),
                // Déplacé : son parent est ancien, la liste de « U » le cite.
                tab("c", "P", "https://c.example/", "C", Value::Null),
                holder("U", Value::Null, &["c", "d"], Value::Null, json!({"itemContainer": {}})),
                {"id": "d", "parentID": "U", "data": {"tab": {"savedURL": "", "currentURL": "https://d.example/"}}}
            ],
            "spaces": [{"id": "S", "title": "S", "containerIDs": ["pinned", "P", "unpinned", "U"]}]
        }]}});
        let got = parse(value.to_string().as_bytes()).unwrap();
        assert_eq!(
            got.tabs.iter().map(brief).collect::<Vec<_>>(),
            [
                (Kind::Pinned, "https://a.example/", ""),
                (Kind::Pinned, "https://b.example/", ""),
                (Kind::Normal, "https://c.example/", ""),
                (Kind::Normal, "https://d.example/", ""),
            ]
        );
        assert_eq!(got.folders.len(), 1);
        assert_eq!(got.tabs[1].folder, got.folders[0].id);
    }

    #[test]
    fn little_arc_and_a_second_copy_add_nothing() {
        let alone = parse(sample().to_string().as_bytes()).unwrap();
        let mut value = sample();
        let containers = value["sidebar"]["containers"].as_array_mut().unwrap();
        let mut partial = containers[1].clone();
        partial["items"].as_array_mut().unwrap().truncate(6);
        containers.insert(1, partial);
        containers.push(json!({"littleBrowser": {}}));
        containers.push(json!({
            "items": [
                holder("LU", Value::Null, &["l1"], Value::Null, json!({"itemContainer": {}})),
                tab("l1", "LU", "https://petite.example/", "Petite", Value::Null)
            ],
            "spaces": [{"id": "L", "containerIDs": ["unpinned", "LU"]}]
        }));
        let got = parse(value.to_string().as_bytes()).unwrap();
        assert_eq!(got.spaces.len(), alone.spaces.len());
        assert_eq!(got.tabs.iter().map(brief).collect::<Vec<_>>(), alone.tabs.iter().map(brief).collect::<Vec<_>>());
        assert_eq!(got.folders.len(), alone.folders.len());
    }

    #[test]
    fn unescaped_windows_paths_are_repaired() {
        let text = r#"{"x": "C:\Users\me\x", "quote": "a\"b\\", "u": "\u00e9 \user"}"#;
        assert!(serde_json::from_str::<Value>(text).is_err());
        let value: Value = serde_json::from_str(&repair(text)).unwrap();
        assert_eq!(value["x"], r"C:\Users\me\x");
        assert_eq!(value["quote"], "a\"b\\");
        assert_eq!(value["u"], r"é \user");
        // Un fichier coupé en pleine écriture reste une erreur claire.
        let text = sample().to_string();
        assert!(parse(&text.as_bytes()[..text.len() / 2]).is_err());
    }

    #[test]
    fn a_big_sidebar_and_a_deep_one() {
        let mut flat = vec![json!("P"), json!({"id": "P", "childrenIds": (0..20_000).map(|n| format!("t{n}")).collect::<Vec<_>>(), "data": {"itemContainer": {}}})];
        for n in 0..20_000 {
            flat.push(json!(format!("t{n}")));
            flat.push(tab(&format!("t{n}"), "P", &format!("https://e{n}.example/"), "x", Value::Null));
        }
        // Cent dossiers l'un dans l'autre.
        for n in 0..100 {
            flat.push(json!({"id": format!("f{n}"), "childrenIds": [format!("f{}", n + 1)], "title": "d", "data": {"list": {}}}));
        }
        let value = json!({"sidebar": {"containers": [{"items": flat, "spaces": [{"id": "S", "title": "S", "containerIDs": ["pinned", "P", "unpinned", "f0"]}]}]}});
        let got = parse(value.to_string().as_bytes()).unwrap();
        assert_eq!(got.tabs.len(), 20_000);
        assert!(got.folders.is_empty());
    }

    #[test]
    fn markdown_export() {
        let text = "\u{feff}# Travail\r\n\r\n## Favorites\r\n- https://mail.example.com/\r\n- arc://boosts\r\n\r\n## Clients\r\n- https://client.example.com/a\r\n### Devis\r\n- [Le devis](https://client.example.com/devis_(1))\r\n## Favorites\r\n- https://f.example/\r\n\r\n# \r\n\r\n## Favorites\r\n* <https://maison.example.com/>\r\n# Travail\r\n- https://autre.example/\r\n";
        let got = parse(text.as_bytes()).unwrap();
        assert_eq!(got.spaces.iter().filter(|space| space.name == "Travail").count(), 2);
        assert_ne!(got.spaces[0].id, got.spaces[2].id);
        let folder_of = |index: usize| got.folders.iter().find(|folder| folder.id == got.tabs[index].folder).map(|folder| folder.name.as_str());
        let urls: Vec<_> = got.tabs.iter().enumerate().map(|(index, tab)| (tab.url.as_str(), folder_of(index))).collect();
        assert_eq!(
            urls,
            [
                ("https://mail.example.com/", None),
                ("https://client.example.com/a", Some("Clients")),
                ("https://client.example.com/devis_(1)", Some("Clients / Devis")),
                ("https://f.example/", Some("Favorites")),
                ("https://maison.example.com/", None),
                ("https://autre.example/", None),
            ]
        );
        assert_eq!(got.tabs[2].title, "Le devis");
        assert_eq!(got.skipped, 1);
    }

    #[test]
    fn icons_and_colours() {
        assert_eq!(icon(&json!({"emoji": {"_0": 9881}})), "\u{2699}");
        assert_eq!(icon(&json!({"emoji_v2": {"_0": "❤️"}})), "\u{2764}");
        assert_eq!(icon(&json!({"icon": "cart-outline"})), "\u{E7BF}");
        assert_eq!(icon(&json!({"icon": "inconnue"})), "");
        assert_eq!(icon(&Value::Null), "");
        let theme = |red: f64, green: f64, blue: f64| color(&json!({"primaryColorPalette": {"midTone": {"red": red, "green": green, "blue": blue}}}));
        assert_eq!(theme(0.9, 0.2, 0.2), "red");
        assert_eq!(theme(0.2, 0.8, 0.2), "green");
        assert_eq!(theme(0.95, 0.3, 0.6), "pink");
        assert_eq!(theme(0.5, 0.5, 0.52), "");
    }

    #[test]
    fn finds_the_store_package() {
        let packages = std::env::temp_dir().join(format!("vela-arc-test-{}", std::process::id()));
        assert!(folder_in(&packages).is_none());
        let arc = packages.join("TheBrowserCompany.Arc_abc").join("LocalCache").join("Local").join("Arc");
        fs::create_dir_all(arc.join("User Data").join("Profile 1")).unwrap();
        fs::create_dir_all(packages.join("Autre.Appli_x")).unwrap();
        assert!(folder_in(&packages).is_none());
        fs::write(arc.join(SIDEBAR), sample().to_string()).unwrap();
        assert_eq!(folder_in(&packages), Some(arc.clone()));
        assert!(profiles(&arc).is_empty());
        let work = packages.join("work");
        fs::create_dir_all(&work).unwrap();
        assert_eq!(run(&arc, &work).unwrap().arc.unwrap().tabs.len(), 8);
        fs::remove_dir_all(&packages).unwrap();
    }
}
