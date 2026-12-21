//! La fenêtre de Vela autour de la page : barre latérale, onglets, et le cadre
//! natif dans lequel le moteur dessine. Indépendant du moteur.

pub mod frame;
pub mod glass;
pub mod trace;

use std::{cell::RefCell, rc::Rc};

use gpui::{
    canvas, div, point, prelude::*, px, rgb, rgba, size, App, Bounds, Context, Pixels,
    SharedString, TitlebarOptions, Window, WindowBounds, WindowControlArea, WindowOptions,
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

pub use frame::{FrameRect, PageFrame};
pub use glass::GlassLayer;

/// Ce que la fenêtre demande au moteur de page.
pub trait PageHost: 'static {
    /// Le cadre a changé de taille (pixels physiques).
    fn resize(&self, width: i32, height: i32);
    /// L'onglet à montrer.
    fn select(&self, index: usize);
}

#[derive(Clone)]
pub struct TabInfo {
    pub label: SharedString,
    pub url: SharedString,
}

impl TabInfo {
    /// Un onglet nommé d'après l'hôte de son adresse.
    pub fn from_url(url: &str) -> Self {
        let host = url
            .split("://")
            .nth(1)
            .unwrap_or(url)
            .split('/')
            .next()
            .unwrap_or(url)
            .trim_start_matches("www.");
        Self {
            label: host.to_string().into(),
            url: url.to_string().into(),
        }
    }
}

const TEXT: u32 = 0xf4f5fa;
const TEXT_DIM: u32 = 0xc3c7dc;
const ACCENT: u32 = 0xa9c8ff;
/// Le voile clair d'un bouton survolé (`--lg-fill-up` du portfolio).
const HOVER: u32 = 0xffffff1f;
const PAGE_RADIUS: f32 = 10.0;
const TITLE_HEIGHT: f32 = 36.0;
const SIDEBAR_WIDTH: f32 = 250.0;
const GUTTER: f32 = 8.0;
const PILL_HEIGHT: f32 = 34.0;

pub struct Shell {
    frame: Rc<PageFrame>,
    host: Rc<dyn PageHost>,
    tabs: Vec<TabInfo>,
    active: usize,
    engine: SharedString,
    glass: Rc<RefCell<GlassLayer>>,
}

impl Shell {
    pub fn new(
        frame: Rc<PageFrame>,
        host: Rc<dyn PageHost>,
        tabs: Vec<TabInfo>,
        engine: impl Into<SharedString>,
    ) -> Self {
        Self {
            frame,
            host,
            tabs,
            active: 0,
            engine: engine.into(),
            glass: Rc::default(),
        }
    }
}

/// Le verre d'une pastille : à mettre en premier enfant d'un élément
/// `relative`, il en prend toute la forme et se peint sous son texte.
fn glass_under(layer: &Rc<RefCell<GlassLayer>>, radius: f32) -> impl IntoElement {
    let layer = layer.clone();
    canvas(
        |_bounds, _window, _cx| {},
        move |bounds: Bounds<Pixels>, _state, window: &mut Window, _cx: &mut App| {
            layer
                .borrow_mut()
                .paint_glass(bounds, px(radius), glass::BUTTON, px(0.), window);
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

impl Render for Shell {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let frame = self.frame.clone();
        let host = self.host.clone();
        let current_url = self
            .tabs
            .get(self.active)
            .map(|tab| tab.url.clone())
            .unwrap_or_default();

        // Le décor, sous toute l'interface : il laisse la page à découvert
        // (un trou transparent, sous lequel se trouve la fenêtre native du
        // moteur) et en arrondit les coins.
        let backdrop = {
            let layer = self.glass.clone();
            canvas(
                |_bounds, _window, _cx| {},
                move |_bounds, _state, window: &mut Window, _cx: &mut App| {
                    let view = window.viewport_size();
                    let hole = Bounds::new(
                        point(px(SIDEBAR_WIDTH), px(TITLE_HEIGHT)),
                        size(
                            view.width - px(SIDEBAR_WIDTH + GUTTER),
                            view.height - px(TITLE_HEIGHT + GUTTER),
                        ),
                    );
                    layer
                        .borrow_mut()
                        .paint_backdrop(Some(hole), px(PAGE_RADIUS), window);
                },
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full()
        };

        let caption_button = |id: &'static str, glyph: &'static str, area: WindowControlArea| {
            div()
                .id(id)
                .w(px(44.))
                .h_full()
                .flex()
                .items_center()
                .justify_center()
                .text_color(rgb(TEXT_DIM))
                .hover(|style| style.bg(rgba(HOVER)).text_color(rgb(TEXT)))
                .window_control_area(area)
                .child(glyph)
        };

        let titlebar = div()
            .h(px(TITLE_HEIGHT))
            .w_full()
            .flex()
            .flex_row()
            .items_center()
            .child(
                div()
                    .flex_1()
                    .h_full()
                    .flex()
                    .items_center()
                    .pl(px(16.))
                    .gap(px(8.))
                    .window_control_area(WindowControlArea::Drag)
                    .child(div().size(px(10.)).rounded_full().bg(rgb(ACCENT)))
                    .child(div().text_color(rgb(TEXT)).child("Vela"))
                    .child(
                        div()
                            .text_color(rgb(TEXT_DIM))
                            .text_size(px(11.))
                            .child(self.engine.clone()),
                    ),
            )
            .child(caption_button("min", "\u{2013}", WindowControlArea::Min))
            .child(caption_button("max", "\u{25A1}", WindowControlArea::Max))
            .child(caption_button("close", "\u{2715}", WindowControlArea::Close));

        // La barre d'adresse : une capsule de verre.
        let address = div()
            .relative()
            .mx(px(10.))
            .mb(px(14.))
            .h(px(PILL_HEIGHT))
            .child(glass_under(&self.glass, PILL_HEIGHT / 2.0))
            .child(
                div()
                    .relative()
                    .size_full()
                    .px(px(14.))
                    .flex()
                    .items_center()
                    .text_color(rgb(TEXT))
                    .child(div().truncate().child(current_url)),
            );

        let mut list = div().flex().flex_col().gap(px(4.)).px(px(10.));
        for (index, tab) in self.tabs.iter().enumerate() {
            let active = index == self.active;
            list = list.child(
                div()
                    .id(("tab", index))
                    .relative()
                    .h(px(PILL_HEIGHT))
                    .rounded_full()
                    .cursor_pointer()
                    .text_color(rgb(if active { TEXT } else { TEXT_DIM }))
                    // L'onglet actif est une capsule de verre ; les autres
                    // s'éclairent au survol.
                    .when(active, |row| {
                        row.child(glass_under(&self.glass, PILL_HEIGHT / 2.0))
                    })
                    .when(!active, |row| row.hover(|style| style.bg(rgba(HOVER))))
                    .on_click(cx.listener(move |this, _event, _window, cx| {
                        this.active = index;
                        this.host.select(index);
                        cx.notify();
                    }))
                    .child(
                        div()
                            .relative()
                            .size_full()
                            .px(px(14.))
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .child(div().size(px(8.)).rounded_full().bg(if active {
                                rgba(0xa9c8ffff)
                            } else {
                                rgba(0xffffff40)
                            }))
                            .child(tab.label.clone()),
                    ),
            );
        }

        let sidebar = div()
            .w(px(SIDEBAR_WIDTH))
            .h_full()
            .flex()
            .flex_col()
            .child(address)
            .child(
                div()
                    .px(px(24.))
                    .pb(px(8.))
                    .text_size(px(11.))
                    .text_color(rgb(TEXT_DIM))
                    .child("ONGLETS"),
            )
            .child(list);

        // La page : rien n'est peint ici, on ne fait que dire au cadre natif
        // où se mettre.
        let hole = canvas(
            move |bounds: Bounds<Pixels>, window: &mut Window, _cx: &mut App| {
                let scale = window.scale_factor();
                let rect = FrameRect {
                    x: (f32::from(bounds.origin.x) * scale).round() as i32,
                    y: (f32::from(bounds.origin.y) * scale).round() as i32,
                    width: (f32::from(bounds.size.width) * scale).round() as i32,
                    height: (f32::from(bounds.size.height) * scale).round() as i32,
                };
                if frame.set_bounds(rect, 0) {
                    host.resize(rect.width, rect.height);
                }
            },
            |_bounds, _state, _window, _cx| {},
        )
        .size_full();

        let page = div()
            .flex_1()
            .h_full()
            .pr(px(GUTTER))
            .pb(px(GUTTER))
            .child(hole);

        div()
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .text_color(rgb(TEXT))
            .text_size(px(13.))
            .font_family("Segoe UI")
            .child(backdrop)
            .child(titlebar)
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_row()
                    .child(sidebar)
                    .child(page),
            )
    }
}

/// Les options de la fenêtre principale : sans barre de titre système.
pub fn window_options(cx: &App) -> WindowOptions {
    let bounds = Bounds::centered(None, gpui::size(px(1360.), px(860.)), cx);
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        titlebar: Some(TitlebarOptions {
            title: Some("Vela".into()),
            appears_transparent: true,
            traffic_light_position: None,
        }),
        // Jamais montrée à la création : gpui la montre à son activation, une
        // fois l'interface construite. Montrée avant, sa surface est encore
        // vide (transparente) et on voit le bureau à travers. En arrière-plan,
        // c'est `prepare_window` qui la montre.
        show: false,
        focus: !dev_background(),
        // Plus petite, la barre latérale ne laisserait plus rien à la page.
        // (un quart d'un écran de 1366 × 768 reste possible)
        window_min_size: Some(gpui::size(px(480.), px(360.))),
        ..Default::default()
    }
}

/// `VELA_DEV_BACKGROUND=1` : pour les essais, la fenêtre s'ouvre hors de
/// l'écran et sans prendre le focus, pour ne pas déranger qui travaille sur
/// la machine (l'équivalent d'`ORBIT_DEV_BACKGROUND` chez Orbit).
pub fn dev_background() -> bool {
    std::env::var("VELA_DEV_BACKGROUND").is_ok_and(|value| value == "1")
}

/// À appeler à la création de la fenêtre : rend son HWND et, en mode
/// arrière-plan, la montre hors écran sans l'activer.
pub fn prepare_window(window: &Window) -> isize {
    let hwnd = hwnd_of(window);
    if dev_background() {
        use windows::Win32::{
            Foundation::HWND,
            UI::WindowsAndMessaging::{
                SetWindowPos, HWND_BOTTOM, SWP_NOACTIVATE, SWP_SHOWWINDOW,
            },
        };
        unsafe {
            let _ = SetWindowPos(
                HWND(hwnd as *mut _),
                Some(HWND_BOTTOM),
                -4000,
                100,
                1376,
                869,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
        }
    }
    hwnd
}

/// À appeler une fois la fenêtre ouverte : quitte à sa fermeture, et la met
/// au premier plan sauf en mode arrière-plan.
pub fn after_open(cx: &mut App) {
    quit_when_closed(cx);
    if !dev_background() {
        cx.activate(true);
        // La fenêtre est créée cachée : on l'affiche maintenant que l'interface existe.
        for handle in cx.windows() {
            let _ = handle.update(cx, |_, window, _| window.activate_window());
        }
    }
}

/// Quitte l'application quand sa dernière fenêtre est fermée.
pub fn quit_when_closed(cx: &mut App) {
    cx.on_window_closed(|cx| {
        if cx.windows().is_empty() {
            cx.quit();
        }
    })
    .detach();
}

/// Le HWND de la fenêtre gpui.
pub fn hwnd_of(window: &Window) -> isize {
    let handle = HasWindowHandle::window_handle(window).expect("handle de fenêtre");
    match handle.as_raw() {
        RawWindowHandle::Win32(handle) => handle.hwnd.get(),
        other => panic!("fenêtre inattendue : {other:?}"),
    }
}
