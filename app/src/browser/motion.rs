//! Le mouvement de l'interface : les courbes, les durées, et l'état des
//! animations de la barre latérale et des panneaux.
//!
//! Rien ici ne retient une action : l'état change tout de suite, et le dessin
//! le rattrape. À chaque image, `sync` compare ce qu'on montre à ce qu'on
//! montrait (les lignes d'onglets, l'onglet actif, l'espace, les panneaux
//! ouverts) et lance les animations qui manquent. Quand elles sont toutes
//! finies, `running` rend faux et plus aucune image n'est demandée.

use std::{
    cell::Cell,
    collections::HashMap,
    rc::Rc,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use gpui::{
    canvas, div, img, point, prelude::*, px, rgb, rgba, size, App, Bounds, ContentMask, Context, Corners,
    Pixels, RenderImage, SharedString, Window,
};
use vela_shell::glass;
use windows::Win32::UI::WindowsAndMessaging::{
    SystemParametersInfoW, SPI_GETCLIENTAREAANIMATION, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
};

use super::{bezier, th, Anim, Browser, Kind, Tab, ROW_HEIGHT};

type Spec = (f32, [f32; 4]);

// Des sorties douces, sans rebond : la valeur part vite et se pose.
pub(super) const OUT_QUART: [f32; 4] = [0.25, 1.0, 0.5, 1.0];
pub(super) const OUT_QUINT: [f32; 4] = [0.22, 1.0, 0.36, 1.0];
pub(super) const OUT_EXPO: [f32; 4] = [0.16, 1.0, 0.3, 1.0];

const ROW_IN: Spec = (0.20, OUT_QUINT);
const ROW_OUT: Spec = (0.16, OUT_QUART);
const REORDER: Spec = (0.22, OUT_QUINT);
const GLIDE: Spec = (0.22, OUT_QUINT);
const FADE: Spec = (0.16, OUT_QUART);
const SPACE: Spec = (0.26, OUT_QUINT);
const BAR_IN: Spec = (0.20, OUT_QUINT);
const BAR_SIZE: Spec = (0.14, OUT_QUART);
const PANEL_IN: Spec = (0.22, OUT_QUINT);
const WHATS_IN: Spec = (0.22, OUT_QUINT);
const MENU_IN: Spec = (0.12, OUT_QUART);
const ICON_IN: Spec = (0.20, OUT_QUART);

/// L'écart entre deux lignes d'onglets.
const ROW_GAP: f32 = 2.0;
/// De combien glissent les listes quand on change d'espace.
const SPACE_SHIFT: f32 = 28.0;
/// Au-delà, on ne joue rien : une session qu'on restaure, un import.
const MANY: usize = 8;
// Les résultats de la barre de commande, l'un après l'autre.
const STAGGER: f32 = 0.022;
const STAGGER_ROW: f32 = 0.16;
const STAGGER_ROWS: usize = 8;
// Le message du bas : il monte, reste, puis s'efface.
pub(super) const TOAST_LIFE: f32 = 1.6;
const TOAST_IN: f32 = 0.18;
const TOAST_OUT: f32 = 0.22;

/// Vrai si Windows demande de ne pas animer (Paramètres, Accessibilité,
/// Effets visuels, « Effets d'animation »). Relu toutes les deux secondes.
pub(super) fn reduced() -> bool {
    static LAST: Mutex<Option<(Instant, bool)>> = Mutex::new(None);
    let mut last = LAST.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some((when, value)) = *last {
        if when.elapsed() < Duration::from_secs(2) {
            return value;
        }
    }
    let mut enabled = windows::core::BOOL(1);
    let asked = unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some(&mut enabled as *mut _ as *mut core::ffi::c_void),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    // (`VELA_MOTION_OFF` : le même réglage, pour les essais)
    let value = (asked.is_ok() && !enabled.as_bool()) || crate::dev::var("VELA_MOTION_OFF").is_some();
    *last = Some((Instant::now(), value));
    value
}

/// Le ralenti des essais : `VELA_MOTION_SLOW=8` étire toutes les durées, pour
/// photographier un mouvement image par image.
fn slow() -> f32 {
    static SLOW: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    *SLOW.get_or_init(|| {
        crate::dev::var("VELA_MOTION_SLOW")
            .and_then(|text| text.parse::<f32>().ok())
            .filter(|factor| *factor > 0.0)
            .unwrap_or(1.0)
    })
}

/// La durée et la courbe à jouer vraiment : rien si Windows ne veut pas
/// d'animation.
pub(super) fn spec((duration, curve): Spec) -> Spec {
    if reduced() {
        (0.0, curve)
    } else {
        (duration * slow(), curve)
    }
}

fn run(from: f32, to: f32, wanted: Spec) -> Anim {
    let (duration, curve) = spec(wanted);
    Anim {
        from,
        to,
        start: Instant::now(),
        duration,
        curve,
    }
}

/// Où se trouve le fond de l'onglet actif : sa ligne le note à chaque image.
#[derive(Clone, Copy)]
pub(super) struct Spot {
    pub id: u64,
    /// Sans le glissement de la barre latérale.
    pub bounds: Bounds<Pixels>,
    /// Ce que la liste laisse voir.
    pub mask: Bounds<Pixels>,
}

/// Le fond de l'onglet actif en route vers une autre ligne.
pub(super) struct Glide {
    from: Bounds<Pixels>,
    mask: Bounds<Pixels>,
    anim: Anim,
}

/// Une ligne d'onglet qu'on vient de retirer : elle se referme sur place.
pub(super) struct Ghost {
    pub id: u64,
    pub title: SharedString,
    pub icon: Option<Arc<RenderImage>>,
    /// La ligne encore là qui la précédait.
    after: Option<u64>,
    anim: Anim,
}

impl Ghost {
    pub fn value(&self) -> f32 {
        self.anim.value()
    }
}

/// Ce qu'on montre à cette image, pour le comparer à la précédente.
pub(super) struct Shown {
    pub space: String,
    /// Le rang de l'espace : il donne le sens du glissement.
    pub space_rank: usize,
    pub active: Option<u64>,
    /// Les lignes épinglées, puis les lignes ordinaires.
    pub lists: [Vec<u64>; 2],
    /// La barre de commande : le nombre de résultats et la hauteur voulue.
    pub bar: Option<(usize, f32)>,
    pub panel: bool,
    /// La fenêtre des nouveautés.
    pub whats: bool,
    pub menu: Option<u64>,
    pub picker: bool,
}

pub(super) struct Motion {
    seen: Option<Shown>,
    enter: HashMap<u64, Anim>,
    shift: HashMap<u64, Anim>,
    ghosts: [Vec<Ghost>; 2],
    /// Le visage des onglets fermés, noté juste avant qu'ils disparaissent.
    faces: HashMap<u64, (SharedString, Option<Arc<RenderImage>>)>,
    icons: HashMap<u64, Anim>,
    pub spot: Rc<Cell<Option<Spot>>>,
    glide: Option<Glide>,
    highlight: Anim,
    space: Anim,
    bar: Anim,
    bar_height: Anim,
    bar_since: Instant,
    panel: Anim,
    whats: Anim,
    menu: Anim,
    picker: Anim,
}

impl Motion {
    pub fn new() -> Self {
        Self {
            seen: None,
            enter: HashMap::new(),
            shift: HashMap::new(),
            ghosts: [Vec::new(), Vec::new()],
            faces: HashMap::new(),
            icons: HashMap::new(),
            spot: Rc::new(Cell::new(None)),
            glide: None,
            highlight: Anim::at(1.0),
            space: Anim::at(0.0),
            bar: Anim::at(1.0),
            bar_height: Anim::at(0.0),
            bar_since: Instant::now(),
            panel: Anim::at(1.0),
            whats: Anim::at(1.0),
            menu: Anim::at(1.0),
            picker: Anim::at(1.0),
        }
    }

    /// À appeler avant de retirer un onglet : sa ligne garde son titre et
    /// son icône le temps de se refermer.
    pub fn remember(&mut self, id: u64, title: &str, icon: Option<Arc<RenderImage>>) {
        self.faces.insert(id, (SharedString::from(title.to_string()), icon));
    }

    /// Une icône de site vient d'arriver : elle apparaît en fondu.
    pub fn icon_arrived(&mut self, id: u64) {
        self.icons.insert(id, run(0.0, 1.0, ICON_IN));
    }

    /// Compare ce qu'on montre à l'image précédente et lance ce qu'il faut.
    /// `face` rend le titre et l'icône d'un onglet encore ouvert.
    pub fn sync(
        &mut self,
        shown: Shown,
        face: impl Fn(u64) -> Option<(SharedString, Option<Arc<RenderImage>>)>,
    ) {
        self.enter.retain(|_, anim| !anim.done());
        self.shift.retain(|_, anim| !anim.done());
        self.icons.retain(|_, anim| !anim.done());
        for ghosts in &mut self.ghosts {
            ghosts.retain(|ghost| !ghost.anim.done());
        }
        if self.glide.as_ref().is_some_and(|glide| glide.anim.done()) {
            self.glide = None;
        }

        let Some(seen) = self.seen.take() else {
            self.bar_height = Anim::at(shown.bar.map(|(_, height)| height).unwrap_or(0.0));
            self.seen = Some(shown);
            return;
        };

        if seen.space != shown.space {
            // Un autre espace : les listes entières glissent, rien ligne à ligne.
            self.enter.clear();
            self.shift.clear();
            self.ghosts = [Vec::new(), Vec::new()];
            self.glide = None;
            let side = if shown.space_rank < seen.space_rank { -1.0 } else { 1.0 };
            self.space = run(side * SPACE_SHIFT, 0.0, SPACE);
            self.highlight = Anim::at(1.0);
        } else {
            // Les départs d'abord : une ligne qui change de liste (épinglée,
            // désépinglée) se referme dans l'une et s'ouvre dans l'autre.
            for section in 0..2 {
                self.sync_left(section, &seen.lists[section], &shown.lists[section], &face);
            }
            for section in 0..2 {
                self.sync_list(section, &seen.lists[section], &shown.lists[section]);
            }
            if seen.active != shown.active {
                self.sync_active(seen.active, shown.active, &shown.lists);
            }
        }
        self.faces.clear();

        match (seen.bar, shown.bar) {
            (None, Some((_, height))) => {
                self.bar = run(0.0, 1.0, BAR_IN);
                self.bar_height = Anim::at(height);
                self.bar_since = Instant::now();
            }
            (Some((rows, _)), Some((now, height))) => {
                self.bar_height.go(height, spec(BAR_SIZE));
                if rows == 0 && now > 0 {
                    self.bar_since = Instant::now();
                }
            }
            _ => {}
        }
        if shown.panel && !seen.panel {
            self.panel = run(0.0, 1.0, PANEL_IN);
        }
        if shown.whats && !seen.whats {
            self.whats = run(0.0, 1.0, WHATS_IN);
        }
        if shown.menu.is_some() && seen.menu != shown.menu {
            self.menu = run(0.0, 1.0, MENU_IN);
        }
        if shown.picker && !seen.picker {
            self.picker = run(0.0, 1.0, FADE);
        }
        self.seen = Some(shown);
    }

    /// Les lignes parties d'une liste : chacune laisse une ligne qui se referme.
    fn sync_left(
        &mut self,
        section: usize,
        old: &[u64],
        new: &[u64],
        face: &impl Fn(u64) -> Option<(SharedString, Option<Arc<RenderImage>>)>,
    ) {
        let left: Vec<u64> = old.iter().copied().filter(|id| !new.contains(id)).collect();
        if left.len() > MANY {
            return;
        }
        for id in &left {
            let Some((title, icon)) = self.faces.get(id).cloned().or_else(|| face(*id)) else {
                continue;
            };
            let rank = old.iter().position(|other| other == id).unwrap_or(0);
            let after = old[..rank].iter().rev().copied().find(|other| new.contains(other));
            let from = self.enter.remove(id).map(|anim| anim.value()).unwrap_or(1.0);
            self.shift.remove(id);
            self.ghosts[section].push(Ghost {
                id: *id,
                title,
                icon,
                after,
                anim: run(from, 0.0, ROW_OUT),
            });
        }
    }

    /// Les lignes arrivées dans une liste, et celles qui y ont changé de rang.
    fn sync_list(&mut self, section: usize, old: &[u64], new: &[u64]) {
        if old == new {
            return;
        }
        let entered: Vec<u64> = new.iter().copied().filter(|id| !old.contains(id)).collect();
        if entered.len() > MANY {
            return;
        }
        for id in &entered {
            // (une ligne qui revient avant d'avoir fini de se refermer
            // repart de là où elle en était)
            let from = match self.ghosts[section].iter().position(|ghost| ghost.id == *id) {
                Some(index) => self.ghosts[section].remove(index).value(),
                None => 0.0,
            };
            self.enter.insert(*id, run(from, 1.0, ROW_IN));
        }
        // Les lignes restées qui ont changé de rang entre elles : chacune
        // repart de son ancienne place.
        let kept_old: Vec<u64> = old.iter().copied().filter(|id| new.contains(id)).collect();
        let kept_new: Vec<u64> = new.iter().copied().filter(|id| old.contains(id)).collect();
        for (rank, id) in kept_new.iter().enumerate() {
            let before = kept_old.iter().position(|other| other == id).unwrap_or(rank);
            if before != rank {
                let offset = (before as f32 - rank as f32) * (ROW_HEIGHT + ROW_GAP);
                let current = self.shift.get(id).map(|anim| anim.value()).unwrap_or(0.0);
                self.shift.insert(*id, run(current + offset, 0.0, REORDER));
            }
        }
    }

    fn sync_active(&mut self, old: Option<u64>, new: Option<u64>, lists: &[Vec<u64>; 2]) {
        let spot = self.spot.get();
        let row = |id: u64| lists.iter().any(|list| list.contains(&id));
        let from = match (old, new, spot) {
            (Some(old), Some(new), Some(spot)) if spot.id == old && row(new) => Some(spot),
            _ => None,
        };
        match from {
            Some(spot) => {
                // (un glissement interrompu repart de là où il en était :
                // `spot` est encore la ligne qu'il visait)
                let (start, mask) = match &self.glide {
                    Some(glide) => (
                        lerp(glide.from, spot.bounds, glide.anim.value()),
                        glide.mask.union(&spot.mask),
                    ),
                    None => (spot.bounds, spot.mask),
                };
                self.glide = Some(Glide {
                    from: start,
                    mask,
                    anim: run(0.0, 1.0, GLIDE),
                });
                self.highlight = Anim::at(1.0);
            }
            None => {
                self.glide = None;
                self.highlight = run(0.0, 1.0, FADE);
            }
        }
    }

    /// Vrai tant qu'un mouvement est en cours : il faut une image de plus.
    pub fn running(&self, toast: Option<Instant>) -> bool {
        let bar_open = self.seen.as_ref().is_some_and(|seen| seen.bar.is_some());
        !self.enter.is_empty()
            || !self.shift.is_empty()
            || !self.icons.is_empty()
            || self.ghosts.iter().any(|ghosts| !ghosts.is_empty())
            || self.glide.is_some()
            || !self.highlight.done()
            || !self.space.done()
            || !self.bar.done()
            || !self.bar_height.done()
            || !self.panel.done()
            || !self.whats.done()
            || !self.menu.done()
            || !self.picker.done()
            || (bar_open && self.bar_since.elapsed().as_secs_f32() < self.stagger_end())
            || toast.is_some_and(|since| {
                let elapsed = since.elapsed().as_secs_f32();
                !reduced() && (elapsed < TOAST_IN || elapsed > TOAST_LIFE - TOAST_OUT)
            })
    }

    /// L'ouverture d'une ligne qui arrive, de 0 à 1.
    pub fn entering(&self, id: u64) -> Option<f32> {
        self.enter.get(&id).map(|anim| anim.value())
    }

    /// Le décalage vertical d'une ligne qui change de rang.
    pub fn shifted(&self, id: u64) -> Option<f32> {
        self.shift.get(&id).map(|anim| anim.value())
    }

    /// Les lignes en train de se refermer juste après `after` (ou en tête).
    pub fn ghosts_after(&self, section: usize, after: Option<u64>) -> impl Iterator<Item = &Ghost> {
        self.ghosts[section].iter().filter(move |ghost| ghost.after == after)
    }

    pub fn icon(&self, id: u64) -> f32 {
        self.icons.get(&id).map(|anim| anim.value()).unwrap_or(1.0)
    }

    /// Le décalage horizontal des listes après un changement d'espace, et
    /// leur opacité.
    pub fn space(&self) -> (f32, f32) {
        let offset = self.space.value();
        // (l'opacité arrive avant la fin du glissement : on le voit se poser)
        let arrived = 1.0 - (offset.abs() / SPACE_SHIFT).min(1.0);
        (offset, (arrived * 1.6).min(1.0))
    }

    pub fn gliding(&self) -> bool {
        self.glide.is_some()
    }

    /// L'opacité du fond de l'onglet actif quand il apparaît sans glisser.
    pub fn highlight(&self) -> f32 {
        self.highlight.value()
    }

    /// Le fond en route : d'où il part, où il en est (de 0 à 1) et ce qu'on
    /// a le droit d'en voir.
    pub fn glide(&self) -> Option<(Bounds<Pixels>, f32, Bounds<Pixels>)> {
        let glide = self.glide.as_ref()?;
        Some((glide.from, glide.anim.value(), glide.mask))
    }

    /// La barre de commande qui s'ouvre : son cadre à cette image (elle
    /// grandit un peu en montant) et l'opacité de son contenu.
    pub fn bar_frame(&self, rest: Bounds<Pixels>) -> (Bounds<Pixels>, f32) {
        let progress = self.bar.value();
        let height = px(self.bar_height.value().max(1.0));
        let rest = Bounds::new(rest.origin, size(rest.size.width, height));
        (grow(rest, 0.96, 8.0, progress), progress)
    }

    /// L'arrivée du résultat de rang `index` : opacité et décalage vertical.
    pub fn bar_row(&self, index: usize) -> (f32, f32) {
        let duration = STAGGER_ROW * slow();
        let late = STAGGER * slow() * index.min(STAGGER_ROWS) as f32;
        let elapsed = self.bar_since.elapsed().as_secs_f32();
        if reduced() || elapsed >= late + duration {
            return (1.0, 0.0);
        }
        let progress = bezier(OUT_QUART, ((elapsed - late) / duration).clamp(0.0, 1.0));
        (progress, (1.0 - progress) * 6.0)
    }

    fn stagger_end(&self) -> f32 {
        (STAGGER * STAGGER_ROWS as f32 + STAGGER_ROW) * slow()
    }

    /// Le panneau des réglages qui s'ouvre : il monte de quelques pixels.
    pub fn panel_frame(&self, rest: Bounds<Pixels>) -> Bounds<Pixels> {
        // (sans changer de taille : ses textes se replieraient en route)
        grow(rest, 1.0, 10.0, self.panel.value())
    }

    /// La fenêtre des nouveautés qui s'ouvre : comme les réglages, elle monte
    /// de quelques pixels.
    pub fn whats_frame(&self, rest: Bounds<Pixels>) -> Bounds<Pixels> {
        grow(rest, 1.0, 10.0, self.whats.value())
    }

    /// Le menu d'un onglet : opacité et décalage vertical.
    pub fn menu(&self) -> (f32, f32) {
        let progress = self.menu.value();
        (progress, (1.0 - progress) * -4.0)
    }

    pub fn picker(&self) -> f32 {
        self.picker.value()
    }
}

/// Le message du bas, `elapsed` secondes après son apparition : opacité et
/// décalage vers le bas.
pub(super) fn toast(elapsed: f32) -> (f32, f32) {
    if reduced() {
        return (1.0, 0.0);
    }
    let arrive = bezier(OUT_QUART, (elapsed / TOAST_IN).clamp(0.0, 1.0));
    let leave = ((TOAST_LIFE - elapsed) / TOAST_OUT).clamp(0.0, 1.0);
    (arrive * leave, (1.0 - arrive) * 10.0)
}

fn lerp(from: Bounds<Pixels>, to: Bounds<Pixels>, progress: f32) -> Bounds<Pixels> {
    let mix = |a: Pixels, b: Pixels| a + (b - a) * progress;
    Bounds::new(
        point(mix(from.origin.x, to.origin.x), mix(from.origin.y, to.origin.y)),
        size(mix(from.size.width, to.size.width), mix(from.size.height, to.size.height)),
    )
}

/// Un cadre qui s'ouvre : parti un peu plus petit et `drop` pixels plus bas,
/// il arrive à `rest`. Arrondi au pixel : la découpe de la page le suit.
fn grow(rest: Bounds<Pixels>, scale: f32, drop: f32, progress: f32) -> Bounds<Pixels> {
    if progress >= 1.0 {
        return rest;
    }
    let factor = scale + (1.0 - scale) * progress;
    let width = (f32::from(rest.size.width) * factor).round();
    let height = (f32::from(rest.size.height) * factor).round();
    let left = f32::from(rest.origin.x) + ((f32::from(rest.size.width) - width) / 2.0).round();
    let top = f32::from(rest.origin.y) + ((1.0 - progress) * drop).round();
    Bounds::new(point(px(left), px(top)), size(px(width), px(height)))
}

impl Browser {
    /// À appeler au début de chaque image : note ce qu'on montre, lance les
    /// animations qui manquent, et rend vrai s'il faut une image de plus.
    pub(super) fn sync_motion(&mut self, bar_height: Option<f32>) -> bool {
        let space = self.space_id();
        let folded = self.spaces.get(self.current_space).is_some_and(|item| item.folded);
        let active = self.active;
        let order = super::folders::display_order(&self.tabs, &self.folders);
        let list = |kind: Kind| -> Vec<u64> {
            order
                .iter()
                .map(|index| &self.tabs[*index])
                .filter(|tab| tab.kind == kind && tab.space == space && !self.hidden_by_folder(tab))
                .filter(|tab| kind != Kind::Pinned || !folded || active == Some(tab.id))
                .map(|tab| tab.id)
                .collect()
        };
        let shown = Shown {
            space_rank: self.current_space,
            active,
            lists: [list(Kind::Pinned), list(Kind::Normal)],
            bar: self.bar.as_ref().map(|bar| (bar.rows.len(), bar_height.unwrap_or(0.0))),
            panel: self.panel.is_some(),
            whats: self.whats_new.is_some(),
            menu: self.tab_menu.as_ref().map(|menu| menu.tab),
            picker: self.picker.is_some(),
            space,
        };
        let tabs = &self.tabs;
        self.motion.sync(shown, |id| {
            let tab = tabs.iter().find(|tab| tab.id == id)?;
            Some((SharedString::from(tab.title.clone()), tab.icon.clone()))
        });
        self.motion.running(self.toast.as_ref().map(|(_, since, _)| *since))
    }

    /// Le fond de l'onglet actif. Sa ligne note où il se trouve ; pendant
    /// qu'il glisse d'une ligne à l'autre, c'est `highlight_glide` qui le peint.
    pub(super) fn highlight(&self, id: u64, slide: f32) -> gpui::AnyElement {
        let spot = self.motion.spot.clone();
        let entering = self.motion.entering(id).is_some();
        let record = move |bounds: Bounds<Pixels>, window: &mut Window, _cx: &mut App| {
            let rest = Bounds::new(point(bounds.origin.x - px(slide), bounds.origin.y), bounds.size);
            // (une ligne qui s'ouvre est coupée par son propre cadre : on
            // garde alors ce que la liste laissait voir avant elle)
            let mask = match spot.get() {
                Some(previous) if entering => previous.mask,
                _ => window.content_mask().bounds,
            };
            spot.set(Some(Spot { id, bounds: rest, mask }));
        };
        if self.motion.gliding() {
            return canvas(record, |_, _, _, _| {}).absolute().top_0().left_0().size_full().into_any_element();
        }
        let glassy = self.settings.glass;
        let layer = self.glass.clone();
        div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .rounded(px(ROW_HEIGHT / 2.))
            .bg(rgba(if glassy { 0xffffff1f } else { 0xffffff33 }))
            .opacity(self.motion.highlight())
            .child(
                canvas(record, move |bounds: Bounds<Pixels>, _state, window: &mut Window, _cx: &mut App| {
                    if glassy {
                        layer
                            .borrow_mut()
                            .paint_glass(bounds, px(ROW_HEIGHT / 2.), glass::BUTTON, px(slide), window);
                    }
                })
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            )
            .into_any_element()
    }

    /// Le fond de l'onglet actif pendant qu'il glisse vers sa nouvelle
    /// ligne : peint sous les lignes, à mi-chemin. Le verre est celui de
    /// l'arrivée, seulement déplacé : il n'est calculé qu'une fois.
    pub(super) fn highlight_glide(&self, slide: f32) -> Option<gpui::AnyElement> {
        let (from, progress, mask) = self.motion.glide()?;
        let spot = self.motion.spot.clone();
        let active = self.active;
        let glassy = self.settings.glass;
        let layer = self.glass.clone();
        Some(
            canvas(
                |_bounds, _window, _cx| {},
                move |_bounds, _state, window: &mut Window, _cx: &mut App| {
                    let Some(spot) = spot.get().filter(|spot| Some(spot.id) == active) else {
                        return;
                    };
                    let at = lerp(from, spot.bounds, progress);
                    let rect = Bounds::new(point(at.origin.x + px(slide), at.origin.y), at.size);
                    let offset = point(rect.origin.x - spot.bounds.origin.x, rect.origin.y - spot.bounds.origin.y);
                    let mask = ContentMask { bounds: mask.union(&spot.mask) };
                    window.with_content_mask(Some(mask), |window| {
                        let tint = rgba(if glassy { 0xffffff1f } else { 0xffffff33 });
                        window.paint_quad(gpui::fill(rect, tint).corner_radii(Corners::all(px(ROW_HEIGHT / 2.))));
                        if glassy {
                            layer.borrow_mut().paint_glass_moved(
                                spot.bounds,
                                px(ROW_HEIGHT / 2.),
                                glass::BUTTON,
                                offset,
                                window,
                            );
                        }
                    });
                },
            )
            .absolute()
            .size_0()
            .into_any_element(),
        )
    }

    /// Une ligne d'onglet, avec son mouvement s'il y en a un : elle s'ouvre
    /// en arrivant, elle rejoint sa place quand on la déplace.
    pub(super) fn moving_row(&self, tab: &Tab, slide: f32, cx: &mut Context<Self>) -> gpui::AnyElement {
        let row = self.tab_row(tab, slide, cx);
        if let Some(open) = self.motion.entering(tab.id) {
            return div()
                .h(px(ROW_HEIGHT * open))
                .mt(px(-ROW_GAP * (1.0 - open)))
                .flex_none()
                .overflow_hidden()
                .opacity(open)
                .child(row)
                .into_any_element();
        }
        let row = self.tidy_row(tab.id, row);
        match self.motion.shifted(tab.id) {
            Some(offset) => div().relative().top(px(offset)).flex_none().child(row).into_any_element(),
            None => row.into_any_element(),
        }
    }

    /// Une ligne qui vient d'être retirée : son titre et son icône, sans
    /// plus rien de cliquable, le temps qu'elle se referme.
    pub(super) fn ghost_row(ghost: &Ghost) -> impl IntoElement + use<> {
        let open = ghost.value();
        div()
            .h(px(ROW_HEIGHT * open))
            .mt(px(-ROW_GAP * (1.0 - open)))
            .flex_none()
            .overflow_hidden()
            .opacity(open)
            .child(
                div()
                    .h(px(ROW_HEIGHT))
                    .pl(px(12.))
                    .pr(px(6.))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .text_color(rgb(th().dim))
                    .child(match &ghost.icon {
                        Some(icon) => img(icon.clone()).size(px(16.)).rounded(px(3.)).flex_none().into_any_element(),
                        None => div().size(px(16.)).flex_none().rounded(px(5.)).bg(rgba(0xffffff1f)).into_any_element(),
                    })
                    .child(div().flex_1().min_w_0().overflow_hidden().line_clamp(1).text_ellipsis().child(ghost.title.clone())),
            )
    }
}
