//! Les favoris, rangés dans les dossiers de la barre latérale.
//!
//! Un onglet épinglé dans un dossier EST un favori (`Tab::is_mark`). Deux
//! fichiers se partagent le travail : `bookmarks.tsv` dit quels favoris
//! existent (c'est lui que le compte connaît), `favorites.json` dit où ils sont
//! rangés. `settle` fait d'un geste sur les onglets un changement de favoris,
//! `reconcile` fait d'un changement de favoris des onglets. Les deux sont
//! idempotents : les rejouer ne change rien.

use std::{
    collections::{HashMap, HashSet},
    fs,
};

use gpui::Context;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{folders, Browser, Kind, Tab, TabId};
use crate::{
    store::{self, SavedFolder, SavedTab, Session},
    sync::folders::{self as shared, place_key, Entry, OTHERS},
};

impl Tab {
    /// Un favori : un onglet épinglé rangé dans un dossier.
    pub(super) fn is_mark(&self) -> bool {
        self.kind == Kind::Pinned && !self.folder.is_empty()
    }
}

/// Un dossier auquel l'utilisateur a donné un nom, une couleur ou une icône.
fn customised(folder: &SavedFolder) -> bool {
    !folder.name.is_empty() || !folder.color.is_empty() || !folder.icon.is_empty()
}

/// « Autres favoris », vide et jamais retouché : il n'a pas à être montré.
pub(super) fn needless(folder: &SavedFolder, empty: bool) -> bool {
    folder.id == OTHERS && empty && !customised(folder)
}

/// Les rangs et les places, en plus des dossiers et des onglets eux-mêmes.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Places {
    /// Rang de chaque dossier, et de chaque favori dans le sien (par empreinte).
    folders: HashMap<String, i64>,
    places: HashMap<String, i64>,
    /// Les dossiers dont l'espace n'existe pas (encore) ici : celui du compte.
    stray: HashMap<String, String>,
    /// La place de favoris qui ne sont pas encore arrivés ici.
    waiting: HashMap<String, (String, i64)>,
    /// Refait sans le fichier (absent ou illisible) : ce qui manque ici n'a pas
    /// été supprimé, et ne doit donc pas l'être du compte.
    pub(super) remade: bool,
}

/// `favorites.json`.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Saved {
    folders: Vec<SavedFolder>,
    tabs: Vec<SavedTab>,
    at: Places,
}

#[derive(Default)]
pub(crate) struct Favorites {
    /// Les favoris du disque sont lus : les gestes comptent.
    pub(super) ready: bool,
    /// Les favoris dont les onglets sont déjà l'image, et leur onglet.
    known: HashMap<String, TabId>,
    pub(super) at: Places,
    written: Vec<u8>,
}

impl Favorites {
    /// Lit `favorites.json` : les dossiers et les onglets à ajouter à la session.
    fn load() -> (Self, Vec<SavedFolder>, Vec<SavedTab>) {
        let file = store::data_dir().join("favorites.json");
        let written = fs::read(&file).unwrap_or_default();
        let saved: Saved = serde_json::from_slice(&written).unwrap_or_else(|_| {
            if !written.is_empty() {
                // (illisible : gardé à côté, il va être réécrit)
                let _ = fs::copy(&file, file.with_extension("json.bad"));
            }
            Saved { at: Places { remade: true, ..Default::default() }, ..Default::default() }
        });
        let known = saved.tabs.iter().map(|tab| (tab.home.clone(), tab.id)).collect();
        (Self { ready: false, known, at: saved.at, written }, saved.folders, saved.tabs)
    }

    /// Ajoute à la session les dossiers et les favoris de `favorites.json`.
    pub(crate) fn attach(session: &mut Session) -> Self {
        let (mut favorites, folders, mut tabs) = Self::load();
        separate(&session.tabs, &mut tabs, &mut session.next_id);
        favorites.known = tabs.iter().map(|tab| (tab.home.clone(), tab.id)).collect();
        session.folders.extend(folders);
        session.tabs.extend(tabs);
        favorites
    }
}

/// Donne un nouveau numéro aux favoris qui portent celui d'un autre onglet
/// (les deux fichiers peuvent dater de moments différents).
fn separate(tabs: &[SavedTab], marks: &mut [SavedTab], next_id: &mut TabId) {
    let mut used: HashSet<TabId> = tabs.iter().map(|tab| tab.id).collect();
    let highest = tabs.iter().chain(marks.iter()).map(|tab| tab.id).max().unwrap_or_default();
    *next_id = (*next_id).max(highest + 1);
    for tab in marks {
        if !used.insert(tab.id) {
            tab.id = *next_id;
            *next_id += 1;
        }
    }
}

/// Un favori ajouté (avec son nom) ou retiré.
#[derive(Debug, PartialEq)]
pub(super) struct Change {
    url: String,
    title: String,
    on: bool,
}

/// Un même favori dans deux onglets : celui que `loses` désigne disparaît, ou
/// reste un simple onglet épinglé si sa page est ouverte.
fn drop_marks(tabs: &mut Vec<Tab>, active: Option<TabId>, lost: &HashSet<TabId>) {
    if lost.is_empty() {
        return;
    }
    tabs.retain_mut(|tab| {
        if !lost.contains(&tab.id) {
            return true;
        }
        tab.folder.clear();
        tab.loaded || active == Some(tab.id)
    });
}

/// Ce que les gestes sur les onglets changent aux favoris.
pub(super) fn settle(tabs: &mut Vec<Tab>, known: &mut HashMap<String, TabId>, active: Option<TabId>) -> Vec<Change> {
    for tab in tabs.iter_mut().filter(|tab| tab.is_mark()) {
        // (un favori ne voyage pas avec les onglets : il n'a plus leur identité)
        tab.uid.clear();
        if !store::is_web_address(&tab.home, false) {
            tab.folder.clear();
        }
    }
    let mut kept: HashMap<String, TabId> = HashMap::new();
    let mut lost = HashSet::new();
    for tab in tabs.iter().filter(|tab| tab.is_mark()) {
        match kept.get(&tab.home).copied() {
            // Rangé une deuxième fois : le nouveau geste l'emporte.
            Some(other) if known.get(&tab.home) == Some(&other) => {
                lost.insert(other);
                kept.insert(tab.home.clone(), tab.id);
            }
            Some(_) => {
                lost.insert(tab.id);
            }
            None => {
                kept.insert(tab.home.clone(), tab.id);
            }
        }
    }
    drop_marks(tabs, active, &lost);
    let mut changes = Vec::new();
    for (url, id) in known.iter().filter(|(url, _)| !kept.contains_key(*url)) {
        // Redevenu un onglet ordinaire : il reprend le titre de sa page.
        if let Some(tab) = tabs.iter_mut().find(|tab| tab.id == *id && tab.kind == Kind::Normal) {
            tab.name.clear();
        }
        changes.push(Change { url: url.clone(), title: String::new(), on: false });
    }
    for tab in tabs.iter().filter(|tab| tab.is_mark() && !known.contains_key(&tab.home)) {
        changes.push(Change { url: tab.home.clone(), title: tab.label().to_string(), on: true });
    }
    *known = kept;
    changes
}

/// Ce que les favoris changent aux onglets : chacun a le sien, et un seul.
pub(super) fn reconcile(
    tabs: &mut Vec<Tab>,
    folders: &mut Vec<SavedFolder>,
    at: &mut Places,
    bookmarks: &[(String, String)],
    active: Option<TabId>,
    next_id: &mut TabId,
    space: &str,
) -> HashMap<String, TabId> {
    let titles: HashMap<&str, &str> =
        bookmarks.iter().filter(|(url, _)| store::is_web_address(url, false)).map(|(url, title)| (url.as_str(), title.as_str())).collect();
    // Plus un favori : l'onglet s'en va, ou redevient ordinaire s'il est ouvert.
    tabs.retain_mut(|tab| {
        if !tab.is_mark() || titles.contains_key(tab.home.as_str()) {
            return true;
        }
        tab.folder.clear();
        tab.name.clear();
        tab.kind = Kind::Normal;
        tab.loaded || active == Some(tab.id)
    });
    // Deux onglets pour le même : celui qui est ouvert reste.
    let mut kept: HashMap<String, (TabId, bool)> = HashMap::new();
    let mut lost = HashSet::new();
    for tab in tabs.iter().filter(|tab| tab.is_mark()) {
        let open = tab.loaded || active == Some(tab.id);
        match kept.get(&tab.home).copied() {
            Some((other, false)) if open => {
                lost.insert(other);
                kept.insert(tab.home.clone(), (tab.id, open));
            }
            Some(_) => {
                lost.insert(tab.id);
            }
            None => {
                kept.insert(tab.home.clone(), (tab.id, open));
            }
        }
    }
    drop_marks(tabs, active, &lost);
    // Ceux qui n'ont pas d'onglet : à la place que le compte leur donne, sinon
    // dans « Autres favoris ».
    let pinned: HashSet<String> = folders.iter().filter(|folder| folder.kind == Kind::Pinned).map(|folder| folder.id.clone()).collect();
    let mut placed = false;
    for (url, title) in bookmarks {
        if kept.contains_key(url) || !titles.contains_key(url.as_str()) {
            continue;
        }
        let key = place_key(url);
        let mut folder = OTHERS.to_string();
        if let Some((wanted, rank)) = at.waiting.get(&key) {
            if pinned.contains(wanted) || wanted == OTHERS {
                folder.clone_from(wanted);
                at.places.insert(key, *rank);
                placed = true;
            }
        } else {
            at.places.remove(&key);
        }
        let id = *next_id;
        *next_id += 1;
        kept.insert(url.clone(), (id, false));
        tabs.push(Tab {
            id,
            space: space.to_string(),
            kind: Kind::Pinned,
            title: if title.is_empty() { store::display_host(url).to_string() } else { title.clone() },
            url: url.clone(),
            home: url.clone(),
            icon: None,
            icon_file: None,
            loaded: false,
            loading: false,
            can_back: false,
            can_forward: false,
            uid: String::new(),
            name: title.clone(),
            folder,
        });
    }
    // Le nom d'un favori est le même partout ; un dossier disparu rend les siens.
    for tab in tabs.iter_mut().filter(|tab| tab.is_mark()) {
        if let Some(title) = titles.get(tab.home.as_str()) && tab.name != *title {
            tab.name = title.to_string();
        }
        if !pinned.contains(&tab.folder) {
            tab.folder = OTHERS.to_string();
        }
    }
    if !pinned.contains(OTHERS) && tabs.iter().any(|tab| tab.is_mark() && tab.folder == OTHERS) {
        folders.push(others(space));
    }
    let here: HashSet<String> = kept.keys().map(|url| place_key(url)).collect();
    at.waiting.retain(|key, _| !here.contains(key));
    if placed {
        arrange(tabs, folders, &at.places);
    }
    folders::normalize(tabs, folders);
    kept.into_iter().map(|(url, (id, _))| (url, id)).collect()
}

/// « Autres favoris » : son nom, vide ici, est montré dans la langue de l'interface.
pub(super) fn others(space: &str) -> SavedFolder {
    SavedFolder {
        id: OTHERS.to_string(),
        space: space.to_string(),
        kind: Kind::Pinned,
        name: String::new(),
        collapsed: true,
        color: String::new(),
        icon: String::new(),
    }
}

/// Range les favoris à la fin de la liste, dossier par dossier, selon leurs
/// rangs (sans rang : à la fin). Les autres onglets ne bougent pas.
fn arrange(tabs: &mut Vec<Tab>, folders: &[SavedFolder], ranks: &HashMap<String, i64>) {
    let at: HashMap<&str, usize> = folders.iter().enumerate().map(|(index, folder)| (folder.id.as_str(), index)).collect();
    let (mut marks, rest): (Vec<Tab>, Vec<Tab>) = tabs.drain(..).partition(Tab::is_mark);
    marks.sort_by_cached_key(|tab| {
        (at.get(tab.folder.as_str()).copied().unwrap_or(usize::MAX), ranks.get(&place_key(&tab.home)).copied().unwrap_or(i64::MAX))
    });
    tabs.extend(rest);
    tabs.extend(marks);
}

/// Un dossier rangé dans un espace qu'on n'a pas (encore) se montre dans le
/// premier ; son vrai espace est gardé, et repris dès qu'il arrive.
pub(super) fn resolve_spaces(folders: &mut [SavedFolder], at: &mut Places, spaces: &[String]) {
    let Some(first) = spaces.first() else { return };
    for folder in folders.iter_mut().filter(|folder| folder.kind == Kind::Pinned) {
        match at.stray.get(&folder.id) {
            Some(space) if spaces.contains(space) => {
                folder.space.clone_from(space);
                at.stray.remove(&folder.id);
            }
            _ if !spaces.contains(&folder.space) => {
                at.stray.entry(folder.id.clone()).or_insert_with(|| folder.space.clone());
                folder.space.clone_from(first);
            }
            _ => {}
        }
    }
    at.stray.retain(|id, _| folders.iter().any(|folder| folder.id == *id));
}

/// Les rangs suivent l'ordre de la barre, en changeant le moins possible.
fn rank(tabs: &[Tab], folders: &[SavedFolder], at: &mut Places) {
    let order: Vec<String> = folders.iter().filter(|folder| folder.kind == Kind::Pinned).map(|folder| folder.id.clone()).collect();
    at.folders = shared::ranks(&order, &at.folders);
    let mut places = HashMap::new();
    for id in &order {
        let keys: Vec<String> = tabs.iter().filter(|tab| tab.is_mark() && tab.folder == *id).map(|tab| place_key(&tab.home)).collect();
        places.extend(shared::ranks(&keys, &at.places));
    }
    at.places = places;
}

/// Le document `folders` de cet ordinateur.
fn compose(tabs: &[Tab], folders: &[SavedFolder], at: &Places) -> Value {
    let entries: Vec<Entry> = folders
        .iter()
        .filter(|folder| folder.kind == Kind::Pinned && (folder.id != OTHERS || customised(folder)))
        .map(|folder| Entry {
            id: folder.id.clone(),
            name: folder.name.clone(),
            color: folder.color.clone(),
            icon: folder.icon.clone(),
            space: at.stray.get(&folder.id).unwrap_or(&folder.space).clone(),
            rank: at.folders.get(&folder.id).copied().unwrap_or_default(),
        })
        .collect();
    let places = tabs.iter().filter(|tab| tab.is_mark()).map(|tab| {
        let key = place_key(&tab.home);
        let rank = at.places.get(&key).copied().unwrap_or_default();
        (key, (tab.folder.clone(), rank))
    });
    shared::document(&entries, places.chain(at.waiting.iter().map(|(key, place)| (key.clone(), place.clone()))))
}

/// Applique le document du compte, déjà fusionné avec celui d'ici.
fn apply(document: &Value, tabs: &mut Vec<Tab>, folders: &mut Vec<SavedFolder>, at: &mut Places, spaces: &[String]) {
    let (entries, places) = shared::read(document);
    let wanted: HashSet<&str> = entries.iter().map(|entry| entry.id.as_str()).collect();
    folders.retain(|folder| folder.kind != Kind::Pinned || folder.id == OTHERS || wanted.contains(folder.id.as_str()));
    if !wanted.contains(OTHERS) && let Some(folder) = folders.iter_mut().find(|folder| folder.id == OTHERS) {
        (folder.name, folder.color, folder.icon) = Default::default();
    }
    for entry in entries {
        at.folders.insert(entry.id.clone(), entry.rank);
        at.stray.remove(&entry.id);
        let known = folders.iter().position(|folder| folder.id == entry.id && folder.kind == Kind::Pinned);
        // (un dossier qui arrive d'un autre ordinateur est replié)
        let collapsed = known.is_none_or(|index| folders[index].collapsed);
        let folder = SavedFolder {
            id: entry.id,
            space: entry.space,
            kind: Kind::Pinned,
            name: entry.name,
            collapsed,
            color: entry.color,
            icon: entry.icon,
        };
        match known {
            Some(index) => folders[index] = folder,
            None => folders.push(folder),
        }
    }
    let ids: HashSet<&str> = folders.iter().filter(|folder| folder.kind == Kind::Pinned).map(|folder| folder.id.as_str()).collect();
    at.waiting = places.clone();
    let mut homeless = false;
    for tab in tabs.iter_mut().filter(|tab| tab.is_mark()) {
        let key = place_key(&tab.home);
        at.waiting.remove(&key);
        if let Some((folder, rank)) = places.get(&key) {
            tab.folder.clone_from(folder);
            at.places.insert(key, *rank);
        }
        if !ids.contains(tab.folder.as_str()) {
            tab.folder = OTHERS.to_string();
        }
        homeless |= tab.folder == OTHERS;
    }
    if homeless && !ids.contains(OTHERS) {
        folders.push(others(spaces.first().map(String::as_str).unwrap_or_default()));
    }
    // (« Autres favoris » n'est dans le document que retouché : sinon, à la fin)
    folders.sort_by_cached_key(|folder| {
        let pinned = folder.kind == Kind::Pinned;
        let rank = if pinned { at.folders.get(&folder.id).copied().unwrap_or(i64::MAX) } else { 0 };
        (pinned, rank, if pinned { folder.id.clone() } else { String::new() })
    });
    resolve_spaces(folders, at, spaces);
    folders::normalize(tabs, folders);
    arrange(tabs, folders, &at.places);
}

impl Browser {
    fn space_ids(&self) -> Vec<String> {
        self.spaces.iter().map(|space| space.id.clone()).collect()
    }

    /// Les favoris du disque viennent d'être lus.
    pub(super) fn favorites_ready(&mut self, cx: &mut Context<Self>) {
        if self.private {
            return;
        }
        let dir = store::data_dir();
        let copy = dir.join("bookmarks.tsv.bak");
        if !copy.exists() {
            // Le premier lancement avec des dossiers : une copie de la liste d'avant.
            let _ = fs::copy(dir.join("bookmarks.tsv"), copy);
        }
        if self.history.bookmarks().is_empty() && !self.favorites.known.is_empty() {
            // La liste a disparu, pas leur rangement : elle est refaite.
            for tab in self.tabs.iter().filter(|tab| tab.is_mark() && self.favorites.known.contains_key(&tab.home)) {
                self.history.set_bookmark(&tab.home, tab.label(), true);
            }
            self.history.save_if_dirty();
        }
        self.favorites.ready = true;
        self.favorites_settle();
        self.favorites_reconcile(cx);
    }

    /// Les gestes faits sur les onglets deviennent des favoris (dans `save`).
    pub(super) fn favorites_settle(&mut self) {
        if self.private || !self.favorites.ready {
            return;
        }
        let changes = settle(&mut self.tabs, &mut self.favorites.known, self.active);
        if changes.is_empty() {
            return;
        }
        // Un arrêt entre les deux fichiers ne perd rien : un ajout s'écrit
        // d'abord dans la liste, un retrait d'abord dans le rangement.
        if !changes.iter().any(|change| change.on) {
            self.favorites_write();
        }
        for change in &changes {
            self.history.set_bookmark(&change.url, &change.title, change.on);
            if change.on {
                self.history.rename_bookmark(&change.url, &change.title);
            }
        }
        self.history.save_if_dirty();
        if let Some(state) = self.docs.state.as_mut() {
            for change in &changes {
                state.bookmarks.closed.retain(|closed| *closed != change.url);
                if !change.on {
                    state.bookmarks.closed.push(change.url.clone());
                }
            }
            state.save();
        }
    }

    /// `favorites.json`, si quelque chose a changé.
    pub(super) fn favorites_write(&mut self) {
        if self.private {
            return;
        }
        resolve_spaces(&mut self.folders, &mut self.favorites.at, &self.spaces.iter().map(|space| space.id.clone()).collect::<Vec<_>>());
        rank(&self.tabs, &self.folders, &mut self.favorites.at);
        let saved = Saved {
            folders: self.folders.iter().filter(|folder| folder.kind == Kind::Pinned).cloned().collect(),
            tabs: self.tabs.iter().filter(|tab| tab.is_mark()).map(Tab::saved).collect(),
            at: self.favorites.at.clone(),
        };
        // (par `Value`, dont les clés sont triées : le même contenu donne le même fichier)
        let Ok(bytes) = serde_json::to_value(&saved).and_then(|value| serde_json::to_vec(&value)) else { return };
        if bytes == self.favorites.written || (saved.folders.is_empty() && saved.tabs.is_empty() && self.favorites.written.is_empty() && !self.favorites.ready) {
            return;
        }
        let dir = store::data_dir();
        let _ = fs::create_dir_all(&dir);
        let temporary = dir.join("favorites.json.tmp");
        if fs::write(&temporary, &bytes).is_ok() && fs::rename(&temporary, dir.join("favorites.json")).is_ok() {
            self.favorites.written = bytes;
        }
    }

    /// Les favoris ont changé sans passer par les onglets (compte, import,
    /// liste des favoris) : les onglets suivent.
    pub(super) fn favorites_reconcile(&mut self, cx: &mut Context<Self>) {
        if self.private || !self.favorites.ready {
            return;
        }
        let space = self.space_ids().first().cloned().unwrap_or_default();
        self.favorites.known = reconcile(
            &mut self.tabs,
            &mut self.folders,
            &mut self.favorites.at,
            &self.history.bookmarks(),
            self.active,
            &mut self.next_id,
            &space,
        );
        // (la liste d'abord : un arrêt brutal ne laisse pas un favori rangé
        // que la liste ne connaîtrait pas, et qui perdrait donc sa place)
        self.history.save_if_dirty();
        self.save();
        cx.notify();
    }

    /// Les espaces ont changé : chaque dossier retrouve le sien.
    pub(super) fn favorites_resolve(&mut self) {
        let spaces = self.space_ids();
        resolve_spaces(&mut self.folders, &mut self.favorites.at, &spaces);
    }

    /// Le document `folders` d'ici, à comparer à celui du compte.
    pub(super) fn favorites_document(&mut self) -> Value {
        let spaces = self.space_ids();
        resolve_spaces(&mut self.folders, &mut self.favorites.at, &spaces);
        rank(&self.tabs, &self.folders, &mut self.favorites.at);
        compose(&self.tabs, &self.folders, &self.favorites.at)
    }

    pub(super) fn favorites_apply(&mut self, document: &Value, cx: &mut Context<Self>) {
        let spaces = self.space_ids();
        apply(document, &mut self.tabs, &mut self.folders, &mut self.favorites.at, &spaces);
        self.save();
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Pc {
        tabs: Vec<Tab>,
        folders: Vec<SavedFolder>,
        at: Places,
        known: HashMap<String, TabId>,
        marks: Vec<(String, String)>,
        next: TabId,
        base: Option<Value>,
    }

    fn folder(id: &str, space: &str) -> SavedFolder {
        SavedFolder { name: id.to_uppercase(), id: id.to_string(), collapsed: false, ..others(space) }
    }

    fn url(name: &str) -> String {
        format!("https://{name}.example/")
    }

    impl Pc {
        fn new(names: &[&str]) -> Self {
            let marks = names.iter().map(|name| (url(name), name.to_string())).collect();
            let mut pc = Self { tabs: vec![], folders: vec![], at: Places::default(), known: HashMap::new(), marks, next: 1, base: None };
            pc.reconcile();
            pc
        }

        fn reconcile(&mut self) {
            self.known = reconcile(&mut self.tabs, &mut self.folders, &mut self.at, &self.marks, None, &mut self.next, "a");
            rank(&self.tabs, &self.folders, &mut self.at);
        }

        /// Ce que fait `save`.
        fn save(&mut self) -> Vec<Change> {
            folders::normalize(&mut self.tabs, &mut self.folders);
            let changes = settle(&mut self.tabs, &mut self.known, None);
            for change in &changes {
                self.marks.retain(|(url, _)| *url != change.url);
                if change.on {
                    self.marks.push((change.url.clone(), change.title.clone()));
                }
            }
            folders::normalize(&mut self.tabs, &mut self.folders);
            rank(&self.tabs, &self.folders, &mut self.at);
            changes
        }

        fn put(&mut self, name: &str, folder: &str) {
            let home = url(name);
            let index = self.tabs.iter().position(|tab| tab.home == home).unwrap();
            let mut tab = self.tabs.remove(index);
            tab.folder = folder.to_string();
            self.tabs.push(tab);
            self.save();
        }

        fn names(&self, folder: &str) -> Vec<String> {
            self.tabs.iter().filter(|tab| tab.is_mark() && tab.folder == folder).map(|tab| tab.name.clone()).collect()
        }

        fn sync(&mut self, account: &mut Value) {
            let local = compose(&self.tabs, &self.folders, &self.at);
            let (merged, publish) = shared::merge(self.base.as_ref(), &local, account);
            apply(&merged, &mut self.tabs, &mut self.folders, &mut self.at, &["a".to_string()]);
            self.save();
            if publish {
                *account = merged.clone();
            }
            self.base = Some(merged);
        }
    }

    #[test]
    fn every_bookmark_from_before_lands_in_the_sidebar_and_a_second_pass_changes_nothing() {
        let mut pc = Pc::new(&["one", "two", "three"]);
        assert_eq!(pc.names(OTHERS), ["one", "two", "three"]);
        assert_eq!(pc.folders.len(), 1);
        assert!(pc.folders[0].collapsed);
        let before = (pc.next, pc.known.clone(), compose(&pc.tabs, &pc.folders, &pc.at));
        assert!(pc.save().is_empty());
        pc.reconcile();
        assert!(pc.save().is_empty());
        assert_eq!((pc.next, pc.known.clone(), compose(&pc.tabs, &pc.folders, &pc.at)), before);
    }

    #[test]
    fn gestures_on_tabs_add_and_remove_bookmarks() {
        let mut pc = Pc::new(&["one", "two"]);
        // Sorti du dossier : plus un favori, et « Autres favoris » vide s'en va avec le dernier.
        pc.tabs[0].folder.clear();
        assert_eq!(pc.save(), [Change { url: url("one"), title: String::new(), on: false }]);
        assert_eq!(pc.tabs[0].name, "one", "a loose pinned tab keeps its name");
        pc.tabs[1].kind = Kind::Normal;
        assert_eq!(pc.save().len(), 1);
        assert_eq!(pc.tabs[1].name, "", "an ordinary tab shows its page title again");
        assert!(pc.folders.is_empty() && pc.marks.is_empty());
        // Remis dans un dossier.
        pc.folders.push(folder("f", "a"));
        pc.tabs[0].uid = "abc".into();
        pc.put("one", "f");
        assert_eq!(pc.marks, [(url("one"), "one".to_string())]);
        assert_eq!(pc.tabs.iter().find(|tab| tab.folder == "f").unwrap().uid, "");
    }

    #[test]
    fn the_same_page_put_away_twice_keeps_the_last_gesture() {
        let mut pc = Pc::new(&["one"]);
        pc.folders.push(folder("f", "a"));
        let mut again = Tab { id: 50, icon: None, ..copy(&pc.tabs[0]) };
        again.folder = "f".into();
        pc.tabs.push(again);
        assert!(pc.save().is_empty());
        assert_eq!((pc.names("f").len(), pc.names(OTHERS).len()), (1, 0));
        assert_eq!(pc.known[&url("one")], 50);
    }

    fn copy(tab: &Tab) -> Tab {
        Tab::from_saved(tab.saved(), false)
    }

    #[test]
    fn the_file_gives_back_what_was_written() {
        let mut pc = Pc::new(&["a", "b"]);
        pc.folders.push(folder("f", "a"));
        pc.put("a", "f");
        pc.save();
        pc.at.waiting.insert("k".into(), ("f".into(), 3));
        let saved = Saved {
            folders: pc.folders.clone(),
            tabs: pc.tabs.iter().map(Tab::saved).collect(),
            at: pc.at.clone(),
        };
        // (par `Value`, comme à l'écriture)
        let bytes = serde_json::to_vec(&serde_json::to_value(&saved).unwrap()).unwrap();
        let read: Saved = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(read.at, pc.at);
        assert_eq!(read.folders.iter().map(|folder| &folder.id).collect::<Vec<_>>(), pc.folders.iter().map(|folder| &folder.id).collect::<Vec<_>>());
        assert_eq!(read.tabs.iter().map(|tab| &tab.folder).collect::<Vec<_>>(), pc.tabs.iter().map(|tab| &tab.folder).collect::<Vec<_>>());
        assert_eq!(serde_json::to_value(&read).unwrap(), serde_json::to_value(&saved).unwrap());
    }

    #[test]
    fn a_bookmark_never_takes_the_number_of_another_tab() {
        let saved = |id: TabId| SavedTab { id, ..Tab::saved(&Pc::new(&["a"]).tabs[0]) };
        let (tabs, mut marks, mut next) = (vec![saved(1), saved(2)], vec![saved(2), saved(3), saved(3)], 2);
        separate(&tabs, &mut marks, &mut next);
        let ids: HashSet<TabId> = tabs.iter().chain(&marks).map(|tab| tab.id).collect();
        assert_eq!(ids.len(), 5);
        assert!(ids.iter().all(|id| *id < next));
    }

    #[test]
    fn a_page_that_is_not_on_the_web_never_becomes_a_bookmark() {
        let mut pc = Pc::new(&["one"]);
        pc.tabs[0].home = "vela://settings".into();
        assert_eq!(pc.save().len(), 1);
        assert!(pc.marks.is_empty() && !pc.tabs[0].is_mark());
    }

    #[test]
    fn a_bookmark_removed_elsewhere_spares_an_open_page() {
        let mut pc = Pc::new(&["one", "two"]);
        pc.tabs[0].loaded = true;
        pc.marks.clear();
        pc.reconcile();
        assert_eq!(pc.tabs.len(), 1);
        assert_eq!((pc.tabs[0].kind, pc.tabs[0].folder.as_str()), (Kind::Normal, ""));
        assert!(pc.folders.is_empty());
    }

    #[test]
    fn an_empty_folder_stays_until_it_is_removed() {
        let mut pc = Pc::new(&["one"]);
        pc.folders.push(folder("f", "a"));
        pc.put("one", "f");
        pc.tabs[0].folder.clear();
        pc.save();
        assert_eq!(pc.folders.iter().map(|folder| folder.id.as_str()).collect::<Vec<_>>(), ["f"]);
    }

    #[test]
    fn two_computers_end_up_with_the_same_folders_and_nothing_twice() {
        let mut account = Value::Null;
        let mut one = Pc::new(&["x", "y", "z"]);
        one.folders.push(folder("work", "a"));
        one.put("y", "work");
        one.sync(&mut account);
        let mut two = Pc::new(&["x", "y", "z"]);
        two.sync(&mut account);
        one.sync(&mut account);
        assert_eq!(two.names("work"), ["y"]);
        assert_eq!(two.names(OTHERS), ["x", "z"]);
        // Chacun range de son côté, hors ligne.
        one.put("x", "work");
        two.folders.push(folder("home", "a"));
        two.put("z", "home");
        for _ in 0..2 {
            one.sync(&mut account);
            two.sync(&mut account);
        }
        for pc in [&one, &two] {
            assert_eq!(pc.names("work"), ["y", "x"]);
            assert_eq!(pc.names("home"), ["z"]);
            assert_eq!(pc.tabs.len(), 3);
            assert!(!pc.folders.iter().any(|folder| folder.id == OTHERS));
        }
        // Et plus rien à envoyer ensuite.
        let still = account.clone();
        one.sync(&mut account);
        two.sync(&mut account);
        assert_eq!(account, still);
        // Un dossier supprimé là-bas rend ses favoris ici.
        one.folders.retain(|folder| folder.id != "home");
        for tab in one.tabs.iter_mut().filter(|tab| tab.folder == "home") {
            tab.folder = OTHERS.into();
        }
        one.folders.push(others("a"));
        one.save();
        one.sync(&mut account);
        two.sync(&mut account);
        assert_eq!(two.names(OTHERS), ["z"]);
        assert!(two.marks.len() == 3 && !two.folders.iter().any(|folder| folder.id == "home"));
    }

    #[test]
    fn a_place_received_before_its_bookmark_waits_for_it() {
        let mut account = Value::Null;
        let mut one = Pc::new(&["x", "y"]);
        one.folders.push(folder("work", "a"));
        one.put("y", "work");
        one.put("x", "work");
        one.sync(&mut account);
        let mut two = Pc::new(&[]);
        two.sync(&mut account);
        assert!(two.tabs.is_empty());
        two.sync(&mut account);
        two.marks = vec![(url("x"), "x".into()), (url("y"), "y".into())];
        two.reconcile();
        assert_eq!(two.names("work"), ["y", "x"], "in the order of the other computer");
        assert!(two.at.waiting.is_empty());
        let still = account.clone();
        two.sync(&mut account);
        assert_eq!(account, still);
    }

    #[test]
    fn a_folder_of_a_space_that_is_not_here_yet_waits_in_the_first_one() {
        let mut folders = vec![folder("f", "b")];
        let mut at = Places::default();
        resolve_spaces(&mut folders, &mut at, &["a".into()]);
        assert_eq!(folders[0].space, "a");
        assert_eq!(compose(&[], &folders, &at)["folders"]["f"]["space"], "b", "the account keeps the real one");
        resolve_spaces(&mut folders, &mut at, &["a".into(), "b".into()]);
        assert_eq!(folders[0].space, "b");
        assert!(at.stray.is_empty());
    }

    #[test]
    fn two_thousand_bookmarks_fit_in_the_account() {
        let names: Vec<String> = (0..2000).map(|number| format!("site-{number}")).collect();
        let pc = Pc::new(&names.iter().map(String::as_str).collect::<Vec<_>>());
        let document = compose(&pc.tabs, &pc.folders, &pc.at).to_string();
        assert!(document.len() < 200_000, "{}", document.len());
    }
}
