//! Le compte Vela, facultatif : se connecter (Google, GitHub ou un code reçu
//! par e-mail) pour retrouver ses espaces, ses onglets épinglés et ses
//! réglages sur ses autres ordinateurs.
//!
//! Le service est un projet Supabase ; tout son côté serveur tient dans
//! `backend/schema.sql`. Une ligne par compte, que seul ce compte peut lire.
//! L'historique, les cookies et les mots de passe ne sont jamais envoyés.
//!
//! Tout ce qui parle au réseau ici est bloquant : à appeler hors du fil de
//! l'interface.

use std::{fs, path::PathBuf, time::Duration};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use windows::{
    core::PCWSTR,
    Win32::{
        Foundation::{LocalFree, HLOCAL},
        Security::Cryptography::{
            BCryptGenRandom, CryptProtectData, CryptUnprotectData, BCRYPT_USE_SYSTEM_PREFERRED_RNG,
            CRYPT_INTEGER_BLOB,
        },
    },
};

use crate::store;

/// L'adresse du service et sa clé publique. Cette clé n'est pas un secret :
/// elle ne donne accès à rien sans connexion (voir `backend/schema.sql`).
const SERVICE: &str = "https://cdjgatonrsqmmzaouews.supabase.co";
const KEY: &str = "sb_publishable_V0Ad3TRPBzI6JKVhWeUK5A_RVRUF1Oo";

/// Où le service renvoie après une connexion Google ou GitHub. Cette adresse
/// n'existe pas : Vela arrête la navigation et en lit le code.
pub const REDIRECT: &str = "https://vela.localhost/signed-in";

const TIMEOUT: Duration = Duration::from_secs(20);

/// Les façons de se connecter que le service accepte aujourd'hui.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub struct Methods {
    pub google: bool,
    pub github: bool,
    pub email: bool,
}

impl Methods {
    pub fn any(self) -> bool {
        self.google || self.github || self.email
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Account {
    pub user: String,
    #[serde(default)]
    pub email: String,
    /// « google », « github », « email ».
    #[serde(default)]
    pub provider: String,
    access: String,
    refresh: String,
    /// Fin de validité du jeton d'accès, en secondes Unix.
    expires: u64,
    /// La date (du serveur) de la dernière version reçue ou envoyée.
    #[serde(default)]
    pub synced: String,
    /// Cette dernière version : ce qu'ici et le compte avaient en commun.
    #[serde(default)]
    pub base: Option<Value>,
}

/// Ce qu'une synchronisation a donné.
pub enum Outcome {
    /// Rien n'a changé, ni ici ni ailleurs.
    Same,
    /// Ce qui a changé ici a été envoyé.
    Sent,
    /// Un autre ordinateur a changé quelque chose : à appliquer ici.
    Received(Value),
}

// ---------- outils ----------

fn base64url(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let word = (u32::from(chunk[0]) << 16)
            | (u32::from(*chunk.get(1).unwrap_or(&0)) << 8)
            | u32::from(*chunk.get(2).unwrap_or(&0));
        for index in 0..=chunk.len() {
            out.push(ALPHABET[((word >> (18 - 6 * index)) & 63) as usize] as char);
        }
    }
    out
}

fn random(count: usize) -> Vec<u8> {
    let mut bytes = vec![0u8; count];
    // Sans hasard, le secret d'une connexion serait une suite de zéros :
    // mieux vaut s'arrêter que continuer.
    let status = unsafe { BCryptGenRandom(None, &mut bytes, BCRYPT_USE_SYSTEM_PREFERRED_RNG) };
    assert!(status.is_ok(), "le générateur aléatoire de Windows ne répond pas");
    bytes
}

/// Chiffre (ou déchiffre) pour le compte Windows courant : le fichier n'est
/// lisible que dans cette session Windows, sur cet ordinateur.
fn protect(data: &[u8], seal: bool) -> Option<Vec<u8>> {
    let input = CRYPT_INTEGER_BLOB {
        cbData: data.len() as u32,
        pbData: data.as_ptr() as *mut u8,
    };
    let mut output = CRYPT_INTEGER_BLOB::default();
    unsafe {
        if seal {
            CryptProtectData(&input, PCWSTR::null(), None, None, None, 0, &mut output).ok()?;
        } else {
            CryptUnprotectData(&input, None, None, None, None, 0, &mut output).ok()?;
        }
        let bytes = std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec();
        let _ = LocalFree(Some(HLOCAL(output.pbData as *mut _)));
        Some(bytes)
    }
}

fn file() -> PathBuf {
    store::data_dir().join("account.bin")
}

/// Le message d'une réponse d'erreur du service, ou à défaut son code.
fn failure(error: ureq::Error) -> String {
    match error {
        ureq::Error::Status(code, response) => {
            let body: Value = response.into_json().unwrap_or(Value::Null);
            ["msg", "message", "error_description", "error"]
                .iter()
                .find_map(|key| body[*key].as_str())
                .map_or_else(|| format!("erreur {code}"), str::to_string)
        }
        ureq::Error::Transport(_) => "service injoignable".to_string(),
    }
}

fn post(path: &str, token: Option<&str>, body: &Value) -> Result<Value, String> {
    let mut request = ureq::post(&format!("{SERVICE}{path}")).timeout(TIMEOUT).set("apikey", KEY);
    if let Some(token) = token {
        request = request.set("Authorization", &format!("Bearer {token}"));
    }
    let response = request.send_json(body).map_err(failure)?;
    Ok(response.into_json().unwrap_or(Value::Null))
}

fn parameter(url: &str, name: &str) -> Option<String> {
    let query = url.split_once('?')?.1.split('#').next()?;
    query.split('&').find_map(|pair| {
        let (key, value) = pair.split_once('=')?;
        (key == name).then(|| percent_decode(value))
    })
}

fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        let hex = bytes
            .get(index + 1..index + 3)
            .and_then(|pair| std::str::from_utf8(pair).ok())
            .and_then(|pair| u8::from_str_radix(pair, 16).ok());
        match (bytes[index], hex) {
            (b'%', Some(byte)) => {
                out.push(byte);
                index += 2;
            }
            (b'+', _) => out.push(b' '),
            (other, _) => out.push(other),
        }
        index += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

// ---------- connexion ----------

/// Ce que le service accepte : il suffit d'y activer une méthode pour
/// qu'elle apparaisse dans Vela, sans nouvelle version.
pub fn methods() -> Methods {
    let settings: Value = ureq::get(&format!("{SERVICE}/auth/v1/settings"))
        .timeout(TIMEOUT)
        .set("apikey", KEY)
        .call()
        .ok()
        .and_then(|response| response.into_json().ok())
        .unwrap_or(Value::Null);
    let enabled = |name: &str| settings["external"][name].as_bool().unwrap_or(false);
    Methods {
        google: enabled("google"),
        github: enabled("github"),
        email: enabled("email"),
    }
}

/// Envoie un code de connexion à cette adresse.
pub fn send_code(email: &str) -> Result<(), String> {
    post("/auth/v1/otp", None, &json!({ "email": email, "create_user": true })).map(|_| ())
}

/// Échange le code reçu par e-mail contre une session.
pub fn verify_code(email: &str, code: &str) -> Result<Account, String> {
    let body = json!({ "type": "email", "email": email, "token": code });
    Account::from_session(&post("/auth/v1/verify", None, &body)?, "email")
}

/// L'adresse à ouvrir pour se connecter avec Google ou GitHub, et le secret
/// à garder pour finir la connexion (PKCE : le code de retour ne sert à rien
/// sans lui).
pub fn oauth_start(provider: &str) -> (String, String) {
    let verifier = base64url(&random(48));
    let challenge = base64url(&Sha256::digest(verifier.as_bytes()));
    let url = format!(
        "{SERVICE}/auth/v1/authorize?provider={provider}&redirect_to={}&code_challenge={challenge}&code_challenge_method=s256",
        store::encode(REDIRECT),
    );
    (url, verifier)
}

/// Finit la connexion Google ou GitHub, à partir de l'adresse de retour.
pub fn oauth_finish(redirect: &str, verifier: &str, provider: &str) -> Result<Account, String> {
    let Some(code) = parameter(redirect, "code") else {
        return Err(parameter(redirect, "error_description").unwrap_or_else(|| "connexion annulée".to_string()));
    };
    let body = json!({ "auth_code": code, "code_verifier": verifier });
    Account::from_session(&post("/auth/v1/token?grant_type=pkce", None, &body)?, provider)
}

/// Un compte sans identité, pour essayer la synchronisation (essais seulement).
#[cfg(feature = "dev-tools")]
pub fn anonymous() -> Result<Account, String> {
    Account::from_session(&post("/auth/v1/signup", None, &json!({}))?, "test")
}

impl Account {
    fn from_session(session: &Value, provider: &str) -> Result<Self, String> {
        let text = |value: &Value| value.as_str().unwrap_or_default().to_string();
        let account = Self {
            user: text(&session["user"]["id"]),
            email: text(&session["user"]["email"]),
            provider: session["user"]["app_metadata"]["provider"]
                .as_str()
                .filter(|name| !name.is_empty())
                .unwrap_or(provider)
                .to_string(),
            access: text(&session["access_token"]),
            refresh: text(&session["refresh_token"]),
            expires: store::now() + session["expires_in"].as_u64().unwrap_or(3600),
            synced: String::new(),
            base: None,
        };
        if account.user.is_empty() || account.access.is_empty() {
            return Err("réponse inattendue du service".to_string());
        }
        Ok(account)
    }

    /// Le compte gardé sur cet ordinateur, s'il y en a un.
    pub fn load() -> Option<Self> {
        let sealed = fs::read(file()).ok()?;
        serde_json::from_slice(&protect(&sealed, false)?).ok()
    }

    pub fn save(&self) {
        let Ok(json) = serde_json::to_vec(self) else { return };
        if let Some(sealed) = protect(&json, true) {
            let _ = fs::create_dir_all(store::data_dir());
            let _ = fs::write(file(), sealed);
        }
    }

    pub fn forget() {
        let _ = fs::remove_file(file());
    }

    /// Renouvelle le jeton d'accès s'il arrive à sa fin.
    fn fresh(&mut self) -> Result<(), String> {
        if self.expires > store::now() + 90 {
            return Ok(());
        }
        let body = json!({ "refresh_token": self.refresh });
        let session = post("/auth/v1/token?grant_type=refresh_token", None, &body)?;
        let renewed = Self::from_session(&session, &self.provider)?;
        self.access = renewed.access;
        self.refresh = renewed.refresh;
        self.expires = renewed.expires;
        // Le jeton de renouvellement ne sert qu'une fois : on garde le nouveau
        // tout de suite.
        self.save();
        Ok(())
    }

    /// Ce que le service garde pour ce compte : le document et sa date.
    fn pull(&mut self) -> Result<Option<(Value, String)>, String> {
        self.fresh()?;
        let rows: Value = ureq::get(&format!("{SERVICE}/rest/v1/sync?select=data,updated_at"))
            .timeout(TIMEOUT)
            .set("apikey", KEY)
            .set("Authorization", &format!("Bearer {}", self.access))
            .call()
            .map_err(failure)?
            .into_json()
            .map_err(|error| error.to_string())?;
        Ok(rows.get(0).map(|row| (row["data"].clone(), row["updated_at"].as_str().unwrap_or_default().to_string())))
    }

    /// Envoie le document ; rend la date que le serveur lui a donnée.
    fn push(&mut self, data: &Value) -> Result<String, String> {
        self.fresh()?;
        let device = std::env::var("COMPUTERNAME").unwrap_or_default();
        let rows: Value = ureq::post(&format!("{SERVICE}/rest/v1/sync?on_conflict=user_id&select=updated_at"))
            .timeout(TIMEOUT)
            .set("apikey", KEY)
            .set("Authorization", &format!("Bearer {}", self.access))
            .set("Prefer", "resolution=merge-duplicates,return=representation")
            .send_json(json!({ "data": data, "device": device.chars().take(60).collect::<String>() }))
            .map_err(failure)?
            .into_json()
            .map_err(|error| error.to_string())?;
        Ok(rows[0]["updated_at"].as_str().unwrap_or_default().to_string())
    }

    /// Une synchronisation : `local` est l'état d'ici.
    ///
    /// Si rien n'a changé ailleurs, ce qui a changé ici est envoyé. Sinon les
    /// deux sont fusionnés par rapport à la dernière version commune : ce qui
    /// a été ajouté ou retiré d'un côté l'est aussi de l'autre.
    pub fn sync(&mut self, local: &Value) -> Result<Outcome, String> {
        let outcome = match self.pull()? {
            None => {
                self.synced = self.push(local)?;
                self.base = Some(local.clone());
                Outcome::Sent
            }
            Some((remote, date)) if date == self.synced && !self.synced.is_empty() => {
                self.base = Some(local.clone());
                if remote == *local {
                    Outcome::Same
                } else {
                    self.synced = self.push(local)?;
                    Outcome::Sent
                }
            }
            Some((remote, date)) => {
                let merged = merge(self.base.as_ref(), local, &remote);
                self.synced = if merged == remote { date } else { self.push(&merged)? };
                self.base = Some(merged.clone());
                if merged == *local { Outcome::Sent } else { Outcome::Received(merged) }
            }
        };
        self.save();
        Ok(outcome)
    }

    /// Ferme la session sur le service et oublie le compte sur cet ordinateur.
    pub fn sign_out(mut self) {
        if self.fresh().is_ok() {
            let _ = post("/auth/v1/logout?scope=local", Some(&self.access), &json!({}));
        }
        Self::forget();
    }

    /// Supprime le compte et sa ligne sur le service.
    pub fn delete(mut self) -> Result<(), String> {
        self.fresh()?;
        post("/rest/v1/rpc/delete_account", Some(&self.access), &json!({}))?;
        Self::forget();
        Ok(())
    }
}

/// Fusionne l'état d'ici et celui du compte, par rapport à leur dernière
/// version commune (`base`, absente à la première connexion d'un ordinateur :
/// ce qu'il a déjà s'ajoute alors à ce que le compte contient).
fn merge(base: Option<&Value>, local: &Value, remote: &Value) -> Value {
    let list = |value: &Value, key: &str| value[key].as_array().cloned().unwrap_or_default();
    let nothing = Value::Null;
    let common = base.unwrap_or(&nothing);

    // Une liste : celle du compte, moins ce qui a été retiré ici, plus ce
    // qui a été ajouté ici.
    fn combine(base: &[Value], local: &[Value], remote: &[Value], same: impl Fn(&Value, &Value) -> bool) -> Vec<Value> {
        let mut out: Vec<Value> = remote
            .iter()
            .filter(|item| !base.iter().any(|old| same(old, item)) || local.iter().any(|mine| same(mine, item)))
            .cloned()
            .collect();
        for item in local {
            if !base.iter().any(|old| same(old, item)) && !out.iter().any(|kept| same(kept, item)) {
                out.push(item.clone());
            }
        }
        out
    }

    let local_tabs = list(local, "tabs");
    let remote_spaces = list(remote, "spaces");
    // L'espace de départ d'un ordinateur neuf ne s'ajoute pas au compte.
    let local_spaces: Vec<Value> = list(local, "spaces")
        .into_iter()
        .filter(|space| {
            let starter = base.is_none()
                && space["id"] == "vela"
                && !remote_spaces.is_empty()
                && !local_tabs.iter().any(|tab| tab["space"] == "vela");
            !starter
        })
        .collect();
    let spaces = combine(&list(common, "spaces"), &local_spaces, &remote_spaces, |a, b| a["id"] == b["id"]);
    let tabs = combine(&list(common, "tabs"), &local_tabs, &list(remote, "tabs"), |a, b| {
        a["url"] == b["url"] && a["kind"] == b["kind"] && (a["kind"] == "essential" || a["space"] == b["space"])
    });

    // Un réglage changé ici depuis la dernière version commune l'emporte ;
    // sinon c'est celui du compte.
    let mut settings = remote["settings"].as_object().cloned().unwrap_or_default();
    for (key, mine) in local["settings"].as_object().into_iter().flatten() {
        let changed_here = base.is_some() && common["settings"][key] != *mine;
        if changed_here || !settings.contains_key(key) {
            settings.insert(key.clone(), mine.clone());
        }
    }

    let mut merged = remote.clone();
    merged["v"] = json!(1);
    merged["spaces"] = Value::Array(spaces);
    merged["tabs"] = Value::Array(tabs);
    merged["settings"] = Value::Object(settings);
    merged
}

#[cfg(test)]
mod tests {
    use super::*;

    fn document(spaces: &[&str], tabs: &[(&str, &str, &str)], theme: &str) -> Value {
        json!({
            "v": 1,
            "spaces": spaces.iter().map(|id| json!({ "id": id, "name": id })).collect::<Vec<_>>(),
            "tabs": tabs.iter().map(|(kind, space, url)| json!({ "kind": kind, "space": space, "title": url, "url": url })).collect::<Vec<_>>(),
            "settings": { "theme": theme, "glass": true },
        })
    }

    #[test]
    fn first_sign_in_adds_what_this_computer_has() {
        let remote = document(&["work"], &[("pinned", "work", "a")], "moka");
        let local = document(&["vela"], &[], "graphite");
        // Un ordinateur neuf prend le compte tel quel.
        assert_eq!(merge(None, &local, &remote), remote);

        let local = document(&["home"], &[("pinned", "home", "b")], "graphite");
        let merged = merge(None, &local, &remote);
        assert_eq!(merged, document(&["work", "home"], &[("pinned", "work", "a"), ("pinned", "home", "b")], "moka"));
    }

    #[test]
    fn changes_on_both_sides_are_kept() {
        let base = document(&["s"], &[("pinned", "s", "a"), ("pinned", "s", "b")], "graphite");
        // Ici : « b » retiré, « c » ajouté. Ailleurs : « d » ajouté, thème changé.
        let local = document(&["s"], &[("pinned", "s", "a"), ("pinned", "s", "c")], "graphite");
        let remote = document(&["s"], &[("pinned", "s", "a"), ("pinned", "s", "b"), ("pinned", "s", "d")], "noir");
        let merged = merge(Some(&base), &local, &remote);
        assert_eq!(merged, document(&["s"], &[("pinned", "s", "a"), ("pinned", "s", "d"), ("pinned", "s", "c")], "noir"));
    }

    #[test]
    fn a_setting_changed_here_wins() {
        let base = document(&["s"], &[], "graphite");
        let local = document(&["s"], &[], "ardoise");
        let remote = document(&["s"], &[("essential", "", "x")], "graphite");
        let merged = merge(Some(&base), &local, &remote);
        assert_eq!(merged, document(&["s"], &[("essential", "", "x")], "ardoise"));
    }

    #[test]
    fn addresses_come_back_decoded() {
        assert_eq!(parameter("https://vela.localhost/signed-in?code=ab%2Dc&x=1#f", "code").as_deref(), Some("ab-c"));
        assert_eq!(parameter("https://vela.localhost/signed-in?error_description=No+access", "error_description").as_deref(), Some("No access"));
        assert_eq!(base64url(b"\xfb\xff\xfe"), "-__-");
        assert_eq!(base64url(b"ab"), "YWI");
    }
}
