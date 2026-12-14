//! La page Historique (Ctrl+H) : un panneau par-dessus la page, dans la même
//! matière que les réglages. Les pages visitées, la dernière visite en
//! premier, rangées par jour ; une recherche, et de quoi retirer une page ou
//! une période. La liste est virtualisée : seules les lignes visibles sont
//! dessinées, et elle n'est recalculée que si la recherche ou l'historique change.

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

/// Le panneau arrive en fondu, comme celui des téléchargements.
const APPEAR: (f32, [f32; 4]) = (0.18, [0.25, 1.0, 0.5, 1.0]);
/// Toutes les lignes ont la même hauteur (jours compris) : la liste est uniforme.
const ROW: f32 = 36.0;

/// Une ligne de la liste : le titre d'un jour, ou une page.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Row {
    Day(String),
    Page { url: String, title: String, time: String },
    /// Une page trouvée par son texte (`recall`) prend deux lignes : la
    /// première la dessine en entier, la seconde lui laisse la place.
    Passage(usize),
    PassageRest(usize),
}

impl Row {
    /// Se choisit-elle au clavier ?
    fn selectable(&self) -> bool {
        matches!(self, Row::Page { .. } | Row::Passage(_))
    }
}

/// Où en est le menu « Effacer… » qui se déplie dans le panneau.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Menu {
    Closed,
    Choose,
    /// « Tout » demande une confirmation, sur place.
    Confirm,
}

pub(super) struct HistoryPanel {
    pub(super) open: bool,
    opened: Instant,
    search: Entity<TextInput>,
    rows: Vec<Row>,
    /// Combien de pages dans la liste, et combien dans tout l'historique.
    shown: usize,
    total: usize,
    /// Ce pour quoi la liste a été calculée : (historique, recherche, réponse
    /// de l'index du texte).
    stamp: Option<(u64, String, u64)>,
    /// La ligne choisie au clavier (toujours une page).
    selected: Option<usize>,
    scroll: UniformListScrollHandle,
    menu: Menu,
    /// Le dernier retrait d'une page : le clic qui l'a fait ne doit pas aussi
    /// ouvrir la ligne.
    removed: Option<Instant>,
}

impl HistoryPanel {
    pub fn new(window: &mut Window, cx: &mut Context<Browser>) -> Self {
        let search = cx.new(|cx| TextInput::new(("Un mot du titre ou de la page", "Words in title or page"), cx));
        cx.subscribe_in(&search, window, |this, _, _: &InputChanged, _, cx| {
            this.history_panel.selected = None;
            cx.notify();
        })
        .detach();
        Self {
            open: false,
            opened: Instant::now(),
            search,
            rows: Vec::new(),
            shown: 0,
            total: 0,
            stamp: None,
            selected: None,
            scroll: UniformListScrollHandle::new(),
            menu: Menu::Closed,
            removed: None,
        }
    }

    /// L'opacité du panneau pendant qu'il arrive, et s'il bouge encore.
    fn appearing(&self) -> (f32, bool) {
        let progress = (self.opened.elapsed().as_secs_f32() / APPEAR.0).min(1.0);
        (bezier(APPEAR.1, progress), progress < 1.0)
    }
}

// ---------- les jours, à l'heure d'ici ----------

/// Le décalage de l'heure locale à cet instant, en secondes (l'heure d'été
/// de ce jour-là, pas celle d'aujourd'hui).
fn local_offset_at(time: u64) -> i64 {
    use windows::Win32::{
        Foundation::{FILETIME, SYSTEMTIME},
        System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime},
    };
    let ticks = (time + 11_644_473_600) * 10_000_000;
    let file = FILETIME { dwLowDateTime: ticks as u32, dwHighDateTime: (ticks >> 32) as u32 };
    let (mut utc, mut local) = (SYSTEMTIME::default(), SYSTEMTIME::default());
    unsafe {
        if FileTimeToSystemTime(&file, &mut utc).is_err() || SystemTimeToTzSpecificLocalTime(None, &utc, &mut local).is_err() {
            return 0;
        }
    }
    let seconds = |at: &SYSTEMTIME| {
        days_from_civil(at.wYear as i64, at.wMonth as i64, at.wDay as i64) * 86_400
            + at.wHour as i64 * 3600
            + at.wMinute as i64 * 60
            + at.wSecond as i64
    };
    seconds(&local) - seconds(&utc)
}

/// Le nombre de jours depuis 1970 pour une date du calendrier.
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let yoe = year - era * 400;
    let doy = (153 * (if month > 2 { month - 3 } else { month + 9 }) + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Le numéro du jour local (jours depuis 1970) d'un instant.
fn day_number(time: u64, offset: &dyn Fn(u64) -> i64) -> i64 {
    (time as i64 + offset(time)).div_euclid(86_400)
}

/// L'heure locale d'un instant : « 14:05 ».
fn clock_text(time: u64, offset: &dyn Fn(u64) -> i64) -> String {
    let local = (time as i64 + offset(time)).rem_euclid(86_400);
    format!("{:02}:{:02}", local / 3600, local % 3600 / 60)
}

const MONTHS_FR: [&str; 12] = [
    "janvier", "février", "mars", "avril", "mai", "juin", "juillet", "août", "septembre", "octobre", "novembre", "décembre",
];
const MONTHS_EN: [&str; 12] = [
    "January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December",
];
const DAYS_FR: [&str; 7] = ["dimanche", "lundi", "mardi", "mercredi", "jeudi", "vendredi", "samedi"];
const DAYS_EN: [&str; 7] = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];

/// Le titre d'un jour : Aujourd'hui, Hier, puis la date écrite (l'année
/// seulement si ce n'est pas l'année en cours).
fn day_label(day: i64, today: i64, french: bool) -> String {
    if day == today {
        return if french { "Aujourd'hui" } else { "Today" }.to_string();
    }
    if day == today - 1 {
        return if french { "Hier" } else { "Yesterday" }.to_string();
    }
    let (year, month, number) = crate::downloads::civil(day.max(0) as u64);
    let this_year = crate::downloads::civil(today.max(0) as u64).0;
    // (le 1er janvier 1970 était un jeudi)
    let weekday = (day + 4).rem_euclid(7) as usize;
    let month = (month as usize).saturating_sub(1).min(11);
    if french {
        let mut text = format!("{} {number} {}", DAYS_FR[weekday], MONTHS_FR[month]);
        if year != this_year {
            text.push_str(&format!(" {year}"));
        }
        text
    } else {
        let mut text = format!("{}, {} {number}", DAYS_EN[weekday], MONTHS_EN[month]);
        if year != this_year {
            text.push_str(&format!(", {year}"));
        }
        text
    }
}

/// Les pages (la plus récente d'abord) rangées par jour local.
fn group(pages: &[(String, String, u64)], now: u64, french: bool, offset: &dyn Fn(u64) -> i64) -> Vec<Row> {
    let today = day_number(now, offset);
    let mut rows = Vec::with_capacity(pages.len() + 32);
    let mut current = None;
    for (url, title, last) in pages {
        let day = day_number(*last, offset);
        if current != Some(day) {
            current = Some(day);
            rows.push(Row::Day(day_label(day, today, french)));
        }
        rows.push(Row::Page { url: url.clone(), title: title.clone(), time: clock_text(*last, offset) });
    }
    rows
}

/// L'heure si c'est aujourd'hui, sinon la date en court : « 11 déc. », « Dec 11 ».
fn short_time(time: u64, now: u64, french: bool, offset: &dyn Fn(u64) -> i64) -> String {
    const FR: [&str; 12] = ["janv.", "févr.", "mars", "avr.", "mai", "juin", "juil.", "août", "sept.", "oct.", "nov.", "déc."];
    let day = day_number(time, offset);
    if day == day_number(now, offset) {
        return clock_text(time, offset);
    }
    let (_, month, date) = crate::downloads::civil(day.max(0) as u64);
    let month = (month as usize).saturating_sub(1).min(11);
    if french { format!("{date} {}", FR[month]) } else { format!("{} {date}", &MONTHS_EN[month][..3]) }
}

/// Le début du jour local qui contient cet instant.
fn start_of_day(time: u64, offset: &dyn Fn(u64) -> i64) -> u64 {
    let local_midnight = day_number(time, offset) * 86_400;
    // (l'heure d'ici à minuit : le décalage de ce moment-là, pas celui de maintenant)
    let guess = (local_midnight - offset(time)).max(0) as u64;
    (local_midnight - offset(guess)).max(0) as u64
}

impl Browser {
    // ---------- ouverture ----------

    pub(super) fn toggle_history_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.history_panel.open {
            return self.close_history_panel(cx);
        }
        self.capture_yield(cx);
        self.bar = None;
        self.panel = None;
        self.tab_menu = None;
        self.downloads.open = false;
        self.bookmarks_panel.open = false;
        self.closed_panel.open = false;
        self.whats_new = None;
        let state = &mut self.history_panel;
        state.open = true;
        state.opened = Instant::now();
        state.menu = Menu::Closed;
        state.selected = None;
        state.stamp = None;
        state.search.update(cx, |search, cx| search.set_text("", false, cx));
        // Le clavier passe de la page au champ de recherche.
        let search = self.history_panel.search.clone();
        self.focus_field(&search, window, cx);
        cx.notify();
    }

    pub(super) fn close_history_panel(&mut self, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.history_panel.open) {
            if let Some(id) = self.active {
                self.engine.send(Cmd::Focus { id });
            }
            cx.notify();
        }
    }

    /// Le panneau bouge-t-il encore (pour redemander une image) ?
    pub(super) fn history_panel_moving(&self) -> bool {
        self.history_panel.open && self.history_panel.appearing().1
    }

    // ---------- la liste ----------

    /// Recalcule la liste si la recherche ou l'historique a changé depuis.
    fn history_refresh(&mut self, cx: &mut Context<Self>) {
        let query = self.history_panel.search.read(cx).text().trim().to_string();
        self.recall_history_ask(&query, cx);
        let stamp = (self.history.generation(), query, self.recall.version);
        if self.history_panel.stamp.as_ref() == Some(&stamp) {
            return;
        }
        let mut pages = self.history.timeline(&stamp.1);
        // (une page trouvée par son texte n'est pas montrée deux fois)
        let hits = &self.recall.hits;
        pages.retain(|(url, _, _)| !hits.iter().any(|hit| hit.url == *url));
        let french = t("fr", "en") == "fr";
        let mut rows = group(&pages, store::now(), french, &local_offset_at);
        if !hits.is_empty() {
            let found = (0..hits.len()).flat_map(|hit| [Row::Passage(hit), Row::PassageRest(hit)]);
            rows = std::iter::once(Row::Day(t("Dans le texte des pages", "In page text").into())).chain(found).chain(rows).collect();
        }
        let state = &mut self.history_panel;
        state.shown = pages.len() + self.recall.hits.len();
        state.total = if stamp.1.is_empty() { pages.len() } else { self.history.timeline("").len() };
        state.rows = rows;
        state.stamp = Some(stamp);
        // La ligne choisie reste sur une page (ou disparaît s'il n'y en a plus).
        let rows = &self.history_panel.rows;
        let page = |ix: usize| rows.get(ix).is_some_and(Row::selectable);
        self.history_panel.selected = self.history_panel.selected.and_then(|ix| {
            (ix..rows.len()).find(|&at| page(at)).or_else(|| (0..ix.min(rows.len())).rev().find(|&at| page(at)))
        });
    }

    /// La ligne choisie, ou la première page si rien n'est choisi.
    fn history_target(&self) -> Option<String> {
        let rows = &self.history_panel.rows;
        let ix = self.history_panel.selected.or_else(|| rows.iter().position(Row::selectable))?;
        match rows.get(ix) {
            Some(Row::Page { url, .. }) => Some(url.clone()),
            Some(Row::Passage(hit)) => self.recall.hits.get(*hit).map(|hit| hit.url.clone()),
            _ => None,
        }
    }

    /// Flèche haut ou bas : la page suivante ou précédente.
    fn history_step(&mut self, down: bool, cx: &mut Context<Self>) {
        self.history_refresh(cx);
        let rows = &self.history_panel.rows;
        let page = |ix: &usize| rows.get(*ix).is_some_and(Row::selectable);
        let next = match self.history_panel.selected {
            None => (0..rows.len()).find(page),
            Some(ix) if down => (ix + 1..rows.len()).find(page),
            Some(ix) => (0..ix).rev().find(page),
        };
        if let Some(next) = next {
            self.history_panel.selected = Some(next);
            self.history_panel.scroll.scroll_to_item(next, ScrollStrategy::Center);
            cx.notify();
        }
    }

    /// Les touches du panneau ouvert. Rend vrai si elle est prise.
    pub(super) fn history_key(&mut self, key: &str, control: bool, window: &mut Window, cx: &mut Context<Self>) -> bool {
        match key {
            "escape" => {
                // (d'abord le menu, ensuite le panneau)
                if self.history_panel.menu != Menu::Closed {
                    self.history_panel.menu = Menu::Closed;
                    cx.notify();
                } else {
                    self.close_history_panel(cx);
                }
                true
            }
            "down" => {
                self.history_step(true, cx);
                true
            }
            "up" => {
                self.history_step(false, cx);
                true
            }
            "enter" => {
                self.history_refresh(cx);
                if let Some(url) = self.history_target() {
                    self.history_activate(url, control, window, cx);
                }
                true
            }
            _ => false,
        }
    }

    // ---------- actions ----------

    /// Ouvre une page de la liste : dans un nouvel onglet (et le panneau se
    /// ferme), ou en arrière-plan (et il reste).
    pub(super) fn history_activate(&mut self, url: String, background: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.recall_aim_history();
        if background {
            self.open_background(url, cx);
        } else {
            self.close_history_panel(cx);
            self.open_ruled(url, window, cx);
        }
        cx.notify();
    }

    /// Ce clic est-il celui de la croix d'une ligne, et pas de la ligne ?
    pub(super) fn history_just_removed(&self) -> bool {
        self.history_panel.removed.is_some_and(|at| at.elapsed() < Duration::from_millis(250))
    }

    /// Retire une page de l'historique (et du compte, au prochain envoi).
    pub(super) fn history_remove(&mut self, url: &str, cx: &mut Context<Self>) {
        self.history.forget(&[url.to_string()]);
        self.closed.retain(|tab| tab.url != url);
        self.closed_save();
        self.history_panel.removed = Some(Instant::now());
        self.thumbs_forget_page(url);
        cx.notify();
    }

    /// Retire tout ce qui a été visité depuis cet instant.
    fn history_forget_since(&mut self, since: u64, cx: &mut Context<Self>) {
        let urls: Vec<String> = self.history.timeline("").into_iter().filter(|(_, _, last)| *last >= since).map(|(url, _, _)| url).collect();
        let count = urls.len();
        self.history.forget(&urls);
        // (les onglets fermés de la période partent avec elle)
        super::closed_panel::forget_since(&mut self.closed, since);
        self.thumbs_forget(Some(since));
        self.closed_save();
        self.history_panel.menu = Menu::Closed;
        self.say(if count == 0 {
            t("Rien à effacer sur cette période", "Nothing to clear in that period").to_string()
        } else {
            t("Historique effacé", "History cleared").to_string()
        });
        cx.notify();
    }

    /// Les actions d'essai (`VELA_DEV_ACTIONS`) du panneau.
    pub(super) fn history_dev(&mut self, action: &str, window: &mut Window, cx: &mut Context<Self>) {
        let (name, argument) = action.split_once(':').unwrap_or((action, ""));
        match name {
            "history" if !self.history_panel.open => self.toggle_history_panel(window, cx),
            "history-search" => {
                if !self.history_panel.open {
                    self.toggle_history_panel(window, cx);
                }
                self.history_panel.search.update(cx, |search, cx| search.set_text(argument, false, cx));
                self.history_panel.selected = None;
            }
            "history-remove" => {
                self.history_refresh(cx);
                if let Some(url) = self.history_target() {
                    self.history_remove(&url, cx);
                }
            }
            "history-down" => self.history_step(true, cx),
            "history-menu" => self.history_panel.menu = Menu::Choose,
            "history-clear" => {
                let now = store::now();
                match argument {
                    "hour" => self.history_forget_since(now.saturating_sub(3600), cx),
                    "today" => self.history_forget_since(start_of_day(now, &local_offset_at), cx),
                    "confirm" => self.history_panel.menu = Menu::Confirm,
                    _ => self.history_clear_all(),
                }
            }
            _ => {}
        }
        cx.notify();
    }

    fn history_clear_all(&mut self) {
        self.clear_history();
        self.history_panel.menu = Menu::Closed;
        self.say(t("Historique effacé", "History cleared"));
    }

    // ---------- dessin ----------

    pub(super) fn history_bounds(view: gpui::Size<Pixels>) -> Bounds<Pixels> {
        Self::panel_bounds(view)
    }

    /// Les icônes des sites dont un onglet est ouvert : les seules qu'on a
    /// déjà, sans rien demander au réseau.
    fn history_icons(&self) -> HashMap<String, Arc<RenderImage>> {
        let mut icons = HashMap::new();
        for tab in &self.tabs {
            if let Some(icon) = &tab.icon {
                icons.entry(store::display_host(&tab.url).to_string()).or_insert_with(|| icon.clone());
            }
        }
        icons
    }

    fn history_row(&self, ix: usize, first: bool, icons: &HashMap<String, Arc<RenderImage>>, cx: &mut Context<Self>) -> AnyElement {
        let Some(row) = self.history_panel.rows.get(ix) else {
            return div().h(px(ROW)).into_any_element();
        };
        match row {
            Row::PassageRest(_) if !first => div().h(px(ROW)).into_any_element(),
            Row::Passage(hit) | Row::PassageRest(hit) => {
                let rest = matches!(row, Row::PassageRest(_));
                let selected = self.history_panel.selected == Some(ix - rest as usize);
                let found = self.recall.hits.get(*hit);
                let icon = found.and_then(|hit| icons.get(store::display_host(&hit.url)).cloned());
                let time = found.map_or(String::new(), |hit| short_time(hit.at, store::now(), t("fr", "en") == "fr", &local_offset_at));
                self.recall_hit(*hit, rest, selected, ROW, icon, time, cx)
            }
            Row::Day(label) => div()
                .h(px(ROW))
                .px(px(12.))
                .pb(px(5.))
                .flex()
                .items_end()
                .text_size(px(12.))
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(rgb(th().dim))
                .child(label.clone())
                .into_any_element(),
            Row::Page { url, title, time } => {
                let selected = self.history_panel.selected == Some(ix);
                let host = store::display_host(url).to_string();
                let name = if title.trim().is_empty() { url.clone() } else { title.clone() };
                let group = SharedString::from(format!("history-row-{ix}"));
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
                let (open_url, background_url, remove_url) = (url.clone(), url.clone(), url.clone());
                div()
                    .id(("history-row", ix))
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
                        // (le clic sur la croix ne compte pas pour la ligne)
                        if this.history_panel.removed.is_some_and(|at| at.elapsed() < Duration::from_millis(250)) {
                            return;
                        }
                        let background = event.modifiers().control;
                        this.history_activate(open_url.clone(), background, window, cx);
                    }))
                    .on_mouse_up(
                        MouseButton::Middle,
                        cx.listener(move |this, _, window, cx| this.history_activate(background_url.clone(), true, window, cx)),
                    )
                    .child(div().w(px(40.)).flex_none().text_size(px(11.5)).text_color(rgb(th().dim)).child(time.clone()))
                    .child(div().size(px(16.)).flex_none().child(icon))
                    .child(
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
                                    .overflow_hidden().line_clamp(1).text_ellipsis()
                                    .text_size(px(11.5))
                                    .text_color(rgba(th().faint))
                                    .child(host),
                            ),
                    )
                    .child(
                        div()
                            .id(("history-remove", ix))
                            .size(px(24.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(7.))
                            .font_family(ICONS)
                            .text_size(px(9.))
                            .text_color(rgb(th().dim))
                            .when(!selected, |cross| cross.invisible().group_hover(group, |style| style.visible()))
                            .hover(|style| style.bg(rgba(0xffffff1c)).text_color(rgb(th().text)))
                            .tooltip(|_window, cx| cx.new(|_| Tip(t("Retirer de l'historique", "Remove from history").into())).into())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.history_remove(&remove_url, cx);
                            }))
                            .child("\u{E711}"),
                    )
                    .into_any_element()
            }
        }
    }

    pub(super) fn history_panel(&mut self, bounds: Bounds<Pixels>, cx: &mut Context<Self>) -> AnyElement {
        self.history_refresh(cx);
        let (opacity, _) = self.history_panel.appearing();
        let (shown, total, menu) = (self.history_panel.shown, self.history_panel.total, self.history_panel.menu);
        let private = self.private;
        let count = self.history_panel.rows.len();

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
                    .overflow_hidden().line_clamp(1).text_ellipsis()
                    .text_size(px(15.))
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .child(t("Historique", "History")),
            )
            .when(!private, |header| header.child(self.field("history-search", &self.history_panel.search, 220., cx)))
            .when(!private, |header| {
                header.child(self.pill("history-bookmarks", t("Favoris", "Bookmarks"), false, cx, |this, window, cx| {
                    this.run(Command::Bookmarks, window, cx)
                }))
            })
            .when(!private && total > 0, |header| {
                header.child(self.pill("history-clear-menu", t("Effacer…", "Clear…"), menu != Menu::Closed, cx, |this, _, _| {
                    this.history_panel.menu = if this.history_panel.menu == Menu::Closed { Menu::Choose } else { Menu::Closed };
                }))
            })
            .child(
                div()
                    .id("history-close")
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
                    .on_click(cx.listener(|this, _, _, cx| this.close_history_panel(cx)))
                    .child("\u{E8BB}"),
            );

        // Le menu « Effacer… » : une bande sous l'en-tête, pas une autre fenêtre.
        let strip = (menu != Menu::Closed && !private).then(|| {
            let line = div()
                .flex_none()
                .min_h(px(46.))
                .px(px(22.))
                .py(px(8.))
                .flex()
                .items_center()
                .gap(px(8.))
                .border_t_1()
                .border_b_1()
                .border_color(rgba(th().stroke))
                .text_size(px(12.));
            if menu == Menu::Confirm {
                line.child(div().flex_1().min_w_0().text_color(rgb(th().text)).child(t(
                    "Effacer tout l'historique, ici et sur le compte ? Les favoris restent.",
                    "Clear all history, here and on the account? Bookmarks stay.",
                )))
                .child(self.pill("history-clear-yes", t("Tout effacer", "Clear everything"), true, cx, |this, _, _| this.history_clear_all()))
                .child(self.pill("history-clear-no", t("Annuler", "Cancel"), false, cx, |this, _, _| this.history_panel.menu = Menu::Closed))
                .into_any_element()
            } else {
                line.child(div().flex_1().min_w_0().text_color(rgb(th().dim)).child(t("Effacer l'historique :", "Clear history:")))
                    .child(self.pill("history-clear-hour", t("Dernière heure", "Last hour"), false, cx, |this, _, cx| {
                        this.history_forget_since(store::now().saturating_sub(3600), cx)
                    }))
                    .child(self.pill("history-clear-today", t("Aujourd'hui", "Today"), false, cx, |this, _, cx| {
                        this.history_forget_since(start_of_day(store::now(), &local_offset_at), cx)
                    }))
                    .child(self.pill("history-clear-all", t("Tout", "Everything"), false, cx, |this, _, _| this.history_panel.menu = Menu::Confirm))
                    .into_any_element()
            }
        });

        let content = if count == 0 && self.recall.waiting() {
            // (le texte des pages répond dans un instant : pas de faux « Aucun résultat »)
            div().flex_1().into_any_element()
        } else if count == 0 {
            let (title, hint) = if private {
                (
                    t("Pas d'historique en navigation privée", "No history in private browsing"),
                    t(
                        "Cette fenêtre ne garde aucune page visitée : rien n'est noté, ni ici ni sur le compte.",
                        "This window keeps no visited pages: nothing is recorded, here or on the account.",
                    ),
                )
            } else if total == 0 {
                (
                    t("Pas encore d'historique", "No history yet"),
                    t("Les pages que vous visitez apparaîtront ici.", "Pages you visit will show up here."),
                )
            } else {
                (t("Aucun résultat", "No results"), t("Aucune page ne correspond à cette recherche.", "No page matches that search."))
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
                .child(div().mb(px(10.)).font_family(ICONS).text_size(px(26.)).text_color(rgba(th().faint)).child("\u{E81C}"))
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
                        "history-list",
                        count,
                        cx.processor(|this, range: Range<usize>, _window, cx| {
                            let icons = this.history_icons();
                            range.clone().map(|ix| this.history_row(ix, ix == range.start, &icons, cx)).collect::<Vec<_>>()
                        }),
                    )
                    .track_scroll(self.history_panel.scroll.clone())
                    .size_full(),
                )
                .into_any_element()
        };

        // En bas : combien de pages, pour savoir où l'on en est.
        let footer = (!private && shown > 0).then(|| {
            let text = if shown == total {
                format!("{shown} {}", if shown == 1 { "page" } else { "pages" })
            } else {
                format!("{shown} {} {total}", t("sur", "of"))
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
            .child(div().size_full().flex().flex_col().opacity(opacity).child(header).children(strip).child(content).children(footer))
            .into_any_element()
    }

    /// Le bouton de la barre latérale : une horloge, à côté des téléchargements.
    pub(super) fn history_button(&self, cx: &mut Context<Self>) -> AnyElement {
        div()
            .id("history")
            .size(px(28.))
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .rounded(px(8.))
            .font_family(ICONS)
            .text_size(px(13.))
            .text_color(if self.history_panel.open { rgb(th().text) } else { rgb(th().dim) })
            .cursor_pointer()
            .hover(|style| style.bg(rgba(th().hover)).text_color(rgb(th().text)))
            .tooltip(|_window, cx| cx.new(|_| Tip(t("Historique (Ctrl+H)", "History (Ctrl+H)").into())).into())
            .on_click(cx.listener(|this, _, window, cx| this.run(Command::History, window, cx)))
            .child("\u{E81C}")
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Paris : une heure en hiver, deux en été (le changement du 29 mars 2026
    // à 01:00 UTC, celui du 25 octobre 2026 à 01:00 UTC).
    const SPRING: u64 = 1_774_746_000;
    const AUTUMN: u64 = 1_792_890_000;

    fn paris(time: u64) -> i64 {
        if (SPRING..AUTUMN).contains(&time) {
            7200
        } else {
            3600
        }
    }

    /// Un instant donné par sa date et son heure locales à Paris.
    fn at(year: i64, month: i64, day: i64, hour: i64, minute: i64) -> u64 {
        let local = days_from_civil(year, month, day) * 86_400 + hour * 3600 + minute * 60;
        let guess = local - 3600;
        (local - paris(guess as u64)) as u64
    }

    fn page(last: u64) -> (String, String, u64) {
        (format!("https://a.example/{last}"), String::new(), last)
    }

    #[test]
    fn the_day_changes_at_local_midnight_not_at_utc_midnight() {
        let now = at(2026, 12, 14, 10, 0);
        // 23:59 la veille et 00:01 le jour même : deux jours, deux titres.
        let pages = vec![page(at(2026, 12, 14, 0, 1)), page(at(2026, 12, 13, 23, 59))];
        let rows = group(&pages, now, true, &paris);
        let days: Vec<&Row> = rows.iter().filter(|row| matches!(row, Row::Day(_))).collect();
        assert_eq!(days, vec![&Row::Day("Aujourd'hui".into()), &Row::Day("Hier".into())]);
        // 23:30 à Paris est déjà le lendemain à Tokyo, mais pas ici.
        assert_eq!(clock_text(at(2026, 12, 13, 23, 30), &paris), "23:30");
        assert_eq!(day_number(at(2026, 12, 13, 23, 59), &paris), day_number(now, &paris) - 1);
    }

    #[test]
    fn days_follow_the_summer_time_of_their_own_date() {
        // Le 1er juillet à 00:30 à Paris (UTC+2) est le 30 juin à 22:30 UTC :
        // avec le décalage d'hiver, il tomberait la veille.
        let july = at(2026, 7, 1, 0, 30);
        assert_eq!(clock_text(july, &paris), "00:30");
        assert_eq!(day_number(july, &paris), days_from_civil(2026, 7, 1));
        let december = at(2026, 12, 1, 0, 30);
        assert_eq!(day_number(december, &paris), days_from_civil(2026, 12, 1));
        // La nuit du changement d'heure : minuit retombe sur le bon jour.
        let after = at(2026, 3, 29, 12, 0);
        assert_eq!(start_of_day(after, &paris), at(2026, 3, 29, 0, 0));
        assert_eq!(start_of_day(at(2026, 10, 25, 23, 0), &paris), at(2026, 10, 25, 0, 0));
    }

    #[test]
    fn labels_are_written_in_both_languages() {
        let today = days_from_civil(2026, 12, 14);
        assert_eq!(day_label(today, today, true), "Aujourd'hui");
        assert_eq!(day_label(today - 1, today, false), "Yesterday");
        assert_eq!(day_label(days_from_civil(2026, 12, 11), today, true), "vendredi 11 décembre");
        assert_eq!(day_label(days_from_civil(2026, 12, 11), today, false), "Friday, December 11");
        assert_eq!(day_label(days_from_civil(2025, 2, 3), today, true), "lundi 3 février 2025");
        assert_eq!(day_label(days_from_civil(2025, 2, 3), today, false), "Monday, February 3, 2025");
    }

    #[test]
    fn pages_stay_newest_first_under_one_title_per_day() {
        let now = at(2026, 12, 14, 18, 0);
        let pages = vec![page(at(2026, 12, 14, 17, 0)), page(at(2026, 12, 14, 9, 5)), page(at(2026, 12, 12, 8, 0))];
        let rows = group(&pages, now, false, &paris);
        assert_eq!(rows.len(), 5);
        assert_eq!(rows[0], Row::Day("Today".into()));
        assert!(matches!(&rows[1], Row::Page { time, .. } if time == "17:00"));
        assert!(matches!(&rows[2], Row::Page { time, .. } if time == "09:05"));
        assert_eq!(rows[3], Row::Day("Saturday, December 12".into()));
    }
}
