//! L'intelligence locale de Vela : un petit modèle de plongements multilingue
//! (potion-multilingual-128M de Minish, licence MIT, réduit à 4 bits par valeur),
//! qui tourne sur le processeur, sans carte graphique, sans compte ni clé. Rien
//! de ce qu'il lit ne quitte l'ordinateur.
//!
//! Le programme ne le contient pas : le fichier (72 Mo) se télécharge une fois,
//! sur accord, son empreinte SHA-256 est vérifiée avant tout usage, une coupure
//! reprend où elle s'est produite, et il peut être supprimé. La mémoire prise
//! pendant l'usage (une dizaine de Mo) est rendue après une minute et demie de repos.
//!
//! Pour s'en servir d'ailleurs : `ready()`, puis `embed()` hors du fil de
//! l'interface. Les vecteurs sont de norme 1 et de dimension [`DIM`] : leur
//! produit scalaire est la ressemblance de deux textes, d'une langue à l'autre.

// (interface prête pour le rangement et la recherche, pas encore branchés)
#![allow(dead_code)]

mod model;

use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};

use crate::dev::t;

/// La dimension des vecteurs de [`embed`].
pub const DIM: usize = model::DIM;

/// Le fichier du modèle, publié une fois pour toutes sous ce nom.
pub const MODEL_FILE: &str = "vela-brain-1.bin";
pub const MODEL_URL: &str = "https://github.com/sachag1/vela/releases/download/model-1/vela-brain-1.bin";
pub const MODEL_BYTES: u64 = 75_904_832;
pub const MODEL_SHA256: &str = "a63b1d5a61541389060c8e074c897419860b3584e4cadf0e8e6eea67e5db742b";

/// Le repos après lequel la mémoire du modèle est rendue.
const IDLE: Duration = Duration::from_secs(90);
/// Au-delà de ce silence, le serveur ne répond plus.
const SILENCE: Duration = Duration::from_secs(30);
/// Les essais de suite qui n'apportent rien avant d'abandonner.
const ATTEMPTS: u32 = 4;

/// Où en est le modèle sur cet ordinateur.
#[derive(Clone, Debug, PartialEq)]
pub enum State {
    Absent,
    /// En cours de téléchargement : octets reçus.
    Fetching(u64),
    /// Tout est là, l'empreinte est en cours de vérification.
    Checking,
    Ready,
    /// Le dernier téléchargement a échoué (le texte dit pourquoi).
    Failed(String),
}

#[derive(Default)]
struct Work {
    running: bool,
    done: u64,
    checking: bool,
    error: Option<String>,
    /// Le fichier vérifié est là (rien : pas encore regardé).
    present: Option<bool>,
    loaded: Option<(Arc<model::Model>, Instant)>,
    watched: bool,
}

static WORK: Mutex<Option<Work>> = Mutex::new(None);
static STOP: AtomicBool = AtomicBool::new(false);

fn work<R>(change: impl FnOnce(&mut Work) -> R) -> R {
    let mut guard = WORK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    change(guard.get_or_insert_with(Work::default))
}

fn folder() -> PathBuf {
    crate::store::data_dir().join("brain")
}

fn file() -> PathBuf {
    folder().join(MODEL_FILE)
}

fn part() -> PathBuf {
    folder().join(format!("{MODEL_FILE}.part"))
}

fn address() -> String {
    crate::dev::var("VELA_BRAIN_URL").unwrap_or_else(|| MODEL_URL.to_string())
}

/// Le modèle est sur le disque, vérifié, prêt à servir.
pub fn ready() -> bool {
    work(|work| {
        // (seul un fichier vérifié porte ce nom : la taille suffit ensuite)
        *work.present.get_or_insert_with(|| fs::metadata(file()).is_ok_and(|meta| meta.len() == MODEL_BYTES))
    })
}

pub fn state() -> State {
    if ready() {
        return State::Ready;
    }
    work(|work| match (&work.error, work.running, work.checking) {
        (_, true, true) => State::Checking,
        (_, true, false) => State::Fetching(work.done),
        (Some(error), ..) => State::Failed(error.clone()),
        _ => State::Absent,
    })
}

/// Le poids du modèle, à annoncer avant de le télécharger.
pub fn size_label() -> String {
    format!("{} {}", MODEL_BYTES / (1024 * 1024), t("Mo", "MB"))
}

/// Lance le téléchargement (ou le reprend), sur son propre fil. Sans effet s'il
/// est en cours ou si le modèle est déjà là. À n'appeler que sur accord.
pub fn fetch() {
    if ready() || work(|work| std::mem::replace(&mut work.running, true)) {
        return;
    }
    STOP.store(false, Ordering::Relaxed);
    work(|work| {
        work.error = None;
        work.checking = false;
        work.done = fs::metadata(part()).map_or(0, |meta| meta.len());
    });
    std::thread::spawn(|| {
        let _ = fs::create_dir_all(folder());
        let outcome = download(&address(), &part(), &file(), MODEL_BYTES, MODEL_SHA256, SILENCE, Duration::from_secs(2), &STOP, &|stage| {
            work(|work| match stage {
                Stage::Received(done) => work.done = done,
                Stage::Checking => work.checking = true,
            });
        });
        work(|work| {
            work.running = false;
            work.checking = false;
            work.present = Some(outcome.is_ok());
            work.error = outcome.err().filter(|_| !STOP.load(Ordering::Relaxed));
        });
    });
}

/// Arrête le téléchargement ; ce qui est reçu est gardé pour une reprise.
pub fn cancel() {
    STOP.store(true, Ordering::Relaxed);
}

/// Supprime le modèle et ce qui en était déjà téléchargé.
pub fn remove() {
    cancel();
    work(|work| {
        work.loaded = None;
        work.present = Some(false);
        work.error = None;
    });
    let _ = fs::remove_file(file());
    let _ = fs::remove_file(part());
}

/// Le modèle chargé, tant qu'on s'en sert.
fn loaded() -> Option<Arc<model::Model>> {
    if !ready() {
        return None;
    }
    let (model, watch) = work(|work| {
        if work.loaded.is_none() {
            match model::Model::open(&file()) {
                Ok(model) => work.loaded = Some((Arc::new(model), Instant::now())),
                // Un fichier abîmé : à retélécharger.
                Err(_) => work.present = Some(false),
            }
        }
        let model = work.loaded.as_mut().map(|(model, used)| {
            *used = Instant::now();
            model.clone()
        });
        (model, model_watch(work))
    });
    if watch {
        std::thread::spawn(|| loop {
            std::thread::sleep(IDLE / 4);
            let over = work(|work| {
                if work.loaded.as_ref().is_none_or(|(_, used)| used.elapsed() >= IDLE) {
                    work.loaded = None;
                    work.watched = false;
                }
                !work.watched
            });
            if over {
                break;
            }
        });
    }
    model
}

/// Faut-il lancer le fil qui rendra la mémoire ?
fn model_watch(work: &mut Work) -> bool {
    work.loaded.is_some() && !std::mem::replace(&mut work.watched, true)
}

/// Les vecteurs de ces textes, de norme 1 (tout à zéro pour un texte vide), ou
/// rien si le modèle n'est pas là. Bloquant (de l'ordre de 0,1 ms par texte
/// court) : à appeler hors du fil de l'interface.
pub fn embed(texts: &[String]) -> Option<Vec<Vec<f32>>> {
    let model = loaded()?;
    let vectors: Option<Vec<Vec<f32>>> = texts.iter().map(|text| model.embed(text).ok()).collect();
    work(|work| {
        if let Some((_, used)) = work.loaded.as_mut() {
            *used = Instant::now();
        }
    });
    vectors
}

enum Stage {
    Received(u64),
    Checking,
}

/// Télécharge `url` dans `part`, en reprenant ce qui s'y trouve déjà, puis ne
/// lui donne son nom définitif que si la taille et l'empreinte sont les bonnes.
#[allow(clippy::too_many_arguments)]
fn download(
    url: &str,
    part: &Path,
    target: &Path,
    size: u64,
    sha256: &str,
    silence: Duration,
    pause: Duration,
    stop: &AtomicBool,
    report: &dyn Fn(Stage),
) -> Result<(), String> {
    let agent = ureq::AgentBuilder::new().timeout_connect(silence).timeout_read(silence).user_agent("vela-browser").build();
    let stopped = || t("téléchargement arrêté", "download stopped").to_string();
    let mut failures = 0;
    loop {
        let before = fs::metadata(part).map_or(0, |meta| meta.len());
        if before > size {
            let _ = fs::remove_file(part);
            continue;
        }
        if before == size {
            break;
        }
        let error = match download_rest(&agent, url, part, before, size, stop, report) {
            Ok(()) => continue,
            Err(error) => error,
        };
        if stop.load(Ordering::Relaxed) {
            return Err(stopped());
        }
        let after = fs::metadata(part).map_or(0, |meta| meta.len());
        failures = if after > before { 1 } else { failures + 1 };
        if failures >= ATTEMPTS {
            return Err(error);
        }
        std::thread::sleep(pause);
    }
    report(Stage::Checking);
    let mut hash = Sha256::new();
    let mut source = File::open(part).map_err(|error| error.to_string())?;
    let mut piece = vec![0; 1 << 20];
    loop {
        match source.read(&mut piece) {
            Ok(0) => break,
            Ok(read) => hash.update(&piece[..read]),
            Err(error) => return Err(error.to_string()),
        }
    }
    drop(source);
    if format!("{:x}", hash.finalize()) != sha256 {
        // Pas le bon fichier : rien n'en est gardé.
        let _ = fs::remove_file(part);
        return Err(t("le fichier reçu n'est pas le bon (empreinte différente)", "the file received is not the right one (checksum mismatch)").into());
    }
    let _ = fs::remove_file(target);
    fs::rename(part, target).map_err(|error| error.to_string())
}

/// La suite du fichier, écrite à la fin de `part`.
fn download_rest(agent: &ureq::Agent, url: &str, part: &Path, have: u64, size: u64, stop: &AtomicBool, report: &dyn Fn(Stage)) -> Result<(), String> {
    let mut request = agent.get(url);
    if have > 0 {
        request = request.set("Range", &format!("bytes={have}-"));
    }
    let response = match request.call() {
        Ok(response) => response,
        Err(error) => {
            // Une reprise refusée : l'essai suivant repart du début.
            if matches!(error, ureq::Error::Status(416, _)) {
                let _ = fs::remove_file(part);
            }
            return Err(match error {
                ureq::Error::Status(code, _) => format!("{} (HTTP {code})", t("le serveur a refusé", "the server refused")),
                other => other.to_string(),
            });
        }
    };
    // Le serveur a ignoré la reprise et renvoie tout.
    let resumed = have > 0 && response.status() == 206;
    let mut out = OpenOptions::new().create(true).write(true).append(resumed).truncate(!resumed).open(part).map_err(|error| error.to_string())?;
    let mut done = if resumed { have } else { 0 };
    let mut body = response.into_reader();
    let mut piece = vec![0; 64 * 1024];
    loop {
        if stop.load(Ordering::Relaxed) {
            return Err(String::new());
        }
        match body.read(&mut piece) {
            Ok(0) => break,
            Ok(read) => {
                out.write_all(&piece[..read]).map_err(|error| error.to_string())?;
                done += read as u64;
                report(Stage::Received(done));
            }
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error.to_string()),
        }
        if done > size {
            drop(out);
            let _ = fs::remove_file(part);
            return Err(t("fichier trop volumineux", "file too large").into());
        }
    }
    if done < size {
        return Err(t("téléchargement interrompu", "download interrupted").into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Un serveur d'essai : à chaque demande, `answer` reçoit l'octet de départ
    /// et rend le morceau à envoyer, puis la connexion se ferme.
    fn serve(content: Vec<u8>, answer: impl Fn(usize) -> std::ops::Range<usize> + Send + 'static) -> String {
        use std::io::{BufRead, BufReader};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}/model.bin", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let mut start = None;
                for line in BufReader::new(stream.try_clone().unwrap()).lines() {
                    let line = line.unwrap().to_lowercase();
                    if line.is_empty() {
                        break;
                    }
                    if let Some(from) = line.strip_prefix("range: bytes=") {
                        start = from.trim_end_matches('-').parse::<usize>().ok();
                    }
                }
                let from = start.unwrap_or(0);
                let status = if start.is_some() { "206 Partial Content" } else { "200 OK" };
                let _ = write!(stream, "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", content.len() - from);
                let _ = stream.write_all(&content[answer(from)]);
            }
        });
        address
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("vela-brain-test-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn content() -> Vec<u8> {
        (0..5000u32).map(|at| (at * 7 % 251) as u8).collect()
    }

    fn get(url: &str, dir: &Path, sha256: &str) -> Result<(), String> {
        let stop = AtomicBool::new(false);
        download(url, &dir.join("m.part"), &dir.join("m.bin"), 5000, sha256, Duration::from_millis(500), Duration::from_millis(1), &stop, &|_| {})
    }

    #[test]
    fn a_cut_download_resumes_and_is_kept_only_once_checked() {
        let dir = scratch("resume");
        let sha256 = format!("{:x}", Sha256::digest(content()));
        // Sept cents octets à la fois : plus de coupures que d'essais permis sans progrès.
        let url = serve(content(), |from| from..(from + 700).min(5000));
        assert_eq!(get(&url, &dir, &sha256), Ok(()));
        assert_eq!(fs::read(dir.join("m.bin")).unwrap(), content());
        assert!(!dir.join("m.part").exists());
    }

    #[test]
    fn what_was_received_before_a_restart_is_not_asked_again() {
        let dir = scratch("restart");
        fs::write(dir.join("m.part"), &content()[..3000]).unwrap();
        let sha256 = format!("{:x}", Sha256::digest(content()));
        // Ce serveur refuse de servir le début : seule une reprise aboutit.
        let url = serve(content(), |from| if from >= 3000 { from..5000 } else { 0..0 });
        assert_eq!(get(&url, &dir, &sha256), Ok(()));
        assert_eq!(fs::read(dir.join("m.bin")).unwrap(), content());
    }

    #[test]
    fn a_wrong_file_is_refused_and_nothing_of_it_stays() {
        let dir = scratch("wrong");
        let url = serve(content(), |from| from..5000);
        let error = get(&url, &dir, &"0".repeat(64)).unwrap_err();
        assert!(error.contains("checksum") || error.contains("empreinte"), "{error}");
        assert!(!dir.join("m.bin").exists() && !dir.join("m.part").exists());
    }

    #[test]
    fn a_dead_server_is_an_error_not_a_wait() {
        let dir = scratch("dead");
        let url = serve(content(), |_| 0..0);
        assert!(get(&url, &dir, &"0".repeat(64)).is_err());
        assert!(!dir.join("m.bin").exists());
    }

    #[test]
    fn the_address_is_a_release_of_the_repository() {
        assert!(MODEL_URL.starts_with("https://github.com/sachag1/vela/releases/download/model-1/"));
        assert!(MODEL_URL.ends_with(MODEL_FILE));
        assert_eq!(MODEL_SHA256.len(), 64);
    }
}
