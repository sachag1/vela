//! La matière des boutons et des panneaux. Les thèmes d'origine : un voile
//! blanc et une ombre. Horizon : du verre de nuit presque noir, dont le bord
//! est un fil de lumière tourné vers la souris (`Window::paint_glass`), et
//! l'ambre gardé pour l'action principale.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Instant;

use gpui::{canvas, point, prelude::*, px, rgba, size, AnyElement, BoxShadow, Bounds, Glass, Hsla, MouseDownEvent, MouseMoveEvent, Pixels, Point, SharedString, Window};

use super::motion;
use crate::settings::{th, Night};

/// Le temps que met le fil de lumière à rejoindre la souris, puis à revenir.
const FOLLOW: f32 = 0.075;
/// La lueur va d'un choix à l'autre : même durée et même courbe que le site.
const SLIDE: f32 = 0.42;
/// Le petit lever de soleil d'un clic sur l'action principale.
const DAWN: f32 = 0.9;
/// La lumière touche aussi les boutons voisins de la souris.
const NEAR: f32 = 44.;

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Soft,
    Chosen,
    Main,
}

/// Un panneau posé par-dessus la page : une ombre, et un fil de lumière en haut.
pub(super) fn raised<E: Styled + ParentElement>(mut panel: E) -> E {
    let Some(night) = &th().night else {
        return panel.shadow_lg();
    };
    let shape = (corner(&mut panel), border(&mut panel));
    panel
        .border_color(gpui::transparent_black())
        .shadow(vec![BoxShadow { color: Hsla::from(rgba(0x010207d9)), offset: point(px(0.), px(20.)), blur_radius: px(48.), spread_radius: px(-10.) }])
        .child(edge(night, 0, shape))
}

/// Une carte posée dans la colonne : le même fil de lumière, sans ombre.
/// `veil` : son fond dans les autres thèmes.
pub(super) fn card<E: Styled + ParentElement>(mut panel: E, veil: u32) -> E {
    let Some(night) = &th().night else {
        return panel.bg(rgba(veil));
    };
    let shape = (corner(&mut panel), border(&mut panel));
    panel.border_color(gpui::transparent_black()).child(edge(night, night.glass, shape))
}

/// Le bord d'un panneau, éclairé par en haut.
fn edge(night: &'static Night, fill: u32, (radius, border): (f32, Pixels)) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let width = f32::from(bounds.size.width);
            window.paint_glass(
                bounds,
                px(0.),
                Glass {
                    radius,
                    line: 1.,
                    light: [width * 0.5, 0.],
                    reach: (width * 0.62).max(f32::from(bounds.size.height) * 0.5),
                    fill: color(fill),
                    hot: color(night.panel_hot),
                    rim: color(night.panel_rim),
                    far: color(night.panel_far),
                    ..Default::default()
                },
            );
        },
    )
    .absolute()
    .inset(-border)
}

/// Un bouton ordinaire. `veil` : son voile dans les autres thèmes.
pub(super) fn soft<E: Styled + InteractiveElement + ParentElement>(mut button: E, veil: u32, over: u32) -> E {
    match &th().night {
        None => button.bg(rgba(veil)).hover(|style| style.bg(rgba(over))),
        Some(night) => {
            let shape = (corner(&mut button), border(&mut button));
            button.hover(|style| style.text_color(gpui::rgb(th().text))).child(glass(night, Kind::Soft, shape))
        }
    }
}

/// Un bouton discret : son texte s'éclaire sous la souris dans tous les thèmes.
pub(super) fn quiet<E: Styled + InteractiveElement + ParentElement>(button: E, veil: u32, over: u32) -> E {
    match &th().night {
        None => button.bg(rgba(veil)).hover(|style| style.bg(rgba(over)).text_color(gpui::rgb(th().text))),
        Some(_) => soft(button, veil, over),
    }
}

/// Le choix en cours parmi plusieurs.
pub(super) fn chosen<E: Styled + ParentElement>(mut button: E, veil: u32) -> E {
    match &th().night {
        None => button.bg(rgba(veil)),
        Some(night) => {
            let shape = (corner(&mut button), border(&mut button));
            button.child(glass(night, Kind::Chosen, shape))
        }
    }
}

/// L'action principale, une seule par panneau.
pub(super) fn main<E: Styled + InteractiveElement + ParentElement>(mut button: E, veil: u32, over: u32) -> E {
    match &th().night {
        None => button.bg(rgba(veil)).hover(|style| style.bg(rgba(over))),
        Some(night) => {
            let shape = (corner(&mut button), border(&mut button));
            button
                .text_color(gpui::rgb(night.lamp_text))
                .hover(|style| style.text_color(gpui::rgb(night.lamp_text_over)))
                .child(glass(night, Kind::Main, shape))
        }
    }
}

/// Un groupe en train d'être placé : où est son choix en cours, s'il en a un.
#[derive(Clone, Default)]
struct Place {
    spot: Rc<Cell<Option<(Bounds<Pixels>, f32)>>>,
    capsule: bool,
}

thread_local! {
    /// Le groupe de choix en train d'être placé : le choix en cours y note où il est.
    static GROUP: RefCell<Option<Place>> = const { RefCell::new(None) };
    /// La dernière action principale enfoncée, et quand.
    static PRESSED: RefCell<Option<(u64, Instant)>> = const { RefCell::new(None) };
}

/// Le rang d'un choix dans sa liste défilante : la lueur du groupe y passe avant lui.
pub(super) fn nth(index: usize) -> usize {
    index + usize::from(th().night.is_some())
}

/// Un groupe de choix : une seule lueur, qui glisse de l'un à l'autre.
/// `capsule` : les choix sont posés dans un même verre.
pub(super) fn group<E: Styled + ParentElement>(list: E, name: impl Into<SharedString>, capsule: bool, choices: Vec<AnyElement>) -> E {
    let Some(night) = &th().night else {
        return list.children(choices);
    };
    let name = name.into();
    list.child(
        canvas(
            move |_, _, _| {
                let place = Place { capsule, ..Default::default() };
                GROUP.with(|group| *group.borrow_mut() = Some(place.clone()));
                place
            },
            move |bounds, place: Place, window, _| {
                let Some((spot, radius)) = place.spot.get() else {
                    return;
                };
                if capsule {
                    let around = bounds.dilate(px(3.));
                    let width = f32::from(around.size.width);
                    window.paint_glass(
                        around,
                        px(0.),
                        Glass {
                            radius: radius + 3.,
                            line: 1.,
                            light: [width * 0.5, 0.],
                            reach: width * 0.7,
                            fill: color(night.glass),
                            hot: color(night.edge_hot),
                            rim: color(night.edge_rim),
                            far: color(night.edge_far),
                            ..Default::default()
                        },
                    );
                }
                let wanted = Bounds::new(spot.origin - bounds.origin, spot.size);
                let (now, moving) = window.with_global_id(name.into(), |id, window| {
                    window.with_element_state(id, |state: Option<Slide>, _| {
                        let mut slide = state.unwrap_or(Slide { from: wanted, to: wanted, start: None });
                        let (now, _) = slide.at();
                        if far_apart(slide.to, wanted) {
                            slide = Slide { from: now, to: wanted, start: (!motion::reduced()).then(Instant::now) };
                        }
                        (slide.at(), slide)
                    })
                });
                if moving {
                    window.request_animation_frame();
                }
                paint_choice(Bounds::new(bounds.origin + now.origin, now.size), radius, night, window);
            },
        )
        .absolute()
        .inset_0(),
    )
    .children(choices)
    .child(canvas(|_, _, _| GROUP.with(|group| *group.borrow_mut() = None), |_, _, _, _| {}).absolute().size_0())
}

struct Slide {
    from: Bounds<Pixels>,
    to: Bounds<Pixels>,
    start: Option<Instant>,
}

impl Slide {
    fn at(&self) -> (Bounds<Pixels>, bool) {
        let Some(start) = self.start else {
            return (self.to, false);
        };
        let done = start.elapsed().as_secs_f32() / motion::spec((SLIDE, [0.16, 1., 0.3, 1.])).0.max(0.001);
        if done >= 1. {
            return (self.to, false);
        }
        let step = 1. - (1. - done).powi(5);
        let mix = |from: Pixels, to: Pixels| from + (to - from) * step;
        (
            Bounds::new(
                point(mix(self.from.origin.x, self.to.origin.x), mix(self.from.origin.y, self.to.origin.y)),
                size(mix(self.from.size.width, self.to.size.width), mix(self.from.size.height, self.to.size.height)),
            ),
            true,
        )
    }
}

/// Le choix en cours : éclairé par en dessous, comme une ville sous l'horizon.
fn paint_choice(bounds: Bounds<Pixels>, radius: f32, night: &Night, window: &mut Window) {
    let (width, height) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
    // Pas d'anneau : la lumière ne tient que sur le bas, comme l'horizon.
    let glass = Glass {
        radius,
        line: 1.5,
        light: [width * 0.5, height],
        reach: width * 0.52,
        fill: color(night.glass_up),
        hot: color(night.choice_hot),
        rim: dimmed(color(night.choice_rim), 0.9),
        far: dimmed(color(night.choice_far), 0.25),
        below: color(night.choice_below),
        glow: color(night.choice_glow),
        ..Default::default()
    };
    window.paint_glass(bounds, px(18.), glass);
}

/// Ce qu'un bouton retient d'une image à l'autre.
#[derive(Clone, Copy)]
struct Touch {
    /// La place de la lumière, et sa force : 0 au repos, 1 sous la souris.
    light: Point<f32>,
    near: f32,
    last: Instant,
    pressed: Option<Instant>,
}

/// Le verre d'un bouton, posé sous son texte.
fn glass(night: &'static Night, kind: Kind, (radius, border): (f32, Pixels)) -> impl IntoElement {
    canvas(
        move |bounds, window, _| {
            let shared = kind == Kind::Chosen
                && GROUP.with(|group| group.borrow().as_ref().map(|place| place.spot.set(Some((bounds, radius)))).is_some());
            let place = GROUP.with(|group| group.borrow().clone());
            (shared, place, window.insert_hitbox(bounds, gpui::HitboxBehavior::Normal))
        },
        move |bounds, (shared, place, hitbox), window, _| {
            if shared {
                return;
            }
            // Sans choix en cours, pas de capsule : chaque bouton garde son verre.
            let grouped = place.is_some_and(|place| !place.capsule || place.spot.get().is_some());
            if kind == Kind::Chosen {
                return paint_choice(bounds, radius, night, window);
            }
            let (width, height) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
            let mouse = window.mouse_position() - bounds.origin;
            let mouse = point(f32::from(mouse.x), f32::from(mouse.y));
            let still = motion::reduced();
            let wanted = if hitbox.is_hovered(window) {
                1.
            } else if still || !window.is_window_hovered() || grouped || !visible(bounds, window) {
                0.
            } else {
                let away = (mouse.x - mouse.x.clamp(0., width)).hypot(mouse.y - mouse.y.clamp(0., height));
                (1. - away / NEAR).max(0.) * 0.7
            };
            let rest = point(width * 0.5, 0.);
            let (touch, moving) = window.with_global_id("glass".into(), |id, window| {
                let pressed = PRESSED.with(|pressed| pressed.borrow().as_ref().filter(|(which, _)| *which == named(id)).map(|(_, when)| *when));
                window.with_element_state(id, |state: Option<Touch>, _| {
                    let now = Instant::now();
                    let mut touch = state.unwrap_or(Touch { light: rest, near: 0., last: now, pressed: None });
                    let step = if still { 1. } else { 1. - (-(now - touch.last).as_secs_f32().min(0.05) / FOLLOW).exp() };
                    let goal = if wanted > 0. { mouse } else { rest };
                    touch.near += (wanted - touch.near) * step;
                    touch.light.x += (goal.x - touch.light.x) * step;
                    touch.light.y += (goal.y - touch.light.y) * step;
                    touch.last = now;
                    let left = (wanted - touch.near).abs() * 40. + (goal.x - touch.light.x).abs() + (goal.y - touch.light.y).abs();
                    if left < 0.4 {
                        touch.near = wanted;
                        touch.light = goal;
                    }
                    touch.pressed = pressed.filter(|when| !still && when.elapsed().as_secs_f32() < DAWN);
                    ((touch, left >= 0.4 || touch.pressed.is_some()), touch)
                })
            });
            if moving {
                window.request_animation_frame();
            }

            let view = window.current_view();
            let awake = touch.near > 0.;
            window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                if phase.bubble() && (awake || (!still && !grouped && bounds.dilate(px(NEAR)).contains(&event.position)) || bounds.contains(&event.position)) {
                    cx.notify(view);
                }
            });

            let main = kind == Kind::Main;
            let near = touch.near;
            if main && !still {
                let id = window.with_global_id("glass".into(), |id, _| named(id));
                window.on_mouse_event(move |_: &MouseDownEvent, phase, window, cx| {
                    if phase.bubble() && hitbox.is_hovered(window) {
                        PRESSED.with(|pressed| *pressed.borrow_mut() = Some((id, Instant::now())));
                        cx.notify(view);
                    }
                });
            }
            // Dans une capsule, un choix éteint n'a pas de verre à lui.
            if grouped && !main {
                if near > 0. {
                    window.paint_glass(
                        bounds,
                        px(0.),
                        Glass {
                            radius,
                            light: [touch.light.x, height],
                            reach: 46.,
                            inner: dimmed(color(night.edge_inner), near),
                            ..Default::default()
                        },
                    );
                }
                return;
            }
            let (hot, rim, far, inner, glow) = if main {
                (night.lamp_hot, night.lamp_rim, night.lamp_far, night.lamp_inner, night.lamp_glow)
            } else {
                (night.edge_hot, night.edge_rim, night.edge_far, night.edge_inner, night.edge_glow)
            };
            // Le filet ordinaire reste discret, et s'allume vraiment près de la souris.
            let lit = if main { 1. } else { 1. + 1.6 * near };
            window.paint_glass(
                bounds,
                px(20.),
                Glass {
                    radius,
                    line: if main { 1.5 } else { 1. + 0.4 * near },
                    light: [touch.light.x, touch.light.y],
                    reach: (width * 0.72).clamp(height * 1.25, 130.),
                    fill: color(night.glass),
                    hot: dimmed(color(hot), lit),
                    rim: dimmed(color(rim), lit),
                    far: color(far),
                    inner: dimmed(color(inner), if main { 0.45 + 0.55 * near } else { near }),
                    glow: dimmed(color(glow), if main { 0.6 + 0.4 * near } else { near }),
                    dawn: touch.pressed.map_or(0., |when| (when.elapsed().as_secs_f32() / DAWN).min(1.)),
                    ..Default::default()
                },
            );
        },
    )
    .absolute()
    .inset(-border)
}

/// Un nom court pour un élément, le temps d'un clic.
fn named(id: &gpui::GlobalElementId) -> u64 {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut hasher = DefaultHasher::new();
    id.hash(&mut hasher);
    hasher.finish()
}

/// Un défilement ne déplace pas la lueur : seuls comptent les vrais écarts.
fn far_apart(a: Bounds<Pixels>, b: Bounds<Pixels>) -> bool {
    [a.origin.x - b.origin.x, a.origin.y - b.origin.y, a.size.width - b.size.width, a.size.height - b.size.height]
        .iter()
        .any(|gap| f32::from(*gap).abs() > 0.5)
}

fn visible(bounds: Bounds<Pixels>, window: &Window) -> bool {
    window.content_mask().bounds.intersects(&bounds)
}

fn corner<E: Styled>(element: &mut E) -> f32 {
    match element.style().corner_radii.top_left {
        Some(gpui::AbsoluteLength::Pixels(radius)) => f32::from(radius),
        _ => 14.,
    }
}

fn border<E: Styled>(element: &mut E) -> Pixels {
    match element.style().border_widths.top {
        Some(gpui::AbsoluteLength::Pixels(width)) => width,
        _ => px(0.),
    }
}

fn color(value: u32) -> [f32; 4] {
    let color = rgba(value);
    [color.r, color.g, color.b, color.a]
}

fn dimmed([r, g, b, a]: [f32; 4], by: f32) -> [f32; 4] {
    [r, g, b, (a * by).min(1.)]
}
