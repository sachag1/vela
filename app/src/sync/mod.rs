//! La synchronisation en direct entre les appareils d'un compte.
//!
//! Un fil à part tient une connexion au service. Quand quelque chose change
//! sur le compte (espaces, onglets épinglés, onglets ouverts d'un appareil,
//! liste des appareils), le service le signale sur cette connexion et ce fil
//! relit ce qui a changé. Dans l'autre sens, il publie les onglets ouverts de
//! cet appareil, une seconde après le dernier changement.
//!
//! Les espaces et les onglets épinglés restent fusionnés par `account.rs` :
//! ce fil dit seulement à la fenêtre quand le faire. Une fenêtre privée n'a
//! pas de fil du tout : rien d'elle ne sort.
//!
//! - `model` : les décisions, sans réseau (testées) ;
//! - `service` : les demandes au service ;
//! - `realtime` : le canal des signaux.

pub mod folders;
pub mod labels;
pub mod lists;
pub mod model;
pub mod open;
pub mod state;
mod realtime;
mod service;

pub use self::service::Put;

use std::{
    fs,
    sync::mpsc::{self, Receiver, RecvTimeoutError, Sender},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use vela_shell::trace::mark;

use self::model::{Backoff, Coalesce, Device, Kinds, OpenTabs, Outbox, Remote, Roster};
use crate::{
    account::{self, Session},
    store,
};

/// De combien l'historique relu recule (secondes).
const HISTORY_OVERLAP: u64 = 30;

/// Redire au service que l'appareil est là : toutes les cinq minutes.
const PRESENT_EVERY: Duration = Duration::from_secs(300);

/// Les choix de synchronisation de cet ordinateur (`sync.json`).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Prefs {
    /// L'identifiant de cet appareil, tiré au hasard la première fois.
    pub device: String,
    /// Son nom, tel que les autres appareils le voient.
    #[serde(default)]
    pub name: String,
    /// La synchronisation en direct, en entier.
    #[serde(default = "yes")]
    pub enabled: bool,
    #[serde(flatten, default)]
    pub kinds: Kinds,
}

fn yes() -> bool {
    true
}

impl Prefs {
    fn fresh() -> Self {
        Self {
            device: model::device_id(&account::random(16)),
            name: std::env::var("COMPUTERNAME").unwrap_or_else(|_| "Windows".to_string()),
            enabled: true,
            kinds: Kinds::default(),
        }
    }

    fn load() -> Self {
        let saved = fs::read_to_string(store::data_dir().join("sync.json")).ok().and_then(|text| serde_json::from_str::<Self>(&text).ok());
        match saved {
            Some(prefs) if prefs.device.len() == 36 => prefs,
            _ => {
                let prefs = Self::fresh();
                prefs.save();
                prefs
            }
        }
    }

    fn save(&self) {
        if let Ok(text) = serde_json::to_string_pretty(self) {
            state::write_atomic(&store::data_dir().join("sync.json"), &text);
        }
    }
}

/// Où en est la connexion, pour les réglages.
#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    Off,
    SignedOut,
    Connecting,
    Live,
    /// Hors ligne, avec la raison : une nouvelle tentative est prévue.
    Waiting(String),
}

enum Command {
    Configure(Prefs),
    /// Le compte a changé (connexion) : réessayer tout de suite.
    Account,
    Publish(OpenTabs),
    Revoke(String),
    /// Lire un document du compte.
    GetDoc(String),
    /// Envoyer un document, si le compte en est resté à `seen`.
    PutDoc { kind: String, data: Value, seen: Option<String> },
    /// Lire l'historique du compte modifié après ce curseur.
    PullHistory { cursor: String, overlap: bool },
    PushHistory(Vec<Value>),
    ClearHistory(u64),
    /// Retirer ces pages de l'historique du compte (l'instant du clic).
    ForgetHistory { urls: Vec<String>, at: u64 },
    /// Cet appareil quitte le compte (déconnexion).
    Leave,
}

/// Ce que le fil dit à la fenêtre.
pub enum Event {
    Status(Status),
    Devices(Vec<Device>),
    Tabs(Vec<Remote>),
    /// Les espaces, onglets épinglés ou réglages du compte ont changé : la
    /// date de cette version.
    Shared(String),
    /// Cet appareil a été retiré du compte depuis un autre.
    Revoked,
    /// La session n'est plus valable.
    Expired,
    /// Une action demandée (retirer un appareil) n'a pas abouti.
    Failed(String),
    /// Un document du compte a changé ailleurs (ou vient d'être connecté) :
    /// à relire si ce genre est synchronisé.
    DocChanged(String),
    /// L'historique du compte a changé ailleurs.
    HistoryChanged,
    /// Un document lu : `None` si le service n'en a pas ; `ok` faux si la
    /// lecture a échoué (on ne conclut alors rien).
    Doc { kind: String, doc: Option<(Value, String)>, ok: bool },
    /// Le sort d'un envoi de document (`None` : l'envoi n'a pas pu partir).
    DocPut { kind: String, put: Option<Put> },
    /// Une page d'historique : les lignes, le nouveau curseur, et la date du
    /// dernier effacement du compte.
    History { rows: Vec<Value>, cursor: String, cleared_at: Option<String>, offset: i64, ok: bool },
    /// Le service refuse pour de bon ce que ce genre lui envoie (ou demande) :
    /// inutile de réessayer tant que le document ne change pas.
    Refused { kind: String },
    HistoryPushed(bool),
    /// L'historique du compte a été effacé : la date.
    HistoryCleared(Option<String>),
    /// Le sort d'un lot de pages oubliées.
    HistoryForgotten { urls: Vec<String>, outcome: ForgetOutcome },
}

/// Ce qu'est devenu un lot d'oublis envoyé au compte.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ForgetOutcome {
    /// Reçu (ou refusé pour de bon : le renvoyer ne changerait rien).
    Done,
    /// Pas parti (hors ligne, panne) : on réessaie bientôt.
    Retry,
    /// Le service n'a pas encore cette fonction : on réessaie rarement, sans bruit.
    Missing,
}

/// La synchronisation en direct, vue de la fenêtre.
pub struct Live {
    pub prefs: Prefs,
    pub status: Status,
    pub devices: Vec<Device>,
    pub remote: Vec<Remote>,
    commands: Option<Sender<Command>>,
    events: Option<Receiver<Event>>,
    offered: Option<OpenTabs>,
    /// Un autre compte vient de se connecter : les genres ajoutés en 0.8 ne
    /// partent ni n'arrivent avant la réponse de l'utilisateur.
    pub hold: bool,
}

/// Les genres retenus tant que la question « autre compte » n'a pas de
/// réponse : tout ce qui part ou arrive d'ici, espaces et épinglés compris.
fn held(mut kinds: Kinds) -> Kinds {
    kinds.spaces = false;
    kinds.pinned = false;
    kinds.tabs = false;
    kinds.history = false;
    kinds.bookmarks = false;
    kinds.extensions = false;
    kinds.settings = false;
    kinds
}

impl Live {
    /// `private` : une fenêtre privée, qui ne synchronise rien et n'écrit
    /// aucun fichier.
    pub fn start(private: bool) -> Self {
        if private {
            let prefs = Prefs { device: String::new(), name: String::new(), enabled: false, kinds: Kinds::default() };
            return Self { prefs, status: Status::Off, devices: Vec::new(), remote: Vec::new(), commands: None, events: None, offered: None, hold: false };
        }
        let prefs = Prefs::load();
        // Un autre compte que le dernier relié ici : tout est retenu dès la
        // toute première lecture du fil, avant même que la fenêtre ne pose la question.
        let hold = crate::account::Account::load().is_some_and(|account| state::is_other_account(&account.user));
        let (commands, received) = mpsc::channel();
        let (events, heard) = mpsc::channel();
        let mut start_prefs = prefs.clone();
        if hold {
            start_prefs.kinds = held(start_prefs.kinds);
        }
        let worker = Worker::new(start_prefs, received, events);
        let _ = std::thread::Builder::new().name("vela-sync".into()).spawn(move || worker.run());
        Self { prefs, status: Status::Connecting, devices: Vec::new(), remote: Vec::new(), commands: Some(commands), events: Some(heard), offered: None, hold }
    }

    fn send(&self, command: Command) {
        if let Some(commands) = &self.commands {
            let _ = commands.send(command);
        }
    }

    /// Ce qui est arrivé depuis le dernier battement. L'état, les appareils
    /// et leurs onglets sont déjà rangés ici ; le reste est à traiter par la
    /// fenêtre. Le booléen : quelque chose à redessiner.
    pub fn poll(&mut self) -> (Vec<Event>, bool) {
        let mut rest = Vec::new();
        let mut changed = false;
        while let Some(event) = self.events.as_ref().and_then(|events| events.try_recv().ok()) {
            changed = true;
            match event {
                Event::Status(status) => self.status = status,
                Event::Devices(devices) => self.devices = devices,
                Event::Tabs(tabs) => self.remote = tabs,
                other => rest.push(other),
            }
        }
        (rest, changed)
    }

    /// Les onglets ouverts ici, à chaque fois qu'ils ont pu changer.
    pub fn publish(&mut self, tabs: OpenTabs) {
        if self.commands.is_none() || self.offered.as_ref() == Some(&tabs) {
            return;
        }
        self.offered = Some(tabs.clone());
        self.send(Command::Publish(tabs));
    }

    /// Les genres réellement échangés en ce moment : les choix, moins ceux que
    /// la réponse attendue retient.
    pub fn kinds(&self) -> Kinds {
        if self.hold { held(self.prefs.kinds) } else { self.prefs.kinds }
    }

    /// Les choix ont changé : on les garde et le fil s'y conforme.
    pub fn configure(&mut self) {
        if self.commands.is_some() {
            self.prefs.save();
            let mut prefs = self.prefs.clone();
            prefs.kinds = self.kinds();
            self.send(Command::Configure(prefs));
        }
    }

    pub fn get_doc(&self, kind: &str) {
        self.send(Command::GetDoc(kind.to_string()));
    }

    pub fn put_doc(&self, kind: &str, data: Value, seen: Option<String>) {
        self.send(Command::PutDoc { kind: kind.to_string(), data, seen });
    }

    pub fn pull_history(&self, cursor: &str, overlap: bool) {
        self.send(Command::PullHistory { cursor: cursor.to_string(), overlap });
    }

    pub fn push_history(&self, rows: Vec<Value>) {
        self.send(Command::PushHistory(rows));
    }

    pub fn clear_history(&self, at: u64) {
        self.send(Command::ClearHistory(at));
    }

    pub fn forget_history(&self, urls: Vec<String>, at: u64) {
        self.send(Command::ForgetHistory { urls, at });
    }

    pub fn account_changed(&self) {
        self.send(Command::Account);
    }

    pub fn revoke(&self, device: &str) {
        self.send(Command::Revoke(device.to_string()));
    }

    /// Avant une déconnexion : cet appareil quitte le compte.
    pub fn leave(&mut self) {
        self.send(Command::Leave);
        self.devices.clear();
        self.remote.clear();
    }

    /// Cet appareil a été retiré du compte : il repart avec un identifiant
    /// neuf, comme un appareil jamais vu.
    pub fn reset_device(&mut self) {
        self.prefs.device = Prefs::fresh().device;
        self.devices.clear();
        self.remote.clear();
        self.configure();
    }
}

struct Link {
    session: Session,
    channel: realtime::Channel,
    present_at: Instant,
}

struct Worker {
    prefs: Prefs,
    commands: Receiver<Command>,
    events: Sender<Event>,
    link: Option<Link>,
    outbox: Outbox,
    roster: Roster,
    backoff: Backoff,
    next_try: Instant,
    status: Status,
    /// Le service garde des onglets de cet appareil.
    published: bool,
    /// Depuis quand la connexion tient.
    connected_at: Option<Instant>,
    signals: Coalesce,
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |elapsed| elapsed.as_millis() as u64)
}

impl Worker {
    fn new(prefs: Prefs, commands: Receiver<Command>, events: Sender<Event>) -> Self {
        Self {
            prefs,
            commands,
            events,
            link: None,
            outbox: Outbox::default(),
            roster: Roster::default(),
            backoff: Backoff::default(),
            next_try: Instant::now(),
            status: Status::Connecting,
            published: false,
            connected_at: None,
            signals: Coalesce::default(),
        }
    }

    fn emit(&self, event: Event) {
        let _ = self.events.send(event);
    }

    fn set_status(&mut self, status: Status) {
        if self.status != status {
            mark(&format!("direct : {status:?}"));
            self.status = status.clone();
            self.emit(Event::Status(status));
        }
    }

    fn emit_lists(&self) {
        self.emit(Event::Devices(self.roster.devices().to_vec()));
        self.emit(Event::Tabs(self.roster.tabs()));
    }

    fn drop_link(&mut self) {
        if let Some(link) = self.link.take() {
            link.channel.close();
        }
    }

    fn run(mut self) {
        loop {
            // Connecté, c'est la lecture du canal qui donne le rythme ; sinon
            // on attend ici.
            let first = if self.link.is_some() {
                match self.commands.try_recv() {
                    Ok(command) => Some(command),
                    Err(mpsc::TryRecvError::Empty) => None,
                    Err(mpsc::TryRecvError::Disconnected) => return self.drop_link(),
                }
            } else {
                match self.commands.recv_timeout(Duration::from_millis(250)) {
                    Ok(command) => Some(command),
                    Err(RecvTimeoutError::Timeout) => None,
                    Err(RecvTimeoutError::Disconnected) => return,
                }
            };
            let mut next = first;
            while let Some(command) = next {
                self.handle(command);
                next = self.commands.try_recv().ok();
            }

            if !self.prefs.enabled {
                self.drop_link();
                self.set_status(Status::Off);
                continue;
            }
            let result = if self.link.is_some() {
                self.step()
            } else if Instant::now() >= self.next_try {
                self.connect()
            } else {
                Ok(())
            };
            if let Err(error) = result {
                self.failed(error);
            }
        }
    }

    fn handle(&mut self, command: Command) {
        match command {
            Command::Configure(prefs) => {
                let renamed = prefs.name != self.prefs.name;
                let moved = prefs.device != self.prefs.device;
                let reconnect = moved || prefs.kinds.tabs != self.prefs.kinds.tabs || prefs.enabled != self.prefs.enabled;
                self.prefs = prefs;
                if moved {
                    self.outbox.forget();
                    self.published = false;
                }
                if reconnect {
                    // Tout est relu à la reconnexion, d'après les nouveaux choix.
                    self.drop_link();
                    self.backoff.reset();
                    self.next_try = Instant::now();
                    if self.prefs.enabled {
                        self.set_status(Status::Connecting);
                    }
                } else if renamed && self.link.is_some() {
                    let result = self.present().and_then(|()| self.read_devices());
                    if let Err(error) = result {
                        self.failed(error);
                    }
                }
            }
            Command::Account => {
                self.drop_link();
                self.backoff.reset();
                self.next_try = Instant::now();
            }
            Command::Publish(tabs) => self.outbox.offer(tabs, now()),
            Command::Revoke(device) => {
                let result = match &self.link {
                    Some(link) => service::revoke(&link.session, &device).and_then(|()| self.read_devices()),
                    None => Err("hors ligne".to_string()),
                };
                if let Err(error) = result {
                    self.emit(Event::Failed(error));
                }
            }
            Command::GetDoc(kind) => {
                let result = match &self.link {
                    Some(link) => service::doc_get(&link.session, &kind),
                    None => Err("hors ligne".to_string()),
                };
                match result {
                    Ok(doc) => self.emit(Event::Doc { kind, doc, ok: true }),
                    Err(error) => {
                        let refused = self.refused(&kind, &error);
                        self.emit(Event::Doc { kind, doc: None, ok: false });
                        if !refused {
                            self.transport_failed(error);
                        }
                    }
                }
            }
            Command::PutDoc { kind, data, seen } => {
                let result = match &self.link {
                    Some(link) => service::doc_put(&link.session, &self.prefs.device, &kind, &data, seen.as_deref()),
                    None => Err("hors ligne".to_string()),
                };
                match result {
                    Ok(put) => self.emit(Event::DocPut { kind, put: Some(put) }),
                    Err(error) => {
                        let refused = self.refused(&kind, &error);
                        self.emit(Event::DocPut { kind, put: None });
                        if !refused {
                            self.transport_failed(error);
                        }
                    }
                }
            }
            Command::PullHistory { cursor, overlap } => {
                // (la lecture recule de 30 s : ce qu'un autre appareil a écrit
                // presque en même temps n'est pas manqué, la fusion est
                // idempotente)
                let from = if overlap { model::overlap(&cursor, HISTORY_OVERLAP) } else { cursor.clone() };
                let result = match &self.link {
                    Some(link) => service::history_since(&link.session, &from).and_then(|rows| Ok((rows, service::history_cleared(&link.session)?))),
                    None => Err("hors ligne".to_string()),
                };
                match result {
                    Ok((rows, cleared_at)) => {
                        let cursor = rows.last().and_then(|row| row["updated_at"].as_str()).map_or(cursor, str::to_string);
                        self.emit(Event::History { rows, cursor, cleared_at, offset: service::clock_offset(), ok: true });
                    }
                    Err(error) => {
                        let refused = self.refused("history", &error);
                        self.emit(Event::History { rows: Vec::new(), cursor, cleared_at: None, offset: 0, ok: false });
                        if !refused {
                            self.transport_failed(error);
                        }
                    }
                }
            }
            Command::PushHistory(rows) => {
                let rows = model::prepare_history(rows, service::clock_offset());
                let result = match &self.link {
                    Some(link) => service::push_history(&link.session, &self.prefs.device, &rows),
                    None => Err("hors ligne".to_string()),
                };
                let refused = result.as_ref().err().is_some_and(|error| self.refused("history", error));
                self.emit(Event::HistoryPushed(result.is_ok() || refused));
                if let Err(error) = result
                    && !refused
                {
                    self.transport_failed(error);
                }
            }
            Command::ClearHistory(at) => {
                let result = match &self.link {
                    Some(link) => service::clear_history(&link.session, &self.prefs.device, at),
                    None => Err("hors ligne".to_string()),
                };
                match result {
                    Ok(at) => self.emit(Event::HistoryCleared(at)),
                    Err(error) => {
                        let refused = self.refused("history", &error);
                        self.emit(Event::HistoryCleared(None));
                        if !refused {
                            self.transport_failed(error);
                        }
                    }
                }
            }
            Command::ForgetHistory { urls, at } => {
                let result = match &self.link {
                    Some(link) => service::forget_history(&link.session, &self.prefs.device, &urls, at),
                    None => Err("hors ligne".to_string()),
                };
                // (ni message ni `refused()` ici : une fonction absente ou un refus
                // ne doit pas bloquer le reste de l'historique)
                let outcome = match &result {
                    Ok(()) => ForgetOutcome::Done,
                    Err(error) if model::function_missing(error) => ForgetOutcome::Missing,
                    Err(error) if model::is_refusal(error) => ForgetOutcome::Done,
                    Err(_) => ForgetOutcome::Retry,
                };
                self.emit(Event::HistoryForgotten { urls, outcome });
                if let Err(error) = result
                    && outcome == ForgetOutcome::Retry
                {
                    self.transport_failed(error);
                }
            }
            Command::Leave => {
                // (le départ lui-même est dit au service par la déconnexion,
                // avant que la session ne soit fermée)
                self.drop_link();
                self.forget_account();
                self.next_try = Instant::now();
            }
        }
    }

    /// Le service refuse pour de bon : la fenêtre en est avertie, la
    /// connexion reste ouverte.
    fn refused(&self, kind: &str, error: &str) -> bool {
        if !model::is_refusal(error) {
            return false;
        }
        mark(&format!("direct : refus du service ({kind})"));
        self.emit(Event::Refused { kind: kind.to_string() });
        true
    }

    /// Une demande de document ou d'historique a échoué : si ce n'est pas
    /// qu'on était déjà hors ligne, la connexion est refaite.
    fn transport_failed(&mut self, error: String) {
        if self.link.is_some() {
            self.failed(error);
        }
    }

    /// Plus rien de ce compte ne reste en mémoire.
    fn forget_account(&mut self) {
        self.roster.clear();
        self.emit_lists();
        self.outbox.forget();
        self.published = false;
    }

    fn failed(&mut self, mut error: String) {
        self.drop_link();
        if let Some(since) = self.connected_at.take() {
            self.backoff.ended(since.elapsed());
        }
        // Jeton refusé avant sa fin : on en demande un autre. Si cela aussi
        // est refusé, c'est cette erreur-là qui compte (session fermée).
        if error.to_lowercase().contains("jwt")
            && let Err(renewal) = account::renew()
        {
            error = renewal;
        }
        let lower = error.to_lowercase();
        if lower.contains("device revoked") {
            mark("direct : cet appareil a été retiré du compte");
            self.forget_account();
            self.emit(Event::Revoked);
            self.set_status(Status::SignedOut);
            self.next_try = Instant::now() + Duration::from_secs(30);
        } else if account::session_over(&error) {
            mark(&format!("direct : session refusée par le service ({error})"));
            self.forget_account();
            self.emit(Event::Expired);
            self.set_status(Status::SignedOut);
            self.next_try = Instant::now() + Duration::from_secs(30);
        } else {
            let wait = self.backoff.next(account::random(1)[0]);
            mark(&format!("direct : {error} ; nouvelle tentative dans {wait} ms"));
            self.outbox.retry(now(), 0);
            self.next_try = Instant::now() + Duration::from_millis(wait);
            self.set_status(Status::Waiting(error));
        }
    }

    /// Dit au service que l'appareil est là, sous son nom actuel.
    fn present(&mut self) -> Result<(), String> {
        let Some(link) = &mut self.link else { return Ok(()) };
        service::register(&link.session, &self.prefs.device, &self.prefs.name)?;
        link.present_at = Instant::now();
        Ok(())
    }

    /// Relit la liste des appareils. Si celui-ci n'y est plus, il se
    /// réinscrit : le service refuse s'il a été retiré.
    fn read_devices(&mut self) -> Result<(), String> {
        let Some(link) = &self.link else { return Ok(()) };
        let mut devices = service::devices(&link.session)?;
        if !devices.iter().any(|device| device.id == self.prefs.device && device.revoked_at.is_none()) {
            service::register(&link.session, &self.prefs.device, &self.prefs.name)?;
            devices = service::devices(&link.session)?;
        }
        if self.roster.set_devices(devices) {
            self.emit_lists();
        }
        Ok(())
    }

    /// Une connexion entière : s'inscrire, ouvrir le canal, puis tout relire
    /// (ce qui a changé pendant qu'on était hors ligne arrive ainsi).
    fn connect(&mut self) -> Result<(), String> {
        let Some(session) = account::session()? else {
            if !self.roster.devices().is_empty() {
                self.forget_account();
            }
            self.set_status(Status::SignedOut);
            // (une connexion au compte réveille ce fil sans attendre)
            self.next_try = Instant::now() + Duration::from_secs(20);
            return Ok(());
        };
        self.set_status(Status::Connecting);
        service::register(&session, &self.prefs.device, &self.prefs.name)?;
        // Le canal d'abord, la lecture ensuite : rien ne peut changer entre
        // les deux sans être signalé.
        let channel = realtime::Channel::open(&account::service(), account::public_key(), &session.user, &session.access)?;
        self.link = Some(Link { session, channel, present_at: Instant::now() });
        self.read_devices()?;
        self.read_tabs(None)?;
        self.connected_at = Some(Instant::now());
        self.set_status(Status::Live);
        self.emit(Event::Shared(String::new()));
        // Les documents et l'historique aussi : ce qui a changé hors ligne.
        for kind in ["open", "bookmarks", "extensions", "settings", "folders"] {
            self.emit(Event::DocChanged(kind.to_string()));
        }
        self.emit(Event::HistoryChanged);
        Ok(())
    }

    /// Relit les onglets de tous les appareils, ou d'un seul.
    fn read_tabs(&mut self, device: Option<&str>) -> Result<(), String> {
        let Some(link) = &self.link else { return Ok(()) };
        if !self.prefs.kinds.tabs {
            // Onglets ouverts coupés : on n'en lit pas, et ceux que cet
            // appareil avait publiés sont effacés du service.
            if device.is_none() {
                service::unpublish(&link.session, &self.prefs.device)?;
                self.outbox.forget();
                self.published = false;
                if self.roster.apply(Vec::new(), true, &self.prefs.device) {
                    self.emit_lists();
                }
            }
            return Ok(());
        }
        let rows = service::tabs(&link.session, device)?;
        if device.is_none() {
            self.published = rows.iter().any(|row| row.device == self.prefs.device);
            if !self.published {
                self.outbox.forget();
            }
        }
        if self.roster.apply(rows, device.is_none(), &self.prefs.device) {
            self.emit_lists();
        }
        Ok(())
    }

    /// Un tour : écouter le canal, relire ce qu'il annonce, publier ce qui
    /// attend. Une erreur ferme la connexion ; elle sera rouverte.
    fn step(&mut self) -> Result<(), String> {
        let Some(link) = &mut self.link else { return Ok(()) };
        let changes = link.channel.poll()?;
        let mut devices = false;
        let mut stale: Vec<String> = Vec::new();
        let time = now();
        for key in self.signals.due(time) {
            match key.split_once(':') {
                Some(("tabs", device)) => stale.push(device.to_string()),
                Some(("doc", kind)) => self.emit(Event::DocChanged(kind.to_string())),
                _ => self.emit(Event::HistoryChanged),
            }
        }
        for change in changes {
            let device = change["device"].as_str().unwrap_or_default();
            match change["what"].as_str() {
                Some("shared") => self.emit(Event::Shared(change["at"].as_str().unwrap_or_default().to_string())),
                // (ses propres onglets : c'est l'écho de ce qu'on vient d'envoyer)
                Some("tabs") if device != self.prefs.device && self.prefs.kinds.tabs => {
                    if change["gone"] == true {
                        if self.roster.remove(device) {
                            self.emit_lists();
                        }
                    } else if self.roster.stale(device, change["rev"].as_u64().unwrap_or(u64::MAX))
                        && !stale.iter().any(|known| known == device)
                        && self.signals.offer(&format!("tabs:{device}"), time)
                    {
                        stale.push(device.to_string());
                    }
                }
                Some("doc") if device != self.prefs.device => {
                    if let Some(kind) = change["kind"].as_str()
                        && self.signals.offer(&format!("doc:{kind}"), time)
                    {
                        self.emit(Event::DocChanged(kind.to_string()));
                    }
                }
                Some("history") if device != self.prefs.device => {
                    if self.signals.offer("history", time) {
                        self.emit(Event::HistoryChanged);
                    }
                }
                Some("devices") => devices = true,
                _ => {}
            }
        }
        if devices {
            self.read_devices()?;
        }
        for device in stale {
            // Un appareil encore inconnu : la liste d'abord.
            if !self.roster.has(&device) {
                self.read_devices()?;
            }
            self.read_tabs(Some(&device))?;
        }

        let Some(link) = &mut self.link else { return Ok(()) };
        // Le jeton arrive à sa fin : le canal reçoit le nouveau.
        // (au même seuil que le renouvellement : plus tôt, l'ancien jeton serait
        // redonné au canal à chaque tour)
        if link.session.expires <= store::now() + account::RENEW_BEFORE {
            // (plus de compte ici : la reconnexion le constatera, sans rien effacer)
            let session = account::session()?.ok_or("aucun compte sur cet ordinateur")?;
            link.channel.token(&session.access)?;
            link.session = session;
        }
        if link.present_at.elapsed() > PRESENT_EVERY {
            self.present()?;
            self.read_devices()?;
        }

        let Some(link) = &self.link else { return Ok(()) };
        if self.prefs.kinds.tabs {
            let time = now();
            if let Some((rev, tabs)) = self.outbox.due(time).map(|(rev, tabs)| (rev, tabs.clone())) {
                match service::publish(&link.session, &self.prefs.device, rev, &tabs) {
                    Ok(()) => {
                        self.outbox.sent(rev, tabs, time);
                        self.published = true;
                    }
                    // Refusé pour de bon : on n'insiste pas, le prochain
                    // changement repartira.
                    Err(error) if model::is_refusal(&error) => {
                        self.outbox.sent(rev, tabs, time);
                        self.refused("tabs", &error);
                    }
                    Err(error) => return Err(error),
                }
            }
        }
        Ok(())
    }
}
