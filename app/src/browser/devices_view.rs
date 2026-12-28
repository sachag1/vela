//! Les appareils du compte dans la fenêtre : la synchronisation en direct,
//! ce qu'elle partage, la liste des appareils, et les onglets ouverts sur
//! les autres, qu'on peut reprendre ici au même endroit.

use std::collections::HashMap;

use gpui::{div, prelude::*, px, rgb, rgba, AnyElement, Context, Entity, SharedString, Window};
use vela_shell::trace::mark;

use super::{settings_view::Section, Browser};
use crate::one_line::one_line;
use crate::{
    account::Account,
    command_bar::{Action, Row},
    dev::t,
    engine::{Cmd, Event, TabId},
    settings::th,
    store::{self, Kind},
    sync::{
        self,
        model::{self, Device, OpenTab, OpenTabs},
        Live, Status,
    },
    text_input::TextInput,
};

const PRIVACY: &str = "https://github.com/sachag1/vela/blob/main/PRIVACY.md";
const ICON_DEVICE: &str = "\u{E7F4}";

// En battements de 16 ms.
const PUBLISH_EVERY: u64 = 30; // regarder si les onglets ont changé : 0,5 s

pub(super) struct LiveState {
    pub live: Live,
    /// Où en est chaque onglet : l'adresse concernée, la part défilée,
    /// l'instant de la vidéo.
    positions: HashMap<TabId, (String, f64, Option<f64>)>,
    /// Les onglets repris d'un autre appareil, à remettre au même endroit
    /// quand leur page sera chargée : la part défilée, l'instant de la vidéo.
    resume: HashMap<TabId, (f64, f64)>,
    name: Entity<TextInput>,
    renaming: bool,
    /// L'appareil dont on montre les onglets, et celui qu'on s'apprête à
    /// retirer.
    expanded: Option<String>,
    removing: Option<String>,
}

impl LiveState {
    pub fn new(private: bool, cx: &mut Context<Browser>) -> Self {
        Self {
            live: Live::start(private),
            positions: HashMap::new(),
            resume: HashMap::new(),
            name: cx.new(|cx| TextInput::new(("Nom de cet appareil", "Name of this device"), cx)),
            renaming: false,
            expanded: None,
            removing: None,
        }
    }
}

impl LiveState {
    /// Un onglet retiré d'ici : sa position et sa reprise ne servent plus.
    pub fn forget(&mut self, id: TabId) {
        self.positions.remove(&id);
        self.resume.remove(&id);
    }

    /// La page d'un onglet va être refaite : elle reviendra au même endroit.
    pub fn come_back(&mut self, id: TabId, url: &str) {
        if let Some((_, scroll, time)) = self.positions.get(&id).filter(|(known, ..)| known == url) {
            // (-1 : ne pas toucher au lecteur)
            let time = time.filter(|_| !model::site_resumes_itself(url)).unwrap_or(-1.0);
            self.resume.insert(id, (*scroll, time));
        }
    }
}

/// « 12:34 » ou « 1:02:03 ».
fn clock(seconds: f64) -> String {
    let seconds = seconds as u64;
    let (hours, minutes, seconds) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if hours > 0 { format!("{hours}:{minutes:02}:{seconds:02}") } else { format!("{minutes}:{seconds:02}") }
}

/// « vu à l'instant », « vu il y a 3 h ».
fn seen(seconds_ago: u64) -> String {
    let (count, french, english) = match seconds_ago {
        0..120 => return t("vu à l'instant", "seen just now").to_string(),
        120..3600 => (seconds_ago / 60, "min", "min"),
        3600..172_800 => (seconds_ago / 3600, "h", "h"),
        _ => (seconds_ago / 86_400, "j", "d"),
    };
    format!("{} {count} {}{}", t("vu il y a", "seen"), t(french, english), t("", " ago"))
}

impl Browser {
    // ---------- ce que cet appareil publie ----------

    /// Les onglets ouverts ici, tels que les autres appareils les verront.
    /// Seulement des pages du web, jamais leur contenu.
    fn open_tabs(&self) -> OpenTabs {
        let tabs = self
            .tabs
            .iter()
            .filter(|tab| model::shareable(&tab.url) && tab.url.len() < 2000 && (tab.kind == Kind::Normal || tab.loaded))
            .take(200)
            .map(|tab| {
                let position = self.live.positions.get(&tab.id).filter(|(url, ..)| *url == tab.url);
                OpenTab {
                    id: tab.id,
                    space: tab.space.clone(),
                    url: tab.url.clone(),
                    title: tab.title.chars().take(200).collect(),
                    pinned: tab.kind != Kind::Normal,
                    scroll: position.map_or(0.0, |position| position.1),
                    time: position.and_then(|position| position.2),
                }
            })
            .collect();
        OpenTabs { v: 1, tabs, active: self.active }
    }

    /// Les types de données partagés par cet ordinateur.
    pub(super) fn sync_kinds(&self) -> model::Kinds {
        self.live.live.kinds()
    }

    /// La synchronisation est-elle coupée en entier sur cet ordinateur ?
    pub(super) fn sync_paused(&self) -> bool {
        !self.private && !self.live.live.prefs.enabled
    }

    /// À chaque battement : ce que le fil de synchronisation a appris, et ce
    /// qu'il doit publier.
    pub(super) fn live_tick(&mut self, cx: &mut Context<Self>) {
        if self.private {
            return;
        }
        let (events, changed) = self.live.live.poll();
        for event in events {
            match event {
                sync::Event::Shared(at) => {
                    // (sa propre écriture revient aussi : sa date est connue)
                    let known = self.account.account.as_ref().is_some_and(|account| !at.is_empty() && account.synced == at);
                    if !known {
                        mark("direct : le compte a changé ailleurs");
                        self.sync_soon(cx);
                    }
                }
                sync::Event::Revoked => {
                    Account::forget("appareil retiré du compte");
                    self.account.account = None;
                    self.docs_forget();
                    self.live.live.reset_device();
                    self.say(t("Cet appareil a été retiré du compte", "This device was removed from the account"));
                }
                sync::Event::Expired => {
                    if self.account.account.take().is_some() {
                        Account::forget("session fermée par le service");
                        self.docs_forget();
                        self.say(t("Session expirée : reconnectez-vous", "Session expired: please sign in again"));
                    }
                }
                sync::Event::Failed(error) => self.say(format!("{} : {error}", t("Impossible", "Failed"))),
                sync::Event::Status(_) | sync::Event::Devices(_) | sync::Event::Tabs(_) => {}
                other => self.docs_event(other),
            }
        }
        if changed {
            cx.notify();
        }
        let prefs = &self.live.live.prefs;
        if self.every(PUBLISH_EVERY) && self.account.account.is_some() && prefs.enabled && self.live.live.kinds().tabs {
            let tabs = self.open_tabs();
            self.live.live.publish(tabs);
        }
    }

    /// Ce que le moteur dit et qui concerne la reprise : où en est une page,
    /// et la fin du chargement d'un onglet repris d'ailleurs.
    pub(super) fn live_event(&mut self, event: &Event) {
        match *event {
            Event::Position { id, scroll, time } if !self.private => {
                if let Some(url) = self.tab(id).map(|tab| tab.url.clone()) {
                    self.live.positions.insert(id, (url, scroll, time));
                }
            }
            Event::Loading { id, loading: false } => {
                if let Some((scroll, time)) = self.live.resume.remove(&id) {
                    self.engine.send(Cmd::Restore { id, scroll, time });
                }
            }
            Event::Closed { id } => {
                self.live.positions.remove(&id);
                self.live.resume.remove(&id);
            }
            _ => {}
        }
    }

    // ---------- reprendre ici ----------

    /// Ouvre ici un onglet d'un autre appareil, au même endroit : la page
    /// défilée pareil, la vidéo au même instant quand le site le permet.
    fn continue_here(&mut self, tab: &OpenTab, window: &mut Window, cx: &mut Context<Self>) {
        self.panel = None;
        // Le compte l'a peut-être déjà amené ici : on le reprend au lieu d'en
        // ouvrir un second (la position ne s'applique qu'à une page pas encore
        // chargée).
        if let Some((id, loaded)) = self.tabs.iter().find(|here| here.url == tab.url).map(|here| (here.id, here.loaded)) {
            if !loaded {
                self.resume_on(id, tab);
            }
            self.select(id, window, cx);
            return;
        }
        let id = self.open(model::resume_url(&tab.url, tab.time), window, cx);
        self.resume_on(id, tab);
    }

    fn resume_on(&mut self, id: TabId, tab: &OpenTab) {
        // YouTube reprend par son adresse, Netflix par son propre compte :
        // on n'y déplace pas le lecteur.
        let by_address = model::resume_url(&tab.url, tab.time) != tab.url;
        let time = tab.time.filter(|_| !by_address && !model::site_resumes_itself(&tab.url)).unwrap_or(-1.0);
        if tab.scroll > 0.0 || time > 0.0 {
            self.live.resume.insert(id, (tab.scroll, time));
        }
    }

    /// Une adresse choisie dans la barre de commande : si c'est celle d'un
    /// onglet d'un autre appareil, la page reprend où il en était.
    pub(super) fn resume_if_remote(&mut self, id: TabId, url: &str) {
        let found = self
            .live
            .live
            .remote
            .iter()
            .flat_map(|device| &device.data.tabs)
            .find(|tab| model::resume_url(&tab.url, tab.time) == url)
            .cloned();
        if let Some(tab) = found {
            self.resume_on(id, &tab);
        }
    }

    /// Les onglets des autres appareils qui répondent à ce qui est tapé dans
    /// la barre de commande.
    pub(super) fn remote_rows(&self, typed: &str) -> Vec<Row> {
        let wanted = typed.trim().to_lowercase();
        if wanted.chars().count() < 2 || self.private {
            return Vec::new();
        }
        let mut rows: Vec<Row> = Vec::new();
        for device in &self.live.live.remote {
            let name = self.live.live.devices.iter().find(|known| known.id == device.device).map_or("", |known| known.name.as_str());
            for tab in &device.data.tabs {
                let matches = tab.title.to_lowercase().contains(&wanted) || store::display_host(&tab.url).to_lowercase().contains(&wanted);
                let url = model::resume_url(&tab.url, tab.time);
                if !matches || rows.iter().any(|row| matches!(&row.action, Action::Go(known) if *known == url)) {
                    continue;
                }
                rows.push(Row {
                    icon: ICON_DEVICE,
                    title: if tab.title.is_empty() { store::display_host(&tab.url).to_string() } else { tab.title.clone() },
                    detail: format!("{} · {name}", store::display_host(&tab.url)),
                    hint: t("Reprendre ici", "Continue here").into(),
                    action: Action::Go(url),
                    new_tab: true,
                });
                if rows.len() == 3 {
                    return rows;
                }
            }
        }
        rows
    }

    // ---------- réglages ----------

    fn set_kinds(&mut self, change: impl Fn(&mut model::Kinds)) {
        let before = self.live.live.prefs.kinds;
        change(&mut self.live.live.prefs.kinds);
        let after = self.live.live.prefs.kinds;
        // Un type remis en route : ce que le compte a reçu pendant qu'il était
        // coupé n'a pas été appliqué ici, la version commune ne vaut plus.
        // Sans elle, la prochaine synchronisation fusionne (le compte l'emporte
        // pour les réglages, union pour le reste) au lieu d'écraser le compte.
        if let Some(account) = self.account.account.as_mut()
            && ((after.settings && !before.settings) || (after.spaces && !before.spaces) || (after.pinned && !before.pinned))
        {
            account.base = None;
            account.synced.clear();
            // (les jetons du fichier sont peut-être plus récents que ceux d'ici)
            // (à part : un renouvellement en cours ferait attendre la fenêtre)
            let mut account = account.clone();
            std::thread::spawn(move || account.save_sync());
        }
        self.live.live.configure();
    }

    fn rename_device(&mut self, cx: &mut Context<Self>) {
        let name: String = self.live.name.read(cx).text().trim().chars().take(60).collect();
        self.live.renaming = false;
        if !name.is_empty() && name != self.live.live.prefs.name {
            self.live.live.prefs.name = name;
            self.live.live.configure();
        }
    }

    pub(super) fn devices_enter(&mut self, cx: &mut Context<Self>) {
        if self.live.renaming {
            self.rename_device(cx);
            cx.notify();
        }
    }

    /// Avant une déconnexion : cet appareil quitte le compte, ses onglets
    /// sont effacés du service.
    pub(super) fn leave_account(&mut self) {
        self.live.live.leave();
        self.live.expanded = None;
        self.live.removing = None;
    }

    pub(super) fn device_id(&self) -> String {
        self.live.live.prefs.device.clone()
    }

    pub(super) fn live_account_changed(&self) {
        self.live.live.account_changed();
    }

    #[cfg_attr(not(feature = "dev-tools"), allow(dead_code))]
    pub(super) fn live_dev_action(&mut self, argument: &str, window: &mut Window, cx: &mut Context<Self>) {
        let other = self.live.live.devices.iter().find(|device| device.id != self.live.live.prefs.device).map(|device| device.id.clone());
        match argument {
            "off" | "on" => {
                self.live.live.prefs.enabled = argument == "on";
                self.live.live.configure();
            }
            "history-off" => self.set_kinds(|kinds| kinds.history = false),
            "history-on" => self.set_kinds(|kinds| kinds.history = true),
            "bookmarks-off" => self.set_kinds(|kinds| kinds.bookmarks = false),
            "bookmarks-on" => self.set_kinds(|kinds| kinds.bookmarks = true),
            "extensions-off" => self.set_kinds(|kinds| kinds.extensions = false),
            "extensions-on" => self.set_kinds(|kinds| kinds.extensions = true),
            "settings-off" => self.set_kinds(|kinds| kinds.settings = false),
            "settings-on" => self.set_kinds(|kinds| kinds.settings = true),
            "pinned-on" => self.set_kinds(|kinds| kinds.pinned = true),
            "spaces-on" => self.set_kinds(|kinds| kinds.spaces = true),
            "clear-history" => self.clear_history(),
            "tabs-off" => self.set_kinds(|kinds| kinds.tabs = false),
            "tabs-on" => self.set_kinds(|kinds| kinds.tabs = true),
            "spaces-off" => self.set_kinds(|kinds| kinds.spaces = false),
            "pinned-off" => self.set_kinds(|kinds| kinds.pinned = false),
            "expand" => self.live.expanded = other,
            "panel-off" => self.panel = None,
            "remove" => {
                if let Some(device) = other {
                    self.live.live.revoke(&device);
                }
            }
            "confirm-remove" => self.live.removing = other,
            "continue" => {
                let tab = self.live.live.remote.iter().flat_map(|device| &device.data.tabs).find(|tab| !tab.pinned).cloned();
                if let Some(tab) = tab {
                    self.continue_here(&tab, window, cx);
                }
            }
            "state" => {
                let live = &self.live.live;
                let tabs: Vec<String> = live.remote.iter().map(|device| format!("{}={}", device.device, device.data.tabs.len())).collect();
                mark(&format!("direct : état {:?}, {} appareil(s), onglets {tabs:?}", live.status, live.devices.len()));
            }
            name => {
                if let Some(name) = name.strip_prefix("rename=") {
                    self.live.live.prefs.name = name.to_string();
                    self.live.live.configure();
                }
            }
        }
    }

    /// Un onglet d'un autre appareil : un clic le reprend ici.
    fn remote_tab_row(&self, device: &str, index: usize, tab: &OpenTab, cx: &mut Context<Self>) -> AnyElement {
        let host = store::display_host(&tab.url).to_string();
        let letter = host.chars().next().unwrap_or('•').to_uppercase().to_string();
        let title = if tab.title.is_empty() { host.clone() } else { tab.title.clone() };
        let mut detail = host;
        match tab.time {
            Some(time) if time >= 5.0 => detail.push_str(&format!(" · {} {}", t("vidéo à", "video at"), clock(time))),
            _ if tab.scroll >= 0.02 => detail.push_str(&format!(" · {} {} %", t("lu à", "read to"), (tab.scroll * 100.0).round())),
            _ => {}
        }
        if tab.pinned {
            detail.push_str(t(" · épinglé", " · pinned"));
        }
        let opened = tab.clone();
        div()
            .id(SharedString::from(format!("remote-{device}-{index}")))
            .h(px(40.))
            .px(px(10.))
            .flex()
            .flex_none()
            .items_center()
            .gap(px(10.))
            .rounded(px(9.))
            .cursor_pointer()
            .hover(|style| style.bg(rgba(0xffffff12)))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.continue_here(&opened, window, cx);
                cx.notify();
            }))
            .child(
                div()
                    .size(px(18.))
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .rounded(px(6.))
                    .bg(rgba(0xffffff1f))
                    .text_size(px(11.))
                    .child(letter),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(div().text_size(px(12.)).overflow_hidden().child(one_line(title)))
                    .child(div().text_size(px(11.)).text_color(rgb(th().dim)).overflow_hidden().child(one_line(detail))),
            )
            .child(div().flex_none().text_size(px(11.)).text_color(rgb(th().dim)).child(t("Reprendre ici", "Continue here")))
            .into_any_element()
    }

    fn device_rows(&self, device: &Device, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let live = &self.live.live;
        let id = device.id.clone();
        if device.id == live.prefs.device {
            let controls = if self.live.renaming {
                vec![
                    self.field("device-name", &self.live.name, 170., cx),
                    self.pill("device-name-ok", "OK", true, cx, |this, _, cx| this.rename_device(cx)),
                ]
            } else {
                vec![self.pill("device-rename", t("Renommer", "Rename"), false, cx, |this, window, cx| {
                    this.live.renaming = true;
                    let name = this.live.live.prefs.name.clone();
                    let field = this.live.name.clone();
                    field.update(cx, |field, cx| field.set_text(&name, true, cx));
                    this.focus_field(&field, window, cx);
                })]
            };
            return vec![Self::setting(live.prefs.name.clone(), t("Cet appareil", "This device"), controls)];
        }

        let remote = live.remote.iter().find(|remote| remote.device == device.id);
        let count = remote.map_or(0, |remote| remote.data.tabs.len());
        // Le dernier signe de vie : sa présence, ou ses onglets s'ils ont
        // bougé depuis.
        let last = model::seconds(&device.last_seen).max(remote.and_then(|remote| model::seconds(&remote.updated_at)));
        let mut detail = last.map_or_else(String::new, |last| seen(store::now().saturating_sub(last)));
        if live.prefs.kinds.tabs {
            let tabs = match count {
                0 => t("aucun onglet ouvert", "no open tabs").to_string(),
                1 => t("1 onglet ouvert", "1 open tab").to_string(),
                count => format!("{count} {}", t("onglets ouverts", "open tabs")),
            };
            detail = if detail.is_empty() { tabs } else { format!("{detail} · {tabs}") };
        }
        let expanded = self.live.expanded.as_deref() == Some(device.id.as_str());
        let mut controls = Vec::new();
        if self.live.removing.as_deref() == Some(device.id.as_str()) {
            controls.push(self.pill(SharedString::from(format!("remove-yes-{id}")), t("Retirer et déconnecter", "Remove and sign out"), true, cx, {
                let id = id.clone();
                move |this, _, _| {
                    this.live.live.revoke(&id);
                    this.live.removing = None;
                }
            }));
            controls.push(self.pill(SharedString::from(format!("remove-no-{id}")), t("Annuler", "Cancel"), false, cx, |this, _, _| this.live.removing = None));
        } else {
            if count > 0 {
                controls.push(self.choice(SharedString::from(format!("tabs-{id}")), t("Onglets", "Tabs"), expanded, cx, {
                    let id = id.clone();
                    move |this, _, _| this.live.expanded = if this.live.expanded.as_deref() == Some(id.as_str()) { None } else { Some(id.clone()) }
                }));
            }
            controls.push(self.pill(SharedString::from(format!("remove-{id}")), t("Retirer", "Remove"), false, cx, {
                let id = id.clone();
                move |this, _, _| this.live.removing = Some(id.clone())
            }));
        }
        let name = if device.name.is_empty() { t("Appareil sans nom", "Unnamed device").to_string() } else { device.name.clone() };
        let mut rows = vec![Self::setting_apart(name, detail, controls)];
        if let Some(remote) = remote.filter(|_| expanded && count > 0) {
            rows.push(
                div()
                    .py(px(6.))
                    .flex()
                    .flex_col()
                    .border_b_1()
                    .border_color(rgba(th().stroke))
                    .children(remote.data.tabs.iter().enumerate().map(|(index, tab)| self.remote_tab_row(&device.id, index, tab, cx)))
                    .into_any_element(),
            );
        }
        rows
    }

    pub(super) fn devices_rows(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let privacy = self.pill("devices-privacy", t("Confidentialité", "Privacy"), false, cx, |this, window, cx| this.open_link(PRIVACY, window, cx));
        if self.account.account.is_none() {
            return vec![Self::setting(
                t("Synchronisation en direct", "Live sync"),
                t(
                    "Connectez-vous à un compte Vela pour retrouver vos espaces et vos onglets sur vos autres appareils, à l'endroit où vous les avez laissés.",
                    "Sign in to a Vela account to find your spaces and tabs on your other devices, right where you left them.",
                ),
                vec![self.pill("devices-sign-in", t("Compte", "Account"), true, cx, |this, _, _| this.panel = Some(Section::Account)), privacy],
            )];
        }

        let live = &self.live.live;
        let others = live.devices.len().saturating_sub(1);
        let state = match &live.status {
            Status::Off => t("Coupée : rien n'est envoyé ni reçu depuis cet appareil.", "Off: nothing is sent or received from this device.").to_string(),
            Status::SignedOut | Status::Connecting => t("Connexion…", "Connecting…").to_string(),
            Status::Live => match others {
                0 => t("En direct. Aucun autre appareil pour l'instant.", "Live. No other device yet.").to_string(),
                1 => t("En direct avec 1 autre appareil.", "Live with 1 other device.").to_string(),
                count => format!("{} {count} {}", t("En direct avec", "Live with"), t("autres appareils.", "other devices.")),
            },
            Status::Waiting(error) => format!(
                "{} ({error})",
                t("Hors ligne : ce qui change ici partira au retour de la connexion", "Offline: what changes here will be sent when the connection is back")
            ),
        };
        let on = live.prefs.enabled;
        let kinds = live.prefs.kinds;
        let mut rows = vec![
            Self::setting(
                t("Synchronisation en direct", "Live sync"),
                state,
                vec![
                    self.pill(("live", 1usize), t("Activée", "On"), on, cx, |this, _, _| {
                        this.live.live.prefs.enabled = true;
                        this.live.live.configure();
                    }),
                    self.pill(("live", 0usize), t("Désactivée", "Off"), !on, cx, |this, _, _| {
                        this.live.live.prefs.enabled = false;
                        this.live.live.configure();
                    }),
                ],
            ),
            Self::setting(
                t("Ce qui est partagé", "What is shared"),
                t(
                    "Un type éteint n'est ni envoyé ni reçu sur cet appareil ; ce que le compte contient déjà y reste jusqu'à ce que vous l'effaciez (effacer l'historique l'efface partout). Un onglet ouvert : son adresse et son titre ; l'historique : adresses, titres et nombre de visites. Jamais les mots de passe, les cookies ni le contenu des pages, ni rien d'une fenêtre privée. Les données sont chiffrées en transit, pas de bout en bout.",
                    "A type turned off is neither sent nor received on this device; what the account already holds stays there until you clear it (clearing history clears it everywhere). An open tab: its address and title; history: addresses, titles and visit counts. Never passwords, cookies or page content, and nothing from a private window. Data is encrypted in transit, not end-to-end.",
                ),
                vec![privacy],
            ),
        ];
        let types: [(&'static str, &'static str, &'static str, bool); 7] = [
            ("kind-tabs", t("Onglets ouverts", "Open tabs"), t("Les mêmes onglets sur chaque ordinateur, en direct", "The same tabs on every computer, live"), kinds.tabs),
            ("kind-pinned", t("Onglets épinglés", "Pinned tabs"), t("Épinglés et essentiels", "Pinned and essential tabs"), kinds.pinned),
            ("kind-spaces", t("Espaces", "Spaces"), t("Noms, icônes et ordre", "Names, icons and order"), kinds.spaces),
            ("kind-history", t("Historique", "History"), t("Adresses, titres et visites", "Addresses, titles and visits"), kinds.history),
            ("kind-bookmarks", t("Favoris", "Bookmarks"), t("Les pages enregistrées", "Saved pages"), kinds.bookmarks),
            ("kind-extensions", t("Extensions", "Extensions"), t("Celles du Chrome Web Store", "Those from the Chrome Web Store"), kinds.extensions),
            ("kind-settings", t("Réglages", "Settings"), t("Thème, recherche, langue, blocage", "Theme, search, language, blocking"), kinds.settings),
        ];
        for (id, title, detail, state) in types {
            let controls = self.on_off(id, on && state, cx, move |this, value| {
                this.set_kinds(|kinds| match id {
                    "kind-tabs" => kinds.tabs = value,
                    "kind-pinned" => kinds.pinned = value,
                    "kind-spaces" => kinds.spaces = value,
                    "kind-history" => kinds.history = value,
                    "kind-bookmarks" => kinds.bookmarks = value,
                    "kind-extensions" => kinds.extensions = value,
                    _ => kinds.settings = value,
                })
            });
            rows.push(Self::setting(title, detail, controls));
        }
        if !on {
            return rows;
        }
        // Cet appareil d'abord, puis les autres, le plus récemment vu en tête.
        let mut devices: Vec<&Device> = live.devices.iter().collect();
        devices.sort_by(|a, b| (b.id == live.prefs.device).cmp(&(a.id == live.prefs.device)).then(b.last_seen.cmp(&a.last_seen)));
        if devices.is_empty() {
            rows.push(Self::setting(live.prefs.name.clone(), t("Cet appareil", "This device"), Vec::new()));
        }
        for device in devices {
            rows.extend(self.device_rows(device, cx));
        }
        rows
    }
}
