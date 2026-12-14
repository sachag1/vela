//! Les téléchargements : leur panneau (Ctrl+J), et ce qu'on en voit dans la
//! barre latérale pendant qu'un fichier arrive.
//!
//! WebView2 a sa propre bulle de téléchargements, celle d'Edge ; le moteur la
//! tient fermée et raconte ici chaque téléchargement. La liste elle-même est
//! dans `downloads.rs`.

use std::{
    cell::RefCell,
    collections::HashMap,
    sync::Arc,
    time::{Duration, Instant},
};

use gpui::{
    canvas, div, img, point, prelude::*, px, rgb, rgba, size, AnyElement, App, Bounds, Context, Entity,
    Hsla, PathBuilder, Pixels, RenderImage, SharedString, Size, Window,
};
use image::{Frame, RgbaImage};

use super::{bezier, Browser, Tip, ICONS, ROW_HEIGHT};
use crate::{
    dev::t,
    downloads::{self, Change, Download, Downloads, Status},
    engine::{Cmd, DownloadId, DownloadPhase},
    keys::Command,
    settings::th,
    store,
    text_input::{InputChanged, TextInput},
};

/// Le panneau arrive en fondu : bref, et qui ralentit en fin de course.
const APPEAR: (f32, [f32; 4]) = (0.18, [0.25, 1.0, 0.5, 1.0]);
/// La pastille de la barre latérale reste un instant après le dernier fichier.
const LINGER: Duration = Duration::from_secs(5);

pub(super) struct DownloadsState {
    pub(super) list: Downloads,
    pub(super) open: bool,
    opened: Instant,
    search: Entity<TextInput>,
    /// Les icônes de Windows, par extension de fichier.
    icons: RefCell<HashMap<String, Option<Arc<RenderImage>>>>,
    /// Le dernier fichier arrivé, et quand.
    finished: Option<(DownloadId, Instant)>,
}

impl DownloadsState {
    pub fn new(private: bool, window: &mut Window, cx: &mut Context<Browser>) -> Self {
        let search = cx.new(|cx| TextInput::new(("Rechercher", "Search"), cx));
        cx.subscribe_in(&search, window, |_, _, _: &InputChanged, _, cx| cx.notify()).detach();
        Self {
            list: Downloads::load(!private),
            open: false,
            opened: Instant::now(),
            search,
            icons: RefCell::new(HashMap::new()),
            finished: None,
        }
    }

    /// L'opacité du panneau pendant qu'il arrive, et s'il bouge encore.
    fn appearing(&self) -> (f32, bool) {
        let progress = (self.opened.elapsed().as_secs_f32() / APPEAR.0).min(1.0);
        (bezier(APPEAR.1, progress), progress < 1.0)
    }

    fn icon(&self, name: &str) -> Option<Arc<RenderImage>> {
        let extension = name.rsplit_once('.').map(|(_, extension)| extension.to_lowercase()).unwrap_or_default();
        self.icons
            .borrow_mut()
            .entry(extension.clone())
            .or_insert_with(|| {
                // (l'extension suffit : le fichier n'a pas besoin d'exister)
                let (width, height, mut pixels) = downloads::shell_icon(&format!("f.{extension}"))?;
                // Les icônes de Windows sont de toutes les couleurs ; ici elles
                // passent en gris, comme le reste de l'interface.
                for pixel in pixels.chunks_exact_mut(4) {
                    let light = (pixel[0] as u32 * 29 + pixel[1] as u32 * 150 + pixel[2] as u32 * 77) >> 8;
                    pixel[..3].fill(light as u8);
                }
                let buffer = RgbaImage::from_raw(width, height, pixels)?;
                Some(Arc::new(RenderImage::new(vec![Frame::new(buffer)])))
            })
            .clone()
    }
}

fn french() -> bool {
    t("fr", "en") == "fr"
}

/// La seconde ligne d'un téléchargement : où il en est, d'où il vient.
fn detail(item: &Download, missing: bool) -> String {
    let french = french();
    let size = |bytes| downloads::size_text(bytes, french);
    let mut parts: Vec<String> = Vec::new();
    let amount = match item.total {
        Some(total) => format!("{} {} {}", size(item.received), t("sur", "of"), size(total)),
        None => size(item.received),
    };
    match item.status {
        Status::Running => {
            parts.push(amount);
            if item.speed >= 1.0 {
                parts.push(format!("{}/s", size(item.speed as u64)));
            }
            if let Some(seconds) = item.remaining() {
                let left = downloads::duration_text(seconds);
                parts.push(if french { format!("{left} restantes") } else { format!("{left} left") });
            }
        }
        Status::Paused => {
            parts.push(t("En pause", "Paused").into());
            parts.push(amount);
        }
        Status::Done => {
            if missing {
                parts.push(t("Fichier déplacé ou supprimé", "File moved or deleted").into());
            } else if let Some(total) = item.total {
                parts.push(size(total));
            }
        }
        Status::Failed => parts.push(t("Interrompu", "Interrupted").into()),
        Status::Cancelled => parts.push(t("Annulé", "Cancelled").into()),
    }
    if !item.host().is_empty() {
        parts.push(item.host().to_string());
    }
    if !item.active() {
        parts.push(downloads::date_text(item.started, store::now(), french));
    }
    parts.join("  ·  ")
}

/// Un anneau d'avancement : une piste discrète, et l'arc de ce qui est fait.
fn ring(fraction: Option<f32>, color: Hsla, track: Hsla) -> impl IntoElement {
    canvas(
        |_bounds, _window, _cx| {},
        move |bounds: Bounds<Pixels>, _state, window: &mut Window, _cx: &mut App| {
            let center = bounds.center();
            let radius = f32::from(bounds.size.width.min(bounds.size.height)) / 2.0 - 1.0;
            let arc = |from: f32, to: f32| {
                let mut path = PathBuilder::stroke(px(1.5));
                let steps = (((to - from) * 48.0).ceil() as usize).max(2);
                for step in 0..=steps {
                    let turn = from + (to - from) * step as f32 / steps as f32;
                    let angle = (turn - 0.25) * std::f32::consts::TAU;
                    let at = point(center.x + px(radius * angle.cos()), center.y + px(radius * angle.sin()));
                    if step == 0 {
                        path.move_to(at);
                    } else {
                        path.line_to(at);
                    }
                }
                path.build().ok()
            };
            if let Some(path) = arc(0.0, 1.0) {
                window.paint_path(path, track);
            }
            if let Some(path) = fraction.filter(|fraction| *fraction > 0.005).and_then(|fraction| arc(0.0, fraction)) {
                window.paint_path(path, color);
            }
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

impl Browser {
    pub(super) fn downloads_bounds(view: Size<Pixels>) -> Bounds<Pixels> {
        let width = 660f32.min(f32::from(view.width) * 0.92);
        let height = 540f32.min(f32::from(view.height) * 0.86);
        Bounds::new(
            point(
                px(((f32::from(view.width) - width) / 2.0).round()),
                px(((f32::from(view.height) - height) / 2.0).round()),
            ),
            size(px(width), px(height)),
        )
    }

    pub(super) fn toggle_downloads(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.downloads.open {
            return self.close_downloads(cx);
        }
        self.capture_yield(cx);
        self.bar = None;
        self.panel = None;
        self.tab_menu = None;
        self.history_panel.open = false;
        self.bookmarks_panel.open = false;
        self.closed_panel.open = false;
        self.downloads.open = true;
        self.downloads.opened = Instant::now();
        self.downloads.search.update(cx, |search, cx| search.set_text("", false, cx));
        // Le clavier passe de la page au champ de recherche.
        // (sans téléchargement, ce champ n'est pas là : Échap se perdrait)
        let search = self.downloads.search.clone();
        self.focus_field(&search, window, cx);
        if self.downloads.list.items.is_empty() {
            window.focus(&self.focus);
        }
        cx.notify();
    }

    pub(super) fn close_downloads(&mut self, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.downloads.open) {
            if let Some(id) = self.active {
                self.engine.send(Cmd::Focus { id });
            }
            cx.notify();
        }
    }

    /// Le panneau bouge-t-il encore (pour redemander une image) ?
    pub(super) fn downloads_moving(&self) -> bool {
        self.downloads.open && self.downloads.appearing().1
    }

    // ---------- ce que dit le moteur ----------

    pub(super) fn download_started(
        &mut self,
        id: DownloadId,
        url: String,
        path: String,
        total: Option<u64>,
        cx: &mut Context<Self>,
    ) {
        self.downloads.list.started(id, url, path, total);
        if let Some(item) = self.downloads.list.get(id) {
            let name = item.name().to_string();
            if !self.downloads.open {
                self.say(format!("{}  ·  {name}", t("Téléchargement", "Downloading")));
            }
        }
        cx.notify();
    }

    pub(super) fn download_progress(
        &mut self,
        id: DownloadId,
        received: u64,
        total: Option<u64>,
        phase: DownloadPhase,
        cx: &mut Context<Self>,
    ) {
        let status = match phase {
            DownloadPhase::Running => Status::Running,
            DownloadPhase::Paused => Status::Paused,
            DownloadPhase::Done => Status::Done,
            DownloadPhase::Cancelled => Status::Cancelled,
            DownloadPhase::Failed => Status::Failed,
        };
        let change = self.downloads.list.progress(id, received, total, status);
        let name = self.downloads.list.get(id).map(|item| item.name().to_string()).unwrap_or_default();
        match change {
            Change::Finished => {
                self.downloads.finished = Some((id, Instant::now()));
                if !self.downloads.open {
                    self.say(format!("{}  ·  {name}", t("Téléchargé", "Downloaded")));
                }
            }
            Change::Failed => self.say(format!("{}  ·  {name}", t("Téléchargement interrompu", "Download interrupted"))),
            Change::None => {}
        }
        if change != Change::None {
            // Une fin s'écrit tout de suite ; l'avancée, elle, ne s'écrit pas.
            self.downloads.list.save_if_dirty();
        }
        cx.notify();
    }

    pub(super) fn downloads_tick(&mut self, cx: &mut Context<Self>) {
        if self.ticks % 125 == 0 {
            self.downloads.list.save_if_dirty();
        }
        if self.ticks % 45 == 0 && self.downloads.list.active().next().is_some() {
            self.engine.send(Cmd::DownloadsPoll);
        }
        if self.downloads.finished.is_some_and(|(_, since)| since.elapsed() > LINGER) {
            self.downloads.finished = None;
            cx.notify();
        }
    }

    // ---------- gestes ----------

    fn download_open(&mut self, id: DownloadId) {
        let Some(item) = self.downloads.list.get(id) else { return };
        if item.status == Status::Done && item.exists() {
            downloads::open(&item.path);
        } else if item.status == Status::Done {
            self.say(t("Le fichier n'est plus là", "The file is no longer there"));
        }
    }

    fn download_reveal(&mut self, id: DownloadId) {
        if let Some(item) = self.downloads.list.get(id) {
            downloads::reveal(&item.path);
        }
    }

    /// Recommence : la même adresse, dans un onglet derrière. S'il s'agit bien
    /// d'un fichier, l'onglet se referme tout seul et le téléchargement part.
    fn download_retry(&mut self, id: DownloadId, cx: &mut Context<Self>) {
        let Some(url) = self.downloads.list.get(id).map(|item| item.url.clone()) else { return };
        if !url.starts_with("http") {
            return;
        }
        self.downloads.list.remove(id);
        self.open_background(url, cx);
    }

    fn download_remove(&mut self, id: DownloadId) {
        if self.downloads.list.get(id).is_some_and(|item| item.active()) {
            self.engine.send(Cmd::DownloadCancel { id });
        }
        self.downloads.list.remove(id);
        self.downloads.list.save_if_dirty();
    }

    fn downloads_clear(&mut self) {
        self.downloads.list.clear();
        self.downloads.list.save_if_dirty();
    }

    /// Essais : `downloads`, `downloads-search:<texte>`, `download-pause`,
    /// `download-resume`, `download-cancel`, `download-retry`,
    /// `download-remove`, `downloads-clear` (le plus récent à chaque fois).
    pub(super) fn downloads_dev_action(&mut self, name: &str, argument: &str, window: &mut Window, cx: &mut Context<Self>) {
        let latest = self.downloads.list.items.first().map(|item| item.id);
        match (name, latest) {
            ("downloads", _) => self.toggle_downloads(window, cx),
            ("downloads-search", _) => self.downloads.search.update(cx, |search, cx| search.set_text(argument, false, cx)),
            ("downloads-clear", _) => self.downloads_clear(),
            ("download-pause", Some(id)) => self.engine.send(Cmd::DownloadPause { id }),
            ("download-resume", Some(id)) => self.engine.send(Cmd::DownloadResume { id }),
            ("download-cancel", Some(id)) => self.engine.send(Cmd::DownloadCancel { id }),
            ("download-retry", Some(id)) => self.download_retry(id, cx),
            ("download-remove", Some(id)) => self.download_remove(id),
            _ => {}
        }
    }

    // ---------- dessin ----------

    /// Un petit bouton d'une ligne, avec son infobulle.
    fn download_action(
        &self,
        id: (&'static str, u64),
        glyph: &'static str,
        tip: &'static str,
        cx: &mut Context<Self>,
        on: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> AnyElement {
        div()
            .id(id)
            .size(px(28.))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(8.))
            .font_family(ICONS)
            .text_size(px(11.))
            .text_color(rgb(th().dim))
            .cursor_pointer()
            .hover(|style| style.bg(rgba(th().hover)).text_color(rgb(th().text)))
            .tooltip(move |_window, cx| cx.new(|_| Tip(tip.into())).into())
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                on(this, window, cx);
                cx.notify();
            }))
            .child(glyph)
            .into_any_element()
    }

    fn download_row(&self, item: &Download, cx: &mut Context<Self>) -> AnyElement {
        let id = item.id;
        let done = item.status == Status::Done;
        let missing = done && !item.exists();
        let openable = done && !missing;
        let faded = missing || matches!(item.status, Status::Failed | Status::Cancelled);
        let name = SharedString::from(item.name().to_string());

        let icon = match self.downloads.icon(item.name()) {
            Some(icon) => img(icon).size(px(26.)).opacity(if faded { 0.4 } else { 0.85 }).into_any_element(),
            None => div()
                .size(px(26.))
                .flex()
                .items_center()
                .justify_center()
                .font_family(ICONS)
                .text_size(px(18.))
                .text_color(rgba(th().faint))
                .child("\u{E7C3}")
                .into_any_element(),
        };

        let mut actions = div().flex().flex_none().items_center().gap(px(2.));
        match item.status {
            Status::Running => {
                actions = actions
                    .child(self.download_action(("download-pause", id), "\u{E769}", t("Mettre en pause", "Pause"), cx, move |this, _, _| {
                        this.engine.send(Cmd::DownloadPause { id })
                    }))
                    .child(self.download_action(("download-cancel", id), "\u{E711}", t("Annuler", "Cancel"), cx, move |this, _, _| {
                        this.engine.send(Cmd::DownloadCancel { id })
                    }));
            }
            Status::Paused => {
                actions = actions
                    .child(self.download_action(("download-resume", id), "\u{E768}", t("Reprendre", "Resume"), cx, move |this, _, _| {
                        this.engine.send(Cmd::DownloadResume { id })
                    }))
                    .child(self.download_action(("download-cancel", id), "\u{E711}", t("Annuler", "Cancel"), cx, move |this, _, _| {
                        this.engine.send(Cmd::DownloadCancel { id })
                    }));
            }
            Status::Done | Status::Failed | Status::Cancelled => {
                if openable {
                    actions = actions.child(self.download_action(
                        ("download-reveal", id),
                        "\u{E838}",
                        t("Afficher dans le dossier", "Show in folder"),
                        cx,
                        move |this, _, _| this.download_reveal(id),
                    ));
                } else if item.url.starts_with("http") {
                    actions = actions.child(self.download_action(
                        ("download-retry", id),
                        "\u{E72C}",
                        t("Télécharger à nouveau", "Download again"),
                        cx,
                        move |this, _, cx| this.download_retry(id, cx),
                    ));
                }
                actions = actions.child(self.download_action(
                    ("download-remove", id),
                    "\u{E711}",
                    t("Retirer de la liste", "Remove from list"),
                    cx,
                    move |this, _, _| this.download_remove(id),
                ));
            }
        }

        // La barre d'avancement : un trait clair sur une piste à peine visible.
        let bar = item.active().then(|| {
            let fraction = item.fraction();
            div()
                .mt(px(7.))
                .h(px(2.))
                .w_full()
                .rounded(px(1.))
                .bg(rgba(0xffffff14))
                .children(fraction.map(|fraction| {
                    div()
                        .h_full()
                        .w(gpui::relative(fraction.max(0.01)))
                        .rounded(px(1.))
                        .bg(rgb(th().text))
                        .opacity(if item.status == Status::Paused { 0.35 } else { 0.8 })
                }))
        });

        div()
            .id(("download", id))
            .min_h(px(58.))
            .px(px(10.))
            .py(px(9.))
            .flex()
            .items_center()
            .gap(px(12.))
            .rounded(px(10.))
            .hover(|style| style.bg(rgba(th().hover)))
            .when(openable, |row| {
                row.cursor_pointer().on_click(cx.listener(move |this, _, _, cx| {
                    this.download_open(id);
                    cx.notify();
                }))
            })
            .child(div().size(px(26.)).flex_none().child(icon))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .overflow_hidden().line_clamp(1).text_ellipsis()
                            .text_size(px(13.))
                            .text_color(if faded { rgb(th().dim) } else { rgb(th().text) })
                            .when(missing, |name| name.line_through())
                            .child(name),
                    )
                    .child(
                        div()
                            .mt(px(2.))
                            .overflow_hidden().line_clamp(1).text_ellipsis()
                            .text_size(px(11.5))
                            .text_color(rgb(th().dim))
                            .child(detail(item, missing)),
                    )
                    .children(bar),
            )
            .child(actions)
            .into_any_element()
    }

    pub(super) fn downloads_panel(&self, bounds: Bounds<Pixels>, cx: &mut Context<Self>) -> AnyElement {
        let query = self.downloads.search.read(cx).text().to_string();
        let items = self.downloads.list.matching(&query);
        let empty = self.downloads.list.items.is_empty();
        let (opacity, _) = self.downloads.appearing();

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
                    .text_size(px(15.))
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .child(t("Téléchargements", "Downloads")),
            )
            .when(!empty, |header| header.child(self.field("downloads-search", &self.downloads.search, 190., cx)))
            .child(self.pill("downloads-folder", t("Ouvrir le dossier", "Open folder"), false, cx, |_, _, _| {
                downloads::open_folder();
            }))
            .when(self.downloads.list.items.iter().any(|item| !item.active()), |header| {
                header.child(self.pill("downloads-clear", t("Effacer la liste", "Clear list"), false, cx, |this, _, _| {
                    this.downloads_clear();
                }))
            })
            .child(
                div()
                    .id("downloads-close")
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
                    .on_click(cx.listener(|this, _, _, cx| this.close_downloads(cx)))
                    .child("\u{E8BB}"),
            );

        let content = if items.is_empty() {
            let (title, hint) = if empty {
                (
                    t("Aucun téléchargement", "No downloads"),
                    t("Les fichiers que vous téléchargez apparaîtront ici.", "Files you download will show up here."),
                )
            } else {
                (t("Aucun résultat", "No results"), t("Aucun fichier ne porte ce nom.", "No file has that name."))
            };
            div()
                .flex_1()
                .min_h_0()
                .pb(px(40.))
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(6.))
                .child(
                    div()
                        .mb(px(10.))
                        .font_family(ICONS)
                        .text_size(px(26.))
                        .text_color(rgba(th().faint))
                        .child("\u{E896}"),
                )
                .child(div().text_size(px(14.)).child(title))
                .child(div().text_size(px(12.)).text_color(rgb(th().dim)).child(hint))
                .into_any_element()
        } else {
            div()
                .id("downloads-list")
                .flex_1()
                .min_h_0()
                .px(px(12.))
                .pb(px(12.))
                .flex()
                .flex_col()
                .gap(px(2.))
                .overflow_y_scroll()
                .children(items.into_iter().map(|item| self.download_row(item, cx)))
                .into_any_element()
        };

        let footer = self.private.then(|| {
            div()
                .h(px(34.))
                .flex_none()
                .px(px(22.))
                .flex()
                .items_center()
                .border_t_1()
                .border_color(rgba(th().stroke))
                .text_size(px(11.5))
                .text_color(rgb(th().dim))
                .child(t(
                    "Navigation privée : cette liste s'efface à la fermeture de la fenêtre. Les fichiers, eux, restent.",
                    "Private window: this list is forgotten when the window closes. The files stay.",
                ))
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
            .child(
                div()
                    .size_full()
                    .flex()
                    .flex_col()
                    .opacity(opacity)
                    .child(header)
                    .child(content)
                    .children(footer),
            )
            .into_any_element()
    }

    /// Le bouton de la barre latérale : la flèche, entourée d'un anneau tant
    /// qu'un fichier arrive.
    pub(super) fn downloads_button(&self, cx: &mut Context<Self>) -> AnyElement {
        let overall = self.downloads.list.overall();
        let lit = overall.is_some() || self.downloads.open;
        div()
            .id("downloads")
            .relative()
            .size(px(28.))
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .rounded(px(8.))
            .font_family(ICONS)
            .text_size(if overall.is_some() { px(10.) } else { px(13.) })
            .text_color(if lit { rgb(th().text) } else { rgb(th().dim) })
            .cursor_pointer()
            .hover(|style| style.bg(rgba(th().hover)).text_color(rgb(th().text)))
            .tooltip(|_window, cx| cx.new(|_| Tip(t("Téléchargements (Ctrl+J)", "Downloads (Ctrl+J)").into())).into())
            .on_click(cx.listener(|this, _, window, cx| this.run(Command::Downloads, window, cx)))
            .child("\u{E896}")
            .children(overall.map(|(_, fraction)| {
                div().absolute().top(px(3.)).left(px(3.)).size(px(22.)).child(ring(
                    fraction,
                    Hsla::from(rgb(th().text)),
                    Hsla::from(rgba(0xffffff2e)),
                ))
            }))
            .into_any_element()
    }

    /// La pastille de la barre latérale : ce qui arrive, ou ce qui vient
    /// d'arriver. Un clic ouvre le panneau.
    pub(super) fn downloads_pill(&self, slide: f32, cx: &mut Context<Self>) -> Option<AnyElement> {
        let overall = self.downloads.list.overall();
        let (glyph, label, side, fraction) = match overall {
            Some((count, fraction)) => {
                let label = if count == 1 {
                    self.downloads.list.active().next().map(|item| item.name().to_string()).unwrap_or_default()
                } else {
                    format!("{count} {}", t("téléchargements", "downloads"))
                };
                let paused = self.downloads.list.active().all(|item| item.status == Status::Paused);
                let side = if paused {
                    t("En pause", "Paused").to_string()
                } else {
                    fraction.map(|fraction| format!("{:.0} %", fraction * 100.0)).unwrap_or_default()
                };
                ("\u{E896}", label, side, Some(fraction))
            }
            None => {
                let (id, _) = self.downloads.finished?;
                let item = self.downloads.list.get(id)?;
                ("\u{E73E}", item.name().to_string(), t("Terminé", "Done").to_string(), None)
            }
        };
        Some(
            div()
                .id("downloads-pill")
                .relative()
                .h(px(ROW_HEIGHT))
                .flex_none()
                .cursor_pointer()
                .on_click(cx.listener(|this, _, window, cx| {
                    if !this.downloads.open {
                        this.toggle_downloads(window, cx);
                    }
                }))
                .child(self.glass_under(ROW_HEIGHT / 2., slide))
                .child(
                    div()
                        .relative()
                        .size_full()
                        .pl(px(8.))
                        .pr(px(14.))
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .text_size(px(12.5))
                        .child(
                            div()
                                .relative()
                                .size(px(22.))
                                .flex_none()
                                .flex()
                                .items_center()
                                .justify_center()
                                .font_family(ICONS)
                                .text_size(px(10.))
                                .child(glyph)
                                .children(fraction.map(|fraction| {
                                    ring(fraction, Hsla::from(rgb(th().text)), Hsla::from(rgba(0xffffff2e)))
                                })),
                        )
                        .child(div().flex_1().min_w_0().overflow_hidden().line_clamp(1).text_ellipsis().child(label))
                        .child(div().flex_none().text_size(px(11.5)).text_color(rgb(th().dim)).child(side)),
                )
                .into_any_element(),
        )
    }
}
