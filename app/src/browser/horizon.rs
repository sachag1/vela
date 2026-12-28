//! Le fond de la fenêtre quand aucune page n'est ouverte : le bord d'une
//! planète, une éclipse, du métal ou de la braise (`settings::skies`). Il
//! s'anime quelques secondes, puis plus rien ne bouge : Vela ne redessine que
//! si la souris passe.
//!
//! La carte graphique dessine tout (`horizon_fragment`, dans `shaders.hlsl` de
//! gpui). Ici, on ne tient que le temps et la souris. Sans carte graphique, ce
//! serait au processeur de tout calculer : la fenêtre garde un fond uni.

use std::time::{Duration, Instant};

use gpui::{canvas, div, prelude::*, px, rgb, rgba, Context, Div, Pixels, Point, SharedString, Size, Window};
use windows::Win32::{Foundation::HWND, UI::WindowsAndMessaging::IsIconic};

use super::{motion, Browser};
use crate::settings::{self, th, Sky};

impl Browser {
    /// Le fond à dessiner, s'il n'y a rien d'autre à montrer. Seul le lever du
    /// soleil et la souris demandent d'autres images.
    pub(super) fn horizon_frame(&mut self, window: &mut Window) -> Option<gpui::Horizon> {
        if self.horizon.by_hand.is_none() {
            self.horizon.by_hand = Some(window.gpu_specs().is_some_and(|card| card.is_software_emulated));
        }
        let night = self.settings.backdrop == "nuit";
        let sky = self.sky().filter(|_| self.active.is_none() && self.overview.is_none());
        let Some(sky) = sky else {
            self.horizon.leave();
            return None;
        };
        let (look, again) = self.horizon.frame(self.hwnd, night);
        let look = colored(look, sky);
        if again {
            window.request_animation_frame();
        }
        Some(look)
    }

    pub(super) fn horizon_touch(&mut self, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        if self.active.is_none() && self.panel.is_none() && self.living_sky() && !self.horizon.still && !motion::reduced() {
            self.horizon.touch(f32::from(at.x), f32::from(at.y), window.viewport_size());
            cx.notify();
        }
    }

    /// Le fond choisi, si cet ordinateur a de quoi le dessiner.
    fn sky(&self) -> Option<&'static Sky> {
        self.settings.sky().filter(|_| self.horizon.by_hand != Some(true))
    }

    /// Le fond choisi bouge-t-il ?
    pub(super) fn living_sky(&self) -> bool {
        self.sky().is_some() && self.settings.backdrop != "nuit"
    }

    /// Un ciel qui peut être clair partout, y compris sous la barre latérale.
    pub(super) fn bright_sky(&self) -> bool {
        matches!(self.sky(), Some(Sky::Chrome | Sky::Ember))
    }

    /// Un autre fond : il se lève aussitôt, derrière le panneau.
    pub(super) fn choose_backdrop(&mut self, id: &str) {
        self.settings.choose_backdrop(id);
        self.horizon.leave();
    }
}

fn colored(look: gpui::Horizon, sky: &Sky) -> gpui::Horizon {
    let (kind, colors) = match sky {
        Sky::Planet(colors) => (0, *colors),
        Sky::Eclipse => (1, Default::default()),
        Sky::Chrome => (2, Default::default()),
        Sky::Ember => (3, Default::default()),
    };
    gpui::Horizon { kind, colors, ..look }
}

/// Un fond à choisir : sa miniature, dessinée comme en grand mais immobile, et
/// son nom. `sky` : rien pour un fond uni.
pub(super) fn tile(name: impl Into<SharedString>, sky: Option<&'static Sky>, night: bool, chosen: bool, ring: bool) -> Div {
    let theme = th();
    let line = match &theme.night {
        Some(night) => night.choice_rim,
        None => 0xffffffb3,
    };
    let border = match (ring, chosen) {
        (true, _) => 0xffffffcc,
        (_, true) => line,
        _ => theme.stroke,
    };
    let picture = canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            if let Some(sky) = sky {
                let mut look = Horizon { age: FIRST, clock: EPOCH + FIRST, pace: 0.0, ..Horizon::new() }.look();
                if night {
                    look.sunrise = [SUN, 0.0, LOW];
                }
                window.paint_horizon(bounds, gpui::Horizon { corner: 7.0, ..colored(look, sky) });
            }
        },
    )
    .size_full();
    div()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(5.))
        .cursor_pointer()
        .text_size(px(11.5))
        .text_color(rgb(if chosen { theme.text } else { theme.dim }))
        .hover(|style| style.text_color(rgb(theme.text)))
        .child(
            div()
                .h(px(62.))
                .p(px(2.))
                .rounded(px(10.))
                .border_1()
                .border_color(rgba(border))
                .when(ring, |frame| frame.p(px(1.)).border_2())
                .child(div().size_full().when(ring && chosen, |picture| picture.border_1().border_color(rgba(line))).rounded(px(7.)).bg(rgb(theme.bottom)).child(picture)),
        )
        .child(div().w_full().text_center().truncate().child(name.into()))
}

/// Les fonds, dans l'ordre où on les propose : identifiant, nom, dessin.
pub(super) fn choices() -> impl Iterator<Item = (&'static str, &'static str, Option<&'static Sky>)> {
    settings::skies().iter().map(|theme| (theme.id, crate::dev::t(theme.french, theme.english), theme.sky.as_ref()))
}

/// Le premier lever, puis ceux d'après, plus courts.
const FIRST: f32 = 4.5;
const AGAIN: f32 = 2.2;
/// Le fondu depuis le fond uni.
const FADE: f32 = 0.35;
/// Après le dernier geste de la souris, le temps de se poser.
const AWAKE: Duration = Duration::from_millis(1200);
/// En combien de temps le mouvement s'éteint ou repart.
const SETTLE: f32 = 0.45;
/// La souris est suivie avec un peu de retard.
const FOLLOW: f32 = 0.22;
/// Une image plus longue que cela, tant de fois de suite : la carte
/// graphique ne suit pas, on garde l'image arrêtée.
const SLOW: f32 = 0.045;
const SLOW_TIMES: u8 = 12;
/// L'heure du départ : les étoiles et la houle ne partent pas alignées.
const EPOCH: f32 = 40.0;

/// Le bord de la planète : son inclinaison, la distance de son centre, son
/// rayon, en hauteurs de fenêtre. Son sommet est sous le milieu de la fenêtre.
const TILT: f32 = -0.05;
const AWAY: f32 = 4.49;
const RADIUS: f32 = 4.2;
/// Où le soleil touche le bord, puis sa hauteur au départ et à l'arrivée.
const SUN: f32 = 0.05;
const LOW: f32 = -0.05;
const HIGH: f32 = 0.055;

pub(super) struct Horizon {
    /// Les secondes de lever déjà jouées.
    age: f32,
    /// La durée du lever en cours.
    rise: f32,
    clock: f32,
    /// De 0 (arrêté) à 1 (en mouvement).
    pace: f32,
    drawn: Option<Instant>,
    touched: Option<Instant>,
    aim: [f32; 2],
    pointer: [f32; 3],
    /// L'image d'avant en demandait une autre tout de suite.
    asked: bool,
    slow: u8,
    /// Cet ordinateur ne suit pas : image arrêtée jusqu'à la prochaine page.
    still: bool,
    /// Le processeur dessine à la place d'une carte graphique. Rien tant que la
    /// fenêtre n'a pas répondu.
    pub(super) by_hand: Option<bool>,
}

impl Horizon {
    pub fn new() -> Self {
        Self {
            age: 0.0,
            rise: FIRST,
            clock: EPOCH,
            pace: 1.0,
            drawn: None,
            touched: None,
            aim: [0.0; 2],
            pointer: [0.0; 3],
            asked: false,
            slow: 0,
            still: false,
            by_hand: None,
        }
    }

    /// Une page (ou autre chose) a pris sa place : le soleil se lèvera de nouveau.
    pub fn leave(&mut self) {
        if self.drawn.take().is_some() {
            self.age = 0.0;
            self.rise = AGAIN;
            self.pace = 1.0;
            self.touched = None;
            self.pointer = [0.0; 3];
            self.slow = 0;
            self.still = false;
            self.asked = false;
        }
    }

    /// La souris passe : la lumière vient vers elle.
    pub fn touch(&mut self, x: f32, y: f32, view: Size<Pixels>) {
        let (width, height) = (f32::from(view.width), f32::from(view.height).max(1.0));
        self.aim = [
            (x - width / 2.0) / height,
            0.5 - y / height,
        ];
        self.touched = Some(Instant::now());
    }

    /// Ce qu'il faut dessiner maintenant, et s'il faudra une autre image.
    pub fn frame(&mut self, hwnd: isize, night: bool) -> (gpui::Horizon, bool) {
        let now = Instant::now();
        let elapsed = self.drawn.map(|before| (now - before).as_secs_f32());
        self.drawn = Some(now);
        let hidden = unsafe { IsIconic(HWND(hwnd as *mut _)) }.as_bool();
        let (mut look, again) = self.advance(elapsed.unwrap_or(0.0), now, night || self.still || motion::reduced(), hidden);
        if night {
            look.sunrise = [SUN, 0.0, LOW];
        }
        (look, again)
    }

    fn advance(&mut self, elapsed: f32, now: Instant, fixed: bool, hidden: bool) -> (gpui::Horizon, bool) {
        if fixed {
            self.age = self.rise;
            self.pace = 0.0;
            self.pointer = [0.0; 3];
            self.asked = false;
            return (self.look(), false);
        }
        if hidden {
            self.asked = false;
            return (self.look(), false);
        }
        // (au repos, l'écart entre deux images ne dit rien de l'ordinateur)
        self.slow = if self.asked && (SLOW..1.0).contains(&elapsed) { self.slow + 1 } else { 0 };
        if self.slow >= SLOW_TIMES {
            self.still = true;
            return self.advance(0.0, now, true, hidden);
        }

        let step = elapsed.min(0.05);
        self.age = (self.age + step).min(self.rise);
        let near = self.touched.is_some_and(|at| now.saturating_duration_since(at) < AWAKE);
        let moving = self.age < self.rise || near;
        let wanted = if moving { 1.0 } else { 0.0 };
        self.pace += (wanted - self.pace) * (1.0 - (-step / SETTLE).exp());
        if !moving && self.pace < 0.02 {
            self.pace = 0.0;
        }
        self.clock += step * self.pace;

        let follow = 1.0 - (-step / FOLLOW).exp();
        let presence = if near { 1.0 } else { 0.0 };
        if self.pointer[2] < 0.02 {
            // Elle arrive : la lumière naît sous elle, sans traverser l'écran.
            self.pointer[0] = self.aim[0];
            self.pointer[1] = self.aim[1];
        }
        self.pointer[0] += (self.aim[0] - self.pointer[0]) * follow;
        self.pointer[1] += (self.aim[1] - self.pointer[1]) * follow;
        self.pointer[2] += (presence - self.pointer[2]) * follow;
        if !near && self.pointer[2] < 0.004 {
            self.pointer[2] = 0.0;
        }
        self.asked = moving || self.pace > 0.0 || self.pointer[2] > 0.0;
        (self.look(), self.asked)
    }

    fn look(&self) -> gpui::Horizon {
        let part = (self.age / self.rise).clamp(0.0, 1.0);
        // Il monte vite, puis se pose.
        let day = 1.0 - (1.0 - part).powi(3);
        gpui::Horizon {
            time: self.clock,
            planet: [-AWAY * TILT.sin(), -AWAY * TILT.cos(), RADIUS],
            sunrise: [SUN, day, LOW + (HIGH - LOW) * day],
            pointer: self.pointer,
            opacity: if self.pace == 0.0 { 1.0 } else { (self.age / FADE).clamp(0.0, 1.0) },
            ..Default::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn play(horizon: &mut Horizon, from: Instant, seconds: f32) -> (gpui::Horizon, bool) {
        let mut last = (horizon.look(), true);
        for image in 0..(seconds * 60.0) as u32 {
            last = horizon.advance(1.0 / 60.0, from + Duration::from_secs_f32(image as f32 / 60.0), false, false);
        }
        last
    }

    #[test]
    fn the_sun_rises_then_everything_stops() {
        let mut horizon = Horizon::new();
        let start = Instant::now();
        assert!(play(&mut horizon, start, 2.0).1);
        let (look, again) = play(&mut horizon, start, 6.0);
        assert!(!again);
        assert_eq!(look.sunrise[1], 1.0);
        assert_eq!(look.opacity, 1.0);
    }

    #[test]
    fn the_mouse_wakes_it_for_a_moment_only() {
        let mut horizon = Horizon::new();
        play(&mut horizon, Instant::now(), 9.0);
        horizon.touched = Some(Instant::now());
        let (look, again) = play(&mut horizon, Instant::now(), 0.5);
        assert!(again && look.pointer[2] > 0.5);
        assert!(!play(&mut horizon, Instant::now() + AWAKE, 5.0).1);
    }

    #[test]
    fn nothing_moves_when_windows_asks_for_it() {
        let mut horizon = Horizon::new();
        let (look, again) = horizon.advance(0.0, Instant::now(), true, false);
        assert!(!again);
        assert_eq!((look.sunrise[1], look.opacity), (1.0, 1.0));
    }

    #[test]
    fn a_hidden_window_asks_for_no_image() {
        let mut horizon = Horizon::new();
        assert!(!horizon.advance(0.01, Instant::now(), false, true).1);
    }

    #[test]
    fn a_slow_computer_keeps_the_last_image() {
        let mut horizon = Horizon::new();
        for _ in 0..=SLOW_TIMES {
            horizon.advance(0.08, Instant::now(), false, false);
        }
        assert!(horizon.still);
        assert_eq!(horizon.look().sunrise[1], 1.0);
    }

    #[test]
    fn typing_at_rest_is_not_a_slow_computer() {
        let mut horizon = Horizon::new();
        play(&mut horizon, Instant::now(), 9.0);
        for _ in 0..30 {
            horizon.advance(0.2, Instant::now(), false, false);
        }
        assert!(!horizon.still);
    }
}
