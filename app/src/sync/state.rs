//! Ce dont la synchronisation se souvient entre deux lancements
//! (`sync_state.json`) : la dernière version convenue de chaque document, ce
//! que l'utilisateur a fermé ici et pas encore dit au compte, et les
//! curseurs de l'historique. Tout est oublié à la déconnexion ou quand le
//! compte change.

use std::{
    collections::HashMap,
    fs,
    sync::{mpsc, Mutex, OnceLock},
    time::Duration,
};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::open::Entry;
use crate::{account, store};

/// Un document : sa dernière version convenue, ce qui a été fermé ici depuis,
/// et sa date côté compte.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Doc<T> {
    pub base: Option<Vec<T>>,
    pub closed: Vec<String>,
    pub at: Option<String>,
}

impl<T> Default for Doc<T> {
    fn default() -> Self {
        Self { base: None, closed: Vec::new(), at: None }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct SyncState {
    /// Le compte auquel tout cela appartient.
    pub user: String,
    pub open: Doc<Entry>,
    /// Pour chaque onglet convenu, ce qui s'affiche ici (espace, adresse).
    pub shown: HashMap<String, (String, String)>,
    pub bookmarks: Doc<Value>,
    pub extensions: Doc<Value>,
    /// Les extensions du compte refusées sur ce PC : la question ne revient pas.
    pub declined: Vec<String>,
    /// Les réglages du document `settings` : la base est un seul objet.
    pub settings: Doc<Value>,
    /// Le rangement des favoris (document `folders`) : un seul objet aussi.
    pub folders: Doc<Value>,
    /// La date de la dernière ligne d'historique reçue.
    pub history_cursor: String,
    /// Les 5000 dernières pages sont parties vers ce compte.
    pub history_uploaded: bool,
    /// Le dernier effacement de l'historique du compte dont on a tenu compte.
    pub cleared_seen: String,
    /// L'historique du compte a déjà été lu une fois ici.
    pub history_read: bool,
    /// Les onglets venus du compte : les redirections qui suivent le
    /// chargement de leur page ne sont pas des changements d'ici, même après
    /// un redémarrage.
    pub from_sync: Vec<String>,
    /// L'effacement de l'historique est à confirmer au compte (hors ligne ou
    /// appel échoué) : refait avant tout envoi ou lecture de l'historique.
    pub clear_pending: bool,
    /// L'instant du clic sur « Effacer l'historique » (secondes, horloge d'ici) :
    /// le compte efface jusque-là, pas jusqu'à l'arrivée de la demande.
    #[serde(default)]
    pub clear_at: u64,
}

/// L'empreinte d'un compte (pas l'identifiant lui-même) : de quoi reconnaître
/// le dernier compte connecté sur cet ordinateur.
pub fn account_hash(user: &str) -> String {
    let mut hash: u64 = 0xcbf29ce484222325;
    for byte in user.bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("{hash:016x}")
}

fn last_account_path() -> std::path::PathBuf {
    store::data_dir().join("last_account")
}

/// L'empreinte du dernier compte qui a été relié à cet ordinateur. Elle reste
/// après la déconnexion.
pub fn last_account() -> Option<String> {
    fs::read_to_string(last_account_path()).ok().map(|text| text.trim().to_string()).filter(|text| !text.is_empty())
}

pub fn remember_account(user: &str) {
    let _ = fs::write(last_account_path(), account_hash(user));
}

/// Ce compte n'est pas celui qui était relié à cet ordinateur : ce qui est ici
/// n'a jamais été mêlé à lui.
pub fn is_other_account(user: &str) -> bool {
    last_account().is_some_and(|last| last != account_hash(user))
}

fn path() -> std::path::PathBuf {
    store::data_dir().join("sync_state.json")
}

impl SyncState {
    /// Ce qui est gardé pour `user` ; rien (état vide) si c'est un autre
    /// compte ou si le fichier est illisible.
    pub fn load(user: &str) -> Self {
        let saved = fs::read_to_string(path()).ok().and_then(|text| serde_json::from_str::<Self>(&text).ok());
        match saved {
            Some(state) if state.user == user => state,
            _ => Self { user: user.to_string(), ..Self::default() },
        }
    }

    /// Confie l'état au fil d'écriture : rien n'est écrit si le texte n'a pas
    /// changé, et les demandes rapprochées n'en font qu'une (écriture
    /// différée, à côté puis renommée : jamais un fichier à moitié écrit).
    pub fn save(&self) {
        let Ok(text) = serde_json::to_string(self) else { return };
        let mut last = LAST.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if last.as_deref() == Some(text.as_str()) {
            return;
        }
        *last = Some(text.clone());
        writer().send(Job::Write(text)).ok();
    }

    pub fn forget() {
        *LAST.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = None;
        writer().send(Job::Forget).ok();
    }
}

/// Le dernier texte confié au fil d'écriture.
static LAST: Mutex<Option<String>> = Mutex::new(None);

enum Job {
    Write(String),
    Forget,
}

/// Le temps de calme avant une écriture.
const SETTLE: Duration = Duration::from_millis(300);

fn writer() -> &'static mpsc::Sender<Job> {
    static WRITER: OnceLock<mpsc::Sender<Job>> = OnceLock::new();
    WRITER.get_or_init(|| {
        let (sender, receiver) = mpsc::channel::<Job>();
        std::thread::Builder::new()
            .name("vela-sync-state".into())
            .spawn(move || {
                while let Ok(mut job) = receiver.recv() {
                    // Seul le dernier compte : on attend le calme.
                    while let Ok(next) = receiver.recv_timeout(SETTLE) {
                        job = next;
                    }
                    match job {
                        Job::Write(text) => write_atomic(&path(), &text),
                        Job::Forget => {
                            let _ = fs::remove_file(path());
                        }
                    }
                }
            })
            .ok();
        sender
    })
}

/// Écrit à côté puis renomme.
pub fn write_atomic(target: &std::path::Path, text: &str) {
    let mut name = target.file_name().map(|name| name.to_os_string()).unwrap_or_default();
    name.push(".tmp");
    let temp = target.with_file_name(name);
    if fs::write(&temp, text).is_ok() && fs::rename(&temp, target).is_err() {
        let _ = fs::remove_file(&temp);
    }
}

/// Une identité d'onglet : 16 hexadécimaux tirés au hasard.
pub fn new_uid() -> String {
    account::random(8).iter().map(|byte| format!("{byte:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uid_shape() {
        let uid = new_uid();
        assert_eq!(uid.len(), 16);
        assert!(uid.bytes().all(|byte| byte.is_ascii_hexdigit()));
        assert_ne!(uid, new_uid());
    }

    #[test]
    fn account_hash_is_stable_and_hides_the_id() {
        assert_eq!(account_hash("abc"), account_hash("abc"));
        assert_ne!(account_hash("abc"), account_hash("abd"));
        assert!(!account_hash("abc").contains("abc"));
    }

    #[test]
    fn atomic_write_replaces_the_file() {
        let dir = std::env::temp_dir().join(format!("vela-state-{}", new_uid()));
        fs::create_dir_all(&dir).unwrap();
        let target = dir.join("x.tsv");
        write_atomic(&target, "one");
        write_atomic(&target, "two");
        assert_eq!(fs::read_to_string(&target).unwrap(), "two");
        assert!(!dir.join("x.tsv.tmp").exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn old_file_loads() {
        let state: SyncState = serde_json::from_str(r#"{"user":"u"}"#).unwrap();
        assert!(state.open.base.is_none() && state.open.closed.is_empty());
    }
}
