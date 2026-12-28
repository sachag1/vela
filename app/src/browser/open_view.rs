//! Les onglets ouverts, les favoris et les extensions partagés avec le compte.
//! Le fil de synchronisation ne fait que transporter (lire, envoyer sous
//! condition) : c'est ici, dans la fenêtre, qu'on décide, avec `sync/open.rs`
//! et `sync/lists.rs`. Règle d'or : rien ne disparaît d'un autre appareil
//! tant que l'utilisateur ne l'a pas fermé ici.

use std::{
    collections::{HashMap, HashSet},
    time::{Duration, Instant},
};

use gpui::{div, prelude::*, px, rgb, rgba, AnyElement, Context, SharedString};
use serde_json::{json, Value};
use vela_shell::trace::mark;

use super::{history_view::HistState, Browser, Tab};
use crate::{
    dev::t,
    engine::{Cmd, TabId},
    extensions,
    settings::th,
    safe,
    store::{self, Kind, SavedFolder},
    sync::{
        self,
        folders::{self, OTHERS},
        labels::{Folder, Label},
        lists,
        model::{self, Kinds, Pace},
        open::{self, Entry, Mass, Op},
        state::{self, SyncState},
        Put,
    },
};

/// Un document vide efface sans question jusqu'à ce nombre d'onglets connus.
const MAX_QUIET_REMOVAL: usize = 20;
/// Les documents, dans l'ordre des indices utilisés partout ici.
const KINDS: [&str; 5] = ["open", "bookmarks", "extensions", "settings", "folders"];
/// Un changement local attend ce calme avant de partir, et jamais plus que
/// `LONGEST` après le premier.
const QUIET: Duration = Duration::from_secs(1);
const LONGEST: Duration = Duration::from_secs(5);
const RETRY: Duration = Duration::from_secs(5);
/// Après le chargement d'une page venue du compte, ses redirections ne sont
/// pas des changements faits ici.
const GRACE: Duration = Duration::from_secs(10);
/// Après un geste dans une page, un changement d'adresse reste un choix d'ici,
/// même si on est passé à un autre onglet avant que le site réponde.
const STEERED: Duration = Duration::from_secs(60);

/// Une page change d'adresse d'elle-même : personne ne la regarde, personne
/// n'y a touché depuis peu, et ce n'est pas un onglet épinglé (son adresse
/// partagée est celle de son épingle).
fn drifts(kind: Kind, watched: bool, steered: Option<Duration>) -> bool {
    kind == Kind::Normal && !watched && steered.is_none_or(|since| since > STEERED)
}
const MAX_TRIES: u8 = 4;
/// Les limites d'un document, à l'envoi comme à la réception.
const MAX_TABS: usize = 500;
const MAX_BOOKMARKS: usize = 5000;
const MAX_EXTENSIONS: usize = 30;
/// Extensions installées d'après le compte, au plus, à chaque lancement.
const MAX_INSTALLS: usize = 10;
/// Taille d'un document de favoris : sous la limite du service (400 ko).
const BOOKMARKS_BYTES: usize = 380_000;

/// Un document tel que le compte l'a donné.
#[derive(Clone)]
struct Remote {
    data: Option<Value>,
    at: Option<String>,
}

/// Un envoi en route : ce qui sera la base s'il aboutit.
struct Pending {
    base: Value,
    sent: Value,
    closed: Vec<String>,
    /// Les onglets navigués ici et la place envoyée : convenue s'il aboutit.
    places: Vec<(String, (String, String))>,
}

#[derive(Default)]
struct Flow {
    /// Le genre est partagé (et le premier tour fait).
    active: bool,
    /// Une lecture est à lancer.
    want: bool,
    inflight: bool,
    retry_at: Option<Instant>,
    remote: Option<Remote>,
    /// Une version du compte est à fusionner dès que la porte s'ouvre.
    holding: bool,
    tries: u8,
    pending: Option<Pending>,
    signature: Vec<String>,
    changed: Option<Instant>,
    first: Option<Instant>,
    /// Le service refuse ce document : on n'insiste pas avant qu'il change.
    refused: bool,
}

impl Flow {
    fn off(&mut self) {
        *self = Flow::default();
    }
}

#[derive(Default)]
pub(super) struct DocsState {
    pub(super) state: Option<SyncState>,
    flows: [Flow; 5],
    /// Les identités des onglets ordinaires au dernier tour : ce qui a disparu
    /// depuis est fermé.
    prev: HashSet<String>,
    /// Les onglets écrits épinglés la dernière fois dans le document des
    /// onglets ouverts.
    marked: HashSet<String>,
    sync_loads: HashMap<TabId, Instant>,
    /// Le dernier geste fait dans une page (`STEERED`).
    steered: HashMap<TabId, Instant>,
    protected: HashSet<String>,
    /// Les pages ouvertes ici (chargées) au dernier tour.
    kept: HashSet<String>,
    /// Les onglets que le compte a retirés pendant qu'ils étaient épinglés
    /// ici : l'épingle ne part qu'avec le document des réglages, et l'onglet
    /// ne doit pas rester ensuite sans que personne ne le connaisse.
    pub(super) closed_pinned: HashSet<String>,
    /// Les extensions du compte absentes d'ici, (identifiant, nom) : une
    /// question pour chacune, l'une après l'autre.
    to_ask: Vec<(String, String)>,
    /// Extensions à installer, celles déjà essayées depuis le lancement.
    to_install: Vec<String>,
    tried: HashSet<String>,
    installing: bool,
    installed: usize,
    visits: HashMap<TabId, Option<(String, u64)>>,
    pub(super) history: HistState,
    /// La réponse de l'utilisateur à un retrait en masse, pour le prochain tour.
    mass: Mass,
    /// La question posée à l'utilisateur, s'il y en a une.
    pub(super) ask: Option<Ask>,
    /// Le rythme d'envoi de l'adresse de chaque onglet.
    pace: HashMap<String, Pace>,
    started: Option<Instant>,
    /// Les extensions d'ici, relues quand le dossier change.
    extensions: Option<(Option<std::time::SystemTime>, Vec<Value>)>,
}

/// Une question à l'utilisateur.
pub(super) enum Ask {
    /// Le compte a retiré ce nombre d'onglets d'un coup.
    Mass,
    /// Un autre compte : ajouter ce qui est sur ce PC ?
    Join,
    /// Une extension du compte (identifiant, nom) : l'installer ici aussi ?
    Extension(String, String),
}

fn key_url(item: &Value) -> String {
    item["url"].as_str().unwrap_or_default().to_string()
}

fn key_id(item: &Value) -> String {
    item["id"].as_str().unwrap_or_default().to_string()
}

fn index_of(kind: &str) -> Option<usize> {
    KINDS.iter().position(|known| *known == kind)
}

fn wanted(kinds: &Kinds, index: usize) -> bool {
    match index {
        0 => kinds.tabs,
        // (les dossiers sont le rangement des favoris : ils vont ensemble)
        1 | 4 => kinds.bookmarks,
        2 => kinds.extensions,
        _ => kinds.settings,
    }
}

impl Browser {
    /// Ce genre est-il partagé en ce moment ?
    fn docs_on(&self, index: usize) -> bool {
        let prefs = &self.live.live.prefs;
        // (le rangement attend que les favoris du disque soient lus ; illisibles,
        // ils passeraient pour retirés)
        if matches!(index, 1 | 4) && self.history.unreadable() {
            return false;
        }
        !self.private && self.account.account.is_some() && prefs.enabled && wanted(&self.live.live.kinds(), index) && (index != 4 || self.favorites.ready)
    }

    /// L'état gardé pour le compte connecté ; faux s'il n'y en a pas.
    fn docs_ensure(&mut self) -> bool {
        let Some(user) = self.account.account.as_ref().map(|account| account.user.clone()) else { return false };
        if self.docs.state.as_ref().is_none_or(|state| state.user != user) {
            let history = std::mem::take(&mut self.docs.history);
            // Un autre compte que le dernier relié à cet ordinateur : la
            // question est posée, et rien de neuf ne part avant la réponse.
            let other = state::is_other_account(&user);
            if state::last_account().is_none() {
                state::remember_account(&user);
            }
            let mut state = SyncState::load(&user);
            if safe::damage("settings.json").is_some() && state.settings.base.take().is_some() {
                // (des réglages repris d'une copie ne sont pas des choix faits ici)
                state.save();
            }
            self.docs = DocsState {
                state: Some(state),
                history,
                started: Some(Instant::now()),
                ask: other.then_some(Ask::Join),
                ..DocsState::default()
            };
            if other != self.live.live.hold {
                self.live.live.hold = other;
                self.live.live.configure();
            }
        }
        true
    }

    /// Oublier ce qui lie cet ordinateur au compte (déconnexion, compte
    /// changé) : les onglets d'ici restent, et les adresses qu'on y sait
    /// dépassées (`SyncState::behind`).
    pub(super) fn docs_forget(&mut self) {
        let left = self.docs.state.take().or_else(SyncState::saved).map(|state| state.after_sign_out()).filter(|left| !left.behind.is_empty());
        self.docs = DocsState::default();
        match left {
            Some(left) => left.save(),
            None => SyncState::forget(),
        }
    }

    /// Le nom déjà convenu pour un onglet : un épinglé arrive par un autre
    /// document que son nom, et parfois après lui.
    pub(super) fn agreed_name(&self, uid: &str) -> Option<String> {
        let base = self.docs.state.as_ref()?.open.base.as_ref()?;
        base.iter().find(|entry| entry.uid == uid)?.name.as_deref().map(super::tab_rename::clean_name)
    }

    /// Les onglets d'ici admis dans le document, dans l'ordre de la barre.
    fn open_local(&self) -> Vec<Entry> {
        // Un onglet épinglé garde sa place dans le document (épingler n'est pas
        // fermer) ; marqué s'ils sont partagés, pour que celui qui reçoit les
        // épinglés par ailleurs ne le crée pas une seconde fois. Il garde son
        // adresse d'origine : le naviguer ne bouge rien ailleurs.
        let pinned_shared = self.live.live.prefs.kinds.pinned;
        let folders: HashMap<&str, &SavedFolder> = self.folders.iter().filter(|folder| folder.kind == Kind::Normal).map(|folder| (folder.id.as_str(), folder)).collect();
        self.tabs
            .iter()
            .filter(|tab| !tab.uid.is_empty() && model::shareable(&tab.url) && tab.url.len() < 2000)
            .take(MAX_TABS)
            .map(|tab| {
                let normal = tab.kind == Kind::Normal;
                Entry {
                    uid: tab.uid.clone(),
                    space: tab.space.clone(),
                    url: if normal { tab.url.clone() } else { tab.home.clone() },
                    title: tab.title.chars().take(200).collect(),
                    pinned: !normal && pinned_shared,
                    // (on ne dit rien d'un épinglé qui n'est pas partagé ; les
                    // dossiers d'épinglés voyagent avec les favoris)
                    name: (normal || pinned_shared).then(|| tab.name.clone()),
                    folder: normal.then(|| {
                        let folder = folders.get(tab.folder.as_str()).filter(|folder| folder.space == tab.space);
                        folder.map(|folder| Folder { id: folder.id.clone(), name: folder.name.clone(), color: folder.color.clone(), icon: folder.icon.clone() }).unwrap_or_default()
                    }),
                }
            })
            .collect()
    }

    /// Les onglets d'ici dont l'adresse reste, même si le compte en a une
    /// autre : une page ouverte sur cet ordinateur n'y change jamais à cause
    /// d'un autre, même longtemps après. L'adresse du compte y reste, et vient
    /// ici quand la page n'est plus chargée : au prochain lancement, sauf pour
    /// l'onglet regardé à la fermeture, qui s'ouvre aussitôt là où il était.
    fn keep_uids(&self) -> HashSet<String> {
        self.tabs.iter().filter(|tab| tab.loaded && !tab.uid.is_empty()).map(|tab| tab.uid.clone()).collect()
    }

    /// Les onglets que la synchronisation ne ferme ni ne fait naviguer : celui
    /// qu'on regarde, l'autre de la paire, et celui qui joue un média.
    fn protected_uids(&self) -> HashSet<String> {
        let beside = self.split_companion();
        let playing = self.media.as_ref().filter(|media| media.playing).map(|media| media.tab);
        self.tabs
            .iter()
            .filter(|tab| !tab.uid.is_empty() && (Some(tab.id) == self.active || Some(tab.id) == beside || Some(tab.id) == playing))
            .map(|tab| tab.uid.clone())
            .collect()
    }

    /// Les favoris d'ici admis dans le document : les plus récents d'abord,
    /// dans ce qui tient dans la limite. Ceux qui ne tiennent pas restent ici,
    /// ils ne sont pas des retraits.
    fn bookmark_items(&self) -> Vec<Value> {
        let items: Vec<Value> = self
            .history
            .bookmarks_recent()
            .into_iter()
            .filter(|(url, _)| model::shareable(url) && url.len() < 2000)
            .take(MAX_BOOKMARKS)
            .map(|(url, title)| serde_json::json!({ "url": url, "title": title.chars().take(200).collect::<String>() }))
            .collect();
        lists::fit(items, BOOKMARKS_BYTES)
    }

    /// Les extensions d'ici : le dossier n'est relu que s'il a changé.
    fn extension_items(&mut self) -> Vec<Value> {
        let stamp = extensions::stamp();
        if self.docs.extensions.as_ref().is_none_or(|(known, _)| *known != stamp || stamp.is_none()) {
            let items: Vec<Value> = extensions::list()
                .into_iter()
                .filter(|extension| extensions::is_store_id(&extension.folder))
                .take(MAX_EXTENSIONS)
                .map(|extension| serde_json::json!({ "id": extension.folder, "name": extension.name.chars().take(100).collect::<String>() }))
                .collect();
            self.docs.extensions = Some((stamp, items));
        }
        self.docs.extensions.as_ref().map(|(_, items)| items.clone()).unwrap_or_default()
    }

    // ---------- à chaque battement ----------

    pub(super) fn docs_tick(&mut self, cx: &mut Context<Self>) {
        if self.private {
            return;
        }
        if self.account.account.is_none() {
            self.docs = DocsState::default();
            return;
        }
        if !self.docs_ensure() {
            return;
        }
        let now = Instant::now();
        if self.every(600) {
            self.docs_expire();
        }
        for index in 0..KINDS.len() {
            if !self.docs_on(index) {
                self.docs.flows[index].off();
                if index == 0 {
                    self.docs.prev.clear();
                }
            } else if !self.docs.flows[index].active {
                self.docs.flows[index].active = true;
                self.docs.flows[index].want = true;
            }
        }
        if self.every(30) {
            if self.docs.flows[0].active {
                self.open_watch(now);
            }
            if self.every(120) {
                self.lists_watch(now);
            }
        }
        // Ce qui est montré ou joué a changé : ce qui attendait peut passer.
        if self.docs.flows[0].active && self.docs.flows[0].remote.is_some() && !self.docs.flows[0].inflight {
            let protected = self.protected_uids();
            // (de même une page ouverte ici qui ne l'est plus : l'adresse
            // du compte qu'elle attendait peut enfin passer)
            let kept = self.keep_uids();
            if protected != self.docs.protected || kept != self.docs.kept {
                self.docs.protected = protected;
                self.docs.kept = kept;
                self.docs.flows[0].holding = true;
            }
        }
        let gate = !self.sync_busy();
        for index in 0..KINDS.len() {
            let flow = &mut self.docs.flows[index];
            if !flow.active {
                continue;
            }
            if flow.want && !flow.inflight && flow.retry_at.is_none_or(|at| now >= at) {
                flow.want = false;
                flow.inflight = true;
                self.live.live.get_doc(KINDS[index]);
            }
            // (les espaces et les épinglés du compte d'abord : un onglet
            // épinglé ailleurs adopte celui d'ici)
            if flow.holding && !flow.inflight && (index != 0 || gate) {
                flow.holding = false;
                self.docs_process(index, cx);
            }
        }
        self.history_tick();
        self.extension_ask(cx);
        self.install_next(cx);
    }

    /// Donner une identité aux onglets, noter ceux qui ont été fermés, et
    /// voir si le document d'ici a changé.
    fn open_watch(&mut self, now: Instant) {
        let mut assigned = false;
        for tab in &mut self.tabs {
            if tab.kind == Kind::Normal && tab.uid.is_empty() {
                tab.uid = state::new_uid();
                assigned = true;
            }
        }
        if assigned {
            self.dirty = true;
        }
        // (épingler n'est pas fermer : l'onglet reste dans le document)
        let existing: HashSet<String> = self.tabs.iter().filter(|tab| !tab.uid.is_empty()).map(|tab| tab.uid.clone()).collect();
        // Un onglet dont l'adresse change sans cesse n'est envoyé qu'à un
        // rythme qui ralentit ; un changement de fragment seul n'envoie rien.
        let millis = self.docs.started.map_or(0, |started| started.elapsed().as_millis() as u64) + 1;
        let mut signature: Vec<String> = Vec::new();
        for entry in self.open_local() {
            let pace = self.docs.pace.entry(entry.uid.clone()).or_insert_with(|| Pace::new(&entry.url));
            signature.push(format!("{}|{}|{}|{:?}|{:?}", entry.uid, entry.space, pace.url(&entry.url, millis), entry.name, entry.folder));
        }
        self.docs.pace.retain(|uid, _| existing.contains(uid));
        let Some(state) = self.docs.state.as_mut() else { return };
        // Disparu d'ici (ou plus ordinaire) depuis le dernier tour : fermé.
        let mut changed = false;
        for uid in self.docs.prev.iter().filter(|uid| !existing.contains(*uid)) {
            if !state.open.closed.contains(uid) {
                state.open.closed.push(uid.clone());
                changed = true;
            }
        }
        let before = state.open.closed.len();
        state.open.closed.retain(|uid| !existing.contains(uid));
        changed |= state.open.closed.len() != before;
        let excess = state.open.closed.len().saturating_sub(2000);
        if excess > 0 {
            state.open.closed.drain(..excess);
        }
        if changed {
            state.save();
        }
        self.docs.prev = existing;
        signature.extend(state.open.closed.iter().map(|uid| format!("x|{uid}")));
        Self::touch(&mut self.docs.flows[0], signature, now);
    }

    /// Les favoris et les extensions d'ici ont-ils changé ?
    fn lists_watch(&mut self, now: Instant) {
        if self.docs.flows[1].active {
            // (l'adresse et le nom : renommer un favori compte comme un changement)
            let signature: Vec<String> = self.bookmark_items().iter().map(|item| format!("{}\t{}", key_url(item), item["title"].as_str().unwrap_or_default())).collect();
            Self::touch(&mut self.docs.flows[1], signature, now);
        }
        if self.docs.flows[2].active {
            let mut signature: Vec<String> = self.extension_items().iter().map(key_id).collect();
            if let Some(state) = &self.docs.state {
                signature.extend(state.extensions.closed.iter().map(|id| format!("x|{id}")));
            }
            Self::touch(&mut self.docs.flows[2], signature, now);
        }
        if self.docs.flows[3].active {
            let signature = vec![self.settings_local().to_string()];
            Self::touch(&mut self.docs.flows[3], signature, now);
        }
        if self.docs.flows[4].active {
            let signature = vec![self.favorites_document().to_string()];
            Self::touch(&mut self.docs.flows[4], signature, now);
        }
    }

    /// Fusionne le rangement des favoris du compte avec celui d'ici.
    fn folders_process(&mut self, remote: Remote, cx: &mut Context<Self>) {
        let theirs = match remote.data {
            Some(data) if data.is_object() => data,
            None => Value::Null,
            // (illisible : rien ne change)
            Some(_) => return,
        };
        let local = self.favorites_document();
        if std::mem::take(&mut self.favorites.at.remade) && let Some(state) = self.docs.state.as_mut() {
            state.folders.base = None;
        }
        // Un document absent n'a pas été vidé : rien n'est convenu.
        let base = if theirs.is_null() { None } else { self.docs.state.as_ref().and_then(|state| state.folders.base.as_ref()).and_then(|base| base.first()) };
        let (merged, publish) = folders::merge(base, &local, &theirs);
        if merged != local {
            mark("documents : folders appliqué");
            self.favorites_apply(&merged, cx);
        }
        if publish {
            let flow = &mut self.docs.flows[4];
            flow.pending = Some(Pending { base: merged.clone(), sent: merged.clone(), closed: Vec::new(), places: Vec::new() });
            flow.inflight = true;
            mark("documents : folders envoyé");
            self.live.live.put_doc("folders", merged, remote.at);
        } else if let Some(state) = self.docs.state.as_mut() {
            state.folders.base = Some(vec![merged]);
            state.folders.at = remote.at;
            state.save();
        }
    }

    /// Les réglages d'ici qui voyagent dans le document `settings` ; la
    /// langue seulement si elle a été choisie (jamais « automatique »).
    fn settings_local(&self) -> Value {
        json!({
            "language": self.settings.language.clone().filter(|language| !language.is_empty()),
            "strict_tracking": self.settings.strict_tracking,
            "sleep_tabs": self.settings.sleep_tabs,
        })
    }

    /// Fusionne les réglages du compte avec ceux d'ici, champ par champ.
    fn settings_process(&mut self, remote: Remote, cx: &mut Context<Self>) {
        let local = self.settings_local();
        let base = self.docs.state.as_ref().and_then(|state| state.settings.base.as_ref()).and_then(|base| base.first().cloned());
        let theirs = match remote.data {
            Some(data) if data.is_object() => data,
            None => Value::Null,
            // (illisible : rien ne change)
            Some(_) => return,
        };
        let (merged, publish) = model::merge_settings(base.as_ref(), &local, &theirs);
        let mut changed = false;
        if let Some(language) = merged["language"].as_str().filter(|language| !language.is_empty())
            && self.settings.language.as_deref() != Some(language)
        {
            self.settings.language = Some(language.to_string());
            changed = true;
        }
        if let Some(strict) = merged["strict_tracking"].as_bool().filter(|strict| *strict != self.settings.strict_tracking) {
            self.settings.strict_tracking = strict;
            changed = true;
        }
        if let Some(sleep) = merged["sleep_tabs"].as_bool().filter(|sleep| *sleep != self.settings.sleep_tabs) {
            self.settings.sleep_tabs = sleep;
            changed = true;
        }
        if changed {
            self.settings.save();
            cx.notify();
        }
        let flow = &mut self.docs.flows[3];
        if publish {
            flow.pending = Some(Pending { base: model::agreed_settings(&merged, &local), sent: merged.clone(), closed: Vec::new(), places: Vec::new() });
            flow.inflight = true;
            mark("documents : settings envoyé");
            self.live.live.put_doc("settings", merged, remote.at);
        } else if let Some(state) = self.docs.state.as_mut() {
            // (rien à envoyer : ce qui est convenu devient la base)
            state.settings.base = Some(vec![model::agreed_settings(&merged, &local)]);
            state.settings.at = remote.at;
            state.save();
        }
    }

    /// Un changement d'ici : une lecture suivra (puis l'envoi) après un
    /// instant de calme, ou au plus tard après cinq secondes.
    fn touch(flow: &mut Flow, signature: Vec<String>, now: Instant) {
        if signature != flow.signature {
            flow.refused = false;
            flow.signature = signature;
            flow.changed = Some(now);
            flow.first.get_or_insert(now);
        }
        if let (Some(last), Some(first)) = (flow.changed, flow.first)
            && (now.duration_since(last) >= QUIET || now.duration_since(first) >= LONGEST)
        {
            flow.want = true;
            flow.changed = None;
            flow.first = None;
        }
    }

    // ---------- ce que dit le fil ----------

    pub(super) fn docs_event(&mut self, event: sync::Event) {
        match event {
            sync::Event::DocChanged(kind) => {
                if let Some(index) = index_of(&kind).filter(|index| self.docs_on(*index)) {
                    self.docs.flows[index].want = true;
                }
            }
            sync::Event::Doc { kind, doc, ok } => {
                let Some(index) = index_of(&kind) else { return };
                let on = self.docs_on(index);
                let flow = &mut self.docs.flows[index];
                flow.inflight = false;
                if !on || !flow.active {
                    return;
                }
                if !ok {
                    if !flow.refused {
                        flow.want = true;
                        flow.retry_at = Some(Instant::now() + RETRY);
                    }
                    return;
                }
                let count = doc.as_ref().and_then(|(data, _)| data.as_array()).map_or(0, Vec::len);
                mark(&format!("documents : {kind} reçu ({count} éléments)"));
                flow.remote = Some(Remote { at: doc.as_ref().map(|(_, at)| at.clone()), data: doc.map(|(data, _)| data) });
                flow.tries = 0;
                flow.holding = true;
            }
            sync::Event::DocPut { kind, put } => {
                let Some(index) = index_of(&kind) else { return };
                let flow = &mut self.docs.flows[index];
                flow.inflight = false;
                let pending = flow.pending.take();
                match put {
                    Some(Put::Done(at)) => {
                        let Some(pending) = pending else { return };
                        mark(&format!("documents : {kind} envoyé"));
                        flow.tries = 0;
                        flow.remote = Some(Remote { data: Some(pending.sent.clone()), at: Some(at.clone()) });
                        self.commit(index, pending, Some(at));
                    }
                    Some(Put::Conflict(fresh)) => {
                        flow.tries += 1;
                        match fresh {
                            Some((data, at)) if flow.tries <= MAX_TRIES => {
                                mark(&format!("documents : {kind} a changé entre-temps"));
                                flow.remote = Some(Remote { data: Some(data), at: Some(at) });
                                flow.holding = true;
                            }
                            _ => {
                                flow.want = true;
                                flow.retry_at = Some(Instant::now() + RETRY);
                            }
                        }
                    }
                    None => {
                        if !flow.refused {
                            flow.want = true;
                            flow.retry_at = Some(Instant::now() + RETRY);
                        }
                    }
                }
            }
            sync::Event::Refused { kind } => {
                let Some(index) = index_of(&kind) else {
                    // (l'historique, les onglets d'appareil)
                    if kind == "tabs" {
                        self.say(t("Le compte refuse les onglets envoyés d'ici", "The account refuses the tabs sent from here"));
                    } else {
                        self.history_event(sync::Event::Refused { kind });
                    }
                    return;
                };
                if !std::mem::replace(&mut self.docs.flows[index].refused, true) {
                    let what = [t("les onglets", "the tabs"), t("les favoris", "the bookmarks"), t("les extensions", "the extensions"), t("les réglages", "the settings"), t("les dossiers", "the folders")][index.min(4)];
                    self.say(format!("{} {what}", t("Le compte refuse", "The account refuses")));
                }
            }
            other => self.history_event(other),
        }
    }

    /// La version envoyée devient la base convenue ; ce qui a été fermé et
    /// confirmé est oublié.
    fn commit(&mut self, index: usize, pending: Pending, at: Option<String>) {
        let Some(state) = self.docs.state.as_mut() else { return };
        match index {
            0 => {
                state.open.base = serde_json::from_value(pending.base).ok();
                state.open.closed.retain(|uid| !pending.closed.contains(uid));
                state.open.at = at;
                state.shown.extend(pending.places);
                state.behind.clear();
            }
            1 => {
                state.bookmarks.base = serde_json::from_value(pending.base).ok();
                state.bookmarks.closed.retain(|key| !pending.closed.contains(key));
                state.bookmarks.at = at;
            }
            3 => {
                state.settings.base = Some(vec![pending.base]);
                state.settings.at = at;
            }
            4 => {
                state.folders.base = Some(vec![pending.base]);
                state.folders.at = at;
            }
            _ => {
                state.extensions.base = serde_json::from_value(pending.base).ok();
                state.extensions.closed.retain(|key| !pending.closed.contains(key));
                state.extensions.at = at;
            }
        }
        state.save();
    }

    fn docs_process(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(remote) = self.docs.flows[index].remote.clone() else { return };
        if index == 0 {
            // (un onglet fermé il y a un instant est noté avant la fusion :
            // sinon le compte, qui l'a encore, le rendrait)
            self.open_watch(Instant::now());
            self.open_process(remote, cx);
        } else if index == 3 {
            self.settings_process(remote, cx);
        } else if index == 4 {
            self.folders_process(remote, cx);
        } else {
            self.list_process(index, remote, cx);
        }
    }

    // ---------- les onglets ouverts ----------

    fn open_process(&mut self, remote: Remote, cx: &mut Context<Self>) {
        // Un document absent n'est pas une liste vide qu'on aurait vidée : rien
        // de convenu. Un document illisible ne change rien nulle part.
        // Les entrées illisibles ou trop longues sont sautées ; au-delà de 500,
        // le reste est ignoré.
        let mut skipped = 0;
        let (entries, ok) = match &remote.data {
            None => (Vec::new(), true),
            Some(Value::Array(items)) => {
                let parsed: Vec<Entry> = items
                    .iter()
                    .filter_map(|item| serde_json::from_value::<Entry>(item.clone()).ok())
                    .filter(|entry| !entry.uid.is_empty() && entry.uid.len() <= 64 && entry.url.len() < 2000)
                    .take(MAX_TABS)
                    .collect();
                skipped = items.len() - parsed.len();
                (parsed, true)
            }
            Some(_) => (Vec::new(), false),
        };
        if !ok {
            mark("documents : open illisible, rien ne change");
            return;
        }
        let local = self.open_local();
        let spaces: HashSet<String> = self.spaces.iter().map(|space| space.id.clone()).collect();
        let fallback = self.spaces.first().map(|space| space.id.clone()).unwrap_or_default();
        let protected = self.protected_uids();
        let keep = self.keep_uids();
        let mass = std::mem::take(&mut self.docs.mass);
        let marked = std::mem::take(&mut self.docs.marked);
        self.docs.marked = local.iter().filter(|entry| entry.pinned).map(|entry| entry.uid.clone()).collect();
        let Some(state) = self.docs.state.as_mut() else { return };
        let closed: HashSet<String> = state.open.closed.iter().cloned().collect();
        let base = if remote.data.is_none() { None } else { state.open.base.clone() };
        let mut mint = state::new_uid;
        // Un document vide ou tronqué n'est jamais une demande de retrait en
        // masse (fermer ses derniers onglets, au plus vingt, reste permis).
        let suspect = skipped > 0 || (entries.is_empty() && base.as_ref().is_some_and(|base| base.len() > MAX_QUIET_REMOVAL));
        let outcome = open::merge(
            &open::Input {
                base: base.as_deref(),
                local: &local,
                closed: &closed,
                remote: &entries,
                remote_ok: true,
                protected: &protected,
                spaces: &spaces,
                fallback: &fallback,
                shown: &state.shown,
                behind: &state.behind,
                keep: &keep,
                mass,
                suspect,
                marked: &marked,
            },
            &mut mint,
        );
        // (ce qui a changé ici n'est convenu qu'une fois l'envoi accepté)
        let places = outcome.moved.keys().filter_map(|uid| Some((uid.clone(), outcome.shown.get(uid)?.clone()))).collect();
        state.shown = if outcome.publish { open::settled(&outcome) } else { outcome.shown.clone() };
        let remote_uids: HashSet<&str> = entries.iter().map(|entry| entry.uid.as_str()).collect();
        let sent_closed = state.open.closed.clone();
        let pending = Pending { base: serde_json::to_value(&outcome.base).unwrap_or(Value::Null), sent: serde_json::to_value(&outcome.merged).unwrap_or(Value::Null), closed: sent_closed, places };
        if !outcome.publish {
            // Rien à envoyer : la base est ce qu'on vient de convenir.
            state.open.closed.retain(|uid| remote_uids.contains(uid.as_str()));
            state.open.base = Some(outcome.base.clone());
            state.behind.clear();
            state.open.at = remote.at.clone();
            state.save();
        } else {
            state.save();
        }
        let added = outcome.ops.iter().filter(|op| matches!(op, Op::Add { .. })).count();
        let removed = outcome.ops.iter().filter(|op| matches!(op, Op::Remove { .. })).count();
        if added + removed > 0 {
            mark(&format!("documents : open appliqué ({added} ajouté(s), {removed} retiré(s))"));
        }
        let publish = outcome.publish;
        let merged = outcome.merged.clone();
        let held = outcome.held.len();
        let order = outcome.order.clone();
        self.open_apply(outcome.ops, outcome.labels, cx);
        self.open_arrange(&order);
        if held > 0 {
            mark(&format!("documents : open, retrait de {held} onglets en attente de réponse"));
            if self.docs.ask.is_none() {
                self.docs.ask = Some(Ask::Mass);
            }
        } else if matches!(self.docs.ask, Some(Ask::Mass)) {
            self.docs.ask = None;
        }
        if outcome.unknown_space {
            mark("documents : espace inconnu, relecture des espaces");
            self.sync_soon(cx);
        }
        if publish {
            let flow = &mut self.docs.flows[0];
            flow.pending = Some(pending);
            flow.inflight = true;
            mark(&format!("documents : open envoyé ({} éléments)", merged.len()));
            self.live.live.put_doc("open", serde_json::to_value(&merged).unwrap_or(Value::Null), remote.at);
        }
    }

    /// Fait ici ce que la fusion a décidé.
    fn open_apply(&mut self, ops: Vec<Op>, labels: Vec<Label>, cx: &mut Context<Self>) {
        for op in ops {
            match op {
                Op::Adopt { local, remote } | Op::Readd { old: local, new: remote } => {
                    if let Some(tab) = self.tabs.iter_mut().find(|tab| tab.uid == local) {
                        tab.uid = remote;
                        self.dirty = true;
                    }
                }
                Op::Add { entry, after } => self.open_add(entry, after),
                Op::Remove { uid } => self.open_remove(&uid),
                Op::Update { uid, space, url } => self.open_update(&uid, space, url),
            }
        }
        self.open_label(labels);
        self.docs.prev = self.tabs.iter().filter(|tab| !tab.uid.is_empty()).map(|tab| tab.uid.clone()).collect();
        if let Some(state) = self.docs.state.as_ref() {
            state.save();
        }
        cx.notify();
    }

    /// Donne aux onglets le nom et le dossier venus du compte.
    fn open_label(&mut self, labels: Vec<Label>) {
        for Label { uid, name, folder } in labels {
            let Some(index) = self.tabs.iter().position(|tab| tab.uid == uid) else { continue };
            self.dirty = true;
            if let Some(name) = name {
                self.tabs[index].name = super::tab_rename::clean_name(&name);
            }
            let Some(folder) = folder.filter(|_| self.tabs[index].kind == Kind::Normal) else { continue };
            // (un dossier d'épinglés du même nom de code n'est pas le sien)
            let taken = self.folders.iter().any(|known| known.id == folder.id && known.kind != Kind::Normal);
            if folder.id.is_empty() || folder.id.len() > 64 || folder.id == OTHERS || taken {
                self.tabs[index].folder.clear();
                continue;
            }
            let space = self.tabs[index].space.clone();
            let lived_in = |space: &str| self.tabs.iter().any(|tab| tab.folder == folder.id && tab.space == space);
            let (name, icon) = (super::tab_rename::clean_name(&folder.name), folder.icon.chars().take(4).collect());
            match self.folders.iter().position(|known| known.id == folder.id) {
                Some(position) => {
                    // Parti tout entier dans un autre espace, il y suit ses onglets.
                    let moved = !lived_in(&self.folders[position].space);
                    let known = &mut self.folders[position];
                    (known.name, known.color, known.icon) = (name, folder.color, icon);
                    if moved {
                        known.space = space;
                    }
                }
                None => self.folders.push(SavedFolder { id: folder.id.clone(), space, kind: Kind::Normal, name, collapsed: false, color: folder.color, icon }),
            }
            self.tabs[index].folder = folder.id;
        }
        super::folders::normalize(&mut self.tabs, &mut self.folders);
    }

    fn mark_from_sync(&mut self, uid: &str) {
        if let Some(state) = self.docs.state.as_mut()
            && !state.from_sync.iter().any(|known| known == uid)
        {
            state.from_sync.push(uid.to_string());
        }
    }

    fn is_from_sync(&self, uid: &str) -> bool {
        self.docs.state.as_ref().is_some_and(|state| state.from_sync.iter().any(|known| known == uid))
    }

    /// Une visite de plus dans l'historique, ou une page qui réécrit son
    /// adresse en boucle ?
    pub(super) fn docs_visit_counts(&mut self, id: TabId, url: &str) -> bool {
        let millis = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |elapsed| elapsed.as_millis() as u64);
        model::visit_counts(self.docs.visits.entry(id).or_default(), url, millis)
    }

    /// Range les onglets ordinaires dans l'ordre convenu, sans toucher aux
    /// autres ni à l'onglet actif (il est repéré par son numéro).
    fn open_arrange(&mut self, order: &[String]) {
        let rank: HashMap<&str, usize> = order.iter().enumerate().map(|(index, uid)| (uid.as_str(), index)).collect();
        let before: Vec<TabId> = self.tabs.iter().map(|tab| tab.id).collect();
        let movable = |tab: &Tab| tab.kind == Kind::Normal && rank.contains_key(tab.uid.as_str());
        let flags: Vec<bool> = self.tabs.iter().map(movable).collect();
        let (mut moving, fixed): (Vec<Tab>, Vec<Tab>) = std::mem::take(&mut self.tabs).into_iter().partition(|tab| movable(tab));
        moving.sort_by_key(|tab| rank[tab.uid.as_str()]);
        let (mut moving, mut fixed) = (moving.into_iter(), fixed.into_iter());
        self.tabs = flags.iter().filter_map(|moved| if *moved { moving.next() } else { fixed.next() }).collect();
        if self.tabs.iter().map(|tab| tab.id).ne(before) {
            self.dirty = true;
        }
    }

    /// Ce qui se périme : les pages disparues, les onglets venus du compte
    /// qui n'existent plus.
    fn docs_expire(&mut self) {
        let ids: HashSet<TabId> = self.tabs.iter().map(|tab| tab.id).collect();
        let uids: HashSet<String> = self.tabs.iter().map(|tab| tab.uid.clone()).collect();
        self.docs.visits.retain(|id, _| ids.contains(id));
        self.docs.sync_loads.retain(|id, since| ids.contains(id) && since.elapsed() < GRACE * 3);
        if let Some(state) = self.docs.state.as_mut() {
            let before = state.from_sync.len();
            state.from_sync.retain(|uid| uids.contains(uid));
            if state.from_sync.len() != before {
                state.save();
            }
        }
    }

    /// La réponse de l'utilisateur à la question posée.
    pub(super) fn docs_answer(&mut self, answer: &str, cx: &mut Context<Self>) {
        match (self.docs.ask.take(), answer) {
            (Some(Ask::Mass), "close") => {
                self.docs.mass = Mass::Close;
                self.docs.flows[0].holding = true;
            }
            (Some(Ask::Mass), _) => {
                self.docs.mass = Mass::Keep;
                self.docs.flows[0].holding = true;
            }
            (Some(Ask::Join), choice) => {
                if choice == "keep" {
                    let kinds = &mut self.live.live.prefs.kinds;
                    kinds.spaces = false;
                    kinds.pinned = false;
                    kinds.tabs = false;
                    kinds.history = false;
                    kinds.bookmarks = false;
                    kinds.extensions = false;
                    kinds.settings = false;
                    self.say(t("Gardé séparé : à rallumer dans Réglages > Appareils", "Kept separate: turn back on in Settings > Devices"));
                }
                if let Some(user) = self.docs.state.as_ref().map(|state| state.user.clone()) {
                    state::remember_account(&user);
                }
                self.live.live.hold = false;
                self.live.live.configure();
            }
            (Some(Ask::Extension(id, _)), "install") => self.docs.to_install.push(id),
            (Some(Ask::Extension(id, _)), _) => {
                if let Some(state) = self.docs.state.as_mut() {
                    state.declined.push(id);
                    state.save();
                }
            }
            (None, _) => {}
        }
        cx.notify();
    }

    /// La question en cours, en bandeau au-dessus de la fenêtre.
    pub(super) fn docs_ask_view(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let ask = self.docs.ask.as_ref()?;
        let (text, yes, no, yes_answer, no_answer) = match ask {
            Ask::Extension(_, name) => (
                SharedString::from(format!("{} {name}", t("Extension de votre compte :", "Extension from your account:"))),
                t("Installer ici", "Install here"),
                t("Pas sur ce PC", "Not on this PC"),
                "install",
                "decline",
            ),
            Ask::Join => (
                t("Ajouter ce qui est sur ce PC à ce compte ?", "Add what is on this PC to this account?").into(),
                t("Tout ajouter", "Add everything"),
                t("Garder séparé", "Keep separate"),
                "all",
                "keep",
            ),
            Ask::Mass => (
                t("Un autre ordinateur a fermé beaucoup d'onglets d'un coup.", "Another computer closed many tabs at once.").into(),
                t("Fermer aussi ici", "Close here too"),
                t("Garder", "Keep"),
                "close",
                "keep",
            ),
        };
        let button = |id: &'static str, label: &'static str, answer: &'static str, cx: &mut Context<Self>| {
            div()
                .id(SharedString::from(id))
                .px(px(12.))
                .h(px(26.))
                .flex()
                .items_center()
                .rounded(px(13.))
                .cursor_pointer()
                .bg(rgba(0xffffff1f))
                .hover(|style| style.bg(rgba(0xffffff33)))
                .text_size(px(12.))
                .on_click(cx.listener(move |this, _, _, cx| this.docs_answer(answer, cx)))
                .child(label)
        };
        Some(
            div()
                .absolute()
                .bottom(px(72.))
                .left_0()
                .w_full()
                .flex()
                .justify_center()
                .child(
                    div()
                        .px(px(16.))
                        .h(px(44.))
                        .flex()
                        .items_center()
                        .gap(px(12.))
                        .rounded(px(22.))
                        .bg(rgb(th().panel))
                        .border_1()
                        .border_color(rgba(th().stroke))
                        .shadow_lg()
                        .text_size(px(12.))
                        .child(div().max_w(px(360.)).min_w_0().overflow_hidden().child(crate::one_line::one_line(text)))
                        .child(button("ask-yes", yes, yes_answer, cx))
                        .child(button("ask-no", no, no_answer, cx)),
                )
                .into_any_element(),
        )
    }

    /// Un onglet changé ailleurs : autre espace, autre adresse. (L'adresse ne
    /// change que si la page n'est pas chargée : voir `keep_uids`.)
    fn open_update(&mut self, uid: &str, space: String, url: String) {
        let Some(index) = self.tabs.iter().position(|tab| tab.uid == uid && tab.kind == Kind::Normal) else { return };
        let page_changes = !self.tabs[index].loaded && self.tabs[index].url != url && store::is_web_address(&url, false);
        let known_space = self.spaces.iter().any(|known| known.id == space);
        let tab = &mut self.tabs[index];
        if page_changes {
            tab.loading = false;
            tab.url = url.clone();
            tab.home = url;
        }
        if known_space {
            tab.space = space;
        }
        if page_changes {
            self.mark_from_sync(uid);
        }
        self.dirty = true;
    }

    fn open_add(&mut self, entry: Entry, after: Option<String>) {
        // (épinglé là-bas : si les épinglés sont partagés ici aussi, il arrive par eux)
        if self.tabs.iter().any(|tab| tab.uid == entry.uid)
            || (entry.pinned && self.live.live.prefs.kinds.pinned)
            || !store::is_web_address(&entry.url, false)
            || model::sensitive(&entry.url)
            || !self.spaces.iter().any(|space| space.id == entry.space)
        {
            return;
        }
        let id = self.next_id;
        self.next_id += 1;
        let index = after
            .and_then(|uid| self.tabs.iter().position(|tab| tab.uid == uid))
            .map(|position| position + 1)
            .or_else(|| self.tabs.iter().position(|tab| tab.kind == Kind::Normal && tab.space == entry.space))
            .unwrap_or(self.tabs.len());
        let title = if entry.title.is_empty() { store::display_host(&entry.url).to_string() } else { entry.title.clone() };
        self.mark_from_sync(&entry.uid);
        self.tabs.insert(
            index,
            Tab {
                id,
                space: entry.space,
                kind: Kind::Normal,
                title,
                home: entry.url.clone(),
                url: entry.url,
                icon: None,
                icon_file: None,
                loaded: false,
                loading: false,
                can_back: false,
                can_forward: false,
                uid: entry.uid,
                name: String::new(),
                folder: String::new(),
            },
        );
        self.dirty = true;
    }

    /// Retiré ailleurs : on le retire ici, sans le compter comme une
    /// fermeture de l'utilisateur.
    fn open_remove(&mut self, uid: &str) {
        if self.tabs.iter().any(|tab| tab.uid == uid && tab.kind != Kind::Normal) {
            self.docs.closed_pinned.insert(uid.to_string());
        }
        let Some(index) = self.tabs.iter().position(|tab| tab.uid == uid && tab.kind == Kind::Normal) else { return };
        let id = self.tabs[index].id;
        // Jamais celui qu'on regarde : la fusion l'a déjà écarté, par prudence.
        if self.active == Some(id) {
            return;
        }
        if self.tabs[index].loaded {
            self.engine.send(Cmd::Close { id });
        }
        self.ready.remove(&id);
        self.muted.remove(&id);
        if self.media.as_ref().is_some_and(|media| media.tab == id) {
            self.media = None;
        }
        self.last_active.retain(|_, tab| *tab != id);
        self.live.forget(id);
        let tab = self.tabs.remove(index);
        self.motion.remember(tab.id, &tab.title, tab.icon.clone());
        if let Some(state) = self.docs.state.as_mut() {
            state.from_sync.retain(|known| known != uid);
        }
        self.dirty = true;
    }

    /// Le moteur vient de créer la page d'un onglet : si elle vient du
    /// compte, ses redirections des dix secondes suivantes ne sont pas des
    /// changements faits ici.
    pub(super) fn docs_page_created(&mut self, id: TabId, url: &str) {
        let from_sync = self.tab(id).is_some_and(|tab| self.is_from_sync(&tab.uid));
        if from_sync {
            self.docs.sync_loads.insert(id, Instant::now());
            self.resume_if_remote(id, url);
        }
    }

    /// L'utilisateur a pris la main sur la page (un clic, une saisie, une
    /// adresse demandée) : ce qui suit est sa navigation, pas une redirection
    /// de la page venue du compte.
    pub(super) fn docs_steered(&mut self, id: TabId) {
        self.docs.sync_loads.remove(&id);
        self.docs.steered.retain(|_, at| at.elapsed() <= STEERED);
        self.docs.steered.insert(id, Instant::now());
    }

    /// L'adresse d'un onglet a changé : pendant le délai de grâce, c'est le
    /// nouvel affichage convenu. De même une page derrière qui change d'adresse
    /// toute seule (renvoi vers une connexion) alors que le compte en a déjà
    /// une plus récente : ce n'est pas un choix fait ici.
    pub(super) fn docs_url_changed(&mut self, id: TabId, old: &str) {
        let mut arriving = false;
        if let Some(started) = self.docs.sync_loads.get(&id) {
            arriving = started.elapsed() <= GRACE;
            if !arriving {
                self.docs.sync_loads.remove(&id);
            }
        }
        let watched = self.active == Some(id) || self.split_companion() == Some(id);
        let steered = self.docs.steered.get(&id).map(Instant::elapsed);
        let Some((kind, uid, space, url)) = self.tab(id).map(|tab| (tab.kind, tab.uid.clone(), tab.space.clone(), tab.url.clone())) else { return };
        if !arriving && !drifts(kind, watched, steered) {
            return;
        }
        let Some(state) = self.docs.state.as_mut() else { return };
        if arriving {
            if let Some(shown) = state.shown.get_mut(&uid) {
                *shown = (space, url);
            }
        } else {
            if !state.drifted(&uid, old, url) {
                return;
            }
        }
        // (tout de suite : fermé avant le prochain tour, Vela prendrait au
        // lancement cette adresse pour un choix d'ici)
        state.save();
    }

    // ---------- favoris et extensions ----------

    fn list_process(&mut self, index: usize, remote: Remote, cx: &mut Context<Self>) {
        let key: fn(&Value) -> String = if index == 1 { key_url } else { key_id };
        // Les entrées sans clé valable sont sautées, le reste est limité.
        let (limit, valid): (usize, fn(&str) -> bool) = if index == 1 {
            (MAX_BOOKMARKS, |url| url.len() < 2000 && store::is_web_address(url, false))
        } else {
            (MAX_EXTENSIONS, extensions::is_store_id)
        };
        let (items, ok) = match &remote.data {
            None => (Vec::new(), true),
            Some(Value::Array(items)) => (items.iter().filter(|item| valid(&key(item))).take(limit).cloned().collect(), true),
            Some(_) => (Vec::new(), false),
        };
        if !ok {
            mark(&format!("documents : {} illisible, rien ne change", KINDS[index]));
            return;
        }
        let local = if index == 1 { self.bookmark_items() } else { self.extension_items() };
        let skipped = remote.data.as_ref().and_then(Value::as_array).is_some_and(|all| all.len() != items.len());
        let Some(state) = self.docs.state.as_mut() else { return };
        let doc = if index == 1 { &mut state.bookmarks } else { &mut state.extensions };
        let base = if remote.data.is_none() { None } else { doc.base.clone() };
        let closed: HashSet<String> = doc.closed.iter().cloned().collect();
        // (un document tronqué ou en partie illisible ne retire rien)
        let mut outcome = lists::merge(base.as_deref(), &local, &closed, &items, true, key);
        // Un document en partie illisible, ou plein (ce qui n'y tient plus y
        // manque sans avoir été retiré), ne retire rien ici.
        let full = if index == 1 {
            items.len() >= MAX_BOOKMARKS || items.iter().map(|item| item.to_string().len()).sum::<usize>() >= BOOKMARKS_BYTES / 10 * 9
        } else {
            items.len() >= MAX_EXTENSIONS
        };
        let mut merged: Vec<Value> = outcome.merged.iter().chain(&outcome.add_local).cloned().collect();
        if skipped || full {
            let spared: HashSet<String> = std::mem::take(&mut outcome.remove_local).into_iter().collect();
            merged.extend(local.iter().filter(|item| spared.contains(&key(item))).cloned());
        }
        let remote_keys: HashSet<String> = items.iter().map(key).collect();
        // Le nom d'un favori : ce qui a changé d'un seul côté gagne.
        let titles = if index == 1 { lists::reconcile_titles(base.as_deref(), &local, &items) } else { lists::Titles::default() };
        for (url, title) in &titles.adopt {
            for item in merged.iter_mut().filter(|item| key_url(item) == *url) {
                item["title"] = Value::String(title.chars().take(200).collect());
            }
        }
        if index == 1 {
            // Les favoris envoyés tiennent dans la limite du service : le
            // reste demeure ici et n'est pas compté comme retiré.
            merged = lists::fit(merged, BOOKMARKS_BYTES);
            outcome.publish = merged.iter().map(key).collect::<HashSet<_>>() != remote_keys || !titles.push.is_empty();
        } else {
            merged.truncate(MAX_EXTENSIONS);
            outcome.publish = merged.iter().map(key).collect::<HashSet<_>>() != remote_keys;
        }
        let sent_closed = doc.closed.clone();
        if !outcome.publish {
            doc.closed.retain(|known| remote_keys.contains(known));
            doc.base = Some(merged.clone());
            doc.at = remote.at.clone();
            state.save();
        }
        // Ce qui vient du compte : à ajouter ici ; ce qui y a été retiré : à retirer.
        let (add, remove) = (outcome.add_local, outcome.remove_local);
        if !add.is_empty() || !remove.is_empty() {
            mark(&format!("documents : {} appliqué ({} ajouté(s), {} retiré(s))", KINDS[index], add.len(), remove.len()));
        }
        if index == 1 {
            for item in &add {
                let url = key_url(item);
                if store::is_web_address(&url, false) {
                    self.history.set_bookmark(&url, item["title"].as_str().unwrap_or_default(), true);
                }
            }
            for url in &remove {
                self.history.set_bookmark(url, "", false);
            }
            for (url, title) in &titles.adopt {
                self.history.rename_bookmark(url, title);
            }
            if !add.is_empty() || !remove.is_empty() || !titles.adopt.is_empty() {
                self.favorites_reconcile(cx);
            }
        } else {
            let mut unwanted: HashSet<String> = HashSet::new();
            if let Some(state) = self.docs.state.as_mut() {
                // (retirée du compte : si elle y revient un jour, la question aussi)
                state.declined.retain(|id| remote_keys.contains(id));
                state.save();
                unwanted.extend(state.extensions.closed.iter().chain(&state.declined).cloned());
            }
            // Retirée du compte, ou installée à la main entre-temps : plus de question.
            let missing: HashSet<String> = add.iter().map(key_id).collect();
            self.docs.to_ask.retain(|(id, _)| missing.contains(id));
            if matches!(&self.docs.ask, Some(Ask::Extension(id, _)) if !missing.contains(id)) {
                self.docs.ask = None;
            }
            for item in &add {
                let id = key_id(item);
                // (jamais une extension que l'utilisateur a retirée ou refusée
                // ici ; dix au plus par lancement)
                if extensions::is_store_id(&id)
                    && !unwanted.contains(&id)
                    && !self.docs.tried.contains(&id)
                    && !self.docs.to_install.contains(&id)
                    && !self.docs.to_ask.iter().any(|(known, _)| *known == id)
                    && !matches!(&self.docs.ask, Some(Ask::Extension(known, _)) if *known == id)
                    && self.docs.installed + self.docs.to_install.len() + self.docs.to_ask.len() < MAX_INSTALLS
                {
                    let name: String = item["name"].as_str().unwrap_or_default().chars().filter(|letter| !letter.is_control()).take(60).collect();
                    let name = if name.trim().is_empty() { id.clone() } else { name };
                    self.docs.to_ask.push((id, name));
                }
            }
            for id in &remove {
                if extensions::is_store_id(id) {
                    self.drop_extension(id);
                }
            }
        }
        if outcome.publish {
            let flow = &mut self.docs.flows[index];
            flow.pending = Some(Pending { base: Value::Array(merged.clone()), sent: Value::Array(merged.clone()), closed: sent_closed, places: Vec::new() });
            flow.inflight = true;
            mark(&format!("documents : {} envoyé ({} éléments)", KINDS[index], merged.len()));
            self.live.live.put_doc(KINDS[index], Value::Array(merged), remote.at);
        }
        cx.notify();
    }

    /// Une extension s'exécute dans les pages : celles du compte ne
    /// s'installent qu'après un oui, demandé pour chacune, une seule fois.
    fn extension_ask(&mut self, cx: &mut Context<Self>) {
        if !self.docs_on(2) {
            self.docs.to_ask.clear();
            if matches!(self.docs.ask, Some(Ask::Extension(..))) {
                self.docs.ask = None;
                cx.notify();
            }
        } else if self.docs.ask.is_none() && !self.docs.to_ask.is_empty() {
            let (id, name) = self.docs.to_ask.remove(0);
            self.docs.ask = Some(Ask::Extension(id, name));
            cx.notify();
        }
    }

    /// Installe, une à la fois et hors du fil de l'interface, les extensions
    /// du compte acceptées ici (une seule tentative par lancement).
    fn install_next(&mut self, cx: &mut Context<Self>) {
        if self.docs.installing || self.docs.to_install.is_empty() {
            return;
        }
        let id = self.docs.to_install.remove(0);
        self.docs.tried.insert(id.clone());
        self.docs.installed += 1;
        self.docs.installing = true;
        let installing = cx.background_spawn(async move { extensions::install(&id) });
        cx.spawn(async move |this, cx| {
            let result = installing.await;
            let _ = this.update(cx, |this, cx| {
                this.docs.installing = false;
                match result {
                    Ok(extension) => {
                        mark("extension reçue du compte");
                        this.say(format!("{} {}", t("Extension ajoutée depuis votre compte :", "Extension added from your account:"), extension.name));
                        this.engine.send(Cmd::SyncExtensions);
                        this.extensions_panel.installed = Some(extensions::list());
                    }
                    Err(error) => {
                        mark(&format!("extension du compte : échec ({error})"));
                        this.say(error);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// L'utilisateur met ou retire un favori : le retrait est noté, pour que
    /// la prochaine synchronisation ne le remette pas (et que le compte le
    /// sache) ; un ajout défait ce retrait. Jamais en navigation privée.
    pub(super) fn bookmark_set(&mut self, url: &str, title: &str, on: bool) {
        if self.private {
            return;
        }
        self.history.set_bookmark(url, title, on);
        // Un favori est un geste voulu : écrit tout de suite, sans attendre la minute.
        self.history.save_if_dirty();
        if let Some(state) = self.docs.state.as_mut() {
            let known = state.bookmarks.closed.iter().any(|closed| closed == url);
            if on && known {
                state.bookmarks.closed.retain(|closed| closed != url);
                state.save();
            } else if !on && !known {
                state.bookmarks.closed.push(url.to_string());
                state.save();
            }
        }
    }

    /// L'utilisateur retire une extension : le compte le saura.
    pub(super) fn docs_extension_removed(&mut self, folder: &str) {
        if !extensions::is_store_id(folder) {
            return;
        }
        if let Some(state) = self.docs.state.as_mut()
            && !state.extensions.closed.iter().any(|known| known == folder)
        {
            state.extensions.closed.push(folder.to_string());
            state.save();
        }
    }

    /// Actions d'essai (`docs:...`) : dire ce qu'on a ici, ou provoquer un
    /// changement que l'interface ferait autrement.
    #[cfg_attr(not(feature = "dev-tools"), allow(dead_code))]
    pub(super) fn docs_dev_action(&mut self, argument: &str, window: &mut gpui::Window, cx: &mut Context<Self>) {
        let (name, value) = argument.split_once('=').unwrap_or((argument, ""));
        match name {
            // Ce qu'il y a ici, en une ligne par genre.
            "dump" => {
                let tabs: Vec<String> = self
                    .tabs
                    .iter()
                    .map(|tab| format!("{}:{}:{}:{}:{}", tab.uid, tab.space, if tab.kind == Kind::Normal { "n" } else { "p" }, if tab.loaded { "L" } else { "u" }, tab.url))
                    .collect();
                mark(&format!("docs-dump tabs {}", tabs.join(" ")));
                let labels: HashMap<&str, [String; 3]> = self
                    .tabs
                    .iter()
                    .filter(|tab| !tab.is_mark())
                    .map(|tab| {
                        let folder = self.folders.iter().find(|folder| folder.id == tab.folder);
                        (tab.url.as_str(), [tab.name.clone(), folder.map_or(String::new(), |folder| folder.name.clone()), folder.map_or(String::new(), |folder| folder.color.clone())])
                    })
                    .collect();
                mark(&format!("docs-dump labels {}", serde_json::json!(labels)));
                let bookmarks: Vec<String> = self.bookmark_items().iter().map(key_url).collect();
                mark(&format!("docs-dump bookmarks {}", bookmarks.join(" ")));
                mark(&format!("docs-dump folders {}", self.favorites_document()));
                let extensions: Vec<String> = self.extension_items().iter().map(key_id).collect();
                mark(&format!("docs-dump extensions {}", extensions.join(" ")));
                mark(&format!("docs-dump history {}", self.history.recent(5000).iter().map(|(url, _, visits, _)| format!("{url}~{visits}")).collect::<Vec<_>>().join(" ")));
                let ask = match self.docs.ask {
                    Some(Ask::Mass) => "mass",
                    Some(Ask::Join) => "join",
                    Some(Ask::Extension(..)) => "extension",
                    None => "none",
                };
                mark(&format!("docs-dump ask {ask}"));
                mark(&format!(
                    "docs-dump settings {} {} {}",
                    self.settings.language.clone().unwrap_or_default(),
                    self.settings.strict_tracking,
                    self.settings.sleep_tabs
                ));
            }
            "bookmark" | "unbookmark" => {
                self.bookmark_set(value, "", name == "bookmark");
                self.favorites_reconcile(cx);
            }
            // L'onglet visible part dans l'espace de rang N.
            "move" => {
                let space = value.parse::<usize>().ok().and_then(|rank| self.spaces.get(rank)).map(|space| space.id.clone());
                if let (Some(space), Some(id)) = (space, self.active) {
                    self.move_to_space(id, space, window, cx);
                }
            }
            // Se place sur l'onglet d'identité `value` (son espace, puis lui).
            "select-uid" => {
                let found = self.tabs.iter().find(|tab| tab.uid == value).map(|tab| (tab.id, tab.space.clone()));
                if let Some((id, space)) = found {
                    if let Some(rank) = self.spaces.iter().position(|item| item.id == space) {
                        self.current_space = rank;
                    }
                    self.select(id, window, cx);
                }
            }
            "language" => {
                self.settings.language = Some(value.to_string()).filter(|value| !value.is_empty());
                self.settings.save();
            }
            "strict" => {
                self.settings.strict_tracking = value == "true";
                self.settings.save();
            }
            "sleep" => {
                self.settings.sleep_tabs = value == "true";
                self.settings.save();
            }
            "visit" => self.history.record(value, "Visited", true),
            // La réponse à la question posée (`close`, `keep`, `all`).
            "answer" => self.docs_answer(value, cx),
            "clear-history" => self.clear_history(),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_untouched_ordinary_page_behind_drifts() {
        assert!(drifts(Kind::Normal, false, None));
        assert!(drifts(Kind::Normal, false, Some(STEERED + Duration::from_secs(1))));
        // Un lien cliqué juste avant de changer d'onglet : un choix d'ici.
        assert!(!drifts(Kind::Normal, false, Some(Duration::from_secs(5))));
        assert!(!drifts(Kind::Normal, true, None));
        assert!(!drifts(Kind::Pinned, false, None));
        assert!(!drifts(Kind::Essential, false, None));
    }
}
