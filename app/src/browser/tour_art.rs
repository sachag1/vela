//! Les petits dessins animés du tour : chacun montre un geste en quelques
//! formes, dessinées ici, sans image ni page distante.
//!
//! Un dessin ne dépend que du temps écoulé depuis l'arrivée de l'étape. Il
//! joue sa boucle trois fois puis se pose sur l'image qui montre le résultat.
//! Si Windows demande de ne pas animer, il montre tout de suite cette image.

use gpui::{div, prelude::*, px, rgb, AnyElement, Div, FontWeight, Hsla};

use super::{bezier, motion};
use crate::{dev::t, settings::th, tour::Art};

pub(super) const WIDTH: f32 = 296.0;
pub(super) const HEIGHT: f32 = 124.0;
const LOOPS: f32 = 3.0;

/// L'encre des dessins : la couleur du texte du thème, plus ou moins légère.
fn ink(alpha: f32) -> Hsla {
    Hsla::from(rgb(th().text)).opacity(alpha.clamp(0.0, 1.0))
}

/// Un bloc posé à cet endroit du dessin.
fn block(x: f32, y: f32, w: f32, h: f32, radius: f32, alpha: f32) -> Div {
    div().absolute().left(px(x)).top(px(y)).w(px(w.max(0.0))).h(px(h.max(0.0))).rounded(px(radius)).bg(ink(alpha))
}

/// De 0 à 1 entre ces deux instants, avec une arrivée douce.
fn span(time: f32, from: f32, to: f32) -> f32 {
    bezier(motion::OUT_QUINT, ((time - from) / (to - from)).clamp(0.0, 1.0))
}

fn mix(from: f32, to: f32, progress: f32) -> f32 {
    from + (to - from) * progress
}

/// Une touche du clavier.
pub(super) fn keycap(label: &str, pressed: f32) -> Div {
    div()
        .h(px(22.))
        .min_w(px(22.))
        .px(px(7.))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .rounded(px(6.))
        .border_1()
        .border_color(ink(0.16 + 0.3 * pressed))
        .bg(ink(0.05 + 0.2 * pressed))
        .text_size(px(11.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(ink(0.72 + 0.28 * pressed))
        .child(label.to_string())
}

/// Le nom d'une touche dans la langue de l'interface.
pub(super) fn key_label(key: &'static str) -> &'static str {
    match key {
        "Maj" => t("Maj", "Shift"),
        other => other,
    }
}

/// Des touches côte à côte, enfoncées ensemble.
fn keys(x: f32, y: f32, labels: &[&'static str], pressed: f32) -> Div {
    let mut row = div().absolute().left(px(x)).top(px(y)).flex().items_center().gap(px(5.));
    for label in labels {
        row = row.child(keycap(key_label(label), pressed));
    }
    row
}

/// Le pointeur : un point clair, cerclé.
fn pointer(x: f32, y: f32, alpha: f32) -> Div {
    div()
        .absolute()
        .left(px(x - 7.))
        .top(px(y - 7.))
        .size(px(14.))
        .rounded(px(7.))
        .bg(ink(0.2 * alpha))
        .child(div().absolute().left(px(3.)).top(px(3.)).size(px(8.)).rounded(px(4.)).bg(ink(0.95 * alpha)))
}

/// Combien de temps dure une boucle de ce dessin, et l'instant de l'image
/// qui montre le résultat.
fn timing(art: Art) -> (f32, f32) {
    match art {
        Art::Sidebar => (4.4, 2.2),
        Art::NewTab => (4.2, 2.6),
        Art::Pin => (4.2, 2.4),
        Art::Tidy => (4.8, 2.8),
        Art::Retouch => (4.6, 1.3),
        Art::FloatingVideo => (4.6, 2.8),
        Art::Overview => (4.4, 2.4),
        Art::PageSearch => (4.4, 2.6),
    }
}

/// Le dessin `clock` secondes après l'arrivée de l'étape, et s'il bouge
/// encore (il faut alors une image de plus).
pub(super) fn draw(art: Art, clock: f32) -> (AnyElement, bool) {
    let (period, rest) = timing(art);
    let end = LOOPS * period + rest;
    let moving = !motion::reduced() && clock < end;
    let time = if !moving {
        rest
    } else if clock < LOOPS * period {
        clock % period
    } else {
        clock - LOOPS * period
    };
    let frame = div()
        .relative()
        .w(px(WIDTH))
        .h(px(HEIGHT))
        .flex_none()
        .rounded(px(10.))
        .bg(ink(0.045))
        .border_1()
        .border_color(ink(0.07))
        .overflow_hidden();
    let drawn = match art {
        Art::Sidebar => sidebar(frame, time),
        Art::NewTab => new_tab(frame, time),
        Art::Pin => pin(frame, time),
        Art::Tidy => tidy(frame, time),
        Art::Retouch => retouch(frame, time),
        Art::FloatingVideo => floating_video(frame, time),
        Art::Overview => overview(frame, time),
        Art::PageSearch => page_search(frame, time),
    };
    (drawn.into_any_element(), moving)
}

/// Le pointeur gagne le bord gauche, la barre latérale glisse dans la page.
fn sidebar(frame: Div, time: f32) -> Div {
    let open = span(time, 0.95, 1.4) - span(time, 3.3, 3.7);
    let travel = span(time, 0.2, 1.0) - span(time, 3.1, 3.9);
    let width = 96.0;
    let left = -width + width * open;
    let mut panel = div()
        .absolute()
        .left(px(left))
        .top(px(0.))
        .w(px(width))
        .h(px(HEIGHT))
        .bg(ink(0.07))
        .border_r_1()
        .border_color(ink(0.1));
    for row in 0..4 {
        let y = 14.0 + row as f32 * 20.0;
        panel = panel
            .child(block(8.0, y, width - 16.0, 14.0, 7.0, if row == 0 { 0.16 } else { 0.0 }))
            .child(block(14.0, y + 3.5, 7.0, 7.0, 2.0, 0.34))
            .child(block(27.0, y + 4.5, 34.0 + ((row * 13) % 22) as f32, 5.0, 2.5, if row == 0 { 0.6 } else { 0.26 }));
    }
    frame
        // La page : un titre et quelques lignes.
        .child(block(128.0, 22.0, 96.0, 9.0, 4.5, 0.2))
        .child(block(128.0, 44.0, 140.0, 5.0, 2.5, 0.1))
        .child(block(128.0, 56.0, 126.0, 5.0, 2.5, 0.1))
        .child(block(128.0, 68.0, 134.0, 5.0, 2.5, 0.1))
        .child(block(128.0, 80.0, 82.0, 5.0, 2.5, 0.1))
        .child(panel)
        .child(pointer(mix(196.0, 5.0, travel), mix(86.0, 64.0, travel), 1.0))
}

/// Ctrl+T : la barre de commande arrive, on tape, les résultats suivent.
fn new_tab(frame: Div, time: f32) -> Div {
    let leave = 1.0 - span(time, 3.5, 3.9);
    let pressed = (span(time, 0.25, 0.4) - span(time, 0.7, 0.95)).max(0.0);
    let arrive = span(time, 0.55, 0.95);
    let typed = span(time, 1.15, 1.8);
    let (x, y, w) = (36.0, 14.0 + (1.0 - arrive) * 6.0, 224.0);
    let mut bar = div()
        .absolute()
        .left(px(x))
        .top(px(y))
        .w(px(w))
        .rounded(px(9.))
        .bg(ink(0.09))
        .border_1()
        .border_color(ink(0.12))
        .opacity(arrive * leave)
        .flex()
        .flex_col()
        .child(
            div()
                .h(px(24.))
                .px(px(10.))
                .flex()
                .items_center()
                .gap(px(3.))
                .child(div().h(px(6.)).w(px(62.0 * typed)).rounded(px(3.)).bg(ink(0.7)))
                .child(div().h(px(11.)).w(px(1.5)).bg(ink(0.8))),
        );
    for row in 0..2 {
        let shown = span(time, 1.5 + row as f32 * 0.14, 1.85 + row as f32 * 0.14);
        bar = bar.child(
            div()
                .h(px(18.0 * shown))
                .px(px(10.))
                .opacity(shown)
                .flex()
                .items_center()
                .gap(px(7.))
                .overflow_hidden()
                .child(div().size(px(7.)).rounded(px(2.)).bg(ink(0.34)))
                .child(div().h(px(5.)).w(px(if row == 0 { 110.0 } else { 78.0 })).rounded(px(2.5)).bg(ink(if row == 0 { 0.42 } else { 0.22 }))),
        );
    }
    frame.child(bar).child(keys(113.0, 92.0, &["Ctrl", "T"], pressed))
}

/// Ctrl+D : l'onglet monte parmi les épinglés, les autres lui font place.
fn pin(frame: Div, time: f32) -> Div {
    let pressed = (span(time, 0.3, 0.45) - span(time, 0.75, 1.0)).max(0.0);
    let lift = span(time, 0.8, 1.45) - span(time, 3.5, 3.9);
    let (x, w, pitch) = (22.0, 150.0, 22.0);
    let row = |y: f32, strong: bool, mark: bool| {
        div()
            .absolute()
            .left(px(x))
            .top(px(y))
            .w(px(w))
            .h(px(17.))
            .rounded(px(8.5))
            .bg(ink(if strong { 0.17 } else { 0.06 }))
            .child(block(8.0, 5.0, 7.0, 7.0, 2.0, if strong { 0.6 } else { 0.3 }))
            .child(block(22.0, 6.0, if mark { 70.0 } else { 54.0 }, 5.0, 2.5, if strong { 0.62 } else { 0.24 }))
    };
    let top = 12.0;
    frame
        // Un onglet déjà épinglé, le trait, puis les onglets ordinaires.
        .child(row(top, false, true))
        .child(block(x + 4.0, top + pitch + 1.0 + pitch * lift, w - 8.0, 1.0, 0.5, 0.14))
        .child(row(top + pitch + 8.0 + pitch * lift, false, false))
        .child(row(top + 2.0 * pitch + 8.0 + pitch * lift, false, true))
        .child(row(mix(top + 3.0 * pitch + 8.0, top + pitch - 2.0, lift), true, false))
        .child(keys(202.0, 51.0, &["Ctrl", "D"], pressed))
}

/// Des onglets en vrac se regroupent par sujet.
fn tidy(frame: Div, time: f32) -> Div {
    let sorted = span(time, 0.9, 1.8) - span(time, 4.0, 4.5);
    let (x, w) = (73.0, 150.0);
    // Dans quel groupe va chaque ligne, et à quel rang elle y arrive.
    let groups = [0usize, 1, 0, 1, 1, 0];
    let mut seen = [0usize; 2];
    let mut drawn = frame;
    for (rank, group) in groups.into_iter().enumerate() {
        let place = seen[group];
        seen[group] += 1;
        let from = 22.0 + rank as f32 * 14.0;
        let to = if group == 0 { 20.0 + place as f32 * 13.0 } else { 78.0 + place as f32 * 13.0 };
        let y = mix(from, to, sorted);
        drawn = drawn
            .child(block(x, y, w, 10.0, 5.0, 0.07))
            .child(if group == 0 {
                block(x + 6.0, y + 2.5, 5.0, 5.0, 2.5, 0.75)
            } else {
                block(x + 6.0, y + 2.5, 5.0, 5.0, 1.0, 0.32)
            })
            .child(block(x + 17.0, y + 3.0, 50.0 + ((rank * 29) % 44) as f32, 4.0, 2.0, 0.26));
    }
    drawn
        .child(block(x, 8.0, 44.0, 5.0, 2.5, 0.5 * sorted))
        .child(block(x, 66.0, 58.0, 5.0, 2.5, 0.5 * sorted))
}

/// Un bandeau gênant est désigné, puis disparaît : la page se resserre.
fn retouch(frame: Div, time: f32) -> Div {
    let back = span(time, 3.9, 4.3);
    let travel = span(time, 0.2, 0.8) - back;
    let aimed = span(time, 0.7, 0.95) - back;
    let gone = span(time, 1.5, 1.85) - back;
    let closed = span(time, 1.7, 2.2) - back;
    let rise = 38.0 * closed;
    frame
        .child(block(20.0, 14.0, 104.0, 8.0, 4.0, 0.22))
        .child(
            div()
                .absolute()
                .left(px(20.))
                .top(px(32.))
                .w(px(256.))
                .h(px(30.))
                .rounded(px(6.))
                .bg(ink(0.13))
                .border_1()
                .border_color(ink(0.75 * aimed))
                .opacity(1.0 - gone)
                .child(block(10.0, 9.0, 70.0, 5.0, 2.5, 0.4))
                .child(block(10.0, 18.0, 120.0, 4.0, 2.0, 0.2))
                .child(block(196.0, 8.0, 48.0, 13.0, 6.5, 0.3)),
        )
        .child(block(20.0, 72.0 - rise, 256.0, 5.0, 2.5, 0.11))
        .child(block(20.0, 84.0 - rise, 236.0, 5.0, 2.5, 0.11))
        .child(block(20.0, 96.0 - rise, 248.0, 5.0, 2.5, 0.11))
        .child(block(20.0, 108.0 - rise, 150.0, 5.0, 2.5, 0.11))
        .child(block(20.0, 120.0 - rise, 220.0, 5.0, 2.5, 0.11 * closed))
        .child(pointer(mix(214.0, 150.0, travel), mix(100.0, 48.0, travel), 1.0 - gone))
}

/// La vidéo quitte sa page et reste dans un coin quand on change d'onglet.
fn floating_video(frame: Div, time: f32) -> Div {
    let back = span(time, 3.9, 4.3);
    let out = span(time, 0.8, 1.45) - back;
    let swap = span(time, 1.7, 2.1) - back;
    let (x, y) = (mix(20.0, 190.0, out), mix(14.0, 62.0, out));
    let (w, h) = (mix(150.0, 92.0, out), mix(84.0, 52.0, out));
    frame
        // La page de la vidéo, puis une autre page à sa place.
        .child(block(182.0, 16.0, 92.0, 7.0, 3.5, 0.2 * (1.0 - swap)))
        .child(block(182.0, 32.0, 80.0, 5.0, 2.5, 0.1 * (1.0 - swap)))
        .child(block(182.0, 43.0, 94.0, 5.0, 2.5, 0.1 * (1.0 - swap)))
        .child(block(20.0, 16.0, 120.0, 8.0, 4.0, 0.22 * swap))
        .child(block(20.0, 36.0, 232.0, 5.0, 2.5, 0.1 * swap))
        .child(block(20.0, 48.0, 150.0, 5.0, 2.5, 0.1 * swap))
        .child(block(20.0, 60.0, 140.0, 5.0, 2.5, 0.1 * swap))
        .child(block(20.0, 72.0, 156.0, 5.0, 2.5, 0.1 * swap))
        .child(block(20.0, 84.0, 118.0, 5.0, 2.5, 0.1 * swap))
        .child(
            div()
                .absolute()
                .left(px(x))
                .top(px(y))
                .w(px(w))
                .h(px(h))
                .rounded(px(7.))
                .bg(rgb(th().panel))
                .child(
                    div()
                        .size_full()
                        .rounded(px(7.))
                        .bg(ink(0.16))
                        .border_1()
                        .border_color(ink(0.12 + 0.3 * out))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(div().size(px(16.)).rounded(px(8.)).bg(ink(0.7))),
                ),
        )
}

/// La page recule, et tous les onglets apparaissent côte à côte.
fn overview(frame: Div, time: f32) -> Div {
    let back = span(time, 3.7, 4.1);
    let (cell_w, cell_h, gap) = (84.0, 46.0, 10.0);
    let mut drawn = frame;
    for cell in 0..6 {
        let (column, line) = ((cell % 3) as f32, (cell / 3) as f32);
        let (x, y) = (12.0 + column * (cell_w + gap), 11.0 + line * (cell_h + gap));
        if cell == 0 {
            // La page qu'on regardait : elle part de toute la place.
            let shrink = span(time, 0.6, 1.3) - back;
            let (w, h) = (mix(WIDTH - 16.0, cell_w, shrink), mix(HEIGHT - 16.0, cell_h, shrink));
            drawn = drawn.child(
                div()
                    .absolute()
                    .left(px(mix(8.0, x, shrink)))
                    .top(px(mix(8.0, y, shrink)))
                    .w(px(w))
                    .h(px(h))
                    .rounded(px(6.))
                    .bg(ink(0.1))
                    .border_1()
                    .border_color(ink(0.5 * shrink))
                    .child(block(w * 0.1, h * 0.18, w * 0.42, (h * 0.09).max(3.0), 2.0, 0.3))
                    .child(block(w * 0.1, h * 0.42, w * 0.74, (h * 0.06).max(2.5), 1.5, 0.14))
                    .child(block(w * 0.1, h * 0.58, w * 0.6, (h * 0.06).max(2.5), 1.5, 0.14)),
            );
        } else {
            let late = 0.85 + cell as f32 * 0.07;
            let shown = span(time, late, late + 0.4) - back;
            drawn = drawn.child(
                div()
                    .absolute()
                    .left(px(x))
                    .top(px(y + (1.0 - shown) * 5.0))
                    .w(px(cell_w))
                    .h(px(cell_h))
                    .rounded(px(6.))
                    .bg(ink(0.08))
                    .opacity(shown)
                    .child(block(8.0, 9.0, 30.0 + ((cell * 17) % 26) as f32, 4.0, 2.0, 0.3))
                    .child(block(8.0, 20.0, 62.0, 3.0, 1.5, 0.14))
                    .child(block(8.0, 28.0, 46.0, 3.0, 1.5, 0.14)),
            );
        }
    }
    drawn
}

/// On tape un mot : la barre retrouve la page qui le contenait.
fn page_search(frame: Div, time: f32) -> Div {
    let leave = 1.0 - span(time, 3.7, 4.1);
    let typed = span(time, 0.4, 1.1);
    let word = 46.0;
    let mut bar = div()
        .absolute()
        .left(px(28.))
        .top(px(12.))
        .w(px(240.))
        .rounded(px(9.))
        .bg(ink(0.09))
        .border_1()
        .border_color(ink(0.12))
        .opacity(leave)
        .flex()
        .flex_col()
        .child(
            div()
                .h(px(24.))
                .px(px(10.))
                .flex()
                .items_center()
                .gap(px(3.))
                .child(div().h(px(6.)).w(px(word * typed)).rounded(px(3.)).bg(ink(0.8)))
                .child(div().h(px(11.)).w(px(1.5)).bg(ink(0.8))),
        );
    for row in 0..2 {
        let shown = span(time, 1.2 + row as f32 * 0.16, 1.6 + row as f32 * 0.16);
        let before = if row == 0 { 38.0 } else { 74.0 };
        bar = bar.child(
            div()
                .h(px(34.0 * shown))
                .px(px(10.))
                .opacity(shown)
                .overflow_hidden()
                .flex()
                .flex_col()
                .justify_center()
                .gap(px(6.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(7.))
                        .child(div().size(px(7.)).rounded(px(2.)).bg(ink(0.34)))
                        .child(div().h(px(5.)).w(px(if row == 0 { 96.0 } else { 70.0 })).rounded(px(2.5)).bg(ink(0.4))),
                )
                .child(
                    // L'extrait : le mot tapé y ressort.
                    div()
                        .pl(px(14.))
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .child(div().h(px(4.)).w(px(before)).rounded(px(2.)).bg(ink(0.16)))
                        .child(div().h(px(6.)).w(px(word)).rounded(px(3.)).bg(ink(0.8)))
                        .child(div().h(px(4.)).w(px(100.0 - before)).rounded(px(2.)).bg(ink(0.16))),
                ),
        );
    }
    frame.child(bar)
}
