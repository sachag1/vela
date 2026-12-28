//! Ce qui se passe quand une page demande une nouvelle fenêtre.
//!
//! Un clic ordinaire sur un lien qui « s'ouvre ailleurs » (`target=_blank`,
//! `window.open`) ne change plus d'onglet en silence : la page demandée vient
//! flotter au-dessus de la page courante, dans un panneau un peu plus petit,
//! le reste flouté et assombri. C'est l'aperçu. On le referme (Échap, clic à
//! côté, sa croix), on en fait un vrai onglet, ou on l'envoie derrière.
//!
//! Un clic du milieu, un Ctrl+clic ou « Ouvrir dans un nouvel onglet » ouvrent
//! toujours un onglet derrière ; la seconde partie de ce fichier le fait
//! remarquer : la ligne du nouvel onglet se déplie dans la barre latérale, et
//! quand celle-ci est cachée une pastille glisse depuis le bord gauche.
//!
//! La page de l'aperçu est une fenêtre native, comme les autres : gpui ne peut
//! ni la flouter ni la mettre à l'échelle. D'où la mécanique :
//!
//! - le fond flou est une photographie de la page courante (`Cmd::Snapshot`),
//!   réduite, floutée et assombrie hors du fil de l'interface, puis peinte par
//!   gpui par-dessus la vraie page ;
//! - tant que le panneau arrive, c'est un simple aplat peint par gpui ; une
//!   fois en place, le moteur ne montre plus que la page de l'aperçu, dans le
//!   rectangle arrondi du panneau (`Cmd::Overlay`), et l'aplat s'efface ;
//! - le cadre natif est découpé à ce rectangle : partout ailleurs c'est gpui
//!   qui reçoit la souris, d'où le clic à côté qui referme.

use std::{
    collections::HashMap,
    sync::Arc,
    time::{Duration, Instant},
};

use gpui::{
    canvas, div, point, prelude::*, px, rgb, rgba, size, AnyElement, App, BorderStyle, Bounds,
    ContentMask, Context, Corners, Edges, MouseButton, Pixels, RenderImage, SharedString, Window,
};
use image::{Frame, RgbaImage};
use vela_shell::{trace::mark, FrameRect};

use super::{Anim, Browser, Tab, Tip, ICONS, ROW_HEIGHT};
use crate::one_line::one_line;
use crate::{
    dev::t,
    engine::{Cmd, Event, TabId, WindowId},
    keys::Command,
    settings::th,
    store::{self, Kind},
};

/// Le rayon des coins de la page de l'aperçu.
const RADIUS: f32 = 10.0;
/// Le liseré sombre autour d'elle. Il cache aussi le crénelage de la découpe
/// native et ses coins : il doit rester plus large que 0,42 × `RADIUS`.
const BEZEL: f32 = 5.0;
/// Le fond avant que la page de l'aperçu n'ait dessiné (celui du moteur).
const COVER: u32 = 0x1b1b20;
/// Le fond de secours, si la photographie n'arrive pas.
const FALLBACK: u32 = 0x0b0b0e;
/// Ce qu'il reste de lumière à la page derrière l'aperçu.
const KEPT: f32 = 0.45;

// Sortie rapide puis longue fin, sans rebond (ease-out expo, ease-out quart).
const EXPO: [f32; 4] = [0.16, 1.0, 0.3, 1.0];
const QUART: [f32; 4] = [0.25, 1.0, 0.5, 1.0];
const LINEAR: [f32; 4] = [0.0, 0.0, 1.0, 1.0];
const ARRIVE: (f32, [f32; 4]) = (0.24, EXPO);
const LEAVE: (f32, [f32; 4]) = (0.18, QUART);
const IMAGE_IN: (f32, [f32; 4]) = (0.10, LINEAR);
const COVER_OUT: (f32, [f32; 4]) = (0.18, QUART);
const COVER_IN: (f32, [f32; 4]) = (0.08, LINEAR);
const EXPAND: (f32, [f32; 4]) = (0.28, EXPO);
const REVEAL: (f32, [f32; 4]) = (0.16, LINEAR);
/// Sans photographie au bout de ce temps, on se contente d'un fond uni.
const SNAPSHOT_PATIENCE: Duration = Duration::from_millis(700);
/// Le temps laissé au moteur pour présenter une page qu'il vient de montrer.
const PRESENT: Duration = Duration::from_millis(50);

/// Ce qu'on fait de l'aperçu en le quittant.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum After {
    /// Le refermer : sa page est détruite.
    Close,
    /// En faire l'onglet courant : le panneau grandit jusqu'à toute la page.
    Expand,
    /// Le garder comme onglet, derrière.
    Background,
}

#[derive(Clone, Copy, PartialEq)]
enum Phase {
    /// Le panneau arrive ; la page courante est encore la vraie, dessous.
    Opening,
    /// Le moteur montre la page de l'aperçu dans le panneau.
    Open,
    /// L'aplat revient sur la page de l'aperçu avant de la quitter.
    Hiding(After),
    /// Le moteur remontre la page courante ; le panneau et le flou s'en vont.
    Leaving { since: Instant },
    /// Le panneau grandit jusqu'à toute la page (il devient l'onglet courant).
    Expanding,
    /// Tout s'efface sur le nouvel onglet.
    Reveal,
}

pub(super) struct Glance {
    id: TabId,
    /// L'onglet de l'aperçu, tant qu'il n'a pas rejoint ceux de la fenêtre.
    tab: Option<Tab>,
    /// La dernière icône reçue, pour l'enregistrer s'il devient un onglet.
    icon_png: Option<Vec<u8>>,
    parent: TabId,
    /// D'où part le panneau : l'endroit du clic, dans la fenêtre.
    origin: Option<(f32, f32)>,
    opened: Instant,
    phase: Phase,
    /// 0 → 1 : le panneau arrive (échelle et opacité).
    grow: Anim,
    /// 0 → 1 : le fond s'assombrit.
    veil: Anim,
    /// 0 → 1 : la photographie floue remplace la vraie page.
    image_alpha: Anim,
    /// 1 → 0 : l'aplat posé sur la page de l'aperçu.
    cover: Anim,
    /// 0 → 1 : le panneau grandit jusqu'à toute la page.
    full: Anim,
    /// 1 → 0 : tout s'efface, à la fin.
    fade: Anim,
    image: Option<Arc<RenderImage>>,
    /// Pas de photographie : fond uni.
    failed: bool,
    /// Le moteur ne montre que la page de l'aperçu (`Cmd::Overlay`).
    overlay: bool,
    overlay_since: Instant,
    /// Le dernier rectangle donné au moteur.
    sent: Option<FrameRect>,
    /// La page de l'aperçu a de quoi montrer.
    painted: bool,
}

impl Glance {
    fn animating(&self) -> bool {
        !(self.grow.done()
            && self.veil.done()
            && self.image_alpha.done()
            && self.cover.done()
            && self.full.done()
            && self.fade.done())
            || !matches!(self.phase, Phase::Open)
            || (self.painted && self.cover.to == 1.0)
    }
}

#[derive(Clone, Copy)]
struct Rect {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

impl Rect {
    fn of(bounds: Bounds<Pixels>) -> Self {
        Self {
            x: f32::from(bounds.origin.x),
            y: f32::from(bounds.origin.y),
            w: f32::from(bounds.size.width),
            h: f32::from(bounds.size.height),
        }
    }

    fn bounds(self) -> Bounds<Pixels> {
        Bounds::new(point(px(self.x), px(self.y)), size(px(self.w.max(0.)), px(self.h.max(0.))))
    }

    fn grown(self, by: f32) -> Self {
        Self { x: self.x - by, y: self.y - by, w: self.w + 2. * by, h: self.h + 2. * by }
    }

    /// Mis à l'échelle autour d'un point.
    fn scaled(self, factor: f32, (px, py): (f32, f32)) -> Self {
        Self {
            x: px + (self.x - px) * factor,
            y: py + (self.y - py) * factor,
            w: self.w * factor,
            h: self.h * factor,
        }
    }

    fn mix(self, other: Self, amount: f32) -> Self {
        let mix = |a: f32, b: f32| a + (b - a) * amount;
        Self { x: mix(self.x, other.x), y: mix(self.y, other.y), w: mix(self.w, other.w), h: mix(self.h, other.h) }
    }
}

/// Où se pose le panneau dans la zone de la page : presque toute la place,
/// avec de quoi voir la page derrière et loger les boutons à droite.
fn resting(page: Rect) -> Rect {
    let side = (page.w * 0.07).clamp(56.0, 150.0).min(page.w * 0.2);
    let above = (page.h * 0.045).clamp(26.0, 64.0).min(page.h * 0.2);
    Rect { x: page.x + side, y: page.y + above, w: page.w - 2. * side, h: page.h - 2. * above }
}

/// La photographie de la page, prête à servir de fond : réduite (le flou n'a
/// pas besoin de plus, et c'est ce qui le rend immédiat), floutée, assombrie.
fn backdrop_image(jpeg: &[u8]) -> Option<Arc<RenderImage>> {
    let decoded = image::load_from_memory_with_format(jpeg, image::ImageFormat::Jpeg).ok()?;
    let (width, height) = (decoded.width(), decoded.height());
    if width == 0 || height == 0 {
        return None;
    }
    let factor = (width.max(height) as f32 / 440.0).max(1.0);
    let small = decoded
        .thumbnail_exact((width as f32 / factor).round().max(1.) as u32, (height as f32 / factor).round().max(1.) as u32)
        .to_rgba8();
    let mut blurred = image::imageops::fast_blur(&small, 5.0);
    for pixel in blurred.pixels_mut() {
        let [red, green, blue, _] = pixel.0;
        // (gpui attend l'ordre bleu, vert, rouge)
        pixel.0 = [(blue as f32 * KEPT) as u8, (green as f32 * KEPT) as u8, (red as f32 * KEPT) as u8, 255];
    }
    let (width, height) = blurred.dimensions();
    let buffer = RgbaImage::from_raw(width, height, blurred.into_raw())?;
    Some(Arc::new(RenderImage::new(vec![Frame::new(buffer)])))
}

impl Browser {
    /// La page qui a le clavier à la place de l'onglet courant, s'il y a un
    /// aperçu ouvert.
    pub(super) fn glance_page(&self) -> Option<TabId> {
        self.glance.as_ref().filter(|glance| glance.overlay).map(|glance| glance.id)
    }

    /// L'adresse de la page de l'aperçu, tant qu'elle n'est pas un onglet.
    pub(super) fn glance_url(&self, id: TabId) -> Option<String> {
        self.glance.as_ref().filter(|glance| glance.id == id).and_then(|glance| glance.tab.as_ref()).map(|tab| tab.url.clone())
    }

    fn page_left(&self) -> f32 {
        if !self.fullscreen && self.docked { super::SIDEBAR_WIDTH } else { 0.0 }
    }

    /// Les événements du moteur qui concernent l'aperçu. Rend ceux qui ne le
    /// concernent pas.
    pub(super) fn glance_event(&mut self, event: Event, window: &mut Window, cx: &mut Context<Self>) -> Option<Event> {
        let own = self.glance.as_ref().map(|glance| glance.id);
        match event {
            Event::Glance { source, url, window: asked, at } => {
                if self.glance.as_ref().is_some_and(|glance| glance.id == source || glance.parent == source) {
                    // Un lien de l'aperçu lui-même, ou un autre lien de la page
                    // pendant qu'il arrive : un onglet, derrière.
                    self.open_background(url, Some(asked), cx);
                } else {
                    self.glance_open(source, url, Some(asked), at, window, cx);
                }
                None
            }
            Event::Snapshot { id, jpeg } => {
                if self.glance.as_ref().is_some_and(|glance| glance.parent == id) {
                    self.glance_backdrop(jpeg, cx);
                }
                None
            }
            Event::Escape { id } => {
                if own == Some(id) {
                    self.glance_close(After::Close, window, cx);
                }
                None
            }
            Event::Closed { id } if own == Some(id) => {
                self.glance_close(After::Close, window, cx);
                None
            }
            Event::Visible { id } if own == Some(id) => {
                let glance = self.glance.as_mut()?;
                if !glance.painted {
                    glance.painted = true;
                    self.engine.send(Cmd::Focus { id });
                }
                None
            }
            Event::Favicon { id, png } if own == Some(id) => {
                let glance = self.glance.as_mut()?;
                if let (Some(tab), Some(icon)) = (glance.tab.as_mut(), super::decode_icon(&png)) {
                    tab.icon = Some(icon);
                    glance.icon_png = Some(png);
                }
                None
            }
            Event::Title { id, title } if own == Some(id) => {
                if let Some(tab) = self.glance.as_mut().and_then(|glance| glance.tab.as_mut()) {
                    if !title.is_empty() {
                        tab.title = title;
                    }
                }
                None
            }
            Event::Url { id, url } if own == Some(id) => {
                if let Some(tab) = self.glance.as_mut().and_then(|glance| glance.tab.as_mut()) {
                    tab.url = url;
                }
                None
            }
            Event::Loading { id, loading } if own == Some(id) => {
                if let Some(tab) = self.glance.as_mut().and_then(|glance| glance.tab.as_mut()) {
                    tab.loading = loading;
                }
                None
            }
            Event::History { id, back, forward } if own == Some(id) => {
                if let Some(tab) = self.glance.as_mut().and_then(|glance| glance.tab.as_mut()) {
                    tab.can_back = back;
                    tab.can_forward = forward;
                }
                None
            }
            // Le plein écran n'a pas de sens dans un panneau flottant.
            Event::Fullscreen { id, .. } if own == Some(id) => None,
            other => Some(other),
        }
    }

    fn glance_open(&mut self, source: TabId, url: String, asked: Option<WindowId>, at: Option<(f32, f32)>, window: &mut Window, cx: &mut Context<Self>) {
        // Seulement depuis la page qu'on regarde, et quand elle se voit.
        // (pas à côté d'une autre page : le lien s'ouvre alors derrière)
        let usable = self.active == Some(source) && self.shown == Some(source) && self.page_fullscreen.is_none() && self.split_companion().is_none();
        let Some(space) = self.tab(source).filter(|_| usable).map(|tab| tab.space.clone()) else {
            return self.open_background(url, asked, cx);
        };
        let id = self.next_id;
        self.next_id += 1;
        let left = self.page_left();
        // L'endroit du clic : celui que dit la page, sinon celui de la souris.
        let origin = at.map(|(x, y)| (x + left, y)).or_else(|| self.pointer(window.scale_factor()));
        // (sans l'adresse : le journal ne dit jamais où l'on va)
        mark("aperçu : ouvert");
        // La photographie d'abord : la création d'une page occupe le moteur.
        self.engine.send(Cmd::Snapshot { id: source });
        self.engine.send(match asked {
            Some(window) => Cmd::Adopt { id, url: url.clone(), window },
            None => Cmd::Create { id, url: url.clone() },
        });
        let mut grow = Anim::at(0.0);
        grow.go(1.0, ARRIVE);
        let mut veil = Anim::at(0.0);
        veil.go(1.0, ARRIVE);
        self.glance = Some(Glance {
            id,
            tab: Some(Tab {
                id,
                space,
                kind: Kind::Normal,
                title: store::display_host(&url).to_string(),
                home: url.clone(),
                url,
                icon: None,
                icon_file: None,
                loaded: true,
                loading: true,
                can_back: false,
                can_forward: false,
                uid: String::new(),
                name: String::new(),
                folder: String::new(),
            }),
            icon_png: None,
            parent: source,
            origin,
            opened: Instant::now(),
            phase: Phase::Opening,
            grow,
            veil,
            image_alpha: Anim::at(0.0),
            cover: Anim::at(1.0),
            full: Anim::at(0.0),
            fade: Anim::at(1.0),
            image: None,
            failed: false,
            overlay: false,
            overlay_since: Instant::now(),
            sent: None,
            painted: false,
        });
        self.bar = None;
        self.panel = None;
        self.tab_menu = None;
        cx.notify();
    }

    /// La photographie de la page courante est arrivée : la flouter hors du
    /// fil de l'interface, puis la poser.
    fn glance_backdrop(&mut self, jpeg: Vec<u8>, cx: &mut Context<Self>) {
        let Some(id) = self.glance.as_ref().map(|glance| glance.id) else { return };
        let started = Instant::now();
        let work = cx.background_spawn(async move { backdrop_image(&jpeg) });
        cx.spawn(async move |this, cx| {
            let image = work.await;
            let _ = this.update(cx, |this, cx| {
                mark(&format!("aperçu : fond flou prêt en {} ms ({})", started.elapsed().as_millis(), image.is_some()));
                let Some(glance) = this.glance.as_mut().filter(|glance| glance.id == id) else { return };
                // Trop tard (aperçu déjà quitté) : tant pis. Arrivée après le
                // fond uni, elle le remplace quand même.
                if glance.image.is_some() || !matches!(glance.phase, Phase::Opening | Phase::Open) {
                    return;
                }
                glance.failed = glance.failed || image.is_none();
                glance.image = image;
                glance.image_alpha.go(1.0, IMAGE_IN);
                cx.notify();
            });
        })
        .detach();
    }

    /// Quitte l'aperçu : le refermer, en faire un onglet, ou le garder derrière.
    pub(super) fn glance_close(&mut self, after: After, window: &mut Window, cx: &mut Context<Self>) {
        let Some(glance) = self.glance.as_mut() else { return };
        match glance.phase {
            Phase::Opening => self.glance_leave(after, window, cx),
            Phase::Open => {
                glance.cover.go(1.0, COVER_IN);
                glance.phase = Phase::Hiding(after);
            }
            _ => {}
        }
        cx.notify();
    }

    /// Le moteur revient à la page courante (ou passe à celle de l'aperçu,
    /// devenue un onglet), et l'interface joue la sortie.
    fn glance_leave(&mut self, after: After, window: &mut Window, cx: &mut Context<Self>) {
        let Some(glance) = self.glance.as_mut() else { return };
        let (id, parent) = (glance.id, glance.parent);
        if glance.overlay {
            glance.overlay = false;
            glance.sent = None;
            self.engine.send(Cmd::Overlay { page: None });
        }
        glance.cover = Anim::at(1.0);
        match after {
            After::Close => {
                glance.phase = Phase::Leaving { since: Instant::now() };
                self.engine.send(Cmd::Focus { id: parent });
            }
            After::Background => {
                glance.phase = Phase::Leaving { since: Instant::now() };
                self.engine.send(Cmd::Focus { id: parent });
                self.glance_adopt();
                match self.tab(id).map(|tab| tab.space.clone()).filter(|space| *space != self.space_id()) {
                    Some(space) => self.say_ruled(&space),
                    None => self.announce_tab(id),
                }
            }
            After::Expand => {
                glance.phase = Phase::Expanding;
                glance.full.go(1.0, EXPAND);
                self.glance_adopt();
                // Sa page a déjà dessiné : elle se montre sans attendre.
                self.ready.insert(id);
                self.select(id, window, cx);
            }
        }
        cx.notify();
    }

    /// L'onglet de l'aperçu rejoint ceux de la fenêtre, juste après sa page
    /// d'origine.
    fn glance_adopt(&mut self) {
        let Some(glance) = self.glance.as_mut() else { return };
        let Some(tab) = glance.tab.take() else { return };
        let (id, parent, png) = (glance.id, glance.parent, glance.icon_png.take());
        let (url, title) = (tab.url.clone(), tab.title.clone());
        // (il devient un vrai onglet : sa règle, s'il en a une, choisit l'espace)
        let ruled = self.ruled_space(&url, &tab.space);
        let tab = Tab { space: ruled.clone().unwrap_or(tab.space), ..tab };
        let space = tab.space.clone();
        let index = match self.tabs.iter().position(|other| other.id == parent) {
            _ if ruled.is_some() => self.tabs.len(),
            Some(index) if self.tabs[index].kind == Kind::Normal => index + 1,
            _ => self
                .tabs
                .iter()
                .position(|other| other.kind == Kind::Normal && other.space == space)
                .unwrap_or(self.tabs.len()),
        };
        self.tabs.insert(index, tab);
        if !self.private {
            self.history.record(&url, "", true);
            self.history.record(&url, &title, false);
        }
        // Son icône n'était qu'en mémoire : l'enregistrer comme pour un onglet.
        if let Some(png) = png {
            let file = format!("icons/tab-{id}.png");
            let path = store::data_dir().join(&file);
            if !self.private {
                if let Some(parent) = path.parent() {
                    let _ = std::fs::create_dir_all(parent);
                }
                if std::fs::write(&path, &png).is_ok() {
                    if let Some(tab) = self.tab_mut(id) {
                        tab.icon_file = Some(file);
                    }
                }
            }
        }
        self.dirty = true;
    }

    /// Retire l'aperçu sur-le-champ, sans animation : on change d'onglet, la
    /// page d'origine se ferme, un raccourci ouvre autre chose.
    pub(super) fn glance_drop(&mut self) {
        let Some(glance) = self.glance.take() else { return };
        if glance.overlay {
            self.engine.send(Cmd::Overlay { page: None });
        }
        // (un aperçu devenu onglet garde sa page)
        if glance.tab.is_some() {
            self.engine.send(Cmd::Close { id: glance.id });
        }
        self.glance_stale.extend(glance.image);
    }

    /// Un raccourci tapé pendant l'aperçu. Rend `true` s'il a été traité ici.
    pub(super) fn glance_command(&mut self, command: Command, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(glance) = self.glance.as_ref() else { return false };
        // Devenu onglet (il finit de grandir) : les raccourcis sont pour lui.
        if glance.tab.is_none() {
            return false;
        }
        let id = glance.id;
        match command {
            Command::CloseTab => self.glance_close(After::Close, window, cx),
            Command::Reload => self.engine.send(Cmd::Reload { id, hard: false }),
            Command::HardReload => self.engine.send(Cmd::Reload { id, hard: true }),
            // Le reste concerne la fenêtre : l'aperçu s'efface devant.
            _ => {
                self.glance_drop();
                return false;
            }
        }
        true
    }

    /// Fait avancer l'aperçu d'une étape à l'autre (appelé à chaque image).
    pub(super) fn glance_tick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for image in self.glance_stale.drain(..) {
            let _ = window.drop_image(image);
        }
        let Some(glance) = self.glance.as_mut() else { return };
        // Sa page d'origine n'est plus celle qu'on regarde : il n'a plus lieu d'être.
        if glance.tab.is_some() && self.active != Some(glance.parent) {
            self.glance_drop();
            return cx.notify();
        }
        if glance.animating() {
            cx.notify();
        }
        match glance.phase {
            Phase::Opening => {
                if glance.image.is_none() && !glance.failed && glance.opened.elapsed() > SNAPSHOT_PATIENCE {
                    mark("aperçu : pas de photographie, fond uni");
                    glance.failed = true;
                    glance.image_alpha.go(1.0, IMAGE_IN);
                }
                // Le panneau est en place et la vraie page est cachée par sa
                // photographie : le moteur peut passer à la page de l'aperçu.
                if glance.grow.done() && glance.image_alpha.to == 1.0 && glance.image_alpha.done() {
                    glance.phase = Phase::Open;
                    glance.overlay = true;
                    glance.overlay_since = Instant::now();
                }
            }
            Phase::Open => {
                if glance.painted && glance.sent.is_some() && glance.cover.to == 1.0 && glance.overlay_since.elapsed() > PRESENT {
                    mark(&format!("aperçu : page visible après {} ms", glance.opened.elapsed().as_millis()));
                    glance.cover.go(0.0, COVER_OUT);
                }
            }
            Phase::Hiding(after) => {
                if glance.cover.done() {
                    self.glance_leave(after, window, cx);
                }
            }
            Phase::Leaving { since } => {
                if since.elapsed() > PRESENT {
                    glance.grow.go(0.0, LEAVE);
                    glance.veil.go(0.0, LEAVE);
                    if glance.grow.done() && glance.veil.done() {
                        mark("aperçu : refermé");
                        self.glance_drop();
                    }
                }
            }
            Phase::Expanding => {
                if glance.full.done() {
                    glance.phase = Phase::Reveal;
                    glance.fade.go(0.0, REVEAL);
                }
            }
            Phase::Reveal => {
                if glance.fade.done() {
                    mark("aperçu : devenu un onglet");
                    self.glance_drop();
                }
            }
        }
    }

    /// L'aperçu, peint entre la page et le reste de l'interface : le fond
    /// flou, le panneau et ses boutons. `page` est la zone du cadre natif,
    /// `hole` ce que l'interface en laisse voir.
    pub(super) fn glance_layer(
        &mut self,
        page: Bounds<Pixels>,
        hole: Option<Bounds<Pixels>>,
        scale: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let glance = self.glance.as_mut()?;
        let hole = hole?;
        if glance.animating() {
            window.request_animation_frame();
        }
        let area = Rect::of(page);
        let rest = resting(area);

        // Le moteur suit : la page de l'aperçu dans le rectangle du panneau.
        if glance.overlay {
            let rect = FrameRect {
                x: ((rest.x - area.x) * scale).round() as i32,
                y: ((rest.y - area.y) * scale).round() as i32,
                width: (rest.w * scale).round() as i32,
                height: (rest.h * scale).round() as i32,
            };
            if glance.sent != Some(rect) {
                glance.sent = Some(rect);
                self.engine.send(Cmd::Overlay { page: Some((glance.id, rect, (RADIUS * scale).round() as i32)) });
            }
        }

        let grow = glance.grow.value();
        let veil = glance.veil.value();
        let full = glance.full.value();
        let fade = glance.fade.value();
        let image_alpha = glance.image_alpha.value();
        let overlay = glance.overlay;
        let cover = if overlay { glance.cover.value() } else { 1.0 };
        // Le panneau part de l'endroit du clic, un peu plus petit.
        let pivot = match glance.origin {
            Some((x, y)) => (x.clamp(rest.x, rest.x + rest.w), y.clamp(rest.y, rest.y + rest.h)),
            None => (rest.x + rest.w / 2., rest.y + rest.h / 2.),
        };
        let panel = rest.scaled(0.86 + 0.14 * grow, pivot).mix(area.grown(BEZEL + 1.), full);
        let radius = RADIUS * (1.0 - full);
        let presence = (grow * 1.6).min(1.0);
        let image = glance.image.clone();
        let (painted, expanding) = (glance.painted, glance.tab.is_none() && full > 0.0);
        let (host, icon) = match glance.tab.as_ref().or_else(|| self.tabs.iter().find(|tab| tab.id == glance.id)) {
            Some(tab) => (SharedString::from(store::display_host(&tab.url).to_string()), Some(Self::favicon(tab, 20.))),
            None => (SharedString::default(), None),
        };

        // Le fond : la photographie floue. Avec la page de l'aperçu dans le
        // panneau, elle n'est peinte qu'autour ; sinon partout, sur la vraie page.
        let masks: Vec<Bounds<Pixels>> = if overlay {
            let (left, top) = (px(rest.x), px(rest.y));
            let (right, bottom) = (px(rest.x + rest.w), px(rest.y + rest.h));
            let (hole_right, hole_bottom) = (hole.origin.x + hole.size.width, hole.origin.y + hole.size.height);
            vec![
                Bounds::new(hole.origin, size(hole.size.width, (top - hole.origin.y).max(px(0.)))),
                Bounds::new(point(hole.origin.x, bottom), size(hole.size.width, (hole_bottom - bottom).max(px(0.)))),
                Bounds::new(point(hole.origin.x, top), size((left - hole.origin.x).max(px(0.)), bottom - top)),
                Bounds::new(point(right, top), size((hole_right - right).max(px(0.)), bottom - top)),
            ]
        } else {
            vec![hole]
        };
        let backdrop = canvas(
            |_bounds, _window, _cx| {},
            move |_bounds, _state, window: &mut Window, _cx: &mut App| {
                for mask in masks {
                    window.with_content_mask(Some(ContentMask { bounds: mask }), |window| match &image {
                        Some(image) => {
                            let _ = window.paint_image(page, Corners::default(), image.clone(), 0, false);
                        }
                        None => window.paint_quad(gpui::fill(page, rgb(FALLBACK))),
                    });
                }
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full();

        // Le tour du panneau : une ombre douce, puis le liseré. Des anneaux,
        // jamais d'aplat : l'intérieur doit rester transparent, c'est la page.
        let frame = canvas(
            |_bounds, _window, _cx| {},
            move |_bounds, _state, window: &mut Window, _cx: &mut App| {
                let ring = |window: &mut Window, rect: Rect, radius: f32, width: f32, color: gpui::Rgba| {
                    window.paint_quad(gpui::quad(
                        rect.bounds(),
                        Corners::all(px(radius)),
                        gpui::transparent_black(),
                        Edges::all(px(width)),
                        color,
                        BorderStyle::default(),
                    ));
                };
                const STEPS: usize = 16;
                for step in (0..STEPS).rev() {
                    let spread = BEZEL + 2.0 * (step as f32 + 1.0);
                    let weight = 1.0 - step as f32 / STEPS as f32;
                    ring(window, panel.grown(spread), radius + spread, 2.5, gpui::Rgba { r: 0., g: 0., b: 0., a: 0.2 * weight * weight });
                }
                // (un pixel vers l'intérieur : il couvre le crénelage de la découpe)
                ring(window, panel.grown(BEZEL), radius + BEZEL, BEZEL + 1.0, rgba(0x101014ff));
                ring(window, panel.grown(BEZEL), radius + BEZEL, 1.0, rgba(0xffffff24));
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full();

        let live = matches!(glance.phase, Phase::Opening | Phase::Open);
        let button = |id: &'static str, glyph: &'static str, glyph_size: f32, tip: &'static str, after: After, this: &Self, cx: &mut Context<Self>| {
            div()
                .id(id)
                .relative()
                .size(px(32.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(16.))
                .bg(rgba(0xffffff1f))
                .border_1()
                .border_color(rgba(th().stroke))
                .font_family(ICONS)
                .text_size(px(glyph_size))
                .text_color(rgb(th().text))
                .cursor_pointer()
                .hover(|style| style.bg(rgba(0xffffff38)))
                .occlude()
                .child(this.glass_under(16., 0.))
                .child(div().relative().child(glyph))
                // (pas d'infobulle sur un bouton qui s'en va : elle lui survivrait)
                .when(live, |button| button.tooltip(move |_window, cx| cx.new(|_| Tip(tip.into())).into()))
                .on_click(cx.listener(move |this, _, window, cx| this.glance_close(after, window, cx)))
        };
        let buttons = div()
            .absolute()
            .left(px(panel.x + panel.w + BEZEL + 12.))
            .top(px(panel.y))
            .flex()
            .flex_col()
            .gap(px(8.))
            .opacity(presence * (1.0 - full))
            .child(button("glance-close", "\u{E8BB}", 10., t("Fermer (Échap)", "Close (Esc)"), After::Close, self, cx))
            .child(button("glance-expand", "\u{E740}", 13., t("Ouvrir comme onglet", "Open as a tab"), After::Expand, self, cx))
            .child(button(
                "glance-background",
                "\u{E8A7}",
                13.,
                t("Garder dans un onglet, derrière", "Keep in a background tab"),
                After::Background,
                self,
                cx,
            ));

        Some(
            div()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .opacity(fade)
                // Un clic à côté du panneau le referme. (Là où le cadre natif
                // est découpé, c'est l'interface qui reçoit la souris.)
                .child(
                    div()
                        .id("glance-scrim")
                        .absolute()
                        .left(hole.origin.x)
                        .top(hole.origin.y)
                        .w(hole.size.width)
                        .h(hole.size.height)
                        .when(!overlay, |scrim| scrim.bg(gpui::Rgba { r: 0., g: 0., b: 0., a: (1.0 - KEPT) * veil }))
                        .when(!expanding, |scrim| {
                            scrim.on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, window, cx| this.glance_close(After::Close, window, cx)),
                            )
                        }),
                )
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .size_full()
                        .opacity(if overlay { 1.0 } else { image_alpha * veil })
                        .child(backdrop),
                )
                .child(div().absolute().top_0().left_0().size_full().opacity(presence).child(frame))
                .child(
                    div()
                        .absolute()
                        .left(px(panel.x))
                        .top(px(panel.y))
                        .w(px(panel.w))
                        .h(px(panel.h))
                        .rounded(px(radius))
                        .bg(rgb(COVER))
                        .opacity(cover * presence)
                        .occlude()
                        .flex()
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .gap(px(12.))
                        .when(!painted && full == 0.0, |panel| {
                            panel
                                .children(icon)
                                .child(div().text_size(px(13.)).text_color(rgb(th().dim)).child(host))
                        }),
                )
                .child(buttons)
                .into_any_element(),
        )
    }

    /// Les actions d'essai de l'aperçu (`VELA_DEV_ACTIONS`).
    pub(super) fn glance_dev_action(&mut self, name: &str, argument: &str, window: &mut Window, cx: &mut Context<Self>) {
        match name {
            "glance" => {
                if let Some(source) = self.active {
                    self.glance_open(source, argument.to_string(), None, None, window, cx);
                }
            }
            "glance-close" => self.glance_close(After::Close, window, cx),
            "glance-expand" => self.glance_close(After::Expand, window, cx),
            "glance-background" => self.glance_close(After::Background, window, cx),
            "background" => self.open_background(argument.to_string(), None, cx),
            _ => {}
        }
    }
}

// ---------- un onglet ouvert derrière ----------
//
// Rien ne bouge dans la page quand un onglet s'ouvre derrière elle : il faut
// le montrer ailleurs. Dans la barre latérale, sa ligne se déplie et reste
// éclairée un instant. Quand la barre est cachée, une pastille glisse depuis
// le bord gauche, avec l'icône et le titre de la page qui charge.

/// Le temps que met la ligne d'un nouvel onglet à se déplier.
const ROW_IN: f32 = 0.22;
/// Combien de temps elle reste éclairée.
const ROW_GLOW: f32 = 2.4;
const PILL_STAY: Duration = Duration::from_millis(2600);
const PILL_IN: (f32, [f32; 4]) = (0.30, EXPO);
const PILL_OUT: (f32, [f32; 4]) = (0.20, [0.5, 0.0, 0.75, 0.0]);
const PILL_WIDTH: f32 = 300.0;

#[derive(Default)]
pub(super) struct Arrivals {
    /// Les onglets ouverts derrière il y a un instant.
    born: HashMap<TabId, Instant>,
    pill: Option<Pill>,
}

struct Pill {
    tab: TabId,
    since: Instant,
    /// 0 → 1 : elle glisse depuis le bord gauche.
    slide: Anim,
    leaving: bool,
}

impl Arrivals {
    /// La hauteur (0 à 1) et l'éclairage (0 à 1) de la ligne d'un onglet.
    pub(super) fn row(&self, id: TabId) -> (f32, f32) {
        let Some(age) = self.born.get(&id).map(|born| born.elapsed().as_secs_f32()) else {
            return (1.0, 0.0);
        };
        let unfold = 1.0 - (1.0 - (age / ROW_IN).min(1.0)).powi(4);
        let fading = ((age - 0.5) / (ROW_GLOW - 0.5)).clamp(0.0, 1.0);
        (unfold, 1.0 - fading * fading * (3.0 - 2.0 * fading))
    }
}

impl Browser {
    /// Fait remarquer un onglet qu'on vient d'ouvrir derrière.
    pub(super) fn announce_tab(&mut self, id: TabId) {
        let now = Instant::now();
        self.arrivals.born.insert(id, now);
        // La barre latérale se voit : sa ligne suffit.
        if !self.fullscreen && (self.docked || self.peek_open) {
            return;
        }
        match self.arrivals.pill.as_mut() {
            // Plusieurs à la suite : la pastille reste, son contenu change.
            Some(pill) => {
                pill.tab = id;
                pill.since = now;
                pill.leaving = false;
                pill.slide.go(1.0, PILL_IN);
            }
            None => {
                let mut slide = Anim::at(0.0);
                slide.go(1.0, PILL_IN);
                self.arrivals.pill = Some(Pill { tab: id, since: now, slide, leaving: false });
            }
        }
    }

    pub(super) fn arrivals_tick(&mut self, cx: &mut Context<Self>) {
        if !self.arrivals.born.is_empty() {
            self.arrivals.born.retain(|_, born| born.elapsed().as_secs_f32() < ROW_GLOW);
            cx.notify();
        }
        let gone = self.arrivals.pill.as_ref().is_some_and(|pill| self.tab(pill.tab).is_none());
        let Some(pill) = self.arrivals.pill.as_mut() else { return };
        if !pill.leaving && (gone || pill.since.elapsed() > PILL_STAY) {
            pill.leaving = true;
            pill.slide.go(0.0, PILL_OUT);
        }
        if !pill.slide.done() {
            cx.notify();
        } else if pill.leaving {
            self.arrivals.pill = None;
            cx.notify();
        }
    }

    /// La pastille « ouvert dans un nouvel onglet », au bord gauche.
    pub(super) fn arrival_pill(&self, window: &mut Window) -> Option<AnyElement> {
        let pill = self.arrivals.pill.as_ref()?;
        let tab = self.tab(pill.tab)?;
        if !pill.slide.done() {
            window.request_animation_frame();
        }
        let slide = pill.slide.value();
        Some(
            div()
                .absolute()
                .left(px(16. - (1.0 - slide) * (PILL_WIDTH + 40.)))
                .bottom(px(28.))
                .w(px(PILL_WIDTH))
                .h(px(54.))
                .pl(px(14.))
                .pr(px(18.))
                .flex()
                .items_center()
                .gap(px(12.))
                .rounded(px(18.))
                .bg(rgb(th().panel))
                .border_1()
                .border_color(rgba(th().stroke))
                .map(super::look::raised)
                .opacity((slide * 1.5).min(1.0))
                .child(
                    div()
                        .flex_none()
                        .size(px(30.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(10.))
                        .bg(rgba(0xffffff14))
                        .child(Self::favicon(tab, 16.)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(1.))
                        .child(
                            div()
                                .text_size(px(11.))
                                .text_color(rgb(th().dim))
                                .child(t("Ouvert dans un nouvel onglet", "Opened in a new tab")),
                        )
                        .child(div().overflow_hidden().text_size(px(13.)).child(one_line(tab.title.clone()))),
                )
                .into_any_element(),
        )
    }

    /// La ligne d'un onglet tout juste ouvert derrière : hauteur et éclairage.
    pub(super) fn arrival_row(&self, id: TabId) -> (f32, f32) {
        let (unfold, glow) = self.arrivals.row(id);
        (ROW_HEIGHT * unfold, glow)
    }
}
