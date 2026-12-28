//! Le rangement des onglets par sujet : le bouton « Ranger », la proposition,
//! le mode automatique, l'annulation et l'animation.
//!
//! Le choix des groupes et de leurs noms est dans `brain/tidy.rs` (hors du fil
//! de l'interface, sur ce PC, rien n'est envoyé). Ici : ce qu'on lui donne, ce
//! qu'on fait de sa réponse, et ce qu'on montre.
//!
//! Les groupes sont des dossiers d'onglets ordinaires (`folders.rs`). Ceux que
//! le rangement a créés sont notés à part, dans `tidy.json` : leur nom d'origine
//! et leurs membres. Un dossier renommé à la main n'est plus au rangement ; un
//! onglet sorti à la main d'un dossier n'y est jamais remis ; les dossiers faits
//! à la main, les épinglés, les Essentiels et les favoris ne sont jamais lus.
//! Aucun onglet n'est fermé. En fenêtre privée, rien n'est écrit.

use std::{
    collections::{HashMap, HashSet},
    time::{Duration, Instant},
};

use gpui::{div, prelude::*, px, rgb, rgba, AnyElement, Context, SharedString};
use serde::{Deserialize, Serialize};

use super::{bezier, folders, motion, Browser, Kind, TabId, Tip, ICONS, ROW_HEIGHT};
use crate::one_line::one_line;
use crate::{
    brain::{self, tidy::Group, tidy::Page, tidy::Standing},
    dev::t,
    engine::Cmd,
    settings::th,
    store::{self, SavedFolder},
};

/// L'écart entre deux lignes et la hauteur d'un en-tête de dossier (voir `folders.rs`).
const GAP: f32 = 2.0;
const HEAD: f32 = 28.0;
/// L'envol : la durée d'une ligne, l'écart entre deux départs, le retard le plus long.
const FLY: f32 = 0.62;
const STEP: f32 = 0.028;
const LATEST: f32 = 0.42;
/// Combien de temps on attend les pages, puis combien de temps reste la ligne « Annuler ».
const SIGNALS: Duration = Duration::from_millis(450);
const NOTICE: Duration = Duration::from_secs(12);
/// Le mode automatique attend que les pages aient leur titre.
const SETTLE: Duration = Duration::from_millis(3500);

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Mark {
    folder: String,
    /// Le sujet ou la catégorie (voir `brain::tidy::Group::key`).
    key: String,
    /// Le nom donné par le rangement : s'il a changé, le dossier n'est plus à lui.
    name: String,
    members: Vec<TabId>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Marks {
    folders: Vec<Mark>,
    /// Les onglets sortis à la main d'un dossier automatique : on n'y touche plus.
    out: Vec<TabId>,
}

impl Marks {
    fn load() -> Self {
        std::fs::read(store::data_dir().join("tidy.json")).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default()
    }

    fn save(&self) {
        let dir = store::data_dir();
        let _ = std::fs::create_dir_all(&dir);
        if let Ok(json) = serde_json::to_vec(self) {
            let _ = std::fs::write(dir.join("tidy.json"), json);
        }
    }

    /// Accorde les notes à ce qui a été fait à la main depuis. `tabs` : chaque
    /// onglet et son dossier ; `names` : le nom actuel de chaque dossier.
    fn reconcile(&mut self, tabs: &[(TabId, &str)], names: &HashMap<&str, &str>) {
        self.folders.retain(|mark| names.get(mark.folder.as_str()) == Some(&mark.name.as_str()));
        let home: HashMap<TabId, &str> = tabs.iter().copied().collect();
        for mark in &mut self.folders {
            for id in &mark.members {
                if home.get(id).is_some_and(|folder| folder.is_empty()) && !self.out.contains(id) {
                    self.out.push(*id);
                }
            }
            mark.members = tabs.iter().filter(|(_, folder)| *folder == mark.folder).map(|(id, _)| *id).collect();
        }
        // (remis dans un dossier, ou fermé : on l'oublie)
        self.out.retain(|id| home.get(id).is_some_and(|folder| folder.is_empty()));
    }
}

/// Qui demande le rangement : le bouton, ou Vela de lui-même (proposer, automatique).
#[derive(Clone, Copy, PartialEq)]
enum Intent {
    Manual,
    Quiet,
}

struct Signal {
    url: String,
    about: String,
    excerpt: String,
}

/// De quoi tout remettre comme avant.
struct Undo {
    order: Vec<TabId>,
    homes: HashMap<TabId, String>,
    folders: Vec<SavedFolder>,
    marks: Marks,
    made: Vec<String>,
    moved: Vec<TabId>,
}

/// Les lignes en vol : d'où chacune part (plus haut ou plus bas) et quand.
struct Flight {
    start: Instant,
    rows: HashMap<TabId, (f32, f32)>,
    heads: HashMap<String, f32>,
    length: f32,
}

#[derive(Default)]
pub(super) struct Tidy {
    marks: Option<Marks>,
    busy: bool,
    /// On a demandé à ranger sans le modèle : la carte du bas le propose, puis range.
    ask: bool,
    wanted: bool,
    wait: Option<(Instant, HashSet<TabId>, Intent)>,
    signals: HashMap<TabId, Signal>,
    due: Option<Instant>,
    /// Ce qu'on a refusé ou annulé : Vela ne le repropose pas de lui-même.
    declined: HashSet<TabId>,
    offer: Option<Vec<Group>>,
    undo: Option<Undo>,
    notice: Option<(SharedString, Instant)>,
    flight: Option<Flight>,
    /// L'état du modèle à la dernière image, pour redessiner quand il change.
    shown: String,
}

impl Tidy {
    /// Une animation est en cours : il faut une image de plus.
    pub(super) fn flying(&self) -> bool {
        self.flight.is_some()
    }
}

fn french() -> bool {
    t("fr", "en") == "fr"
}

/// Où en est une ligne partie de `delta` plus haut ou plus bas : ce qu'il lui reste
/// à parcourir, et son opacité. Elle ne se montre qu'en arrivant : deux lignes qui
/// se croisent ne se brouillent pas, et la liste semble se poser.
fn flown(delta: f32, progress: f32) -> (f32, f32) {
    let left = delta * (1.0 - bezier(motion::OUT_EXPO, progress.clamp(0.0, 1.0)));
    (left, 1.0 - (left.abs() / 24.0).min(1.0))
}

/// « 12 onglets rangés en 3 groupes », ou le nom du groupe s'il n'y en a qu'un.
fn summary(moved: usize, names: &[String], french: bool) -> String {
    let tabs = match (french, moved) {
        (true, 1) => "1 onglet rangé".to_string(),
        (true, _) => format!("{moved} onglets rangés"),
        (false, 1) => "1 tab tidied".to_string(),
        (false, _) => format!("{moved} tabs tidied"),
    };
    match (names, french) {
        ([name], true) => format!("{tabs} dans « {name} »"),
        ([name], false) => format!("{tabs} into “{name}”"),
        (_, true) => format!("{tabs} en {} groupes", names.len()),
        (_, false) => format!("{tabs} into {} groups", names.len()),
    }
}

fn question(moved: usize, names: &[String], french: bool) -> String {
    let tabs = match (french, moved) {
        (true, 1) => "Ranger 1 onglet".to_string(),
        (true, _) => format!("Ranger {moved} onglets"),
        (false, 1) => "Tidy 1 tab".to_string(),
        (false, _) => format!("Tidy {moved} tabs"),
    };
    match (names, french) {
        ([name], true) => format!("{tabs} dans « {name} » ?"),
        ([name], false) => format!("{tabs} into “{name}”?"),
        (_, true) => format!("{tabs} en {} groupes ?", names.len()),
        (_, false) => format!("{tabs} into {} groups?", names.len()),
    }
}

/// Le retard de chaque ligne qui bouge, de haut en bas ; rien pour celles qui restent.
fn departures(before: &HashMap<TabId, f32>, after: &HashMap<TabId, f32>) -> HashMap<TabId, (f32, f32)> {
    let mut moving: Vec<(TabId, f32, f32)> = after
        .iter()
        .filter_map(|(id, to)| before.get(id).map(|from| (*id, *to, from - to)))
        .filter(|(_, _, delta)| delta.abs() > 0.5)
        .collect();
    moving.sort_by(|a, b| a.1.total_cmp(&b.1));
    moving.into_iter().enumerate().map(|(rank, (id, _, delta))| (id, (delta, (rank as f32 * STEP).min(LATEST)))).collect()
}

impl Browser {
    fn tidy_marks(&mut self) -> &mut Marks {
        let private = self.private;
        self.tidy.marks.get_or_insert_with(|| if private { Marks::default() } else { Marks::load() })
    }

    fn tidy_save_marks(&mut self) {
        if !self.private {
            if let Some(marks) = &self.tidy.marks {
                marks.save();
            }
        }
    }

    fn tidy_reconcile(&mut self) {
        let mut marks = std::mem::take(self.tidy_marks());
        let tabs: Vec<(TabId, &str)> = self.tabs.iter().map(|tab| (tab.id, tab.folder.as_str())).collect();
        let names: HashMap<&str, &str> =
            self.folders.iter().filter(|folder| folder.kind == Kind::Normal).map(|folder| (folder.id.as_str(), folder.name.as_str())).collect();
        marks.reconcile(&tabs, &names);
        self.tidy.marks = Some(marks);
    }

    /// Les onglets ordinaires de l'espace qui ne sont dans aucun dossier et qu'on a le droit de ranger.
    fn tidy_loose(&self, intent: Intent) -> Vec<TabId> {
        let space = self.space_id();
        let out = self.tidy.marks.as_ref().map(|marks| marks.out.as_slice()).unwrap_or_default();
        self.tabs
            .iter()
            .filter(|tab| tab.kind == Kind::Normal && tab.space == space && tab.folder.is_empty())
            .filter(|tab| !out.contains(&tab.id) && (intent == Intent::Manual || !self.tidy.declined.contains(&tab.id)))
            .map(|tab| tab.id)
            .collect()
    }

    /// Le bouton « Ranger » et la commande « Ranger les onglets ».
    pub(super) fn tidy_run(&mut self, cx: &mut Context<Self>) {
        self.tidy.offer = None;
        self.tidy.declined.clear();
        match brain::state() {
            brain::State::Ready => self.tidy_start(Intent::Manual, cx),
            _ if self.private => self.say(t(
                "Le rangement demande un modèle d'analyse : téléchargez-le d'abord depuis une fenêtre normale",
                "Tidying needs an analysis model: download it first from a regular window",
            )),
            brain::State::Fetching(_) | brain::State::Checking => self.tidy.wanted = true,
            brain::State::Absent | brain::State::Failed(_) => self.tidy.ask = true,
        }
        cx.notify();
    }

    fn tidy_start(&mut self, intent: Intent, cx: &mut Context<Self>) {
        if self.tidy.busy || self.tidy.wait.is_some() {
            return;
        }
        self.tidy_reconcile();
        if self.tidy_loose(intent).is_empty() && intent == Intent::Quiet {
            return;
        }
        // Les pages ouvertes disent de quoi elles parlent ; on ne les attend pas longtemps.
        let space = self.space_id();
        let mut asked = HashSet::new();
        for tab in self.tabs.iter().filter(|tab| tab.kind == Kind::Normal && tab.space == space && tab.loaded && tab.url.starts_with("http")) {
            if self.tidy.signals.get(&tab.id).is_none_or(|signal| signal.url != tab.url) {
                self.engine.send(Cmd::Describe { id: tab.id });
                asked.insert(tab.id);
            }
        }
        self.tidy.wait = Some((Instant::now() + SIGNALS, asked, intent));
        cx.notify();
    }

    /// La page a répondu (voir `DESCRIBE_SCRIPT`).
    pub(super) fn tidy_described(&mut self, id: TabId, text: &str) {
        let (about, excerpt) = serde_json::from_str::<(String, String)>(text).unwrap_or_default();
        if let Some(url) = self.tab(id).map(|tab| tab.url.clone()) {
            self.tidy.signals.insert(id, Signal { url, about, excerpt });
        }
        if let Some((_, asked, _)) = &mut self.tidy.wait {
            asked.remove(&id);
        }
    }

    /// Un onglet vient de prendre son titre : en mode proposer ou automatique, on y regardera bientôt.
    pub(super) fn tidy_noticed(&mut self, id: TabId) {
        if self.settings.tidy > 0 && self.tab(id).is_some_and(|tab| tab.kind == Kind::Normal && tab.folder.is_empty()) {
            self.tidy.due = Some(Instant::now() + SETTLE);
        }
    }

    /// À chaque battement : presque rien, sauf quand quelque chose est en cours.
    pub(super) fn tidy_tick(&mut self, cx: &mut Context<Self>) {
        if self.tidy.flight.as_ref().is_some_and(|flight| flight.start.elapsed().as_secs_f32() > flight.length) {
            self.tidy.flight = None;
            cx.notify();
        }
        if self.tidy.notice.as_ref().is_some_and(|(_, since)| since.elapsed() > NOTICE) {
            self.tidy.notice = None;
            cx.notify();
        }
        if let Some((deadline, asked, intent)) = &self.tidy.wait {
            if asked.is_empty() || Instant::now() >= *deadline {
                let intent = *intent;
                self.tidy.wait = None;
                self.tidy_compute(intent, cx);
            }
        }
        // Le modèle : sa progression (carte du bas, réglages), puis le rangement demandé.
        if self.tidy.ask || self.tidy.wanted || self.panel.is_some() {
            let state = brain::state();
            let shown = format!("{state:?}");
            if shown != self.tidy.shown {
                self.tidy.shown = shown;
                cx.notify();
            }
            if self.tidy.wanted && state == brain::State::Ready {
                self.tidy.wanted = false;
                self.tidy.ask = false;
                self.tidy_start(Intent::Manual, cx);
            }
        }
        if self.tidy.due.is_some_and(|due| Instant::now() >= due) {
            self.tidy.due = None;
            if self.settings.tidy > 0 && self.tidy.offer.is_none() && self.tidy.flight.is_none() && self.bar.is_none() && brain::ready() {
                self.tidy_start(Intent::Quiet, cx);
            }
        }
    }

    fn tidy_compute(&mut self, intent: Intent, cx: &mut Context<Self>) {
        let space = self.space_id();
        let loose = self.tidy_loose(intent);
        let auto: HashMap<String, Mark> =
            self.tidy.marks.iter().flat_map(|marks| marks.folders.iter()).map(|mark| (mark.folder.clone(), mark.clone())).collect();
        let live: HashSet<TabId> = self.tabs.iter().map(|tab| tab.id).collect();
        self.tidy.signals.retain(|id, _| live.contains(id));
        let mut pages = Vec::new();
        let mut standing: Vec<Standing> = Vec::new();
        for tab in self.tabs.iter().filter(|tab| tab.kind == Kind::Normal && tab.space == space) {
            let placed = auto.get(&tab.folder);
            if placed.is_none() && !loose.contains(&tab.id) {
                continue;
            }
            let signal = self.tidy.signals.get(&tab.id).filter(|signal| signal.url == tab.url);
            pages.push(Page {
                id: tab.id,
                title: tab.title.clone(),
                url: tab.url.clone(),
                about: signal.map(|signal| signal.about.clone()).unwrap_or_default(),
                excerpt: signal.map(|signal| signal.excerpt.clone()).unwrap_or_default(),
                opener: None,
            });
            if let Some(mark) = placed {
                match standing.iter_mut().find(|group| group.folder == mark.folder) {
                    Some(group) => group.members.push(tab.id),
                    None => standing.push(Standing { folder: mark.folder.clone(), key: mark.key.clone(), name: mark.name.clone(), members: vec![tab.id] }),
                }
            }
        }
        if loose.is_empty() {
            self.tidy_planned(Some(Vec::new()), intent, space, cx);
            return;
        }
        self.tidy.busy = true;
        let french = french();
        let work = cx.background_spawn(async move { brain::tidy::plan(&pages, &standing, french, &brain::embed) });
        cx.spawn(async move |this, cx| {
            let groups = work.await;
            let _ = this.update(cx, |this, cx| this.tidy_planned(groups, intent, space, cx));
        })
        .detach();
        cx.notify();
    }

    fn tidy_planned(&mut self, groups: Option<Vec<Group>>, intent: Intent, space: String, cx: &mut Context<Self>) {
        self.tidy.busy = false;
        cx.notify();
        let Some(groups) = groups else {
            if intent == Intent::Manual {
                self.say(t("Le modèle d'analyse n'a pas pu être lu : rien n'a été rangé", "The analysis model could not be read: nothing was tidied"));
            }
            return;
        };
        if space != self.space_id() {
            return;
        }
        match (intent, self.settings.tidy) {
            (Intent::Manual, _) => {
                if !self.tidy_apply(groups) {
                    self.say(t("Rien à ranger : chaque onglet est déjà à sa place", "Nothing to tidy: every tab is already in place"));
                }
            }
            (Intent::Quiet, 2) if !groups.is_empty() => {
                self.tidy_apply(groups);
            }
            (Intent::Quiet, 1) if !groups.is_empty() => self.tidy.offer = Some(groups),
            _ => {}
        }
    }

    /// Où est chaque ligne d'onglet ordinaire de l'espace, de haut en bas.
    fn tidy_layout(&self) -> HashMap<TabId, f32> {
        let space = self.space_id();
        let mut rows = HashMap::new();
        let mut headed: HashSet<&str> = HashSet::new();
        let mut top = 0.0;
        for index in folders::display_order(&self.tabs, &self.folders) {
            let tab = &self.tabs[index];
            if tab.kind != Kind::Normal || tab.space != space {
                continue;
            }
            if let Some(folder) = self.folder(&tab.folder).filter(|_| !tab.folder.is_empty()) {
                if headed.insert(folder.id.as_str()) {
                    top += HEAD + GAP;
                }
                if folder.collapsed && self.active != Some(tab.id) {
                    continue;
                }
            }
            rows.insert(tab.id, top);
            top += ROW_HEIGHT + GAP;
        }
        rows
    }

    /// Range : les onglets rejoignent leur groupe, rien d'autre ne bouge. Faux si rien n'a changé.
    fn tidy_apply(&mut self, groups: Vec<Group>) -> bool {
        let space = self.space_id();
        let before = self.tidy_layout();
        let undo = Undo {
            order: self.tabs.iter().map(|tab| tab.id).collect(),
            homes: self.tabs.iter().map(|tab| (tab.id, tab.folder.clone())).collect(),
            folders: self.folders.clone(),
            marks: self.tidy_marks().clone(),
            made: Vec::new(),
            moved: Vec::new(),
        };
        let free = |this: &Self, id: TabId| this.tab(id).is_some_and(|tab| tab.kind == Kind::Normal && tab.space == space && tab.folder.is_empty());
        let (mut made, mut moved, mut names) = (Vec::new(), Vec::new(), Vec::new());
        for group in groups {
            let members: Vec<TabId> = group.members.iter().copied().filter(|id| free(self, *id)).collect();
            let folder = match &group.folder {
                Some(folder) if self.folder(folder).is_some() && !members.is_empty() => folder.clone(),
                None if members.len() >= 2 => {
                    let folder = self.create_folder(space.clone(), Kind::Normal);
                    let (color, icon) = brain::tidy::look(&group.key);
                    if let Some(item) = self.folders.iter_mut().find(|item| item.id == folder) {
                        item.name = group.name.clone();
                        item.color = color.to_string();
                        item.icon = icon.to_string();
                    }
                    self.tidy_marks().folders.push(Mark { folder: folder.clone(), key: group.key.clone(), name: group.name.clone(), members: Vec::new() });
                    made.push(folder.clone());
                    folder
                }
                _ => continue,
            };
            for id in &members {
                let Some(from) = self.tabs.iter().position(|tab| tab.id == *id) else { continue };
                let mut tab = self.tabs.remove(from);
                tab.folder.clone_from(&folder);
                // Derrière le dernier du groupe ; un nouveau groupe se pose devant les onglets libres.
                let at = self.tabs.iter().rposition(|other| other.folder == folder).map(|last| last + 1).unwrap_or_else(|| {
                    let loose = |other: &super::Tab| other.kind == Kind::Normal && other.space == space && other.folder.is_empty();
                    self.tabs.iter().position(loose).unwrap_or(self.tabs.len())
                });
                self.tabs.insert(at, tab);
                moved.push(*id);
            }
            names.push(group.name);
        }
        // Un groupe automatique réduit à un seul onglet n'en est plus un.
        let marked: Vec<String> = self.tidy_marks().folders.iter().map(|mark| mark.folder.clone()).collect();
        let lonely: Vec<String> = marked.into_iter().filter(|folder| self.tabs.iter().filter(|tab| tab.folder == *folder).count() < 2).collect();
        for folder in &lonely {
            for tab in self.tabs.iter_mut().filter(|tab| tab.folder == *folder) {
                tab.folder.clear();
            }
            self.folders.retain(|item| item.id != *folder);
        }
        if moved.is_empty() && lonely.is_empty() {
            return false;
        }
        let tabs: Vec<(TabId, String)> = self.tabs.iter().map(|tab| (tab.id, tab.folder.clone())).collect();
        let marks = self.tidy_marks();
        marks.folders.retain(|mark| !lonely.contains(&mark.folder));
        for mark in &mut marks.folders {
            mark.members = tabs.iter().filter(|(_, folder)| *folder == mark.folder).map(|(id, _)| *id).collect();
        }
        self.tidy_save_marks();
        self.save();
        if !moved.is_empty() {
            self.tidy.notice = Some((summary(moved.len(), &names, french()).into(), Instant::now()));
        }
        self.tidy.undo = Some(Undo { made: made.clone(), moved, ..undo });
        self.tidy.offer = None;
        self.tidy_fly(&before, made);
        true
    }

    /// « Annuler » : tout revient exactement comme avant le rangement.
    pub(super) fn tidy_undo(&mut self, cx: &mut Context<Self>) {
        let Some(undo) = self.tidy.undo.take() else { return };
        let before = self.tidy_layout();
        for tab in &mut self.tabs {
            if let Some(folder) = undo.homes.get(&tab.id) {
                tab.folder.clone_from(folder);
            }
        }
        let rank: HashMap<TabId, usize> = undo.order.iter().enumerate().map(|(rank, id)| (*id, rank)).collect();
        self.tabs.sort_by_key(|tab| rank.get(&tab.id).copied().unwrap_or(usize::MAX));
        // Les dossiers d'avant reviennent ; ceux du rangement partent ; ceux faits depuis restent.
        let mut folders = undo.folders;
        for folder in self.folders.drain(..) {
            if !undo.made.contains(&folder.id) && !folders.iter().any(|item| item.id == folder.id) {
                folders.push(folder);
            }
        }
        self.folders = folders;
        self.tidy.marks = Some(undo.marks);
        self.tidy.declined.extend(undo.moved);
        self.tidy.notice = None;
        self.tidy_save_marks();
        self.save();
        self.tidy_fly(&before, Vec::new());
        self.say(t("Rangement annulé", "Tidy undone"));
        cx.notify();
    }

    fn tidy_fly(&mut self, before: &HashMap<TabId, f32>, made: Vec<String>) {
        if motion::reduced() {
            self.tidy.flight = None;
            return;
        }
        let rows = departures(before, &self.tidy_layout());
        // L'en-tête d'un nouveau groupe paraît quand son premier onglet arrive.
        let heads = made
            .into_iter()
            .map(|folder| {
                let first = self.tabs.iter().filter(|tab| tab.folder == folder).filter_map(|tab| rows.get(&tab.id)).map(|row| row.1).fold(LATEST, f32::min);
                (folder, first)
            })
            .collect();
        self.tidy.flight = Some(Flight { start: Instant::now(), rows, heads, length: FLY + LATEST + 0.05 });
    }

    /// Une ligne en vol vers sa nouvelle place : elle glisse, et celle qui vient de loin
    /// est d'abord pâle, pour que les lignes qui se croisent ne se brouillent pas.
    pub(super) fn tidy_row(&self, id: TabId, row: impl IntoElement) -> AnyElement {
        let Some((delta, delay)) = self.tidy.flight.as_ref().and_then(|flight| Some((flight, flight.rows.get(&id)?))).map(|(flight, (delta, delay))| (*delta, flight.start.elapsed().as_secs_f32() - delay)) else {
            return row.into_any_element();
        };
        let (offset, opacity) = flown(delta, delay / FLY);
        div().relative().top(px(offset)).opacity(opacity).flex_none().child(row).into_any_element()
    }

    /// De 0 à 1 : l'apparition d'un groupe tout juste créé (1 hors animation).
    pub(super) fn tidy_shown(&self, folder: &str) -> f32 {
        let Some((flight, delay)) = self.tidy.flight.as_ref().and_then(|flight| Some((flight, flight.heads.get(folder)?))) else { return 1.0 };
        bezier(motion::OUT_QUART, ((flight.start.elapsed().as_secs_f32() - delay) / 0.4).clamp(0.0, 1.0))
    }

    /// L'en-tête d'un dossier, qui glisse en place si le rangement vient de le créer.
    pub(super) fn tidy_heading(&self, folder: &str, header: AnyElement) -> AnyElement {
        match self.tidy_shown(folder) {
            shown if shown < 1.0 => div().relative().left(px(-10.0 * (1.0 - shown))).opacity(shown).flex_none().child(header).into_any_element(),
            _ => header,
        }
    }

    fn tidy_accept(&mut self, cx: &mut Context<Self>) {
        if let Some(groups) = self.tidy.offer.take() {
            self.tidy_apply(groups);
        }
        cx.notify();
    }

    fn tidy_refuse(&mut self, cx: &mut Context<Self>) {
        if let Some(groups) = self.tidy.offer.take() {
            self.tidy.declined.extend(groups.iter().flat_map(|group| group.members.iter().copied()));
        }
        cx.notify();
    }

    fn tidy_fetch(&mut self, cx: &mut Context<Self>) {
        self.tidy.wanted = true;
        brain::fetch();
        cx.notify();
    }

    fn tidy_dismiss(&mut self, cx: &mut Context<Self>) {
        self.tidy.ask = false;
        self.tidy.wanted = false;
        cx.notify();
    }

    fn tidy_chip(&self, id: &'static str, label: &'static str, strong: bool, cx: &mut Context<Self>, on: impl Fn(&mut Self, &mut Context<Self>) + 'static) -> AnyElement {
        div()
            .id(id)
            .h(px(24.))
            .px(px(10.))
            .flex_none()
            .flex()
            .items_center()
            .rounded_full()
            .cursor_pointer()
            .text_size(px(12.))
            .text_color(rgb(th().text))
            .map(|chip| match strong {
                true => super::look::main(chip, 0xffffff2e, 0xffffff3d),
                false => super::look::soft(chip, 0xffffff14, 0xffffff3d),
            })
            .on_click(cx.listener(move |this, _, _window, cx| {
                cx.stop_propagation();
                on(this, cx);
            }))
            .child(label)
            .into_any_element()
    }

    fn tidy_card(children: Vec<AnyElement>) -> AnyElement {
        div()
            .flex_none()
            .p(px(12.))
            .flex()
            .flex_col()
            .gap(px(8.))
            .rounded(px(14.))
            .map(|card| super::look::card(card, 0xffffff0d))
            .text_size(px(12.))
            .children(children)
            .into_any_element()
    }

    fn tidy_buttons(buttons: Vec<AnyElement>) -> AnyElement {
        div().flex().flex_wrap().gap(px(6.)).children(buttons).into_any_element()
    }

    /// Sous la liste des onglets : le bouton « Ranger », ou ce que le rangement a à dire.
    pub(super) fn tidy_strip(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let dim = |text: SharedString| div().text_color(rgb(th().dim)).child(text).into_any_element();
        let line = |text: SharedString| div().flex_1().min_w_0().overflow_hidden().child(one_line(text));
        if self.tidy.ask || self.tidy.wanted {
            let size = brain::size_label();
            return Some(match brain::state() {
                brain::State::Fetching(got) => {
                    let part = (got as f32 / brain::MODEL_BYTES as f32).clamp(0.0, 1.0);
                    Self::tidy_card(vec![
                        div().child(SharedString::from(format!("{} {} %", t("Modèle d'analyse :", "Analysis model:"), (part * 100.0) as u32))).into_any_element(),
                        div()
                            .h(px(3.))
                            .rounded_full()
                            .bg(rgba(0xffffff1a))
                            .child(div().h_full().w(gpui::relative(part)).rounded_full().bg(rgb(th().text)))
                            .into_any_element(),
                        Self::tidy_buttons(vec![self.tidy_chip("tidy-stop", t("Arrêter", "Stop"), false, cx, |this, cx| {
                            brain::cancel();
                            this.tidy_dismiss(cx);
                        })]),
                    ])
                }
                brain::State::Checking | brain::State::Ready => Self::tidy_card(vec![dim(t("Vérification du modèle…", "Checking the model…").into())]),
                brain::State::Failed(error) if self.tidy.wanted => Self::tidy_card(vec![
                    div().child(SharedString::from(format!("{} {error}", t("Le modèle n'a pas pu être téléchargé :", "The model could not be downloaded:")))).into_any_element(),
                    Self::tidy_buttons(vec![
                        self.tidy_chip("tidy-retry", t("Réessayer", "Try again"), true, cx, |this, cx| this.tidy_fetch(cx)),
                        self.tidy_chip("tidy-later", t("Fermer", "Close"), false, cx, |this, cx| this.tidy_dismiss(cx)),
                    ]),
                ]),
                _ => Self::tidy_card(vec![
                    div().font_weight(gpui::FontWeight::SEMIBOLD).child(t("Ranger par sujet", "Tidy by topic")).into_any_element(),
                    dim(if french() {
                        format!("Vela regroupe vos onglets par sujet avec un petit modèle d'analyse ({size}), téléchargé une seule fois. Tout se passe sur ce PC : aucune page n'est envoyée en ligne.")
                    } else {
                        format!("Vela groups your tabs by topic with a small analysis model ({size}), downloaded once. Everything happens on this PC: no page is ever sent online.")
                    }
                    .into()),
                    Self::tidy_buttons(vec![
                        self.tidy_chip("tidy-fetch", t("Télécharger", "Download"), true, cx, |this, cx| this.tidy_fetch(cx)),
                        self.tidy_chip("tidy-later", t("Plus tard", "Not now"), false, cx, |this, cx| this.tidy_dismiss(cx)),
                    ]),
                ]),
            });
        }
        let row = || div().h(px(30.)).flex_none().pl(px(12.)).pr(px(4.)).flex().items_center().gap(px(10.)).text_size(px(12.)).text_color(rgb(th().dim));
        let icon = || div().w(px(16.)).flex_none().font_family(ICONS).text_size(px(12.)).child("\u{E81E}");
        if self.tidy.busy || self.tidy.wait.as_ref().is_some_and(|wait| wait.2 == Intent::Manual) {
            return Some(row().child(icon()).child(line(t("Rangement…", "Tidying…").into())).into_any_element());
        }
        if let Some((text, _)) = &self.tidy.notice {
            // (sur deux lignes : la colonne est étroite, la phrase ne doit pas être coupée)
            let mut card = vec![div().child(text.clone()).into_any_element()];
            if self.tidy.undo.is_some() {
                card.push(Self::tidy_buttons(vec![self.tidy_chip("tidy-undo", t("Annuler", "Undo"), false, cx, |this, cx| this.tidy_undo(cx))]));
            }
            return Some(Self::tidy_card(card));
        }
        if let Some(groups) = &self.tidy.offer {
            let names: Vec<String> = groups.iter().map(|group| group.name.clone()).collect();
            let moved = groups.iter().map(|group| group.members.len()).sum();
            return Some(Self::tidy_card(vec![
                div().child(SharedString::from(question(moved, &names, french()))).into_any_element(),
                Self::tidy_buttons(vec![
                    self.tidy_chip("tidy-accept", t("Ranger", "Tidy"), true, cx, |this, cx| this.tidy_accept(cx)),
                    self.tidy_chip("tidy-refuse", t("Non merci", "No thanks"), false, cx, |this, cx| this.tidy_refuse(cx)),
                ]),
            ]));
        }
        let space = self.space_id();
        if self.tabs.iter().filter(|tab| tab.kind == Kind::Normal && tab.space == space && tab.folder.is_empty()).count() < 2 {
            return None;
        }
        Some(
            row()
                .id("tidy")
                .rounded(px(15.))
                .cursor_pointer()
                .hover(|style| style.bg(rgba(th().hover)).text_color(rgb(th().text)))
                .on_click(cx.listener(|this, _, _window, cx| this.tidy_run(cx)))
                .tooltip(|_window, cx| {
                    cx.new(|_| Tip(t("Regroupe les onglets par sujet, sur ce PC : rien n'est envoyé en ligne", "Groups tabs by topic, on this PC: nothing is sent online").into())).into()
                })
                .child(icon())
                .child(line(t("Ranger les onglets", "Tidy tabs").into()))
                .into_any_element(),
        )
    }

    /// Réglages : quand ranger.
    pub(super) fn tidy_setting(&self, cx: &mut Context<Self>) -> AnyElement {
        let modes = [(0u8, t("Sur demande", "On request")), (1, t("Proposer", "Suggest")), (2, t("Automatique", "Automatic"))];
        let pills = modes
            .into_iter()
            .map(|(mode, label)| {
                self.pill(("tidy-mode", mode as usize), label, self.settings.tidy == mode, cx, move |this, _, _| {
                    this.settings.tidy = mode;
                    this.settings.save();
                    this.tidy.offer = None;
                })
            })
            .collect();
        Self::setting(
            t("Rangement des onglets", "Tab tidying"),
            t(
                "Vela regroupe les onglets ordinaires par sujet (« Voyage à Rome », « Java ») ou par catégorie, sans jamais en fermer un. Le bouton « Ranger les onglets » du panneau latéral marche toujours ; Vela peut aussi le proposer, ou le faire seul quand de nouveaux onglets s'ouvrent. Ce que vous rangez ou renommez vous-même n'est jamais défait.",
                "Vela groups ordinary tabs by topic (“Rome trip”, “Java”) or by category, and never closes one. The “Tidy tabs” button in the sidebar always works; Vela can also suggest it, or do it on its own as new tabs open. What you arrange or rename yourself is never undone.",
            ),
            pills,
        )
    }

    /// Réglages : le modèle d'analyse, à télécharger ou à supprimer.
    pub(super) fn tidy_model_setting(&self, cx: &mut Context<Self>) -> AnyElement {
        let size = brain::size_label();
        let local = t("Il tourne sur ce PC, sans compte : aucune page n'est envoyée en ligne.", "It runs on this PC, with no account: no page is ever sent online.");
        let (state, button) = match brain::state() {
            brain::State::Ready => (
                format!("{} ({size}). {local}", t("Installé", "Installed")),
                self.pill("tidy-model", t("Supprimer", "Delete"), false, cx, |_, _, _| brain::remove()),
            ),
            brain::State::Fetching(got) => (
                format!("{} {} %", t("Téléchargement…", "Downloading…"), got * 100 / brain::MODEL_BYTES.max(1)),
                self.pill("tidy-model", t("Arrêter", "Stop"), false, cx, |_, _, _| brain::cancel()),
            ),
            brain::State::Checking => (t("Vérification…", "Checking…").to_string(), div().into_any_element()),
            brain::State::Failed(error) => (
                format!("{} {error}", t("Le téléchargement a échoué :", "The download failed:")),
                self.pill("tidy-model", t("Réessayer", "Try again"), true, cx, |_, _, _| brain::fetch()),
            ),
            brain::State::Absent => (
                format!("{} ({size}, {}). {local}", t("Pas encore téléchargé", "Not downloaded yet"), t("une seule fois", "once")),
                self.pill("tidy-model", t("Télécharger", "Download"), true, cx, |_, _, _| brain::fetch()),
            ),
        };
        Self::setting(t("Modèle d'analyse", "Analysis model"), state, vec![button])
    }

    /// Essais : `tidy` (le bouton), `tidy-yes` (télécharger, ou accepter la proposition),
    /// `tidy-no` (plus tard, ou refuser), `tidy-undo`, `tidy-mode:0|1|2`.
    pub(super) fn tidy_dev(&mut self, action: &str, cx: &mut Context<Self>) {
        match action.split_once(':').unwrap_or((action, "")) {
            ("tidy", _) => self.tidy_run(cx),
            ("tidy-yes", _) if self.tidy.ask => self.tidy_fetch(cx),
            ("tidy-yes", _) => self.tidy_accept(cx),
            ("tidy-no", _) if self.tidy.ask || self.tidy.wanted => self.tidy_dismiss(cx),
            ("tidy-no", _) => self.tidy_refuse(cx),
            ("tidy-undo", _) => self.tidy_undo(cx),
            ("tidy-mode", mode) => {
                self.settings.tidy = mode.parse().unwrap_or(0).min(2);
                self.settings.save();
                self.tidy.due = Some(Instant::now());
            }
            _ => {}
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn marks() -> Marks {
        Marks { folders: vec![Mark { folder: "f1".into(), key: "topic:travel-rome".into(), name: "Voyage à Rome".into(), members: vec![1, 2, 3] }], out: vec![9] }
    }

    #[test]
    fn a_flying_row_is_unseen_until_it_lands() {
        let (left, opacity) = flown(240.0, 0.0);
        assert!((left - 240.0).abs() < 0.01 && opacity < 0.01);
        assert_eq!(flown(240.0, 1.0), (0.0, 1.0));
        assert_eq!(flown(-240.0, 7.0), (0.0, 1.0));
        // (une ligne qui ne bouge presque pas ne pâlit presque pas)
        assert!(flown(2.0, 0.0).1 > 0.9);
    }

    #[test]
    fn a_tab_taken_out_by_hand_is_left_alone() {
        let mut marks = marks();
        marks.reconcile(&[(1, "f1"), (2, "f1"), (3, ""), (4, "f1"), (9, "")], &HashMap::from([("f1", "Voyage à Rome")]));
        assert_eq!(marks.out, vec![9, 3]);
        // (un onglet glissé dedans à la main en fait partie)
        assert_eq!(marks.folders[0].members, vec![1, 2, 4]);
    }

    #[test]
    fn a_renamed_or_removed_folder_is_no_longer_automatic() {
        let mut renamed = marks();
        renamed.reconcile(&[(1, "f1"), (2, "f1"), (3, "f1")], &HashMap::from([("f1", "Italie 2027")]));
        assert!(renamed.folders.is_empty());
        let mut removed = marks();
        removed.reconcile(&[(1, ""), (2, ""), (3, "")], &HashMap::new());
        // (le dossier défait à la main : ses onglets ne sont pas « sortis », on peut les ranger de nouveau)
        assert!(removed.folders.is_empty() && removed.out.is_empty());
    }

    #[test]
    fn a_closed_or_refiled_tab_is_forgotten() {
        let mut marks = marks();
        marks.reconcile(&[(1, "f1"), (2, "f1"), (3, "f1"), (9, "f2")], &HashMap::from([("f1", "Voyage à Rome")]));
        assert!(marks.out.is_empty());
    }

    #[test]
    fn only_rows_that_change_place_fly_from_top_to_bottom() {
        let before = HashMap::from([(1, 0.0), (2, 36.0), (3, 72.0)]);
        let after = HashMap::from([(1, 0.0), (3, 66.0), (2, 102.0), (4, 138.0)]);
        let rows = departures(&before, &after);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[&3], (6.0, 0.0));
        assert_eq!(rows[&2], (-66.0, STEP));
    }

    #[test]
    fn the_summary_names_a_single_group() {
        assert_eq!(summary(3, &["Voyage à Rome".into()], true), "3 onglets rangés dans « Voyage à Rome »");
        assert_eq!(summary(12, &["a".into(), "b".into()], true), "12 onglets rangés en 2 groupes");
        assert_eq!(summary(1, &["Java".into()], false), "1 tab tidied into “Java”");
        assert_eq!(question(5, &["a".into(), "b".into()], false), "Tidy 5 tabs into 2 groups?");
        assert_eq!(question(2, &["Bébé".into()], true), "Ranger 2 onglets dans « Bébé » ?");
    }

    #[test]
    fn the_page_answer_is_read_as_two_texts() {
        let answer = serde_json::from_str::<(String, String)>(r#"["Hôtels à Rome","Réservez…"]"#).unwrap();
        assert_eq!(answer.0, "Hôtels à Rome");
        assert!(serde_json::from_str::<(String, String)>("null").is_err());
    }
}
