//! Les copies de chaque jour : comment étaient les espaces et les onglets
//! hier soir, lundi…
//!
//! Une copie par jour, dans `past/`, nommée par l'instant où elle dit comment
//! c'était (`1766440800.json`). Rien n'est lu pour savoir ce qu'il y a : les
//! noms suffisent. Les icônes sont gardées à part, par contenu : celles de la
//! session portent le numéro de l'onglet et changent avec sa page.
//!
//! Tout reste sur cet ordinateur, et rien ne vient d'une fenêtre privée.
//! Effacer l'historique efface aussi ce qu'en disent les copies.

use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
    sync::{mpsc, Mutex},
    time::UNIX_EPOCH,
};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use vela_shell::trace::mark;

use super::{
    history_panel::{day_label, day_number, local_offset_at, DAYS_EN, DAYS_FR, MONTHS_EN, MONTHS_FR},
    Browser, Kind,
};
use crate::{
    safe,
    store::{data_dir, now, Session},
};

/// Combien de jours sont gardés (des jours où Vela a servi).
const KEPT: usize = 14;

#[derive(Serialize, Deserialize)]
struct Copy {
    at: u64,
    session: Session,
}

/// Comment c'était à la dernière sauvegarde, et quand.
pub(super) type Last = Option<(u64, Session)>;

fn folder() -> PathBuf {
    data_dir().join("past")
}

fn file(folder: &Path, at: u64) -> PathBuf {
    folder.join(format!("{at}.json"))
}

/// Les instants gardés, le plus récent d'abord.
fn list(folder: &Path) -> Vec<u64> {
    let Ok(entries) = fs::read_dir(folder) else { return Vec::new() };
    let mut found: Vec<u64> =
        entries.flatten().filter_map(|entry| entry.file_name().to_str()?.strip_suffix(".json")?.parse().ok()).collect();
    found.sort_unstable_by(|a, b| b.cmp(a));
    found
}

/// Une copie. Abîmée, elle ne compte pas.
fn open(folder: &Path, at: u64) -> Option<Session> {
    let copy: Copy = serde_json::from_slice(&fs::read(file(folder, at)).ok()?).ok()?;
    Some(copy.session)
}

fn put(folder: &Path, at: u64, session: &Session) -> bool {
    #[derive(Serialize)]
    struct Borrowed<'a> {
        at: u64,
        session: &'a Session,
    }
    serde_json::to_vec(&Borrowed { at, session }).is_ok_and(|json| safe::write(&file(folder, at), &json))
}

/// Garde cette session comme celle du jour de `at`, à la place d'une copie du
/// même jour, et oublie les plus vieilles. `data` : là d'où partent les icônes.
fn archive(folder: &Path, data: &Path, at: u64, mut session: Session, offset: &dyn Fn(u64) -> i64) -> bool {
    if session.tabs.is_empty() {
        return false;
    }
    for tab in &mut session.tabs {
        tab.icon = tab.icon.take().and_then(|icon| {
            let bytes = fs::read(data.join(icon)).ok()?;
            let name = format!("{}.png", &format!("{:x}", Sha256::digest(&bytes))[..24]);
            let kept = folder.join("icons").join(&name);
            (kept.exists() || safe::write(&kept, &bytes)).then(|| format!("past/icons/{name}"))
        });
    }
    if !put(folder, at, &session) {
        return false;
    }
    let day = day_number(at, offset);
    for other in list(folder).into_iter().filter(|other| *other != at && day_number(*other, offset) == day) {
        let _ = fs::remove_file(file(folder, other));
    }
    for old in list(folder).into_iter().skip(KEPT) {
        let _ = fs::remove_file(file(folder, old));
    }
    sweep(folder);
    true
}

/// Retire les icônes dont plus aucune copie ne parle.
fn sweep(folder: &Path) {
    let used: HashSet<String> = list(folder)
        .into_iter()
        .filter_map(|at| open(folder, at))
        .flat_map(|session| session.tabs)
        .filter_map(|tab| Some(tab.icon?.rsplit('/').next()?.to_string()))
        .collect();
    let Ok(entries) = fs::read_dir(folder.join("icons")) else { return };
    for entry in entries.flatten() {
        if entry.file_name().to_str().is_none_or(|name| !used.contains(name)) {
            let _ = fs::remove_file(entry.path());
        }
    }
}

/// Une page retirée de l'historique n'est plus dans aucune copie. Un onglet
/// épinglé, lui, y reste, sur sa page d'accueil.
fn forget_page(folder: &Path, url: &str) {
    let mut changed = false;
    for at in list(folder) {
        let Some(mut session) = open(folder, at) else { continue };
        if !session.tabs.iter().any(|tab| tab.url == url) {
            continue;
        }
        session.tabs.retain_mut(|tab| {
            if tab.url != url {
                return true;
            }
            if tab.kind == Kind::Normal || tab.home.is_empty() || tab.home == url {
                return false;
            }
            tab.url = tab.home.clone();
            tab.title.clear();
            true
        });
        // (si elle ne peut pas être récrite, mieux vaut la perdre)
        if session.tabs.is_empty() || !put(folder, at, &session) {
            let _ = fs::remove_file(file(folder, at));
        }
        changed = true;
    }
    if changed {
        sweep(folder);
    }
}

/// Retire les copies faites depuis cet instant (aucun : toutes).
fn forget_since(folder: &Path, since: Option<u64>) {
    for at in list(folder).into_iter().filter(|at| since.is_none_or(|since| *at >= since)) {
        let _ = fs::remove_file(file(folder, at));
    }
    sweep(folder);
}

/// Le nom d'un jour, court : « Hier soir », « Lundi », « 3 décembre ».
pub(super) fn short_label(at: u64, today: i64, french: bool, offset: &dyn Fn(u64) -> i64) -> String {
    let day = day_number(at, offset);
    let hour = (at as i64 + offset(at)).rem_euclid(86_400) / 3600;
    match today - day {
        1 if hour >= 18 => if french { "Hier soir" } else { "Last night" }.to_string(),
        0 | 1 => day_label(day, today, french),
        2..=6 => {
            let weekday = (day + 4).rem_euclid(7) as usize;
            let name = if french { DAYS_FR[weekday] } else { DAYS_EN[weekday] };
            name[..1].to_uppercase() + &name[1..]
        }
        _ => {
            let (_, month, number) = crate::downloads::civil(day.max(0) as u64);
            let month = (month as usize).saturating_sub(1).min(11);
            if french { format!("{number} {}", MONTHS_FR[month]) } else { format!("{} {number}", MONTHS_EN[month]) }
        }
    }
}

// ---------- le fil des copies ----------

type Job = Box<dyn FnOnce() + Send>;

/// Un seul fil écrit et efface, dans l'ordre demandé : une copie en route ne
/// peut pas revenir après un effacement.
fn run(job: Job) {
    static WORKER: Mutex<Option<mpsc::Sender<Job>>> = Mutex::new(None);
    let mut worker = WORKER.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let sender = worker.get_or_insert_with(|| {
        let (sender, jobs) = mpsc::channel::<Job>();
        std::thread::spawn(move || jobs.into_iter().for_each(|job| job()));
        sender
    });
    let _ = sender.send(job);
}

/// Attend que tout ce qui a été demandé soit fait.
pub(super) fn flush() {
    let (done, wait) = mpsc::channel();
    run(Box::new(move || {
        let _ = done.send(());
    }));
    let _ = wait.recv();
}

fn keep(at: u64, session: Session) {
    run(Box::new(move || {
        let count = session.tabs.len();
        if archive(&folder(), &data_dir(), at, session, &local_offset_at) {
            mark(&format!("remonter le temps : une journée gardée ({count} onglets)"));
        }
    }));
}

/// Au démarrage : la session telle qu'elle a été laissée un autre jour.
pub(crate) fn past_start(session: &Session) {
    let left = fs::metadata(data_dir().join("session.json")).and_then(|file| file.modified()).ok();
    let Some(at) = left.and_then(|time| Some(time.duration_since(UNIX_EPOCH).ok()?.as_secs())) else { return };
    if day_number(at, &local_offset_at) < day_number(now(), &local_offset_at) {
        keep(at, session.clone());
    }
}

/// La dernière copie lisible, sans les favoris, qui ont leur propre fichier :
/// quand la session et sa copie de secours sont toutes les deux abîmées.
pub(crate) fn past_rescue() -> Option<Session> {
    let session = rescue();
    RESCUED.store(session.is_some(), std::sync::atomic::Ordering::Relaxed);
    session
}

/// Les onglets de ce démarrage viennent-ils d'un jour gardé ?
pub(super) fn rescued() -> bool {
    RESCUED.load(std::sync::atomic::Ordering::Relaxed)
}

static RESCUED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn rescue() -> Option<Session> {
    let folder = folder();
    let mut session = list(&folder).into_iter().find_map(|at| open(&folder, at))?;
    session.tabs.retain(|tab| tab.kind != Kind::Pinned || tab.folder.is_empty());
    session.folders.retain(|folder| folder.kind != Kind::Pinned);
    Some(session)
}

/// Les jours où l'on peut revenir, le plus récent d'abord. Jamais aujourd'hui.
pub(super) fn days() -> Vec<u64> {
    let today = day_number(now(), &local_offset_at);
    list(&folder()).into_iter().filter(|at| day_number(*at, &local_offset_at) < today).collect()
}

pub(super) fn read(at: u64) -> Option<Session> {
    open(&folder(), at)
}

impl Browser {
    /// À chaque sauvegarde : le premier changement d'un nouveau jour garde
    /// d'abord comment c'était juste avant lui.
    pub(super) fn past_note(&mut self, session: Session) {
        let at = now();
        if let Some((before, last)) = self.past_last.replace((at, session))
            && day_number(before, &local_offset_at) < day_number(at, &local_offset_at)
        {
            keep(before, last);
        }
    }

    pub(super) fn past_forget_page(&self, url: &str) {
        if !self.private {
            let url = url.to_string();
            run(Box::new(move || forget_page(&folder(), &url)));
        }
    }

    pub(super) fn past_forget_since(&self, since: Option<u64>) {
        if !self.private {
            run(Box::new(move || forget_since(&folder(), since)));
            flush();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::SavedTab;

    const DAY: u64 = 86_400;

    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            let data = std::env::temp_dir().join(format!("vela-past-test-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&data);
            fs::create_dir_all(data.join("icons")).unwrap();
            Self(data)
        }

        fn past(&self) -> PathBuf {
            self.0.join("past")
        }

        fn icons(&self) -> usize {
            fs::read_dir(self.past().join("icons")).map_or(0, |entries| entries.count())
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn utc(_: u64) -> i64 {
        0
    }

    fn tab(id: u64, kind: Kind, home: &str, url: &str) -> SavedTab {
        serde_json::from_value(serde_json::json!({
            "id": id, "space": "vela", "kind": kind, "title": url, "url": url, "home": home,
        }))
        .unwrap()
    }

    fn session(urls: &[&str]) -> Session {
        let tabs = urls.iter().enumerate().map(|(index, url)| tab(index as u64 + 1, Kind::Normal, url, url)).collect();
        Session { tabs, ..Session::default() }
    }

    #[test]
    fn one_copy_a_day_the_last_one_wins() {
        let data = Folder::new("day");
        let past = data.past();
        assert!(archive(&past, &data.0, 10 * DAY + 100, session(&["https://a.fr"]), &utc));
        assert!(archive(&past, &data.0, 10 * DAY + 900, session(&["https://b.fr"]), &utc));
        assert!(archive(&past, &data.0, 11 * DAY + 5, session(&["https://c.fr"]), &utc));
        assert_eq!(list(&past), [11 * DAY + 5, 10 * DAY + 900]);
        assert_eq!(open(&past, 10 * DAY + 900).unwrap().tabs[0].url, "https://b.fr");
        // (minuit d'ici, pas celui de Greenwich)
        assert!(archive(&past, &data.0, 12 * DAY - 60, session(&["https://d.fr"]), &|_| 7200));
        assert_eq!(list(&past).len(), 3);
    }

    #[test]
    fn an_empty_session_is_not_worth_a_copy() {
        let data = Folder::new("empty");
        assert!(!archive(&data.past(), &data.0, DAY, session(&[]), &utc));
        assert!(list(&data.past()).is_empty());
    }

    #[test]
    fn only_the_last_days_are_kept_with_their_icons() {
        let data = Folder::new("prune");
        for day in 1..=20 {
            fs::write(data.0.join("icons/tab-1.png"), format!("icône {day}")).unwrap();
            let mut session = session(&["https://a.fr"]);
            session.tabs[0].icon = Some("icons/tab-1.png".into());
            assert!(archive(&data.past(), &data.0, day * DAY, session, &utc));
        }
        assert_eq!(list(&data.past()).len(), KEPT);
        assert_eq!(list(&data.past())[0], 20 * DAY);
        assert_eq!(data.icons(), KEPT);
        // L'icône gardée est celle de ce jour-là, pas la dernière de l'onglet.
        let icon = open(&data.past(), 15 * DAY).unwrap().tabs[0].icon.clone().unwrap();
        assert_eq!(fs::read_to_string(data.0.join(icon)).unwrap(), "icône 15");
    }

    #[test]
    fn a_damaged_copy_does_not_count() {
        let data = Folder::new("damaged");
        let past = data.past();
        archive(&past, &data.0, 3 * DAY, session(&["https://a.fr"]), &utc);
        fs::write(file(&past, 4 * DAY), b"{\"at\": 34").unwrap();
        fs::write(past.join("autre.json"), b"{}").unwrap();
        assert_eq!(list(&past), [4 * DAY, 3 * DAY]);
        assert!(open(&past, 4 * DAY).is_none());
        assert!(open(&past, 3 * DAY).is_some());
    }

    #[test]
    fn a_forgotten_page_leaves_every_copy() {
        let data = Folder::new("page");
        let past = data.past();
        archive(&past, &data.0, DAY, session(&["https://a.fr", "https://secret.fr"]), &utc);
        archive(&past, &data.0, 2 * DAY, session(&["https://secret.fr"]), &utc);
        let mut pinned = session(&["https://a.fr"]);
        pinned.tabs.push(tab(9, Kind::Pinned, "https://mail.fr", "https://secret.fr"));
        archive(&past, &data.0, 3 * DAY, pinned, &utc);
        forget_page(&past, "https://secret.fr");
        assert_eq!(list(&past), [3 * DAY, DAY]);
        for at in list(&past) {
            assert!(!fs::read_to_string(file(&past, at)).unwrap().contains("secret"));
        }
        assert_eq!(open(&past, 3 * DAY).unwrap().tabs[1].url, "https://mail.fr");
    }

    #[test]
    fn a_forgotten_period_takes_its_copies() {
        let data = Folder::new("since");
        for day in 1..=4 {
            archive(&data.past(), &data.0, day * DAY, session(&["https://a.fr"]), &utc);
        }
        forget_since(&data.past(), Some(3 * DAY));
        assert_eq!(list(&data.past()), [2 * DAY, DAY]);
        forget_since(&data.past(), None);
        assert!(list(&data.past()).is_empty());
    }

    #[test]
    fn days_have_short_names() {
        // Le jour 20 000 : jeudi 3 octobre 2024... compté depuis un jeudi.
        let today = 20_000i64;
        let at = |ago: u64, hour: u64| (today as u64 - ago) * DAY + hour * 3600;
        let label = |time| short_label(time, today, true, &utc);
        assert_eq!(label(at(1, 23)), "Hier soir");
        assert_eq!(label(at(1, 11)), "Hier");
        let weekday = DAYS_FR[((today - 3 + 4).rem_euclid(7)) as usize];
        assert_eq!(label(at(3, 9)).to_lowercase(), weekday);
        assert!(label(at(3, 9)).starts_with(|first: char| first.is_uppercase()));
        assert!(label(at(9, 9)).split(' ').next().unwrap().parse::<u32>().is_ok());
        assert_eq!(short_label(at(1, 20), today, false, &utc), "Last night");
    }
}
