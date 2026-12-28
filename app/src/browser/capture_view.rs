//! La capture (Ctrl+Maj+S), côté fenêtre : le choix (page entière, partie
//! visible, zone à tracer), le tracé d'une zone, et la petite carte qui
//! annonce le résultat. Les images sont faites par `capture.rs`.
//!
//! La même carte sert aux messages de la vidéo flottante : la page est une
//! fenêtre native, un message posé dessus sans découpe ne se verrait pas.

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use gpui::{
    canvas, div, point, prelude::*, px, rgb, rgba, size, AnyElement, Bounds, Context, Corners, CursorStyle, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, RenderImage, SharedString, Size, Window,
};
use image::{Frame, RgbImage, RgbaImage};
use windows::Win32::{Foundation::HWND, UI::Input::KeyboardAndMouse::SetFocus};

use super::{motion, split::Layout, Anim, Browser, ICONS, TOP_HEIGHT};
use crate::one_line::one_line;
use crate::{
    capture::{self, Shot},
    dev::t,
    downloads,
    engine::{Cmd, TabId},
    settings::th,
    store,
};

/// Ce que reste la carte, souris ailleurs.
const CARD_LIFE: Duration = Duration::from_secs(6);
const MARGIN: f32 = 18.0;
const CHOICE_ROW: f32 = 42.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Choice {
    Full,
    Visible,
    Zone,
}

const CHOICES: [(Choice, &str, &str, &str); 3] = [
    (Choice::Full, "\u{E7C3}", "Page entière", "Full page"),
    (Choice::Visible, "\u{E7F4}", "Partie visible", "Visible part"),
    (Choice::Zone, "\u{E7A8}", "Zone à tracer", "Draw an area"),
];

/// Le résultat annoncé par la carte, gardé tant qu'elle est là.
struct Card {
    image: Arc<RgbImage>,
    png: Arc<Vec<u8>>,
    thumbnail: Arc<RenderImage>,
    /// Largeur et hauteur de la vignette.
    thumbnail_size: (f32, f32),
    title: SharedString,
    detail: SharedString,
    host: String,
    file: Option<String>,
}

enum Stage {
    Closed,
    Choosing(usize),
    /// Le temps que la page soit prise : `true`, page entière (c'est long, on
    /// le dit).
    Working(bool),
    /// La photo de la page, et la zone qu'on y trace (pixels de l'image).
    Zone { tab: TabId, image: Arc<RgbImage>, shown: Arc<RenderImage>, from: Option<Point<f32>>, to: Point<f32> },
    Card(Card),
    Notice(SharedString),
}

pub(super) struct CaptureState {
    stage: Stage,
    /// Chaque étape a son numéro : la réponse d'une capture abandonnée est
    /// reconnue et jetée.
    serial: u64,
    since: Instant,
    hovered: bool,
    appear: Anim,
    /// Les images qui ne servent plus, à rendre à gpui.
    stale: Vec<Arc<RenderImage>>,
}

impl Default for CaptureState {
    fn default() -> Self {
        Self { stage: Stage::Closed, serial: 0, since: Instant::now(), hovered: false, appear: Anim::at(1.0), stale: Vec::new() }
    }
}

impl CaptureState {
    /// Choisir ou tracer : le clavier est à l'interface.
    pub(super) fn wants_keyboard(&self) -> bool {
        matches!(self.stage, Stage::Choosing(_) | Stage::Zone { .. })
    }

    /// L'étape couvre-t-elle toute la page ? (sa découpe n'a pas de bord rond)
    pub(super) fn covers(&self) -> bool {
        matches!(self.stage, Stage::Zone { .. })
    }
}

fn to_render(image: &RgbImage) -> Arc<RenderImage> {
    // gpui attend l'ordre bleu, vert, rouge.
    let mut pixels = Vec::with_capacity(image.as_raw().len() / 3 * 4);
    for pixel in image.as_raw().chunks_exact(3) {
        pixels.extend_from_slice(&[pixel[2], pixel[1], pixel[0], 255]);
    }
    let buffer = RgbaImage::from_raw(image.width(), image.height(), pixels).unwrap_or_default();
    Arc::new(RenderImage::new(vec![Frame::new(buffer)]))
}

/// La vignette : l'image entière si elle tient dans le cadre, sinon son haut.
/// Rend ses pixels à `scale` et sa taille logique.
fn thumbnail(image: &RgbImage, scale: f32) -> (RgbImage, (f32, f32)) {
    const ROOM: (f32, f32) = (96.0, 64.0);
    let (width, height) = (image.width().max(1), image.height().max(1));
    // (une page entière serait un fil : on n'en montre que le haut)
    let height = height.min((width as f32 * ROOM.1 / ROOM.0 * 1.2).ceil() as u32).max(1);
    let ratio = (ROOM.0 / width as f32).min(ROOM.1 / height as f32).min(1.0 / scale);
    let shown = ((width as f32 * ratio).max(4.0), (height as f32 * ratio).max(4.0));
    let pixels = (((shown.0 * scale).round() as u32).max(1), ((shown.1 * scale).round() as u32).max(1));
    let top = image::imageops::crop_imm(image, 0, 0, width, height);
    (image::imageops::thumbnail(&*top, pixels.0, pixels.1), shown)
}

/// Le rectangle entre deux coins, en pixels entiers de l'image, dans l'image.
fn zone(from: Point<f32>, to: Point<f32>, (width, height): (u32, u32)) -> (u32, u32, u32, u32) {
    let side = |a: f32, b: f32, most: u32| {
        let low = a.min(b).round().clamp(0.0, most as f32) as u32;
        let high = a.max(b).round().clamp(0.0, most as f32) as u32;
        (low, high - low)
    };
    let (x, w) = side(from.x, to.x, width);
    let (y, h) = side(from.y, to.y, height);
    (x, y, w, h)
}

/// La découpe de toute la page (pixels du cadre) : ni marge ni coin rond.
pub(super) fn whole_cutout(page: Bounds<Pixels>, page_left: f32, scale: f32) -> [i32; 5] {
    let pixels = |length: f32| (length * scale).round() as i32;
    let (x, y) = (f32::from(page.origin.x) - page_left, f32::from(page.origin.y));
    [pixels(x), pixels(y), pixels(f32::from(page.size.width)), pixels(f32::from(page.size.height)), 0]
}

impl Browser {
    /// La page active : toute la zone, ou sa moitié de la vue partagée.
    pub(super) fn split_active_bounds(&self, page: Bounds<Pixels>, layout: Option<Layout>) -> Bounds<Pixels> {
        let Some(shared) = layout else { return page };
        let Some((left, right)) = self.split_active_span(f32::from(page.origin.x), layout) else { return page };
        let top = f32::from(page.origin.y) + shared.left.y;
        Bounds::new(point(px(left), px(top)), size(px(right - left), px(shared.left.h)))
    }

    fn capture_stage(&mut self, stage: Stage, cx: &mut Context<Self>) {
        // (une seule découpe à la fois : la recherche cède la place à la carte)
        if matches!(stage, Stage::Card(_) | Stage::Notice(_)) && self.find_visible() {
            self.close_find(cx);
        }
        let capture = &mut self.capture;
        match std::mem::replace(&mut capture.stage, stage) {
            Stage::Zone { shown, .. } => capture.stale.push(shown),
            Stage::Card(card) => capture.stale.push(card.thumbnail),
            _ => {}
        }
        capture.serial += 1;
        capture.since = Instant::now();
        capture.hovered = false;
        capture.appear = Anim::at(0.0);
        capture.appear.go(1.0, motion::spec((0.16, motion::OUT_QUART)));
        cx.notify();
    }

    /// Une phrase sur la page, dans la carte du bas à droite.
    pub(super) fn notice_say(&mut self, text: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.capture_stage(Stage::Notice(text.into()), cx);
    }

    /// Ctrl+Maj+S : ouvre le choix, ou le referme.
    pub(super) fn capture_open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.capture.wants_keyboard() {
            return self.capture_close(cx);
        }
        if matches!(self.capture.stage, Stage::Working(_)) {
            return;
        }
        if self.active.is_none() {
            return self.notice_say(t("Aucune page à capturer", "No page to capture"), cx);
        }
        self.bar = None;
        self.panel = None;
        self.tab_menu = None;
        self.whats_new = None;
        self.downloads.open = false;
        self.history_panel.open = false;
        self.bookmarks_panel.open = false;
        self.closed_panel.open = false;
        self.close_find(cx);
        if self.tweaks.open {
            self.close_tweaks(cx);
        }
        self.capture_keyboard(window);
        self.capture_stage(Stage::Choosing(0), cx);
    }

    fn capture_keyboard(&self, window: &mut Window) {
        unsafe {
            let _ = SetFocus(Some(HWND(self.hwnd as *mut _)));
        }
        window.focus(&self.focus);
    }

    pub(super) fn capture_close(&mut self, cx: &mut Context<Self>) {
        let keyboard = self.capture.wants_keyboard();
        self.capture_stage(Stage::Closed, cx);
        if keyboard && let Some(id) = self.active {
            self.engine.send(Cmd::Focus { id });
        }
    }

    /// Un autre panneau s'ouvre : le choix ou le tracé lui laisse la place.
    pub(super) fn capture_yield(&mut self, cx: &mut Context<Self>) {
        if self.capture.wants_keyboard() {
            self.capture_stage(Stage::Closed, cx);
        }
    }

    /// Les touches du choix et du tracé ; rend `true` si elles ont servi.
    pub(super) fn capture_key(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        match (&mut self.capture.stage, key) {
            (Stage::Choosing(_) | Stage::Zone { .. }, "escape") => self.capture_close(cx),
            (Stage::Choosing(index), "down" | "up") => {
                let step = if key == "down" { 1 } else { CHOICES.len() - 1 };
                *index = (*index + step) % CHOICES.len();
                cx.notify();
            }
            (Stage::Choosing(index), "enter") => {
                let choice = CHOICES[*index].0;
                self.capture_start(choice, window, cx);
            }
            _ => return false,
        }
        true
    }

    /// À chaque image : la carte s'en va d'elle-même, et le choix se referme
    /// quand autre chose s'ouvre ou que l'onglet change.
    pub(super) fn capture_tick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for image in self.capture.stale.drain(..) {
            let _ = window.drop_image(image);
        }
        if matches!(self.capture.stage, Stage::Closed) {
            return;
        }
        if !self.capture.appear.done() {
            cx.notify();
        }
        let covered = self.bar.is_some()
            || self.panel.is_some()
            || self.whats_new.is_some()
            || self.downloads.open
            || self.history_panel.open
            || self.bookmarks_panel.open
            || self.closed_panel.open;
        match &self.capture.stage {
            Stage::Choosing(_) if covered || self.active.is_none() => self.capture_stage(Stage::Closed, cx),
            Stage::Zone { tab, .. } if covered || self.active != Some(*tab) => self.capture_stage(Stage::Closed, cx),
            Stage::Card(_) | Stage::Notice(_) => {
                let life = if matches!(self.capture.stage, Stage::Notice(_)) { CARD_LIFE / 2 } else { CARD_LIFE };
                if self.find_visible() {
                    self.capture_close(cx);
                } else if self.capture.hovered {
                    self.capture.since = Instant::now();
                } else if self.capture.since.elapsed() > life {
                    self.capture_close(cx);
                }
            }
            _ => {}
        }
    }

    fn capture_host(&self) -> String {
        self.active_tab().map(|tab| store::display_host(&tab.url).to_string()).unwrap_or_default()
    }

    fn capture_start(&mut self, choice: Choice, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.active else {
            return self.notice_say(t("Aucune page à capturer", "No page to capture"), cx);
        };
        let host = self.capture_host();
        self.capture_stage(Stage::Working(choice == Choice::Full), cx);
        self.engine.send(Cmd::Focus { id: tab });
        let serial = self.capture.serial;
        let scale = window.scale_factor();
        let devtools = self.engine.devtools();
        let shot = if choice == Choice::Full { Shot::Full } else { Shot::Visible };
        let taken = cx.background_spawn(async move {
            let picture = capture::take(&devtools, tab, shot, scale)?;
            let shown = (choice == Choice::Zone).then(|| to_render(&picture.image));
            Ok::<_, String>((picture, shown))
        });
        cx.spawn_in(window, async move |this, cx| {
            let taken = taken.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.capture.serial != serial {
                    return;
                }
                match taken {
                    Err(_) if this.active != Some(tab) => {
                        this.notice_say(t("Capture arrêtée : l'onglet a été quitté", "Capture stopped: you left the tab"), cx)
                    }
                    Err(_) => this.notice_say(t("Cette page ne peut pas être capturée", "This page cannot be captured"), cx),
                    Ok((picture, Some(shown))) => {
                        this.capture_keyboard(window);
                        let image = Arc::new(picture.image);
                        this.capture_stage(Stage::Zone { tab, image, shown, from: None, to: point(0.0, 0.0) }, cx);
                    }
                    Ok((picture, None)) => {
                        let note = if picture.cut {
                            Some(t("Page trop longue : fin non prise", "Page too long: end left out"))
                        } else if picture.inner {
                            Some(t("Partie visible seulement", "Visible part only"))
                        } else {
                            None
                        };
                        this.capture_finish(Arc::new(picture.image), host, note, window, cx);
                    }
                }
            });
        })
        .detach();
    }

    /// Copie et enregistre une image, puis l'annonce. En navigation privée,
    /// rien n'est écrit sur le disque : la carte propose de le faire.
    fn capture_finish(&mut self, image: Arc<RgbImage>, host: String, note: Option<&'static str>, window: &mut Window, cx: &mut Context<Self>) {
        let keep = !self.private;
        let scale = window.scale_factor();
        let serial = self.capture.serial;
        let finished = cx.background_spawn(async move {
            let png = Arc::new(capture::png(&image));
            let copied = capture::copy(&image, &png).is_ok();
            let file = keep.then(|| capture::save(&png, &host));
            let (small, thumbnail_size) = thumbnail(&image, scale);
            let lost = matches!(file, Some(Err(_)));
            let file = file.and_then(Result::ok);
            let title = match (copied, file.is_some()) {
                (true, true) => t("Copiée et enregistrée", "Copied and saved"),
                (true, false) if lost => t("Copiée, pas enregistrée", "Copied, not saved"),
                (true, false) => t("Capture copiée", "Capture copied"),
                (false, true) => t("Enregistrée, pas copiée", "Saved, not copied"),
                (false, false) => t("Copie impossible", "Could not copy"),
            };
            let detail = match note {
                Some(note) => note.to_string(),
                None => format!("{} × {} px", image.width(), image.height()),
            };
            Card { thumbnail: to_render(&small), thumbnail_size, title: title.into(), detail: detail.into(), image, png, host, file }
        });
        cx.spawn(async move |this, cx| {
            let card = finished.await;
            let _ = this.update(cx, |this, cx| {
                if this.capture.serial == serial {
                    this.capture_stage(Stage::Card(card), cx);
                }
            });
        })
        .detach();
    }

    /// Le bouton de la souris est lâché : la zone tracée est prise. Un simple
    /// clic ne prend rien.
    fn capture_zone_taken(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Stage::Zone { image, from, to, .. } = &mut self.capture.stage else { return };
        let Some(from) = from.take() else { return };
        let (x, y, w, h) = zone(from, *to, image.dimensions());
        if w < 5 || h < 5 {
            return cx.notify();
        }
        let part = Arc::new(image::imageops::crop_imm(&**image, x, y, w, h).to_image());
        let host = self.capture_host();
        if let Some(id) = self.active {
            self.engine.send(Cmd::Focus { id });
        }
        self.capture_stage(Stage::Working(false), cx);
        self.capture_finish(part, host, None, window, cx);
    }

    fn capture_copy_again(&mut self, cx: &mut Context<Self>) {
        let Stage::Card(card) = &self.capture.stage else { return };
        let (image, png, serial) = (card.image.clone(), card.png.clone(), self.capture.serial);
        let copying = cx.background_spawn(async move { capture::copy(&image, &png).is_ok() });
        cx.spawn(async move |this, cx| {
            let done = copying.await;
            let _ = this.update(cx, |this, cx| {
                if this.capture.serial == serial && let Stage::Card(card) = &mut this.capture.stage {
                    card.title = if done { t("Capture copiée", "Capture copied") } else { t("Copie impossible", "Could not copy") }.into();
                    this.capture.since = Instant::now();
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Enregistre à la demande (navigation privée, ou un premier échec).
    fn capture_save(&mut self, cx: &mut Context<Self>) {
        let Stage::Card(card) = &mut self.capture.stage else { return };
        match capture::save(&card.png, &card.host) {
            Ok(file) => {
                card.file = Some(file);
                card.title = t("Capture enregistrée", "Capture saved").into();
            }
            Err(_) => card.title = t("Enregistrement impossible", "Could not save").into(),
        }
        self.capture.since = Instant::now();
        cx.notify();
    }

    /// Essais : `capture`, `capture-full`, `capture-visible`, `capture-zone`,
    /// `capture-drag:x1,y1,x2,y2` (pixels de l'image), `capture-drag-hold`,
    /// `capture-copy`, `capture-save`, `capture-hold`, `capture-close`.
    pub(super) fn capture_dev_action(&mut self, name: &str, argument: &str, window: &mut Window, cx: &mut Context<Self>) {
        match name {
            "capture" => self.capture_open(window, cx),
            "capture-full" => self.capture_start(Choice::Full, window, cx),
            "capture-visible" => self.capture_start(Choice::Visible, window, cx),
            "capture-zone" => self.capture_start(Choice::Zone, window, cx),
            "capture-drag" | "capture-drag-hold" => {
                let at: Vec<f32> = argument.split(',').filter_map(|part| part.trim().parse().ok()).collect();
                if let (Stage::Zone { from, to, .. }, [x1, y1, x2, y2]) = (&mut self.capture.stage, &at[..]) {
                    (*from, *to) = (Some(point(*x1, *y1)), point(*x2, *y2));
                }
                if name == "capture-drag" {
                    self.capture_zone_taken(window, cx);
                }
            }
            "capture-copy" => self.capture_copy_again(cx),
            "capture-save" => self.capture_save(cx),
            "capture-hold" => self.capture.hovered = true,
            "capture-close" => self.capture_close(cx),
            _ => {}
        }
        cx.notify();
    }

    // ---------- dessin ----------

    /// Où se pose l'étape en cours. `page` : la page active, seule ou dans sa
    /// moitié de la vue partagée.
    pub(super) fn capture_bounds(&self, page: Bounds<Pixels>, view: Size<Pixels>) -> Option<Bounds<Pixels>> {
        let (left, width) = (f32::from(page.origin.x), f32::from(page.size.width));
        let corner = |w: f32, h: f32| {
            let w = w.min(width - 2.0 * MARGIN);
            Bounds::new(
                point(px((left + width - w - MARGIN).round()), px((f32::from(view.height) - h - MARGIN).round())),
                size(px(w), px(h)),
            )
        };
        Some(match &self.capture.stage {
            Stage::Closed | Stage::Working(false) => return None,
            Stage::Choosing(_) => {
                let w = 320f32.min(width - 2.0 * MARGIN);
                let h = CHOICE_ROW * CHOICES.len() as f32 + 18.0;
                Bounds::new(point(px((left + (width - w) / 2.0).round()), px(TOP_HEIGHT + 24.0)), size(px(w), px(h)))
            }
            Stage::Zone { .. } => page,
            Stage::Working(true) => corner(250.0, 46.0),
            Stage::Notice(_) => corner(350.0, 46.0),
            Stage::Card(_) => corner(350.0, 136.0),
        })
    }

    fn capture_plate(&self, bounds: Bounds<Pixels>) -> gpui::Div {
        div()
            .absolute()
            .left(bounds.origin.x)
            .top(bounds.origin.y)
            .w(bounds.size.width)
            .h(bounds.size.height)
            .rounded(px(15.))
            .bg(rgb(th().panel))
            .border_1()
            .border_color(rgba(th().stroke))
            .map(super::look::raised)
            .overflow_hidden()
            .occlude()
    }

    pub(super) fn capture_panel(&self, bounds: Bounds<Pixels>, scale: f32, cx: &mut Context<Self>) -> AnyElement {
        let appear = self.capture.appear.value();
        match &self.capture.stage {
            Stage::Closed => div().into_any_element(),
            Stage::Choosing(selected) => self.capture_choices(*selected, bounds, appear, cx),
            Stage::Working(_) => self.capture_line(bounds, "\u{E722}", t("Capture de la page…", "Capturing the page…").into(), appear, cx),
            Stage::Notice(text) => self.capture_line(bounds, "\u{E946}", text.clone(), appear, cx),
            Stage::Card(card) => self.capture_card(card, bounds, appear, cx),
            Stage::Zone { image, shown, from, to, .. } => {
                let chosen = from.map(|from| zone(from, *to, image.dimensions()));
                self.capture_zone(image.dimensions(), shown.clone(), chosen, bounds, scale, cx)
            }
        }
    }

    fn capture_line(&self, bounds: Bounds<Pixels>, glyph: &'static str, text: SharedString, appear: f32, cx: &mut Context<Self>) -> AnyElement {
        self.capture_plate(bounds)
            .id("capture-line")
            .on_hover(cx.listener(|this, over: &bool, _, _| this.capture.hovered = *over))
            .child(
                div()
                    .size_full()
                    .px(px(16.))
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .opacity(appear)
                    .child(div().flex_none().font_family(ICONS).text_size(px(14.)).text_color(rgb(th().dim)).child(glyph))
                    .child(div().flex_1().min_w_0().overflow_hidden().child(one_line(text))),
            )
            .into_any_element()
    }

    fn capture_choices(&self, selected: usize, bounds: Bounds<Pixels>, appear: f32, cx: &mut Context<Self>) -> AnyElement {
        let mut rows = Vec::new();
        for (index, &(choice, glyph, french, english)) in CHOICES.iter().enumerate() {
            rows.push(
                div()
                    .id(("capture-choice", index))
                    .h(px(CHOICE_ROW))
                    .flex_none()
                    .px(px(12.))
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .rounded(px(10.))
                    .cursor_pointer()
                    .when(index == selected, |row| row.bg(rgba(th().hover)))
                    .on_hover(cx.listener(move |this, over: &bool, _, cx| {
                        if *over && let Stage::Choosing(selected) = &mut this.capture.stage {
                            *selected = index;
                            cx.notify();
                        }
                    }))
                    .on_click(cx.listener(move |this, _, window, cx| this.capture_start(choice, window, cx)))
                    .child(div().w(px(18.)).flex_none().font_family(ICONS).text_size(px(14.)).text_color(rgb(th().dim)).child(glyph))
                    .child(div().flex_1().min_w_0().child(t(french, english))),
            );
        }
        // (un clic à côté referme, comme pour les autres panneaux)
        self.capture_plate(bounds)
            .id("capture-choices")
            .on_mouse_down_out(cx.listener(|this, _, _, cx| this.capture_close(cx)))
            .child(div().size_full().p(px(8.)).flex().flex_col().opacity(appear).children(rows))
            .into_any_element()
    }

    fn capture_button(
        &self,
        id: &'static str,
        label: &'static str,
        cx: &mut Context<Self>,
        on: impl Fn(&mut Self, &mut Context<Self>) + 'static,
    ) -> AnyElement {
        div()
            .id(id)
            .h(px(30.))
            .flex_1()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(9.))
            .bg(rgba(th().hover))
            .text_size(px(12.5))
            .cursor_pointer()
            .hover(|style| style.bg(rgba(th().stroke)))
            .on_click(cx.listener(move |this, _, _, cx| on(this, cx)))
            .child(label)
            .into_any_element()
    }

    fn capture_card(&self, card: &Card, bounds: Bounds<Pixels>, appear: f32, cx: &mut Context<Self>) -> AnyElement {
        let mut buttons = Vec::new();
        if let Some(file) = card.file.clone() {
            let shown = file.clone();
            buttons.push(self.capture_button("capture-open", t("Ouvrir", "Open"), cx, move |_, _| downloads::open(&file)));
            buttons.push(self.capture_button("capture-reveal", t("Dossier", "Folder"), cx, move |_, _| downloads::reveal(&shown)));
        } else {
            buttons.push(self.capture_button("capture-save", t("Enregistrer", "Save"), cx, |this, cx| this.capture_save(cx)));
        }
        buttons.push(self.capture_button("capture-copy", t("Copier", "Copy"), cx, |this, cx| this.capture_copy_again(cx)));
        let name = card.file.as_deref().and_then(|file| file.rsplit(['\\', '/']).next()).unwrap_or("").to_string();
        let (wide, tall) = card.thumbnail_size;
        let line = |text: SharedString| div().min_w_0().overflow_hidden().child(one_line(text));
        let picture = div()
            .w(px(98.))
            .h(px(66.))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(8.))
            .bg(rgba(th().hover))
            .child(gpui::img(card.thumbnail.clone()).w(px(wide)).h(px(tall)).rounded(px(5.)));
        let texts = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(3.))
            .child(line(card.title.clone()).font_weight(gpui::FontWeight::MEDIUM))
            .child(line(card.detail.clone()).text_size(px(11.5)).text_color(rgb(th().dim)))
            .when(!name.is_empty(), |column| column.child(line(name.into()).text_size(px(11.5)).text_color(rgb(th().dim))));
        let close = div()
            .id("capture-close")
            .size(px(24.))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(7.))
            .font_family(ICONS)
            .text_size(px(9.))
            .text_color(rgb(th().dim))
            .cursor_pointer()
            .hover(|style| style.bg(rgba(th().hover)).text_color(rgb(th().text)))
            .on_click(cx.listener(|this, _, _, cx| this.capture_close(cx)))
            .child("\u{E8BB}");
        self.capture_plate(bounds)
            .id("capture-card")
            .on_hover(cx.listener(|this, over: &bool, _, _| this.capture.hovered = *over))
            .child(
                div()
                    .size_full()
                    .p(px(12.))
                    .flex()
                    .flex_col()
                    .justify_between()
                    .opacity(appear)
                    .child(div().h(px(68.)).flex().items_center().gap(px(12.)).child(picture).child(texts).child(div().h_full().flex_none().child(close)))
                    .child(div().flex().gap(px(6.)).children(buttons)),
            )
            .into_any_element()
    }

    /// La photo de la page à sa place exacte, voilée sauf la zone tracée.
    fn capture_zone(
        &self,
        (width, height): (u32, u32),
        shown: Arc<RenderImage>,
        chosen: Option<(u32, u32, u32, u32)>,
        bounds: Bounds<Pixels>,
        scale: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let origin = bounds.origin;
        // Un point de la fenêtre, en pixels de l'image.
        let at = move |position: Point<Pixels>| {
            point(f32::from(position.x - origin.x) * scale, f32::from(position.y - origin.y) * scale)
        };
        let logical = move |pixels: u32| px(pixels as f32 / scale);
        let chosen = chosen.filter(|zone| zone.2 > 0 && zone.3 > 0);
        let veil = rgba(0x0000008c);
        let photo = canvas(
            |_, _, _| {},
            move |_, _, window, _| {
                let at = |x: u32, y: u32, w: u32, h: u32| {
                    Bounds::new(point(origin.x + logical(x), origin.y + logical(y)), size(logical(w), logical(h)))
                };
                let _ = window.paint_image(at(0, 0, width, height), Corners::default(), shown, 0, false);
                let Some((x, y, w, h)) = chosen else {
                    return window.paint_quad(gpui::fill(bounds, veil));
                };
                let hole = at(x, y, w, h);
                let band = |left, top, right, bottom| Bounds::from_corners(point(left, top), point(right, bottom));
                for part in [
                    band(bounds.left(), bounds.top(), bounds.right(), hole.top()),
                    band(bounds.left(), hole.bottom(), bounds.right(), bounds.bottom()),
                    band(bounds.left(), hole.top(), hole.left(), hole.bottom()),
                    band(hole.right(), hole.top(), bounds.right(), hole.bottom()),
                ] {
                    window.paint_quad(gpui::fill(part, veil));
                }
                window.paint_quad(gpui::outline(hole, rgba(0xffffffd9), gpui::BorderStyle::Solid));
            },
        )
        .absolute()
        .size_full();
        let label = |text: SharedString| {
            div()
                .px(px(12.))
                .h(px(30.))
                .flex()
                .items_center()
                .rounded(px(10.))
                .bg(rgb(th().panel))
                .border_1()
                .border_color(rgba(th().stroke))
                .child(text)
        };
        // Les dimensions, sous la zone ; dedans si elle touche le bas.
        let measure = chosen.map(|(x, y, w, h)| {
            let (left, bottom) = (x as f32 / scale, (y + h) as f32 / scale);
            let most = (f32::from(bounds.size.width) - 140.0, f32::from(bounds.size.height) - 40.0);
            let top = if bottom + 8.0 > most.1 { bottom - 38.0 } else { bottom + 8.0 };
            div()
                .absolute()
                .left(px(left.min(most.0).max(0.0)))
                .top(px(top.min(most.1).max(0.0)))
                .text_size(px(12.))
                .child(label(format!("{w} × {h} px").into()))
        });
        let hint = chosen.is_none().then(|| {
            div().absolute().top(px(TOP_HEIGHT + 24.)).left_0().w_full().flex().justify_center().child(label(
                t("Tracez la zone à capturer. Échap pour annuler.", "Draw the area to capture. Esc to cancel.").into(),
            ))
        });
        div()
            .id("capture-zone")
            .absolute()
            .left(origin.x)
            .top(origin.y)
            .w(bounds.size.width)
            .h(bounds.size.height)
            .overflow_hidden()
            .occlude()
            .bg(rgb(th().panel))
            .cursor(CursorStyle::Crosshair)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    if let Stage::Zone { from, to, .. } = &mut this.capture.stage {
                        (*from, *to) = (Some(at(event.position)), at(event.position));
                        cx.notify();
                    }
                }),
            )
            .on_mouse_move(cx.listener(move |this, event: &MouseMoveEvent, _, cx| {
                if let Stage::Zone { from: Some(_), to, .. } = &mut this.capture.stage {
                    *to = at(event.position);
                    cx.notify();
                }
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(|this, _: &MouseUpEvent, window, cx| this.capture_zone_taken(window, cx)))
            .on_mouse_up_out(MouseButton::Left, cx.listener(|this, _: &MouseUpEvent, window, cx| this.capture_zone_taken(window, cx)))
            .child(photo)
            .children(hint)
            .children(measure)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zone_is_the_same_in_every_direction() {
        let size = (100, 80);
        assert_eq!(zone(point(10.0, 20.0), point(40.0, 60.0), size), (10, 20, 30, 40));
        assert_eq!(zone(point(40.0, 60.0), point(10.0, 20.0), size), (10, 20, 30, 40));
        assert_eq!(zone(point(-30.0, 50.0), point(400.0, 900.0), size), (0, 50, 100, 30));
        assert_eq!(zone(point(5.0, 5.0), point(5.0, 5.0), size), (5, 5, 0, 0));
    }

    #[test]
    fn thumbnails_fit_the_card() {
        for (width, height) in [(1400, 900), (1400, 60_000), (40, 2000), (3000, 10), (5, 5)] {
            let (small, shown) = thumbnail(&RgbImage::new(width, height), 1.5);
            assert!(shown.0 <= 96.5 && shown.1 <= 64.5, "{width} x {height} : {shown:?}");
            assert!(small.width() > 0 && small.height() > 0);
        }
    }
}
