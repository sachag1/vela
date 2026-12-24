//! Le compte Vela, facultatif : se connecter (Google, GitHub ou un code reçu
//! par e-mail) pour retrouver ses espaces, ses onglets épinglés et ses
//! réglages sur ses autres ordinateurs.
//!
//! Le service est un projet Supabase ; tout son côté serveur tient dans
//! `backend/schema.sql`. Une ligne par compte, que seul ce compte peut lire.
//! Les mots de passe, les cookies et le contenu des pages ne sont jamais
//! envoyés ; le reste (onglets, historique, favoris, extensions, réglages)
//! l'est, chiffré en transit, et chaque type peut être coupé.
//!
//! Tout ce qui parle au réseau ici est bloquant : à appeler hors du fil de
//! l'interface.

use std::{
    fs,
    io::ErrorKind,
    path::PathBuf,
    sync::{Mutex, MutexGuard},
    time::Duration,
};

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

use vela_shell::trace::mark;

use crate::{safe, store};

/// L'adresse du service et sa clé publique. Cette clé n'est pas un secret :
/// elle ne donne accès à rien sans connexion (voir `backend/schema.sql`).
const SERVICE: &str = "https://cdjgatonrsqmmzaouews.supabase.co";
const KEY: &str = "sb_publishable_V0Ad3TRPBzI6JKVhWeUK5A_RVRUF1Oo";

/// Où le service renvoie après une connexion Google ou GitHub. Cette adresse
/// n'existe pas : Vela arrête la navigation et en lit le code.
pub const REDIRECT: &str = "https://vela.localhost/signed-in";

const TIMEOUT: Duration = Duration::from_secs(20);

/// L'adresse du service. Pendant les essais (`dev-tools` seulement),
/// `VELA_SYNC_SERVICE` désigne un faux service local à la place.
pub fn service() -> String {
    crate::dev::var("VELA_SYNC_SERVICE").unwrap_or_else(|| SERVICE.to_string())
}

/// La clé publique du service, pour ce qui lui parle hors de ce fichier.
pub fn public_key() -> &'static str {
    KEY
}

/// Un seul renouvellement de jeton à la fois : la synchronisation du compte
/// et celle des appareils tournent sur deux fils, et un jeton de
/// renouvellement ne sert qu'une fois.
static RENEWING: Mutex<()> = Mutex::new(());

/// Un jeton d'accès est renouvelé quand il lui reste moins que cela, en secondes.
pub const RENEW_BEFORE: u64 = 90;

/// Les jetons renouvelés qui n'ont pas encore pu être écrits (fichier tenu par
/// un antivirus, disque plein) : l'ancien ne vaut déjà plus rien, les perdre
/// fermerait la session.
static UNWRITTEN: Mutex<Option<Tokens>> = Mutex::new(None);

#[derive(Clone)]
struct Tokens {
    user: String,
    access: String,
    refresh: String,
    expires: u64,
}

fn unwritten() -> MutexGuard<'static, Option<Tokens>> {
    UNWRITTEN.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Le service dit-il que la session n'existe plus ? Un fichier illisible ou un
/// service injoignable n'en sont pas la preuve.
pub fn session_over(error: &str) -> bool {
    let error = error.to_lowercase();
    ["refresh token", "refresh_token", "user from sub claim"].iter().any(|sign| error.contains(sign))
}

/// De quoi parler au service au nom du compte connecté : son identifiant et
/// un jeton d'accès valable encore au moins une minute.
pub struct Session {
    pub user: String,
    pub access: String,
    /// Fin de validité du jeton, en secondes Unix.
    pub expires: u64,
}

/// La session du compte gardé sur cet ordinateur, jeton renouvelé au besoin.
/// Bloquant. `Ok(None)` : personne n'est connecté.
pub fn session() -> Result<Option<Session>, String> {
    let Some(mut account) = Account::read()? else { return Ok(None) };
    account.fresh()?;
    Ok(Some(Session { user: account.user, access: account.access, expires: account.expires }))
}

/// Le service vient de refuser le jeton d'accès alors qu'il semblait encore
/// bon : on le renouvelle sans attendre sa fin. Une erreur de renouvellement
/// dit que la session elle-même n'existe plus.
pub fn renew() -> Result<(), String> {
    let Some(mut account) = Account::read()? else { return Ok(()) };
    account.expires = 0;
    account.fresh()
}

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

pub(crate) fn random(count: usize) -> Vec<u8> {
    let mut bytes = vec![0u8; count];
    // Sans hasard, le secret d'une connexion serait une suite de zéros :
    // mieux vaut s'arrêter que continuer.
    let status = unsafe { BCryptGenRandom(None, &mut bytes, BCRYPT_USE_SYSTEM_PREFERRED_RNG) };
    assert!(status.is_ok(), "le générateur aléatoire de Windows ne répond pas");
    bytes
}

/// Chiffre (ou déchiffre) pour le compte Windows courant : le fichier n'est
/// lisible que dans cette session Windows, sur cet ordinateur.
pub(crate) fn protect(data: &[u8], seal: bool) -> Option<Vec<u8>> {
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
pub(crate) fn failure(error: ureq::Error) -> String {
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
    let mut request = ureq::post(&format!("{}{path}", service())).timeout(TIMEOUT).set("apikey", KEY);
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
    let settings: Value = ureq::get(&format!("{}/auth/v1/settings", service()))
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
        "{}/auth/v1/authorize?provider={provider}&redirect_to={}&code_challenge={challenge}&code_challenge_method=s256",
        service(),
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
        Self::read().ok().flatten()
    }

    /// Le compte gardé sur cet ordinateur. `Ok(None)` : il n'y en a pas. Une
    /// erreur : il y en a un, mais il ne se lit pas pour l'instant ; ce n'est
    /// pas une déconnexion.
    fn read() -> Result<Option<Self>, String> {
        let unreadable = || "compte illisible pour l'instant".to_string();
        let Some(sealed) = safe::contents(&file()).map_err(|_| unreadable())? else { return Ok(None) };
        let mut account: Self =
            protect(&sealed, false).and_then(|json| serde_json::from_slice(&json).ok()).ok_or_else(unreadable)?;
        account.adopt(unwritten().as_ref());
        Ok(Some(account))
    }

    /// Prend ces jetons s'ils sont de ce compte et plus récents que les siens.
    fn adopt(&mut self, tokens: Option<&Tokens>) {
        if let Some(tokens) = tokens.filter(|tokens| tokens.user == self.user && tokens.expires >= self.expires) {
            self.access = tokens.access.clone();
            self.refresh = tokens.refresh.clone();
            self.expires = tokens.expires;
        }
    }

    pub fn save(&self) {
        let written = serde_json::to_vec(self)
            .ok()
            .and_then(|json| protect(&json, true))
            // (sans copie : un ancien jeton ne vaut plus rien)
            .is_some_and(|sealed| safe::write(&file(), &sealed));
        // (gardés en mémoire sinon : la prochaine écriture les reprendra)
        *unwritten() = (!written).then(|| Tokens {
            user: self.user.clone(),
            access: self.access.clone(),
            refresh: self.refresh.clone(),
            expires: self.expires,
        });
        if !written {
            mark("compte : pas encore écrit sur le disque, gardé en mémoire");
        }
    }

    /// Oublie le compte sur cet ordinateur. `why` va au journal : sans lui, rien
    /// ne dirait pourquoi la synchronisation s'est arrêtée.
    pub fn forget(why: &str) {
        *unwritten() = None;
        // (un antivirus peut tenir le fichier un instant)
        for _ in 0..6 {
            match fs::remove_file(file()) {
                Ok(()) => return mark(&format!("compte oublié sur cet ordinateur : {why}")),
                Err(error) if error.kind() == ErrorKind::NotFound => return,
                Err(_) => std::thread::sleep(Duration::from_millis(40)),
            }
        }
        mark(&format!("compte pas encore effacé de cet ordinateur, son fichier est tenu ({why})"));
    }

    /// Renouvelle le jeton d'accès s'il arrive à sa fin.
    fn fresh(&mut self) -> Result<(), String> {
        if self.expires > store::now() + RENEW_BEFORE {
            return Ok(());
        }
        let _one_at_a_time = RENEWING.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        // Un autre fil vient peut-être de le renouveler : on reprend le sien
        // plutôt que de rejouer un jeton de renouvellement déjà servi.
        // (illisible pour l'instant : on n'use pas un jeton qui ne sert qu'une fois)
        let kept = Self::read()?.filter(|saved| saved.user == self.user);
        if let Some(saved) = kept.as_ref().filter(|saved| saved.refresh != self.refresh) {
            self.access = saved.access.clone();
            self.refresh = saved.refresh.clone();
            self.expires = saved.expires;
            if self.expires > store::now() + RENEW_BEFORE {
                return Ok(());
            }
        }
        let body = json!({ "refresh_token": self.refresh });
        let session = post("/auth/v1/token?grant_type=refresh_token", None, &body)?;
        let renewed = Self::from_session(&session, &self.provider)?;
        self.access = renewed.access;
        self.refresh = renewed.refresh;
        self.expires = renewed.expires;
        // Le jeton de renouvellement ne sert qu'une fois : on garde le nouveau
        // tout de suite. (Seulement les jetons : `synced` et `base` du fichier
        // appartiennent à la synchronisation du compte.)
        // Si le compte a été oublié entre-temps (déconnexion), on ne le
        // ressuscite pas. (Devenu illisible, il est réécrit d'après ce qu'on en
        // a lu juste avant.)
        let now = Self::read().map_or(kept, |saved| saved.filter(|saved| saved.user == self.user));
        if let Some(mut kept) = now {
            kept.access = self.access.clone();
            kept.refresh = self.refresh.clone();
            kept.expires = self.expires;
            kept.save();
        }
        Ok(())
    }

    /// Ce que le service garde pour ce compte : le document et sa date.
    fn pull(&mut self) -> Result<Option<(Value, String)>, String> {
        self.fresh()?;
        let rows: Value = ureq::get(&format!("{}/rest/v1/sync?select=data,updated_at", service()))
            .timeout(TIMEOUT)
            .set("apikey", KEY)
            .set("Authorization", &format!("Bearer {}", self.access))
            .call()
            .map_err(failure)?
            .into_json()
            .map_err(|error| error.to_string())?;
        Ok(rows.get(0).map(|row| (row["data"].clone(), row["updated_at"].as_str().unwrap_or_default().to_string())))
    }

    /// Envoie le document, à condition que le compte en soit resté à la
    /// version `seen` (sa date, ou rien s'il n'avait pas encore de ligne).
    /// Rend la date que le serveur lui a donnée, ou rien si un autre
    /// ordinateur a écrit entre-temps : il faut alors relire et refusionner,
    /// sinon son changement serait écrasé.
    fn push(&mut self, data: &Value, seen: Option<&str>) -> Result<Option<String>, String> {
        self.fresh()?;
        let device = std::env::var("COMPUTERNAME").unwrap_or_default();
        let body = json!({ "data": data, "device": device.chars().take(60).collect::<String>() });
        let request = match seen {
            None => ureq::post(&format!("{}/rest/v1/sync?select=updated_at", service())),
            Some(date) => ureq::request(
                "PATCH",
                &format!(
                    "{}/rest/v1/sync?user_id=eq.{}&updated_at=eq.{}&select=updated_at",
                    service(),
                    self.user,
                    store::encode(date),
                ),
            ),
        };
        let sent = request
            .timeout(TIMEOUT)
            .set("apikey", KEY)
            .set("Authorization", &format!("Bearer {}", self.access))
            .set("Prefer", "return=representation")
            .send_json(body);
        let rows: Value = match sent {
            Ok(response) => response.into_json().map_err(|error| error.to_string())?,
            // La ligne existe déjà : un autre ordinateur l'a créée entre-temps.
            Err(ureq::Error::Status(409, _)) if seen.is_none() => return Ok(None),
            Err(error) => return Err(failure(error)),
        };
        Ok(rows[0]["updated_at"].as_str().map(str::to_string))
    }

    /// Une synchronisation : `local` est l'état d'ici.
    ///
    /// Si rien n'a changé ailleurs, ce qui a changé ici est envoyé. Sinon les
    /// deux sont fusionnés par rapport à la dernière version commune : ce qui
    /// a été ajouté ou retiré d'un côté l'est aussi de l'autre.
    pub fn sync(&mut self, local: &Value) -> Result<Outcome, String> {
        // Chaque envoi est conditionnel : si un autre ordinateur a écrit
        // entre la lecture et l'envoi, on relit et on refusionne.
        for _ in 0..4 {
            let outcome = match self.pull()? {
                None => {
                    let Some(date) = self.push(local, None)? else { continue };
                    self.synced = date;
                    self.base = Some(local.clone());
                    Outcome::Sent
                }
                Some((remote, date)) if date == self.synced && !self.synced.is_empty() => {
                    if remote == *local {
                        self.base = Some(local.clone());
                        Outcome::Same
                    } else {
                        let Some(sent) = self.push(local, Some(&date))? else { continue };
                        self.synced = sent;
                        self.base = Some(local.clone());
                        Outcome::Sent
                    }
                }
                Some((remote, date)) => {
                    let merged = merge(self.base.as_ref(), local, &remote);
                    self.synced = if merged == remote {
                        date
                    } else {
                        let Some(sent) = self.push(&merged, Some(&date))? else { continue };
                        sent
                    };
                    self.base = Some(merged.clone());
                    if merged == *local { Outcome::Sent } else { Outcome::Received(merged) }
                }
            };
            self.save_sync();
            return Ok(outcome);
        }
        Err("le compte change trop vite ailleurs".to_string())
    }

    /// Garde `synced` et `base`, sans toucher aux jetons du fichier : l'autre
    /// fil les a peut-être renouvelés pendant cette synchronisation.
    pub fn save_sync(&mut self) {
        let _one_at_a_time = RENEWING.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        // (un compte oublié entre-temps, par une déconnexion, le reste)
        let Some(saved) = Self::load().filter(|saved| saved.user == self.user) else { return };
        if saved.expires > self.expires {
            self.access = saved.access;
            self.refresh = saved.refresh;
            self.expires = saved.expires;
        }
        self.save();
    }

    /// Ferme la session sur le service et oublie le compte sur cet ordinateur.
    /// `device` : cet appareil, qui quitte alors la liste de ceux du compte
    /// (ses onglets ouverts sont effacés du service).
    pub fn sign_out(mut self, device: Option<&str>) {
        if self.fresh().is_ok() {
            if let Some(device) = device {
                let _ = post("/rest/v1/rpc/leave_device", Some(&self.access), &json!({ "device": device }));
            }
            let _ = post("/auth/v1/logout?scope=local", Some(&self.access), &json!({}));
        }
        Self::forget("déconnexion demandée");
    }

    /// Supprime le compte et sa ligne sur le service.
    pub fn delete(mut self) -> Result<(), String> {
        self.fresh()?;
        post("/rest/v1/rpc/delete_account", Some(&self.access), &json!({}))?;
        Self::forget("compte supprimé");
        Ok(())
    }
}

/// Les espaces réunis, une fois décidé lesquels restent. Un nom, une icône ou
/// une couleur changés ici l'emportent, chacun pour soi ; ce que le compte ne
/// connaît pas (écrit par un Vela plus ancien) reste celui d'ici. L'ordre choisi
/// ici l'emporte s'il a changé ici et pas ailleurs.
fn settle_spaces(common: &[Value], local: &[Value], remote: &[Value], mut spaces: Vec<Value>) -> Vec<Value> {
    fn find(spaces: &[Value], id: &Value) -> Option<Value> {
        spaces.iter().find(|space| space["id"] == *id).cloned()
    }
    for space in &mut spaces {
        let Some(mine) = find(local, &space["id"]) else { continue };
        let old = find(common, &space["id"]);
        for (key, value) in mine.as_object().into_iter().flatten() {
            // (un champ encore absent du compte, et vide ici, n'a pas changé)
            let changed = old.as_ref().is_some_and(|old| old[key] != *value && !(old[key].is_null() && *value == ""));
            if changed || space[key].is_null() {
                space[key] = value.clone();
            }
        }
    }

    let order = |spaces: &[Value]| -> Vec<Value> {
        let everywhere = |id: &Value| [common, local, remote].iter().all(|side| find(side, id).is_some());
        spaces.iter().map(|space| space["id"].clone()).filter(everywhere).collect()
    };
    let (before, here) = (order(common), order(local));
    if here != before && order(remote) == before {
        // Les places des espaces communs sont redistribuées dans l'ordre d'ici.
        let mut sorted: Vec<Value> = here.iter().filter_map(|id| find(&spaces, id)).collect();
        sorted.reverse();
        for space in spaces.iter_mut().filter(|space| here.contains(&space["id"])) {
            if let Some(next) = sorted.pop() {
                *space = next;
            }
        }
    }
    spaces
}

/// Ce qui a changé ici pendant l'échange (`current`), depuis l'état envoyé
/// (`sent`), remis dans ce que le compte vient de rendre : sans quoi un onglet
/// épinglé pendant ces quelques secondes disparaîtrait.
pub fn catch_up(sent: &Value, current: &Value, received: Value) -> Value {
    if sent == current { received } else { merge(Some(sent), current, &received) }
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
    let common_spaces = list(common, "spaces");
    let combined = combine(&common_spaces, &local_spaces, &remote_spaces, |a, b| a["id"] == b["id"]);
    let spaces = settle_spaces(&common_spaces, &local_spaces, &remote_spaces, combined);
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
    fn only_the_service_can_end_a_session() {
        assert!(session_over("Invalid Refresh Token: Already Used"));
        assert!(session_over("User from sub claim in JWT does not exist"));
        for passing in ["service injoignable", "compte illisible pour l'instant", "aucun compte sur cet ordinateur", "erreur 503"] {
            assert!(!session_over(passing), "{passing}");
        }
    }

    #[test]
    fn a_renewed_token_replaces_an_older_one_of_the_same_account_only() {
        let session = |user: &str| json!({ "user": { "id": user }, "access_token": "old", "refresh_token": "old", "expires_in": 60 });
        let mut account = Account::from_session(&session("me"), "test").unwrap();
        let renewed = Tokens { user: "me".into(), access: "new".into(), refresh: "new".into(), expires: account.expires + 10 };

        account.adopt(None);
        account.adopt(Some(&Tokens { user: "other".into(), ..renewed.clone() }));
        account.adopt(Some(&Tokens { expires: account.expires - 1, ..renewed.clone() }));
        assert_eq!(account.refresh, "old");

        account.adopt(Some(&renewed));
        assert_eq!((account.access.as_str(), account.refresh.as_str(), account.expires), ("new", "new", renewed.expires));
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
    fn a_pinned_tab_kept_in_another_space_comes_back_after_it_is_unpinned_elsewhere() {
        // Pourquoi un onglet qui devient épinglé doit prendre l'espace du document :
        // ailleurs on l'a désépinglé, mais celui d'ici, resté dans un autre espace,
        // n'est pas dans la base et reste donc dans le document fusionné.
        let base = document(&["vela", "s2"], &[("pinned", "vela", "a")], "graphite");
        let remote = document(&["vela", "s2"], &[], "graphite");
        let same_space = document(&["vela", "s2"], &[("pinned", "vela", "a")], "graphite");
        assert_eq!(merge(Some(&base), &same_space, &remote)["tabs"], json!([]));
        let other_space = document(&["vela", "s2"], &[("pinned", "s2", "a")], "graphite");
        assert_eq!(merge(Some(&base), &other_space, &remote)["tabs"].as_array().map(Vec::len), Some(1));
    }

    #[test]
    fn what_changes_here_during_an_exchange_is_kept() {
        let sent = document(&["vela", "s2"], &[("pinned", "vela", "a"), ("pinned", "vela", "b")], "graphite");
        // Pendant l'échange : « b » retiré, « c » épinglé, un espace créé, le thème changé.
        let current = document(&["vela", "s2", "s3"], &[("pinned", "vela", "a"), ("pinned", "s3", "c")], "moka");
        // Et un autre ordinateur avait épinglé « d ».
        let received = document(&["vela", "s2"], &[("pinned", "vela", "a"), ("pinned", "vela", "b"), ("pinned", "s2", "d")], "graphite");
        let caught = catch_up(&sent, &current, received.clone());
        let expected = document(&["vela", "s2", "s3"], &[("pinned", "vela", "a"), ("pinned", "s2", "d"), ("pinned", "s3", "c")], "moka");
        assert_eq!(caught, expected);
        // Rien n'a bougé ici : ce que le compte rend est pris tel quel.
        assert_eq!(catch_up(&sent, &sent, received.clone()), received);
    }

    #[test]
    fn a_space_deleted_here_does_not_come_back() {
        let base = document(&["a", "b"], &[("pinned", "b", "x")], "graphite");
        let local = document(&["a"], &[], "graphite");
        // Ailleurs, entre-temps : un espace de plus.
        let remote = document(&["a", "b", "c"], &[("pinned", "b", "x")], "graphite");
        let merged = merge(Some(&base), &local, &remote);
        assert_eq!(merged["spaces"], document(&["a", "c"], &[], "")["spaces"]);
        assert_eq!(merged["tabs"], json!([]));
        // Et celui supprimé ailleurs disparaît d'ici.
        assert_eq!(merge(Some(&base), &base, &local)["spaces"], local["spaces"]);
    }

    #[test]
    fn a_space_keeps_what_each_side_changed() {
        let with = |name: &str, icon: &str, color: &str| json!({ "spaces": [{ "id": "a", "name": name, "icon": icon, "color": color }], "tabs": [], "settings": {} });
        let base = with("Vela", "1", "");
        let merged = merge(Some(&base), &with("Perso", "1", "blue"), &with("Vela", "2", ""));
        assert_eq!(merged["spaces"], with("Perso", "2", "blue")["spaces"]);
        // Une couleur retirée ailleurs l'est ici aussi.
        let base = with("Vela", "1", "red");
        assert_eq!(merge(Some(&base), &base, &with("Vela", "1", ""))["spaces"], with("Vela", "1", "")["spaces"]);
    }

    #[test]
    fn an_older_vela_does_not_erase_the_color() {
        let mine = json!({ "spaces": [{ "id": "a", "name": "a", "icon": "", "color": "blue" }] });
        let older = json!({ "spaces": [{ "id": "a", "name": "b", "icon": "" }] });
        let merged = merge(Some(&mine), &mine, &older);
        assert_eq!(merged["spaces"], json!([{ "id": "a", "name": "b", "icon": "", "color": "blue" }]));
    }

    #[test]
    fn the_order_chosen_here_is_kept() {
        let base = document(&["a", "b", "c"], &[], "graphite");
        let local = document(&["c", "a", "b"], &[], "graphite");
        let remote = document(&["a", "b", "c", "d"], &[], "moka");
        assert_eq!(merge(Some(&base), &local, &remote)["spaces"], document(&["c", "a", "b", "d"], &[], "")["spaces"]);
        // Changé ailleurs : c'est celui du compte.
        let remote = document(&["b", "a", "c"], &[], "graphite");
        assert_eq!(merge(Some(&base), &base, &remote)["spaces"], remote["spaces"]);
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
    fn settings_this_version_does_not_know_survive_the_merge() {
        let base = document(&["s"], &[], "graphite");
        let local = document(&["s"], &[], "graphite");
        let mut remote = document(&["s"], &[], "graphite");
        remote["settings"]["from_a_newer_vela"] = json!("keep me");
        let merged = merge(Some(&base), &local, &remote);
        assert_eq!(merged["settings"]["from_a_newer_vela"], "keep me");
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
