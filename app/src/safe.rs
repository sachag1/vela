//! Les fichiers qu'on ne peut pas se permettre de perdre : la session, les
//! réglages, les favoris, l'historique.
//!
//! Un fichier JSON garde à côté de lui sa version précédente (`.bak`). Un fichier
//! abîmé (coupure de courant, disque plein) est mis de côté (`.bad`) et sa
//! copie reprise, au lieu de repartir de zéro et d'écraser ce qui restait.
//! L'écriture va jusqu'au disque, sur un fil à part : l'interface ne
//! l'attend jamais. Ce qui n'a pas pu être écrit (disque plein) est gardé et
//! retenté (`retry`).

use std::{
    fs,
    io::{ErrorKind, Write},
    path::{Path, PathBuf},
    sync::{Condvar, Mutex, MutexGuard, OnceLock},
    time::Duration,
};

use serde::de::DeserializeOwned;
use vela_shell::trace::mark;

/// Dans quel état un fichier a été trouvé.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Found {
    /// Il n'y en avait pas : une première installation.
    Nothing,
    Healthy,
    /// Abîmé ou disparu, repris de sa copie.
    Restored,
    /// Abîmé, et sa copie aussi : on repart de zéro.
    Lost,
}

/// Les fichiers trouvés abîmés depuis le lancement.
static DAMAGED: Mutex<Vec<(String, Found)>> = Mutex::new(Vec::new());

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// L'état de ce fichier à la première lecture, s'il était abîmé.
pub fn damage(name: &str) -> Option<Found> {
    locked(&DAMAGED).iter().find(|(file, _)| file == name).map(|(_, found)| *found)
}

fn beside(file: &Path, suffix: &str) -> PathBuf {
    let mut name = file.file_name().map(|name| name.to_os_string()).unwrap_or_default();
    name.push(suffix);
    file.with_file_name(name)
}

/// Le contenu, s'il y en a un. Un antivirus peut tenir le fichier un instant :
/// on insiste avant de le croire illisible.
pub fn contents(file: &Path) -> std::io::Result<Option<Vec<u8>>> {
    let mut tries = 0;
    loop {
        match fs::read(file) {
            Ok(bytes) => return Ok(Some(bytes)),
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
            Err(error) if tries >= 5 => return Err(error),
            Err(_) => {
                tries += 1;
                std::thread::sleep(Duration::from_millis(40));
            }
        }
    }
}

/// Lit un fichier gardé par `keep`, ou sa copie s'il est abîmé.
pub fn read<T: DeserializeOwned>(file: &Path) -> (Option<T>, Found) {
    flush();
    let main = contents(file);
    if let Ok(Some(bytes)) = &main
        && let Ok(value) = serde_json::from_slice(bytes)
    {
        return (Some(value), Found::Healthy);
    }
    let backup = contents(&beside(file, ".bak"))
        .ok()
        .flatten()
        .and_then(|bytes| Some((serde_json::from_slice(&bytes).ok()?, bytes)));
    if matches!(main, Ok(None)) && backup.is_none() {
        return (None, Found::Nothing);
    }
    // (gardé à côté : c'est peut-être encore réparable à la main)
    if !matches!(main, Ok(None)) {
        let _ = fs::rename(file, beside(file, ".bad"));
    }
    let (value, found) = match backup {
        Some((value, bytes)) => {
            write(file, &bytes);
            (Some(value), Found::Restored)
        }
        None => (None, Found::Lost),
    };
    let name = file.file_name().map(|name| name.to_string_lossy().to_string()).unwrap_or_default();
    mark(&format!("{name} abîmé : {}", if found == Found::Restored { "copie précédente reprise" } else { "aucune copie saine" }));
    locked(&DAMAGED).push((name, found));
    (value, found)
}

/// Écrit tout de suite et jusqu'au disque, à côté puis renommé : jamais de
/// fichier à moitié écrit.
pub fn write(file: &Path, bytes: &[u8]) -> bool {
    if let Some(folder) = file.parent() {
        let _ = fs::create_dir_all(folder);
    }
    let temporary = beside(file, ".tmp");
    let written = fs::File::create(&temporary).and_then(|mut out| {
        out.write_all(bytes)?;
        out.sync_all()
    });
    let done = written.is_ok() && fs::rename(&temporary, file).is_ok();
    if !done {
        let _ = fs::remove_file(&temporary);
    }
    done
}

/// Écrit en gardant la version précédente à côté.
fn replace(file: &Path, bytes: &[u8]) -> bool {
    if let Ok(before) = fs::read(file) {
        if before == bytes {
            return true;
        }
        // Une version abîmée depuis ne remplace pas la bonne copie.
        if serde_json::from_slice::<serde::de::IgnoredAny>(&before).is_ok() {
            let copy = beside(file, ".bak.tmp");
            let _ = fs::remove_file(&copy);
            if fs::hard_link(file, &copy).is_ok() || fs::copy(file, &copy).is_ok() {
                let _ = fs::rename(&copy, beside(file, ".bak"));
            }
        }
    }
    write(file, bytes)
}

/// Ce qu'il faut faire d'un fichier.
enum Job {
    /// Du JSON : la version précédente est gardée à côté.
    Json(Vec<u8>),
    /// Un texte simple, sans copie (une page oubliée ne doit pas y survivre).
    Text(Vec<u8>),
    Remove,
}

impl Job {
    fn run(&self, file: &Path) -> bool {
        match self {
            Job::Json(bytes) => replace(file, bytes),
            Job::Text(bytes) => write(file, bytes),
            Job::Remove => match fs::remove_file(file) {
                Err(error) => error.kind() == ErrorKind::NotFound,
                Ok(()) => true,
            },
        }
    }
}

/// Faits dans l'ordre des demandes : la liste des favoris et leur rangement
/// comptent dessus (voir `favorites`).
#[derive(Default)]
struct Queue {
    waiting: Vec<(PathBuf, Job)>,
    /// Ce qui n'a pas pu être écrit.
    failed: Vec<(PathBuf, Job)>,
    writing: bool,
}

static QUEUE: Mutex<Queue> = Mutex::new(Queue { waiting: Vec::new(), failed: Vec::new(), writing: false });
static MOVED: Condvar = Condvar::new();

/// Confie un fichier JSON au fil d'écriture. Deux demandes rapprochées pour le
/// même fichier n'en font qu'une.
pub fn keep(file: PathBuf, bytes: Vec<u8>) {
    ask(file, Job::Json(bytes));
}

/// Confie un fichier texte au fil d'écriture.
pub fn keep_text(file: PathBuf, text: String) {
    ask(file, Job::Text(text.into_bytes()));
}

/// Fait supprimer ce fichier, après ce qui était déjà demandé pour lui.
pub fn remove(file: PathBuf) {
    ask(file, Job::Remove);
}

fn ask(file: PathBuf, job: Job) {
    static WRITER: OnceLock<()> = OnceLock::new();
    {
        let mut queue = locked(&QUEUE);
        queue.waiting.retain(|(known, _)| *known != file);
        queue.failed.retain(|(known, _)| *known != file);
        queue.waiting.push((file, job));
    }
    WRITER.get_or_init(|| {
        std::thread::spawn(|| {
            let mut queue = locked(&QUEUE);
            loop {
                if queue.waiting.is_empty() {
                    queue = MOVED.wait(queue).unwrap_or_else(|poisoned| poisoned.into_inner());
                    continue;
                }
                let (file, job) = queue.waiting.remove(0);
                queue.writing = true;
                drop(queue);
                let done = job.run(&file);
                queue = locked(&QUEUE);
                queue.writing = false;
                // (une demande plus récente pour ce fichier l'emporte)
                if !done && !queue.waiting.iter().any(|(known, _)| *known == file) {
                    mark(&format!("ECHEC écriture : {}", file.display()));
                    queue.failed.push((file, job));
                }
                MOVED.notify_all();
            }
        });
    });
    MOVED.notify_all();
}

/// Retente ce qui n'a pas pu être écrit.
pub fn retry() {
    let mut queue = locked(&QUEUE);
    if !queue.failed.is_empty() {
        let again = std::mem::take(&mut queue.failed);
        queue.waiting.extend(again);
        MOVED.notify_all();
    }
}

/// Quelque chose attend encore d'être écrit, après un échec.
pub fn failing() -> bool {
    !locked(&QUEUE).failed.is_empty()
}

/// Attend que tout ce qui a été confié soit sur le disque (avant de fermer),
/// ou ait échoué.
pub fn flush() {
    let mut queue = locked(&QUEUE);
    while queue.writing || !queue.waiting.is_empty() {
        queue = MOVED.wait(queue).unwrap_or_else(|poisoned| poisoned.into_inner());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            let folder = std::env::temp_dir().join(format!("vela-safe-test-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&folder);
            fs::create_dir_all(&folder).unwrap();
            Self(folder)
        }

        fn file(&self) -> PathBuf {
            self.0.join("session.json")
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn store(file: &Path, value: &Value) {
        keep(file.to_path_buf(), serde_json::to_vec(value).unwrap());
        flush();
    }

    #[test]
    fn nothing_yet() {
        let folder = Folder::new("nothing");
        assert_eq!(read::<Value>(&folder.file()), (None, Found::Nothing));
    }

    #[test]
    fn a_healthy_file_is_read_as_is() {
        let folder = Folder::new("healthy");
        store(&folder.file(), &json!({"tabs": 1}));
        store(&folder.file(), &json!({"tabs": 2}));
        assert_eq!(read(&folder.file()), (Some(json!({"tabs": 2})), Found::Healthy));
        assert_eq!(fs::read(beside(&folder.file(), ".bak")).unwrap(), br#"{"tabs":1}"#);
    }

    #[test]
    fn a_damaged_file_comes_back_from_its_copy() {
        for damage in [&b"{\"tabs\":"[..], &[0; 40], b""] {
            let folder = Folder::new(&format!("damaged-{}", damage.len()));
            store(&folder.file(), &json!({"tabs": 1}));
            store(&folder.file(), &json!({"tabs": 2}));
            fs::write(folder.file(), damage).unwrap();
            assert_eq!(read(&folder.file()), (Some(json!({"tabs": 1})), Found::Restored));
            // Ce qui était abîmé est gardé à côté, et la suite repart saine.
            assert_eq!(fs::read(beside(&folder.file(), ".bad")).unwrap(), damage);
            assert_eq!(read(&folder.file()), (Some(json!({"tabs": 1})), Found::Healthy));
        }
    }

    #[test]
    fn a_vanished_file_comes_back_too() {
        let folder = Folder::new("vanished");
        store(&folder.file(), &json!({"tabs": 1}));
        store(&folder.file(), &json!({"tabs": 2}));
        fs::remove_file(folder.file()).unwrap();
        assert_eq!(read(&folder.file()), (Some(json!({"tabs": 1})), Found::Restored));
    }

    #[test]
    fn without_a_copy_the_damaged_file_is_set_aside() {
        let folder = Folder::new("lost");
        fs::write(folder.file(), b"{\"tabs\":").unwrap();
        assert_eq!(read::<Value>(&folder.file()), (None, Found::Lost));
        assert!(beside(&folder.file(), ".bad").exists());
    }

    #[test]
    fn a_file_damaged_while_running_does_not_replace_the_copy() {
        let folder = Folder::new("running");
        store(&folder.file(), &json!({"tabs": 1}));
        store(&folder.file(), &json!({"tabs": 2}));
        fs::write(folder.file(), b"{\"ta").unwrap();
        store(&folder.file(), &json!({"tabs": 3}));
        assert_eq!(fs::read(beside(&folder.file(), ".bak")).unwrap(), br#"{"tabs":1}"#);
        assert_eq!(read(&folder.file()), (Some(json!({"tabs": 3})), Found::Healthy));
    }

    #[test]
    fn what_could_not_be_written_is_kept_and_tried_again() {
        let folder = Folder::new("refused");
        let file = folder.0.join("list.tsv");
        fs::write(&file, "before").unwrap();
        // (un dossier à la place du fichier provisoire : l'écriture est
        // refusée, comme sur un disque plein)
        let obstacle = beside(&file, ".tmp");
        fs::create_dir(&obstacle).unwrap();
        keep_text(file.clone(), "after".into());
        flush();
        let refused = |file: &Path| locked(&QUEUE).failed.iter().any(|(known, _)| known == file);
        assert!(refused(&file) && failing());
        assert_eq!(fs::read_to_string(&file).unwrap(), "before", "the file in place is untouched");
        fs::remove_dir(&obstacle).unwrap();
        retry();
        flush();
        assert!(!refused(&file));
        assert_eq!(fs::read_to_string(&file).unwrap(), "after");
    }

    #[test]
    fn a_removal_wins_over_what_was_waiting() {
        let folder = Folder::new("removed");
        let file = folder.0.join("list.tsv");
        for _ in 0..20 {
            keep_text(file.clone(), "page".into());
            remove(file.clone());
        }
        flush();
        assert!(!file.exists());
    }
}
