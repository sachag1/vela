//! Dossiers d'onglets : un seul niveau, dans un espace, pour des onglets
//! épinglés ou ordinaires. L'appartenance est portée par l'onglet (`folder`),
//! les dossiers eux-mêmes par `Browser::folders`. Un onglet épinglé dans un
//! dossier est un favori (voir `favorites.rs`, qui range et synchronise ces
//! dossiers-là). Ceux des onglets ordinaires restent locaux : la synchro des
//! onglets n'en sait rien, un onglet reçu ou déplacé par elle arrive hors
//! dossier. Rien ici ne retire un onglet sans qu'on l'ait demandé : `normalize`
//! ne fait que défaire des appartenances devenues fausses.

use std::collections::{HashMap, HashSet};

use gpui::{div, prelude::*, px, rgb, rgba, AnyElement, ClickEvent, Context, MouseButton, MouseDownEvent, SharedString, Window};

use super::{favorites, spaces::icon_font, Browser, DraggedTab, DropTarget, Kind, Tab, TabId, ICONS};
use crate::{dev::t, settings::{space_color, th}, store::SavedFolder, sync::folders::OTHERS};

/// Un dossier qu'on fait glisser.
#[derive(Clone)]
pub(super) struct DraggedFolder {
    pub(super) id: String,
    pub(super) name: SharedString,
    icon: SharedString,
    color: Option<u32>,
}

/// Le nom à montrer : « Autres favoris » n'en a pas tant qu'on ne lui en donne pas.
pub(super) fn label(folder: &SavedFolder) -> String {
    if folder.name.is_empty() && folder.id == OTHERS {
        return t("Autres favoris", "Other bookmarks").to_string();
    }
    folder.name.clone()
}

pub(super) fn glyph(folder: &SavedFolder) -> String {
    match folder.icon.as_str() {
        "" if folder.id == OTHERS => "\u{E734}".to_string(),
        "" => "\u{E8B7}".to_string(),
        icon => icon.to_string(),
    }
}

impl gpui::Render for DraggedFolder {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .w(px(200.))
            .h(px(30.))
            .px(px(10.))
            .flex()
            .items_center()
            .gap(px(8.))
            .rounded(px(15.))
            .bg(rgb(th().panel))
            .border_1()
            .border_color(rgba(th().stroke))
            .opacity(0.9)
            .text_size(px(13.))
            .text_color(rgb(th().text))
            .child(div().font_family(icon_font(&self.icon)).text_size(px(12.)).text_color(rgb(self.color.unwrap_or(th().text))).child(self.icon.clone()))
            .child(div().flex_1().min_w_0().overflow_hidden().line_clamp(1).text_ellipsis().child(self.name.clone()))
    }
}

/// Remet les dossiers d'aplomb sans jamais retirer un onglet : une appartenance
/// à un dossier absent, d'un autre espace ou d'un autre type est défaite ; un
/// dossier vide disparaît, sauf s'il range des favoris. L'ordre des onglets n'est pas touché : il est partagé
/// avec le compte, et deux ordinateurs aux dossiers différents se le
/// renverraient sans fin.
pub(super) fn normalize(tabs: &mut [Tab], folders: &mut Vec<SavedFolder>) {
    let mut seen = HashSet::new();
    folders.retain(|folder| !folder.id.is_empty() && folder.kind != Kind::Essential && seen.insert(folder.id.clone()));
    for tab in tabs.iter_mut().filter(|tab| !tab.folder.is_empty()) {
        match folders.iter().find(|folder| folder.id == tab.folder && folder.kind == tab.kind) {
            // Un favori suit son dossier, même dans un autre espace.
            Some(folder) if folder.kind == Kind::Pinned => {
                if tab.space != folder.space {
                    tab.space.clone_from(&folder.space);
                }
            }
            Some(folder) if folder.space == tab.space => {}
            _ => tab.folder.clear(),
        }
    }
    let used: HashSet<String> = tabs.iter().filter(|tab| !tab.folder.is_empty()).map(|tab| tab.folder.clone()).collect();
    folders.retain(|folder| {
        let empty = !used.contains(&folder.id);
        if folder.kind == Kind::Pinned { !favorites::needless(folder, empty) } else { !empty }
    });
}

/// Les rangs des onglets dans l'ordre où la barre les montre : les membres d'un
/// dossier côte à côte, à la place du premier ; les favoris à la fin, dans
/// l'ordre de leurs dossiers. Chaque rang y est une fois.
pub(super) fn display_order(tabs: &[Tab], folders: &[SavedFolder]) -> Vec<usize> {
    let mut order = Vec::with_capacity(tabs.len());
    let mut placed = vec![false; tabs.len()];
    for first in 0..tabs.len() {
        if placed[first] || tabs[first].is_mark() {
            continue;
        }
        placed[first] = true;
        order.push(first);
        if !tabs[first].folder.is_empty() {
            for other in first + 1..tabs.len() {
                if !placed[other] && !tabs[other].is_mark() && tabs[other].folder == tabs[first].folder {
                    placed[other] = true;
                    order.push(other);
                }
            }
        }
    }
    let ranks: HashMap<&str, usize> = folders.iter().enumerate().map(|(rank, folder)| (folder.id.as_str(), rank)).collect();
    let mut marks: Vec<usize> = (0..tabs.len()).filter(|index| tabs[*index].is_mark()).collect();
    marks.sort_by_key(|index| ranks.get(tabs[*index].folder.as_str()).copied().unwrap_or(usize::MAX));
    order.extend(marks);
    order
}

/// Aligne l'ordre réel sur l'ordre affiché, avant un déplacement fait à la main.
pub(super) fn regroup(tabs: &mut Vec<Tab>, folders: &[SavedFolder]) {
    let order = display_order(tabs, folders);
    debug_assert_eq!(order.len(), tabs.len());
    if order.iter().enumerate().any(|(rank, index)| rank != *index) {
        let mut slots: Vec<Option<Tab>> = tabs.drain(..).map(Some).collect();
        for index in order {
            if let Some(tab) = slots[index].take() {
                tabs.push(tab);
            }
        }
    }
}

/// `folder` prend la place d'`other`, dans le même espace (rien : la première).
fn place_folder(folders: &mut Vec<SavedFolder>, folder: &str, other: Option<&str>) -> bool {
    let Some(from) = folders.iter().position(|item| item.id == folder) else { return false };
    let space = folders[from].space.clone();
    let fits = |item: &SavedFolder| item.kind == Kind::Pinned && item.space == space;
    let to = match other {
        Some(other) => folders.iter().position(|item| item.id == other && fits(item)),
        None => folders.iter().position(fits),
    };
    let Some(to) = to.filter(|to| *to != from) else { return false };
    let item = folders.remove(from);
    folders.insert(to, item);
    true
}

impl Browser {
    pub(super) fn folder(&self, id: &str) -> Option<&SavedFolder> {
        self.folders.iter().find(|folder| folder.id == id)
    }

    pub(super) fn folder_members(&self, id: &str) -> Vec<TabId> {
        self.tabs.iter().filter(|tab| tab.folder == id).map(|tab| tab.id).collect()
    }

    /// Un onglet caché parce que son dossier est replié (l'onglet affiché, lui, reste visible).
    pub(super) fn hidden_by_folder(&self, tab: &Tab) -> bool {
        !tab.folder.is_empty() && self.active != Some(tab.id) && self.folder(&tab.folder).is_some_and(|folder| folder.collapsed)
    }

    /// Crée un dossier avec cet onglet, puis demande son nom sur place.
    pub(super) fn new_folder_with(&mut self, id: TabId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tab(id) else { return };
        if tab.kind == Kind::Essential {
            return;
        }
        let (space, kind) = (tab.space.clone(), tab.kind);
        let folder = self.create_folder(space, kind);
        if let Some(tab) = self.tab_mut(id) {
            tab.folder = folder.clone();
        }
        self.save();
        self.start_folder_rename(&folder, window, cx);
    }

    /// Ajoute un dossier vide (rien n'est enregistré ici).
    pub(super) fn create_folder(&mut self, space: String, kind: Kind) -> String {
        let mut number = crate::store::now();
        let id = loop {
            let candidate = format!("{number:x}{:x}", self.next_id);
            if self.folder(&candidate).is_none() {
                break candidate;
            }
            number += 1;
        };
        self.folders.push(SavedFolder {
            id: id.clone(),
            space,
            kind,
            name: t("Nouveau dossier", "New folder").to_string(),
            color: String::new(),
            icon: String::new(),
            collapsed: false,
        });
        id
    }

    /// Range un onglet à la fin d'un dossier, même vide.
    pub(super) fn put_in_folder(&mut self, id: TabId, folder: &str) -> bool {
        let Some((kind, space)) = self.folder(folder).map(|item| (item.kind, item.space.clone())) else { return false };
        let Some(from) = self.tabs.iter().position(|tab| tab.id == id) else { return false };
        let mut tab = self.tabs.remove(from);
        if tab.kind != kind && (tab.kind == Kind::Normal || kind == Kind::Normal) {
            tab.home = tab.url.clone();
        }
        tab.kind = kind;
        tab.space = space;
        tab.folder = folder.to_string();
        let at = self.tabs.iter().rposition(|tab| tab.folder == folder).map_or(self.tabs.len(), |last| last + 1);
        self.tabs.insert(at, tab);
        self.save();
        true
    }

    /// L'onglet sort de son dossier et se range juste derrière lui.
    pub(super) fn leave_folder(&mut self, id: TabId) {
        let Some(position) = self.tabs.iter().position(|tab| tab.id == id) else { return };
        let folder = std::mem::take(&mut self.tabs[position].folder);
        if folder.is_empty() {
            return;
        }
        let last = self.tabs.iter().rposition(|tab| tab.folder == folder);
        let mut tab = self.tabs.remove(position);
        tab.folder.clear();
        let at = match last {
            // (les rangs ont reculé d'un si l'onglet était avant le dernier membre)
            Some(last) => (if position < last { last } else { last + 1 }).min(self.tabs.len()),
            None => position.min(self.tabs.len()),
        };
        self.tabs.insert(at, tab);
        self.save();
    }

    /// Défait le dossier ; ses onglets restent, à la même place. Ses favoris
    /// rejoignent « Autres favoris ».
    pub(super) fn dissolve_folder(&mut self, folder: &str) {
        let Some((kind, space)) = self.folder(folder).map(|item| (item.kind, item.space.clone())) else { return };
        let mut target = String::new();
        if kind == Kind::Pinned {
            if folder == OTHERS {
                return;
            }
            target = OTHERS.to_string();
            if self.folder(OTHERS).is_none() && self.tabs.iter().any(|tab| tab.folder == folder) {
                self.folders.push(favorites::others(&space));
            }
        }
        for tab in self.tabs.iter_mut().filter(|tab| tab.folder == folder) {
            tab.folder.clone_from(&target);
        }
        self.folders.retain(|item| item.id != folder);
        self.tab_rename.confirm = None;
        self.save();
    }

    pub(super) fn set_folder_look(&mut self, folder: &str, color: Option<&str>, icon: Option<&str>) {
        if let Some(item) = self.folders.iter_mut().find(|item| item.id == folder) {
            if let Some(color) = color {
                item.color = color.to_string();
            }
            if let Some(icon) = icon {
                item.icon = icon.to_string();
            }
            self.save();
        }
    }

    pub(super) fn toggle_folder(&mut self, folder: &str, cx: &mut Context<Self>) {
        if let Some(item) = self.folders.iter_mut().find(|item| item.id == folder) {
            item.collapsed = !item.collapsed;
            self.save();
        }
        cx.notify();
    }

    /// Demande confirmation avant de fermer le dossier et ses onglets.
    pub(super) fn ask_close_folder(&mut self, folder: &str, cx: &mut Context<Self>) {
        if self.folder_members(folder).is_empty() {
            self.folders.retain(|item| item.id != folder);
            self.save();
            cx.notify();
            return;
        }
        self.tab_rename.confirm = Some(folder.to_string());
        cx.notify();
    }

    pub(super) fn close_folder(&mut self, folder: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.tab_rename.confirm = None;
        if self.folder(folder).is_some_and(|item| item.kind == Kind::Pinned) {
            // Un dossier de favoris : ils sont supprimés avec lui. Une page
            // ouverte, elle, reste, en onglet ordinaire.
            let active = self.active;
            self.tabs.retain_mut(|tab| {
                if tab.folder != folder {
                    return true;
                }
                tab.folder.clear();
                tab.kind = Kind::Normal;
                tab.loaded || active == Some(tab.id)
            });
            self.folders.retain(|item| item.id != folder);
            self.save();
            cx.notify();
            return;
        }
        for id in self.folder_members(folder) {
            self.close(id, window, cx);
        }
        self.folders.retain(|item| item.id != folder || self.tabs.iter().any(|tab| tab.folder == item.id));
        self.save();
        cx.notify();
    }

    /// Un onglet lâché sur l'en-tête d'un dossier y entre (en haut).
    pub(super) fn join_folder(&mut self, id: TabId, folder: &str) -> bool {
        let Some(first) = self.folder_members(folder).first().copied() else { return self.put_in_folder(id, folder) };
        self.move_tab(id, DropTarget::OnTab(first))
    }

    /// Déplace un dossier entier, ses onglets ensemble, devant la cible. Il ne
    /// change ni d'espace ni de type : ailleurs, il ne bouge pas.
    pub(super) fn move_folder(&mut self, folder: &str, target: DropTarget) -> bool {
        let Some(item) = self.folder(folder).cloned() else { return false };
        if item.kind == Kind::Pinned {
            return match target {
                DropTarget::OnTab(other) => match self.tab(other) {
                    Some(tab) if tab.is_mark() => {
                        let other = tab.folder.clone();
                        self.reorder_folder(folder, Some(&other))
                    }
                    Some(tab) if tab.kind == Kind::Pinned => self.reorder_folder(folder, None),
                    _ => false,
                },
                DropTarget::PinnedTop => self.reorder_folder(folder, None),
                _ => false,
            };
        }
        regroup(&mut self.tabs, &self.folders);
        let members = self.folder_members(folder);
        let before = match target {
            DropTarget::OnTab(other) => {
                let Some(other) = self.tab(other) else { return false };
                if other.kind != item.kind || other.space != item.space || other.folder == folder {
                    return false;
                }
                // Devant un dossier, c'est devant son premier onglet.
                if other.folder.is_empty() { Some(other.id) } else { self.folder_members(&other.folder).first().copied() }
            }
            DropTarget::PinnedTop | DropTarget::NormalTop => {
                let wanted = if target == DropTarget::PinnedTop { Kind::Pinned } else { Kind::Normal };
                if item.kind != wanted {
                    return false;
                }
                self.tabs.iter().find(|tab| tab.kind == wanted && tab.space == item.space && tab.folder != folder).map(|tab| tab.id)
            }
            DropTarget::NormalEnd => {
                if item.kind != Kind::Normal {
                    return false;
                }
                None
            }
            DropTarget::EssentialsEnd => return false,
        };
        let mut moved = Vec::new();
        let mut rest = Vec::new();
        for tab in self.tabs.drain(..) {
            if tab.folder == folder { moved.push(tab) } else { rest.push(tab) }
        }
        let at = before.and_then(|id| rest.iter().position(|tab| tab.id == id));
        let at = at.unwrap_or_else(|| {
            // À la fin des onglets de ce type dans cet espace (ou de la liste).
            rest.iter().rposition(|tab| tab.kind == item.kind && tab.space == item.space).map_or(rest.len(), |last| last + 1)
        });
        let count = members.len() + rest.len();
        rest.splice(at..at, moved);
        self.tabs = rest;
        debug_assert_eq!(self.tabs.len(), count);
        self.save();
        true
    }

    /// Un dossier lâché sur l'en-tête d'un autre.
    pub(super) fn move_folder_to(&mut self, folder: &str, other: &str) -> bool {
        match self.folder(folder).map(|item| item.kind) {
            Some(Kind::Pinned) => self.reorder_folder(folder, Some(other)),
            Some(_) => match self.folder_members(other).first().copied() {
                Some(first) => self.move_folder(folder, DropTarget::OnTab(first)),
                None => false,
            },
            None => false,
        }
    }

    /// Un dossier de favoris prend la place d'un autre (rien : la première).
    fn reorder_folder(&mut self, folder: &str, other: Option<&str>) -> bool {
        let moved = place_folder(&mut self.folders, folder, other);
        if moved {
            self.save();
        }
        moved
    }

    // ---------- renommer ----------

    pub(super) fn start_folder_rename(&mut self, folder: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(name) = self.folder(folder).map(label) else { return };
        self.tab_menu = None;
        self.tab_rename.id = None;
        self.tab_rename.folder = Some(folder.to_string());
        self.tab_rename.input.update(cx, |input, cx| input.set_text(&name, true, cx));
        let field = self.tab_rename.input.clone();
        self.focus_field(&field, window, cx);
        cx.notify();
    }

    pub(super) fn commit_folder_rename(&mut self, cx: &mut Context<Self>) {
        let Some(folder) = self.tab_rename.folder.take() else { return };
        let name = super::tab_rename::clean_name(self.tab_rename.input.read(cx).text());
        // (un nom vide garde l'ancien)
        if !name.is_empty() && let Some(item) = self.folders.iter_mut().find(|item| item.id == folder && label(item) != name) {
            item.name = name;
        }
        self.save();
        self.keyboard_to_page();
        cx.notify();
    }

    // ---------- affichage ----------

    /// Les lignes d'un type d'onglet dans un espace : les onglets, avec l'en-tête
    /// de chaque dossier devant ses membres (en retrait). `hide_inactive` : la
    /// liste est repliée, seul l'onglet affiché reste.
    pub(super) fn kind_rows(
        &self,
        kind: Kind,
        space: &str,
        slide: f32,
        hide_inactive: bool,
        group: usize,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut rows = Vec::new();
        let mut headed: HashSet<&str> = HashSet::new();
        let order = display_order(&self.tabs, &self.folders);
        let tabs = || order.iter().map(|index| &self.tabs[*index]).filter(|tab| tab.kind == kind && tab.space == space);
        // Les membres de chaque dossier, en un seul passage.
        let mut members: HashMap<&str, Vec<&Tab>> = HashMap::new();
        for tab in tabs().filter(|tab| !tab.folder.is_empty()) {
            members.entry(tab.folder.as_str()).or_default().push(tab);
        }
        let ghosts = |rows: &mut Vec<AnyElement>, tab: &Tab| {
            rows.extend(self.motion.ghosts_after(group, Some(tab.id)).map(|ghost| Self::ghost_row(ghost).into_any_element()));
        };
        for tab in tabs().filter(|tab| !tab.is_mark()) {
            if hide_inactive && self.active != Some(tab.id) {
                continue;
            }
            match if tab.folder.is_empty() { None } else { self.folder(&tab.folder) } {
                Some(folder) => {
                    if headed.insert(folder.id.as_str()) {
                        let members = members.get(folder.id.as_str()).map(Vec::as_slice).unwrap_or_default();
                        rows.push(self.folder_block(folder, members, slide, group, cx));
                    }
                }
                None => {
                    rows.push(self.moving_row(tab, slide, cx));
                    ghosts(&mut rows, tab);
                }
            }
        }
        if kind == Kind::Pinned {
            for folder in self.folders.iter().filter(|folder| folder.kind == kind && folder.space == space) {
                let members = members.get(folder.id.as_str()).map(Vec::as_slice).unwrap_or_default();
                if !hide_inactive {
                    rows.push(self.folder_block(folder, members, slide, group, cx));
                } else if let Some(tab) = members.iter().find(|tab| self.active == Some(tab.id)) {
                    rows.push(self.moving_row(tab, slide, cx));
                    ghosts(&mut rows, tab);
                }
            }
        }
        rows
    }

    /// Un dossier : son en-tête et ses onglets en retrait, sur un fond à sa couleur.
    fn folder_block(&self, folder: &SavedFolder, members: &[&Tab], slide: f32, group: usize, cx: &mut Context<Self>) -> AnyElement {
        let mut block = div().flex().flex_col().flex_none().gap(px(2.)).rounded(px(14.)).child(self.tidy_heading(&folder.id, self.folder_header(folder, members, cx)));
        if let Some(color) = space_color(&folder.color) {
            block = block.bg(rgba(color << 8 | 0x1e));
        }
        for tab in members {
            if folder.collapsed && self.active != Some(tab.id) {
                continue;
            }
            block = block
                .child(div().ml(px(14.)).child(self.moving_row(tab, slide, cx)))
                .children(self.motion.ghosts_after(group, Some(tab.id)).map(Self::ghost_row));
        }
        block.into_any_element()
    }

    fn folder_header(&self, folder: &SavedFolder, members: &[&Tab], cx: &mut Context<Self>) -> AnyElement {
        let count = members.len();
        let renaming = self.tab_rename.folder.as_deref() == Some(folder.id.as_str());
        let confirming = self.tab_rename.confirm.as_deref() == Some(folder.id.as_str());
        let (toggle, menu, join, place, fid) = (folder.id.clone(), folder.id.clone(), folder.id.clone(), folder.id.clone(), folder.id.clone());
        let (name, icon, color) = (label(folder), SharedString::from(glyph(folder)), space_color(&folder.color));
        let mut row = div()
            .id(SharedString::from(format!("folder-{}", folder.id)))
            .h(px(28.))
            .flex_none()
            .pl(px(10.))
            .pr(px(8.))
            .flex()
            .items_center()
            .gap(px(8.))
            .rounded(px(14.))
            .cursor_pointer()
            .text_size(px(12.))
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .text_color(rgb(th().dim))
            .hover(|style| style.bg(rgba(th().hover)).text_color(rgb(th().text)))
            .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| this.toggle_folder(&toggle, cx)))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| this.open_folder_menu(menu.clone(), event.position, window, cx)),
            )
            .on_drag(DraggedFolder { id: fid, name: name.clone().into(), icon: icon.clone(), color }, |dragged, _offset, _window, cx| {
                cx.new(|_| dragged.clone())
            })
            .drag_over::<DraggedTab>(|style, _, _, _| style.bg(rgba(0xffffff2e)))
            .drag_over::<DraggedFolder>(|style, _, _, _| style.bg(rgba(0xffffff2e)))
            .on_drop(cx.listener(move |this, dragged: &DraggedTab, _window, cx| {
                this.join_folder(dragged.id, &join);
                cx.notify();
            }))
            .on_drop(cx.listener(move |this, dragged: &DraggedFolder, _window, cx| {
                this.move_folder_to(&dragged.id, &place);
                cx.notify();
            }))
            .child(
                div()
                    .w(px(12.))
                    .font_family(ICONS)
                    .text_size(px(9.))
                    .child(if folder.collapsed { "\u{E76C}" } else { "\u{E70D}" }),
            )
            .child(
                div()
                    .font_family(icon_font(&icon))
                    .text_size(px(12.))
                    .when_some(color, |icon, color| icon.text_color(rgb(color)))
                    .child(icon),
            );
        if renaming {
            row = row.child(self.tab_rename_field());
        } else if confirming {
            let yes = folder.id.clone();
            let verb = if folder.kind == Kind::Pinned { t("Supprimer", "Delete") } else { t("Fermer", "Close") };
            let label = format!("{verb} {count} ?");
            let button = |id: &'static str, text: &'static str| {
                div()
                    .id(id)
                    .h(px(20.))
                    .px(px(8.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .rounded_full()
                    .bg(rgba(0xffffff1a))
                    .text_color(rgb(th().text))
                    .hover(|style| style.bg(rgba(0xffffff2e)))
                    .child(text)
            };
            row = row
                .child(div().flex_1().min_w_0().overflow_hidden().line_clamp(1).text_ellipsis().child(label))
                .child(button("folder-yes", t("Oui", "Yes")).on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    cx.stop_propagation();
                    this.close_folder(&yes, window, cx);
                })))
                .child(button("folder-no", t("Non", "No")).on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                    cx.stop_propagation();
                    this.tab_rename.confirm = None;
                    cx.notify();
                })));
        } else {
            row = row.child(div().flex_1().min_w_0().overflow_hidden().line_clamp(1).text_ellipsis().child(name));
            if folder.collapsed {
                row = row.child(div().flex_none().text_size(px(11.)).child(count.to_string()));
            }
        }
        row.into_any_element()
    }

    /// Essais : `folder-new` (l'onglet affiché), `folder-name:nom` (renomme le premier dossier),
    /// `folder-toggle`, `folder-dissolve`, `folder-close`, `folder-confirm`, `folder-leave`.
    pub(super) fn folders_dev(&mut self, action: &str, window: &mut Window, cx: &mut Context<Self>) {
        let (name, argument) = action.split_once(':').unwrap_or((action, ""));
        let first = self.folders.first().map(|folder| folder.id.clone());
        match (name, first) {
            ("folder-new", _) => {
                if let Some(id) = self.active {
                    self.new_folder_with(id, window, cx);
                }
            }
            ("folder-name", Some(folder)) => {
                self.start_folder_rename(&folder, window, cx);
                self.tab_rename.input.update(cx, |input, cx| input.set_text(argument, false, cx));
                self.commit_folder_rename(cx);
            }
            ("folder-toggle", Some(folder)) => self.toggle_folder(&folder, cx),
            ("folder-dissolve", Some(folder)) => self.dissolve_folder(&folder),
            ("folder-close", Some(folder)) => self.ask_close_folder(&folder, cx),
            ("folder-confirm", Some(folder)) => self.close_folder(&folder, window, cx),
            ("folder-leave", _) => {
                if let Some(id) = self.active {
                    self.leave_folder(id);
                }
            }
            _ => {}
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tab(id: TabId, space: &str, kind: Kind, folder: &str) -> Tab {
        Tab {
            id,
            space: space.to_string(),
            kind,
            title: format!("t{id}"),
            url: format!("https://e{id}.example/"),
            home: String::new(),
            icon: None,
            icon_file: None,
            loaded: false,
            loading: false,
            can_back: false,
            can_forward: false,
            uid: String::new(),
            name: String::new(),
            folder: folder.to_string(),
        }
    }

    fn folder(id: &str, space: &str, kind: Kind) -> SavedFolder {
        SavedFolder { id: id.to_string(), space: space.to_string(), kind, name: id.to_string(), color: String::new(), icon: String::new(), collapsed: false }
    }

    fn ids(tabs: &[Tab]) -> Vec<TabId> {
        tabs.iter().map(|tab| tab.id).collect()
    }

    #[test]
    fn members_are_shown_at_the_first_one_without_changing_the_shared_order() {
        let mut tabs = vec![
            tab(1, "a", Kind::Normal, "f"),
            tab(2, "a", Kind::Normal, ""),
            tab(3, "a", Kind::Normal, "f"),
            tab(4, "a", Kind::Normal, ""),
        ];
        let mut folders = vec![folder("f", "a", Kind::Normal)];
        normalize(&mut tabs, &mut folders);
        assert_eq!(ids(&tabs), vec![1, 2, 3, 4], "the order sent to the account stays");
        assert_eq!(folders.len(), 1);
        assert_eq!(display_order(&tabs, &folders), vec![0, 2, 1, 3]);
        regroup(&mut tabs, &folders);
        assert_eq!(ids(&tabs), vec![1, 3, 2, 4]);
        regroup(&mut tabs, &folders);
        assert_eq!(ids(&tabs), vec![1, 3, 2, 4], "idempotent");
    }

    #[test]
    fn bookmarks_come_last_in_the_order_of_their_folders_and_follow_them() {
        let mut tabs = vec![
            tab(1, "a", Kind::Pinned, "g"),
            tab(2, "a", Kind::Normal, ""),
            tab(3, "b", Kind::Pinned, "f"),
            tab(4, "a", Kind::Pinned, ""),
            tab(5, "a", Kind::Pinned, "g"),
        ];
        let mut folders = vec![folder("f", "a", Kind::Pinned), folder("g", "a", Kind::Pinned), folder("empty", "a", Kind::Pinned)];
        normalize(&mut tabs, &mut folders);
        assert_eq!(tabs[2].space, "a", "a bookmark follows its folder");
        assert_eq!(folders.len(), 3, "an empty bookmark folder stays");
        assert_eq!(display_order(&tabs, &folders), vec![1, 3, 2, 0, 4]);
    }

    #[test]
    fn a_dropped_folder_takes_the_place_of_the_other() {
        let mut folders = vec![folder("a", "s", Kind::Pinned), folder("x", "t", Kind::Pinned), folder("b", "s", Kind::Pinned), folder("c", "s", Kind::Pinned)];
        let order = |folders: &[SavedFolder]| folders.iter().filter(|item| item.space == "s").map(|item| item.id.clone()).collect::<String>();
        assert!(place_folder(&mut folders, "a", Some("b")));
        assert_eq!(order(&folders), "bac");
        assert!(place_folder(&mut folders, "c", None));
        assert_eq!(order(&folders), "cba");
        assert!(!place_folder(&mut folders, "c", None));
        assert!(!place_folder(&mut folders, "c", Some("x")), "not in another space");
        assert_eq!(folders.len(), 4);
    }

    #[test]
    fn wrong_memberships_are_undone_and_empty_folders_vanish_but_every_tab_stays() {
        let mut tabs = vec![
            tab(1, "a", Kind::Normal, "missing"),
            tab(2, "b", Kind::Normal, "f"),
            tab(3, "a", Kind::Pinned, "f"),
            tab(4, "a", Kind::Essential, "f"),
            tab(5, "a", Kind::Normal, "f"),
        ];
        let mut folders = vec![folder("f", "a", Kind::Normal), folder("f", "a", Kind::Normal), folder("empty", "a", Kind::Normal)];
        normalize(&mut tabs, &mut folders);
        assert_eq!(ids(&tabs), vec![1, 2, 3, 4, 5]);
        assert_eq!(tabs.iter().filter(|tab| !tab.folder.is_empty()).count(), 1);
        assert_eq!(tabs[4].folder, "f");
        assert_eq!(folders.len(), 1);
        assert_eq!(folders[0].id, "f");
    }

    #[test]
    fn a_tab_moved_to_another_space_by_the_sync_leaves_the_folder_without_being_lost_or_doubled() {
        let mut tabs = vec![tab(1, "a", Kind::Normal, "f"), tab(2, "a", Kind::Normal, "f")];
        let mut folders = vec![folder("f", "a", Kind::Normal)];
        tabs[1].space = "b".to_string();
        normalize(&mut tabs, &mut folders);
        assert_eq!(ids(&tabs), vec![1, 2]);
        assert_eq!(tabs[0].folder, "f");
        assert_eq!(tabs[1].folder, "");
        tabs[0].space = "b".to_string();
        normalize(&mut tabs, &mut folders);
        assert!(folders.is_empty());
        assert_eq!(ids(&tabs), vec![1, 2]);
    }

    #[test]
    fn a_session_from_before_folders_still_loads() {
        let old = r#"{"spaces":[],"tabs":[{"id":1,"kind":"normal","title":"T","url":"https://a.example/"}]}"#;
        let session: crate::store::Session = serde_json::from_str(old).unwrap();
        assert!(session.folders.is_empty());
        assert_eq!(session.tabs[0].folder, "");
        // et une session d'aujourd'hui lue par un code qui ignore les dossiers : les champs en trop ne gênent pas
        let today = r#"{"folders":[{"id":"f","space":"a","kind":"normal","name":"N","collapsed":true}],"tabs":[{"id":1,"kind":"normal","title":"T","url":"https://a.example/","folder":"f"}]}"#;
        let session: crate::store::Session = serde_json::from_str(today).unwrap();
        assert!(session.folders[0].collapsed);
        assert_eq!(session.tabs[0].folder, "f");
    }
}
