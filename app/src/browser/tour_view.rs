//! Le tour de bienvenue dans la fenêtre : une carte posée sur le navigateur,
//! qui demande un geste à la fois et le reconnaît quand il est fait.
//!
//! La règle de lancement et la liste des étapes sont dans `crate::tour`, les
//! dessins animés dans `tour_art`. Ici : l'état, la carte, le clavier.
//!
//! La carte est peinte par gpui dans un trou découpé dans la page native,
//! comme les autres panneaux, mais avec sa propre découpe (`Cmd::Extra`) :
//! elle reste donc visible sous la barre de commande ou la barre latérale
//! pendant qu'on fait le geste demandé.
//!
//! Rien n'est activé sans un clic : le bloqueur, le navigateur par défaut et
//! le compte sont des boutons de la dernière étape, jamais des réglages faits
//! d'office.

use std::{cell::Cell, rc::Rc, time::Instant};

use gpui::{
    canvas, div, prelude::*, px, rgb, rgba, AnyElement, App, Bounds, Context, Div, FontWeight, Pixels, ScrollHandle, SharedString,
    Size, Window,
};
use vela_shell::frame::Cutout;
use windows::Win32::{Foundation::HWND, UI::Input::KeyboardAndMouse::SetFocus};

use super::{bezier, motion, settings_view::Section, tour_art, Anim, Browser, Kind, ICONS};
use crate::{
    blocker,
    dev::{self, t},
    engine::Cmd,
    import::{self, Source},
    keys::Command,
    settings::{self, th},
    tour::{self, Feature, Link, Saved, Start, Step},
};

/// La carte au centre (bienvenue, import, fin) et dans le coin (les gestes).
const CENTRE_WIDTH: f32 = 440.0;
/// Avec les choix en capsule, un peu plus larges.
const CENTRE_WIDTH_NIGHT: f32 = 490.0;
const ASIDE_WIDTH: f32 = 340.0;
const MARGIN: f32 = 20.0;
const PADDING: f32 = 22.0;
/// Le temps laissé pour lire, une fois le geste fait, avant l'étape suivante.
const LINGER: f32 = 3.4;
/// Combien de temps la proposition de reprendre reste à l'écran.
const OFFER_LIFE: f32 = 20.0;
const RISE: (f32, [f32; 4]) = (0.24, motion::OUT_QUINT);
const FADE: f32 = 0.22;

/// Ce sur quoi on peut cliquer, ou s'arrêter au clavier.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Control {
    Language(bool),
    Theme(usize),
    Sky(usize),
    Import(usize),
    Blocker,
    Default,
    Account,
    Try,
    Back,
    Next,
    Skip,
    Resume,
    Dismiss,
}

impl Control {
    fn code(self) -> usize {
        match self {
            Control::Language(french) => 1 + french as usize,
            Control::Theme(index) => 10 + index,
            Control::Sky(index) => 70 + index,
            Control::Import(index) => 30 + index,
            Control::Blocker => 50,
            Control::Default => 51,
            Control::Account => 52,
            Control::Try => 53,
            Control::Back => 54,
            Control::Next => 55,
            Control::Skip => 56,
            Control::Resume => 57,
            Control::Dismiss => 58,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Look {
    Primary,
    Soft,
    Chosen,
    Quiet,
}

/// Un tour en cours.
struct Run {
    steps: Vec<Step>,
    index: usize,
    /// Depuis quand cette étape est à l'écran : l'horloge de son dessin.
    since: Instant,
    /// L'arrivée de la carte quand elle change de place.
    rise: Anim,
    /// Le geste demandé a été fait, à cet instant.
    done: Option<Instant>,
    focus: Control,
    /// L'anneau du clavier : montré dès la première touche de déplacement.
    ring: bool,
    /// La pépite montrée, dans l'étape des pépites.
    gem: usize,
    sources: Vec<Source>,
    imported: Vec<Source>,
    importing: Option<Source>,
    /// Le nombre d'onglets épinglés à l'arrivée de l'étape.
    pinned: usize,
}

impl Run {
    fn step(&self) -> Step {
        self.steps[self.index]
    }

    /// La carte veut-elle le clavier ? Non quand le geste se fait dans le
    /// navigateur, ni une fois qu'on essaie une fonction.
    fn keyboard(&self) -> bool {
        match self.step() {
            step if step.gesture() => false,
            Step::Tidy | Step::Gems => self.done.is_none(),
            _ => true,
        }
    }
}

/// Ce que la fenêtre garde du tour.
pub(super) struct Host {
    /// Ce que le lancement a décidé, tant que ce n'est pas fait.
    pending: Start,
    run: Option<Run>,
    /// La proposition de reprendre un tour interrompu : l'étape, et depuis quand.
    offer: Option<(String, Instant)>,
    /// La fenêtre des nouveautés propose le tour : il n'a jamais été vu.
    news: bool,
    /// Essais : montrer aussi les étapes dont la fonction n'est pas branchée.
    everything: bool,
    /// Dans une fenêtre basse, la carte défile vers le choix du clavier.
    scroll: ScrollHandle,
    /// La découpe demandée au cadre de la page.
    cut: Rc<Cell<Option<Cutout>>>,
}

impl Host {
    /// À construire avant que la session ne soit réécrite : voir
    /// `tour::at_launch`.
    pub(super) fn new(private: bool) -> Self {
        Self {
            pending: tour::at_launch(private),
            run: None,
            offer: None,
            news: !private && tour::never_seen(),
            everything: dev::var("VELA_TOUR_ALL").is_some(),
            scroll: ScrollHandle::new(),
            cut: Rc::default(),
        }
    }
}

fn ink(alpha: f32) -> gpui::Hsla {
    gpui::Hsla::from(rgb(th().text)).opacity(alpha)
}

impl Browser {
    // ---------- état ----------

    /// La carte attend-elle des frappes ?
    pub(super) fn tour_keys(&self) -> bool {
        self.tour.run.as_ref().is_some_and(Run::keyboard)
    }

    /// Le bouton « Voir le tour » de la fenêtre des nouveautés, tant que le
    /// tour n'a jamais été vu : on ne l'impose pas à qui vient d'une version
    /// précédente.
    pub(super) fn tour_in_news(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.tour.news.then(|| {
            div()
                .id("whats-new-tour")
                .h(px(34.))
                .px(px(14.))
                .flex()
                .flex_none()
                .items_center()
                .rounded(px(17.))
                .text_size(px(13.))
                .text_color(rgb(th().dim))
                .cursor_pointer()
                .map(|button| super::look::quiet(button, 0xffffff0a, 0xffffff17))
                .on_click(cx.listener(|this, _, window, cx| {
                    this.close_whats_new(cx);
                    this.tour_start(None, window, cx);
                }))
                .child(t("Voir le tour", "Take the tour"))
                .into_any_element()
        })
    }

    /// Rien d'autre n'est ouvert par-dessus la page.
    fn tour_alone(&self) -> bool {
        !(self.bar.is_some()
            || self.panel.is_some()
            || self.whats_new.is_some()
            || self.downloads.open
            || self.history_panel.open
            || self.bookmarks_panel.open
            || self.closed_panel.open
            || self.renaming()
            || self.find.open
            || self.picker.is_some()
            || self.tab_menu.is_some())
    }

    /// Donne le clavier à la carte si elle en a besoin, sinon le rend à la page.
    fn tour_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.tour_keys() {
            unsafe {
                let _ = SetFocus(Some(HWND(self.hwnd as *mut _)));
            }
            window.focus(&self.focus);
        } else {
            self.keyboard_to_page();
        }
        cx.notify();
    }

    /// Lance le tour, au début ou à l'étape de ce nom. Jamais en navigation
    /// privée.
    pub(super) fn tour_start(&mut self, at: Option<&str>, window: &mut Window, cx: &mut Context<Self>) {
        if self.private {
            self.say(t("Le tour n'est pas proposé en navigation privée", "The tour is not offered in a private window"));
            return;
        }
        self.bar = None;
        self.panel = None;
        self.whats_new = None;
        self.downloads.open = false;
        self.tab_menu = None;
        let sources = import::detected();
        let steps = tour::steps(!sources.is_empty(), self.tour.everything);
        let index = at.map_or(0, |id| tour::resume_index(&steps, id));
        self.tour.pending = Start::Nothing;
        self.tour.offer = None;
        self.tour.news = false;
        self.tour.run = Some(Run {
            steps,
            index,
            since: Instant::now(),
            rise: Anim::at(1.0),
            done: None,
            focus: Control::Next,
            ring: false,
            gem: 0,
            sources,
            imported: Vec::new(),
            importing: None,
            pinned: 0,
        });
        self.tour_enter(true, window, cx);
    }

    /// Une étape arrive à l'écran.
    fn tour_enter(&mut self, moved: bool, window: &mut Window, cx: &mut Context<Self>) {
        let pinned = self.tabs.iter().filter(|tab| tab.kind == Kind::Pinned).count();
        let Some(run) = &mut self.tour.run else { return };
        run.since = Instant::now();
        run.done = None;
        run.focus = Control::Next;
        run.pinned = pinned;
        if moved {
            run.rise = Anim::at(0.0);
            run.rise.go(1.0, motion::spec(RISE));
        }
        Saved::save(tour::RUNNING, run.step().id());
        // (chaque étape se lit depuis son début, même si la précédente avait défilé)
        self.tour.scroll.set_offset(Default::default());
        self.tour_focus(window, cx);
    }

    /// Avance ou recule d'une étape (d'une pépite, dans l'étape des pépites).
    /// Après la dernière, le tour est fini.
    fn tour_go(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let gems = tour::gems(self.tour.everything).len();
        let Some(run) = &mut self.tour.run else { return };
        let aside = run.step().aside();
        if run.step() == Step::Gems {
            let next = if forward { run.gem + 1 } else { run.gem.wrapping_sub(1) };
            if next < gems {
                run.gem = next;
                return self.tour_enter(false, window, cx);
            }
        }
        if forward && run.index + 1 == run.steps.len() {
            return self.tour_close(tour::DONE, window, cx);
        }
        if !forward && run.index == 0 {
            return;
        }
        run.index = if forward { run.index + 1 } else { run.index - 1 };
        if run.step() == Step::Gems {
            run.gem = if forward { 0 } else { gems.saturating_sub(1) };
        }
        let moved = run.step().aside() != aside;
        self.tour_enter(moved, window, cx);
    }

    /// Ferme le tour : passé ou fini, il ne reviendra plus de lui-même.
    fn tour_close(&mut self, state: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(run) = self.tour.run.take() else { return };
        Saved::save(state, run.step().id());
        self.say(t(
            "Le tour reste disponible dans Réglages > À propos",
            "The tour stays available in Settings > About",
        ));
        self.tour_focus(window, cx);
    }

    /// Une commande vient d'être lancée : est-ce le geste attendu ?
    pub(super) fn tour_saw(&mut self, command: Command, cx: &mut Context<Self>) {
        let everything = self.tour.everything;
        let Some(run) = &mut self.tour.run else { return };
        if run.done.is_some() {
            return;
        }
        let hit = match run.step() {
            Step::Sidebar => command == Command::ToggleSidebar,
            Step::NewTab => command == Command::NewTab,
            Step::Tidy => tour::TIDY.link == Link::Command(command),
            Step::Gems => tour::gems(everything).get(run.gem).is_some_and(|gem| gem.link == Link::Command(command)),
            _ => false,
        };
        if hit {
            run.done = Some(Instant::now());
            cx.notify();
        }
    }

    /// À chaque battement : lance ce que le démarrage a décidé dès que
    /// l'interface est calme, reconnaît les gestes, passe à la suite.
    pub(super) fn tour_tick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.tour.pending != Start::Nothing && self.ticks >= 60 {
            let busy = !self.tour_alone()
                || self.whats_new_pending.is_some()
                || self.glance.is_some()
                || self.fullscreen
                || self.page_fullscreen.is_some();
            let ready = self.shown.is_some() || self.active.is_none() || self.ticks >= 300;
            if !busy && ready {
                match std::mem::replace(&mut self.tour.pending, Start::Nothing) {
                    Start::Auto => self.tour_start(None, window, cx),
                    Start::Offer(step) => {
                        // Proposé une seule fois : c'est noté tout de suite.
                        Saved::save(tour::SKIPPED, &step);
                        self.tour.offer = Some((step, Instant::now()));
                        cx.notify();
                    }
                    Start::Nothing => {}
                }
            }
        }
        if self.tour.offer.as_ref().is_some_and(|(_, since)| since.elapsed().as_secs_f32() > OFFER_LIFE) {
            self.tour.offer = None;
            cx.notify();
        }

        let pinned = self.tabs.iter().filter(|tab| tab.kind == Kind::Pinned).count();
        let (peek, bar) = (self.peek_open, self.bar.is_some());
        let Some(run) = &mut self.tour.run else { return };
        let step = run.step();
        match run.done {
            None => {
                let hit = match step {
                    Step::Sidebar => peek,
                    Step::Pin => pinned > run.pinned,
                    _ => false,
                };
                // (un onglet désépinglé pendant l'étape : on repart de là)
                run.pinned = run.pinned.min(pinned);
                if hit {
                    run.done = Some(Instant::now());
                    cx.notify();
                }
            }
            // Tant que la barre de commande est ouverte, on laisse taper.
            Some(_) if step == Step::NewTab && bar => run.done = Some(Instant::now()),
            Some(at) if step.gesture() && at.elapsed().as_secs_f32() > LINGER => self.tour_go(true, window, cx),
            Some(_) => {}
        }
    }

    // ---------- clavier ----------

    /// Les arrêts du clavier, dans l'ordre de la carte.
    fn tour_controls(&self, run: &Run) -> Vec<Control> {
        // Dans l'ordre de la carte : « Passer » est en haut.
        let mut controls = vec![Control::Skip];
        match run.step() {
            Step::Welcome => {
                controls.extend([Control::Language(true), Control::Language(false)]);
                controls.extend((0..settings::skies().len()).map(Control::Sky));
                controls.extend((0..=settings::plain_themes().len()).map(Control::Theme));
            }
            Step::Import => {
                for (index, source) in run.sources.iter().enumerate() {
                    if !run.imported.contains(source) && run.importing.is_none() {
                        controls.push(Control::Import(index));
                    }
                }
            }
            Step::Tidy | Step::Gems => {
                if matches!(self.tour_feature(run).map(|feature| feature.link), Some(Link::Command(_))) {
                    controls.push(Control::Try);
                }
            }
            Step::Finish => {
                if !self.tour_blocked() && !self.working {
                    controls.push(Control::Blocker);
                }
                if !self.is_default {
                    controls.push(Control::Default);
                }
                controls.push(Control::Account);
            }
            _ => {}
        }
        if run.index > 0 {
            controls.push(Control::Back);
        }
        controls.push(Control::Next);
        controls
    }

    /// Une touche, quand la carte a le clavier. Rend vrai si elle l'a prise.
    pub(super) fn tour_key(&mut self, key: &str, shift: bool, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.tour_alone() {
            return false;
        }
        let Some(run) = &self.tour.run else { return false };
        if !run.keyboard() {
            return false;
        }
        let step = match (key, run.focus) {
            // (les fonds sont rangés par quatre)
            ("down", Control::Sky(index)) if run.ring => if index < 4 { 4 } else { 8 - index as i32 },
            ("up", Control::Sky(index)) if run.ring => if index < 4 { -1 - index as i32 } else { -4 },
            _ => match key {
                "tab" if shift => -1,
                "tab" | "right" | "down" => 1,
                "left" | "up" => -1,
                "escape" => {
                    self.tour_close(tour::SKIPPED, window, cx);
                    return true;
                }
                "enter" | "space" => {
                    let focus = run.focus;
                    self.tour_press(focus, window, cx);
                    return true;
                }
                _ => return false,
            },
        };
        let controls = self.tour_controls(run);
        let at = controls.iter().position(|control| *control == run.focus).unwrap_or(0) as i32;
        // (la première touche montre seulement où l'on est)
        let next = if run.ring { (at + step).rem_euclid(controls.len() as i32) } else { at };
        let focus = controls[next as usize];
        if let Some(run) = &mut self.tour.run {
            run.focus = focus;
            run.ring = true;
        }
        match focus {
            Control::Language(_) | Control::Sky(0..=3) => self.tour.scroll.set_offset(Default::default()),
            Control::Sky(_) | Control::Theme(_) => self.tour.scroll.scroll_to_bottom(),
            _ => {}
        }
        cx.notify();
        true
    }

    /// Un clic, ou Entrée sur l'arrêt du clavier.
    fn tour_press(&mut self, control: Control, window: &mut Window, cx: &mut Context<Self>) {
        match control {
            Control::Language(french) => {
                let id = if french { "fr" } else { "en" };
                dev::set_language(Some(id));
                self.settings.language = Some(id.to_string());
                self.settings.save();
            }
            Control::Theme(index) => {
                // Le premier choix : les couleurs du fond.
                let plain = index.checked_sub(1).and_then(|index| settings::plain_themes().get(index));
                self.settings.choose_theme(plain.map(|theme| theme.id));
                self.settings.save();
            }
            Control::Sky(index) => {
                if let Some(theme) = settings::skies().get(index) {
                    self.choose_backdrop(theme.id);
                    self.settings.save();
                }
            }
            Control::Import(index) => self.tour_import(index, cx),
            Control::Blocker => self.install_blocker(cx),
            Control::Default => self.make_default(cx),
            Control::Account => {
                // Le compte se crée dans les réglages : le tour s'arrête là.
                if let Some(run) = self.tour.run.take() {
                    Saved::save(tour::DONE, run.step().id());
                }
                self.panel = Some(Section::Account);
                unsafe {
                    let _ = SetFocus(Some(HWND(self.hwnd as *mut _)));
                }
                window.focus(&self.focus);
            }
            Control::Try => {
                let link = self.tour.run.as_ref().and_then(|run| self.tour_feature(run)).map(|feature| feature.link);
                if let Some(Link::Command(command)) = link {
                    self.run(command, window, cx);
                }
            }
            Control::Back => self.tour_go(false, window, cx),
            Control::Next => self.tour_go(true, window, cx),
            Control::Skip => self.tour_close(tour::SKIPPED, window, cx),
            Control::Resume => {
                let step = self.tour.offer.take().map(|(step, _)| step);
                self.tour_start(step.as_deref(), window, cx);
            }
            Control::Dismiss => self.tour.offer = None,
        }
        // Un arrêt qui vient de disparaître (import fait) : retour au bouton principal.
        if let Some(run) = &self.tour.run {
            if !self.tour_controls(run).contains(&run.focus) {
                if let Some(run) = &mut self.tour.run {
                    run.focus = Control::Next;
                }
            }
        }
        cx.notify();
    }

    /// Reprend les affaires d'un autre navigateur, comme dans Réglages >
    /// Données, et le note sur la carte.
    fn tour_import(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(source) = self.tour.run.as_ref().and_then(|run| run.sources.get(index).copied()) else { return };
        if self.working {
            return;
        }
        self.working = true;
        if let Some(run) = &mut self.tour.run {
            run.importing = Some(source);
        }
        let reading = cx.background_spawn(async move { import::run(source) });
        cx.spawn(async move |this, cx| {
            let result = reading.await;
            let _ = this.update(cx, |this, cx| {
                this.working = false;
                let done = result.is_ok();
                match result {
                    Ok(imported) => this.merge_import(imported, cx),
                    Err(error) => this.say(format!("{} : {error}", t("Import impossible", "Import failed"))),
                }
                if let Some(run) = &mut this.tour.run {
                    run.importing = None;
                    if done {
                        run.imported.push(source);
                        run.focus = Control::Next;
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Le bloqueur de publicités est-il déjà là ?
    fn tour_blocked(&self) -> bool {
        self.ad_blocker().is_some() || blocker::installed()
    }

    /// La fonction que montre l'étape (rangement, pépite).
    fn tour_feature(&self, run: &Run) -> Option<&'static Feature> {
        match run.step() {
            Step::Tidy => Some(&tour::TIDY),
            Step::Gems => tour::gems(self.tour.everything).get(run.gem).copied(),
            _ => None,
        }
    }

    /// Essais : `tour` le lance, `tour:all` avec toutes les étapes,
    /// `tour:step:pin` à cette étape, `tour:next`, `tour:back`, `tour:skip`,
    /// `tour:done` (le geste est fait), `tour:key:tab` (une touche),
    /// `tour:lang:en`, `tour:theme:2`, `tour:offer` (la reprise),
    /// `tour:cmd:new-tab` (aussi `pin`, `dock`, `tour`), `tour:clock:1.2`.
    pub(super) fn tour_dev_action(&mut self, argument: &str, window: &mut Window, cx: &mut Context<Self>) {
        let (name, value) = argument.split_once(':').unwrap_or((argument, ""));
        match name {
            "" => self.tour_start(None, window, cx),
            "all" => {
                self.tour.everything = true;
                self.tour_start(None, window, cx);
            }
            "step" => self.tour_start(Some(value), window, cx),
            "next" => self.tour_go(true, window, cx),
            "back" => self.tour_go(false, window, cx),
            "skip" => self.tour_close(tour::SKIPPED, window, cx),
            "done" => {
                if let Some(run) = &mut self.tour.run {
                    run.done = Some(Instant::now());
                }
            }
            "key" => {
                let (key, shift) = value.strip_prefix("shift-").map_or((value, false), |key| (key, true));
                self.tour_key(key, shift, window, cx);
            }
            "lang" => self.tour_press(Control::Language(value == "fr"), window, cx),
            "sky" => self.tour_press(Control::Sky(value.parse().unwrap_or(0)), window, cx),
            "theme" => self.tour_press(Control::Theme(value.parse().unwrap_or(0)), window, cx),
            "offer" => self.tour.offer = Some((value.to_string(), Instant::now())),
            // le raccourci de l'étape, comme s'il venait du clavier
            "cmd" => {
                let command = match value {
                    "new-tab" => Command::NewTab,
                    "pin" => Command::TogglePin,
                    "tour" => Command::Tour,
                    _ => Command::ToggleSidebar,
                };
                self.run(command, window, cx);
            }
            // le dessin, à cet instant de sa boucle
            "clock" => {
                if let Some(run) = &mut self.tour.run {
                    let back = std::time::Duration::from_secs_f32(value.parse().unwrap_or(0.0));
                    run.since = Instant::now().checked_sub(back).unwrap_or_else(Instant::now);
                }
            }
            _ => {}
        }
        cx.notify();
    }

    // ---------- dessin ----------

    /// La carte du tour, ou la proposition de le reprendre. À appeler à
    /// chaque image : c'est aussi elle qui retire la découpe quand il n'y a
    /// plus rien à montrer.
    pub(super) fn tour_layer(
        &mut self,
        view: Size<Pixels>,
        page_left: f32,
        scale: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let hidden = self.fullscreen || self.page_fullscreen.is_some();
        if hidden || (self.tour.run.is_none() && self.tour.offer.is_none()) {
            if self.tour.cut.take().is_some() {
                self.engine.send(Cmd::Extra { cutout: None });
            }
            return None;
        }
        // La découpe suit la carte telle qu'elle vient d'être mesurée.
        let measure = {
            let cut = self.tour.cut.clone();
            let engine = self.engine.clone();
            canvas(
                move |bounds: Bounds<Pixels>, _window: &mut Window, _cx: &mut App| {
                    let wanted = Some([
                        ((f32::from(bounds.origin.x) - page_left) * scale).round() as i32,
                        (f32::from(bounds.origin.y) * scale).round() as i32,
                        (f32::from(bounds.size.width) * scale).round() as i32,
                        (f32::from(bounds.size.height) * scale).round() as i32,
                        (15.0 * scale).round() as i32,
                    ]);
                    if cut.replace(wanted) != wanted {
                        engine.send(Cmd::Extra { cutout: wanted });
                    }
                },
                |_, _, _, _| {},
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full()
        };
        let shell = |width: f32| {
            div()
                .id("tour")
                .w(px(width.min(f32::from(view.width) - page_left - 2.0 * MARGIN)))
                .max_h(px(f32::from(view.height) - 2.0 * MARGIN))
                .rounded(px(16.))
                .bg(rgb(th().panel))
                .border_1()
                .border_color(rgba(th().stroke))
                .map(super::look::raised)
                .overflow_hidden()
                .occlude()
                .flex()
                .flex_col()
                .text_color(rgb(th().text))
        };

        let Some(run) = &self.tour.run else {
            // La proposition de reprendre : une petite carte dans le coin.
            let card = shell(ASIDE_WIDTH).child(self.tour_offer(cx)).child(measure);
            return Some(
                div().absolute().right(px(MARGIN)).bottom(px(MARGIN)).child(card).into_any_element(),
            );
        };
        let step = run.step();
        let clock = run.since.elapsed().as_secs_f32();
        let rise = run.rise.value();
        let fade = if motion::reduced() { 1.0 } else { bezier(motion::OUT_QUART, (clock / FADE).min(1.0)) };
        // Pendant qu'on tape dans la barre de commande, la carte se fait petite.
        let compact = self.bar.is_some();
        let feature = self.tour_feature(run);
        let art = match step {
            Step::Sidebar => Some(tour::Art::Sidebar),
            Step::NewTab => Some(tour::Art::NewTab),
            Step::Pin => Some(tour::Art::Pin),
            _ => feature.map(|feature| feature.art),
        }
        .filter(|_| !compact);
        let (drawing, moving) = match art {
            Some(art) => {
                let (drawing, moving) = tour_art::draw(art, clock);
                (Some(drawing), moving)
            }
            None => (None, false),
        };
        if moving || !run.rise.done() || fade < 1.0 {
            window.request_animation_frame();
        }

        let card = shell(if step.aside() { ASIDE_WIDTH } else if th().night.is_some() { CENTRE_WIDTH_NIGHT } else { CENTRE_WIDTH })
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    if this.tour_keys() {
                        this.tour_focus(window, cx);
                    }
                }),
            )
            .child(self.tour_header(run, cx))
            .child(
                div()
                    .id("tour-body")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.tour.scroll)
                    .px(px(PADDING))
                    .pb(px(if th().night.is_some() { 14. } else { 4. }))
                    .flex()
                    .flex_col()
                    .opacity(fade)
                    .children(drawing.map(|drawing| div().pb(px(16.)).child(drawing)))
                    .child(self.tour_body(run, feature, cx)),
            )
            .child(self.tour_footer(run, cx))
            .child(measure);
        let drop = ((1.0 - rise) * 10.0).round();
        Some(if step.aside() {
            // Les retouches et la capture s'ouvrent à droite : la carte passe à gauche.
            let left = self.tweaks.open || self.capture.wants_keyboard();
            div()
                .absolute()
                .map(|side| if left { side.left(px(page_left + MARGIN)) } else { side.right(px(MARGIN)) })
                .bottom(px(MARGIN - drop))
                .child(card)
                .into_any_element()
        } else {
            div()
                .absolute()
                .top(px(drop))
                // (au milieu de la page, pas de la fenêtre, si la barre latérale est fixée)
                .left(px(page_left))
                .w(px(f32::from(view.width) - page_left))
                .h_full()
                .flex()
                .items_center()
                .justify_center()
                .child(card)
                .into_any_element()
        })
    }

    /// Un bouton de la carte.
    fn tour_button(
        &self,
        control: Control,
        label: impl Into<SharedString>,
        look: Look,
        focused: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let primary = look == Look::Primary;
        div()
            .id(("tour-control", control.code()))
            .h(px(if primary { 34. } else { 30. }))
            .px(px(if primary { 17. } else { 12. }))
            .flex()
            .flex_none()
            .items_center()
            .rounded(px(17.))
            .border_2()
            .border_color(gpui::transparent_black())
            .text_size(px(if primary { 13. } else { 12. }))
            .cursor_pointer()
            .map(|button| match look {
                Look::Primary => super::look::main(button, 0xffffff24, 0xffffff33).font_weight(FontWeight::MEDIUM),
                Look::Chosen => super::look::chosen(button, 0xffffff24),
                Look::Soft => super::look::soft(button, 0xffffff12, 0xffffff1f),
                Look::Quiet => button.text_color(rgb(th().dim)).hover(|style| style.text_color(rgb(th().text))),
            })
            // L'anneau du clavier passe devant le bord du bouton.
            .when(focused, |button| button.border_2().border_color(ink(0.8)))
            .on_click(cx.listener(move |this, _, window, cx| {
                // À la souris, l'anneau du clavier n'a plus lieu d'être.
                if let Some(run) = &mut this.tour.run {
                    run.ring = false;
                }
                this.tour_press(control, window, cx)
            }))
            .child(label.into())
            .into_any_element()
    }

    /// Une chose faite : une coche et un mot.
    fn tour_state(label: &'static str) -> AnyElement {
        div()
            .h(px(30.))
            .px(px(4.))
            .flex()
            .flex_none()
            .items_center()
            .gap(px(6.))
            .text_size(px(12.))
            .text_color(rgb(th().dim))
            .child(div().font_family(ICONS).text_size(px(11.)).child("\u{E73E}"))
            .child(label)
            .into_any_element()
    }

    /// Le haut de la carte : où l'on en est, et « Passer », toujours là.
    fn tour_header(&self, run: &Run, cx: &mut Context<Self>) -> Div {
        let dots = run.steps.iter().enumerate().map(|(rank, _)| {
            let (width, alpha) = match rank {
                rank if rank == run.index => (16., 0.85),
                rank if rank < run.index => (5., 0.42),
                _ => (5., 0.16),
            };
            div().h(px(5.)).w(px(width)).rounded(px(2.5)).bg(ink(alpha))
        });
        div()
            .h(px(46.))
            .flex_none()
            .pl(px(PADDING))
            .pr(px(10.))
            .flex()
            .items_center()
            .justify_between()
            .child(div().flex().items_center().gap(px(5.)).children(dots))
            .child(self.tour_button(
                Control::Skip,
                t("Passer", "Skip"),
                Look::Quiet,
                run.ring && run.keyboard() && run.focus == Control::Skip,
                cx,
            ))
    }

    /// Le bas de la carte : « Retour » et le bouton principal.
    fn tour_footer(&self, run: &Run, cx: &mut Context<Self>) -> Div {
        let last = run.index + 1 == run.steps.len();
        let next = match run.step() {
            Step::Welcome => t("Commencer", "Start"),
            Step::Import if run.imported.is_empty() => t("Plus tard", "Later"),
            _ if last => t("Terminer", "Finish"),
            _ => t("Suivant", "Next"),
        };
        let focused = |control| run.ring && run.keyboard() && run.focus == control;
        div()
            .h(px(64.))
            .flex_none()
            .px(px(PADDING - 2.))
            .flex()
            .items_center()
            .justify_between()
            .child(if run.index > 0 {
                self.tour_button(Control::Back, t("Retour", "Back"), Look::Quiet, focused(Control::Back), cx)
            } else {
                div().into_any_element()
            })
            .child(self.tour_button(Control::Next, next, Look::Primary, focused(Control::Next), cx))
    }

    /// Le titre, la phrase et ce qu'il y a à régler à cette étape.
    fn tour_body(&self, run: &Run, feature: Option<&'static Feature>, cx: &mut Context<Self>) -> Div {
        let done = run.done.is_some();
        let focused = |control| run.ring && run.focus == control;
        let (title, text): (&'static str, &'static str) = match run.step() {
            Step::Welcome => (
                t("Bienvenue dans Vela", "Welcome to Vela"),
                t(
                    "Un tour d'une minute, à faire dans le vrai navigateur. Choisissez d'abord votre langue et votre page d'accueil.",
                    "A one-minute tour, right in the real browser. First pick your language and home page.",
                ),
            ),
            Step::Import => (
                t("Reprenez vos affaires", "Bring your things along"),
                t(
                    "Vela reprend vos favoris et votre historique d'un autre navigateur. Vos mots de passe ne sont jamais lus.",
                    "Vela brings over your bookmarks and history from another browser. Your passwords are never read.",
                ),
            ),
            Step::Sidebar => (
                t("La barre latérale", "The sidebar"),
                match (done, self.docked) {
                    (true, false) => t(
                        "Elle se range dès que vous la quittez. Ctrl+S la garde ouverte.",
                        "It tucks away as soon as you leave it. Ctrl+S keeps it open.",
                    ),
                    (true, true) => t(
                        "Elle reste ouverte. Ctrl+S la range, et le bord gauche la rappelle.",
                        "It stays open. Ctrl+S tucks it away, and the left edge brings it back.",
                    ),
                    (false, false) => t(
                        "Approchez le pointeur du bord gauche de la fenêtre.",
                        "Move the pointer to the left edge of the window.",
                    ),
                    (false, true) => t(
                        "Elle est ouverte à gauche. Appuyez sur Ctrl+S pour la ranger : le bord gauche la rappellera.",
                        "It is open on the left. Press Ctrl+S to tuck it away: the left edge will bring it back.",
                    ),
                },
            ),
            Step::NewTab => (
                t("Un nouvel onglet", "A new tab"),
                if done {
                    t(
                        "Tapez une adresse ou une recherche, puis Entrée. Cette barre lance aussi toutes les commandes.",
                        "Type an address or a search, then Enter. This bar also runs every command.",
                    )
                } else {
                    t("Appuyez sur Ctrl+T.", "Press Ctrl+T.")
                },
            ),
            Step::Pin => (
                t("Épingler un onglet", "Pin a tab"),
                if done {
                    t(
                        "Épinglé. Pour séparer travail et loisirs, le bouton + de la barre latérale crée un espace.",
                        "Pinned. To keep work and play apart, the + button in the sidebar creates a space.",
                    )
                } else {
                    t(
                        "Sur un site que vous gardez sous la main, appuyez sur Ctrl+D : il s'épingle en haut de la barre latérale.",
                        "On a site you keep at hand, press Ctrl+D: it gets pinned at the top of the sidebar.",
                    )
                },
            ),
            Step::Tidy | Step::Gems => match feature {
                Some(feature) => (t(feature.name.0, feature.name.1), t(feature.text.0, feature.text.1)),
                None => ("", ""),
            },
            Step::Finish => (
                t("Dernières touches", "Finishing touches"),
                t(
                    "Trois options, si vous le voulez. Rien ne s'active sans votre clic.",
                    "Three options, if you want them. Nothing turns on without your click.",
                ),
            ),
        };
        let centre = !run.step().aside();
        let mut body = div().flex().flex_col();
        if run.step() == Step::Gems {
            let count = tour::gems(self.tour.everything).len();
            body = body.child(
                div()
                    .pb(px(5.))
                    .text_size(px(11.))
                    .text_color(rgb(th().dim))
                    .child(format!("{} {} / {count}", t("Pépite", "Gem"), run.gem + 1)),
            );
        }
        body = body
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .text_size(px(if centre { 19. } else { 15. }))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(title)
                    .children((done && run.step().gesture()).then(|| {
                        div().font_family(ICONS).text_size(px(12.)).text_color(ink(0.7)).child("\u{E73E}")
                    })),
            )
            .child(
                div()
                    .pt(px(if centre { 8. } else { 6. }))
                    .text_size(px(13.))
                    .line_height(px(19.5))
                    .text_color(rgb(th().dim))
                    .child(text),
            );

        match run.step() {
            Step::Welcome => {
                let french = t("fr", "en") == "fr";
                let look = |chosen| if chosen { Look::Chosen } else { Look::Soft };
                let languages = vec![
                    self.tour_button(Control::Language(true), "Français", look(french), focused(Control::Language(true)), cx),
                    self.tour_button(Control::Language(false), "English", look(!french), focused(Control::Language(false)), cx),
                ];
                let skies = super::horizon::choices().enumerate().map(|(index, (id, label, sky))| {
                    let control = Control::Sky(index);
                    super::horizon::tile(label, sky, false, self.settings.backdrop == id, focused(control))
                        .id(("tour-control", control.code()))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            if let Some(run) = &mut this.tour.run {
                                run.ring = false;
                            }
                            this.tour_press(control, window, cx)
                        }))
                });
                let skies = div().mt(px(14.)).grid().grid_cols(4).gap(px(10.)).children(skies.collect::<Vec<_>>());
                let matched = Control::Theme(0);
                let mut themes = vec![self.tour_button(matched, t("Assorties", "Matching"), look(self.settings.matched()), focused(matched), cx)];
                themes.extend(settings::plain_themes().iter().enumerate().map(|(index, theme)| {
                    let control = Control::Theme(index + 1);
                    self.tour_button(control, t(theme.french, theme.english), look(self.settings.theme == theme.id), focused(control), cx)
                }));
                body = body
                    .child(Self::tour_choice(t("Langue", "Language"), languages).mt(px(18.)))
                    .child(skies)
                    .child(Self::tour_choice(t("Couleurs", "Colors"), themes).mt(px(10.)));
            }
            Step::Import => {
                let mut list = div().mt(px(14.)).flex().flex_col();
                for (index, source) in run.sources.iter().enumerate() {
                    let control = Control::Import(index);
                    let state = if run.imported.contains(source) {
                        Self::tour_state(t("Importé", "Imported"))
                    } else if run.importing == Some(*source) {
                        div()
                            .h(px(30.))
                            .px(px(4.))
                            .flex()
                            .items_center()
                            .text_size(px(12.))
                            .text_color(rgb(th().dim))
                            .child(t("Import en cours…", "Importing…"))
                            .into_any_element()
                    } else if run.importing.is_some() {
                        div().into_any_element()
                    } else {
                        self.tour_button(control, t("Importer", "Import"), Look::Soft, focused(control), cx)
                    };
                    let detail = if source.has_tabs() {
                        t("Favoris, historique et onglets ouverts", "Bookmarks, history and open tabs")
                    } else {
                        t("Favoris et historique", "Bookmarks and history")
                    };
                    list = list.child(Self::tour_row(source.name(), detail, state, index > 0));
                }
                body = body.child(list);
            }
            Step::Tidy | Step::Gems => {
                if let Some(feature) = feature {
                    let mut row = div().mt(px(12.)).flex().items_center().gap(px(5.));
                    for key in feature.keys {
                        row = row.child(tour_art::keycap(tour_art::key_label(key), 0.0));
                    }
                    if matches!(feature.link, Link::Command(_)) {
                        row = row.child(div().flex_1()).child(self.tour_button(
                            Control::Try,
                            t("Essayer", "Try it"),
                            Look::Soft,
                            focused(Control::Try),
                            cx,
                        ));
                    }
                    if !feature.keys.is_empty() || matches!(feature.link, Link::Command(_)) {
                        body = body.child(row);
                    }
                }
            }
            Step::Finish => {
                let blocker = if self.tour_blocked() {
                    Self::tour_state(t("Installé", "Installed"))
                } else if self.working {
                    Self::tour_state(t("Téléchargement…", "Downloading…"))
                } else {
                    self.tour_button(Control::Blocker, t("Installer", "Install"), Look::Soft, focused(Control::Blocker), cx)
                };
                let default = if self.is_default {
                    Self::tour_state(t("C'est Vela", "It is Vela"))
                } else {
                    self.tour_button(Control::Default, t("Définir", "Set"), Look::Soft, focused(Control::Default), cx)
                };
                let account =
                    self.tour_button(Control::Account, t("Ouvrir", "Open"), Look::Soft, focused(Control::Account), cx);
                body = body.child(
                    div()
                        .mt(px(14.))
                        .flex()
                        .flex_col()
                        .child(Self::tour_row(
                            t("Bloqueur de publicités", "Ad blocker"),
                            t("Moins de publicités et de traceurs sur les sites.", "Fewer ads and trackers on websites."),
                            blocker,
                            false,
                        ))
                        .child(Self::tour_row(
                            t("Navigateur par défaut", "Default browser"),
                            t("Les liens de vos autres applications s'ouvrent dans Vela.", "Links from your other apps open in Vela."),
                            default,
                            true,
                        ))
                        .child(Self::tour_row(
                            t("Compte, facultatif", "Account, optional"),
                            t("Pour retrouver vos espaces et vos onglets sur vos autres appareils.", "To find your spaces and tabs on your other devices."),
                            account,
                            true,
                        )),
                );
            }
            _ => {}
        }
        body
    }

    /// Un choix de la première étape : son nom, puis ses boutons.
    fn tour_choice(label: &'static str, buttons: Vec<AnyElement>) -> Div {
        div()
            .min_h(px(42.))
            .flex()
            .items_center()
            .gap(px(12.))
            .child(div().w(px(64.)).flex_none().text_size(px(12.)).text_color(rgb(th().dim)).child(label))
            .child(super::look::group(div().flex().flex_wrap().items_center().gap(px(if th().night.is_some() { 5. } else { 4. })), label, true, buttons))
    }

    /// Une ligne : un nom, une phrase, et à droite un bouton ou un état.
    fn tour_row(title: &'static str, detail: &'static str, control: AnyElement, line: bool) -> Div {
        div()
            .py(px(10.))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(14.))
            .when(line, |row| row.border_t_1().border_color(rgba(th().stroke)))
            .child(
                div()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(div().text_size(px(13.)).font_weight(FontWeight::MEDIUM).child(title))
                    .child(div().text_size(px(12.)).text_color(rgb(th().dim)).child(detail)),
            )
            .child(control)
    }

    /// La proposition de reprendre un tour interrompu. Elle ne prend pas le
    /// clavier et s'en va d'elle-même.
    fn tour_offer(&self, cx: &mut Context<Self>) -> Div {
        div()
            .p(px(16.))
            .pb(px(12.))
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(
                div()
                    .text_size(px(13.))
                    .font_weight(FontWeight::MEDIUM)
                    .child(t("Reprendre le tour de bienvenue ?", "Pick the welcome tour back up?")),
            )
            .child(div().text_size(px(12.)).text_color(rgb(th().dim)).child(t(
                "Il reprend là où vous l'aviez laissé.",
                "It resumes right where you left it.",
            )))
            .child(
                div()
                    .pt(px(8.))
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap(px(4.))
                    .child(self.tour_button(Control::Dismiss, t("Non merci", "No thanks"), Look::Quiet, false, cx))
                    .child(self.tour_button(Control::Resume, t("Reprendre", "Resume"), Look::Primary, false, cx)),
            )
    }
}
