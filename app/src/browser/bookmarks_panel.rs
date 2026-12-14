//! La page Favoris (Ctrl+Maj+O) : un panneau par-dessus la page, sur le modèle
//! de l'historique. Les pages mises en favori, rangées par nom (ordre
//! alphabétique, sans tenir compte des majuscules), une recherche, et de quoi
//! ouvrir, renommer ou retirer un favori. Jamais dans une fenêtre privée :
//! elle n'écrit rien, ni sur le disque ni sur le compte.

use std::{collections::HashMap, ops::Range, sync::Arc, time::{Duration, Instant}};

use gpui::{
    div, img, prelude::*, px, rgb, rgba, uniform_list, AnyElement, Bounds, Context, Entity, MouseButton,
    Pixels, RenderImage, ScrollStrategy, SharedString, UniformListScrollHandle, Window,
};

use super::{bezier, Browser, Tip, ICONS};
use crate::{
    dev::t,
    engine::Cmd,
    keys::Command,
    settings::th,
    store,
    text_input::{InputChanged, TextInput},
};

/// Le panneau arrive en fondu, comme celui de l'historique.
const APPEAR: (f32, [f32; 4]) = (0.18, [0.25, 1.0, 0.5, 1.0]);
const ROW: f32 = 36.0;

pub(super) struct BookmarksPanel {
    pub(super) open: bool,
    opened: Instant,
    search: Entity<TextInput>,
    /// Le champ du nouveau nom, sur place dans la ligne.
    rename: Entity<TextInput>,
    /// L'adresse du favori en train d'être renommé.
    renaming: Option<String>,
    /// (adresse, nom) dans l'ordre affiché.
    rows: Vec<(String, String)>,
    /// Combien de favoris en tout (la recherche en montre une partie).
    total: usize,
    /// Ce pour quoi la liste a été calculée : (historique, recherche).
    stamp: Option<(u64, String)>,
    selected: Option<usize>,
    scroll: UniformListScrollHandle,
    /// Le dernier clic sur une croix ou un crayon : il ne doit pas aussi ouvrir la ligne.
    clicked: Option<Instant>,
}

impl BookmarksPanel {
    pub fn new(window: &mut Window, cx: &mut Context<Browser>) -> Self {
        let search = cx.new(|cx| TextInput::new(t("Rechercher dans les favoris", "Search bookmarks"), cx));
        cx.subscribe_in(&search, window, |this, _, _: &InputChanged, _, cx| {
            this.bookmarks_panel.selected = None;
            cx.notify();
        })
        .detach();
        let rename = cx.new(|cx| TextInput::new(t("Nom du favori", "Bookmark name"), cx));
        Self {
            open: false,
            opened: Instant::now(),
            search,
            rename,
            renaming: None,
            rows: Vec::new(),
            total: 0,
            stamp: None,
            selected: None,
            scroll: UniformListScrollHandle::new(),
            clicked: None,
        }
    }

    fn appearing(&self) -> (f32, bool) {
        let progress = (self.opened.elapsed().as_secs_f32() / APPEAR.0).min(1.0);
        (bezier(APPEAR.1, progress), progress < 1.0)
    }
}

/// Les favoris qui répondent à la recherche (tous les mots, dans le nom ou
/// l'adresse), rangés par nom sans tenir compte des majuscules.
fn arrange(all: Vec<(String, String)>, query: &str) -> Vec<(String, String)> {
    let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    let mut found: Vec<(String, String)> = all
        .into_iter()
        .filter(|(url, title)| {
            let haystack = format!("{} {}", url.to_lowercase(), title.to_lowercase());
            words.iter().all(|word| haystack.contains(word.as_str()))
        })
        .collect();
    let name = |url: &str, title: &str| if title.trim().is_empty() { url.to_lowercase() } else { title.to_lowercase() };
    found.sort_by(|a, b| name(&a.0, &a.1).cmp(&name(&b.0, &b.1)).then_with(|| a.0.cmp(&b.0)));
    found
}

impl Browser {
    // ---------- ouverture ----------

    pub(super) fn toggle_bookmarks_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.bookmarks_panel.open {
            return self.close_bookmarks_panel(cx);
        }
        if self.private {
            self.say(t("Favoris indisponibles en navigation privée", "Bookmarks are not available in a private window"));
            return;
        }
        self.bar = None;
        self.panel = None;
        self.tab_menu = None;
        self.downloads.open = false;
        self.history_panel.open = false;
        self.closed_panel.open = false;
        self.whats_new = None;
        let state = &mut self.bookmarks_panel;
        state.open = true;
        state.opened = Instant::now();
        state.selected = None;
        state.stamp = None;
        state.renaming = None;
        state.search.update(cx, |search, cx| search.set_text("", false, cx));
        let search = self.bookmarks_panel.search.clone();
        self.focus_field(&search, window, cx);
        cx.notify();
    }

    pub(super) fn close_bookmarks_panel(&mut self, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.bookmarks_panel.open) {
            self.bookmarks_panel.renaming = None;
            if let Some(id) = self.active {
                self.engine.send(Cmd::Focus { id });
            }
            cx.notify();
        }
    }

    pub(super) fn bookmarks_panel_moving(&self) -> bool {
        self.bookmarks_panel.open && self.bookmarks_panel.appearing().1
    }

    // ---------- la page affichée ----------

    /// La page de cet onglet est-elle un favori ?
    pub(super) fn tab_is_bookmark(&self, id: super::TabId) -> bool {
        self.tab(id).is_some_and(|tab| self.history.is_bookmark(&tab.url))
    }

    /// Met ou retire la page de cet onglet des favoris. Seules les pages du
    /// web (http, https) en sont : rien pour une page interne.
    pub(super) fn toggle_bookmark_tab(&mut self, id: super::TabId, cx: &mut Context<Self>) {
        if self.private {
            self.say(t("Favoris indisponibles en navigation privée", "Bookmarks are not available in a private window"));
            return;
        }
        let Some((url, title)) = self.tab(id).map(|tab| (tab.url.clone(), tab.title.clone())) else { return };
        if !store::is_web_address(&url, false) {
            self.say(t("Cette page ne peut pas être mise en favori", "This page can't be bookmarked"));
            return;
        }
        let name = if title.trim().is_empty() { store::display_host(&url).to_string() } else { title };
        if self.history.is_bookmark(&url) {
            self.bookmark_set(&url, "", false);
            self.say(t("Retiré des favoris", "Removed from bookmarks"));
        } else {
            self.bookmark_set(&url, &name, true);
            self.say(t("Ajouté aux favoris", "Added to bookmarks"));
        }
        cx.notify();
    }

    // ---------- la liste ----------

    fn bookmarks_refresh(&mut self, cx: &mut Context<Self>) {
        let query = self.bookmarks_panel.search.read(cx).text().trim().to_string();
        let stamp = (self.history.generation(), query);
        if self.bookmarks_panel.stamp.as_ref() == Some(&stamp) {
            return;
        }
        let all = self.history.bookmarks();
        let total = all.len();
        let rows = arrange(all, &stamp.1);
        let state = &mut self.bookmarks_panel;
        state.total = total;
        state.selected = state.selected.filter(|&ix| ix < rows.len());
        state.rows = rows;
        state.stamp = Some(stamp);
    }

    fn bookmarks_target(&self) -> Option<String> {
        let ix = self.bookmarks_panel.selected.unwrap_or(0);
        self.bookmarks_panel.rows.get(ix).map(|(url, _)| url.clone())
    }

    fn bookmarks_step(&mut self, down: bool, cx: &mut Context<Self>) {
        self.bookmarks_refresh(cx);
        let count = self.bookmarks_panel.rows.len();
        if count == 0 {
            return;
        }
        let next = match self.bookmarks_panel.selected {
            None => 0,
            Some(ix) if down => (ix + 1).min(count - 1),
            Some(ix) => ix.saturating_sub(1),
        };
        self.bookmarks_panel.selected = Some(next);
        self.bookmarks_panel.scroll.scroll_to_item(next, ScrollStrategy::Center);
        cx.notify();
    }

    /// Les touches du panneau ouvert. Rend vrai si elle est prise.
    pub(super) fn bookmarks_key(&mut self, key: &str, control: bool, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let renaming = self.bookmarks_panel.renaming.is_some();
        match key {
            "escape" => {
                // (d'abord le renommage, ensuite le panneau)
                if renaming {
                    self.bookmarks_cancel_rename(window, cx);
                } else {
                    self.close_bookmarks_panel(cx);
                }
                true
            }
            "enter" if renaming => {
                self.bookmarks_commit_rename(window, cx);
                true
            }
            "enter" => {
                self.bookmarks_refresh(cx);
                if let Some(url) = self.bookmarks_target() {
                    self.bookmarks_activate(url, control, window, cx);
                }
                true
            }
            "down" if !renaming => {
                self.bookmarks_step(true, cx);
                true
            }
            "up" if !renaming => {
                self.bookmarks_step(false, cx);
                true
            }
            "f2" if !renaming => {
                self.bookmarks_refresh(cx);
                if let Some(url) = self.bookmarks_target() {
                    self.bookmarks_start_rename(url, window, cx);
                }
                true
            }
            _ => false,
        }
    }

    // ---------- actions ----------

    fn bookmarks_activate(&mut self, url: String, background: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !store::is_web_address(&url, false) {
            return;
        }
        if background {
            self.open_background(url, cx);
        } else {
            self.close_bookmarks_panel(cx);
            self.open(url, window, cx);
        }
        cx.notify();
    }

    fn bookmarks_remove(&mut self, url: &str, cx: &mut Context<Self>) {
        self.bookmark_set(url, "", false);
        self.bookmarks_panel.clicked = Some(Instant::now());
        cx.notify();
    }

    fn bookmarks_start_rename(&mut self, url: String, window: &mut Window, cx: &mut Context<Self>) {
        let current = self.bookmarks_panel.rows.iter().find(|(known, _)| *known == url).map(|(_, title)| title.clone()).unwrap_or_default();
        self.bookmarks_panel.clicked = Some(Instant::now());
        self.bookmarks_panel.renaming = Some(url);
        self.bookmarks_panel.rename.update(cx, |input, cx| input.set_text(&current, true, cx));
        let field = self.bookmarks_panel.rename.clone();
        self.focus_field(&field, window, cx);
        cx.notify();
    }

    /// Entrée : le nouveau nom. Un nom vide ne change rien (le favori garde le sien).
    fn bookmarks_commit_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let typed = self.bookmarks_panel.rename.read(cx).text().to_string();
        if let Some(url) = self.bookmarks_panel.renaming.take() {
            self.history.rename_bookmark(&url, &typed);
            self.history.save_if_dirty();
        }
        let search = self.bookmarks_panel.search.clone();
        self.focus_field(&search, window, cx);
        cx.notify();
    }

    fn bookmarks_cancel_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.bookmarks_panel.renaming = None;
        let search = self.bookmarks_panel.search.clone();
        self.focus_field(&search, window, cx);
        cx.notify();
    }

    /// Les actions d'essai (`VELA_DEV_ACTIONS`) : `marks`, `marks-search:x`,
    /// `marks-rename:nom` (le favori choisi), `marks-remove`, `marks-down`, `star`.
    pub(super) fn bookmarks_dev(&mut self, action: &str, window: &mut Window, cx: &mut Context<Self>) {
        let (name, argument) = action.split_once(':').unwrap_or((action, ""));
        match name {
            "star" => {
                if let Some(id) = self.active {
                    self.toggle_bookmark_tab(id, cx);
                }
            }
            "marks" if !self.bookmarks_panel.open => self.toggle_bookmarks_panel(window, cx),
            "marks-search" => {
                if !self.bookmarks_panel.open {
                    self.toggle_bookmarks_panel(window, cx);
                }
                self.bookmarks_panel.search.update(cx, |search, cx| search.set_text(argument, false, cx));
                self.bookmarks_panel.selected = None;
            }
            "marks-down" => self.bookmarks_step(true, cx),
            "marks-remove" => {
                self.bookmarks_refresh(cx);
                if let Some(url) = self.bookmarks_target() {
                    self.bookmarks_remove(&url, cx);
                }
            }
            "marks-rename" => {
                self.bookmarks_refresh(cx);
                if let Some(url) = self.bookmarks_target() {
                    self.bookmarks_start_rename(url, window, cx);
                    self.bookmarks_panel.rename.update(cx, |input, cx| input.set_text(argument, false, cx));
                }
            }
            "marks-validate" => self.bookmarks_commit_rename(window, cx),
            "marks-cancel" => self.bookmarks_cancel_rename(window, cx),
            _ => {}
        }
        cx.notify();
    }

    // ---------- dessin ----------

    pub(super) fn bookmarks_bounds(view: gpui::Size<Pixels>) -> Bounds<Pixels> {
        Self::panel_bounds(view)
    }

    fn bookmarks_icons(&self) -> HashMap<String, Arc<RenderImage>> {
        let mut icons = HashMap::new();
        for tab in &self.tabs {
            if let Some(icon) = &tab.icon {
                icons.entry(store::display_host(&tab.url).to_string()).or_insert_with(|| icon.clone());
            }
        }
        icons
    }

    fn bookmarks_row(&self, ix: usize, icons: &HashMap<String, Arc<RenderImage>>, cx: &mut Context<Self>) -> AnyElement {
        let Some((url, title)) = self.bookmarks_panel.rows.get(ix) else {
            return div().h(px(ROW)).into_any_element();
        };
        let selected = self.bookmarks_panel.selected == Some(ix);
        let renaming = self.bookmarks_panel.renaming.as_deref() == Some(url.as_str());
        let host = store::display_host(url).to_string();
        let name = if title.trim().is_empty() { url.clone() } else { title.clone() };
        let group = SharedString::from(format!("bookmark-row-{ix}"));
        let icon = match icons.get(&host) {
            Some(icon) => img(icon.clone()).size(px(16.)).rounded(px(3.)).into_any_element(),
            None => div()
                .size(px(16.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(5.))
                .bg(rgba(0xffffff1f))
                .text_size(px(10.))
                .text_color(rgb(th().text))
                .child(host.chars().next().unwrap_or('•').to_uppercase().to_string())
                .into_any_element(),
        };
        let (open_url, background_url, remove_url, rename_url) = (url.clone(), url.clone(), url.clone(), url.clone());
        let small_button = |id: &'static str, glyph: &'static str, tip: &'static str, tip_en: &'static str| {
            div()
                .id((id, ix))
                .size(px(24.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(7.))
                .font_family(ICONS)
                .text_size(px(10.))
                .text_color(rgb(th().dim))
                .when(!selected, |button| button.invisible().group_hover(group.clone(), |style| style.visible()))
                .hover(|style| style.bg(rgba(0xffffff1c)).text_color(rgb(th().text)))
                .tooltip(move |_window, cx| cx.new(|_| Tip(t(tip, tip_en).into())).into())
                .child(glyph)
        };
        div()
            .id(("bookmark-row", ix))
            .group(group.clone())
            .w_full()
            .h(px(ROW))
            .px(px(12.))
            .flex()
            .items_center()
            .gap(px(12.))
            .rounded(px(10.))
            .cursor_pointer()
            .when(selected, |row| row.bg(rgba(th().hover)))
            .hover(|style| style.bg(rgba(th().hover)))
            .on_click(cx.listener(move |this, event: &gpui::ClickEvent, window, cx| {
                // (le clic sur un bouton de la ligne, ou pendant un renommage, ne l'ouvre pas)
                if this.bookmarks_panel.renaming.is_some() || this.bookmarks_panel.clicked.is_some_and(|at| at.elapsed() < Duration::from_millis(250)) {
                    return;
                }
                let background = event.modifiers().control;
                this.bookmarks_activate(open_url.clone(), background, window, cx);
            }))
            .on_mouse_up(
                MouseButton::Middle,
                cx.listener(move |this, _, window, cx| this.bookmarks_activate(background_url.clone(), true, window, cx)),
            )
            .child(div().size(px(16.)).flex_none().child(icon))
            .child(if renaming {
                // Le nom se change sur place : Entrée valide, Échap annule.
                div()
                    .flex_1()
                    .min_w_0()
                    .h(px(26.))
                    .px(px(8.))
                    .flex()
                    .items_center()
                    .rounded(px(7.))
                    .bg(rgba(0xffffff12))
                    .border_1()
                    .border_color(rgba(th().stroke))
                    .text_size(px(13.))
                    .child(self.bookmarks_panel.rename.clone())
                    .into_any_element()
            } else {
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .flex()
                    .items_baseline()
                    .gap(px(10.))
                    // (`line_clamp` et non `truncate` : gpui garde la première mesure d'un
                    // texte sans retour à la ligne, et les « … » n'arrivent jamais)
                    .child(div().flex_1().min_w_0().overflow_hidden().line_clamp(1).text_ellipsis().text_size(px(13.)).child(name))
                    .child(
                        div()
                            .min_w_0()
                            .max_w(px(190.))
                            .flex_none()
                            .overflow_hidden()
                            .line_clamp(1)
                            .text_ellipsis()
                            .text_size(px(11.5))
                            .text_color(rgba(th().faint))
                            .child(host),
                    )
                    .into_any_element()
            })
            .child(small_button("bookmark-rename", "\u{E70F}", "Renommer", "Rename").on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                this.bookmarks_start_rename(rename_url.clone(), window, cx);
            })))
            .child(small_button("bookmark-remove", "\u{E711}", "Retirer des favoris", "Remove from bookmarks").on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.bookmarks_remove(&remove_url, cx);
            })))
            .into_any_element()
    }

    pub(super) fn bookmarks_panel(&mut self, bounds: Bounds<Pixels>, cx: &mut Context<Self>) -> AnyElement {
        self.bookmarks_refresh(cx);
        let (opacity, _) = self.bookmarks_panel.appearing();
        let (total, count) = (self.bookmarks_panel.total, self.bookmarks_panel.rows.len());

        let header = div()
            .h(px(58.))
            .flex_none()
            .pl(px(22.))
            .pr(px(14.))
            .flex()
            .items_center()
            .gap(px(8.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .line_clamp(1)
                    .text_ellipsis()
                    .text_size(px(15.))
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .child(t("Favoris", "Bookmarks")),
            )
            .child(self.field("bookmarks-search", &self.bookmarks_panel.search, 220., cx))
            .child(
                div()
                    .id("bookmarks-close")
                    .size(px(28.))
                    .ml(px(4.))
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .rounded(px(8.))
                    .font_family(ICONS)
                    .text_size(px(10.))
                    .text_color(rgb(th().dim))
                    .cursor_pointer()
                    .hover(|style| style.bg(rgba(th().hover)).text_color(rgb(th().text)))
                    .on_click(cx.listener(|this, _, _, cx| this.close_bookmarks_panel(cx)))
                    .child("\u{E8BB}"),
            );

        let content = if count == 0 {
            let (title, hint) = if total == 0 {
                (
                    t("Pas encore de favoris", "No bookmarks yet"),
                    t(
                        "Cliquez sur l'étoile à côté de l'adresse, ou Ctrl+Maj+D, pour garder une page ici.",
                        "Click the star next to the address, or press Ctrl+Shift+D, to keep a page here.",
                    ),
                )
            } else {
                (t("Aucun résultat", "No results"), t("Aucun favori ne correspond à cette recherche.", "No bookmark matches that search."))
            };
            div()
                .flex_1()
                .min_h_0()
                .px(px(30.))
                .pb(px(40.))
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(6.))
                .child(div().mb(px(10.)).font_family(ICONS).text_size(px(26.)).text_color(rgba(th().faint)).child("\u{E734}"))
                .child(div().text_size(px(14.)).child(title))
                .child(div().max_w(px(380.)).text_center().text_size(px(12.)).text_color(rgb(th().dim)).child(hint))
                .into_any_element()
        } else {
            div()
                .flex_1()
                .min_h_0()
                .px(px(12.))
                .pb(px(12.))
                .child(
                    uniform_list(
                        "bookmarks-list",
                        count,
                        cx.processor(|this, range: Range<usize>, _window, cx| {
                            let icons = this.bookmarks_icons();
                            range.map(|ix| this.bookmarks_row(ix, &icons, cx)).collect::<Vec<_>>()
                        }),
                    )
                    .track_scroll(self.bookmarks_panel.scroll.clone())
                    .size_full(),
                )
                .into_any_element()
        };

        let footer = (count > 0).then(|| {
            let text = if count == total {
                format!("{count} {}", t("favoris", "bookmarks"))
            } else {
                format!("{count} {} {total}", t("sur", "of"))
            };
            div()
                .h(px(30.))
                .flex_none()
                .px(px(22.))
                .flex()
                .items_center()
                .border_t_1()
                .border_color(rgba(th().stroke))
                .text_size(px(11.5))
                .text_color(rgb(th().dim))
                .child(text)
        });

        div()
            .absolute()
            .left(bounds.origin.x)
            .top(bounds.origin.y)
            .w(bounds.size.width)
            .h(bounds.size.height)
            .rounded(px(16.))
            .bg(rgb(th().panel))
            .border_1()
            .border_color(rgba(th().stroke))
            .shadow_lg()
            .overflow_hidden()
            .child(div().size_full().flex().flex_col().opacity(opacity).child(header).child(content).children(footer))
            .into_any_element()
    }

    /// Le bouton de la barre latérale : à côté de l'historique.
    pub(super) fn bookmarks_button(&self, cx: &mut Context<Self>) -> AnyElement {
        div()
            .id("bookmarks")
            .size(px(28.))
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .rounded(px(8.))
            .font_family(ICONS)
            .text_size(px(13.))
            .text_color(if self.bookmarks_panel.open { rgb(th().text) } else { rgb(th().dim) })
            .cursor_pointer()
            .hover(|style| style.bg(rgba(th().hover)).text_color(rgb(th().text)))
            .tooltip(|_window, cx| cx.new(|_| Tip(t("Favoris (Ctrl+Maj+O)", "Bookmarks (Ctrl+Shift+O)").into())).into())
            .on_click(cx.listener(|this, _, window, cx| this.run(Command::Bookmarks, window, cx)))
            .child("\u{E728}")
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mark(url: &str, title: &str) -> (String, String) {
        (url.to_string(), title.to_string())
    }

    #[test]
    fn bookmarks_are_ordered_by_name_without_regard_to_case() {
        let all = vec![mark("https://z.example/", "banane"), mark("https://a.example/", "Cerise"), mark("https://m.example/", "Abricot"), mark("https://b.example/", "")];
        let rows = arrange(all, "");
        let names: Vec<&str> = rows.iter().map(|(url, _)| url.as_str()).collect();
        // (sans nom, l'adresse en tient lieu)
        assert_eq!(names, vec!["https://m.example/", "https://z.example/", "https://a.example/", "https://b.example/"]);
    }

    #[test]
    fn the_search_needs_every_word_in_the_name_or_the_address() {
        let all = vec![mark("https://a.example/recette", "Tarte aux pommes"), mark("https://b.example/", "Tarte au citron")];
        assert_eq!(arrange(all.clone(), "tarte pommes").len(), 1);
        assert_eq!(arrange(all.clone(), "TARTE").len(), 2);
        assert_eq!(arrange(all.clone(), "recette").len(), 1);
        assert!(arrange(all, "poire").is_empty());
    }
}
