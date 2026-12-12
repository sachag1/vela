//! Les onglets ouverts, les favoris et les extensions partagés avec le compte.
//! Le fil de synchronisation ne fait que transporter (lire, envoyer sous
//! condition) : c'est ici, dans la fenêtre, qu'on décide, avec `sync/open.rs`
//! et `sync/lists.rs`. Règle d'or : rien ne disparaît d'un autre appareil
//! tant que l'utilisateur ne l'a pas fermé ici.

use std::{
    collections::{HashMap, HashSet},
    time::{Duration, Instant},
};

use gpui::{AppContext as _, Context};
use serde_json::Value;
use vela_shell::trace::mark;

use super::{history_view::HistState, Browser, Tab};
use crate::{
    engine::{Cmd, TabId},
    extensions,
    store::{self, Kind},
    sync::{
        self, lists,
        model::{self, Kinds},
        open::{self, Entry, Op},
        state::{self, SyncState},
        Put,
    },
};

/// Les trois documents, dans l'ordre des indices utilisés partout ici.
const KINDS: [&str; 3] = ["open", "bookmarks", "extensions"];
/// Un changement local attend ce calme avant de partir, et jamais plus que
/// `LONGEST` après le premier.
const QUIET: Duration = Duration::from_secs(1);
const LONGEST: Duration = Duration::from_secs(5);
const RETRY: Duration = Duration::from_secs(5);
/// Après le chargement d'une page venue du compte, ses redirections ne sont
/// pas des changements faits ici.
const GRACE: Duration = Duration::from_secs(10);
const MAX_TRIES: u8 = 4;
const MAX_TABS: usize = 500;
const MAX_LIST: usize = 2000;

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
}

impl Flow {
    fn off(&mut self) {
        *self = Flow::default();
    }
}

#[derive(Default)]
pub(super) struct DocsState {
    pub(super) state: Option<SyncState>,
    flows: [Flow; 3],
    /// Les identités des onglets ordinaires au dernier tour : ce qui a disparu
    /// depuis est fermé.
    prev: HashSet<String>,
    /// Les onglets reçus du compte (créés ici sans page).
    from_sync: HashSet<String>,
    sync_loads: HashMap<TabId, Instant>,
    protected: HashSet<String>,
    /// Extensions à installer, celles déjà essayées depuis le lancement.
    to_install: Vec<String>,
    tried: HashSet<String>,
    installing: bool,
    pub(super) history: HistState,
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
        1 => kinds.bookmarks,
        _ => kinds.extensions,
    }
}

impl Browser {
    /// Ce genre est-il partagé en ce moment ?
    fn docs_on(&self, index: usize) -> bool {
        let prefs = &self.live.live.prefs;
        !self.private && self.account.account.is_some() && prefs.enabled && wanted(&prefs.kinds, index)
    }

    /// L'état gardé pour le compte connecté ; faux s'il n'y en a pas.
    fn docs_ensure(&mut self) -> bool {
        let Some(user) = self.account.account.as_ref().map(|account| account.user.clone()) else { return false };
        if self.docs.state.as_ref().is_none_or(|state| state.user != user) {
            let history = std::mem::take(&mut self.docs.history);
            self.docs = DocsState { state: Some(SyncState::load(&user)), history, ..DocsState::default() };
        }
        true
    }

    /// Oublier ce qui lie cet ordinateur au compte (déconnexion, compte
    /// changé) : les onglets d'ici restent.
    pub(super) fn docs_forget(&mut self) {
        self.docs = DocsState::default();
        SyncState::forget();
    }

    /// Les onglets d'ici admis dans le document, dans l'ordre de la barre.
    fn open_local(&self) -> Vec<Entry> {
        self.tabs
            .iter()
            .filter(|tab| tab.kind == Kind::Normal && !tab.uid.is_empty() && model::shareable(&tab.url) && tab.url.len() < 2000)
            .take(MAX_TABS)
            .map(|tab| Entry { uid: tab.uid.clone(), space: tab.space.clone(), url: tab.url.clone(), title: tab.title.chars().take(200).collect() })
            .collect()
    }

    /// Les onglets que la synchronisation ne ferme ni ne fait naviguer : celui
    /// qu'on regarde, et celui qui joue un média.
    fn protected_uids(&self) -> HashSet<String> {
        let playing = self.media.as_ref().filter(|media| media.playing).map(|media| media.tab);
        self.tabs
            .iter()
            .filter(|tab| !tab.uid.is_empty() && (Some(tab.id) == self.active || Some(tab.id) == playing))
            .map(|tab| tab.uid.clone())
            .collect()
    }

    fn bookmark_items(&self) -> Vec<Value> {
        self.history
            .bookmarks()
            .into_iter()
            .filter(|(url, _)| model::shareable(url) && url.len() < 2000)
            .take(MAX_LIST)
            .map(|(url, title)| serde_json::json!({ "url": url, "title": title.chars().take(200).collect::<String>() }))
            .collect()
    }

    fn extension_items(&self) -> Vec<Value> {
        extensions::list()
            .into_iter()
            .filter(|extension| extensions::is_store_id(&extension.folder))
            .map(|extension| serde_json::json!({ "id": extension.folder, "name": extension.name.chars().take(100).collect::<String>() }))
            .collect()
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
        for index in 0..3 {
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
        if self.ticks.is_multiple_of(30) {
            if self.docs.flows[0].active {
                self.open_watch(now);
            }
            if self.ticks.is_multiple_of(120) {
                self.lists_watch(now);
            }
        }
        // Ce qui est montré ou joué a changé : ce qui attendait peut passer.
        if self.docs.flows[0].active && self.docs.flows[0].remote.is_some() && !self.docs.flows[0].inflight {
            let protected = self.protected_uids();
            if protected != self.docs.protected {
                self.docs.protected = protected;
                self.docs.flows[0].holding = true;
            }
        }
        let gate = !self.sync_busy();
        for index in 0..3 {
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
        let existing: HashSet<String> = self.tabs.iter().filter(|tab| tab.kind == Kind::Normal && !tab.uid.is_empty()).map(|tab| tab.uid.clone()).collect();
        let mut signature: Vec<String> = self.open_local().iter().map(|entry| format!("{}|{}|{}", entry.uid, entry.space, entry.url)).collect();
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
            let signature: Vec<String> = self.bookmark_items().iter().map(key_url).collect();
            Self::touch(&mut self.docs.flows[1], signature, now);
        }
        if self.docs.flows[2].active {
            let mut signature: Vec<String> = self.extension_items().iter().map(key_id).collect();
            if let Some(state) = &self.docs.state {
                signature.extend(state.extensions.closed.iter().map(|id| format!("x|{id}")));
            }
            Self::touch(&mut self.docs.flows[2], signature, now);
        }
    }

    /// Un changement d'ici : une lecture suivra (puis l'envoi) après un
    /// instant de calme, ou au plus tard après cinq secondes.
    fn touch(flow: &mut Flow, signature: Vec<String>, now: Instant) {
        if signature != flow.signature {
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
                    flow.want = true;
                    flow.retry_at = Some(Instant::now() + RETRY);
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
                        flow.want = true;
                        flow.retry_at = Some(Instant::now() + RETRY);
                    }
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
            }
            1 => {
                state.bookmarks.base = serde_json::from_value(pending.base).ok();
                state.bookmarks.closed.retain(|key| !pending.closed.contains(key));
                state.bookmarks.at = at;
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
            self.open_process(remote, cx);
        } else {
            self.list_process(index, remote, cx);
        }
    }

    // ---------- les onglets ouverts ----------

    fn open_process(&mut self, remote: Remote, cx: &mut Context<Self>) {
        // Un document absent n'est pas une liste vide qu'on aurait vidée : rien
        // de convenu. Un document illisible ne change rien nulle part.
        let (entries, ok) = match &remote.data {
            None => (Vec::new(), true),
            Some(Value::Array(items)) => {
                let parsed: Vec<Entry> = items.iter().filter_map(|item| serde_json::from_value(item.clone()).ok()).collect();
                let all = parsed.len() == items.len();
                (parsed, all)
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
        let Some(state) = self.docs.state.as_mut() else { return };
        let closed: HashSet<String> = state.open.closed.iter().cloned().collect();
        let base = if remote.data.is_none() { None } else { state.open.base.clone() };
        let mut mint = state::new_uid;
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
            },
            &mut mint,
        );
        state.shown = outcome.shown.clone();
        let remote_uids: HashSet<&str> = entries.iter().map(|entry| entry.uid.as_str()).collect();
        let sent_closed = state.open.closed.clone();
        let pending = Pending { base: serde_json::to_value(&outcome.base).unwrap_or(Value::Null), sent: serde_json::to_value(&outcome.merged).unwrap_or(Value::Null), closed: sent_closed };
        if !outcome.publish {
            // Rien à envoyer : la base est ce qu'on vient de convenir.
            state.open.closed.retain(|uid| remote_uids.contains(uid.as_str()));
            state.open.base = Some(outcome.base.clone());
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
        self.open_apply(outcome.ops, cx);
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
    fn open_apply(&mut self, ops: Vec<Op>, cx: &mut Context<Self>) {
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
        self.docs.prev = self.tabs.iter().filter(|tab| tab.kind == Kind::Normal && !tab.uid.is_empty()).map(|tab| tab.uid.clone()).collect();
        cx.notify();
    }

    /// Un onglet changé ailleurs : autre espace, autre adresse. Sa page, si
    /// elle était chargée, est lâchée : elle reviendra à l'ouverture.
    fn open_update(&mut self, uid: &str, space: String, url: String) {
        let Some(index) = self.tabs.iter().position(|tab| tab.uid == uid && tab.kind == Kind::Normal) else { return };
        let id = self.tabs[index].id;
        let page_changes = self.tabs[index].url != url && store::is_web_address(&url, false);
        if page_changes && self.tabs[index].loaded {
            self.engine.send(Cmd::Close { id });
            self.ready.remove(&id);
            self.muted.remove(&id);
        }
        let known_space = self.spaces.iter().any(|known| known.id == space);
        let tab = &mut self.tabs[index];
        if page_changes {
            tab.loaded = false;
            tab.loading = false;
            tab.url = url.clone();
            tab.home = url;
            self.docs.from_sync.insert(uid.to_string());
        }
        if known_space {
            tab.space = space;
        }
        self.dirty = true;
    }

    fn open_add(&mut self, entry: Entry, after: Option<String>) {
        if self.tabs.iter().any(|tab| tab.uid == entry.uid)
            || !store::is_web_address(&entry.url, false)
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
        self.docs.from_sync.insert(entry.uid.clone());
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
            },
        );
        self.dirty = true;
    }

    /// Retiré ailleurs : on le retire ici, sans le compter comme une
    /// fermeture de l'utilisateur.
    fn open_remove(&mut self, uid: &str) {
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
        self.docs.from_sync.remove(uid);
        self.dirty = true;
    }

    /// Le moteur vient de créer la page d'un onglet : si elle vient du
    /// compte, ses redirections des dix secondes suivantes ne sont pas des
    /// changements faits ici.
    pub(super) fn docs_page_created(&mut self, id: TabId, url: &str) {
        let from_sync = self.tab(id).is_some_and(|tab| self.docs.from_sync.contains(&tab.uid));
        if from_sync {
            self.docs.sync_loads.insert(id, Instant::now());
            self.resume_if_remote(id, url);
        }
    }

    /// L'adresse d'un onglet a changé : pendant le délai de grâce, c'est le
    /// nouvel affichage convenu.
    pub(super) fn docs_url_changed(&mut self, id: TabId) {
        let Some(started) = self.docs.sync_loads.get(&id).copied() else { return };
        if started.elapsed() > GRACE {
            self.docs.sync_loads.remove(&id);
            return;
        }
        let Some((uid, space, url)) = self.tab(id).map(|tab| (tab.uid.clone(), tab.space.clone(), tab.url.clone())) else { return };
        if let Some(shown) = self.docs.state.as_mut().and_then(|state| state.shown.get_mut(&uid)) {
            *shown = (space, url);
        }
    }

    // ---------- favoris et extensions ----------

    fn list_process(&mut self, index: usize, remote: Remote, cx: &mut Context<Self>) {
        let key: fn(&Value) -> String = if index == 1 { key_url } else { key_id };
        let (items, ok) = match &remote.data {
            None => (Vec::new(), true),
            Some(Value::Array(items)) if items.iter().all(|item| !key(item).is_empty()) => (items.clone(), true),
            Some(_) => (Vec::new(), false),
        };
        if !ok {
            mark(&format!("documents : {} illisible, rien ne change", KINDS[index]));
            return;
        }
        let local = if index == 1 { self.bookmark_items() } else { self.extension_items() };
        let Some(state) = self.docs.state.as_mut() else { return };
        let doc = if index == 1 { &mut state.bookmarks } else { &mut state.extensions };
        let base = if remote.data.is_none() { None } else { doc.base.clone() };
        let closed: HashSet<String> = doc.closed.iter().cloned().collect();
        let outcome = lists::merge(base.as_deref(), &local, &closed, &items, true, key);
        let remote_keys: HashSet<String> = items.iter().map(key).collect();
        let merged: Vec<Value> = outcome.merged.iter().chain(&outcome.add_local).cloned().collect();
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
        } else {
            for item in &add {
                let id = key_id(item);
                if extensions::is_store_id(&id) && !self.docs.tried.contains(&id) && !self.docs.to_install.contains(&id) {
                    self.docs.to_install.push(id);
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
            flow.pending = Some(Pending { base: Value::Array(merged.clone()), sent: Value::Array(merged.clone()), closed: sent_closed });
            flow.inflight = true;
            mark(&format!("documents : {} envoyé ({} éléments)", KINDS[index], merged.len()));
            self.live.live.put_doc(KINDS[index], Value::Array(merged), remote.at);
        }
        cx.notify();
    }

    /// Installe, une à la fois et hors du fil de l'interface, les extensions
    /// venues du compte (une seule tentative par lancement).
    fn install_next(&mut self, cx: &mut Context<Self>) {
        if self.docs.installing || self.docs.to_install.is_empty() {
            return;
        }
        let id = self.docs.to_install.remove(0);
        self.docs.tried.insert(id.clone());
        self.docs.installing = true;
        let installing = cx.background_spawn(async move { extensions::install(&id) });
        cx.spawn(async move |this, cx| {
            let result = installing.await;
            let _ = this.update(cx, |this, cx| {
                this.docs.installing = false;
                match result {
                    Ok(extension) => {
                        mark(&format!("extension reçue du compte : {}", extension.folder));
                        this.engine.send(Cmd::SyncExtensions);
                        this.extensions_panel.installed = Some(extensions::list());
                    }
                    Err(error) => mark(&format!("extension du compte : échec ({error})")),
                }
                cx.notify();
            });
        })
        .detach();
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
                let bookmarks: Vec<String> = self.bookmark_items().iter().map(key_url).collect();
                mark(&format!("docs-dump bookmarks {}", bookmarks.join(" ")));
                let extensions: Vec<String> = self.extension_items().iter().map(key_id).collect();
                mark(&format!("docs-dump extensions {}", extensions.join(" ")));
                mark(&format!("docs-dump history {}", self.history.recent(5000).iter().map(|(url, _, visits, _)| format!("{url}~{visits}")).collect::<Vec<_>>().join(" ")));
                mark(&format!(
                    "docs-dump settings {} {} {}",
                    self.settings.language.clone().unwrap_or_default(),
                    self.settings.strict_tracking,
                    self.settings.sleep_tabs
                ));
            }
            "bookmark" => self.history.set_bookmark(value, "", true),
            "unbookmark" => self.history.set_bookmark(value, "", false),
            // L'onglet visible part dans l'espace de rang N.
            "move" => {
                let space = value.parse::<usize>().ok().and_then(|rank| self.spaces.get(rank)).map(|space| space.id.clone());
                if let (Some(space), Some(id)) = (space, self.active) {
                    self.move_to_space(id, space, window, cx);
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
            "clear-history" => self.clear_history(),
            _ => {}
        }
    }
}
