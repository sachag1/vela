//! Le compte Vela dans la fenêtre : se connecter, et garder les espaces, les
//! onglets épinglés et les réglages d'accord avec les autres ordinateurs.

use std::time::Instant;

use gpui::{div, prelude::*, px, rgba, AnyElement, Context, Entity, Focusable, MouseButton, SharedString, Window};
use serde_json::{json, Value};
use vela_shell::trace::mark;
use windows::Win32::{Foundation::HWND, UI::Input::KeyboardAndMouse::SetFocus};

use super::{settings_view::Section, Browser, Tab};
use crate::{
    account::{self, Account, Methods, Outcome},
    dev::t,
    engine::TabId,
    settings::{self, th},
    safe,
    store::{Kind, SavedSpace},
    sync::model,
    text_input::TextInput,
};

const PRIVACY: &str = "https://github.com/sachag1/vela/blob/main/PRIVACY.md";

// En battements de 16 ms.
const CHECK_EVERY: u64 = 250; // regarder si quelque chose a changé ici : 4 s
const PULL_EVERY: u64 = 5600; // demander ce qui a changé ailleurs : 90 s
const RETRY_AFTER: u64 = 1900; // après une erreur : 30 s

pub(super) struct AccountState {
    pub account: Option<Account>,
    methods: Option<Methods>,
    loading_methods: bool,
    email: Entity<TextInput>,
    code: Entity<TextInput>,
    /// L'adresse à laquelle un code vient d'être envoyé.
    sent_to: Option<String>,
    /// Une connexion Google ou GitHub en cours : son onglet, son secret, le
    /// fournisseur.
    oauth: Option<(TabId, String, &'static str)>,
    busy: bool,
    confirm_delete: bool,
    syncing: bool,
    synced_at: Option<Instant>,
    next_pull: u64,
    not_before: u64,
    /// Une synchronisation demandée par la synchronisation en direct.
    asked: bool,
    error: Option<SharedString>,
    /// Pourquoi la dernière connexion n'a pas abouti, tant qu'on n'a pas
    /// réessayé.
    sign_in_error: Option<SharedString>,
}

/// Le compte de cet ordinateur. Si la session ou les réglages ont été trouvés
/// abîmés, ce qui manque ici n'a pas été retiré par l'utilisateur : sans
/// version commune, la prochaine synchronisation complète au lieu d'effacer.
fn trusted_account() -> Option<Account> {
    let mut account = Account::load()?;
    if ["session.json", "settings.json"].into_iter().any(|file| safe::damage(file).is_some()) {
        account.base = None;
        account.synced.clear();
        account.save();
    }
    Some(account)
}

impl AccountState {
    /// Pas de compte ni de synchronisation en navigation privée.
    pub fn new(private: bool, cx: &mut Context<Browser>) -> Self {
        Self {
            account: if private { None } else { trusted_account() },
            methods: None,
            loading_methods: false,
            email: cx.new(|cx| TextInput::new(("vous@exemple.com", "you@example.com"), cx)),
            code: cx.new(|cx| TextInput::new(("Code reçu", "Code received"), cx)),
            sent_to: None,
            oauth: None,
            busy: false,
            confirm_delete: false,
            syncing: false,
            synced_at: None,
            next_pull: 0,
            not_before: 0,
            asked: false,
            error: None,
            sign_in_error: None,
        }
    }
}

impl Browser {
    // ---------- synchronisation ----------

    /// Ce qui se partage dans le document principal du compte : espaces,
    /// épinglés, réglages. Les onglets ouverts, l'historique, les favoris et
    /// les extensions ont leurs propres documents (`open_view`, `history_view`).
    fn sync_document(&self) -> Value {
        // Un type de données coupé dans « Appareils » n'est pas envoyé : on
        // redit pour lui ce que le compte contenait déjà.
        let base = self.account.account.as_ref().and_then(|account| account.base.as_ref());
        model::mask_outgoing(self.whole_document(), base, self.sync_kinds())
    }

    /// Tout ce que cet ordinateur a de partageable, quels que soient les
    /// choix de synchronisation.
    fn whole_document(&self) -> Value {
        let spaces: Vec<Value> = self.spaces.iter().map(|space| json!({ "id": space.id, "name": space.name, "icon": space.icon, "color": space.color })).collect();
        let tabs: Vec<Value> = self
            .tabs
            .iter()
            // (une adresse qui donne accès, ou un fichier d'ici, ne part pas)
            .filter(|tab| tab.kind != Kind::Normal && !tab.is_mark() && model::shareable(&tab.home) && tab.home.len() < 2000)
            .map(|tab| {
                json!({
                    "space": tab.space,
                    "kind": if tab.kind == Kind::Essential { "essential" } else { "pinned" },
                    "title": tab.title,
                    "url": tab.home,
                    // (l'identité de l'onglet : un ordinateur qui le désépingle
                    // ou le ferme parle du même onglet dans les onglets ouverts)
                    "uid": tab.uid,
                })
            })
            .collect();
        json!({
            "v": 1,
            "spaces": spaces,
            "tabs": tabs,
            "settings": {
                "theme": self.settings.theme,
                "glass": self.settings.glass,
                "search": self.settings.search,
                "suggestions": self.settings.suggestions,
                "assistant": self.settings.assistant,
                "blocker_level": self.settings.blocker_level,
            },
        })
    }

    /// Met la fenêtre d'accord avec ce que le compte contient. Les onglets
    /// ordinaires ne bougent pas ; un onglet épinglé retiré ailleurs redevient
    /// un onglet ordinaire s'il est ouvert, et disparaît sinon.
    fn apply_document(&mut self, document: &Value, cx: &mut Context<Self>) {
        let spaces: Vec<SavedSpace> = document["spaces"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|space| {
                Some(SavedSpace {
                    id: space["id"].as_str().filter(|id| !id.is_empty())?.to_string(),
                    name: space["name"].as_str().unwrap_or_default().to_string(),
                    // (absent chez un ordinateur plus ancien : l'icône de son rang)
                    icon: space["icon"].as_str().unwrap_or_default().to_string(),
                    color: space["color"].as_str().unwrap_or_default().to_string(),
                    // (propre à cet ordinateur : le document n'en dit rien)
                    folded: self.spaces.iter().any(|mine| space["id"] == mine.id.as_str() && mine.folded),
                })
            })
            .collect();
        if !spaces.is_empty() {
            let current = self.space_id();
            self.spaces = spaces;
            self.current_space = self.spaces.iter().position(|space| space.id == current).unwrap_or(0);
        }
        let first = self.spaces[0].id.clone();
        // (un onglet épinglé qui est dans le document n'est plus à retirer)
        for entry in document["tabs"].as_array().into_iter().flatten() {
            if let Some(uid) = entry["uid"].as_str() {
                self.docs.closed_pinned.remove(uid);
            }
        }
        let known = |spaces: &[SavedSpace], id: &str| spaces.iter().any(|space| space.id == id);

        // (les favoris ont leurs propres documents : ceux-ci n'y touchent pas)
        let (marks, mut old): (Vec<_>, Vec<_>) = std::mem::take(&mut self.tabs).into_iter().partition(|tab| tab.is_mark());
        let mut tabs = Vec::new();
        for entry in document["tabs"].as_array().into_iter().flatten() {
            // (du web seulement : un document reçu ne fait ouvrir ni fichier
            // ni page interne)
            let Some(url) = entry["url"].as_str().filter(|url| crate::store::is_web_address(url, false)) else {
                continue;
            };
            let kind = if entry["kind"] == "essential" { Kind::Essential } else { Kind::Pinned };
            let mut space = entry["space"].as_str().unwrap_or_default().to_string();
            if kind == Kind::Pinned && !known(&self.spaces, &space) {
                space = first.clone();
            }
            let title = entry["title"].as_str().unwrap_or_default().to_string();
            let uid = entry["uid"].as_str().filter(|uid| !uid.is_empty() && uid.len() <= 64).unwrap_or_default().to_string();
            // (la même identité d'abord : l'onglet a pu changer d'espace entre-temps)
            let same = old
                .iter()
                .position(|tab| tab.kind == kind && !uid.is_empty() && tab.uid == uid)
                .or_else(|| old.iter().position(|tab| tab.kind == kind && tab.home == url && (kind == Kind::Essential || tab.space == space)));
            let tab = match same {
                Some(index) => {
                    let mut tab = old.remove(index);
                    tab.title = title;
                    tab.space = space;
                    if tab.uid.is_empty() {
                        tab.uid = uid;
                    }
                    tab
                }
                None => {
                    // Un onglet ordinaire d'ici, à la même adresse et dans le même
                    // espace, devient l'onglet épinglé : sa page reste.
                    // (ou celui qui porte la même identité : sa page reste aussi)
                    let twin = |tab: &Tab| tab.kind == Kind::Normal && !uid.is_empty() && tab.uid == uid;
                    if let Some(index) = old.iter().position(|tab| twin(tab)).or_else(|| old.iter().position(|tab| tab.kind == Kind::Normal && tab.space == space && tab.url == url)) {
                        let mut tab = old.remove(index);
                        tab.kind = kind;
                        tab.home = url.to_string();
                        tab.title = title;
                        // (l'espace du document : l'ordinateur qui a épinglé l'avait déjà
                        // changé ; en garder un autre ferait renvoyer l'épingle au compte
                        // comme un ajout d'ici, et elle reviendrait après un désépinglage)
                        if kind == Kind::Pinned {
                            tab.space = space.clone();
                        }
                        if tab.uid.is_empty() {
                            tab.uid = uid;
                        }
                        tabs.push(tab);
                        continue;
                    }
                    let id = self.next_id;
                    self.next_id += 1;
                    Tab {
                        id,
                        space,
                        kind,
                        title,
                        url: url.to_string(),
                        home: url.to_string(),
                        icon: None,
                        icon_file: None,
                        loaded: false,
                        loading: false,
                        can_back: false,
                        can_forward: false,
                        name: self.agreed_name(&uid).unwrap_or_default(),
                        uid,
                        folder: String::new(),
                    }
                }
            };
            tabs.push(tab);
        }
        for mut tab in old {
            // (un onglet épinglé que ce PC ne partage pas n'est pas dans le document :
            // ce n'est pas un retrait venu d'ailleurs)
            if tab.kind != Kind::Normal && (!model::shareable(&tab.home) || tab.home.len() >= 2000) {
                tabs.push(tab);
                continue;
            }
            if tab.kind != Kind::Normal {
                // (sans page chargée il disparaît, sauf s'il a une identité : il
                // est peut-être seulement désépinglé ailleurs, et le retirer
                // d'ici serait une fermeture pour les autres ordinateurs ; mais
                // si le compte l'a déjà retiré des onglets ouverts, il est fermé)
                // (jamais celui qu'on regarde)
                let gone = self.docs.closed_pinned.remove(&tab.uid) && self.active != Some(tab.id);
                if model::leftover(true, tab.loaded, !tab.uid.is_empty(), gone) == model::Leftover::Drop {
                    if tab.loaded {
                        self.engine.send(crate::engine::Cmd::Close { id: tab.id });
                    }
                    continue;
                }
                tab.kind = Kind::Normal;
            }
            if !known(&self.spaces, &tab.space) {
                tab.space = first.clone();
            }
            tabs.push(tab);
        }
        tabs.extend(marks);
        self.tabs = tabs;
        self.favorites_resolve();

        let values = &document["settings"];
        if let Some(theme) = values["theme"].as_str().filter(|theme| *theme != self.settings.theme) {
            self.settings.theme = theme.to_string();
            settings::set_theme(theme);
        }
        if let Some(glass) = values["glass"].as_bool() {
            self.settings.glass = glass;
        }
        if let Some(search) = values["search"].as_str() {
            self.settings.search = search.to_string();
        }
        if let Some(suggestions) = values["suggestions"].as_bool() {
            self.settings.suggestions = suggestions;
        }
        if let Some(assistant) = values["assistant"].as_str() {
            self.settings.assistant = assistant.to_string();
        }
        if let Some(level) = values["blocker_level"].as_u64().filter(|level| *level != u64::from(self.settings.blocker_level)) {
            self.settings.blocker_level = level.clamp(2, 3) as u8;
            self.configure_blocker();
        }
        self.settings.save();
        self.save();
        cx.notify();
    }

    /// Une synchronisation, hors du fil de l'interface. `announce` : dire le
    /// résultat (demandée à la main), sinon elle reste silencieuse.
    pub(super) fn sync_now(&mut self, announce: bool, cx: &mut Context<Self>) {
        let Some(mut account) = self.account.account.clone() else { return };
        if self.account.syncing {
            return;
        }
        self.account.syncing = true;
        self.account.next_pull = self.ticks + PULL_EVERY;
        let local = self.sync_document();
        let working = cx.background_spawn(async move {
            let result = account.sync(&local);
            (account, local, result)
        });
        cx.spawn(async move |this, cx| {
            let (account, sent, result) = working.await;
            let _ = this.update(cx, |this, cx| {
                this.account.syncing = false;
                // Déconnecté entre-temps : on ne ramène rien.
                if this.account.account.as_ref().is_none_or(|current| current.user != account.user) {
                    return;
                }
                // (lu avant de remplacer le compte : un type de données coupé
                // y est redit d'après la même version que dans l'envoi)
                let current = this.sync_document();
                this.account.account = Some(account);
                match &result {
                    Ok(Outcome::Same) => mark("compte : rien de nouveau"),
                    Ok(Outcome::Sent) => mark("compte : envoyé"),
                    Ok(Outcome::Received(_)) => mark("compte : reçu d'un autre ordinateur"),
                    Err(error) => mark(&format!("compte : synchronisation impossible ({error})")),
                }
                match result {
                    Ok(outcome) => {
                        this.account.error = None;
                        this.account.synced_at = Some(Instant::now());
                        match outcome {
                            Outcome::Received(document) => {
                                let document = account::catch_up(&sent, &current, document);
                                // (un type coupé n'est pas reçu non plus)
                                let document = model::mask_incoming(document, &this.whole_document(), this.sync_kinds());
                                this.apply_document(&document, cx);
                                this.say(t("Synchronisé depuis un autre ordinateur", "Synced from another computer"));
                            }
                            Outcome::Sent | Outcome::Same => {
                                if announce {
                                    this.say(t("Synchronisé", "Synced"));
                                }
                            }
                        }
                    }
                    Err(error) => {
                        this.account.not_before = this.ticks + RETRY_AFTER;
                        // La session a été fermée ou le compte supprimé ailleurs.
                        if account::session_over(&error) || error.to_lowercase().contains("foreign key") {
                            Account::forget("session fermée par le service");
                            this.account.account = None;
                            this.say(t("Session expirée : reconnectez-vous", "Session expired: please sign in again"));
                        } else {
                            if announce {
                                this.say(format!("{} : {error}", t("Synchronisation impossible", "Sync failed")));
                            }
                            this.account.error = Some(error.into());
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// À chaque battement : synchroniser quand quelque chose a changé ici, et
    /// de temps en temps pour voir ce qui a changé ailleurs.
    pub(super) fn account_tick(&mut self, cx: &mut Context<Self>) {
        if self.panel == Some(Section::Account) && self.account.methods.is_none() && !self.account.loading_methods {
            self.account.loading_methods = true;
            let asking = cx.background_spawn(async move { account::methods() });
            cx.spawn(async move |this, cx| {
                let methods = asking.await;
                let _ = this.update(cx, |this, cx| {
                    this.account.methods = Some(methods);
                    cx.notify();
                });
            })
            .detach();
        }
        if self.account.account.is_none() || self.account.syncing || self.sync_paused() {
            return;
        }
        // Un autre appareil vient de changer le compte : sans attendre.
        if self.account.asked && self.ticks >= self.account.not_before {
            self.account.asked = false;
            return self.sync_now(false, cx);
        }
        if !self.every(CHECK_EVERY) {
            return;
        }
        if self.ticks < self.account.not_before {
            return;
        }
        let changed_here = self.account.account.as_ref().is_some_and(|account| account.base.as_ref() != Some(&self.sync_document()));
        if self.ticks >= self.account.next_pull || changed_here {
            self.sync_now(false, cx);
        }
    }

    /// Les espaces, épinglés et réglages du compte sont-ils en cours de
    /// synchronisation (ou à synchroniser tout de suite) ?
    pub(super) fn sync_busy(&self) -> bool {
        self.account.syncing || self.account.asked
    }

    /// Synchroniser le compte dès que possible : la synchronisation en
    /// direct vient d'apprendre qu'il a changé ailleurs.
    pub(super) fn sync_soon(&mut self, cx: &mut Context<Self>) {
        self.account.asked = true;
        self.account_tick(cx);
    }

    // ---------- connexion ----------

    fn signed_in(&mut self, account: Account, cx: &mut Context<Self>) {
        account.save();
        self.account.account = Some(account);
        self.account.sent_to = None;
        self.account.error = None;
        self.account.sign_in_error = None;
        self.account.confirm_delete = false;
        self.say(t("Connecté", "Signed in"));
        self.live_account_changed();
        self.sync_now(false, cx);
    }

    /// Ouvre la page de connexion de Google ou de GitHub dans un onglet.
    fn sign_in_with(&mut self, provider: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        let (url, verifier) = account::oauth_start(provider);
        self.panel = None;
        self.account.sign_in_error = None;
        let id = self.open(url, window, cx);
        self.account.oauth = Some((id, verifier, provider));
    }

    /// Le service a renvoyé vers l'adresse de retour : la connexion Google ou
    /// GitHub est finie, on échange son code contre une session.
    pub(super) fn finish_oauth(&mut self, id: TabId, url: String, window: &mut Window, cx: &mut Context<Self>) {
        // Seul l'onglet ouvert pour la connexion peut la finir : une autre
        // page qui irait à cette adresse ne doit ni l'annuler ni la détourner.
        if self.account.oauth.as_ref().is_none_or(|(tab, ..)| *tab != id) {
            return;
        }
        let Some((_, verifier, provider)) = self.account.oauth.take() else {
            return;
        };
        self.close(id, window, cx);
        self.panel = Some(Section::Account);
        self.account.busy = true;
        let finishing = cx.background_spawn(async move { account::oauth_finish(&url, &verifier, provider) });
        cx.spawn(async move |this, cx| {
            let result = finishing.await;
            let _ = this.update(cx, |this, cx| {
                this.account.busy = false;
                match result {
                    Ok(account) => this.signed_in(account, cx),
                    Err(error) => {
                        mark(&format!("compte : connexion {provider} refusée ({error})"));
                        // Dit dans les mots de la personne, et gardé à l'écran.
                        let name = if provider == "google" { "Google" } else { "GitHub" };
                        let reason = if error.contains("exchange external code") {
                            format!(
                                "{} {name}. {}",
                                t("Le service de Vela n'a pas pu confirmer la connexion auprès de", "Vela's service could not confirm the sign-in with"),
                                t("Réessayez plus tard, ou utilisez un autre moyen.", "Try again later, or use another method."),
                            )
                        } else if error == "connexion annulée" || error.contains("denied") {
                            t("Connexion annulée.", "Sign-in cancelled.").to_string()
                        } else {
                            error
                        };
                        this.say(t("Connexion impossible", "Sign-in failed"));
                        this.account.sign_in_error = Some(reason.into());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn send_code(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let email = self.account.email.read(cx).text().trim().to_string();
        if !email.contains('@') || email.contains(' ') || self.account.busy {
            return self.say(t("Saisissez votre adresse e-mail", "Enter your e-mail address"));
        }
        self.account.busy = true;
        self.account.code.update(cx, |code, cx| code.set_text("", false, cx));
        let code = self.account.code.clone();
        self.focus_field(&code, window, cx);
        let address = email.clone();
        let sending = cx.background_spawn(async move { account::send_code(&address) });
        cx.spawn(async move |this, cx| {
            let result = sending.await;
            let _ = this.update(cx, |this, cx| {
                this.account.busy = false;
                match result {
                    Ok(()) => {
                        this.say(format!("{} {email}", t("Code envoyé à", "Code sent to")));
                        this.account.sent_to = Some(email);
                    }
                    Err(error) => this.say(format!("{} : {error}", t("Envoi impossible", "Could not send"))),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn verify_code(&mut self, cx: &mut Context<Self>) {
        let Some(email) = self.account.sent_to.clone() else { return };
        let code: String = self.account.code.read(cx).text().chars().filter(|c| c.is_ascii_alphanumeric()).collect();
        if code.is_empty() || self.account.busy {
            return;
        }
        self.account.busy = true;
        let checking = cx.background_spawn(async move { account::verify_code(&email, &code) });
        cx.spawn(async move |this, cx| {
            let result = checking.await;
            let _ = this.update(cx, |this, cx| {
                this.account.busy = false;
                match result {
                    Ok(account) => this.signed_in(account, cx),
                    Err(error) => this.say(format!("{} : {error}", t("Code refusé", "Code refused"))),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Entrée dans la section Compte : envoyer le code, ou le valider.
    pub(super) fn account_enter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.account.account.is_some() {
            return;
        }
        if self.account.sent_to.is_some() {
            self.verify_code(cx);
        } else {
            self.send_code(window, cx);
        }
    }

    fn sign_out(&mut self, cx: &mut Context<Self>) {
        let Some(account) = self.account.account.take() else { return };
        self.account.confirm_delete = false;
        // Cet appareil quitte la liste de ceux du compte.
        self.leave_account();
        // Oublié tout de suite ici ; la session est fermée sur le service
        // en tâche de fond.
        Account::forget("déconnexion demandée");
        self.docs_forget();
        let device = (!self.private).then(|| self.device_id());
        cx.background_spawn(async move { account.sign_out(device.as_deref()) }).detach();
        self.say(t("Déconnecté", "Signed out"));
    }

    fn delete_account(&mut self, cx: &mut Context<Self>) {
        let Some(account) = self.account.account.clone() else { return };
        if self.account.busy {
            return;
        }
        self.account.busy = true;
        let deleting = cx.background_spawn(async move { account.delete() });
        cx.spawn(async move |this, cx| {
            let result = deleting.await;
            let _ = this.update(cx, |this, cx| {
                this.account.busy = false;
                this.account.confirm_delete = false;
                match result {
                    Ok(()) => {
                        this.account.account = None;
                        this.docs_forget();
                        // Plus de compte : rien à retenir de lui.
                        crate::sync::state::SyncState::forget();
                        this.say(t("Compte supprimé", "Account deleted"));
                    }
                    Err(error) => this.say(format!("{} : {error}", t("Suppression impossible", "Could not delete"))),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Le clavier passe de la page à ce champ.
    pub(super) fn focus_field(&self, field: &Entity<TextInput>, window: &mut Window, cx: &mut Context<Self>) {
        unsafe {
            let _ = SetFocus(Some(HWND(self.hwnd as *mut _)));
        }
        window.focus(&field.focus_handle(cx));
    }

    /// Essais : `sign-in-test`, `sync`, `sign-out`, `first-sync`, `delete-account`.
    pub(super) fn account_dev_action(&mut self, name: &str, cx: &mut Context<Self>) {
        match name {
            #[cfg(feature = "dev-tools")]
            "sign-in-test" => {
                let asking = cx.background_spawn(async move { account::anonymous() });
                cx.spawn(async move |this, cx| {
                    let result = asking.await;
                    let _ = this.update(cx, |this, cx| match result {
                        Ok(account) => this.signed_in(account, cx),
                        Err(error) => this.say(format!("Connexion d'essai impossible : {error}")),
                    });
                })
                .detach();
            }
            "sync" => self.sync_now(true, cx),
            // Le retour d'une connexion Google ou GitHub, avec une adresse d'échec.
            "oauth-test" => {
                if let Some(id) = self.active {
                    self.account.oauth = Some((id, "essai".to_string(), "github"));
                    self.engine.send(crate::engine::Cmd::Navigate {
                        id,
                        url: format!("{}?error_description=essai+de+retour", account::REDIRECT),
                    });
                }
            }
            "sign-out" => self.sign_out(cx),
            "delete-account" => self.delete_account(cx),
            // Comme un ordinateur qui se connecte pour la première fois.
            "first-sync" => {
                if let Some(account) = &mut self.account.account {
                    account.synced.clear();
                    account.base = None;
                }
                self.sync_now(true, cx);
            }
            _ => {}
        }
    }

    // ---------- réglages ----------

    pub(super) fn field(&self, id: &'static str, input: &Entity<TextInput>, width: f32, cx: &mut Context<Self>) -> AnyElement {
        let target = input.clone();
        div()
            .id(id)
            .h(px(30.))
            .w(px(width))
            .px(px(11.))
            .flex()
            .flex_none()
            .items_center()
            .rounded(px(9.))
            .bg(rgba(0xffffff0a))
            .border_1()
            .border_color(rgba(th().stroke))
            .text_size(px(12.))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, window, cx| this.focus_field(&target, window, cx)),
            )
            .child(input.clone())
            .into_any_element()
    }

    pub(super) fn account_rows(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let what = t(
            "Vos espaces, onglets ouverts et épinglés, historique, favoris, extensions et réglages, chiffrés en transit mais pas de bout en bout. Jamais les mots de passe, les cookies ni le contenu des pages. Chaque type se coupe dans Appareils.",
            "Your spaces, open and pinned tabs, history, bookmarks, extensions and settings, encrypted in transit but not end-to-end. Never passwords, cookies or page content. Each type can be turned off in Devices.",
        );
        let privacy = |this: &Self, cx: &mut Context<Self>| {
            this.pill("account-privacy", t("Confidentialité", "Privacy"), false, cx, |this, window, cx| {
                this.panel = None;
                this.open(PRIVACY.to_string(), window, cx);
            })
        };

        if let Some(account) = &self.account.account {
            let with = match account.provider.as_str() {
                "google" => "Google",
                "github" => "GitHub",
                "email" => t("un code reçu par e-mail", "an e-mail code"),
                _ => t("un compte d'essai", "a test account"),
            };
            let state = if self.account.syncing {
                t("synchronisation…", "syncing…").to_string()
            } else if let Some(error) = &self.account.error {
                format!("{} ({error})", t("hors ligne", "offline"))
            } else {
                match self.account.synced_at.map(|at| at.elapsed().as_secs() / 60) {
                    None => t("en attente", "waiting").to_string(),
                    Some(0) => t("synchronisé à l'instant", "synced just now").to_string(),
                    Some(minutes) => format!("{} {minutes} min", t("synchronisé il y a", "synced")) + t("", " ago"),
                }
            };
            let who = if account.email.is_empty() {
                format!("{} {with} · {state}", t("Connecté avec", "Signed in with"))
            } else {
                format!("{} · {} {with} · {state}", account.email, t("connecté avec", "signed in with"))
            };
            let delete = if self.account.confirm_delete {
                vec![
                    self.pill("delete-yes", t("Supprimer définitivement", "Delete for good"), true, cx, |this, _, cx| this.delete_account(cx)),
                    self.pill("delete-no", t("Annuler", "Cancel"), false, cx, |this, _, _| this.account.confirm_delete = false),
                ]
            } else {
                vec![self.pill("delete", t("Supprimer", "Delete"), false, cx, |this, _, _| this.account.confirm_delete = true)]
            };
            return vec![
                Self::setting(
                    t("Compte Vela", "Vela account"),
                    who,
                    vec![
                        self.pill("sync-now", t("Synchroniser", "Sync now"), false, cx, |this, _, cx| this.sync_now(true, cx)),
                        self.pill("sign-out", t("Se déconnecter", "Sign out"), false, cx, |this, _, cx| this.sign_out(cx)),
                    ],
                ),
                Self::setting(t("Ce qui est synchronisé", "What is synced"), what, vec![privacy(self, cx)]),
                Self::setting(
                    t("Supprimer le compte", "Delete the account"),
                    t(
                        "Efface le compte et ce qu'il garde sur le service. Rien n'est effacé sur cet ordinateur.",
                        "Erases the account and what the service keeps for it. Nothing is erased on this computer.",
                    ),
                    delete,
                ),
            ];
        }

        let methods = self.account.methods;
        let mut providers = Vec::new();
        if methods.is_some_and(|methods| methods.google) {
            providers.push(self.pill("sign-in-google", t("Continuer avec Google", "Continue with Google"), true, cx, |this, window, cx| {
                this.sign_in_with("google", window, cx)
            }));
        }
        if methods.is_some_and(|methods| methods.github) {
            providers.push(self.pill("sign-in-github", t("Continuer avec GitHub", "Continue with GitHub"), true, cx, |this, window, cx| {
                this.sign_in_with("github", window, cx)
            }));
        }
        let intro = match methods {
            None => t("Recherche des moyens de connexion…", "Looking up the sign-in methods…"),
            Some(methods) if !methods.any() => t(
                "La connexion ouvre bientôt. Elle servira à retrouver vos espaces, vos onglets épinglés et vos réglages sur vos autres ordinateurs.",
                "Sign-in opens soon. It will let you find your spaces, pinned tabs and settings on your other computers.",
            ),
            Some(_) => t(
                "Connectez-vous pour retrouver vos espaces, vos onglets épinglés et vos réglages sur vos autres ordinateurs. Sans mot de passe à retenir.",
                "Sign in to find your spaces, pinned tabs and settings on your other computers. No password to remember.",
            ),
        };
        let mut rows = vec![Self::setting(t("Compte Vela", "Vela account"), intro, providers)];
        if let Some(error) = &self.account.sign_in_error {
            rows.push(Self::setting(t("La connexion n'a pas abouti", "Sign-in did not go through"), error.clone(), Vec::new()));
        }
        if methods.is_some_and(|methods| methods.email) {
            rows.push(match &self.account.sent_to {
                None => Self::setting(
                    t("Par e-mail", "By e-mail"),
                    t("Vous recevez un code à saisir ici.", "You receive a code to type here."),
                    vec![
                        self.field("account-email", &self.account.email, 200.0, cx),
                        self.pill("send-code", t("Recevoir un code", "Send me a code"), false, cx, |this, window, cx| this.send_code(window, cx)),
                    ],
                ),
                Some(email) => Self::setting(
                    t("Code reçu", "Code received"),
                    format!(
                        "{} {email}. {}",
                        t("Saisissez le code envoyé à", "Type the code sent to"),
                        t("Rien reçu ? Regardez dans vos indésirables.", "Nothing yet? Look in your spam folder."),
                    ),
                    vec![
                        self.field("account-code", &self.account.code, 110.0, cx),
                        self.pill("verify-code", t("Valider", "Confirm"), true, cx, |this, _, cx| this.verify_code(cx)),
                        self.pill("other-email", t("Autre adresse", "Other address"), false, cx, |this, _, _| this.account.sent_to = None),
                    ],
                ),
            });
        }
        rows.push(Self::setting(
            t("Facultatif", "Optional"),
            t(
                "Vela fonctionne sans compte : sans connexion, rien ne quitte cet ordinateur. Avec un compte, vos onglets, votre historique, vos favoris, vos extensions et vos réglages sont envoyés, chiffrés en transit mais pas de bout en bout, et chaque type se coupe dans Appareils ; jamais les mots de passe, les cookies ni le contenu des pages.",
                "Vela works without an account: unless you sign in, nothing leaves this computer. With an account, your tabs, history, bookmarks, extensions and settings are sent, encrypted in transit but not end-to-end, and each type can be turned off in Devices; never passwords, cookies or page content.",
            ),
            vec![privacy(self, cx)],
        ));
        rows
    }
}
