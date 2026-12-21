//! Un texte sur une seule ligne, coupé par « … » à la largeur qu'on lui donne.
//!
//! gpui sait déjà le faire de deux façons, chacune avec son défaut :
//! `line_clamp(1)` prépare un retour à la ligne, et un titre en hébreu à peine
//! trop large en ressort lettres à l'envers ; `whitespace_nowrap` garde la
//! toute première mesure du texte, et les « … » n'arrivent jamais. Ici la
//! coupe se fait au moment de peindre, quand la largeur est connue pour de bon.

use gpui::{
    point, px, size, App, AvailableSpace, Bounds, Element, ElementId, GlobalElementId, InspectorElementId, IntoElement,
    LayoutId, Pixels, ShapedLine, SharedString, Style, TextAlign, TextStyle, Window,
};

pub struct OneLine {
    text: SharedString,
}

/// `text` sur une ligne. La taille, la couleur et la graisse sont celles du parent.
pub fn one_line(text: impl Into<SharedString>) -> OneLine {
    let text = text.into();
    // Une ligne, même si le titre d'une page en contient plusieurs.
    let text = if text.contains(['\n', '\r']) { text.replace(['\n', '\r'], " ").into() } else { text };
    OneLine { text }
}

fn shape(text: SharedString, style: &TextStyle, font_size: Pixels, window: &Window) -> ShapedLine {
    let run = style.to_run(text.len());
    window.text_system().shape_line(text, font_size, &[run], None)
}

/// La ligne entière si elle tient, sinon coupée. gpui estime la coupe lettre
/// par lettre ; le dessin réel peut dépasser un peu, on resserre alors.
fn fit(text: &SharedString, width: Pixels, style: &TextStyle, font_size: Pixels, window: &Window, cx: &App) -> ShapedLine {
    let mut line = shape(text.clone(), style, font_size, window);
    let mut room = width;
    for _ in 0..4 {
        let excess = line.width - width;
        if excess <= px(0.5) || room <= px(0.) {
            break;
        }
        let mut runs = vec![style.to_run(text.len())];
        let cut = cx.text_system().line_wrapper(style.font(), font_size).truncate_line(text.clone(), room, "…", &mut runs);
        line = window.text_system().shape_line(cut, font_size, &runs, None);
        room -= (line.width - width).max(px(0.)) + px(1.);
    }
    line
}

impl Element for OneLine {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, window: &mut Window, _: &mut App) -> (LayoutId, ()) {
        let style = window.text_style();
        let font_size = style.font_size.to_pixels(window.rem_size());
        let line_height = style.line_height.to_pixels(font_size.into(), window.rem_size());
        let natural = shape(self.text.clone(), &style, font_size, window).width.ceil();
        let id = window.request_measured_layout(Style::default(), move |known, available, _, _| {
            let width = known.width.unwrap_or(match available.width {
                AvailableSpace::Definite(room) => natural.min(room),
                _ => natural,
            });
            size(width, line_height)
        });
        (id, ())
    }

    fn prepaint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, _: Bounds<Pixels>, _: &mut (), _: &mut Window, _: &mut App) {}

    fn paint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, bounds: Bounds<Pixels>, _: &mut (), _: &mut (), window: &mut Window, cx: &mut App) {
        let style = window.text_style();
        let font_size = style.font_size.to_pixels(window.rem_size());
        // (pas la hauteur de la case, arrondie : le texte descendrait d'un pixel)
        let line_height = style.line_height.to_pixels(font_size.into(), window.rem_size());
        let line = fit(&self.text, bounds.size.width, &style, font_size, window, cx);
        let spare = (bounds.size.width - line.width).max(px(0.));
        let shift = match style.text_align {
            TextAlign::Left => px(0.),
            TextAlign::Center => spare / 2.,
            TextAlign::Right => spare,
        };
        let _ = line.paint(bounds.origin + point(shift, px(0.)), line_height, window, cx);
    }
}

impl IntoElement for OneLine {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}
