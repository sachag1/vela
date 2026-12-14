//! Les onglets fermés récemment (palette : « Onglets fermés récemment ») : un
//! panneau sur le modèle des favoris. Vingt-cinq au plus, gardés dans un
//! fichier pour survivre à un redémarrage, jamais dans une fenêtre privée, et
//! effacés avec l'historique de la même période.

use std::{fs, ops::Range, time::Instant};

use gpui::{div, prelude::*, px, rgb, rgba, uniform_list, AnyElement, Bounds, Context, Pixels, ScrollStrategy, UniformListScrollHandle, Window};
use serde::{Deserialize, Serialize};

use super::{bezier, Browser, ICONS};
use crate::{dev::t, settings::th, store};

const APPEAR: (f32, [f32; 4]) = (0.18, [0.25, 1.0, 0.5, 1.0]);
const ROW: f32 = 36.0;
/// Combien d'onglets fermés on garde.
pub(super) const LIMIT: usize = 25;

/// Un onglet fermé : de quoi le rouvrir dans son espace.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(super) struct ClosedTab {
    pub url: String,
    pub title: String,
    pub space: String,
    /// Quand (secondes depuis 1970), pour l'affichage et pour l'effacement par période.
    #[serde(default)]
    pub at: u64,
}

pub(super) struct ClosedPanel {
    pub(super) open: bool,
    opened: Instant,
    selected: Option<usize>,
    scroll: UniformListScrollHandle,
}

impl ClosedPanel {
    pub fn new() -> Self {
        Self { open: false, opened: Instant::now(), selected: None, scroll: UniformListScrollHandle::new() }
    }

    fn appearing(&self) -> (f32, bool) {
        let progress = (self.opened.elapsed().as_secs_f32() / APPEAR.0).min(1.0);
        (bezier(APPEAR.1, progress), progress < 1.0)
    }
}

fn file() -> std::path::PathBuf {
    store::data_dir().join("closed-tabs.json")
}

/// La liste gardée sur le disque (vide si absente, illisible ou en fenêtre privée).
/// Seules les adresses du web sont reprises : le fichier n'est pas une source sûre.
pub(super) fn load(private: bool) -> Vec<ClosedTab> {
    if private {
        return Vec::new();
    }
    let Ok(text) = fs::read_to_string(file()) else { return Vec::new() };
    let mut tabs: Vec<ClosedTab> = serde_json::from_str(&text).unwrap_or_default();
    tabs.retain(|tab| store::is_web_address(&tab.url, false));
    tabs.truncate(LIMIT);
    tabs
}

/// Ajoute un onglet fermé en tête (le plus récent d'abord), sans doublon d'adresse.
pub(super) fn push(list: &mut Vec<ClosedTab>, tab: ClosedTab) {
    if !store::is_web_address(&tab.url, false) {
        return;
    }
    list.retain(|known| known.url != tab.url);
    list.insert(0, tab);
    list.truncate(LIMIT);
}

/// Retire ceux fermés à partir de cet instant (l'effacement de l'historique d'une période).
pub(super) fn forget_since(list: &mut Vec<ClosedTab>, since: u64) {
    list.retain(|tab| tab.at < since);
}

/// « à l'instant », « il y a 3 min ».
fn ago(seconds: u64) -> String {
    let (count, french, english) = match seconds {
        0..60 => return t("à l'instant", "just now").to_string(),
        60..3600 => (seconds / 60, "min", "min"),
        3600..172_800 => (seconds / 3600, "h", "h"),
        _ => (seconds / 86_400, "j", "d"),
    };
    format!("{}{count} {}{}", t("il y a ", ""), t(french, english), t("", " ago"))
}

impl Browser {
    /// Écrit la liste (rien en fenêtre privée).
    pub(super) fn closed_save(&self) {
        if self.private {
            return;
        }
        let _ = fs::create_dir_all(store::data_dir());
        if self.closed.is_empty() {
            let _ = fs::remove_file(file());
            return;
        }
        if let Ok(text) = serde_json::to_string(&self.closed) {
            let temporary = file().with_extension("json.tmp");
            if fs::write(&temporary, text).is_ok() {
                let _ = fs::rename(&temporary, file());
            }
        }
    }

    pub(super) fn toggle_closed_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.closed_panel.open {
            return self.close_closed_panel(cx);
        }
        self.capture_yield(cx);
        self.bar = None;
        self.panel = None;
        self.tab_menu = None;
        self.downloads.open = false;
        self.history_panel.open = false;
        self.bookmarks_panel.open = false;
        self.whats_new = None;
        let _ = window;
        self.closed_panel.open = true;
        self.closed_panel.opened = Instant::now();
        self.closed_panel.selected = None;
        cx.notify();
    }

    pub(super) fn close_closed_panel(&mut self, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.closed_panel.open) {
            if let Some(id) = self.active {
                self.engine.send(crate::engine::Cmd::Focus { id });
            }
            cx.notify();
        }
    }

    pub(super) fn closed_panel_moving(&self) -> bool {
        self.closed_panel.open && self.closed_panel.appearing().1
    }

    /// Rouvre l'onglet fermé à cette place de la liste, dans son espace.
    pub(super) fn reopen_closed(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if index >= self.closed.len() {
            return;
        }
        let tab = self.closed.remove(index);
        self.closed_save();
        if let Some(position) = self.spaces.iter().position(|space| space.id == tab.space) {
            self.current_space = position;
        }
        self.open(tab.url, window, cx);
    }

    pub(super) fn closed_key(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let count = self.closed.len();
        match key {
            "escape" => {
                self.close_closed_panel(cx);
                true
            }
            "enter" => {
                let index = self.closed_panel.selected.unwrap_or(0);
                self.close_closed_panel(cx);
                self.reopen_closed(index, window, cx);
                true
            }
            "down" | "up" if count > 0 => {
                let next = match self.closed_panel.selected {
                    None => 0,
                    Some(ix) if key == "down" => (ix + 1).min(count - 1),
                    Some(ix) => ix.saturating_sub(1),
                };
                self.closed_panel.selected = Some(next);
                self.closed_panel.scroll.scroll_to_item(next, ScrollStrategy::Center);
                cx.notify();
                true
            }
            _ => false,
        }
    }

    /// Actions d'essai : `closed` (ouvre), `closed-reopen:N` (rouvre le N-ième).
    pub(super) fn closed_dev(&mut self, action: &str, window: &mut Window, cx: &mut Context<Self>) {
        let (name, argument) = action.split_once(':').unwrap_or((action, ""));
        match name {
            "closed" if !self.closed_panel.open => self.toggle_closed_panel(window, cx),
            "closed-reopen" => {
                self.close_closed_panel(cx);
                self.reopen_closed(argument.parse().unwrap_or(0), window, cx);
            }
            _ => {}
        }
        cx.notify();
    }

    pub(super) fn closed_bounds(view: gpui::Size<Pixels>) -> Bounds<Pixels> {
        Self::panel_bounds(view)
    }

    fn closed_row(&self, ix: usize, cx: &mut Context<Self>) -> AnyElement {
        let Some(tab) = self.closed.get(ix) else { return div().h(px(ROW)).into_any_element() };
        let selected = self.closed_panel.selected == Some(ix);
        let host = store::display_host(&tab.url).to_string();
        let name = if tab.title.trim().is_empty() { host.clone() } else { tab.title.clone() };
        let when = if tab.at == 0 { String::new() } else { ago(store::now().saturating_sub(tab.at)) };
        div()
            .id(("closed-row", ix))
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
            .on_click(cx.listener(move |this, _, window, cx| {
                this.close_closed_panel(cx);
                this.reopen_closed(ix, window, cx);
            }))
            .child(
                div()
                    .size(px(16.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(5.))
                    .bg(rgba(0xffffff1f))
                    .text_size(px(10.))
                    .child(host.chars().next().unwrap_or('•').to_uppercase().to_string()),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .flex()
                    .items_baseline()
                    .gap(px(10.))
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
                    ),
            )
            .child(div().flex_none().text_size(px(11.5)).text_color(rgb(th().dim)).child(when))
            .into_any_element()
    }

    pub(super) fn closed_panel(&mut self, bounds: Bounds<Pixels>, cx: &mut Context<Self>) -> AnyElement {
        let (opacity, _) = self.closed_panel.appearing();
        let count = self.closed.len();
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
                    .child(t("Onglets fermés récemment", "Recently closed tabs")),
            )
            .child(
                div()
                    .id("closed-close")
                    .size(px(28.))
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
                    .on_click(cx.listener(|this, _, _, cx| this.close_closed_panel(cx)))
                    .child("\u{E8BB}"),
            );
        let content = if count == 0 {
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
                .child(div().text_size(px(14.)).child(t("Aucun onglet fermé", "No closed tabs")))
                .child(div().text_size(px(12.)).text_color(rgb(th().dim)).child(t("Les onglets que vous fermez apparaissent ici.", "Tabs you close show up here.")))
                .into_any_element()
        } else {
            div()
                .flex_1()
                .min_h_0()
                .px(px(12.))
                .pb(px(12.))
                .child(
                    uniform_list(
                        "closed-list",
                        count,
                        cx.processor(|this, range: Range<usize>, _window, cx| range.map(|ix| this.closed_row(ix, cx)).collect::<Vec<_>>()),
                    )
                    .track_scroll(self.closed_panel.scroll.clone())
                    .size_full(),
                )
                .into_any_element()
        };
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
            .child(div().size_full().flex().flex_col().opacity(opacity).child(header).child(content))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tab(url: &str, at: u64) -> ClosedTab {
        ClosedTab { url: url.to_string(), title: String::new(), space: "s".to_string(), at }
    }

    #[test]
    fn the_list_keeps_the_latest_twenty_five_without_duplicates() {
        let mut list = Vec::new();
        for n in 0..40 {
            push(&mut list, tab(&format!("https://a.example/{n}"), n));
        }
        assert_eq!(list.len(), LIMIT);
        assert_eq!(list[0].url, "https://a.example/39");
        push(&mut list, tab("https://a.example/20", 99));
        assert_eq!(list.iter().filter(|known| known.url.ends_with("/20")).count(), 1);
        assert_eq!(list[0].at, 99);
        // Une page interne n'entre pas dans la liste.
        push(&mut list, tab("vela://newtab", 100));
        assert_eq!(list[0].at, 99);
    }

    #[test]
    fn clearing_a_period_drops_the_matching_closed_tabs_only() {
        let mut list = vec![tab("https://a.example/", 100), tab("https://b.example/", 50)];
        forget_since(&mut list, 80);
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].url, "https://b.example/");
    }
}
