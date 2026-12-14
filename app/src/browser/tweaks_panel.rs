//! Les retouches (Ctrl+Maj+B) : un petit panneau en haut à droite de la page,
//! pour arranger le site affiché. Masquer un élément d'un clic, forcer le
//! sombre, régler les couleurs, la police et la taille du texte, ou écrire
//! son propre CSS.
//!
//! Le modèle et l'enregistrement sont dans `crate::tweaks`, la pose dans les
//! pages dans `engine/tweaks.rs`. Ici : le panneau, et le dialogue avec le
//! script pendant qu'on choisit un élément à masquer. Ce dialogue est à sens
//! unique : Vela vient lire ce que le script a noté (toutes les 120 ms, et
//! seulement panneau ouvert) ; la page ne peut rien nous envoyer d'elle-même.
//! Un élément n'est retenu que si le choix est en cours sur cet onglet, et le
//! site concerné est celui de l'adresse connue du moteur, jamais du message.

use std::time::Duration;

use gpui::{
    div, point, prelude::*, px, rgb, rgba, size, AnyElement, Bounds, Context, ElementId, Entity, Pixels,
    SharedString, Size, Window,
};

use windows::Win32::{Foundation::HWND, UI::Input::KeyboardAndMouse::SetFocus};

use super::{settings_view, Browser, ICONS, TOP_HEIGHT};
use crate::{
    dev::t,
    engine::{tweaks::TweakCmd, Cmd, TabId},
    settings::th,
    text_input::{InputChanged, TextInput},
    tweaks::{self, Dark, Hide, LoadError, PageMessage, Tweaks, FONTS, HUE, PERCENT, TEXT_SIZE},
};

const PANEL_WIDTH: f32 = 336.0;
const PANEL_HEIGHT: f32 = 438.0;
/// Le rythme auquel on vient lire ce que le script a noté.
const POLL: Duration = Duration::from_millis(120);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Mode {
    Hide,
    Colors,
    Text,
    Css,
}

const MODES: [(Mode, &str, &str, &str); 4] = [
    (Mode::Hide, "hide", "Masquer", "Hide"),
    (Mode::Colors, "colors", "Couleurs", "Colours"),
    (Mode::Text, "text", "Texte", "Text"),
    (Mode::Css, "css", "CSS", "CSS"),
];

pub(super) struct TweaksState {
    pub(super) open: bool,
    store: Tweaks,
    error: Option<LoadError>,
    mode: Mode,
    /// Le choix d'un élément est en cours (mode Masquer).
    picking: bool,
    /// Le numéro du choix en cours : le script ne relance pas de lui-même un
    /// choix qu'on a terminé par Échap.
    round: u32,
    /// L'onglet où le script a été mis en mode choix.
    picked_on: Option<TabId>,
    /// Les derniers éléments masqués, pour Annuler : (site, élément).
    undo: Vec<(String, Hide)>,
    css: Entity<TextInput>,
    /// Le site dont le CSS est dans le champ.
    css_site: String,
    /// Le script a déjà été envoyé au moteur (rien n'est posé dans les pages
    /// tant qu'il n'y a ni retouche ni panneau ouvert).
    sent: bool,
    polling: bool,
    ticks: u32,
    saving: bool,
    dirty: bool,
    /// La page a refusé nos styles (cas rare) : on le dit dans le panneau.
    refused: bool,
}

impl TweaksState {
    pub fn new(private: bool, engine: &crate::engine::Engine, window: &mut Window, cx: &mut Context<Browser>) -> Self {
        let (store, error) = Tweaks::load(private);
        // Des retouches existent : elles partent au moteur avant la première
        // page de cette fenêtre. Sinon rien n'est posé nulle part.
        let sent = !store.sites.is_empty() || store.dark_all;
        if sent {
            engine.send(Cmd::Tweaks(TweakCmd::Update { script: store.script(), dark: store.dark_policy() }));
        }
        let css = cx.new(|cx| TextInput::new(("main { max-width: 70ch }", "main { max-width: 70ch }"), cx));
        cx.subscribe_in(&css, window, |this, _, _: &InputChanged, _, cx| this.tweaks_css_typed(cx)).detach();
        Self {
            open: false,
            store,
            error,
            mode: Mode::Hide,
            picking: false,
            round: 0,
            picked_on: None,
            undo: Vec::new(),
            css,
            css_site: String::new(),
            sent,
            polling: false,
            ticks: 0,
            saving: false,
            dirty: false,
            refused: false,
        }
    }
}

/// Une valeur déplacée d'un cran, dans ses bornes.
pub(super) fn stepped(value: i32, by: i32, (min, max, step): (i32, i32, i32)) -> i32 {
    (value + by * step).clamp(min, max)
}

/// Le code qui met le script en mode choix (ou l'y maintient) et rend ce
/// qu'il avait à dire. Les libellés sont les nôtres : rien ne vient de la page.
pub(super) fn pick_code(round: u32) -> String {
    let options = serde_json::json!({
        "n": round,
        "similar": t("éléments semblables", "similar elements"),
        "unsure": t("Ici, seulement jusqu'au rechargement", "Here, only until reload"),
    });
    format!("typeof __velaTweaks==='object'?(__velaTweaks.pick({options}),__velaTweaks.drain()):''")
}

const DRAIN: &str = "typeof __velaTweaks==='object'?__velaTweaks.drain():''";
const STOP: &str = "(typeof __velaTweaks==='object'&&__velaTweaks.pick(null),'')";

/// « hôte[:port] » d'une adresse, en minuscules.
fn authority(url: &str) -> String {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    authority.rsplit('@').next().unwrap_or("").to_ascii_lowercase()
}

impl Browser {
    // ---------- état ----------

    /// `span` : les bords de la page active quand deux pages sont côte à côte.
    pub(super) fn tweaks_bounds(view: Size<Pixels>, span: Option<(f32, f32)>) -> Bounds<Pixels> {
        let (from, to) = span.unwrap_or((0.0, f32::from(view.width)));
        let width = PANEL_WIDTH.min(to - from - 24.0);
        let height = PANEL_HEIGHT.min(f32::from(view.height) - TOP_HEIGHT - 26.0);
        Bounds::new(
            point(px((to - width - 18.0).round()), px(TOP_HEIGHT + 8.0)),
            size(px(width), px(height)),
        )
    }

    /// Le panneau est-il montré ? (la page n'a qu'une découpe : une autre
    /// fenêtre ouverte le masque, et suspend le choix.)
    pub(super) fn tweaks_visible(&self) -> bool {
        self.tweaks.open
            && self.bar.is_none()
            && self.panel.is_none()
            && !self.downloads.open
            && !self.history_panel.open
            && !self.bookmarks_panel.open
            && !self.closed_panel.open
            && self.whats_new.is_none()
            && !self.find.open
    }

    /// La page retouchée et son hôte : celle qui a le clavier.
    fn tweaks_target(&self) -> Option<(TabId, String)> {
        let id = self.glance_page().or(self.active)?;
        let host = tweaks::host_of(&self.tweaks_url(id)?)?;
        Some((id, host))
    }

    /// L'adresse d'une page : un onglet, ou l'aperçu ouvert par-dessus.
    fn tweaks_url(&self, id: TabId) -> Option<String> {
        match self.tab(id) {
            Some(tab) => Some(tab.url.clone()),
            None => self.glance_url(id),
        }
    }

    /// Le site (la clé d'enregistrement) de la page retouchée.
    fn tweaks_site(&self) -> Option<String> {
        self.tweaks_target().map(|(_, host)| self.tweaks.store.key_for(&host))
    }

    pub(super) fn toggle_tweaks(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.tweaks_visible() {
            return self.close_tweaks(cx);
        }
        if self.active.is_none() {
            return;
        }
        self.bar = None;
        self.panel = None;
        self.tab_menu = None;
        self.whats_new = None;
        self.downloads.open = false;
        self.history_panel.open = false;
        self.bookmarks_panel.open = false;
        self.closed_panel.open = false;
        if self.find.open {
            self.close_find(cx);
        }
        if self.capture.wants_keyboard() {
            self.capture_close(cx);
        }
        self.tweaks.open = true;
        self.tweaks.refused = false;
        self.tweaks.undo.clear();
        self.tweaks_set_mode(self.tweaks.mode, window, cx);
        // Le script part dans les pages à la première ouverture.
        if !self.tweaks.sent {
            self.tweaks_send();
        }
        self.tweaks_poll(cx);
        cx.notify();
    }

    pub(super) fn close_tweaks(&mut self, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.tweaks.open) {
            self.tweaks_stop_pick();
            self.tweaks.picking = false;
            if let Some(id) = self.active {
                self.engine.send(Cmd::Focus { id });
            }
            cx.notify();
        }
    }

    fn tweaks_set_mode(&mut self, mode: Mode, window: &mut Window, cx: &mut Context<Self>) {
        self.tweaks.mode = mode;
        // Masquer : on choisit tout de suite, sans bouton de plus.
        if mode == Mode::Hide {
            self.tweaks_start_pick();
        } else {
            self.tweaks.picking = false;
            self.tweaks_stop_pick();
        }
        if mode == Mode::Css {
            self.tweaks_load_css(cx);
            let field = self.tweaks.css.clone();
            self.focus_field(&field, window, cx);
        } else {
            unsafe {
                let _ = SetFocus(Some(HWND(self.hwnd as *mut _)));
            }
            window.focus(&self.focus);
        }
        cx.notify();
    }

    fn tweaks_start_pick(&mut self) {
        self.tweaks.picking = true;
        self.tweaks.round = self.tweaks.round.wrapping_add(1).max(1);
    }

    fn tweaks_stop_pick(&mut self) {
        if let Some(id) = self.tweaks.picked_on.take() {
            self.engine.send(Cmd::Tweaks(TweakCmd::Run { id, code: STOP.to_string() }));
        }
    }

    /// Met dans le champ le CSS du site affiché.
    fn tweaks_load_css(&mut self, cx: &mut Context<Self>) {
        let site = self.tweaks_site().unwrap_or_default();
        let css = self.tweaks.store.site(&site).css;
        self.tweaks.css_site = site;
        if self.tweaks.css.read(cx).text() != css {
            self.tweaks.css.update(cx, |input, cx| input.set_text(&css, false, cx));
        }
    }

    fn tweaks_css_typed(&mut self, cx: &mut Context<Self>) {
        if !self.tweaks.open || self.tweaks.mode != Mode::Css {
            return;
        }
        let Some(site) = self.tweaks_site() else { return };
        if site != self.tweaks.css_site {
            return;
        }
        let css = self.tweaks.css.read(cx).text().to_string();
        if self.tweaks.store.site(&site).css != css {
            self.tweaks_edit(cx, move |site| site.css = css);
        }
    }

    // ---------- changer, appliquer, enregistrer ----------

    /// Envoie au moteur le script à jour et la règle du sombre.
    fn tweaks_send(&mut self) {
        self.tweaks.sent = true;
        self.engine.send(Cmd::Tweaks(TweakCmd::Update {
            script: self.tweaks.store.script(),
            dark: self.tweaks.store.dark_policy(),
        }));
    }

    /// Au lancement et quand le moteur repart : rien n'est envoyé s'il n'y a
    /// aucune retouche et que le panneau n'a jamais servi.
    pub(super) fn tweaks_resend(&mut self) {
        if self.tweaks.sent || !self.tweaks.store.sites.is_empty() || self.tweaks.store.dark_all {
            self.tweaks_send();
        }
    }

    /// Les retouches ont changé : on les applique et on les enregistre.
    fn tweaks_changed(&mut self, cx: &mut Context<Self>) {
        self.tweaks.refused = false;
        self.tweaks_send();
        self.tweaks_save(cx);
        cx.notify();
    }

    /// Change les retouches du site affiché.
    fn tweaks_edit(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut tweaks::Site)) {
        let Some(site) = self.tweaks_site() else { return };
        self.tweaks.store.edit(&site, change);
        self.tweaks_changed(cx);
    }

    /// Écrit le fichier hors du fil de l'interface, une écriture à la fois.
    /// (Fenêtre privée : `to_save` ne rend rien, on n'écrit jamais.)
    fn tweaks_save(&mut self, cx: &mut Context<Self>) {
        if self.tweaks.saving {
            self.tweaks.dirty = true;
            return;
        }
        let Some(bytes) = self.tweaks.store.to_save() else { return };
        self.tweaks.saving = true;
        let writing = cx.background_spawn(async move { tweaks::write(&bytes).map_err(|error| error.to_string()) });
        cx.spawn(async move |this, cx| {
            let result = writing.await;
            let _ = this.update(cx, |this, cx| {
                this.tweaks.saving = false;
                if let Err(error) = result {
                    this.say(format!("{} : {error}", t("Retouches non enregistrées", "Tweaks not saved")));
                    cx.notify();
                }
                if std::mem::take(&mut this.tweaks.dirty) {
                    this.tweaks_save(cx);
                }
            });
        })
        .detach();
    }

    fn tweaks_undo(&mut self, cx: &mut Context<Self>) {
        let Some((site, hide)) = self.tweaks.undo.pop() else { return };
        self.tweaks.store.edit(&site, |site| {
            if let Some(at) = site.hides.iter().rposition(|other| *other == hide) {
                site.hides.remove(at);
            }
        });
        self.tweaks_changed(cx);
    }

    fn tweaks_restore(&mut self, site: &str, index: usize, cx: &mut Context<Self>) {
        let mut removed = None;
        self.tweaks.store.edit(site, |site| {
            if index < site.hides.len() {
                removed = Some(site.hides.remove(index));
            }
        });
        if let Some(hide) = removed {
            self.tweaks.undo.retain(|(_, other)| *other != hide);
        }
        self.tweaks_changed(cx);
    }

    /// Efface tout ce qui retouche ce site (et ses sous-domaines).
    pub(super) fn tweaks_clear(&mut self, site: &str, cx: &mut Context<Self>) {
        self.tweaks.store.sites.remove(site);
        self.tweaks.undo.retain(|(other, _)| other != site);
        if self.tweaks.css_site == site {
            self.tweaks.css.update(cx, |input, cx| input.set_text("", false, cx));
        }
        self.tweaks_changed(cx);
    }

    fn tweaks_clear_here(&mut self, cx: &mut Context<Self>) {
        let Some((_, host)) = self.tweaks_target() else { return };
        let sites: Vec<String> = self.tweaks.store.covering(&host).into_iter().map(|(site, _)| site.clone()).collect();
        if sites.is_empty() {
            return;
        }
        for site in &sites {
            self.tweaks.store.sites.remove(site);
        }
        self.tweaks.undo.clear();
        self.tweaks.css.update(cx, |input, cx| input.set_text("", false, cx));
        self.tweaks_changed(cx);
        self.say(t("Retouches de ce site effacées", "Tweaks for this site cleared"));
    }

    // ---------- le dialogue avec le script ----------

    fn tweaks_poll(&mut self, cx: &mut Context<Self>) {
        if self.tweaks.polling {
            return;
        }
        self.tweaks.polling = true;
        let executor = cx.background_executor().clone();
        cx.spawn(async move |this, cx| loop {
            executor.timer(POLL).await;
            if !this.update(cx, |this, cx| this.tweaks_tick(cx)).unwrap_or(false) {
                break;
            }
        })
        .detach();
    }

    /// Un tour : maintient le choix sur la page affichée (elle a pu changer,
    /// être rechargée) et lit ce que le script a noté. Rend `false` pour finir.
    fn tweaks_tick(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.tweaks.open {
            self.tweaks.polling = false;
            return false;
        }
        self.tweaks.ticks = self.tweaks.ticks.wrapping_add(1);
        let target = self.tweaks_target().filter(|_| self.tweaks_visible());
        let on = target.as_ref().is_some_and(|(_, host)| {
            let site = self.tweaks.store.key_for(host);
            self.tweaks.store.site(&site).on
        });
        match target {
            Some((id, _)) if on && self.tweaks.picking && self.tweaks.mode == Mode::Hide => {
                if self.tweaks.picked_on.is_some_and(|old| old != id) {
                    self.tweaks_stop_pick();
                }
                self.tweaks.picked_on = Some(id);
                self.engine.send(Cmd::Tweaks(TweakCmd::Run { id, code: pick_code(self.tweaks.round) }));
            }
            target => {
                self.tweaks_stop_pick();
                // (hors du choix, le script n'a presque rien à dire)
                if let (Some((id, _)), true) = (target, self.tweaks.ticks % 8 == 0) {
                    self.engine.send(Cmd::Tweaks(TweakCmd::Run { id, code: DRAIN.to_string() }));
                }
            }
        }
        // Le champ CSS suit la page affichée.
        if self.tweaks.mode == Mode::Css && self.tweaks_site().unwrap_or_default() != self.tweaks.css_site {
            self.tweaks_load_css(cx);
            cx.notify();
        }
        true
    }

    /// Ce que le script d'une page avait à dire. Rien n'est cru sur parole :
    /// un élément n'est masqué que si le choix est en cours sur cet onglet.
    pub(super) fn tweaks_event(&mut self, id: TabId, payload: &str, cx: &mut Context<Self>) {
        let Some(host) = self.tweaks_url(id).and_then(|url| tweaks::host_of(&url)) else { return };
        let picking = |this: &Self| this.tweaks.open && this.tweaks.picking && this.tweaks.picked_on == Some(id);
        for message in tweaks::parse_messages(payload) {
            match message {
                PageMessage::Hide(hide) if picking(self) => {
                    let site = self.tweaks.store.key_for(&host);
                    let mut added = false;
                    self.tweaks.store.edit(&site, |site| {
                        if !site.hides.contains(&hide) {
                            site.hides.push(hide.clone());
                            added = true;
                        }
                    });
                    if added {
                        self.tweaks.undo.push((site, hide));
                    }
                    self.tweaks_changed(cx);
                }
                PageMessage::Undo if picking(self) => self.tweaks_undo(cx),
                PageMessage::Done if picking(self) => {
                    self.tweaks.picking = false;
                    self.tweaks.picked_on = None;
                    cx.notify();
                }
                PageMessage::Applied(false) if self.tweaks.open => {
                    self.tweaks.refused = true;
                    cx.notify();
                }
                _ => {}
            }
        }
    }

    /// Les touches du panneau. Rend `true` si la touche était pour lui.
    pub(super) fn tweaks_key(&mut self, key: &str, control: bool, cx: &mut Context<Self>) -> bool {
        let choosing = self.tweaks.picking && self.tweaks.mode == Mode::Hide;
        match key {
            "escape" if choosing => {
                self.tweaks.picking = false;
                self.tweaks_stop_pick();
                cx.notify();
            }
            "escape" => self.close_tweaks(cx),
            "up" | "down" | "enter" if choosing => {
                if let Some(id) = self.tweaks.picked_on {
                    let code = format!("(typeof __velaTweaks==='object'&&__velaTweaks.key('{key}'),'')");
                    self.engine.send(Cmd::Tweaks(TweakCmd::Run { id, code }));
                }
            }
            "z" if control && self.tweaks.mode == Mode::Hide => self.tweaks_undo(cx),
            _ => return false,
        }
        true
    }

    // ---------- réglages ----------

    fn tweaks_set_dark_all(&mut self, on: bool, cx: &mut Context<Self>) {
        if self.tweaks.store.dark_all != on {
            self.tweaks.store.dark_all = on;
            self.tweaks_changed(cx);
        }
    }

    /// Dans les réglages : le sombre pour tous les sites, et les sites retouchés.
    pub(super) fn tweaks_rows(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let all = self.tweaks.store.dark_all;
        let mut rows = vec![Self::setting(
            t("Sites en sombre", "Dark sites"),
            t(
                "Assombrit les sites qui n'ont pas de thème sombre. Chaque site se règle à part dans Retouches (Ctrl+Maj+B).",
                "Darkens sites that have no dark theme. Each site can be set separately in Tweaks (Ctrl+Shift+B).",
            ),
            vec![
                self.pill("dark-all-off", t("Désactivé", "Off"), !all, cx, |this, _, cx| this.tweaks_set_dark_all(false, cx)),
                self.pill("dark-all-on", t("Tous les sites clairs", "All light sites"), all, cx, |this, _, cx| {
                    this.tweaks_set_dark_all(true, cx)
                }),
            ],
        )];
        let french = t("fr", "en") == "fr";
        if self.tweaks.store.sites.is_empty() {
            rows.push(Self::setting(
                t("Sites retouchés", "Tweaked sites"),
                t(
                    "Aucun pour l'instant. Ctrl+Maj+B sur un site pour masquer un élément, changer ses couleurs ou son texte.",
                    "None yet. Press Ctrl+Shift+B on a site to hide an element or change its colours or text.",
                ),
                Vec::new(),
            ));
        }
        for (index, (site, tweak)) in self.tweaks.store.sites.iter().enumerate() {
            let name = site.clone();
            let title = if index == 0 { format!("{} · {site}", t("Sites retouchés", "Tweaked sites")) } else { site.clone() };
            rows.push(Self::setting(
                title,
                tweak.summary(french),
                vec![self.pill(("tweaks-forget", index), t("Effacer", "Clear"), false, cx, move |this, _, cx| {
                    this.tweaks_clear(&name, cx)
                })],
            ));
        }
        rows
    }

    // ---------- essais ----------

    /// Essais : `tweaks`, `tweaks-close`, `tweaks-tab:<hide|colors|text|css>`,
    /// `tweaks-pick`, `tweaks-hide:<sélecteur>`, `tweaks-undo`,
    /// `tweaks-restore:<n>`, `tweaks-dark:<on|off|auto>`, `tweaks-dark-all:<on|off>`,
    /// `tweaks-hue:<n>`, `tweaks-contrast:<n>`, `tweaks-brightness:<n>`,
    /// `tweaks-font:<nom>`, `tweaks-size:<n>`, `tweaks-css:<css>`,
    /// `tweaks-external:<on|off>`, `tweaks-off`, `tweaks-on`, `tweaks-clear`.
    pub(super) fn tweaks_dev_action(&mut self, name: &str, argument: &str, window: &mut Window, cx: &mut Context<Self>) {
        let number = argument.trim().parse::<i32>().ok();
        match name {
            "tweaks" => {
                if !self.tweaks_visible() {
                    self.toggle_tweaks(window, cx);
                }
            }
            "tweaks-close" => self.close_tweaks(cx),
            "tweaks-tab" => {
                if let Some((mode, ..)) = MODES.iter().find(|(_, id, ..)| *id == argument) {
                    self.tweaks_set_mode(*mode, window, cx);
                }
            }
            "tweaks-pick" => self.tweaks_set_mode(Mode::Hide, window, cx),
            "tweaks-hide" => {
                let hide = Hide { selector: argument.to_string(), hosts: Vec::new(), label: argument.to_string() };
                if tweaks::valid_selector(argument) {
                    if let Some(site) = self.tweaks_site() {
                        self.tweaks.undo.push((site, hide.clone()));
                    }
                    self.tweaks_edit(cx, |site| site.hides.push(hide));
                }
            }
            "tweaks-undo" => self.tweaks_undo(cx),
            "tweaks-restore" => {
                if let (Some(site), Some(index)) = (self.tweaks_site(), number) {
                    self.tweaks_restore(&site, index.max(0) as usize, cx);
                }
            }
            "tweaks-dark" => {
                let dark = match argument {
                    "on" => Dark::On,
                    "off" => Dark::Off,
                    _ => Dark::Auto,
                };
                self.tweaks_edit(cx, |site| site.dark = dark);
            }
            "tweaks-dark-all" => self.tweaks_set_dark_all(argument != "off", cx),
            "tweaks-hue" => self.tweaks_edit(cx, |site| site.hue = number.unwrap_or(0)),
            "tweaks-contrast" => self.tweaks_edit(cx, |site| site.contrast = number.unwrap_or(100)),
            "tweaks-brightness" => self.tweaks_edit(cx, |site| site.brightness = number.unwrap_or(100)),
            "tweaks-font" => {
                let font = argument.to_string();
                self.tweaks_edit(cx, |site| site.font = font);
            }
            "tweaks-size" => self.tweaks_edit(cx, |site| site.text_size = number.unwrap_or(100)),
            "tweaks-css" => {
                let css = argument.to_string();
                self.tweaks_edit(cx, |site| site.css = css);
                if self.tweaks.mode == Mode::Css {
                    self.tweaks_load_css(cx);
                }
            }
            "tweaks-external" => self.tweaks_edit(cx, |site| site.external = argument == "on"),
            "tweaks-off" => self.tweaks_edit(cx, |site| site.on = false),
            "tweaks-on" => self.tweaks_edit(cx, |site| site.on = true),
            "tweaks-clear" => self.tweaks_clear_here(cx),
            _ => {}
        }
    }

    // ---------- dessin ----------

    fn tweaks_icon(&self, id: impl Into<ElementId>, glyph: &'static str, cx: &mut Context<Self>, on: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static) -> AnyElement {
        div()
            .id(id)
            .size(px(26.))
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

    /// Une valeur avec ses deux boutons : « Teinte  −  +15°  + ».
    fn tweaks_stepper(
        &self,
        id: &'static str,
        label: &'static str,
        value: String,
        changed: bool,
        cx: &mut Context<Self>,
        step: impl Fn(&mut tweaks::Site, i32) + 'static + Copy,
    ) -> AnyElement {
        let button = |this: &Self, half: usize, glyph: &'static str, by: i32, cx: &mut Context<Self>| {
            this.tweaks_icon((id, half), glyph, cx, move |this, _, cx| this.tweaks_edit(cx, |site| step(site, by)))
        };
        div()
            .h(px(34.))
            .flex()
            .items_center()
            .gap(px(4.))
            .child(div().flex_1().min_w_0().text_size(px(12.5)).child(label))
            .child(button(self, 0, "\u{E738}", -1, cx))
            .child(
                div()
                    .id((id, 2usize))
                    .w(px(58.))
                    .h(px(26.))
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .rounded(px(8.))
                    .text_size(px(12.))
                    .text_color(rgb(if changed { th().text } else { th().dim }))
                    .when(changed, |value| {
                        // (un clic sur la valeur la remet à zéro)
                        value
                            .bg(rgba(0xffffff12))
                            .cursor_pointer()
                            .hover(|style| style.bg(rgba(0xffffff1f)))
                            .on_click(cx.listener(move |this, _, _, cx| this.tweaks_edit(cx, |site| step(site, 0))))
                    })
                    .child(value),
            )
            .child(button(self, 1, "\u{E710}", 1, cx))
            .into_any_element()
    }

    fn tweaks_note(text: impl Into<SharedString>) -> AnyElement {
        div().text_size(px(11.5)).line_height(px(16.)).text_color(rgb(th().dim)).child(text.into()).into_any_element()
    }

    fn tweaks_heading(text: impl Into<SharedString>) -> AnyElement {
        div().pt(px(6.)).text_size(px(11.)).text_color(rgb(th().dim)).child(text.into()).into_any_element()
    }

    fn tweaks_hide_body(&self, host: &str, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut body = Vec::new();
        let picking = self.tweaks.picking;
        body.push(
            div()
                .p(px(11.))
                .rounded(px(11.))
                .bg(rgba(0xffffff0a))
                .flex()
                .flex_col()
                .gap(px(9.))
                .child(Self::tweaks_note(if picking {
                    t(
                        "Survolez la page et cliquez sur ce qui gêne. Molette ou flèches : élargir, réduire. Maj+molette : défiler. Échap : terminer.",
                        "Hover the page and click what bothers you. Wheel or arrows: widen, narrow. Shift+wheel: scroll. Esc: finish.",
                    )
                } else {
                    t(
                        "Un clic sur un élément de la page le masque pour de bon sur ce site.",
                        "One click on an element of the page hides it for good on this site.",
                    )
                }))
                .child(
                    div()
                        .flex()
                        .gap(px(6.))
                        .child(if picking {
                            self.pill("tweaks-pick-stop", t("Terminer", "Done"), true, cx, |this, _, cx| {
                                this.tweaks.picking = false;
                                this.tweaks_stop_pick();
                                cx.notify();
                            })
                        } else {
                            self.pill("tweaks-pick-start", t("Choisir un élément", "Pick an element"), true, cx, |this, _, cx| {
                                this.tweaks_start_pick();
                                cx.notify();
                            })
                        })
                        .when(!self.tweaks.undo.is_empty(), |row| {
                            row.child(self.pill("tweaks-undo", t("Annuler", "Undo"), false, cx, |this, _, cx| this.tweaks_undo(cx)))
                        }),
                )
                .into_any_element(),
        );
        let hidden: Vec<(String, usize, Hide)> = self
            .tweaks
            .store
            .covering(host)
            .into_iter()
            .flat_map(|(site, tweak)| tweak.hides.iter().cloned().enumerate().map(|(index, hide)| (site.clone(), index, hide)))
            .collect();
        if hidden.is_empty() {
            body.push(Self::tweaks_note(t("Rien de masqué sur ce site.", "Nothing hidden on this site.")));
            return body;
        }
        body.push(Self::tweaks_heading(format!("{} ({})", t("Masqués sur ce site", "Hidden on this site"), hidden.len())));
        for (row, (site, index, hide)) in hidden.into_iter().enumerate().rev() {
            let label = if hide.label.is_empty() { hide.selector.clone() } else { hide.label.clone() };
            body.push(
                div()
                    .id(("tweaks-hidden", row))
                    .h(px(32.))
                    .pl(px(10.))
                    .pr(px(3.))
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(6.))
                    .rounded(px(9.))
                    .hover(|style| style.bg(rgba(th().hover)))
                    .child(div().flex_1().min_w_0().overflow_hidden().line_clamp(1).text_ellipsis().text_size(px(12.5)).child(label))
                    .child(
                        div()
                            .id(("tweaks-restore", row))
                            .h(px(24.))
                            .px(px(9.))
                            .flex()
                            .flex_none()
                            .items_center()
                            .rounded(px(8.))
                            .text_size(px(11.5))
                            .text_color(rgb(th().dim))
                            .cursor_pointer()
                            .hover(|style| style.bg(rgba(0xffffff17)).text_color(rgb(th().text)))
                            .on_click(cx.listener(move |this, _, _, cx| this.tweaks_restore(&site, index, cx)))
                            .child(t("Rétablir", "Restore")),
                    )
                    .into_any_element(),
            );
        }
        body
    }

    fn tweaks_colors_body(&self, site: &tweaks::Site, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let dark = site.dark;
        let choice = |this: &Self, index: usize, fr: &'static str, en: &'static str, value: Dark, cx: &mut Context<Self>| {
            this.pill(("tweaks-dark", index), t(fr, en), dark == value, cx, move |this, _, cx| {
                this.tweaks_edit(cx, |site| site.dark = value)
            })
        };
        let auto = if self.tweaks.store.dark_all {
            t("Sombre forcé partout : « Jamais » en dispense ce site.", "Dark is forced everywhere: “Never” exempts this site.")
        } else {
            t("« Toujours » assombrit ce site même s'il n'a pas de thème sombre.", "“Always” darkens this site even if it has no dark theme.")
        };
        vec![
            Self::tweaks_heading(t("Sombre", "Dark")),
            div()
                .flex()
                .gap(px(6.))
                .child(choice(self, 0, "Comme réglé", "As set", Dark::Auto, cx))
                .child(choice(self, 1, "Toujours", "Always", Dark::On, cx))
                .child(choice(self, 2, "Jamais", "Never", Dark::Off, cx))
                .into_any_element(),
            Self::tweaks_note(auto),
            Self::tweaks_heading(t("Couleurs", "Colours")),
            self.tweaks_stepper("tweaks-hue", t("Teinte", "Hue"), format!("{:+}°", site.hue), site.hue != 0, cx, |site, by| {
                site.hue = if by == 0 { 0 } else { stepped(site.hue, by, HUE) }
            }),
            self.tweaks_stepper("tweaks-contrast", t("Contraste", "Contrast"), format!("{} %", site.contrast), site.contrast != 100, cx, |site, by| {
                site.contrast = if by == 0 { 100 } else { stepped(site.contrast, by, PERCENT) }
            }),
            self.tweaks_stepper(
                "tweaks-brightness",
                t("Luminosité", "Brightness"),
                format!("{} %", site.brightness),
                site.brightness != 100,
                cx,
                |site, by| site.brightness = if by == 0 { 100 } else { stepped(site.brightness, by, PERCENT) },
            ),
            Self::tweaks_note(t(
                "Les photos et les vidéos gardent leurs couleurs.",
                "Photos and videos keep their colours.",
            )),
        ]
    }

    fn tweaks_text_body(&self, site: &tweaks::Site, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let fonts = FONTS.iter().enumerate().map(|(index, (name, _))| {
            let label = if name.is_empty() { t("Celle du site", "Site's own") } else { name };
            let pill = self.pill(("tweaks-font", index), label, site.font == *name, cx, move |this, _, cx| {
                this.tweaks_edit(cx, |site| site.font = name.to_string())
            });
            // (chaque police se montre dans son dessin)
            if name.is_empty() { pill } else { div().font_family(*name).child(pill).into_any_element() }
        });
        vec![
            Self::tweaks_heading(t("Police", "Font")),
            div().flex().flex_wrap().gap(px(6.)).children(fonts).into_any_element(),
            Self::tweaks_heading(t("Taille", "Size")),
            self.tweaks_stepper("tweaks-size", t("Taille du texte", "Text size"), format!("{} %", site.text_size), site.text_size != 100, cx, |site, by| {
                site.text_size = if by == 0 { 100 } else { stepped(site.text_size, by, TEXT_SIZE) }
            }),
            Self::tweaks_note(t(
                "Seul le texte grossit, pas les images (pour tout agrandir : Ctrl et +). Certains sites fixent leurs tailles et ne suivent pas.",
                "Only text grows, not images (to enlarge everything: Ctrl and +). Some sites fix their sizes and do not follow.",
            )),
        ]
    }

    fn tweaks_css_body(&self, site: &tweaks::Site, width: f32, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut body = vec![
            Self::tweaks_heading(t("Votre CSS pour ce site", "Your CSS for this site")),
            // (le champ coupe un texte plus long que lui, bord compris)
            div().w(px(width)).h(px(30.)).flex_none().rounded(px(9.)).overflow_hidden().child(self.field("tweaks-css", &self.tweaks.css, width, cx)).into_any_element(),
        ];
        // Le site lui-même n'est pas « externe » : la page ne bloque que le reste.
        let own = self.tweaks_target().and_then(|(id, _)| self.tweaks_url(id)).map(|url| authority(&url));
        let mut externals = tweaks::external_hosts(&site.css);
        externals.retain(|host| Some(host) != own.as_ref());
        if !externals.is_empty() {
            let allowed = site.external;
            let text = if allowed {
                format!("{} {}", t("Ce CSS charge des fichiers depuis :", "This CSS loads files from:"), externals.join(", "))
            } else {
                format!(
                    "{} {}. {}",
                    t("Ce CSS veut charger des fichiers depuis", "This CSS wants to load files from"),
                    externals.join(", "),
                    t("C'est bloqué : ces sites verraient chacune de vos visites.", "This is blocked: those sites would see each of your visits.")
                )
            };
            body.push(
                div()
                    .p(px(10.))
                    .rounded(px(10.))
                    .bg(rgba(0xffb02e14))
                    .border_1()
                    .border_color(rgba(0xffb02e40))
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .child(div().text_size(px(11.5)).line_height(px(16.)).child(text))
                    .child(
                        div()
                            .flex()
                            .gap(px(6.))
                            .child(self.pill("tweaks-ext-off", t("Bloquer", "Block"), !allowed, cx, |this, _, cx| {
                                this.tweaks_edit(cx, |site| site.external = false)
                            }))
                            .child(self.pill("tweaks-ext-on", t("Autoriser", "Allow"), allowed, cx, |this, _, cx| {
                                this.tweaks_edit(cx, |site| site.external = true)
                            })),
                    )
                    .into_any_element(),
            );
        }
        let lines = tweaks::pretty_css(&site.css);
        if lines.is_empty() {
            body.push(Self::tweaks_note(t(
                "Collez ou tapez du CSS : il s'applique au fil de la frappe, sur ce site seulement. Jamais de JavaScript.",
                "Paste or type CSS: it applies as you type, on this site only. Never JavaScript.",
            )));
        } else {
            let more = lines.len().saturating_sub(14);
            body.push(
                div()
                    .p(px(10.))
                    .rounded(px(10.))
                    .bg(rgba(0x00000030))
                    .flex()
                    .flex_col()
                    .font_family("Consolas")
                    .text_size(px(11.5))
                    .line_height(px(16.))
                    .text_color(rgb(th().dim))
                    .children(lines.into_iter().take(14).map(|line| {
                        // (les espaces de tête comptent : c'est l'indentation)
                        let indent = line.len() - line.trim_start().len();
                        div()
                            .pl(px(indent as f32 * 6.5))
                            .overflow_hidden()
                            .line_clamp(1)
                            .text_ellipsis()
                            .child(line.trim_start().to_string())
                    }))
                    .when(more > 0, |code| code.child(format!("… (+{more})")))
                    .into_any_element(),
            );
        }
        body
    }

    pub(super) fn tweaks_panel(&self, bounds: Bounds<Pixels>, cx: &mut Context<Self>) -> AnyElement {
        let target = self.tweaks_target();
        let host = target.as_ref().map(|(_, host)| host.clone());
        let key = host.as_ref().map(|host| self.tweaks.store.key_for(host));
        let site = key.as_ref().map(|key| self.tweaks.store.site(key)).unwrap_or_default();
        let on = site.on;
        let has_any = host.as_ref().is_some_and(|host| !self.tweaks.store.covering(host).is_empty());
        let inner = f32::from(bounds.size.width) - 28.0;

        let header = div()
            .h(px(46.))
            .flex_none()
            .pl(px(14.))
            .pr(px(8.))
            .flex()
            .items_center()
            .gap(px(8.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_baseline()
                    .gap(px(7.))
                    .child(div().flex_none().text_size(px(13.)).child(t("Retouches", "Tweaks")))
                    .child(
                        div()
                            .min_w_0()
                            .overflow_hidden()
                            .line_clamp(1)
                            .text_ellipsis()
                            .text_size(px(12.))
                            .text_color(rgb(th().dim))
                            .child(key.clone().unwrap_or_default()),
                    ),
            )
            .when(key.is_some(), |header| {
                // L'interrupteur du site : tout garder, mais ne rien appliquer.
                header.child(
                    div()
                        .id("tweaks-switch")
                        .h(px(24.))
                        .px(px(10.))
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap(px(6.))
                        .rounded(px(12.))
                        .text_size(px(11.5))
                        .cursor_pointer()
                        .bg(rgba(if on { 0xffffff1c } else { 0xffffff0a }))
                        .text_color(rgb(if on { th().text } else { th().dim }))
                        .hover(|style| style.bg(rgba(0xffffff26)))
                        .on_click(cx.listener(move |this, _, _, cx| this.tweaks_edit(cx, |site| site.on = !on)))
                        .child(div().size(px(6.)).rounded(px(3.)).bg(rgba(if on { 0x6fd08cff } else { 0xffffff40 })))
                        .child(if on { t("Activées", "On") } else { t("En pause", "Paused") }),
                )
            })
            .child(self.tweaks_icon("tweaks-close", "\u{E8BB}", cx, |this, _, cx| this.close_tweaks(cx)));

        let mut body: Vec<AnyElement> = Vec::new();
        if let Some(error) = self.tweaks.error {
            body.push(Self::tweaks_note(match error {
                LoadError::Broken => t(
                    "Le fichier des retouches était illisible : une copie est gardée (tweaks.json.bad) et on repart de zéro.",
                    "The tweaks file could not be read: a copy is kept (tweaks.json.bad) and we start afresh.",
                ),
                LoadError::Newer => t(
                    "Ces retouches viennent d'une version plus récente de Vela : les changements faits ici ne seront pas enregistrés.",
                    "These tweaks come from a newer version of Vela: changes made here will not be saved.",
                ),
            }));
        }
        if self.private {
            body.push(Self::tweaks_note(t(
                "Fenêtre privée : vos retouches s'appliquent, mais rien de ce que vous changez ici n'est enregistré.",
                "Private window: your tweaks apply, but nothing you change here is saved.",
            )));
        }
        if self.tweaks.refused {
            body.push(Self::tweaks_note(t(
                "Cette page refuse les styles ajoutés : les retouches ne s'y appliquent pas.",
                "This page rejects added styles: tweaks do not apply here.",
            )));
        }
        match &host {
            None => body.push(Self::tweaks_note(t(
                "Pas de retouches sur cette page : elles valent pour les sites web.",
                "No tweaks on this page: they are for websites.",
            ))),
            Some(_) if !on => body.push(Self::tweaks_note(t(
                "Les retouches de ce site sont en pause : rien n'est appliqué, rien n'est perdu.",
                "Tweaks for this site are paused: nothing is applied, nothing is lost.",
            ))),
            Some(host) => body.extend(match self.tweaks.mode {
                Mode::Hide => self.tweaks_hide_body(host, cx),
                Mode::Colors => self.tweaks_colors_body(&site, cx),
                Mode::Text => self.tweaks_text_body(&site, cx),
                Mode::Css => self.tweaks_css_body(&site, inner, cx),
            }),
        }

        let mode = self.tweaks.mode;
        let tabs = div().flex_none().px(px(12.)).pb(px(8.)).flex().gap(px(5.)).children(MODES.iter().enumerate().map(
            |(index, (value, _, fr, en))| {
                let value = *value;
                self.pill(("tweaks-mode", index), t(fr, en), mode == value, cx, move |this, window, cx| {
                    this.tweaks_set_mode(value, window, cx)
                })
            },
        ));

        let link = |id: &'static str, label: &'static str, enabled: bool| {
            div()
                .id(id)
                .h(px(26.))
                .px(px(9.))
                .flex()
                .items_center()
                .rounded(px(8.))
                .text_size(px(11.5))
                .text_color(rgb(th().dim))
                .when(enabled, |link| link.cursor_pointer().hover(|style| style.bg(rgba(th().hover)).text_color(rgb(th().text))))
                .when(!enabled, |link| link.opacity(0.45))
                .child(label)
        };
        let footer = div()
            .h(px(40.))
            .flex_none()
            .px(px(8.))
            .flex()
            .items_center()
            .justify_between()
            .border_t_1()
            .border_color(rgba(th().stroke))
            .child(
                link("tweaks-clear", t("Tout effacer pour ce site", "Clear all for this site"), has_any)
                    .when(has_any, |link| link.on_click(cx.listener(|this, _, _, cx| this.tweaks_clear_here(cx)))),
            )
            .when(!self.private, |footer| {
                footer.child(link("tweaks-all", t("Tous les sites", "All sites"), true).on_click(cx.listener(|this, _, _, cx| {
                    this.close_tweaks(cx);
                    this.panel = Some(settings_view::Section::Appearance);
                    cx.notify();
                })))
            });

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
            .flex()
            .flex_col()
            .text_color(rgb(th().text))
            .child(header)
            .child(tabs)
            .child(
                div()
                    .id("tweaks-body")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .px(px(14.))
                    .pb(px(12.))
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .children(body),
            )
            .child(footer)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn authority_keeps_the_port_and_drops_the_rest() {
        assert_eq!(authority("http://127.0.0.1:9441/a?b#c"), "127.0.0.1:9441");
        assert_eq!(authority("https://user@WWW.Example.com/"), "www.example.com");
    }

    #[test]
    fn steps_stay_in_bounds() {
        assert_eq!(stepped(0, 1, HUE), 15);
        assert_eq!(stepped(180, 1, HUE), 180);
        assert_eq!(stepped(-180, -1, HUE), -180);
        assert_eq!(stepped(100, -1, PERCENT), 95);
        assert_eq!(stepped(200, 1, TEXT_SIZE), 200);
    }

    #[test]
    fn pick_code_is_guarded_and_carries_the_round() {
        let code = pick_code(7);
        assert!(code.starts_with("typeof __velaTweaks==='object'?"));
        assert!(code.contains("\"n\":7"));
        assert!(code.ends_with(":''"));
        // (rien de la page n'entre dans ce code : seulement nos libellés)
        assert!(!code.contains('<'));
    }

    #[test]
    fn every_mode_has_a_test_name() {
        for (mode, id, ..) in MODES {
            assert_eq!(MODES.iter().find(|(_, other, ..)| *other == id).map(|found| found.0), Some(mode));
        }
    }
}
