//! La vidéo flottante, côté onglets : quel onglet vient d'être quitté, lequel
//! est retrouvé, et le bouton du lecteur. Le travail lui-même est dans `pip.rs`.

use gpui::{prelude::*, rgb, rgba, AnyElement, Context, Window};

use super::{Browser, Tip};
use crate::{
    dev::t,
    engine::{Cmd, TabId},
    pip::{may_float, News, Pip, Refusal},
    settings::th,
};

#[derive(Default)]
pub(super) struct PipState {
    /// Le fil de travail, lancé à la première page chargée qu'on quitte.
    worker: Option<Pip>,
    /// Les onglets montrés au passage précédent.
    visible: Vec<TabId>,
    /// L'onglet dont la vidéo flotte.
    pub(super) floating: Option<TabId>,
}

impl Browser {
    fn pip(&mut self) -> &Pip {
        let engine = &self.engine;
        self.pip.worker.get_or_insert_with(|| Pip::start(engine.devtools()))
    }

    /// Les onglets à l'écran : le courant, et sa compagne si elle est montrée.
    fn pip_visible(&self) -> Vec<TabId> {
        // (cachée par le plein écran de sa voisine, elle n'est pas quittée)
        let together = self.page_fullscreen.is_some() || self.split_layout(self.split_width, 600.0).is_some();
        let companion = self.split_companion().filter(|_| together);
        self.active.into_iter().chain(companion).collect()
    }

    /// À chaque image : compare les onglets montrés à ceux d'avant. Quel que
    /// soit le geste (un onglet choisi, un espace, une paire défaite), c'est
    /// ici qu'on l'apprend.
    pub(super) fn pip_tick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let visible = self.pip_visible();
        if visible != self.pip.visible {
            let before = std::mem::replace(&mut self.pip.visible, visible.clone());
            if let Some(worker) = &self.pip.worker {
                worker.set_visible(&visible);
            }
            for id in visible.iter().filter(|id| !before.contains(id)) {
                if let Some(worker) = &self.pip.worker {
                    worker.back(*id);
                }
            }
            if self.settings.float_video {
                for id in before.iter().filter(|id| !visible.contains(id)) {
                    // (un onglet fermé n'est plus là, ou plus chargé)
                    if self.tab(*id).is_some_and(|tab| tab.loaded && may_float(&tab.url)) {
                        let worker = self.pip();
                        worker.set_visible(&visible);
                        worker.left(*id);
                    }
                }
            }
        }
        while let Some(news) = self.pip.worker.as_ref().and_then(Pip::news) {
            match news {
                News::Floating(tab) => {
                    self.pip.floating = tab;
                    self.engine.send(Cmd::FloatingVideo { id: tab });
                }
                News::BackTo(tab) => {
                    self.select(tab, window, cx);
                    self.come_forward();
                }
                News::Refused(Refusal::NoVideo) => self.notice_say(t("Aucune vidéo à détacher sur cette page", "No video to pop out on this page"), cx),
                News::Refused(Refusal::Forbidden) => {
                    self.notice_say(t("Ce site empêche de détacher sa vidéo", "This site does not allow its video to pop out"), cx)
                }
            }
            cx.notify();
        }
    }

    /// Ctrl+Maj+P : range la vidéo qui flotte, sinon sort celle de la page.
    pub(super) fn pip_toggle(&mut self, cx: &mut Context<Self>) {
        match self.pip.floating.or(self.active) {
            Some(id) => self.pip_toggle_tab(id),
            None => self.notice_say(t("Aucune vidéo à détacher ici", "No video to pop out here"), cx),
        }
    }

    fn pip_toggle_tab(&mut self, id: TabId) {
        let visible = self.pip.visible.clone();
        let worker = self.pip();
        worker.set_visible(&visible);
        worker.toggle(id);
    }

    /// Le bouton de la pastille du lecteur : la vidéo de l'onglet qui joue.
    pub(super) fn pip_button(&self, tab: TabId, cx: &mut Context<Self>) -> AnyElement {
        let floating = self.pip.floating == Some(tab);
        gpui::div()
            .id("media-float")
            .size(gpui::px(26.))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded(gpui::px(8.))
            .font_family(super::ICONS)
            .text_size(gpui::px(12.))
            .text_color(rgb(th().text))
            .when(floating, |button| button.bg(rgba(th().hover)))
            .cursor_pointer()
            .hover(|style| style.bg(rgba(th().hover)))
            .tooltip(move |_window, cx| {
                let text = if floating {
                    t("Remettre la vidéo à sa place", "Put the video back")
                } else {
                    t("Détacher la vidéo (Ctrl+Maj+P)", "Pop the video out (Ctrl+Shift+P)")
                };
                cx.new(|_| Tip(text.into())).into()
            })
            .on_click(cx.listener(move |this, _, _, _| this.pip_toggle_tab(tab)))
            .child("\u{E8A7}")
            .into_any_element()
    }
}