//! Le zoom (Ctrl +, Ctrl -, Ctrl 0) : retenu pour chaque site, et montré en
//! pastille discrète un instant.

use gpui::{Context, Window};

use super::Browser;
use crate::{
    dev::t,
    engine::{Cmd, TabId},
    store, zoom,
};

impl Browser {
    fn zoom_host(&self, id: TabId) -> String {
        self.tab(id).map(|tab| store::host_of(&tab.url).to_string()).unwrap_or_default()
    }

    /// Un palier de plus ou de moins (`None` : retour à 100 %) pour la page affichée.
    pub(super) fn zoom_by(&mut self, up: Option<bool>, cx: &mut Context<Self>) {
        let Some(id) = self.active else { return };
        let current = self.zoom.tabs.get(&id).copied().unwrap_or(1.0);
        let wanted = match up {
            Some(up) => zoom::step(current, up),
            None => 1.0,
        };
        self.apply_zoom(id, wanted, cx);
        self.say(format!("{} {}", t("Zoom", "Zoom"), zoom::percent(wanted)));
    }

    /// Demande le facteur au moteur et le retient pour le site.
    fn apply_zoom(&mut self, id: TabId, factor: f64, cx: &mut Context<Self>) {
        self.zoom.tabs.insert(id, factor);
        self.engine.send(Cmd::Zoom { id, factor });
        let host = self.zoom_host(id);
        if self.zoom.remember(&host, factor) && !self.private {
            self.zoom.save();
        }
        cx.notify();
    }

    /// Le moteur annonce un facteur (le nôtre qui revient, ou la molette de la
    /// page) : s'il est connu, rien à faire, sinon on le retient. Jamais de
    /// nouvelle demande au moteur d'ici : pas de boucle.
    pub(super) fn zoom_reported(&mut self, id: TabId, factor: f64, cx: &mut Context<Self>) {
        let known = self.zoom.tabs.insert(id, factor);
        if known.is_some_and(|known| zoom::same(known, factor)) {
            return;
        }
        let host = self.zoom_host(id);
        if self.zoom.remember(&host, factor) && !self.private {
            self.zoom.save();
        }
        if self.active == Some(id) {
            self.say(format!("{} {}", t("Zoom", "Zoom"), zoom::percent(factor)));
        }
        cx.notify();
    }

    /// La page change de site : elle prend le facteur de ce site.
    pub(super) fn zoom_navigated(&mut self, id: TabId, cx: &mut Context<Self>) {
        let wanted = self.zoom.for_host(&self.zoom_host(id));
        let current = self.zoom.tabs.get(&id).copied().unwrap_or(1.0);
        if !zoom::same(wanted, current) {
            self.zoom.tabs.insert(id, wanted);
            self.engine.send(Cmd::Zoom { id, factor: wanted });
            cx.notify();
        }
    }

    /// Essais : `zoom-in`, `zoom-out`, `zoom-reset`.
    pub(super) fn zoom_dev_action(&mut self, name: &str, _window: &mut Window, cx: &mut Context<Self>) {
        match name {
            "zoom-in" => self.zoom_by(Some(true), cx),
            "zoom-out" => self.zoom_by(Some(false), cx),
            _ => self.zoom_by(None, cx),
        }
    }
}
