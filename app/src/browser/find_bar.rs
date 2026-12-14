//! La recherche dans la page (Ctrl+F) : une petite barre flottante en haut à
//! droite, au-dessus de la page native (elle y découpe un trou).
//!
//! La recherche elle-même est celle du moteur (`ICoreWebView2Find`) : il met
//! en évidence les correspondances et compte ; le moteur rend les chiffres par
//! `Event::Found`.

use gpui::{
    div, point, prelude::*, px, rgb, rgba, size, AnyElement, Bounds, Context, Entity, Pixels, Size, Window,
};

use super::{Browser, ICONS, TOP_HEIGHT};
use crate::{
    dev::t,
    engine::Cmd,
    settings::th,
    text_input::{InputChanged, TextInput},
};

const BAR_WIDTH: f32 = 372.0;
const BAR_HEIGHT: f32 = 46.0;

pub(super) struct FindState {
    pub(super) open: bool,
    input: Entity<TextInput>,
    /// La correspondance courante (à partir de 1) et leur nombre.
    active: i32,
    total: i32,
}

impl FindState {
    pub fn new(window: &mut Window, cx: &mut Context<Browser>) -> Self {
        let input = cx.new(|cx| TextInput::new(("Rechercher dans la page", "Find in page"), cx));
        cx.subscribe_in(&input, window, |this, _, _: &InputChanged, _, cx| this.find_changed(cx)).detach();
        Self { open: false, input, active: 0, total: 0 }
    }
}

/// Le texte du compteur : « 3 sur 12 », ou « Aucun résultat ».
pub(super) fn counter_text(active: i32, total: i32, typed: bool) -> String {
    if !typed {
        String::new()
    } else if total <= 0 {
        t("Aucun résultat", "No results").to_string()
    } else {
        format!("{active} {} {total}", t("sur", "of"))
    }
}

impl Browser {
    /// `span` : les bords gauche et droit de la page active, quand deux pages
    /// sont côte à côte (sinon, toute la fenêtre).
    pub(super) fn find_bounds(view: Size<Pixels>, span: Option<(f32, f32)>) -> Bounds<Pixels> {
        let (from, to) = span.unwrap_or((0.0, f32::from(view.width)));
        let width = BAR_WIDTH.min(to - from - 24.0);
        Bounds::new(
            point(px((to - width - 18.0).round()), px(TOP_HEIGHT + 8.0)),
            size(px(width), px(BAR_HEIGHT)),
        )
    }

    /// La barre est-elle montrée ? (une autre fenêtre ouverte la masque : la
    /// page n'a qu'une seule découpe.)
    pub(super) fn find_visible(&self) -> bool {
        self.find.open
            && self.bar.is_none()
            && self.panel.is_none()
            && !self.downloads.open
            && !self.history_panel.open
            && !self.bookmarks_panel.open
            && !self.closed_panel.open
            && self.whats_new.is_none()
    }

    /// Ouvre la barre (ou redonne le clavier à son champ si elle l'est déjà),
    /// avec le dernier mot cherché, sélectionné.
    pub(super) fn open_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.active.is_none() {
            return;
        }
        self.capture_yield(cx);
        self.bar = None;
        self.panel = None;
        self.tab_menu = None;
        self.whats_new = None;
        self.downloads.open = false;
        self.history_panel.open = false;
        self.bookmarks_panel.open = false;
        self.closed_panel.open = false;
        self.find.open = true;
        let text = self.find.input.read(cx).text().to_string();
        self.find.input.update(cx, |input, cx| input.set_text(&text, true, cx));
        let input = self.find.input.clone();
        self.focus_field(&input, window, cx);
        if !text.is_empty() {
            self.find_changed(cx);
        }
        cx.notify();
    }

    pub(super) fn close_find(&mut self, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.find.open) {
            self.find.active = 0;
            self.find.total = 0;
            if let Some(id) = self.active {
                self.engine.send(Cmd::FindStop { id });
                self.engine.send(Cmd::Focus { id });
            }
            cx.notify();
        }
    }

    /// Le mot a changé : on cherche depuis le début.
    pub(super) fn find_changed(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.active else { return };
        if !self.find.open {
            return;
        }
        let text = self.find.input.read(cx).text().to_string();
        if text.is_empty() {
            self.find.active = 0;
            self.find.total = 0;
            self.engine.send(Cmd::FindStop { id });
        } else {
            self.engine.send(Cmd::Find { id, text, step: 0 });
        }
        cx.notify();
    }

    /// Suivant ou précédent (Entrée, F3, flèches de la barre).
    pub(super) fn find_step(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.find.open {
            return self.open_find(window, cx);
        }
        let Some(id) = self.active else { return };
        let text = self.find.input.read(cx).text().to_string();
        if !text.is_empty() && self.find.total != 0 {
            self.engine.send(Cmd::Find { id, text, step: if forward { 1 } else { -1 } });
        }
    }

    /// Les chiffres du moteur pour la page affichée.
    pub(super) fn find_found(&mut self, id: crate::engine::TabId, active: i32, total: i32, cx: &mut Context<Self>) {
        if self.active != Some(id) || !self.find.open {
            return;
        }
        if total < 0 {
            self.say(t("Recherche indisponible dans cette version du moteur", "Find is not available in this engine version"));
            return;
        }
        self.find.active = active;
        self.find.total = total;
        cx.notify();
    }

    /// Essais : `find:<mot>`, `find-next`, `find-prev`, `find-close`.
    pub(super) fn find_dev_action(&mut self, name: &str, argument: &str, window: &mut Window, cx: &mut Context<Self>) {
        match name {
            "find" => {
                self.find.input.update(cx, |input, cx| input.set_text(argument, false, cx));
                self.open_find(window, cx);
            }
            "find-next" => self.find_step(true, window, cx),
            "find-prev" => self.find_step(false, window, cx),
            "find-close" => self.close_find(cx),
            _ => {}
        }
    }

    // ---------- dessin ----------

    fn find_button(&self, id: &'static str, glyph: &'static str, cx: &mut Context<Self>, on: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static) -> AnyElement {
        div()
            .id(id)
            .size(px(28.))
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .rounded(px(8.))
            .font_family(ICONS)
            .text_size(px(11.))
            .text_color(rgb(th().dim))
            .cursor_pointer()
            .hover(|style| style.bg(rgba(th().hover)).text_color(rgb(th().text)))
            .on_click(cx.listener(move |this, _, window, cx| on(this, window, cx)))
            .child(glyph)
            .into_any_element()
    }

    pub(super) fn find_panel(&self, bounds: Bounds<Pixels>, cx: &mut Context<Self>) -> AnyElement {
        let typed = !self.find.input.read(cx).text().is_empty();
        let counter = counter_text(self.find.active, self.find.total, typed);
        div()
            .absolute()
            .left(bounds.origin.x)
            .top(bounds.origin.y)
            .w(bounds.size.width)
            .h(bounds.size.height)
            .rounded(px(15.))
            .bg(rgb(th().panel))
            .border_1()
            .border_color(rgba(th().stroke))
            .shadow_lg()
            .overflow_hidden()
            .px(px(8.))
            .flex()
            .items_center()
            .gap(px(4.))
            .child(self.field("find-input", &self.find.input, 150., cx))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .line_clamp(1)
                    .text_ellipsis()
                    .px(px(6.))
                    .text_size(px(12.))
                    .text_color(rgb(th().dim))
                    .child(counter),
            )
            .child(self.find_button("find-prev", "\u{E70E}", cx, |this, window, cx| this.find_step(false, window, cx)))
            .child(self.find_button("find-next", "\u{E70D}", cx, |this, window, cx| this.find_step(true, window, cx)))
            .child(self.find_button("find-close", "\u{E8BB}", cx, |this, _, cx| this.close_find(cx)))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counter_wording() {
        assert_eq!(counter_text(0, 0, false), "");
        assert_eq!(counter_text(0, 0, true), t("Aucun résultat", "No results"));
        assert!(counter_text(3, 12, true).contains("3") && counter_text(3, 12, true).contains("12"));
    }
}
