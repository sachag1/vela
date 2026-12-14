//! Les retouches, côté moteur : poser le script dans les pages et forcer le
//! sombre, par le protocole DevTools de chaque page.
//!
//! Le script (`tweaks.js`, données comprises) vit dans un monde isolé de la
//! page : elle ne peut ni le lire, ni l'appeler. Il est posé « à la création
//! du document », donc avant le premier affichage, et relancé tel quel dans
//! les pages montrées quand les retouches changent (il sait se mettre à jour).
//! Ce que le script a à dire (un élément masqué, la fin du choix), l'interface
//! vient le chercher dans ce monde (`Run`) : la page n'a aucun moyen d'y écrire.
//! (Une liaison `Runtime.addBinding` aurait demandé `Runtime.enable`, que des
//! sites savent détecter : on s'en passe.)
//!
//! Rien n'est posé tant qu'aucune retouche n'existe et que le panneau n'a
//! jamais été ouvert : aucun coût pour qui ne s'en sert pas.

use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    rc::Rc,
};

use futures::channel::mpsc::UnboundedSender;
use serde_json::{json, Value};
use webview2_com::{
    CallDevToolsProtocolMethodCompletedHandler, Microsoft::Web::WebView2::Win32::ICoreWebView2,
};
use windows::core::HSTRING;

use super::{mark, Event, State, TabId};
use crate::tweaks::{DarkPolicy, WORLD};

/// Ce que l'interface demande pour les retouches.
pub enum TweakCmd {
    /// Le script à jour (données comprises) et la règle du sombre, pour toutes
    /// les pages, présentes et à venir.
    Update { script: String, dark: DarkPolicy },
    /// Lance du code dans le monde isolé des retouches de cette page (jamais
    /// dans le monde de la page). Une réponse en texte revient par
    /// [`Event::Tweak`].
    Run { id: TabId, code: String },
}

pub(super) struct Injector {
    events: UnboundedSender<Event>,
    script: RefCell<String>,
    dark: RefCell<DarkPolicy>,
    /// Le numéro du script courant : il change à chaque `Update`.
    serial: Cell<u64>,
    /// Par page : le numéro du script posé (ou en train de l'être) et, une
    /// fois connu, son identifiant pour le retirer.
    registered: RefCell<HashMap<TabId, (u64, Option<String>)>>,
    /// Les pages où le domaine « Page » du protocole est ouvert (sans lui,
    /// aucun script n'est posé).
    enabled: RefCell<HashSet<TabId>>,
    /// Les pages en sombre forcé.
    darkened: RefCell<HashSet<TabId>>,
}

type Then = Box<dyn FnOnce(Option<Value>)>;

/// Appelle une méthode du protocole ; `then` reçoit la réponse, ou rien si
/// l'appel a échoué.
fn call(webview: &ICoreWebView2, method: &'static str, parameters: Value, then: Option<Then>) {
    let handler = then.map(|then| {
        CallDevToolsProtocolMethodCompletedHandler::create(Box::new(move |result, answer: String| {
            let value = match result {
                Ok(()) => serde_json::from_str(&answer).ok(),
                Err(error) => {
                    mark(&format!("retouches : {method} a échoué : {error} {}", answer.chars().take(160).collect::<String>()));
                    None
                }
            };
            then(value);
            Ok(())
        }))
    });
    let sent = unsafe {
        webview.CallDevToolsProtocolMethod(
            &HSTRING::from(method),
            &HSTRING::from(parameters.to_string()),
            handler.as_ref(),
        )
    };
    if let Err(error) = sent {
        mark(&format!("retouches : {method} impossible : {error}"));
    }
}

impl Injector {
    pub(super) fn new(events: UnboundedSender<Event>) -> Rc<Self> {
        Rc::new(Self {
            events,
            script: RefCell::default(),
            dark: RefCell::default(),
            serial: Cell::new(0),
            registered: RefCell::default(),
            enabled: RefCell::default(),
            darkened: RefCell::default(),
        })
    }

    /// Une page neuve, avant qu'elle n'aille à sa première adresse : le script
    /// et le sombre sont en place pour le tout premier affichage.
    pub(super) fn furnish(self: &Rc<Self>, id: TabId, webview: &ICoreWebView2, url: &str) {
        // (le même identifiant peut revenir après la mort du moteur)
        self.registered.borrow_mut().remove(&id);
        self.enabled.borrow_mut().remove(&id);
        self.darkened.borrow_mut().remove(&id);
        self.register(id, webview);
        self.darken(id, webview, url);
    }

    /// La page part vers une adresse : le sombre suit le site d'arrivée.
    pub(super) fn navigating(&self, id: TabId, webview: &ICoreWebView2, url: &str) {
        self.darken(id, webview, url);
    }

    /// La page est montrée : si son script date, on le remplace et on met la
    /// page à jour. (Les pages cachées attendent d'être montrées.)
    pub(super) fn shown(self: &Rc<Self>, id: TabId, webview: &ICoreWebView2) {
        if self.script.borrow().is_empty() {
            return;
        }
        let current = self.registered.borrow().get(&id).map(|(serial, _)| *serial);
        if current != Some(self.serial.get()) {
            self.register(id, webview);
            let script = self.script.borrow().clone();
            self.run(id, webview, script);
        }
    }

    pub(super) fn command(self: &Rc<Self>, command: TweakCmd, state: &State) {
        match command {
            TweakCmd::Update { script, dark } => {
                let changed = *self.script.borrow() != script;
                if changed {
                    *self.script.borrow_mut() = script;
                    self.serial.set(self.serial.get() + 1);
                }
                *self.dark.borrow_mut() = dark;
                let tabs = state.tabs.borrow();
                self.registered.borrow_mut().retain(|id, _| tabs.contains_key(id));
                self.enabled.borrow_mut().retain(|id| tabs.contains_key(id));
                self.darkened.borrow_mut().retain(|id| tabs.contains_key(id));
                let pair = state.pair().map(|(other, ..)| other);
                let overlay = state.overlay.get().map(|(page, ..)| page);
                for (id, tab) in tabs.iter() {
                    let url = super::pwstr(|value| unsafe { tab.webview.Source(value) });
                    self.darken(*id, &tab.webview, &url);
                    let visible = state.shown.get() == Some(*id) || pair == Some(*id) || overlay == Some(*id);
                    if changed && visible {
                        self.shown(*id, &tab.webview);
                    }
                }
            }
            TweakCmd::Run { id, code } => {
                if let Some(tab) = state.tabs.borrow().get(&id) {
                    self.run(id, &tab.webview, code);
                }
            }
        }
    }

    /// Pose le script courant dans les documents à venir de cette page, à la
    /// place du précédent.
    fn register(self: &Rc<Self>, id: TabId, webview: &ICoreWebView2) {
        let script = self.script.borrow().clone();
        if script.is_empty() {
            return;
        }
        let serial = self.serial.get();
        let old = self.registered.borrow_mut().insert(id, (serial, None)).and_then(|(_, identifier)| identifier);
        if self.enabled.borrow_mut().insert(id) {
            call(webview, "Page.enable", json!({}), None);
        }
        if let Some(identifier) = old {
            call(webview, "Page.removeScriptToEvaluateOnNewDocument", json!({ "identifier": identifier }), None);
        }
        let this = self.clone();
        let page = webview.clone();
        call(
            webview,
            "Page.addScriptToEvaluateOnNewDocument",
            json!({ "source": script, "worldName": WORLD }),
            Some(Box::new(move |answer| {
                let Some(identifier) = answer.and_then(|answer| answer["identifier"].as_str().map(str::to_string)) else {
                    return;
                };
                // Remplacé entre-temps (ou page refaite) : ce script-ci est de trop.
                let mut registered = this.registered.borrow_mut();
                match registered.get_mut(&id) {
                    Some((current, slot)) if *current == serial && slot.is_none() => *slot = Some(identifier),
                    _ => {
                        drop(registered);
                        call(&page, "Page.removeScriptToEvaluateOnNewDocument", json!({ "identifier": identifier }), None);
                    }
                }
            })),
        );
    }

    /// Force le sombre sur cette page, ou le relâche, selon le site de `url`.
    fn darken(&self, id: TabId, webview: &ICoreWebView2, url: &str) {
        let wanted = self.dark.borrow().wants(url);
        let now = self.darkened.borrow().contains(&id);
        if wanted == now {
            return;
        }
        if wanted {
            self.darkened.borrow_mut().insert(id);
            call(webview, "Emulation.setAutoDarkModeOverride", json!({ "enabled": true }), None);
        } else {
            self.darkened.borrow_mut().remove(&id);
            call(webview, "Emulation.setAutoDarkModeOverride", json!({}), None);
        }
    }

    /// Lance `code` dans le monde isolé du document courant de la page.
    fn run(self: &Rc<Self>, id: TabId, webview: &ICoreWebView2, code: String) {
        let events = self.events.clone();
        let page = webview.clone();
        call(
            webview,
            "Page.getFrameTree",
            json!({}),
            Some(Box::new(move |answer| {
                let Some(frame) = answer.and_then(|answer| answer["frameTree"]["frame"]["id"].as_str().map(str::to_string)) else {
                    return;
                };
                let inner = page.clone();
                call(
                    &page,
                    "Page.createIsolatedWorld",
                    json!({ "frameId": frame, "worldName": WORLD }),
                    Some(Box::new(move |answer| {
                        let Some(context) = answer.and_then(|answer| answer["executionContextId"].as_i64()) else {
                            return;
                        };
                        call(
                            &inner,
                            "Runtime.evaluate",
                            json!({ "expression": code, "contextId": context, "returnByValue": true }),
                            Some(Box::new(move |answer| {
                                let Some(answer) = answer else { return };
                                if !answer["exceptionDetails"].is_null() {
                                    let text: String = answer["exceptionDetails"].to_string().chars().take(300).collect();
                                    mark(&format!("retouches : erreur dans la page : {text}"));
                                }
                                if let Some(payload) = answer["result"]["value"].as_str().filter(|text| !text.is_empty()) {
                                    let _ = events.unbounded_send(Event::Tweak { id, payload: payload.to_string() });
                                }
                            })),
                        );
                    })),
                );
            })),
        );
    }
}
