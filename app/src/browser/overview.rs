//! La vue d'ensemble : la page recule, et tous les onglets de l'espace
//! apparaissent autour d'elle, en miniatures rangées par groupes.
//!
//! **Le mouvement** est celui d'un appareil photo. La grille est posée une fois
//! pour toutes ; au départ, on la regarde de si près que la carte de l'onglet
//! courant remplit exactement la page. On recule (échelle logarithmique : le
//! recul paraît régulier), et les cartes voisines entrent par les bords. Choisir
//! un onglet refait le chemin vers sa carte.
//!
//! **La page** est une fenêtre native, que gpui ne sait pas déplacer. Sa
//! photographie est d'abord peinte par-dessus, au pixel près ; le cadre natif
//! n'est caché qu'une fois cette image à l'écran. Au retour, le cadre revient
//! sous la photographie, qui s'efface ensuite. Il n'y a donc jamais d'image
//! vide. La page elle-même reste montrée pour son moteur : une vidéo ou une
//! musique continue.
//!
//! Sans carte à viser (onglet d'un autre espace, filtre, pages côte à côte), la
//! vue vient et repart en fondu.

use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::{Duration, Instant},
};

use gpui::{
    canvas, div, point, prelude::*, px, quad, rgb, rgba, size, AnyElement, App, BorderStyle, Bounds, BoxShadow,
    ContentMask, Context, Corners, Edges, Entity, FocusHandle, Focusable, Hsla, KeyDownEvent, Pixels, RenderImage,
    ScrollDelta, ScrollWheelEvent, SharedString, Subscription, TextRun, Window,
};
use vela_shell::trace::mark;

mod past_view;

use super::{folders, motion, past, thumbs, Anim, Browser, DraggedTab, DropTarget, Tab, Tip, ICONS, TOP_HEIGHT};
use crate::one_line::one_line;
use crate::{
    dev::t,
    engine::TabId,
    keys::Command,
    settings::{space_color, th},
    store::{self, Kind},
    text_input::{Delete, InputChanged, Left, Right, TextInput},
};

// La page recule, puis la carte grandit : départ net, arrivée longue.
const ZOOM_OUT: (f32, [f32; 4]) = (0.46, [0.30, 0.0, 0.10, 1.0]);
const ZOOM_IN: (f32, [f32; 4]) = (0.38, [0.32, 0.0, 0.12, 1.0]);
const FADE: (f32, [f32; 4]) = (0.18, motion::OUT_QUART);
const SETTLE: (f32, [f32; 4]) = (0.24, motion::OUT_QUINT);
const SCROLL: (f32, [f32; 4]) = (0.20, motion::OUT_QUART);

/// Le temps laissé à la photographie de la page avant de partir sans elle.
const PHOTO_PATIENCE: Duration = Duration::from_millis(450);
/// Le temps laissé à une page qui se charge avant de la montrer quand même.
const PAGE_PATIENCE: Duration = Duration::from_millis(2500);
/// Le temps que Windows mette à l'écran ce qu'on vient de peindre ou montrer.
const PRESENT: Duration = Duration::from_millis(60);
/// La miniature de la page courante se rafraîchit tant qu'on la regarde.
const LIVE: Duration = Duration::from_millis(1200);

const RADIUS: f32 = 10.0;
const GAP: f32 = 20.0;
const MARGIN: f32 = 30.0;
/// Le titre sous une carte.
const LABEL: f32 = 30.0;
/// Le nom d'un groupe, au-dessus de ses cartes.
const HEAD: f32 = 32.0;
/// La rangée des espaces et du filtre.
const TOOLS: f32 = 54.0;
/// La plus petite largeur d'une carte avant de faire défiler, et la plus grande.
const LEAST: f32 = 184.0;
const MOST: f32 = 420.0;
const MOST_FEW: f32 = 560.0;
/// Les textures gardées pendant que la vue est ouverte.
const TEXTURES: usize = 64;

// ---------- géométrie ----------

#[derive(Clone, Copy, Debug, PartialEq)]
struct Rect {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

impl Rect {
    fn bounds(self) -> Bounds<Pixels> {
        Bounds::new(point(px(self.x), px(self.y)), size(px(self.w), px(self.h)))
    }

    fn center(self) -> (f32, f32) {
        (self.x + self.w / 2.0, self.y + self.h / 2.0)
    }

    fn shifted(self, x: f32, y: f32) -> Self {
        Self { x: self.x + x, y: self.y + y, ..self }
    }

    fn grown(self, by: f32) -> Self {
        Self { x: self.x - by, y: self.y - by, w: self.w + 2.0 * by, h: self.h + 2.0 * by }
    }

    fn mix(self, to: Self, amount: f32) -> Self {
        let mix = |a: f32, b: f32| a + (b - a) * amount;
        Self { x: mix(self.x, to.x), y: mix(self.y, to.y), w: mix(self.w, to.w), h: mix(self.h, to.h) }
    }

    fn meets(self, other: Self) -> bool {
        self.x < other.x + other.w && other.x < self.x + self.w && self.y < other.y + other.h && other.y < self.y + self.h
    }
}

/// Le point de vue, entre la page (0) et la grille (1).
#[derive(Clone, Copy)]
struct Camera {
    card: Rect,
    page: Rect,
    /// L'agrandissement, et le reste du chemin vers la page (1 : la page).
    scale: f32,
    near: f32,
}

impl Camera {
    fn new(card: Rect, page: Rect, amount: f32) -> Self {
        let full = page.w / card.w;
        let scale = full.powf(1.0 - amount);
        let near = if (full - 1.0).abs() > 0.01 { (scale - 1.0) / (full - 1.0) } else { 1.0 - amount };
        Self { card, page, scale, near }
    }

    fn focus(&self) -> (f32, f32) {
        let ((cx, cy), (px, py)) = (self.card.center(), self.page.center());
        (cx + (px - cx) * self.near, cy + (py - cy) * self.near)
    }

    fn see(&self, rect: Rect) -> Rect {
        let ((x, y), (cx, cy)) = (self.focus(), self.card.center());
        Rect { x: x + (rect.x - cx) * self.scale, y: y + (rect.y - cy) * self.scale, w: rect.w * self.scale, h: rect.h * self.scale }
    }

    /// La carte visée : elle finit exactement sur la page, même si les
    /// proportions diffèrent un peu.
    fn hero(&self) -> Rect {
        let (x, y) = self.focus();
        let w = self.card.w + (self.page.w - self.card.w) * self.near;
        let h = self.card.h + (self.page.h - self.card.h) * self.near;
        Rect { x: x - w / 2.0, y: y - h / 2.0, w, h }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
struct Layout {
    /// Une carte par onglet, dans l'ordre des groupes (image seule, sans titre).
    cards: Vec<Rect>,
    /// Le rectangle entier de chaque groupe, son nom compris.
    groups: Vec<Rect>,
    height: f32,
}

/// Range les groupes sur `columns` colonnes. Deux petits groupes tiennent côte
/// à côte sur la même rangée ; un grand en prend autant qu'il lui faut.
fn place(groups: &[usize], columns: usize, width: f32, tall: f32) -> Layout {
    let mut layout = Layout::default();
    let (step, row) = (width + GAP, tall + LABEL + GAP);
    let (mut cursor, mut y, mut band) = (0usize, 0.0f32, 0.0f32);
    for &count in groups {
        let slots = count.max(1);
        if cursor > 0 && cursor + slots > columns {
            y += band;
            (cursor, band) = (0, 0.0);
        }
        let rows = slots.div_ceil(columns);
        let left = cursor as f32 * step;
        for index in 0..count {
            layout.cards.push(Rect {
                x: left + (index % columns) as f32 * step,
                y: y + HEAD + (index / columns) as f32 * row,
                w: width,
                h: tall,
            });
        }
        let wide = slots.min(columns) as f32;
        layout.groups.push(Rect { x: left, y, w: wide * step - GAP, h: HEAD + rows as f32 * row - GAP });
        band = band.max(HEAD + rows as f32 * row + 6.0);
        cursor = if rows > 1 { columns } else { cursor + slots };
    }
    layout.height = (y + band - GAP).max(0.0);
    layout
}

/// La plus grande taille de carte qui montre tout ; à défaut, une taille encore
/// lisible, et la vue défile. Le tout centré dans `width` × `height`.
fn arrange(groups: &[usize], width: f32, height: f32, aspect: f32) -> Layout {
    if groups.is_empty() {
        return Layout::default();
    }
    let inner = (width - 2.0 * MARGIN).max(120.0);
    let total: usize = groups.iter().map(|count| (*count).max(1)).sum();
    let most = if total <= 2 { MOST_FEW } else { MOST }.min(inner * 0.72);
    // Une fenêtre étroite garde trois colonnes, tant que les cartes restent lisibles.
    let least = LEAST.min(((inner - 2.0 * GAP) / 3.0).floor()).max(130.0);
    let mut best: Option<(f32, Layout)> = None;
    let mut last = None;
    for columns in 1..=total.min(14) {
        let card = ((inner - (columns - 1) as f32 * GAP) / columns as f32).min(most).floor();
        if card < least && columns > 1 {
            break;
        }
        let layout = place(groups, columns, card, (card / aspect).round());
        if layout.height <= height && best.as_ref().is_none_or(|(width, _)| card >= *width) {
            best = Some((card, layout.clone()));
        }
        last = Some(layout);
    }
    let Some(mut layout) = best.map(|(_, layout)| layout).or(last) else { return Layout::default() };
    let used = layout.groups.iter().map(|group| group.x + group.w).fold(0.0, f32::max);
    let (x, y) = (((width - used) / 2.0).round(), ((height - layout.height).max(0.0) * 0.4).round());
    for rect in layout.cards.iter_mut().chain(layout.groups.iter_mut()) {
        *rect = rect.shifted(x, y);
    }
    layout
}

/// La carte voisine dans une direction : d'abord la rangée la plus proche,
/// puis la colonne la plus proche.
fn neighbour(cards: &[Rect], from: usize, key: &str) -> usize {
    let Some(here) = cards.get(from) else { return 0 };
    match key {
        "left" => from.saturating_sub(1),
        "right" => (from + 1).min(cards.len() - 1),
        _ => {
            let way = if key == "up" { -1.0 } else { 1.0 };
            let far = |card: &Rect| ((card.y - here.y) * way, (card.center().0 - here.center().0).abs());
            cards
                .iter()
                .enumerate()
                .map(|(index, card)| (index, far(card)))
                .filter(|(_, (dy, _))| *dy > 4.0)
                .min_by(|(_, a), (_, b)| (a.0 + a.1 * 0.001).total_cmp(&(b.0 + b.1 * 0.001)))
                .map_or(from, |(index, _)| index)
        }
    }
}

/// Pour comparer sans se soucier des majuscules, des accents ni des points de
/// voyelle de l'hébreu.
fn plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars().flat_map(char::to_lowercase) {
        match c {
            'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' => out.push('a'),
            'ç' => out.push('c'),
            'è' | 'é' | 'ê' | 'ë' => out.push('e'),
            'ì' | 'í' | 'î' | 'ï' => out.push('i'),
            'ñ' => out.push('n'),
            'ò' | 'ó' | 'ô' | 'õ' | 'ö' => out.push('o'),
            'ù' | 'ú' | 'û' | 'ü' => out.push('u'),
            'ÿ' | 'ý' => out.push('y'),
            'œ' => out.push_str("oe"),
            'æ' => out.push_str("ae"),
            '\u{0300}'..='\u{036f}' | '\u{0591}'..='\u{05bd}' | '\u{05bf}'..='\u{05c7}' | '\u{064b}'..='\u{0652}' => {}
            _ => out.push(c),
        }
    }
    out
}

/// Chaque mot tapé doit se trouver dans l'un des textes.
fn matches(query: &str, texts: &[&str]) -> bool {
    let texts: Vec<String> = texts.iter().map(|text| plain(text)).collect();
    plain(query).split_whitespace().all(|word| texts.iter().any(|text| text.contains(word)))
}

fn ramp(value: f32, from: f32, to: f32) -> f32 {
    let x = ((value - from) / (to - from)).clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

// ---------- l'état ----------

#[derive(Clone, Copy, Debug, PartialEq)]
enum Phase {
    /// On attend la photographie de la page. Rien ne se voit encore.
    Photo,
    /// La vue est là (ou arrive).
    Open,
    /// La carte choisie grandit.
    Close,
    /// Elle remplit la page, qui n'a pas encore dessiné.
    Hold,
    /// Le cadre natif revient, sous la photographie.
    Present,
    /// La photographie s'efface.
    Reveal,
}

#[derive(Clone, Debug, PartialEq)]
enum GroupKind {
    Essentials,
    Pinned,
    Tabs,
    Folder(String),
}

struct Group {
    kind: GroupKind,
    name: String,
    glyph: String,
    color: Option<u32>,
    tabs: Vec<TabId>,
}

struct Texture {
    image: Arc<RenderImage>,
    stamp: u64,
    born: Instant,
    used: u64,
}

pub(super) struct Overview {
    phase: Phase,
    since: Instant,
    /// L'espace regardé : changer ici ne charge aucune page.
    space: String,
    field: Entity<TextInput>,
    _listen: Subscription,
    query: String,
    selected: Option<TabId>,
    hovered: Option<TabId>,
    /// L'onglet courant tel que la vue le connaît : s'il change ailleurs (un
    /// clic dans la barre latérale), la vue va vers lui.
    current: Option<TabId>,
    /// 0 : la page ; 1 : la grille.
    amount: Anim,
    /// La carte visée. Aucune : un simple fondu.
    target: Option<TabId>,
    /// La vue entière, quand elle s'efface.
    veil: Anim,
    /// La page est cachée derrière la vue.
    hidden: bool,
    photo: Option<(TabId, Arc<RenderImage>)>,
    /// Une photographie de la page qui revient a été demandée.
    again: bool,
    scroll: Anim,
    reach: f32,
    /// Les cartes glissent vers leur nouvelle place quand la liste change.
    settle: Anim,
    before: HashMap<TabId, Rect>,
    drawn: HashMap<TabId, Rect>,
    order: Vec<TabId>,
    cards: Vec<Rect>,
    textures: HashMap<TabId, Texture>,
    making: HashSet<TabId>,
    aspect: f32,
    frame: u64,
    live: Instant,
    /// Les jours où l'on peut remonter, du plus récent au plus ancien.
    days: Vec<u64>,
    /// Celui qu'on regarde, à la place de maintenant.
    past: Option<past_view::Shown>,
}

impl Overview {
    fn enter(&mut self, phase: Phase) {
        self.phase = phase;
        self.since = Instant::now();
    }

    fn rest(&self) -> bool {
        self.phase == Phase::Open && self.amount.done()
    }

    fn moving(&self) -> bool {
        !self.amount.done()
            || !self.veil.done()
            || !self.scroll.done()
            || !self.settle.done()
            || self.textures.values().any(|texture| texture.born.elapsed() < BIRTH)
    }
}

/// Une miniature qui arrive après la carte se fond dessus.
const BIRTH: Duration = Duration::from_millis(160);

/// De quoi peindre une carte, hors de l'arbre des éléments : gpui arrondit les
/// rectangles des éléments au pixel, ce qui ferait trembler le mouvement.
struct Plate {
    rect: Rect,
    radius: f32,
    alpha: f32,
    /// Les images, de la plus basse à la plus haute, avec leur opacité.
    images: Vec<(Arc<RenderImage>, f32)>,
    /// Sans miniature : l'icône du site, ou sa première lettre, et leur côté.
    mark: Option<(Option<Arc<RenderImage>>, SharedString, f32)>,
    ring: Option<Hsla>,
    /// Coupée en haut : une carte défilée passe sous les outils.
    top: f32,
}

fn paint_plate(plate: &Plate, stroke: Hsla, base: Hsla, window: &mut Window, cx: &mut App) {
    let bounds = plate.rect.bounds();
    let round = Corners::all(px(plate.radius));
    let view = window.viewport_size();
    let mask = Bounds::new(point(px(0.), px(plate.top)), size(view.width, view.height - px(plate.top)));
    window.with_content_mask(Some(ContentMask { bounds: mask }), |window| {
        if plate.radius > 0.5 {
            let shadow = BoxShadow {
                color: Hsla { h: 0., s: 0., l: 0., a: 0.34 * plate.alpha },
                offset: point(px(0.), px(8.)),
                blur_radius: px(22.),
                spread_radius: px(-2.),
            };
            window.paint_shadows(bounds, round, &[shadow]);
        }
        // (jamais sous une photo pleine : quand la vue se dissipe, le fond
        // sombre se verrait au travers)
        if !plate.images.iter().any(|(_, alpha)| *alpha > 0.99) {
            window.paint_quad(quad(bounds, round, base.opacity(plate.alpha), Edges::default(), gpui::transparent_black(), BorderStyle::Solid));
        }
        if let Some((icon, letter, side)) = &plate.mark {
            let side = *side;
            let (x, y) = plate.rect.center();
            let at = Rect { x: x - side / 2.0, y: y - side / 2.0 - plate.rect.h * 0.05, w: side, h: side };
            match icon {
                Some(icon) => {
                    let _ = window.paint_image(at.bounds(), Corners::all(px(side * 0.2)), icon.clone(), 0, false);
                }
                None => {
                    let tile: Hsla = rgba(0xffffff1f).into();
                    window.paint_quad(quad(at.bounds(), Corners::all(px(side / 3.0)), tile.opacity(plate.alpha), Edges::default(), gpui::transparent_black(), BorderStyle::Solid));
                    let font = window.text_style().font();
                    let run = TextRun { len: letter.len(), font, color: Hsla::from(rgb(th().text)).opacity(plate.alpha), background_color: None, underline: None, strikethrough: None };
                    // (une taille sur deux : chaque taille de lettre est gardée par gpui)
                    let tall = (side * 0.3).round() * 2.0;
                    let line = window.text_system().shape_line(letter.clone(), px(tall), &[run], None);
                    let _ = line.paint(point(px(x) - line.width * 0.5, px(at.y)), px(side), window, cx);
                }
            }
        }
        for (image, _) in plate.images.iter().filter(|(_, alpha)| *alpha > 0.99) {
            let _ = window.paint_image(bounds, round, image.clone(), 0, false);
        }
        if plate.radius > 0.5 {
            window.paint_quad(quad(bounds, round, gpui::transparent_black(), Edges::all(px(1.)), stroke.opacity(plate.alpha), BorderStyle::Solid));
        }
        if let Some(ring) = plate.ring {
            let around = plate.rect.grown(4.0).bounds();
            window.paint_quad(quad(around, Corners::all(px(plate.radius + 4.0)), gpui::transparent_black(), Edges::all(px(2.)), ring, BorderStyle::Solid));
        }
    });
}

/// Une image à demi transparente : gpui ne règle l'opacité d'une image que par
/// l'élément qui la porte.
fn fading_image(rect: Rect, radius: f32, image: Arc<RenderImage>, alpha: f32, top: f32) -> impl IntoElement {
    let paint = move |_: Bounds<Pixels>, _: (), window: &mut Window, _: &mut App| {
        let view = window.viewport_size();
        let mask = Bounds::new(point(px(0.), px(top)), size(view.width, view.height - px(top)));
        window.with_content_mask(Some(ContentMask { bounds: mask }), |window| {
            let _ = window.paint_image(rect.bounds(), Corners::all(px(radius)), image, 0, false);
        });
    };
    div().absolute().size_full().opacity(alpha).child(canvas(|_, _, _| {}, paint).absolute().size_full())
}

impl Browser {
    /// La vue est ouverte et prend les touches (pas en train de repartir).
    pub(super) fn overview_open(&self) -> bool {
        self.overview.as_ref().is_some_and(|view| matches!(view.phase, Phase::Photo | Phase::Open))
    }

    /// Le cadre natif est caché derrière la vue.
    pub(super) fn overview_hides_page(&self) -> bool {
        self.overview.as_ref().is_some_and(|view| view.hidden)
    }

    /// La part de la vue à l'écran : le bandeau du haut la suit.
    pub(super) fn overview_reveal(&self) -> Option<f32> {
        self.overview.as_ref().map(|view| match view.phase {
            Phase::Photo => 0.0,
            Phase::Reveal => view.amount.value() * view.veil.value(),
            _ => view.amount.value(),
        })
    }

    pub(super) fn overview_wants(&self, id: TabId) -> bool {
        self.active == Some(id)
            && self.overview.as_ref().is_some_and(|view| matches!(view.phase, Phase::Photo | Phase::Close | Phase::Hold))
    }

    /// La photographie entière de la page est prête (ou ne viendra pas).
    pub(super) fn overview_photo(&mut self, id: TabId, image: Option<Arc<RenderImage>>, cx: &mut Context<Self>) {
        let wanted = self.overview_wants(id);
        match (self.overview.as_mut().filter(|_| wanted), image) {
            (Some(view), Some(image)) => {
                if let Some((_, old)) = view.photo.replace((id, image)) {
                    self.thumbs.stale.push(old);
                }
            }
            (Some(view), None) => {
                if view.phase == Phase::Photo {
                    view.since = Instant::now() - PHOTO_PATIENCE;
                }
            }
            (None, Some(image)) => self.thumbs.stale.push(image),
            (None, None) => {}
        }
        cx.notify();
    }

    // ---------- ouvrir, refermer ----------

    fn overview_start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.page_fullscreen.is_some() {
            self.leave_page_fullscreen(window);
        }
        if self.glance.is_some() {
            self.glance_drop();
        }
        if self.picker.is_some() {
            self.close_picker(window, cx);
        }
        self.close_find(cx);
        if self.tweaks.open {
            self.close_tweaks(cx);
        }
        if self.capture.wants_keyboard() {
            self.capture_close(cx);
        }
        self.hover_drop();
        self.bar = None;
        self.panel = None;
        self.tab_menu = None;
        self.whats_new = None;
        self.downloads.open = false;
        self.history_panel.open = false;
        self.bookmarks_panel.open = false;
        self.closed_panel.open = false;

        let field = cx.new(|cx| TextInput::new(("Filtrer les onglets", "Filter tabs"), cx));
        let listen = cx.subscribe_in(&field, window, |this, field, _: &InputChanged, _window, cx| {
            let query = field.read(cx).text().to_string();
            this.overview_filter(query, cx);
        });
        let now = Instant::now();
        let shown = self.active.filter(|id| self.shown == Some(*id));
        self.overview = Some(Overview {
            phase: Phase::Photo,
            since: now,
            space: self.space_id(),
            field: field.clone(),
            _listen: listen,
            query: String::new(),
            selected: self.active,
            hovered: None,
            current: self.active,
            amount: Anim::at(0.0),
            target: shown.filter(|_| self.split_companion().is_none()),
            veil: Anim::at(1.0),
            hidden: false,
            photo: None,
            again: false,
            scroll: Anim::at(0.0),
            reach: 0.0,
            settle: Anim::at(1.0),
            before: HashMap::new(),
            drawn: HashMap::new(),
            order: Vec::new(),
            cards: Vec::new(),
            textures: HashMap::new(),
            making: HashSet::new(),
            aspect: 1.6,
            frame: 0,
            live: now,
            days: if self.private { Vec::new() } else { past::days() },
            past: None,
        });
        self.thumbs_pause();
        if let Some(id) = shown {
            self.thumb_ask(id);
        }
        mark("vue d'ensemble : demandée");
        self.focus_field(&field, window, cx);
        cx.notify();
    }

    /// Oublie la vue sans un mouvement, et rend ses images.
    pub(super) fn overview_drop(&mut self) {
        let Some(view) = self.overview.take() else { return };
        self.thumbs.stale.extend(view.textures.into_values().map(|texture| texture.image));
        self.thumbs.stale.extend(view.photo.map(|(_, image)| image));
        if let Some(past) = view.past {
            self.past_drop(past);
        }
    }

    /// Vers cet onglet : sa carte grandit jusqu'à devenir la page.
    fn overview_go(&mut self, id: TabId, window: &mut Window, cx: &mut Context<Self>) {
        if self.tab(id).is_none() || !self.overview_open() {
            return;
        }
        if let Some(view) = self.overview.as_mut() {
            view.selected = Some(id);
        }
        if self.active != Some(id) || !self.tab(id).is_some_and(|tab| tab.loaded) {
            self.select(id, window, cx);
        }
        self.overview_leave(cx);
    }

    /// Retour à la page courante, celle qu'on vient de choisir ou non.
    fn overview_leave(&mut self, cx: &mut Context<Self>) {
        self.past_close(cx);
        let (active, split) = (self.active, self.split_companion().is_some());
        let Some(view) = self.overview.as_mut() else { return };
        view.current = active;
        view.hovered = None;
        view.again = false;
        if let Some((_, old)) = view.photo.take_if(|(tab, _)| Some(*tab) != active) {
            self.thumbs.stale.push(old);
        }
        // Rien n'est encore visible : rien à animer.
        if view.phase == Phase::Photo {
            self.overview_drop();
            self.overview_over(cx);
            return;
        }
        view.target = active.filter(|id| !split && view.order.contains(id));
        if view.target.is_some() {
            view.amount.go(0.0, motion::spec(ZOOM_IN));
            view.enter(Phase::Close);
        } else {
            view.enter(Phase::Hold);
        }
        cx.notify();
    }

    /// La page d'abord : la vue s'efface sur place, ce qu'on a demandé s'ouvre
    /// tout de suite par-dessus.
    fn overview_cut(&mut self, cx: &mut Context<Self>) {
        let Some(view) = self.overview.as_mut() else { return };
        if view.phase == Phase::Photo {
            self.overview_drop();
        } else {
            view.target = None;
            view.hidden = false;
            view.enter(Phase::Present);
        }
        cx.notify();
    }

    fn overview_over(&mut self, cx: &mut Context<Self>) {
        self.keyboard_to_page();
        if let Some(id) = self.active {
            self.thumbs_resume(id);
        }
        cx.notify();
    }

    // ---------- commandes et touches ----------

    /// Les commandes pendant la vue. Vrai : celle-ci est faite.
    pub(super) fn overview_command(&mut self, command: Command, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if command == Command::Overview {
            match self.overview.as_ref().map(|view| view.phase) {
                None => self.overview_start(window, cx),
                Some(Phase::Photo | Phase::Open) => self.overview_leave(cx),
                Some(_) => {}
            }
            return true;
        }
        if !self.overview_open() {
            return false;
        }
        let count = self.spaces.len();
        let here = self.overview_space_index();
        match command {
            // Un autre jour se regarde : rien ne s'y ferme.
            Command::CloseTab | Command::ReopenTab if self.past_open() => {}
            Command::NextTab if self.past_open() => self.past_step("right", cx),
            Command::PreviousTab if self.past_open() => self.past_step("left", cx),
            Command::CloseTab => {
                if let Some(id) = self.overview.as_ref().and_then(|view| view.selected) {
                    self.overview_close_tab(id, window, cx);
                }
            }
            Command::ReopenTab => {
                self.reopen_closed(0, window, cx);
                // (l'onglet rouvert rejoint la grille, on y reste)
                let (active, space) = (self.active, self.active_tab().map(|tab| (tab.kind, tab.space.clone())));
                if let Some(view) = self.overview.as_mut() {
                    view.current = active;
                    view.selected = active;
                    if let Some((_, space)) = space.filter(|(kind, _)| *kind != Kind::Essential) {
                        view.space = space;
                    }
                }
                self.overview_reveal_selected(cx);
            }
            Command::NextSpace => self.overview_space((here + 1) % count, cx),
            Command::PreviousSpace => self.overview_space((here + count - 1) % count, cx),
            Command::SelectSpace(index) => self.overview_space(index, cx),
            Command::NextTab => self.overview_step("right", cx),
            Command::PreviousTab => self.overview_step("left", cx),
            Command::ToggleSidebar | Command::Fullscreen | Command::PrivateWindow | Command::SelectTab(_) | Command::LastTab => return false,
            _ => {
                self.overview_cut(cx);
                return false;
            }
        }
        true
    }

    /// Une touche pendant la vue. Vrai : elle est prise.
    pub(super) fn overview_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let modifiers = event.keystroke.modifiers;
        if !self.overview_open() || modifiers.control || modifiers.alt || self.renaming() || self.picker.is_some() || self.tab_menu.is_some() {
            return false;
        }
        if self.past_key(event.keystroke.key.as_str(), modifiers.shift, window, cx) {
            return true;
        }
        match event.keystroke.key.as_str() {
            "escape" => {
                let field = self.overview.as_ref().filter(|view| !view.query.is_empty()).map(|view| view.field.clone());
                match field {
                    Some(field) => {
                        field.update(cx, |field, cx| field.set_text("", false, cx));
                        self.overview_filter(String::new(), cx);
                    }
                    None => self.overview_leave(cx),
                }
            }
            "enter" => {
                if let Some(id) = self.overview.as_ref().and_then(|view| view.selected) {
                    self.overview_go(id, window, cx);
                }
            }
            key @ ("up" | "down" | "left" | "right") => self.overview_step(key, cx),
            "tab" => self.overview_step(if modifiers.shift { "left" } else { "right" }, cx),
            "delete" => {
                if let Some(id) = self.overview.as_ref().and_then(|view| view.selected) {
                    self.overview_close_tab(id, window, cx);
                }
            }
            key @ ("pageup" | "pagedown") => {
                let page = f32::from(window.viewport_size().height) - TOP_HEIGHT - TOOLS - 80.0;
                self.overview_scroll(if key == "pageup" { -page } else { page }, true, cx);
            }
            _ => return false,
        }
        true
    }

    fn overview_step(&mut self, key: &str, cx: &mut Context<Self>) {
        let Some(view) = self.overview.as_mut() else { return };
        let from = view.selected.and_then(|id| view.order.iter().position(|other| *other == id));
        let to = match from {
            Some(from) => neighbour(&view.cards, from, key),
            None => 0,
        };
        view.selected = view.order.get(to).copied();
        self.overview_reveal_selected(cx);
    }

    /// Fait défiler jusqu'à la carte choisie.
    fn overview_reveal_selected(&mut self, cx: &mut Context<Self>) {
        cx.notify();
        let Some(view) = self.overview.as_mut() else { return };
        let Some(at) = view.selected.and_then(|id| view.order.iter().position(|other| *other == id)) else { return };
        let (Some(card), last) = (view.cards.get(at).copied(), view.cards.last().copied()) else { return };
        let Some(last) = last else { return };
        // (`reach` : ce qui dépasse ; la hauteur visible s'en déduit)
        let visible = last.y + last.h + LABEL + GAP - view.reach;
        let now = view.scroll.to;
        let wanted = if card.y - HEAD < now {
            card.y - HEAD
        } else if card.y + card.h + LABEL + GAP > now + visible {
            card.y + card.h + LABEL + GAP - visible
        } else {
            return;
        };
        view.scroll.go(wanted.clamp(0.0, view.reach), motion::spec(SCROLL));
    }

    fn overview_scroll(&mut self, by: f32, smooth: bool, cx: &mut Context<Self>) {
        let Some(view) = self.overview.as_mut().filter(|view| view.phase == Phase::Open) else { return };
        let to = (view.scroll.to + by).clamp(0.0, view.reach);
        if smooth {
            view.scroll.go(to, motion::spec(SCROLL));
        } else {
            view.scroll = Anim::at(to);
        }
        cx.notify();
    }

    fn overview_filter(&mut self, query: String, cx: &mut Context<Self>) {
        let Some(view) = self.overview.as_mut() else { return };
        if view.query == query {
            return;
        }
        view.query = query;
        view.scroll = Anim::at(0.0);
        if view.past.is_some() {
            self.past_select_first();
            return cx.notify();
        }
        let order: Vec<TabId> = self.overview_groups().into_iter().flat_map(|group| group.tabs).collect();
        let active = self.active;
        if let Some(view) = self.overview.as_mut() {
            // Filtrer choisit le premier résultat ; tout revoir, l'onglet courant.
            view.selected = if view.query.is_empty() { active.filter(|id| order.contains(id)) } else { None }.or(order.first().copied());
        }
        cx.notify();
    }

    fn overview_space_index(&self) -> usize {
        let space = self.overview.as_ref().map(|view| view.space.as_str());
        self.spaces.iter().position(|item| Some(item.id.as_str()) == space).unwrap_or(self.current_space)
    }

    /// Regarde un autre espace, sans charger de page ni changer le courant.
    fn overview_space(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(space) = self.spaces.get(index).map(|space| space.id.clone()) else { return };
        self.past_close(cx);
        let Some(view) = self.overview.as_mut().filter(|view| view.space != space) else { return };
        view.space = space;
        view.scroll = Anim::at(0.0);
        let order: Vec<TabId> = self.overview_groups().into_iter().flat_map(|group| group.tabs).collect();
        let wanted = self.active.filter(|id| order.contains(id) && self.tab(*id).is_some_and(|tab| tab.kind != Kind::Essential));
        let first = order.iter().copied().find(|id| self.tab(*id).is_some_and(|tab| tab.kind != Kind::Essential));
        if let Some(view) = self.overview.as_mut() {
            view.selected = wanted.or(first).or(order.first().copied());
        }
        cx.notify();
    }

    fn overview_close_tab(&mut self, id: TabId, window: &mut Window, cx: &mut Context<Self>) {
        // Un onglet épinglé qui dort déjà n'a rien à fermer.
        if self.tab(id).is_none_or(|tab| tab.kind != Kind::Normal && !tab.loaded) {
            return;
        }
        let next = self.overview.as_ref().and_then(|view| {
            let at = view.order.iter().position(|other| *other == id)?;
            view.order.get(at + 1).or_else(|| at.checked_sub(1).and_then(|before| view.order.get(before))).copied()
        });
        let stays = self.tab(id).is_some_and(|tab| tab.kind != Kind::Normal);
        self.close(id, window, cx);
        let active = self.active;
        if let Some(view) = self.overview.as_mut() {
            view.current = active;
            if view.selected == Some(id) && !stays {
                view.selected = next;
            }
            if let Some((_, old)) = view.photo.take_if(|(tab, _)| *tab == id) {
                self.thumbs.stale.push(old);
            }
        }
        self.overview_reveal_selected(cx);
    }

    /// Dépose une carte sur un groupe.
    fn overview_drop_in(&mut self, id: TabId, kind: &GroupKind, cx: &mut Context<Self>) {
        match kind {
            GroupKind::Folder(folder) => {
                self.put_in_folder(id, folder);
            }
            GroupKind::Essentials => self.overview_move(id, DropTarget::EssentialsEnd),
            GroupKind::Pinned => self.overview_move(id, DropTarget::PinnedTop),
            GroupKind::Tabs => self.overview_move(id, DropTarget::NormalEnd),
        }
        cx.notify();
    }

    /// Déplace un onglet comme dans la barre latérale, dans l'espace regardé
    /// ici : celui de la fenêtre ne change pas.
    fn overview_move(&mut self, id: TabId, target: DropTarget) {
        let here = self.overview_space_index();
        let kept = std::mem::replace(&mut self.current_space, here);
        self.move_tab(id, target);
        self.current_space = kept;
        self.dirty = true;
    }

    fn overview_drop_space(&mut self, id: TabId, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(space) = self.spaces.get(index).map(|space| space.id.clone()) else { return };
        self.move_to_space(id, space, window, cx);
        let active = self.active;
        if let Some(view) = self.overview.as_mut() {
            view.current = active;
        }
        cx.notify();
    }

    // ---------- le temps ----------

    pub(super) fn overview_tick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (active, shown) = (self.active, self.shown);
        let asking = self.thumb_asking();
        let Some(view) = self.overview.as_mut() else { return };
        let waited = view.since.elapsed();
        match view.phase {
            Phase::Photo => {
                let ready = view.photo.is_some() || view.target.is_none() || waited >= PHOTO_PATIENCE;
                if ready {
                    mark(&format!("vue d'ensemble : part après {} ms", waited.as_millis()));
                    let spec = if view.target.is_some() { ZOOM_OUT } else { FADE };
                    view.amount.go(1.0, motion::spec(spec));
                    view.enter(Phase::Open);
                    cx.notify();
                }
            }
            Phase::Open => {
                // L'onglet courant a changé ailleurs : on va vers lui.
                if view.current != active {
                    view.current = active;
                    match active {
                        Some(id) if view.order.contains(&id) || self.tab(id).is_some() => self.overview_leave(cx),
                        _ => {}
                    }
                    return;
                }
                let covered = if view.target.is_some() { waited >= PRESENT } else { view.amount.done() && waited >= PRESENT };
                if covered && !view.hidden {
                    view.hidden = true;
                    cx.notify();
                }
                if view.rest() && view.live.elapsed() >= LIVE && !asking {
                    view.live = Instant::now();
                    if let Some(id) = active.filter(|id| shown == Some(*id)) {
                        self.thumb_ask(id);
                    }
                }
                self.overview_keep_focus(window, cx);
            }
            Phase::Close | Phase::Hold => {
                // La page choisie est à l'écran du moteur : sa vraie photo, pour
                // finir net (et à l'image près, si elle bouge).
                let ask = active.filter(|id| shown == Some(*id) && !view.again && !asking && view.target.is_some());
                if ask.is_some() {
                    view.again = true;
                }
                if view.phase == Phase::Close && view.amount.done() {
                    view.enter(Phase::Hold);
                    cx.notify();
                } else if view.phase == Phase::Hold {
                    let ready = active.is_none() || shown == active;
                    if ready || waited >= PAGE_PATIENCE {
                        view.hidden = false;
                        view.enter(Phase::Present);
                        cx.notify();
                    }
                }
                if let Some(id) = ask {
                    self.thumb_ask(id);
                }
            }
            Phase::Present => {
                if waited >= PRESENT {
                    view.veil.go(0.0, motion::spec(FADE));
                    view.enter(Phase::Reveal);
                    cx.notify();
                }
            }
            Phase::Reveal => {
                if view.veil.done() {
                    mark("vue d'ensemble : refermée");
                    self.overview_drop();
                    self.overview_over(cx);
                }
            }
        }
    }

    /// Le filtre garde le clavier : un clic sur une carte l'emporterait.
    fn overview_keep_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.renaming() || self.picker.is_some() || self.tab_menu.is_some() {
            return;
        }
        let Some(field) = self.overview.as_ref().map(|view| view.field.clone()) else { return };
        let handle: FocusHandle = field.focus_handle(cx);
        if !handle.is_focused(window) {
            window.focus(&handle);
        }
    }

    // ---------- dessin ----------

    /// Les groupes de l'espace regardé, dans l'ordre de la barre latérale.
    fn overview_groups(&self) -> Vec<Group> {
        let Some(view) = self.overview.as_ref() else { return Vec::new() };
        let filtering = !view.query.trim().is_empty();
        let order = folders::display_order(&self.tabs, &self.folders);
        let here: Vec<&Tab> = order
            .into_iter()
            .map(|index| &self.tabs[index])
            .filter(|tab| tab.kind == Kind::Essential || tab.space == view.space)
            .collect();
        let keep = |tab: &Tab, group: &str| {
            !filtering || matches(&view.query, &[tab.label(), &tab.title, store::display_host(&tab.url), group])
        };
        let mut groups: Vec<Group> = Vec::new();
        let essentials: Vec<TabId> = here.iter().filter(|tab| tab.kind == Kind::Essential && keep(tab, "")).map(|tab| tab.id).collect();
        groups.push(Group { kind: GroupKind::Essentials, name: t("Essentiels", "Essentials").into(), glyph: "\u{E734}".into(), color: None, tabs: essentials });
        for kind in [Kind::Pinned, Kind::Normal] {
            let loose: Vec<TabId> =
                here.iter().filter(|tab| tab.kind == kind && tab.folder.is_empty() && keep(tab, "")).map(|tab| tab.id).collect();
            let (key, name, glyph) = if kind == Kind::Pinned {
                (GroupKind::Pinned, t("Épinglés", "Pinned"), "\u{E718}")
            } else {
                (GroupKind::Tabs, t("Onglets", "Tabs"), "\u{E8A9}")
            };
            groups.push(Group { kind: key, name: name.into(), glyph: glyph.into(), color: None, tabs: loose });
            for folder in self.folders.iter().filter(|folder| folder.kind == kind && folder.space == view.space) {
                let name = folders::label(folder);
                let tabs: Vec<TabId> = here.iter().filter(|tab| tab.folder == folder.id && keep(tab, &name)).map(|tab| tab.id).collect();
                if filtering && tabs.is_empty() {
                    continue;
                }
                groups.push(Group {
                    kind: GroupKind::Folder(folder.id.clone()),
                    name,
                    glyph: folders::glyph(folder),
                    color: space_color(&folder.color),
                    tabs,
                });
            }
        }
        // (un dossier vide reste, on peut y déposer ; les autres groupes non)
        groups.retain(|group| !group.tabs.is_empty() || matches!(group.kind, GroupKind::Folder(_)));
        groups
    }

    /// Prépare, hors du fil de l'interface, les textures des cartes données.
    fn overview_textures(&mut self, visible: &[TabId], cx: &mut Context<Self>) {
        let mut wanted = Vec::new();
        for id in visible {
            let Some((stamp, jpeg)) = self.thumb(*id).map(|thumb| (thumb.stamp, thumb.jpeg.clone())) else { continue };
            let Some(view) = self.overview.as_mut() else { return };
            let frame = view.frame;
            let fresh = view.textures.get_mut(id).is_some_and(|texture| {
                texture.used = frame;
                texture.stamp == stamp
            });
            if !fresh && view.making.len() < 8 && view.making.insert(*id) {
                wanted.push((*id, stamp, jpeg, view.aspect));
            }
        }
        for (id, stamp, jpeg, aspect) in wanted {
            let work = cx.background_spawn(async move { thumbs::picture(&jpeg, Some(aspect)) });
            cx.spawn(async move |this, cx| {
                let image = work.await;
                let _ = this.update(cx, |this, cx| {
                    let Some(view) = this.overview.as_mut() else {
                        return this.thumbs.stale.extend(image);
                    };
                    view.making.remove(&id);
                    let Some(image) = image else { return };
                    // (une page qui se rafraîchit ne réapparaît pas en fondu)
                    let born = match view.textures.get(&id) {
                        Some(_) => Instant::now() - BIRTH,
                        None => Instant::now(),
                    };
                    let frame = view.frame;
                    if let Some(old) = view.textures.insert(id, Texture { image, stamp, born, used: frame }) {
                        this.thumbs.stale.push(old.image);
                    }
                    while view.textures.len() > TEXTURES {
                        let oldest = view.textures.iter().min_by_key(|(_, texture)| texture.used).map(|(id, _)| *id);
                        let Some(old) = oldest.and_then(|id| view.textures.remove(&id)) else { break };
                        this.thumbs.stale.push(old.image);
                    }
                    cx.notify();
                });
            })
            .detach();
        }
    }

    /// La vue entière, peinte sur la page. `page` : le rectangle de la page ;
    /// `left`, `top` : où s'arrêtent la barre latérale et le bandeau du haut.
    pub(super) fn overview_layer(
        &mut self,
        page: Bounds<Pixels>,
        left: f32,
        top: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if self.overview.as_ref()?.phase == Phase::Photo {
            // (les textures se préparent pendant qu'on attend la page)
            let groups = self.overview_groups();
            let near: Vec<TabId> = groups.iter().flat_map(|group| group.tabs.iter().copied()).take(40).collect();
            self.overview.as_mut()?.aspect = card_aspect(page);
            self.overview_textures(&near, cx);
            return None;
        }
        if self.past_open() {
            let page = Rect { x: f32::from(page.origin.x), y: 0.0, w: f32::from(page.size.width), h: f32::from(page.size.height) };
            return self.past_layer(page, (left, top), window, cx);
        }
        let groups = self.overview_groups();
        let page = Rect { x: f32::from(page.origin.x), y: 0.0, w: f32::from(page.size.width), h: f32::from(page.size.height) };
        let start = if self.fullscreen { 0.0 } else { TOP_HEIGHT } + TOOLS;
        let area = Rect { x: page.x, y: start, w: page.w, h: (page.h - start).max(80.0) };
        let aspect = card_aspect(page.bounds());
        let counts: Vec<usize> = groups.iter().map(|group| group.tabs.len()).collect();
        let layout = arrange(&counts, area.w, area.h - 16.0, aspect);
        let order: Vec<TabId> = groups.iter().flat_map(|group| group.tabs.iter().copied()).collect();

        let view = self.overview.as_mut()?;
        view.frame += 1;
        if view.moving() {
            window.request_animation_frame();
        }
        // Une autre forme de page : les textures sont recoupées.
        if (view.aspect - aspect).abs() > 0.01 {
            view.aspect = aspect;
            view.textures.values_mut().for_each(|texture| texture.stamp = 0);
        }
        view.reach = (layout.height + 16.0 - area.h).max(0.0);
        if view.scroll.to > view.reach {
            view.scroll = Anim::at(view.reach);
        }
        let first = view.drawn.is_empty() && view.order.is_empty();
        if view.order != order {
            if first {
                // On arrive sur l'onglet courant : sa carte est à l'écran.
                if let Some(card) = view.selected.and_then(|id| order.iter().position(|other| *other == id)).map(|at| layout.cards[at]) {
                    let middle = card.y + card.h / 2.0 - area.h / 2.0;
                    view.scroll = Anim::at(if card.y + card.h + LABEL > area.h { middle.clamp(0.0, view.reach) } else { 0.0 });
                }
            } else {
                view.before = std::mem::take(&mut view.drawn);
                view.settle = Anim::at(0.0);
                view.settle.go(1.0, motion::spec(SETTLE));
                window.request_animation_frame();
            }
            view.order = order.clone();
        }
        view.cards = layout.cards.clone();

        let scroll = view.scroll.value().round();
        let amount = view.amount.value();
        let settle = view.settle.value();
        let veil = view.veil.value();
        let (phase, target) = (view.phase, view.target);
        // Au fondu, c'est la vue entière qui s'éclaircit, la grille en place.
        let alpha = if target.is_some() { veil } else { veil * amount };
        let grid = if target.is_some() { amount } else { 1.0 };
        let rest: Vec<Rect> = layout.cards.iter().map(|card| card.shifted(area.x, area.y - scroll)).collect();
        let camera = target
            .and_then(|id| order.iter().position(|other| *other == id))
            .map(|at| Camera::new(rest[at], page, grid));

        // Où chaque carte se trouve dans cette image.
        let window_area = Rect { x: left, y: top, w: page.x + page.w - left, h: page.h - top };
        let mut drawn = HashMap::new();
        let mut visible = Vec::new();
        for (index, id) in order.iter().enumerate() {
            let mut rect = rest[index];
            if settle < 1.0 {
                rect = match view.before.get(id) {
                    Some(from) => from.mix(rect, settle),
                    None => rect.grown(-rect.w * 0.05 * (1.0 - settle)),
                };
            }
            drawn.insert(*id, rect);
            let seen = match camera {
                Some(camera) if target == Some(*id) => camera.hero(),
                Some(camera) => camera.see(rect),
                None => rect,
            };
            if seen.meets(window_area) || Some(*id) == target {
                visible.push((index, *id, seen));
            }
        }
        view.drawn = drawn;
        if settle >= 1.0 {
            view.before.clear();
        }
        // Les textures des cartes à l'écran, et d'une rangée de chaque côté.
        let margin = Rect { x: area.x, y: area.y - 260.0, w: area.w, h: area.h + 520.0 };
        let near: Vec<TabId> = order.iter().enumerate().filter(|(index, _)| rest[*index].meets(margin)).map(|(_, id)| *id).collect();
        self.overview_textures(&near, cx);

        let view = self.overview.as_ref()?;
        let stroke: Hsla = rgba(0xffffff1a).into();
        let base: Hsla = rgb(th().panel).into();
        let accent = self.spaces.get(self.overview_space_index()).and_then(|space| space_color(&space.color)).unwrap_or(th().text);
        // Les outils et les titres arrivent quand les cartes se posent.
        // En repartant, ils s'effacent d'abord : ils ne suivent pas les cartes.
        let labels = ramp(grid, 0.95, 1.0);
        let rest_width = layout.cards.first().map_or(1.0, |card| card.w);
        let mut plates = Vec::with_capacity(visible.len());
        let mut fading: Vec<(Rect, f32, Arc<RenderImage>, f32, f32)> = Vec::new();
        let mut hero = None;
        for (_, id, rect) in &visible {
            let Some(tab) = self.tab(*id) else { continue };
            let is_target = target == Some(*id);
            let near = if is_target { camera.map_or(0.0, |camera| camera.near) } else { 0.0 };
            let photo = view.photo.as_ref().filter(|(tab, _)| tab == id).map(|(_, image)| image.clone());
            let texture = view.textures.get(id);
            let mut images = Vec::new();
            if let Some(photo) = photo.filter(|_| near > 0.0 || texture.is_none()) {
                images.push((photo, 1.0));
            }
            if let Some(texture) = texture {
                let born = if motion::reduced() { 1.0 } else { (texture.born.elapsed().as_secs_f32() / BIRTH.as_secs_f32()).min(1.0) };
                // Sous la photographie entière, dès que la carte est grande.
                let over = if images.is_empty() { born } else { (1.0 - near / 0.35).clamp(0.0, 1.0) };
                // Un onglet en veille est un peu éteint, comme dans la barre.
                let light = if tab.loaded || is_target { 1.0 } else { 0.62 };
                images.push((texture.image.clone(), over * light));
            }
            let radius = match camera {
                Some(camera) if is_target => RADIUS * camera.scale.clamp(1.0, 1.6) * (1.0 - camera.near.powi(2)),
                Some(camera) => RADIUS * camera.scale.clamp(1.0, 1.6),
                None => RADIUS,
            };
            // (une carte qui arrive dans la grille, pendant que les autres glissent)
            let arriving = if settle < 1.0 && !view.before.contains_key(id) { settle } else { 1.0 };
            // Une carte défilée passe sous les outils.
            let clip = if is_target || scroll < 0.5 { 0.0 } else { (start - 6.0) * ramp(grid, 0.6, 1.0) };
            for (image, opacity) in images.iter().filter(|(_, opacity)| *opacity <= 0.99 && *opacity > 0.01) {
                fading.push((*rect, radius, image.clone(), *opacity * arriving, clip));
            }
            let solid = images.iter().any(|(_, opacity)| *opacity > 0.99);
            if arriving < 1.0 {
                for entry in images.iter_mut().filter(|(_, opacity)| *opacity > 0.99) {
                    fading.push((*rect, radius, entry.0.clone(), arriving, clip));
                    entry.1 = 0.0;
                }
            }
            let ring = (view.selected == Some(*id) && labels > 0.01).then(|| Hsla::from(rgb(accent)).opacity(0.9 * labels * arriving));
            let plate = Plate {
                rect: *rect,
                radius,
                alpha: arriving,
                images,
                mark: (!solid && texture.is_none()).then(|| {
                    let side = mark_side(rest_width) * rect.w / rest_width;
                    let letter = store::display_host(&tab.home).chars().next().unwrap_or('•').to_uppercase().to_string();
                    (tab.icon.clone(), letter.into(), side)
                }),
                ring,
                top: clip,
            };
            if is_target {
                hero = Some(plate);
            } else {
                plates.push(plate);
            }
        }
        // La carte visée passe devant les autres ; à la fin, elle est seule.
        let solid_page = phase == Phase::Reveal && target.is_some();
        if solid_page {
            plates.clear();
        }
        plates.extend(hero);
        let glass = self.glass.clone();
        let painted = canvas(
            |_, _, _| {},
            move |_bounds, _, window: &mut Window, cx: &mut App| {
                if !solid_page {
                    glass.borrow_mut().paint_backdrop(None, px(0.), window);
                }
                for plate in &plates {
                    paint_plate(plate, stroke, base, window, cx);
                }
            },
        )
        .absolute()
        .size_full();

        let mut layer = div()
            .id("overview")
            .absolute()
            .left(px(left))
            .top(px(top))
            .w(px(window_area.w))
            .h(px(window_area.h))
            .overflow_hidden()
            .occlude()
            .opacity(alpha)
            .capture_action(cx.listener(|this, _: &Left, _, cx| {
                cx.stop_propagation();
                this.overview_step("left", cx)
            }))
            .capture_action(cx.listener(|this, _: &Right, _, cx| {
                cx.stop_propagation();
                this.overview_step("right", cx)
            }))
            .capture_action(cx.listener(|this, _: &Delete, window, cx| {
                cx.stop_propagation();
                if let Some(id) = this.overview.as_ref().and_then(|view| view.selected) {
                    this.overview_close_tab(id, window, cx);
                }
            }))
            .on_scroll_wheel(cx.listener(|this, event: &ScrollWheelEvent, _, cx| match event.delta {
                ScrollDelta::Lines(lines) => this.overview_scroll(-lines.y * 42.0, true, cx),
                ScrollDelta::Pixels(pixels) => this.overview_scroll(-f32::from(pixels.y), false, cx),
            }))
            // Un clic à côté des cartes : retour à la page.
            .child(div().id("overview-ground").absolute().size_full().on_click(cx.listener(|this, _, _, cx| {
                if this.overview_open() {
                    this.overview_leave(cx);
                }
            })))
            .child(painted);
        for (rect, radius, image, opacity, clip) in fading {
            layer = layer.child(fading_image(rect, radius, image, opacity, clip));
        }
        if labels > 0.01 {
            layer = layer.child(self.overview_grid(&groups, &layout, &visible, area, scroll, (left, top), labels * ramp(settle, 0.9, 1.0), cx));
            layer = layer.child(self.overview_tools(area, (left, top), labels, order.is_empty(), cx));
        }
        Some(layer.into_any_element())
    }

    /// Les noms, les boutons et les zones sensibles, à leur place définitive.
    #[allow(clippy::too_many_arguments)]
    fn overview_grid(
        &self,
        groups: &[Group],
        layout: &Layout,
        visible: &[(usize, TabId, Rect)],
        area: Rect,
        scroll: f32,
        (left, top): (f32, f32),
        alpha: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(view) = self.overview.as_ref() else { return div().into_any_element() };
        let live = view.phase == Phase::Open;
        // Le repère : le coin de la zone qui défile, sous les outils.
        let clip = Rect { x: left, y: area.y - 6.0, w: area.x + area.w - left, h: area.h + 6.0 };
        let to = |rect: Rect| rect.shifted(area.x - clip.x, area.y - clip.y - scroll);
        let mut grid = div()
            .absolute()
            .left(px(clip.x - left))
            .top(px(clip.y - top))
            .w(px(clip.w))
            .h(px(clip.h))
            .overflow_hidden()
            .opacity(alpha);
        for (index, group) in groups.iter().enumerate() {
            let rect = to(layout.groups[index]);
            if !rect.meets(Rect { x: 0.0, y: 0.0, w: clip.w, h: clip.h }) {
                continue;
            }
            let zone = rect.grown(8.0);
            let kind = group.kind.clone();
            let glyph_color = group.color.map_or(rgb(th().dim), rgb);
            let count = group.tabs.len();
            grid = grid.child(
                div()
                    .id(("overview-group", index))
                    .absolute()
                    .left(px(zone.x))
                    .top(px(zone.y + 4.0))
                    .w(px(zone.w))
                    .h(px(zone.h - 4.0))
                    .rounded(px(14.))
                    .drag_over::<DraggedTab>(|style, _, _, _| style.bg(rgba(0xffffff14)))
                    .on_drop(cx.listener(move |this, dragged: &DraggedTab, _, cx| this.overview_drop_in(dragged.id, &kind, cx)))
                    .child(
                        div()
                            .absolute()
                            .left(px(10.))
                            .top_0()
                            .right(px(8.))
                            .h(px(HEAD - 6.0))
                            .flex()
                            .items_center()
                            .gap(px(7.))
                            .text_size(px(12.))
                            .text_color(rgb(th().dim))
                            .child(div().flex_none().font_family(ICONS).text_size(px(11.)).text_color(glyph_color).child(group.glyph.clone()))
                            .child(div().min_w_0().overflow_hidden().child(one_line(group.name.clone())))
                            .when(count > 0, |row| row.child(div().flex_none().text_size(px(11.)).text_color(rgba(th().note)).child(count.to_string()))),
                    )
                    .when(count == 0, |zone| {
                        zone.child(
                            div()
                                .absolute()
                                .left(px(8.))
                                .right(px(8.))
                                .top(px(HEAD + 4.0))
                                .bottom(px(LABEL + 8.0))
                                .rounded(px(RADIUS))
                                .border_1()
                                .border_color(rgba(th().stroke))
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_size(px(12.))
                                .text_color(rgba(th().note))
                                .child(t("Dossier vide", "Empty folder")),
                        )
                    }),
            );
        }
        for (index, id, _) in visible {
            let Some(tab) = self.tab(*id) else { continue };
            let id = *id;
            let rect = to(layout.cards[*index]);
            let (chosen, current) = (view.selected == Some(id), self.active == Some(id));
            let bare = !view.textures.contains_key(&id) && view.photo.as_ref().is_none_or(|(tab, _)| *tab != id);
            let closable = tab.kind == Kind::Normal || tab.loaded;
            let host = store::display_host(&tab.url).to_string();
            let name = SharedString::from(tab.label().to_string());
            grid = grid.child(
                div()
                    .id(("overview-card", id as usize))
                    .absolute()
                    .left(px(rect.x))
                    .top(px(rect.y))
                    .w(px(rect.w))
                    .h(px(rect.h + LABEL))
                    .when(live, |card| {
                        card.cursor_pointer()
                            .on_hover(cx.listener(move |this, inside: &bool, _, cx| {
                                if let Some(view) = this.overview.as_mut() {
                                    if *inside {
                                        view.hovered = Some(id);
                                    } else if view.hovered == Some(id) {
                                        view.hovered = None;
                                    }
                                    cx.notify();
                                }
                            }))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                this.overview_go(id, window, cx)
                            }))
                            .on_drag(DraggedTab { id, title: name.clone(), icon: tab.icon.clone() }, |dragged, _, _, cx| cx.new(|_| dragged.clone()))
                            .on_drop(cx.listener(move |this, dragged: &DraggedTab, _, cx| {
                                cx.stop_propagation();
                                this.overview_move(dragged.id, DropTarget::OnTab(id));
                                cx.notify();
                            }))
                    })
                    // Le dessus de l'image : un voile au survol, ou sous un glisser.
                    .child(
                        div()
                            .id(("overview-veil", id as usize))
                            .absolute()
                            .left_0()
                            .top_0()
                            .w_full()
                            .h(px(rect.h))
                            .rounded(px(RADIUS))
                            .when(view.hovered == Some(id) && !chosen, |veil| veil.bg(rgba(0xffffff0f)).border_1().border_color(rgba(0xffffff4d)))
                            .drag_over::<DraggedTab>(move |style, dragged, _, _| if dragged.id == id { style } else { style.bg(rgba(0xffffff2e)) })
                            // Sans miniature : l'icône (peinte dessous) et le site.
                            .when(bare, |card| {
                                let side = mark_side(rect.w);
                                let middle = rect.h * 0.45;
                                card.child(
                                    div()
                                        .absolute()
                                        .left(px(10.))
                                        .right(px(10.))
                                        .top(px(middle + side / 2.0 + 9.0))
                                        .flex()
                                        .justify_center()
                                        .text_size(px(11.5))
                                        .text_color(rgb(th().dim))
                                        .child(div().min_w_0().overflow_hidden().child(one_line(host))),
                                )
                            })
                            .when(closable && live && (view.hovered == Some(id) || chosen), |card| {
                                card.child(
                                    div()
                                        .id(("overview-close", id as usize))
                                        .absolute()
                                        .top(px(7.))
                                        .right(px(7.))
                                        .size(px(24.))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .rounded_full()
                                        .bg(rgba(0x000000a6))
                                        .hover(|style| style.bg(rgba(0x000000e0)))
                                        .font_family(ICONS)
                                        .text_size(px(9.))
                                        .text_color(rgb(0xffffff))
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            cx.stop_propagation();
                                            this.overview_close_tab(id, window, cx);
                                        }))
                                        .child("\u{E8BB}"),
                                )
                            }),
                    )
                    .child(
                        div()
                            .absolute()
                            .left(px(2.))
                            .right(px(2.))
                            .top(px(rect.h + 7.0))
                            .h(px(20.))
                            .flex()
                            .items_center()
                            .gap(px(7.))
                            .text_size(px(12.))
                            .text_color(if current || chosen { rgb(th().text) } else { rgb(th().dim) })
                            .when(current, |row| row.font_weight(gpui::FontWeight::MEDIUM))
                            .child(div().flex_none().when(!tab.loaded, |icon| icon.opacity(0.6)).child(Self::favicon(tab, 14.)))
                            .child(div().flex_1().min_w_0().overflow_hidden().child(one_line(name))),
                    ),
            );
        }
        // Où l'on en est, quand tout ne tient pas.
        if view.reach > 0.0 {
            let long = (clip.h * clip.h / (clip.h + view.reach)).max(36.0);
            let at = (clip.h - long - 8.0) * (scroll / view.reach);
            grid = grid.child(div().absolute().right(px(5.)).top(px(at + 4.0)).w(px(4.)).h(px(long)).rounded(px(2.)).bg(rgba(0xffffff26)));
        }
        grid.into_any_element()
    }

    /// Les espaces à gauche, le filtre à droite, et ce qu'il y a à dire quand
    /// la grille est vide.
    fn overview_tools(&self, area: Rect, (left, top): (f32, f32), alpha: f32, empty: bool, cx: &mut Context<Self>) -> AnyElement {
        let Some(view) = self.overview.as_ref() else { return div().into_any_element() };
        let here = self.overview_space_index();
        // (la marge laisse sa place à la lueur du choix en cours)
        let mut spaces = div().flex().flex_1().min_w_0().overflow_hidden().items_center().gap(px(4.)).when(th().night.is_some(), |row| row.p(px(16.)).mx(px(-16.)));
        for (index, space) in self.spaces.iter().enumerate() {
            let current = index == here;
            let ink = match space_color(&space.color) {
                Some(color) => rgba(color << 8 | if current { 0xff } else { 0xa6 }),
                None => rgb(if current { th().text } else { th().dim }),
            };
            let name = SharedString::from(space.name.clone());
            spaces = spaces.child(
                div()
                    .id(("overview-space", index))
                    .flex()
                    .when(!current, |pill| pill.flex_none())
                    .when(current, |pill| pill.min_w_0())
                    .items_center()
                    .gap(px(8.))
                    .h(px(30.))
                    .px(px(if current { 12. } else { 9. }))
                    .rounded(px(15.))
                    .when(current && self.spaces.len() > 1, |pill| super::look::chosen(pill, 0xffffff1a))
                    .when(!current, |pill| {
                        let tip = name.clone();
                        pill.cursor_pointer()
                            .hover(|style| style.bg(rgba(th().hover)))
                            .tooltip(move |_, cx| cx.new(|_| Tip(tip.clone())).into())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.overview_space(index, cx)
                            }))
                            .drag_over::<DraggedTab>(|style, _, _, _| style.bg(rgba(0xffffff2e)))
                            .on_drop(cx.listener(move |this, dragged: &DraggedTab, window, cx| {
                                this.overview_drop_space(dragged.id, index, window, cx)
                            }))
                    })
                    .child(div().flex_none().font_family(super::spaces::icon_font(self.space_icon(index))).text_size(px(14.)).text_color(ink).child(self.space_icon(index).to_string()))
                    .when(current, |pill| {
                        pill.child(
                            div()
                                .min_w_0()
                                .overflow_hidden()
                                .text_size(px(13.))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .child(one_line(name.clone())),
                        )
                    }),
            );
        }
        let message = empty.then(|| {
            if view.query.trim().is_empty() {
                t("Aucun onglet dans cet espace", "No tabs in this space")
            } else {
                t("Aucun onglet ne correspond", "No matching tab")
            }
        });
        div()
            .absolute()
            .left(px(area.x - left))
            .top(px(area.y - TOOLS - top))
            .w(px(area.w))
            .opacity(alpha)
            .child(
                div()
                    .h(px(TOOLS))
                    .px(px(MARGIN - 8.0))
                    .flex()
                    .items_center()
                    .gap(px(16.))
                    .map(|row| match self.past_days(cx) {
                        Some(days) => row.child(days),
                        None => row.child(spaces),
                    })
                    .children(self.past_button(cx))
                    .child(self.field("overview-filter", &view.field, 230., cx)),
            )
            .when_some(message, |tools, message| {
                tools.child(
                    div()
                        .h(px((area.h - TOOLS).max(40.0)))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(14.))
                        .text_color(rgb(th().dim))
                        .child(message),
                )
            })
            .into_any_element()
    }

    // ---------- essais ----------

    /// `VELA_DEV_ACTIONS` : `overview`, `overview-type:texte`, `overview-key:down`,
    /// `overview-space:1`, `overview-open:ID`, `overview-close:ID`,
    /// `overview-move:ID>dossier` (ou `>pinned`, `>tabs`, `>space 1`),
    /// `overview-row:ID` (la souris s'attarde sur une ligne de la barre),
    /// `overview-forget` (l'effacement des miniatures).
    pub(super) fn overview_dev(&mut self, name: &str, argument: &str, window: &mut Window, cx: &mut Context<Self>) {
        let id: TabId = argument.parse().unwrap_or(0);
        match name {
            "overview" => self.run(Command::Overview, window, cx),
            "overview-type" => {
                if let Some(field) = self.overview.as_ref().map(|view| view.field.clone()) {
                    field.update(cx, |field, cx| field.set_text(argument, false, cx));
                    self.overview_filter(argument.to_string(), cx);
                }
            }
            "overview-key" => {
                let keystroke = gpui::Keystroke { key: argument.to_string(), ..Default::default() };
                self.overview_key(&KeyDownEvent { keystroke, is_held: false }, window, cx);
            }
            "overview-space" => self.overview_space(id as usize, cx),
            "overview-open" => self.overview_go(id, window, cx),
            "overview-close" => self.overview_close_tab(id, window, cx),
            "overview-row" => self.row_hovered(id, true, window, cx),
            "overview-forget" => self.thumbs_forget(None),
            "overview-scroll" => self.overview_scroll(argument.parse().unwrap_or(0.0), true, cx),
            "overview-move" => {
                let (tab, to) = argument.split_once('>').unwrap_or((argument, ""));
                let tab: TabId = tab.parse().unwrap_or(0);
                match to.split_once(' ') {
                    Some(("space", index)) => self.overview_drop_space(tab, index.parse().unwrap_or(0), window, cx),
                    _ => {
                        let kind = match to {
                            "pinned" => GroupKind::Pinned,
                            "tabs" => GroupKind::Tabs,
                            folder => GroupKind::Folder(folder.to_string()),
                        };
                        self.overview_drop_in(tab, &kind, cx);
                    }
                }
            }
            name if name.starts_with("overview-past") => self.past_dev(name, id as usize, cx),
            _ => {}
        }
        mark(&format!(
            "vue d'ensemble : {name} {argument} ({} miniatures, {} textures)",
            self.thumbs.count(),
            self.overview.as_ref().map_or(0, |view| view.textures.len())
        ));
        cx.notify();
    }
}

/// Le côté de l'icône sur une carte sans miniature.
fn mark_side(width: f32) -> f32 {
    (width * 0.12).clamp(22.0, 56.0)
}

fn card_aspect(page: Bounds<Pixels>) -> f32 {
    (f32::from(page.size.width) / f32::from(page.size.height).max(1.0)).clamp(1.0, 2.2)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn inside(layout: &Layout, width: f32) {
        for card in &layout.cards {
            assert!(card.x >= MARGIN - 1.0 && card.x + card.w <= width - MARGIN + 1.0, "{card:?}");
        }
        for (index, a) in layout.cards.iter().enumerate() {
            for b in &layout.cards[index + 1..] {
                assert!(!a.meets(*b), "{a:?} {b:?}");
            }
        }
    }

    #[test]
    fn every_count_fits_the_width_without_overlap() {
        for width in [640.0, 900.0, 1352.0, 1920.0, 3440.0] {
            for groups in [vec![1], vec![2], vec![12], vec![100], vec![3, 0, 1, 7, 2, 90], vec![1, 1, 1, 1, 1]] {
                let layout = arrange(&groups, width, 800.0, 1.6);
                assert_eq!(layout.cards.len(), groups.iter().sum::<usize>());
                assert_eq!(layout.groups.len(), groups.len());
                inside(&layout, width);
            }
        }
    }

    #[test]
    fn a_dozen_tabs_fit_and_a_hundred_scroll() {
        assert!(arrange(&[12], 1600.0, 800.0, 1.7).height <= 800.0);
        let many = arrange(&[100], 1600.0, 800.0, 1.7);
        assert!(many.height > 800.0);
        assert!(many.cards[0].w >= LEAST);
        // Le premier rang commence en haut : rien n'est hors d'atteinte.
        assert!(many.cards[0].y >= 0.0 && many.cards[0].y < 60.0);
    }

    #[test]
    fn small_groups_share_a_row() {
        let layout = arrange(&[2, 1, 2, 3, 2], 1352.0, 850.0, 1.45);
        assert_eq!(layout.groups[0].y, layout.groups[1].y);
        assert_eq!(layout.groups[0].y, layout.groups[2].y);
        assert!(!layout.groups[0].meets(layout.groups[1]));
        assert!(layout.groups[3].y > layout.groups[0].y);
        // Peu d'onglets : de grandes cartes valent mieux qu'une seule rangée.
        let few = arrange(&[2, 2], 1600.0, 800.0, 1.6);
        assert!(few.cards[0].w > layout.cards[0].w);
    }

    #[test]
    fn a_narrow_window_keeps_three_columns() {
        let layout = arrange(&[100], 640.0, 500.0, 1.08);
        assert_eq!(layout.cards[2].y, layout.cards[0].y);
        assert!(layout.cards[3].y > layout.cards[0].y);
    }

    #[test]
    fn the_camera_goes_from_the_page_to_the_grid() {
        let page = Rect { x: 248.0, y: 0.0, w: 1352.0, h: 900.0 };
        let card = Rect { x: 400.0, y: 300.0, w: 338.0, h: 225.0 };
        let near = Camera::new(card, page, 0.0).hero();
        for (a, b) in [(near.x, page.x), (near.y, page.y), (near.w, page.w), (near.h, page.h)] {
            assert!((a - b).abs() < 0.01, "{near:?}");
        }
        let far = Camera::new(card, page, 1.0);
        for rect in [far.hero(), far.see(card)] {
            assert!((rect.x - card.x).abs() < 0.01 && (rect.w - card.w).abs() < 0.01);
        }
        // Les voisines gardent leur écart, à l'échelle : elles ne se chevauchent jamais.
        let next = card.shifted(card.w + GAP, 0.0);
        for step in 0..=10 {
            let camera = Camera::new(card, page, step as f32 / 10.0);
            assert!(camera.see(next).x >= camera.hero().x + camera.hero().w);
        }
    }

    #[test]
    fn arrows_follow_the_grid() {
        let layout = arrange(&[3, 7], 1000.0, 400.0, 1.6);
        let cards = &layout.cards;
        assert_eq!(neighbour(cards, 0, "left"), 0);
        assert_eq!(neighbour(cards, 9, "right"), 9);
        let below = neighbour(cards, 0, "down");
        assert!(cards[below].y > cards[0].y && (cards[below].x - cards[0].x).abs() < 1.0);
        assert_eq!(neighbour(cards, below, "up"), 0);
        assert_eq!(neighbour(cards, 0, "up"), 0);
        assert_eq!(neighbour(&[], 0, "down"), 0);
    }

    #[test]
    fn the_filter_ignores_case_accents_and_hebrew_points() {
        assert!(matches("epingle", &["Les Épinglés"]));
        assert!(matches("YOU vid", &["Une vidéo", "youtube.com"]));
        assert!(!matches("you mail", &["Une vidéo", "youtube.com"]));
        assert!(matches("שלום", &["שָׁלוֹם עולם"]));
        assert!(matches("  ", &["x"]));
    }
}
