//! Les miniatures des pages : prises, réduites, gardées, effacées.
//!
//! Elles servent à la vue d'ensemble (`overview.rs`) et à la petite carte qui
//! accompagne la souris dans la barre latérale (à la fin de ce fichier).
//!
//! - **La prise** (`Cmd::Thumbnail`) ne concerne que la page à l'écran : un peu
//!   après son chargement, et quand on la quitte. Un onglet en veille n'est
//!   donc jamais réveillé, et rien ne tourne quand rien ne change.
//! - **La réduction** (décodage, 480 pixels de large, nouveau JPEG) se fait hors
//!   du fil de l'interface.
//! - **La réserve** est bornée deux fois, en nombre et en octets ; les plus
//!   anciennes partent d'abord. Le disque en est le miroir (un fichier par
//!   onglet dans `thumbs/`), écrit par un fil à part, dans l'ordre. Une fenêtre
//!   privée n'écrit rien.
//! - **L'effacement** suit l'onglet, sa page, l'historique et les données de
//!   navigation. Une prise commencée avant un effacement est jetée à l'arrivée.

use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{mpsc, Arc},
    time::{Duration, Instant},
};

use gpui::{div, img, point, prelude::*, px, rgb, rgba, AnyElement, BoxShadow, Context, ObjectFit, RenderImage, Window};
use image::{Frame, RgbImage, RgbaImage};

use super::{motion, Anim, Browser, SIDEBAR_WIDTH};
use crate::one_line::one_line;
use crate::{
    engine::{Cmd, Event, TabId},
    settings::th,
    store,
    sync::model::page_key,
};

/// La largeur d'une miniature gardée, en pixels.
const WIDTH: u32 = 480;
const QUALITY: u8 = 82;
/// Le plafond de la réserve : en nombre, puis en octets.
const MAX_COUNT: usize = 300;
const MAX_BYTES: usize = 16 * 1024 * 1024;
/// Une page se pose avant la photographie : images et polices arrivent après
/// la fin annoncée du chargement.
const SETTLE: Duration = Duration::from_millis(900);
/// En quittant un onglet, une photographie plus jeune que cela suffit.
const FRESH: Duration = Duration::from_secs(2);
/// Le moteur n'a pas répondu : on n'attend plus.
const PATIENCE: Duration = Duration::from_millis(1500);
/// Le temps que la souris reste sur une ligne avant la carte.
const HOVER_DELAY: Duration = Duration::from_millis(600);

const MAGIC: &[u8; 4] = b"VTH1";

// ---------- la réserve ----------

#[derive(Clone)]
pub(super) struct Thumb {
    /// La page photographiée : la miniature ne vaut que pour elle.
    url: String,
    /// Quand, en secondes depuis 1970.
    at: u64,
    pub(super) jpeg: Arc<Vec<u8>>,
    /// Change à chaque prise : dit si une texture est encore la bonne.
    pub(super) stamp: u64,
}

impl Thumb {
    fn to_bytes(&self) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(16 + self.url.len() + self.jpeg.len());
        bytes.extend_from_slice(MAGIC);
        bytes.extend_from_slice(&self.at.to_le_bytes());
        bytes.extend_from_slice(&(self.url.len() as u32).to_le_bytes());
        bytes.extend_from_slice(self.url.as_bytes());
        bytes.extend_from_slice(&self.jpeg);
        bytes
    }

    fn from_bytes(bytes: &[u8]) -> Option<Self> {
        if bytes.get(..4)? != MAGIC {
            return None;
        }
        let at = u64::from_le_bytes(bytes.get(4..12)?.try_into().ok()?);
        let length = u32::from_le_bytes(bytes.get(12..16)?.try_into().ok()?) as usize;
        let url = std::str::from_utf8(bytes.get(16..16usize.checked_add(length)?)?).ok()?.to_string();
        let jpeg = bytes.get(16 + length..)?;
        (!jpeg.is_empty()).then(|| Self { url, at, jpeg: Arc::new(jpeg.to_vec()), stamp: 0 })
    }
}

#[derive(Default)]
struct Shelf {
    items: HashMap<TabId, Thumb>,
    bytes: usize,
    stamps: u64,
}

impl Shelf {
    /// Range une miniature ; rend les onglets dont la leur a dû partir.
    fn insert(&mut self, id: TabId, mut thumb: Thumb) -> Vec<TabId> {
        self.stamps += 1;
        thumb.stamp = self.stamps;
        self.remove(id);
        self.bytes += thumb.jpeg.len();
        self.items.insert(id, thumb);
        let mut gone = Vec::new();
        while self.items.len() > MAX_COUNT || self.bytes > MAX_BYTES {
            let oldest = self.items.iter().filter(|(other, _)| **other != id).min_by_key(|(_, thumb)| (thumb.at, thumb.stamp));
            let Some(oldest) = oldest.map(|(id, _)| *id) else { break };
            self.remove(oldest);
            gone.push(oldest);
        }
        gone
    }

    fn remove(&mut self, id: TabId) -> bool {
        match self.items.remove(&id) {
            Some(thumb) => {
                self.bytes -= thumb.jpeg.len();
                true
            }
            None => false,
        }
    }

    /// Retire celles que `gone` désigne, et les rend.
    fn drop_where(&mut self, gone: impl Fn(TabId, &Thumb) -> bool) -> Vec<TabId> {
        let list: Vec<TabId> = self.items.iter().filter(|(id, thumb)| gone(**id, thumb)).map(|(id, _)| *id).collect();
        for id in &list {
            self.remove(*id);
        }
        list
    }
}

// ---------- le disque ----------

enum Job {
    Write(TabId, Vec<u8>),
    Remove(Vec<TabId>),
    /// Ne garde que ces onglets.
    Keep(HashSet<TabId>),
    /// Efface tout ce qui a été pris depuis cet instant (tout, si 0), puis répond.
    Forget(u64, mpsc::Sender<()>),
}

fn file_of(folder: &Path, id: TabId) -> PathBuf {
    folder.join(format!("tab-{id}.thumb"))
}

/// Les fichiers de la réserve, avec leur onglet. Rien d'autre n'est touché.
fn files(folder: &Path) -> Vec<(TabId, PathBuf)> {
    let Ok(entries) = std::fs::read_dir(folder) else { return Vec::new() };
    entries
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            let id = name.strip_prefix("tab-")?.strip_suffix(".thumb")?.parse().ok()?;
            Some((id, entry.path()))
        })
        .collect()
}

fn work(folder: &Path, job: Job) {
    match job {
        Job::Write(id, bytes) => {
            // (par un fichier voisin : une coupure ne laisse pas une moitié d'image)
            let (path, draft) = (file_of(folder, id), folder.join("draft.tmp"));
            let _ = std::fs::create_dir_all(folder);
            if std::fs::write(&draft, bytes).is_ok() && std::fs::rename(&draft, &path).is_err() {
                let _ = std::fs::remove_file(&draft);
            }
        }
        Job::Remove(ids) => {
            for id in ids {
                let _ = std::fs::remove_file(file_of(folder, id));
            }
        }
        Job::Keep(ids) => {
            for (id, path) in files(folder) {
                if !ids.contains(&id) {
                    let _ = std::fs::remove_file(path);
                }
            }
        }
        Job::Forget(since, done) => {
            for (_, path) in files(folder) {
                let keep = since > 0 && std::fs::read(&path).ok().and_then(|bytes| Thumb::from_bytes(&bytes)).is_some_and(|thumb| thumb.at < since);
                if !keep {
                    let _ = std::fs::remove_file(path);
                }
            }
            let _ = done.send(());
        }
    }
}

/// Relit les miniatures des onglets donnés.
fn load(folder: &Path, wanted: &HashMap<TabId, String>) -> Vec<(TabId, Thumb)> {
    files(folder)
        .into_iter()
        .filter(|(id, _)| wanted.contains_key(id))
        .filter_map(|(id, path)| Some((id, Thumb::from_bytes(&std::fs::read(path).ok()?)?)))
        .collect()
}

// ---------- les images ----------

fn render_image(image: RgbImage) -> Option<Arc<RenderImage>> {
    let (width, height) = image.dimensions();
    // (gpui attend l'ordre bleu, vert, rouge)
    let mut pixels = Vec::with_capacity(width as usize * height as usize * 4);
    for pixel in image.pixels() {
        pixels.extend_from_slice(&[pixel.0[2], pixel.0[1], pixel.0[0], 255]);
    }
    Some(Arc::new(RenderImage::new(vec![Frame::new(RgbaImage::from_raw(width, height, pixels)?)])))
}

/// Une image prête à peindre, recoupée à ces proportions (largeur / hauteur) :
/// le haut de la page reste, le bas ou les côtés partent.
pub(super) fn picture(jpeg: &[u8], aspect: Option<f32>) -> Option<Arc<RenderImage>> {
    let decoded = image::load_from_memory_with_format(jpeg, image::ImageFormat::Jpeg).ok()?.to_rgb8();
    let (width, height) = decoded.dimensions();
    let Some(aspect) = aspect else { return render_image(decoded) };
    let (x, w, h) = crop(width, height, aspect);
    if (w, h) == (width, height) {
        return render_image(decoded);
    }
    render_image(image::imageops::crop_imm(&decoded, x, 0, w, h).to_image())
}

/// La plus grande découpe de ces proportions : (gauche, largeur, hauteur).
fn crop(width: u32, height: u32, aspect: f32) -> (u32, u32, u32) {
    let tall = (width as f32 / aspect).round() as u32;
    if tall <= height {
        return (0, width, tall.max(1));
    }
    let wide = ((height as f32 * aspect).round() as u32).clamp(1, width);
    ((width - wide) / 2, wide, height)
}

/// La miniature d'une photographie de page. Rien si l'image est d'une seule
/// couleur : une carte avec le nom du site en dit plus qu'un rectangle vide.
fn shrink(decoded: &RgbImage) -> Option<Vec<u8>> {
    let (width, height) = decoded.dimensions();
    if width == 0 || height == 0 {
        return None;
    }
    let to = WIDTH.min(width);
    let tall = ((height as f32 * to as f32 / width as f32).round() as u32).max(1);
    let small = image::imageops::thumbnail(decoded, to, tall);
    let first = *small.get_pixel(0, 0);
    if small.pixels().all(|pixel| (0..3).all(|c| pixel.0[c].abs_diff(first.0[c]) <= 4)) {
        return None;
    }
    let mut bytes = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, QUALITY).encode_image(&small).ok()?;
    Some(bytes)
}

// ---------- l'état ----------

struct Asked {
    id: TabId,
    url: String,
    since: Instant,
    epoch: u64,
}

/// La carte qui accompagne la souris sur une ligne de la barre latérale.
struct Hover {
    tab: TabId,
    since: Instant,
    /// Le milieu de la ligne, dans la fenêtre.
    y: f32,
    shown: Option<Anim>,
    image: Option<Arc<RenderImage>>,
    asked: bool,
}

#[derive(Default)]
pub(super) struct Thumbs {
    shelf: Shelf,
    /// Compte les effacements : ce qui a été commencé avant ne vaut plus.
    epoch: u64,
    asked: Option<Asked>,
    /// La page à photographier, et à partir de quand.
    due: Option<(TabId, Instant)>,
    /// Les dernières prises réussies de cette séance.
    taken: HashMap<TabId, Instant>,
    writer: Option<mpsc::Sender<Job>>,
    hover: Option<Hover>,
    /// Les images à rendre à gpui, au prochain battement.
    pub(super) stale: Vec<Arc<RenderImage>>,
}

impl Thumbs {
    pub(super) fn count(&self) -> usize {
        self.shelf.items.len()
    }

    fn job(&mut self, job: Job) {
        let writer = self.writer.get_or_insert_with(|| {
            let (send, receive) = mpsc::channel::<Job>();
            let folder = store::data_dir().join("thumbs");
            let _ = std::thread::Builder::new().name("vela-thumbs".into()).spawn(move || {
                while let Ok(job) = receive.recv() {
                    work(&folder, job);
                }
            });
            send
        });
        let _ = writer.send(job);
    }
}

impl Browser {
    /// La miniature d'un onglet, si elle montre bien sa page.
    pub(super) fn thumb(&self, id: TabId) -> Option<&Thumb> {
        let tab = self.tab(id)?;
        self.thumbs.shelf.items.get(&id).filter(|thumb| page_key(&thumb.url) == page_key(&tab.url))
    }

    pub(super) fn thumb_asking(&self) -> bool {
        self.thumbs.asked.is_some()
    }

    /// La vue d'ensemble s'occupe elle-même des prises.
    pub(super) fn thumbs_pause(&mut self) {
        self.thumbs.due = None;
    }

    pub(super) fn thumbs_resume(&mut self, id: TabId) {
        self.thumbs.due = Some((id, Instant::now() + SETTLE));
    }

    /// Demande une photographie de la page à l'écran, s'il n'y en a pas déjà
    /// une en route.
    pub(super) fn thumb_ask(&mut self, id: TabId) {
        if self.thumbs.asked.is_some() || self.shown != Some(id) {
            return;
        }
        let Some(url) = self.tab(id).map(|tab| tab.url.clone()) else { return };
        self.thumbs.asked = Some(Asked { id, url, since: Instant::now(), epoch: self.thumbs.epoch });
        self.engine.send(Cmd::Thumbnail { id });
    }

    /// On va quitter la page à l'écran : sa photographie part avant, dans la
    /// même file de commandes. Rien n'est attendu.
    pub(super) fn thumb_leaving(&mut self, next: TabId) {
        let Some(id) = self.shown.filter(|id| *id != next) else { return };
        let due = self.thumbs.taken.get(&id).is_none_or(|taken| taken.elapsed() > FRESH);
        if due {
            self.thumb_ask(id);
        }
        crate::mark(&format!("miniatures : page {id} quittée pour {next}{}", if due { ", photographiée" } else { "" }));
    }

    /// Ce que le moteur dit des pages. Rend l'événement s'il n'est pas pour ici.
    pub(super) fn thumb_event(&mut self, event: Event, cx: &mut Context<Self>) -> Option<Event> {
        match event {
            Event::Thumbnail { id, jpeg } => {
                self.thumb_arrived(id, jpeg, cx);
                return None;
            }
            Event::Loading { id, loading: false } | Event::Visible { id } | Event::Url { id, .. } => {
                if matches!(event, Event::Visible { .. }) {
                    crate::mark(&format!("miniatures : page {id} à l'écran"));
                }
                if self.active == Some(id) && self.overview.is_none() {
                    self.thumbs.due = Some((id, Instant::now() + SETTLE));
                }
            }
            _ => {}
        }
        Some(event)
    }

    fn thumb_arrived(&mut self, id: TabId, jpeg: Vec<u8>, cx: &mut Context<Self>) {
        let Some(asked) = self.thumbs.asked.take_if(|asked| asked.id == id) else { return };
        if jpeg.is_empty() {
            self.overview_photo(id, None, cx);
            return;
        }
        let whole = self.overview_wants(id);
        let work = cx.background_spawn(async move {
            let decoded = image::load_from_memory_with_format(&jpeg, image::ImageFormat::Jpeg).ok()?.to_rgb8();
            let small = shrink(&decoded);
            Some((whole.then(|| render_image(decoded)).flatten(), small))
        });
        cx.spawn(async move |this, cx| {
            let done = work.await;
            let _ = this.update(cx, |this, cx| {
                let (photo, small) = done.unwrap_or_default();
                // L'onglet est parti ailleurs, ou tout a été effacé, entre-temps.
                let same = this.tab(id).is_some_and(|tab| page_key(&tab.url) == page_key(&asked.url));
                if whole {
                    this.overview_photo(id, photo.filter(|_| same), cx);
                }
                if !same || asked.epoch != this.thumbs.epoch {
                    return;
                }
                let Some(small) = small else { return };
                this.thumbs.taken.insert(id, Instant::now());
                this.thumb_keep(id, Thumb { url: asked.url, at: store::now(), jpeg: Arc::new(small), stamp: 0 });
                if this.overview.is_some() || this.thumbs.hover.as_ref().is_some_and(|hover| hover.tab == id) {
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn thumb_keep(&mut self, id: TabId, thumb: Thumb) {
        let bytes = (!self.private).then(|| thumb.to_bytes());
        let gone = self.thumbs.shelf.insert(id, thumb);
        if let Some(bytes) = bytes {
            self.thumbs.job(Job::Write(id, bytes));
            if !gone.is_empty() {
                self.thumbs.job(Job::Remove(gone));
            }
        }
    }

    pub(super) fn thumbs_tick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for image in self.thumbs.stale.drain(..) {
            let _ = window.drop_image(image);
        }
        if let Some(asked) = self.thumbs.asked.take_if(|asked| asked.since.elapsed() > PATIENCE) {
            // (la page quittée pose peut-être encore : le moteur la range)
            if self.shown != Some(asked.id) {
                self.engine.send(Cmd::Thumbnail { id: asked.id });
            }
        }
        if let Some((id, at)) = self.thumbs.due {
            if self.active != Some(id) {
                self.thumbs.due = None;
            } else if Instant::now() >= at && self.shown == Some(id) && self.tab(id).is_some_and(|tab| !tab.loading) {
                self.thumbs.due = None;
                self.thumb_ask(id);
            }
        }
        // Les miniatures d'avant : lues après le démarrage, hors de ce fil.
        if self.ticks == 120 && !self.private {
            self.thumbs_load(cx);
        }
        // Un onglet fermé, ou parti vers une autre page, emporte la sienne.
        if self.ticks % 64 == 0 && !self.thumbs.shelf.items.is_empty() {
            let pages: HashMap<TabId, &str> = self.tabs.iter().map(|tab| (tab.id, page_key(&tab.url))).collect();
            let gone = self.thumbs.shelf.drop_where(|id, thumb| pages.get(&id).is_none_or(|page| *page != page_key(&thumb.url)));
            self.thumbs.taken.retain(|id, _| pages.contains_key(id));
            self.thumbs_unwrite(gone);
        }
        self.hover_tick(cx);
    }

    fn thumbs_unwrite(&mut self, gone: Vec<TabId>) {
        for id in &gone {
            self.thumbs.taken.remove(id);
        }
        if !gone.is_empty() && !self.private {
            self.thumbs.job(Job::Remove(gone));
        }
    }

    fn thumbs_load(&mut self, cx: &mut Context<Self>) {
        let wanted: HashMap<TabId, String> = self.tabs.iter().map(|tab| (tab.id, tab.url.clone())).collect();
        self.thumbs.job(Job::Keep(wanted.keys().copied().collect()));
        let epoch = self.thumbs.epoch;
        let reading = cx.background_spawn(async move { load(&store::data_dir().join("thumbs"), &wanted) });
        cx.spawn(async move |this, cx| {
            let found = reading.await;
            let _ = this.update(cx, |this, cx| {
                if this.thumbs.epoch != epoch {
                    return;
                }
                let mut gone = Vec::new();
                for (id, thumb) in found {
                    // (une prise de cette séance est plus fraîche)
                    if !this.thumbs.shelf.items.contains_key(&id) {
                        gone.extend(this.thumbs.shelf.insert(id, thumb));
                    }
                }
                this.thumbs_unwrite(gone);
                if this.overview.is_some() {
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Efface les miniatures prises depuis cet instant (toutes, sans instant) :
    /// l'historique ou les données de navigation viennent de partir. Attend le
    /// disque, un court moment : quitter Vela juste après ne doit rien laisser.
    pub(super) fn thumbs_forget(&mut self, since: Option<u64>) {
        let since = since.unwrap_or(0);
        self.thumbs.epoch += 1;
        self.thumbs.due = None;
        self.thumbs.shelf.drop_where(|_, thumb| thumb.at >= since);
        self.thumbs.taken.clear();
        if !self.private {
            let (done, wait) = mpsc::channel();
            self.thumbs.job(Job::Forget(since, done));
            let _ = wait.recv_timeout(Duration::from_millis(800));
        }
    }

    /// Une page retirée de l'historique emporte ses miniatures.
    pub(super) fn thumbs_forget_page(&mut self, url: &str) {
        self.thumbs.epoch += 1;
        let gone = self.thumbs.shelf.drop_where(|_, thumb| page_key(&thumb.url) == page_key(url));
        self.thumbs_unwrite(gone);
    }

    // ---------- la carte au survol d'une ligne ----------

    pub(super) fn row_hovered(&mut self, id: TabId, inside: bool, window: &Window, cx: &mut Context<Self>) {
        if inside {
            // La page regardée se photographie déjà : on va peut-être la quitter.
            if let Some(shown) = self.shown.filter(|id| self.thumbs.taken.get(id).is_none_or(|taken| taken.elapsed() > FRESH * 2)) {
                self.thumb_ask(shown);
            }
            if !self.settings.tab_preview {
                return;
            }
            // D'une ligne à la voisine, carte ouverte, elle suit sans attendre.
            let open = self.thumbs.hover.as_ref().is_some_and(|hover| hover.shown.is_some());
            self.hover_drop();
            self.thumbs.hover = Some(Hover {
                tab: id,
                since: if open { Instant::now() - HOVER_DELAY } else { Instant::now() },
                y: f32::from(window.mouse_position().y),
                shown: None,
                image: None,
                asked: false,
            });
        } else if self.thumbs.hover.as_ref().is_some_and(|hover| hover.tab == id) {
            self.hover_drop();
            cx.notify();
        }
    }

    pub(super) fn hover_drop(&mut self) {
        if let Some(image) = self.thumbs.hover.take().and_then(|hover| hover.image) {
            self.thumbs.stale.push(image);
        }
    }

    fn hover_tick(&mut self, cx: &mut Context<Self>) {
        let Some((id, waited, asked, shown)) =
            self.thumbs.hover.as_ref().map(|hover| (hover.tab, hover.since.elapsed() >= HOVER_DELAY, hover.asked, hover.shown.is_some()))
        else {
            return;
        };
        let busy = self.tab_menu.is_some() || self.picker.is_some() || self.bar.is_some() || self.overview.is_some() || self.renaming() || cx.has_active_drag();
        let sidebar = self.docked || self.peek_open;
        if busy || !sidebar || self.fullscreen || self.tab(id).is_none() {
            self.hover_drop();
            return cx.notify();
        }
        if !waited {
            return;
        }
        if !asked {
            if let Some(hover) = self.thumbs.hover.as_mut() {
                hover.asked = true;
            }
            if let Some(jpeg) = self.thumb(id).map(|thumb| thumb.jpeg.clone()) {
                let work = cx.background_spawn(async move { picture(&jpeg, Some(CARD.0 / CARD.1)) });
                cx.spawn(async move |this, cx| {
                    let image = work.await;
                    let _ = this.update(cx, |this, cx| {
                        match this.thumbs.hover.as_mut().filter(|hover| hover.tab == id) {
                            Some(hover) => {
                                hover.image = image;
                                hover.show();
                            }
                            None => this.thumbs.stale.extend(image),
                        }
                        cx.notify();
                    });
                })
                .detach();
                return;
            }
            if let Some(hover) = self.thumbs.hover.as_mut() {
                hover.show();
            }
            cx.notify();
        } else if !shown && self.thumb(id).is_none() {
            if let Some(hover) = self.thumbs.hover.as_mut() {
                hover.show();
            }
            cx.notify();
        }
    }

    /// La carte elle-même : à droite de la barre, à la hauteur de la ligne. Elle
    /// est peinte par-dessus la page et ne prend jamais la souris.
    pub(super) fn hover_card(&self, window: &mut Window) -> Option<AnyElement> {
        let hover = self.thumbs.hover.as_ref()?;
        let shown = hover.shown.as_ref()?;
        let tab = self.tab(hover.tab)?;
        if !shown.done() {
            window.request_animation_frame();
        }
        let amount = shown.value();
        let host = store::display_host(&tab.url).to_string();
        let height = if hover.image.is_some() { CARD.1 + 74.0 } else { 74.0 };
        let most = f32::from(window.viewport_size().height) - height - 10.0;
        let top = (hover.y - 34.0).min(most).max(10.0);
        Some(
            div()
                .absolute()
                .left(px(SIDEBAR_WIDTH + 8.0 - 6.0 * (1.0 - amount)))
                .top(px(top))
                .w(px(CARD.0 + 2.0))
                .rounded(px(12.))
                .overflow_hidden()
                .bg(rgb(th().panel))
                .border_1()
                .border_color(rgba(th().stroke))
                .shadow(vec![BoxShadow { color: rgba(0x00000073).into(), offset: point(px(0.), px(10.)), blur_radius: px(28.), spread_radius: px(0.) }])
                .opacity(amount)
                .when_some(hover.image.clone(), |card, image| {
                    card.child(img(image).w(px(CARD.0)).h(px(CARD.1)).object_fit(ObjectFit::Fill).rounded_t(px(11.)))
                })
                .child(
                    div()
                        .px(px(12.))
                        .py(px(10.))
                        .flex()
                        .flex_col()
                        .gap(px(3.))
                        .child(div().text_size(px(12.5)).line_height(px(17.)).text_color(rgb(th().text)).line_clamp(2).child(tab.label().to_string()))
                        .when(!host.is_empty(), |text| {
                            text.child(div().text_size(px(11.)).text_color(rgb(th().dim)).child(one_line(host)))
                        }),
                )
                .into_any_element(),
        )
    }
}

/// La miniature dans la carte du survol.
const CARD: (f32, f32) = (264.0, 165.0);

impl Hover {
    fn show(&mut self) {
        let mut shown = Anim::at(0.0);
        shown.go(1.0, motion::spec((0.16, [0.22, 1.0, 0.36, 1.0])));
        self.shown = Some(shown);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn thumb(url: &str, at: u64, size: usize) -> Thumb {
        Thumb { url: url.into(), at, jpeg: Arc::new(vec![7; size]), stamp: 0 }
    }

    #[test]
    fn a_thumbnail_survives_the_disk() {
        let bytes = thumb("https://é.example/", 42, 9).to_bytes();
        let back = Thumb::from_bytes(&bytes).unwrap();
        assert_eq!((back.url.as_str(), back.at, back.jpeg.len()), ("https://é.example/", 42, 9));
        assert!(Thumb::from_bytes(b"VTH0aaaaaaaaaaaaaaaaaaaaaaaaaaaa").is_none());
        assert!(Thumb::from_bytes(&bytes[..10]).is_none());
        // Une longueur folle ne doit ni déborder ni paniquer.
        let mut broken = bytes.clone();
        broken[12..16].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(Thumb::from_bytes(&broken).is_none());
    }

    #[test]
    fn the_shelf_is_capped_in_count_and_bytes() {
        let mut shelf = Shelf::default();
        for id in 0..(MAX_COUNT as TabId + 20) {
            shelf.insert(id, thumb("a", id as u64, 10));
        }
        assert_eq!(shelf.items.len(), MAX_COUNT);
        assert!(!shelf.items.contains_key(&0) && shelf.items.contains_key(&(MAX_COUNT as TabId + 19)));
        let mut shelf = Shelf::default();
        for id in 0..20 {
            shelf.insert(id, thumb("a", id as u64, 1024 * 1024));
        }
        assert!(shelf.bytes <= MAX_BYTES);
        assert_eq!(shelf.bytes, shelf.items.values().map(|thumb| thumb.jpeg.len()).sum::<usize>());
        // Reprendre la même page ne compte pas deux fois.
        let before = shelf.bytes;
        shelf.insert(19, thumb("a", 99, 1024 * 1024));
        assert_eq!(shelf.bytes, before);
    }

    #[test]
    fn forgetting_follows_the_period_on_disk() {
        let folder = std::env::temp_dir().join(format!("vela-thumbs-test-{}", std::process::id()));
        work(&folder, Job::Write(1, thumb("a", 100, 5).to_bytes()));
        work(&folder, Job::Write(2, thumb("b", 200, 5).to_bytes()));
        work(&folder, Job::Write(3, thumb("c", 300, 5).to_bytes()));
        std::fs::write(folder.join("autre.txt"), "x").unwrap();
        let (done, wait) = mpsc::channel();
        work(&folder, Job::Forget(200, done));
        assert!(wait.try_recv().is_ok());
        assert_eq!(files(&folder).iter().map(|(id, _)| *id).collect::<Vec<_>>(), [1]);
        work(&folder, Job::Write(4, thumb("d", 1, 5).to_bytes()));
        work(&folder, Job::Keep(HashSet::from([4])));
        let wanted = HashMap::from([(4, String::new()), (1, String::new())]);
        assert_eq!(load(&folder, &wanted).len(), 1);
        work(&folder, Job::Forget(0, mpsc::channel().0));
        assert!(files(&folder).is_empty());
        assert!(folder.join("autre.txt").exists());
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn a_blank_page_gives_no_thumbnail() {
        assert!(shrink(&RgbImage::from_pixel(1200, 800, image::Rgb([255, 255, 255]))).is_none());
        let mut page = RgbImage::from_pixel(1200, 800, image::Rgb([255, 255, 255]));
        for x in 0..600 {
            for y in 0..100 {
                page.put_pixel(x, y, image::Rgb([10, 20, 30]));
            }
        }
        let jpeg = shrink(&page).unwrap();
        let back = image::load_from_memory(&jpeg).unwrap();
        assert_eq!((back.width(), back.height()), (480, 320));
        assert!(picture(&jpeg, Some(2.0)).is_some());
    }

    #[test]
    fn the_crop_keeps_the_top_and_the_proportions() {
        assert_eq!(crop(480, 320, 1.5), (0, 480, 320));
        assert_eq!(crop(480, 320, 2.0), (0, 480, 240));
        assert_eq!(crop(480, 320, 1.0), (80, 320, 320));
    }
}
