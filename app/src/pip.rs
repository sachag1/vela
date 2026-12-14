//! La vidéo flottante : la vidéo d'un onglet qu'on quitte passe dans une
//! petite fenêtre toujours au-dessus, et rentre à sa place quand on y revient.
//!
//! La petite fenêtre est celle du moteur (« picture-in-picture »). Tout se
//! passe sur un fil à part, qui traite les demandes l'une après l'autre et
//! parle aux pages par [`Devtools`] : quitter puis retrouver un onglet très
//! vite ne peut donc pas laisser une vidéo dehors. `browser/pip_view.rs` fait le
//! lien avec les onglets, `pip.js` choisit la vidéo dans la page.

use std::{
    collections::HashMap,
    sync::{mpsc, Arc, Mutex},
    time::{Duration, Instant},
};

use serde_json::{json, Value};
use vela_shell::trace::mark;

use crate::engine::{evaluated, evaluation, Devtools, TabId};

const SCRIPT: &str = include_str!("pip.js");
const PATIENCE: Duration = Duration::from_secs(4);
/// Fermée à la main : cet onglet ne la rouvre pas de lui-même avant ce délai.
const CLOSED_FOR: Duration = Duration::from_secs(30);

/// Les sites de musique : leur vidéo n'est qu'une pochette ou un clip qu'on
/// écoute, la pastille du lecteur suffit.
const MUSIC: &[&str] = &[
    "open.spotify.com",
    "music.youtube.com",
    "soundcloud.com",
    "deezer.com",
    "music.apple.com",
    "tidal.com",
    "bandcamp.com",
    "qobuz.com",
    "music.amazon.com",
    "music.amazon.fr",
    "music.amazon.co.uk",
    "music.amazon.de",
];
/// Les cadres de publicité : jamais visités.
const ADS: &[&str] = &[
    "doubleclick.net",
    "googlesyndication.com",
    "imasdk.googleapis.com",
    "adnxs.com",
    "amazon-adsystem.com",
    "teads.tv",
    "taboola.com",
    "outbrain.com",
    "criteo.com",
];

fn host_of(url: &str) -> &str {
    let rest = url.split_once("://").map_or("", |(_, rest)| rest);
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host = host.rsplit('@').next().unwrap_or("");
    host.split(':').next().unwrap_or("")
}

fn on_one_of(url: &str, sites: &[&str]) -> bool {
    let host = host_of(url);
    sites.iter().any(|site| host == *site || host.strip_suffix(site).is_some_and(|rest| rest.ends_with('.')))
}

/// Les pages dont une vidéo peut sortir toute seule.
pub fn may_float(url: &str) -> bool {
    (url.starts_with("http://") || url.starts_with("https://")) && !on_one_of(url, MUSIC)
}

/// Pourquoi une vidéo demandée à la main n'est pas sortie.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    NoVideo,
    Forbidden,
}

/// Ce que le fil de travail raconte à l'interface.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum News {
    /// L'onglet dont la vidéo flotte (ou plus aucun).
    Floating(Option<TabId>),
    /// Le bouton « revenir à l'onglet » de la petite fenêtre.
    BackTo(TabId),
    Refused(Refusal),
}

enum Job {
    Left(TabId),
    Back(TabId),
    /// À la main : sortir la vidéo de cet onglet, ou la ranger si elle flotte.
    Toggle(TabId),
    /// La petite fenêtre a disparu ; `paused` : en mettant la vidéo en pause.
    Gone { serial: u64, paused: bool },
}

/// Où vit une vidéo : un cadre de la page et le contexte où l'on y évalue.
#[derive(Clone)]
struct Place {
    session: Option<String>,
    context: i64,
}

struct Look {
    place: Place,
    score: f64,
    audible: bool,
    floating: bool,
}

struct Floating {
    tab: TabId,
    place: Place,
    audible: bool,
    serial: u64,
}

/// Le côté interface : les demandes partent, les nouvelles reviennent.
pub struct Pip {
    jobs: mpsc::Sender<Job>,
    news: mpsc::Receiver<News>,
    visible: Arc<Mutex<Vec<TabId>>>,
}

impl Pip {
    pub fn start(devtools: Devtools) -> Self {
        let (jobs, inbox) = mpsc::channel();
        let (outbox, news) = mpsc::channel();
        let visible = Arc::new(Mutex::new(Vec::new()));
        let worker = Worker {
            devtools,
            news: outbox,
            visible: visible.clone(),
            current: None,
            closed: HashMap::new(),
            serial: 0,
            gone: mpsc::channel(),
        };
        let _ = std::thread::Builder::new().name("video".into()).spawn(move || worker.run(inbox));
        Self { jobs, news, visible }
    }

    /// Les onglets regardés en ce moment.
    pub fn set_visible(&self, tabs: &[TabId]) {
        *self.visible.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = tabs.to_vec();
    }

    pub fn left(&self, tab: TabId) {
        let _ = self.jobs.send(Job::Left(tab));
    }

    pub fn back(&self, tab: TabId) {
        let _ = self.jobs.send(Job::Back(tab));
    }

    pub fn toggle(&self, tab: TabId) {
        let _ = self.jobs.send(Job::Toggle(tab));
    }

    pub fn news(&self) -> Option<News> {
        self.news.try_recv().ok()
    }
}

struct Worker {
    devtools: Devtools,
    news: mpsc::Sender<News>,
    visible: Arc<Mutex<Vec<TabId>>>,
    current: Option<Floating>,
    closed: HashMap<TabId, Instant>,
    serial: u64,
    /// Les fins de flottement, racontées par les fils qui les attendent.
    gone: (mpsc::Sender<Job>, mpsc::Receiver<Job>),
}

/// Une vidéo quittée prend-elle la place de celle qui flotte déjà ? (Le moteur
/// n'a qu'une petite fenêtre : la dernière quittée l'emporte, sauf une muette
/// devant une qu'on écoute.)
fn takes_over(current: Option<bool>, candidate: bool) -> bool {
    match current {
        Some(audible) => candidate || !audible,
        None => true,
    }
}

impl Worker {
    fn run(mut self, inbox: mpsc::Receiver<Job>) {
        loop {
            while let Ok(job) = self.gone.1.try_recv() {
                self.handle(job);
            }
            // (tant qu'une vidéo flotte, on guette aussi sa fin)
            let job = if self.current.is_some() {
                match inbox.recv_timeout(Duration::from_millis(100)) {
                    Ok(job) => job,
                    Err(mpsc::RecvTimeoutError::Timeout) => continue,
                    Err(mpsc::RecvTimeoutError::Disconnected) => return,
                }
            } else {
                match inbox.recv() {
                    Ok(job) => job,
                    Err(_) => return,
                }
            };
            self.handle(job);
        }
    }

    fn is_visible(&self, tab: TabId) -> bool {
        self.visible.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).contains(&tab)
    }

    fn handle(&mut self, job: Job) {
        match job {
            Job::Left(tab) => {
                if self.is_visible(tab) || self.current.as_ref().is_some_and(|current| current.tab == tab) {
                    return;
                }
                if self.closed.get(&tab).is_some_and(|since| since.elapsed() < CLOSED_FOR) {
                    mark(&format!("video : onglet {tab}, fermee il y a peu"));
                    return;
                }
                self.float(tab, false);
                // Revenu entre-temps : elle rentre.
                if self.is_visible(tab) {
                    self.put_back(tab);
                }
            }
            Job::Back(tab) => self.put_back(tab),
            Job::Toggle(tab) => match self.current.as_ref().map(|current| current.tab) {
                Some(other) if other == tab => self.put_back(tab),
                _ => {
                    self.closed.remove(&tab);
                    self.float(tab, true);
                }
            },
            Job::Gone { serial, paused } => {
                let Some(current) = self.current.take_if(|current| current.serial == serial) else { return };
                mark(&format!("video : onglet {}, petite fenetre fermee (pause : {paused})", current.tab));
                let _ = self.news.send(News::Floating(None));
                if paused {
                    self.closed.insert(current.tab, Instant::now());
                } else if !self.is_visible(current.tab) {
                    let _ = self.news.send(News::BackTo(current.tab));
                }
            }
        }
    }

    fn put_back(&mut self, tab: TabId) {
        // (retirée d'abord : sa fin ne sera pas prise pour un geste)
        let Some(current) = self.current.take_if(|current| current.tab == tab) else { return };
        let _ = self.news.send(News::Floating(None));
        let done = self.ask(tab, &current.place, "exit", false);
        mark(&format!("video : onglet {tab}, rentree ({})", done.is_ok()));
    }

    fn float(&mut self, tab: TabId, manual: bool) {
        let started = Instant::now();
        let (best, forbidden) = self.look(tab, manual);
        let Some(best) = best else {
            mark(&format!("video : onglet {tab}, rien a sortir ({} ms)", started.elapsed().as_millis()));
            if manual {
                let _ = self.news.send(News::Refused(if forbidden { Refusal::Forbidden } else { Refusal::NoVideo }));
            }
            return;
        };
        let current = self.current.as_ref().map(|current| current.audible);
        if !manual && !best.floating && !takes_over(current, best.audible) {
            return;
        }
        match self.ask(tab, &best.place, "enter", manual) {
            Ok(Value::Bool(true)) => {
                self.serial += 1;
                let serial = self.serial;
                mark(&format!("video : onglet {tab}, flotte ({} ms, son : {})", started.elapsed().as_millis(), best.audible));
                self.watch(tab, &best.place, serial);
                self.current = Some(Floating { tab, place: best.place, audible: best.audible, serial });
                let _ = self.news.send(News::Floating(Some(tab)));
            }
            Ok(_) if manual => {
                let _ = self.news.send(News::Refused(Refusal::NoVideo));
            }
            Ok(_) => {}
            Err(error) => {
                mark(&format!("ECHEC video : onglet {tab} : {error}"));
                if manual {
                    let _ = self.news.send(News::Refused(Refusal::Forbidden));
                }
            }
        }
    }

    /// Attend, sur un fil à part, que la vidéo cesse de flotter.
    fn watch(&self, tab: TabId, place: &Place, serial: u64) {
        let params = evaluation(place.context, &expression("wait", false));
        let answer = self.devtools.ask(tab, place.session.as_deref(), "Runtime.evaluate", params);
        let gone = self.gone.0.clone();
        let _ = std::thread::Builder::new().name("video-fin".into()).spawn(move || {
            let left = answer
                .recv()
                .map_err(|error| error.to_string())
                .and_then(|answer| answer)
                .and_then(|json| serde_json::from_str(&json).map_err(|error| error.to_string()))
                .and_then(evaluated);
            // Sans réponse, la page a changé ou disparu : comme une fermeture.
            let paused = left.map_or(true, |left| left["paused"].as_bool().unwrap_or(true));
            let _ = gone.send(Job::Gone { serial, paused });
        });
    }

    fn ask(&self, tab: TabId, place: &Place, op: &str, manual: bool) -> Result<Value, String> {
        self.devtools.evaluate(tab, place.session.as_deref(), place.context, &expression(op, manual), PATIENCE)
    }

    fn world(&self, tab: TabId, session: Option<&str>, frame: &str) -> Option<Place> {
        let params = json!({ "frameId": frame, "worldName": "vela-video" });
        let world = self.devtools.call(tab, session, "Page.createIsolatedWorld", params, PATIENCE).ok()?;
        Some(Place { session: session.map(str::to_string), context: world["executionContextId"].as_i64()? })
    }

    /// La meilleure vidéo de la page, cadres compris, et si l'une d'elles est
    /// interdite par son site.
    fn look(&self, tab: TabId, manual: bool) -> (Option<Look>, bool) {
        let mut best: Option<Look> = None;
        let mut forbidden = false;
        let mut consider = |place: Place| -> u64 {
            let Ok(seen) = self.ask(tab, &place, "look", manual) else { return 0 };
            let score = seen["score"].as_f64().unwrap_or(0.0);
            let floating = seen["floating"].as_bool().unwrap_or(false);
            let allowed = seen["allowed"].as_bool().unwrap_or(false);
            forbidden |= seen["forbidden"].as_bool().unwrap_or(false) || (!allowed && score > 0.0);
            let better = best.as_ref().is_none_or(|best| !best.floating && score > best.score);
            if floating || (allowed && score > 0.0 && better) {
                best = Some(Look { place, score, audible: seen["audible"].as_bool().unwrap_or(false), floating });
            }
            seen["frames"].as_u64().unwrap_or(0)
        };
        let Ok(tree) = self.devtools.call(tab, None, "Page.getFrameTree", json!({}), PATIENCE) else { return (None, false) };
        let mut frames = Vec::new();
        collect_frames(&tree["frameTree"], &mut frames);
        if frames.is_empty() {
            return (None, false);
        }
        let main = frames.remove(0).0;
        let Some(place) = self.world(tab, None, &main) else { return (None, false) };
        // (pas de cadre assez grand pour une vidéo : inutile d'aller plus loin)
        if consider(place) == 0 {
            return (best, forbidden);
        }
        for (frame, url) in &frames {
            if !on_one_of(url, ADS) && let Some(place) = self.world(tab, None, frame) {
                consider(place);
            }
        }
        // Les cadres d'un autre site vivent dans leur propre processus.
        for frame in self.remote_frames(tab) {
            let attach = json!({ "targetId": frame, "flatten": true });
            let Ok(answer) = self.devtools.call(tab, None, "Target.attachToTarget", attach, PATIENCE) else { continue };
            let Some(session) = answer["sessionId"].as_str() else { continue };
            let Ok(tree) = self.devtools.call(tab, Some(session), "Page.getFrameTree", json!({}), PATIENCE) else { continue };
            let mut inner = Vec::new();
            collect_frames(&tree["frameTree"], &mut inner);
            for (frame, url) in inner {
                if !on_one_of(&url, ADS) && let Some(place) = self.world(tab, Some(session), &frame) {
                    consider(place);
                }
            }
        }
        (best, forbidden)
    }

    /// Les cadres de cette page qui ont leur propre processus.
    fn remote_frames(&self, tab: TabId) -> Vec<String> {
        let Ok(answer) = self.devtools.call(tab, None, "Target.getTargets", json!({}), PATIENCE) else { return Vec::new() };
        let targets = answer["targetInfos"].as_array().cloned().unwrap_or_default();
        targets
            .iter()
            .filter(|target| target["type"] == "iframe" && !on_one_of(target["url"].as_str().unwrap_or(""), ADS))
            .filter_map(|target| target["targetId"].as_str())
            // (la liste couvre tous les onglets : ne garder que ceux d'ici)
            .filter(|id| self.devtools.call(tab, None, "DOM.getFrameOwner", json!({ "frameId": id }), PATIENCE).is_ok())
            .map(str::to_string)
            .collect()
    }
}

fn expression(op: &str, manual: bool) -> String {
    format!("({})({op:?}, {manual})", SCRIPT.trim_end())
}

/// Les cadres d'un arbre, le principal en tête : identifiant et adresse.
fn collect_frames(tree: &Value, into: &mut Vec<(String, String)>) {
    if let Some(id) = tree["frame"]["id"].as_str() {
        into.push((id.to_string(), tree["frame"]["url"].as_str().unwrap_or("").to_string()));
    }
    for child in tree["childFrames"].as_array().into_iter().flatten() {
        collect_frames(child, into);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn music_sites_stay_in_the_player() {
        assert!(may_float("https://www.youtube.com/watch?v=1"));
        assert!(may_float("http://localhost:9450/a.html"));
        assert!(!may_float("https://music.youtube.com/watch?v=1"));
        assert!(!may_float("https://www.deezer.com/fr/"));
        assert!(!may_float("https://open.spotify.com"));
        assert!(may_float("https://notdeezer.com/"));
        assert!(!may_float("about:blank"));
        assert!(!may_float("edge://settings"));
    }

    #[test]
    fn hosts() {
        assert_eq!(host_of("https://user@a.b:80/c?d#e"), "a.b");
        assert_eq!(host_of("about:blank"), "");
        assert!(on_one_of("https://ad.doubleclick.net/x", ADS));
    }

    #[test]
    fn the_last_heard_video_wins() {
        assert!(takes_over(None, false));
        assert!(takes_over(Some(true), true));
        assert!(takes_over(Some(false), false));
        assert!(!takes_over(Some(true), false));
    }

    #[test]
    fn frames_come_in_order() {
        let tree = json!({ "frame": { "id": "A", "url": "u" }, "childFrames": [
            { "frame": { "id": "B", "url": "v" }, "childFrames": [{ "frame": { "id": "C", "url": "w" } }] },
            { "frame": { "id": "D", "url": "x" } },
        ] });
        let mut frames = Vec::new();
        collect_frames(&tree, &mut frames);
        assert_eq!(frames.iter().map(|frame| frame.0.as_str()).collect::<String>(), "ABCD");
    }
}
