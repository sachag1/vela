//! La fenêtre des nouveautés : une petite fenêtre flottante, au centre, qui
//! s'ouvre une fois après une mise à jour (et à la demande, dans Réglages >
//! À propos). Même matière, mêmes rayons et même mouvement que les réglages.
//!
//! Comme les autres panneaux, elle est peinte par gpui dans un trou découpé
//! dans la page native : voir `cutout` dans `Browser::render`.

use gpui::{
    div, point, prelude::*, px, rgb, rgba, size, AnyElement, Bounds, Context, FontWeight, Pixels, Size, Window,
};
use windows::Win32::{Foundation::HWND, UI::Input::KeyboardAndMouse::SetFocus};

use super::{settings_view::Section, Browser};
use crate::one_line::one_line;
use crate::{
    dev::t,
    engine::Cmd,
    settings::th,
    update,
    whats_new::{self, Action, Release},
};

const WIDTH: f32 = 460.0;
const PADDING: f32 = 24.0;
const TITLE_HEIGHT: f32 = 62.0;
const FOOTER_HEIGHT: f32 = 66.0;
const RELEASE_HEIGHT: f32 = 34.0;

/// Les versions dont la fenêtre montre les notes, la plus récente en premier.
type Releases = Vec<&'static Release>;

impl Browser {
    /// La hauteur dont le contenu a besoin : estimée d'après la longueur des
    /// textes (la fenêtre ne mesure pas ce qu'elle contient). Au-delà de
    /// l'espace de la fenêtre, le contenu défile.
    pub(super) fn whats_new_bounds(view: Size<Pixels>, releases: &Releases) -> Bounds<Pixels> {
        let width = WIDTH.min(f32::from(view.width) * 0.92);
        let line = (width - 2.0 * PADDING) / 7.4;
        let lines = |text: &str| (text.chars().count() as f32 / line).ceil().max(1.0);
        let mut body = 12.0;
        for release in releases {
            if releases.len() > 1 {
                body += RELEASE_HEIGHT;
            }
            for note in release.notes {
                body += 28.0 + 19.0 + 4.0 + 19.5 * lines(t(note.text.0, note.text.1));
                if note.action.is_some() {
                    body += 38.0;
                }
            }
        }
        let wanted = TITLE_HEIGHT + body + FOOTER_HEIGHT;
        let height = wanted.min(f32::from(view.height) * 0.86).round();
        Bounds::new(
            point(
                px(((f32::from(view.width) - width) / 2.0).round()),
                px(((f32::from(view.height) - height) / 2.0).round()),
            ),
            size(px(width), px(height)),
        )
    }

    /// Ouvre la fenêtre sur ces versions. Jamais en navigation privée.
    pub(super) fn show_whats_new(&mut self, releases: Releases, window: &mut Window, cx: &mut Context<Self>) {
        if self.private || releases.is_empty() {
            return;
        }
        self.bar = None;
        self.panel = None;
        self.downloads.open = false;
        self.tab_menu = None;
        self.whats_new = Some(releases);
        // Le clavier passe de la page à l'interface (Échap).
        unsafe {
            let _ = SetFocus(Some(HWND(self.hwnd as *mut _)));
        }
        window.focus(&self.focus);
        cx.notify();
    }

    /// Les nouveautés de la version actuelle, à la demande.
    pub(super) fn show_current_whats_new(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match whats_new::release_for(&update::current()) {
            Some(release) => {
                self.panel = None;
                self.show_whats_new(vec![release], window, cx);
            }
            None => self.say(t("Pas de nouveautés pour cette version", "No news for this version")),
        }
    }

    pub(super) fn close_whats_new(&mut self, cx: &mut Context<Self>) {
        if self.whats_new.take().is_some() {
            if let Some(id) = self.active {
                self.engine.send(Cmd::Focus { id });
            }
            cx.notify();
        }
    }

    /// À chaque battement : montre les nouveautés en attente dès que
    /// l'interface est calme, et note alors la version (une seule fois).
    pub(super) fn whats_new_tick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.whats_new_pending.is_none() || self.ticks < 60 {
            return;
        }
        let busy = self.bar.is_some()
            || self.panel.is_some()
            || self.downloads.open
            || self.picker.is_some()
            || self.tab_menu.is_some()
            || self.glance.is_some()
            || self.fullscreen
            || self.page_fullscreen.is_some();
        // (la page d'abord : la fenêtre s'ouvre sur un site déjà dessiné)
        let ready = self.shown.is_some() || self.active.is_none() || self.ticks >= 300;
        if busy || !ready {
            return;
        }
        if let Some(releases) = self.whats_new_pending.take() {
            self.settings.last_version = Some(update::current());
            self.settings.save();
            self.show_whats_new(releases, window, cx);
        }
    }

    /// Essais : `whatsnew` montre celles de la version actuelle,
    /// `whatsnew:0.7.0` celles qu'on verrait en venant de cette version.
    pub(super) fn whats_new_dev_action(&mut self, argument: &str, window: &mut Window, cx: &mut Context<Self>) {
        let current = update::current();
        let mut releases = if argument.is_empty() { Vec::new() } else { whats_new::between(argument, &current) };
        if releases.is_empty() {
            releases.extend(whats_new::release_for(&current));
        }
        self.show_whats_new(releases, window, cx);
    }

    /// Une action qu'une note propose.
    fn whats_new_action(&mut self, action: Action, window: &mut Window, cx: &mut Context<Self>) {
        self.whats_new = None;
        match action {
            Action::Devices => {
                self.panel = Some(Section::Devices);
                unsafe {
                    let _ = SetFocus(Some(HWND(self.hwnd as *mut _)));
                }
                window.focus(&self.focus);
            }
        }
        cx.notify();
    }

    pub(super) fn whats_new_panel(&self, releases: &Releases, bounds: Bounds<Pixels>, cx: &mut Context<Self>) -> AnyElement {
        let newest = releases.first().map_or("", |release| release.version);
        let title = format!("{} {}", t("Nouveautés de Vela", "What's new in Vela"), whats_new::short(newest));
        let several = releases.len() > 1;

        let mut body = div().id("whats-new-body").flex_1().min_h_0().px(px(PADDING)).overflow_y_scroll();
        for (rank, release) in releases.iter().enumerate() {
            if several {
                body = body.child(
                    div()
                        .h(px(RELEASE_HEIGHT))
                        .when(rank > 0, |header| header.mt(px(6.)))
                        .flex()
                        .items_end()
                        .pb(px(6.))
                        .text_size(px(12.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(th().dim))
                        .child(format!("Vela {}", whats_new::short(release.version))),
                );
            }
            for (index, note) in release.notes.iter().enumerate() {
                let last = index + 1 == release.notes.len();
                let action = note.action.map(|(action, french, english)| {
                    div()
                        .id(("whats-new-action", rank * 10 + index))
                        .mt(px(10.))
                        .h(px(28.))
                        .px(px(12.))
                        .flex()
                        .flex_none()
                        .items_center()
                        .rounded(px(14.))
                        .bg(rgba(0xffffff0a))
                        .text_size(px(12.))
                        .text_color(rgb(th().dim))
                        .cursor_pointer()
                        .hover(|style| style.bg(rgba(0xffffff17)).text_color(rgb(th().text)))
                        .on_click(cx.listener(move |this, _, window, cx| this.whats_new_action(action, window, cx)))
                        .child(t(french, english))
                });
                body = body.child(
                    div()
                        .py(px(14.))
                        .flex()
                        .flex_col()
                        .items_start()
                        .gap(px(4.))
                        .when(!last, |row| row.border_b_1().border_color(rgba(th().stroke)))
                        .child(div().text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).child(t(note.lead.0, note.lead.1)))
                        .child(div().text_size(px(12.)).text_color(rgb(th().dim)).child(t(note.text.0, note.text.1)))
                        .children(action),
                );
            }
        }

        let link = {
            let url = whats_new::release_url(newest);
            div()
                .id("whats-new-link")
                .min_w_0()
                .overflow_hidden()
                .text_size(px(12.))
                .text_color(rgb(th().dim))
                .cursor_pointer()
                .hover(|style| style.text_color(rgb(th().text)).underline())
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.whats_new = None;
                    this.open(url.clone(), window, cx);
                }))
                .child(one_line(t("Notes complètes sur GitHub", "Full release notes on GitHub")))
        };
        let button = div()
            .id("whats-new-close")
            .h(px(34.))
            .px(px(18.))
            .flex()
            .flex_none()
            .items_center()
            .rounded(px(17.))
            .bg(rgba(0xffffff24))
            .text_size(px(13.))
            .font_weight(FontWeight::MEDIUM)
            .cursor_pointer()
            .hover(|style| style.bg(rgba(0xffffff33)))
            .on_click(cx.listener(|this, _, _, cx| this.close_whats_new(cx)))
            .child(t("Continuer", "Got it"));

        div()
            .id("whats-new")
            .absolute()
            .left(bounds.origin.x)
            .top(bounds.origin.y)
            .w(bounds.size.width)
            .h(bounds.size.height)
            .rounded(px(16.))
            .bg(rgb(th().panel))
            .border_1()
            .border_color(rgba(th().stroke))
            .shadow_lg()
            .overflow_hidden()
            .flex()
            .flex_col()
            .on_mouse_down_out(cx.listener(|this, _, _, cx| this.close_whats_new(cx)))
            .child(
                div()
                    .h(px(TITLE_HEIGHT))
                    .flex_none()
                    .px(px(PADDING))
                    .flex()
                    .items_center()
                    .text_size(px(15.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(title),
            )
            .child(body)
            .child(
                div()
                    .h(px(FOOTER_HEIGHT))
                    .flex_none()
                    .px(px(PADDING))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(16.))
                    .border_t_1()
                    .border_color(rgba(th().stroke))
                    .child(link)
                    .child(div().flex().flex_none().items_center().gap(px(6.)).children(self.tour_in_news(cx)).child(button)),
            )
            .into_any_element()
    }
}
