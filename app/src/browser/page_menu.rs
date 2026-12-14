//! Le menu « … » de la page, près de l'adresse : chercher, zoom, imprimer
//! (et plus loin, mode lecture, traduction). Il se construit comme le menu
//! d'un onglet (`MenuRow`) et s'affiche par la même vue.

use gpui::{div, prelude::*, px, rgb, rgba, AnyElement, Context, MouseButton, Point, Pixels, Window};

use super::{Browser, MenuAction, MenuMode, MenuRow, ICONS, MENU_ROW};
use crate::{dev::t, engine::Cmd, zoom};

impl Browser {
    /// Ouvre le menu de la page affichée, à `at`.
    pub(super) fn open_page_menu(&mut self, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.active else { return };
        self.open_tab_menu(tab, at, window, cx);
        if let Some(menu) = &mut self.tab_menu {
            menu.mode = MenuMode::Page;
        }
    }

    /// Ouvre ou ferme le mode lecture de la page affichée (le thème de Vela
    /// et sa langue sont transmis ; `probe` : pour les essais).
    pub(super) fn toggle_reader(&mut self, probe: bool) {
        let Some(id) = self.active else { return };
        let dark = (crate::settings::th().text >> 16) > 0x80;
        self.engine.send(Cmd::Reader { id, dark, french: t("fr", "en") == "fr", probe });
    }

    /// Traduit la page affichée avec Google (même onglet), ou revient à
    /// l'original si elle l'est déjà. Rien n'est fait sans cette demande.
    pub(super) fn toggle_translate(&mut self) {
        let Some(id) = self.active else { return };
        let Some(url) = self.active_tab().map(|tab| tab.url.clone()) else { return };
        let target = if crate::translate::is_translated(&url) {
            crate::translate::original_url(&url)
        } else if self.private {
            self.say(t("Pas de traduction en navigation privée", "No translation in a private window"));
            return;
        } else {
            let lang = if t("fr", "en") == "fr" { "fr" } else { "en" };
            crate::translate::translate_url(&url, lang)
        };
        match target {
            Some(url) => self.engine.send(Cmd::Navigate { id, url }),
            None => self.say(t("Cette page ne peut pas être traduite", "This page can't be translated")),
        }
    }

    pub(super) fn page_menu_rows(&self) -> Vec<MenuRow> {
        let item = |glyph: &str, fr: &'static str, en: &'static str, action: MenuAction| {
            MenuRow::Item(glyph.to_string(), t(fr, en).into(), en.to_string(), action)
        };
        let translated = self.active_tab().is_some_and(|tab| crate::translate::is_translated(&tab.url));
        vec![
            item("\u{E721}", "Rechercher dans la page", "Find in page", MenuAction::Find),
            item("\u{E790}", "Retouches du site", "Tweak this site", MenuAction::Tweaks),
            MenuRow::Zoom,
            item("\u{E749}", "Imprimer", "Print", MenuAction::Print),
            item("\u{E722}", "Capturer la page", "Capture Page", MenuAction::Capture),
            item("\u{E8A7}", "Vidéo flottante", "Floating Video", MenuAction::FloatVideo),
            item("\u{E736}", "Mode lecture", "Reader mode", MenuAction::Reader),
            if translated {
                item("\u{E774}", "Voir l'original", "Show original", MenuAction::Translate)
            } else {
                item("\u{E774}", "Traduire avec Google", "Translate with Google", MenuAction::Translate)
            },
        ]
    }

    /// La ligne de zoom : « − 100 % + » ; le pourcentage remet à 100 %.
    pub(super) fn zoom_row(&self, cx: &mut Context<Self>) -> AnyElement {
        let factor = self.active.and_then(|id| self.zoom.tabs.get(&id).copied()).unwrap_or(1.0);
        let button = |id: &'static str, text: &'static str, up: Option<bool>, width: f32, cx: &mut Context<Self>| {
            div()
                .id(id)
                .w(px(width))
                .h(px(24.))
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .rounded(px(7.))
                .text_size(px(13.))
                .text_color(rgb(th_text()))
                .cursor_pointer()
                .hover(|style| style.bg(rgba(crate::settings::th().hover)))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.zoom_by(up, cx);
                    }),
                )
                .child(text)
        };
        div()
            .id("menu-zoom")
            .h(px(MENU_ROW))
            .px(px(10.))
            .flex()
            .items_center()
            .gap(px(10.))
            .text_size(px(13.))
            .text_color(rgb(th_text()))
            .child(
                div()
                    .w(px(16.))
                    .flex_none()
                    .flex()
                    .justify_center()
                    .font_family(ICONS)
                    .text_size(px(12.))
                    .text_color(rgb(crate::settings::th().dim))
                    .child("\u{E71E}"),
            )
            .child(div().flex_1().child(t("Zoom", "Zoom")))
            .child(button("zoom-out", "\u{2212}", Some(false), 24., cx))
            .child(button("zoom-reset", "", None, 0., cx).w(px(46.)).child(zoom::percent(factor)))
            .child(button("zoom-in", "+", Some(true), 24., cx))
            .into_any_element()
    }

    /// Le bouton « … » de la capsule d'adresse.
    pub(super) fn page_menu_button(&self, cx: &mut Context<Self>) -> AnyElement {
        div()
            .id("page-menu")
            .size(px(24.))
            .mr(px(-4.))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .font_family(ICONS)
            .text_size(px(11.))
            .text_color(rgb(crate::settings::th().dim))
            .hover(|style| style.bg(rgba(crate::settings::th().hover)).text_color(rgb(th_text())))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &gpui::MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.open_page_menu(event.position, window, cx);
                }),
            )
            .child("\u{E712}")
            .into_any_element()
    }
}

fn th_text() -> u32 {
    crate::settings::th().text
}
