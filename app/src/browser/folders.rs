//! Dossiers d'onglets : un seul niveau, dans un espace, pour des onglets
//! épinglés ou ordinaires. L'appartenance est portée par l'onglet (`folder`),
//! les dossiers eux-mêmes par `Browser::folders`. Tout reste local : la synchro
//! des onglets n'en sait rien, un onglet reçu ou déplacé par elle arrive hors
//! dossier. Rien ici ne retire un onglet sans qu'on l'ait demandé : `normalize`
//! ne fait que défaire des appartenances devenues fausses.

use std::collections::HashSet;

use gpui::{div, prelude::*, px, rgb, rgba, AnyElement, ClickEvent, Context, MouseButton, MouseDownEvent, SharedString, Window};

use super::{Browser, DraggedTab, DropTarget, Kind, Tab, TabId, ICONS};
use crate::{dev::t, settings::th, store::SavedFolder};

/// Un dossier qu'on fait glisser.
#[derive(Clone)]
pub(super) struct DraggedFolder {
    pub(super) id: String,
    pub(super) name: SharedString,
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
            .child(div().font_family(ICONS).text_size(px(12.)).child("\u{E8B7}"))
            .child(div().flex_1().min_w_0().overflow_hidden().line_clamp(1).text_ellipsis().child(self.name.clone()))
    }
}

/// Remet les dossiers d'aplomb sans jamais retirer un onglet : une appartenance
/// à un dossier absent, d'un autre espace ou d'un autre type est défaite ; un
/// dossier vide disparaît. L'ordre des onglets n'est pas touché : il est partagé
/// avec le compte, et deux ordinateurs aux dossiers différents se le
/// renverraient sans fin.
pub(super) fn normalize(tabs: &mut [Tab], folders: &mut Vec<SavedFolder>) {
    let mut seen = HashSet::new();
    folders.retain(|folder| !folder.id.is_empty() && folder.kind != Kind::Essential && seen.insert(folder.id.clone()));
    for tab in tabs.iter_mut() {
        if tab.folder.is_empty() {
            continue;
        }
        let fits = tab.kind != Kind::Essential
            && folders.iter().any(|folder| folder.id == tab.folder && folder.space == tab.space && folder.kind == tab.kind);
        if !fits {
            tab.folder.clear();
        }
    }
    folders.retain(|folder| tabs.iter().any(|tab| tab.folder == folder.id));
}

/// Les rangs des onglets dans l'ordre où la barre les montre : les membres d'un
/// dossier côte à côte, à la place du premier. Chaque rang y est une fois.
pub(super) fn display_order(tabs: &[Tab]) -> Vec<usize> {
    let mut order = Vec::with_capacity(tabs.len());
    let mut placed = vec![false; tabs.len()];
    for first in 0..tabs.len() {
        if placed[first] {
            continue;
        }
        placed[first] = true;
        order.push(first);
        if !tabs[first].folder.is_empty() {
            for other in first + 1..tabs.len() {
                if !placed[other] && tabs[other].folder == tabs[first].folder {
                    placed[other] = true;
                    order.push(other);
                }
            }
        }
    }
    order
}

/// Aligne l'ordre réel sur l'ordre affiché, avant un déplacement fait à la main.
pub(super) fn regroup(tabs: &mut Vec<Tab>) {
    let order = display_order(tabs);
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

impl Browser {
    fn folder(&self, id: &str) -> Option<&SavedFolder> {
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
        let mut number = crate::store::now();
        let folder_id = loop {
            let candidate = format!("{number:x}{id:x}");
            if self.folder(&candidate).is_none() {
                break candidate;
            }
            number += 1;
        };
        self.folders.push(SavedFolder {
            id: folder_id.clone(),
            space,
            kind,
            name: t("Nouveau dossier", "New folder").to_string(),
            collapsed: false,
        });
        if let Some(tab) = self.tab_mut(id) {
            tab.folder = folder_id.clone();
        }
        self.save();
        self.start_folder_rename(&folder_id, window, cx);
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

    /// Défait le dossier ; ses onglets restent, à la même place.
    pub(super) fn dissolve_folder(&mut self, folder: &str) {
        for tab in self.tabs.iter_mut().filter(|tab| tab.folder == folder) {
            tab.folder.clear();
        }
        self.folders.retain(|item| item.id != folder);
        self.tab_rename.confirm = None;
        self.save();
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
        self.tab_rename.confirm = Some(folder.to_string());
        cx.notify();
    }

    pub(super) fn close_folder(&mut self, folder: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.tab_rename.confirm = None;
        for id in self.folder_members(folder) {
            self.close(id, window, cx);
        }
        self.folders.retain(|item| item.id != folder || self.tabs.iter().any(|tab| tab.folder == item.id));
        self.save();
        cx.notify();
    }

    /// Un onglet lâché sur l'en-tête d'un dossier y entre (en haut).
    pub(super) fn join_folder(&mut self, id: TabId, folder: &str) -> bool {
        let Some(first) = self.folder_members(folder).first().copied() else { return false };
        self.move_tab(id, DropTarget::OnTab(first))
    }

    /// Déplace un dossier entier, ses onglets ensemble, devant la cible. Il ne
    /// change ni d'espace ni de type : ailleurs, il ne bouge pas.
    pub(super) fn move_folder(&mut self, folder: &str, target: DropTarget) -> bool {
        let Some(item) = self.folder(folder).cloned() else { return false };
        regroup(&mut self.tabs);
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

    // ---------- renommer ----------

    pub(super) fn start_folder_rename(&mut self, folder: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(name) = self.folder(folder).map(|item| item.name.clone()) else { return };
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
        if !name.is_empty() && let Some(item) = self.folders.iter_mut().find(|item| item.id == folder) {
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
        let order = display_order(&self.tabs);
        for tab in order.iter().map(|index| &self.tabs[*index]).filter(|tab| tab.kind == kind && tab.space == space) {
            if hide_inactive && self.active != Some(tab.id) {
                continue;
            }
            let folder = if tab.folder.is_empty() { None } else { self.folder(&tab.folder) };
            match folder {
                Some(folder) => {
                    if !hide_inactive && headed.insert(folder.id.as_str()) {
                        rows.push(self.folder_header(folder, cx));
                    }
                    if folder.collapsed && self.active != Some(tab.id) {
                        continue;
                    }
                    rows.push(div().ml(px(14.)).child(self.moving_row(tab, slide, cx)).into_any_element());
                }
                None => rows.push(self.moving_row(tab, slide, cx)),
            }
            rows.extend(self.motion.ghosts_after(group, Some(tab.id)).map(|ghost| Self::ghost_row(ghost).into_any_element()));
        }
        rows
    }

    fn folder_header(&self, folder: &SavedFolder, cx: &mut Context<Self>) -> AnyElement {
        let members = self.folder_members(&folder.id);
        let first = members.first().copied().unwrap_or_default();
        let count = members.len();
        let renaming = self.tab_rename.folder.as_deref() == Some(folder.id.as_str());
        let confirming = self.tab_rename.confirm.as_deref() == Some(folder.id.as_str());
        let (toggle, menu, join, fid, name) = (folder.id.clone(), first, folder.id.clone(), folder.id.clone(), folder.name.clone());
        let mut row = div()
            .id(SharedString::from(format!("folder-{}", folder.id)))
            .h(px(28.))
            .flex_none()
            .pl(px(10.))
            .pr(px(8.))
            .flex()
            .items_center()
            .gap(px(8.))
            .rounded(px(8.))
            .cursor_pointer()
            .text_size(px(12.))
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .text_color(rgb(th().dim))
            .hover(|style| style.bg(rgba(th().hover)).text_color(rgb(th().text)))
            .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| this.toggle_folder(&toggle, cx)))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| this.open_tab_menu(menu, event.position, window, cx)),
            )
            .on_drag(DraggedFolder { id: fid, name: name.clone().into() }, |dragged, _offset, _window, cx| {
                cx.new(|_| dragged.clone())
            })
            .drag_over::<DraggedTab>(|style, _, _, _| style.bg(rgba(0xffffff2e)))
            .drag_over::<DraggedFolder>(|style, _, _, _| style.bg(rgba(0xffffff2e)))
            .on_drop(cx.listener(move |this, dragged: &DraggedTab, _window, cx| {
                this.join_folder(dragged.id, &join);
                cx.notify();
            }))
            .on_drop(cx.listener(move |this, dragged: &DraggedFolder, _window, cx| {
                this.move_folder(&dragged.id, DropTarget::OnTab(menu));
                cx.notify();
            }))
            .child(
                div()
                    .w(px(12.))
                    .font_family(ICONS)
                    .text_size(px(9.))
                    .child(if folder.collapsed { "\u{E76C}" } else { "\u{E70D}" }),
            )
            .child(div().font_family(ICONS).text_size(px(12.)).child("\u{E8B7}"));
        if renaming {
            row = row.child(self.tab_rename_field());
        } else if confirming {
            let yes = folder.id.clone();
            let label = format!("{} {count} ?", t("Fermer", "Close"));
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
    #[cfg(feature = "dev-tools")]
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
        SavedFolder { id: id.to_string(), space: space.to_string(), kind, name: id.to_string(), collapsed: false }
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
        assert_eq!(display_order(&tabs), vec![0, 2, 1, 3]);
        regroup(&mut tabs);
        assert_eq!(ids(&tabs), vec![1, 3, 2, 4]);
        regroup(&mut tabs);
        assert_eq!(ids(&tabs), vec![1, 3, 2, 4], "idempotent");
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
