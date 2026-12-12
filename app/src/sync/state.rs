//! Ce dont la synchronisation se souvient entre deux lancements
//! (`sync_state.json`) : la dernière version convenue de chaque document, ce
//! que l'utilisateur a fermé ici et pas encore dit au compte, et les
//! curseurs de l'historique. Tout est oublié à la déconnexion ou quand le
//! compte change.

use std::{collections::HashMap, fs};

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
    /// La date de la dernière ligne d'historique reçue.
    pub history_cursor: String,
    /// Les 5000 dernières pages sont parties vers ce compte.
    pub history_uploaded: bool,
    /// Le dernier effacement de l'historique du compte dont on a tenu compte.
    pub cleared_seen: String,
    /// L'historique du compte a déjà été lu une fois ici.
    pub history_read: bool,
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

    /// Écrit à côté puis renomme : jamais un fichier à moitié écrit.
    pub fn save(&self) {
        let Ok(text) = serde_json::to_string(self) else { return };
        let target = path();
        let temp = target.with_extension("json.tmp");
        if fs::write(&temp, text).is_ok() && fs::rename(&temp, &target).is_err() {
            let _ = fs::remove_file(&temp);
        }
    }

    pub fn forget() {
        let _ = fs::remove_file(path());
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
    fn old_file_loads() {
        let state: SyncState = serde_json::from_str(r#"{"user":"u"}"#).unwrap();
        assert!(state.open.base.is_none() && state.open.closed.is_empty());
    }
}
