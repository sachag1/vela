//! Mettre une page en favori : l'étoile demande dans quel dossier la ranger,
//! et chaque dossier a son propre menu (clic droit sur son en-tête). Un favori
//! est un onglet épinglé dans un dossier (voir `favorites.rs`).

use gpui::{Context, Pixels, Point, Window};

use super::{
    favorites,
    folders::{glyph, label},
    Browser, Kind, MenuAction, MenuMode, MenuRow, Tab, TabId,
};
use crate::{dev::t, import::ImportedMark, store, store::SavedFolder, sync::folders::{place_key, OTHERS}};

fn item(glyph: &str, fr: &'static str, en: &'static str, action: MenuAction) -> MenuRow {
    MenuRow::Item(glyph.to_string(), t(fr, en).into(), en.to_string(), action)
}

/// Un dossier venu d'un autre navigateur garde son identifiant : un second
/// import, ou le même fait sur un autre ordinateur, ne le double pas.
fn imported_folder(space: &str, name: &str) -> String {
    format!("i{}", place_key(&format!("{space}\n{name}")))
}

impl Browser {
    // ---------- l'étoile ----------

    /// Le favori de cet onglet : lui-même, ou celui qui garde la même adresse.
    fn mark_of(&self, id: TabId) -> Option<&Tab> {
        let tab = self.tab(id)?;
        if tab.is_mark() {
            return Some(tab);
        }
        self.tabs.iter().find(|other| other.is_mark() && other.home == tab.url)
    }

    /// La page peut-elle être mise en favori ? Sinon, le dit.
    fn can_star(&mut self, id: TabId) -> bool {
        if self.private {
            self.say(t("Favoris indisponibles en navigation privée", "Bookmarks are not available in a private window"));
            return false;
        }
        let fits = self.tab(id).is_some_and(|tab| tab.is_mark() || store::is_web_address(&tab.url, false));
        if !fits {
            self.say(t("Cette page ne peut pas être mise en favori", "This page can't be bookmarked"));
        }
        fits
    }

    /// Ouvre le choix du dossier pour cet onglet.
    pub(super) fn open_star_menu(&mut self, id: TabId, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        if self.can_star(id) {
            self.open_menu(id, at, MenuMode::Star, window, cx);
        }
        cx.notify();
    }

    pub(super) fn star_menu_rows(&self, id: TabId) -> Vec<MenuRow> {
        let Some(space) = self.tab(id).map(|tab| tab.space.clone()) else { return Vec::new() };
        let current = self.mark_of(id).map(|tab| tab.folder.clone());
        let mut rows = vec![MenuRow::Heading(t("Ranger dans", "Save to").into())];
        let mut row = |folder: &SavedFolder| {
            let glyph = if current.as_deref() == Some(folder.id.as_str()) { "\u{E73E}".to_string() } else { glyph(folder) };
            let name = label(folder);
            rows.push(MenuRow::Item(glyph, name.clone().into(), name, MenuAction::StarIn(folder.id.clone())));
        };
        for folder in self.folders.iter().filter(|folder| folder.kind == Kind::Pinned && folder.space == space && folder.id != OTHERS) {
            row(folder);
        }
        row(&self.folder(OTHERS).cloned().unwrap_or_else(|| favorites::others(&space)));
        rows.push(item("\u{E8F4}", "Nouveau dossier", "New folder", MenuAction::StarInNew));
        if self.tab_is_bookmark(id) {
            rows.push(MenuRow::Separator);
            rows.push(item("\u{E735}", "Retirer des favoris", "Remove from bookmarks", MenuAction::Unstar));
        }
        rows
    }

    /// Met la page de cet onglet en favori dans ce dossier, ou l'y déplace.
    pub(super) fn star_in(&mut self, id: TabId, folder: &str, cx: &mut Context<Self>) {
        if !self.can_star(id) {
            return;
        }
        let already = self.tab_is_bookmark(id);
        if folder == OTHERS && self.folder(OTHERS).is_none() {
            let space = self.spaces.first().map(|space| space.id.clone()).unwrap_or_default();
            self.folders.push(favorites::others(&space));
        }
        let Some((space, name)) = self.folder(folder).map(|item| (item.space.clone(), label(item))) else { return };
        if let Some(mark) = self.mark_of(id).map(|tab| tab.id) {
            self.put_in_folder(mark, folder);
        } else if let Some(tab) = self.tabs.iter_mut().find(|tab| tab.id == id) {
            if tab.kind == Kind::Essential || tab.space != space {
                // L'onglet reste où il est : le favori est un onglet à part, endormi.
                let mark = Tab {
                    id: self.next_id,
                    space,
                    kind: Kind::Pinned,
                    title: tab.title.clone(),
                    url: tab.url.clone(),
                    home: tab.url.clone(),
                    icon: tab.icon.clone(),
                    icon_file: tab.icon_file.clone(),
                    loaded: false,
                    loading: false,
                    can_back: false,
                    can_forward: false,
                    uid: String::new(),
                    name: String::new(),
                    folder: folder.to_string(),
                };
                self.next_id += 1;
                self.tabs.push(mark);
                self.save();
            } else {
                tab.home = tab.url.clone();
                self.put_in_folder(id, folder);
            }
        }
        self.star_folder = folder.to_string();
        let said = if already { t("Rangé dans", "Moved to") } else { t("Ajouté aux favoris dans", "Bookmarked in") };
        self.say(format!("{said} {name}"));
        cx.notify();
    }

    pub(super) fn star_in_new(&mut self, id: TabId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(space) = self.tab(id).map(|tab| tab.space.clone()) else { return };
        if !self.can_star(id) {
            return;
        }
        let folder = self.create_folder(space, Kind::Pinned);
        self.star_in(id, &folder, cx);
        self.open_picker(folder, window, cx);
    }

    pub(super) fn unstar(&mut self, id: TabId, cx: &mut Context<Self>) {
        let Some(url) = self.tab(id).map(|tab| if tab.is_mark() { tab.home.clone() } else { tab.url.clone() }) else { return };
        self.bookmark_set(&url, "", false);
        self.favorites_reconcile(cx);
        self.say(t("Retiré des favoris", "Removed from bookmarks"));
        cx.notify();
    }

    /// Le raccourci : retire la page des favoris, ou l'ajoute sans demander,
    /// dans le dernier dossier choisi.
    pub(super) fn toggle_bookmark_tab(&mut self, id: TabId, cx: &mut Context<Self>) {
        if !self.can_star(id) {
            return;
        }
        if self.tab_is_bookmark(id) {
            return self.unstar(id, cx);
        }
        let space = self.tab(id).map(|tab| tab.space.clone()).unwrap_or_default();
        let last = self.star_folder.clone();
        let folder = match self.folder(&last) {
            Some(folder) if folder.kind == Kind::Pinned && folder.space == space => last,
            _ => OTHERS.to_string(),
        };
        self.star_in(id, &folder, cx);
    }

    // ---------- le menu d'un dossier ----------

    pub(super) fn open_folder_menu(&mut self, folder: String, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        self.open_menu(0, at, MenuMode::Folder(folder), window, cx);
    }

    pub(super) fn folder_menu_rows(&self, id: &str) -> Vec<MenuRow> {
        let Some(folder) = self.folder(id) else { return Vec::new() };
        let mut rows = vec![
            item("\u{E70F}", "Renommer", "Rename", MenuAction::RenameFolder(id.to_string())),
            item("\u{E790}", "Couleur et icône", "Color and icon", MenuAction::CustomizeFolder(id.to_string())),
        ];
        if folder.kind == Kind::Pinned && self.spaces.len() > 1 {
            rows.push(MenuRow::Separator);
            rows.push(MenuRow::Heading(t("Déplacer vers", "Move to").into()));
            for (index, space) in self.spaces.iter().enumerate().filter(|(_, space)| space.id != folder.space) {
                rows.push(MenuRow::Item(
                    self.space_icon(index).to_string(),
                    space.name.clone().into(),
                    format!("Move to {}", space.name),
                    MenuAction::FolderToSpace(id.to_string(), space.id.clone()),
                ));
            }
        }
        rows.push(MenuRow::Separator);
        if id != OTHERS {
            rows.push(item("\u{E8B7}", "Dissoudre le dossier", "Dissolve folder", MenuAction::DissolveFolder(id.to_string())));
        }
        rows.push(if folder.kind == Kind::Pinned {
            item("\u{E74D}", "Supprimer avec ses favoris", "Delete with its bookmarks", MenuAction::CloseFolder(id.to_string()))
        } else {
            item("\u{E711}", "Fermer tout le dossier", "Close whole folder", MenuAction::CloseFolder(id.to_string()))
        });
        rows
    }

    /// Un dossier de favoris change d'espace, avec tout ce qu'il contient.
    pub(super) fn folder_to_space(&mut self, folder: &str, space: &str) {
        if let Some(item) = self.folders.iter_mut().find(|item| item.id == folder && item.kind == Kind::Pinned) {
            item.space = space.to_string();
            self.save();
        }
    }

    // ---------- l'import ----------

    /// Les favoris d'un autre navigateur, dans des dossiers repliés à leur nom.
    /// Rend les icônes à charger. Ceux qu'on avait déjà gardent leur place.
    pub(super) fn import_marks(&mut self, marks: Vec<ImportedMark>) -> Vec<(TabId, String)> {
        let space = self.space_id();
        let mut known: std::collections::HashSet<String> =
            self.tabs.iter().filter(|tab| tab.is_mark()).map(|tab| tab.home.clone()).collect();
        let mut files = Vec::new();
        for mark in marks {
            if !store::is_web_address(&mark.url, false) || !known.insert(mark.url.clone()) {
                continue;
            }
            let folder = match mark.folder.as_deref().map(str::trim).filter(|name| !name.is_empty()) {
                None => {
                    if self.folder(OTHERS).is_none() {
                        self.folders.push(favorites::others(&space));
                    }
                    OTHERS.to_string()
                }
                Some(name) => {
                    let id = imported_folder(&space, name);
                    let same = |folder: &&SavedFolder| {
                        folder.kind == Kind::Pinned && (folder.id == id || (folder.space == space && folder.name == name))
                    };
                    match self.folders.iter().find(same).map(|folder| folder.id.clone()) {
                        Some(found) => found,
                        None => {
                            self.folders.push(SavedFolder {
                                id: id.clone(),
                                space: space.clone(),
                                kind: Kind::Pinned,
                                name: name.to_string(),
                                color: String::new(),
                                icon: String::new(),
                                collapsed: true,
                            });
                            id
                        }
                    }
                }
            };
            let id = self.next_id;
            self.next_id += 1;
            if let Some(file) = &mark.icon {
                files.push((id, file.clone()));
            }
            let title = if mark.title.trim().is_empty() { store::display_host(&mark.url).to_string() } else { mark.title };
            self.tabs.push(Tab {
                id,
                space: space.clone(),
                kind: Kind::Pinned,
                name: title.clone(),
                title,
                home: mark.url.clone(),
                url: mark.url,
                icon: None,
                icon_file: mark.icon,
                loaded: false,
                loading: false,
                can_back: false,
                can_forward: false,
                uid: String::new(),
                folder,
            });
        }
        files
    }
}
