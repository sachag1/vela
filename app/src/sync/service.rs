//! Les demandes au service pour les appareils et leurs onglets ouverts.
//! Tout est bloquant : c'est le fil de la synchronisation qui appelle.

use std::{
    sync::atomic::{AtomicBool, AtomicI64, Ordering},
    time::Duration,
};

use serde_json::{json, Value};

use super::model::{self, Device, OpenTabs, Remote};
use crate::{
    account::{self, Session},
    store,
};

const TIMEOUT: Duration = Duration::from_secs(15);

/// L'avance du service sur l'horloge d'ici, en secondes (d'après l'en-tête
/// Date de sa dernière réponse).
static OFFSET: AtomicI64 = AtomicI64::new(0);

pub fn clock_offset() -> i64 {
    OFFSET.load(Ordering::Relaxed)
}

/// Une demande, dont on retient l'heure du service.
fn send(request: ureq::Request) -> Result<ureq::Response, String> {
    let response = request.call().map_err(fail)?;
    note_date(&response);
    Ok(response)
}

fn note_date(response: &ureq::Response) {
    if let Some(server) = response.header("Date").and_then(model::http_date) {
        let local = crate::store::now();
        OFFSET.store(server as i64 - local as i64, Ordering::Relaxed);
    }
}

/// Un refus du service (4xx) est dit comme tel : réessayer n'y change rien.
fn fail(error: ureq::Error) -> String {
    match &error {
        ureq::Error::Status(code, _) if (400..500).contains(code) => {
            let code = *code;
            format!("refus {code}: {}", account::failure(error))
        }
        _ => account::failure(error),
    }
}

fn request(method: &str, path: &str, session: &Session) -> ureq::Request {
    ureq::request(method, &format!("{}{path}", account::service()))
        .timeout(TIMEOUT)
        .set("apikey", account::public_key())
        .set("Authorization", &format!("Bearer {}", session.access))
}

fn call(session: &Session, function: &str, arguments: Value) -> Result<Value, String> {
    let response = request("POST", &format!("/rest/v1/rpc/{function}"), session).send_json(arguments).map_err(fail)?;
    note_date(&response);
    Ok(response.into_json().unwrap_or(Value::Null))
}

/// Inscrit cet appareil au compte, ou dit qu'il est toujours là (et sous
/// quel nom). Échoue avec « device revoked » s'il a été retiré.
pub fn register(session: &Session, device: &str, name: &str) -> Result<(), String> {
    let name: String = name.chars().take(60).collect();
    call(session, "register_device", json!({ "device": device, "device_name": name, "device_platform": "windows" })).map(|_| ())
}

/// Retire un autre appareil du compte : ses onglets sont effacés du service
/// et sa session fermée.
pub fn revoke(session: &Session, device: &str) -> Result<(), String> {
    call(session, "revoke_device", json!({ "device": device })).map(|_| ())
}

pub fn devices(session: &Session) -> Result<Vec<Device>, String> {
    request("GET", "/rest/v1/devices?select=id,name,platform,last_seen,revoked_at&order=created_at", session)
        .call()
        .map_err(fail)?
        .into_json()
        .map_err(|error| error.to_string())
}

/// Les onglets ouverts des appareils du compte, ou d'un seul.
pub fn tabs(session: &Session, device: Option<&str>) -> Result<Vec<Remote>, String> {
    let mut path = "/rest/v1/device_tabs?select=device_id,data,rev,updated_at".to_string();
    if let Some(device) = device {
        path.push_str(&format!("&device_id=eq.{device}"));
    }
    let rows: Vec<Value> = request("GET", &path, session).call().map_err(fail)?.into_json().map_err(|error| error.to_string())?;
    // Une ligne illisible (écrite par une version plus récente) est sautée.
    Ok(rows.into_iter().filter_map(|row| serde_json::from_value(row).ok()).collect())
}

/// Publie les onglets ouverts de cet appareil, sous le numéro `rev`.
pub fn publish(session: &Session, device: &str, rev: u64, tabs: &OpenTabs) -> Result<(), String> {
    request("POST", "/rest/v1/device_tabs?on_conflict=device_id", session)
        .set("Prefer", "resolution=merge-duplicates,return=minimal")
        .send_json(json!({ "device_id": device, "data": tabs, "rev": rev }))
        .map_err(fail)
        .map(|_| ())
}

/// Efface du service les onglets de cet appareil.
pub fn unpublish(session: &Session, device: &str) -> Result<(), String> {
    request("DELETE", &format!("/rest/v1/device_tabs?device_id=eq.{device}"), session).call().map_err(fail).map(|_| ())
}

// ---------- les documents et l'historique ----------

/// Le résultat d'un envoi conditionnel d'un document.
pub enum Put {
    /// Écrit : la date que le service lui a donnée.
    Done(String),
    /// Un autre appareil a écrit entre-temps : la version à jour (rien si la
    /// ligne a disparu).
    Conflict(Option<(Value, String)>),
}

/// Un document du compte (`open`, `bookmarks`, `extensions`) et sa date, ou
/// rien s'il n'existe pas encore.
pub fn doc_get(session: &Session, kind: &str) -> Result<Option<(Value, String)>, String> {
    let rows: Value = request("GET", &format!("/rest/v1/documents?kind=eq.{kind}&select=data,updated_at"), session)
        .call()
        .map_err(fail)?
        .into_json()
        .map_err(|error| error.to_string())?;
    Ok(rows.get(0).map(|row| (row["data"].clone(), row["updated_at"].as_str().unwrap_or_default().to_string())))
}

/// Envoie un document, à condition que le compte en soit resté à la version
/// `seen` (ou qu'il n'existe pas encore, si `seen` est vide).
pub fn doc_put(session: &Session, device: &str, kind: &str, data: &Value, seen: Option<&str>) -> Result<Put, String> {
    let body = json!({ "user_id": session.user, "kind": kind, "data": data, "device": device });
    let sent = match seen {
        None => request("POST", "/rest/v1/documents?select=updated_at", session).set("Prefer", "return=representation").send_json(body),
        Some(date) => request(
            "PATCH",
            &format!("/rest/v1/documents?user_id=eq.{}&kind=eq.{kind}&updated_at=eq.{}&select=updated_at", session.user, store::encode(date)),
            session,
        )
        .set("Prefer", "return=representation")
        .send_json(json!({ "data": data, "device": device })),
    };
    match sent {
        Ok(response) => {
            let rows: Value = response.into_json().map_err(|error| error.to_string())?;
            match rows[0]["updated_at"].as_str() {
                Some(date) => Ok(Put::Done(date.to_string())),
                // Aucune ligne n'a été changée : la version a bougé.
                None => Ok(Put::Conflict(doc_get(session, kind)?)),
            }
        }
        // Créé ailleurs entre-temps.
        Err(ureq::Error::Status(409, _)) if seen.is_none() => Ok(Put::Conflict(doc_get(session, kind)?)),
        Err(error) => Err(fail(error)),
    }
}

/// L'historique du compte modifié après `cursor` (une date du service), par
/// page de mille lignes.
pub fn history_since(session: &Session, cursor: &str) -> Result<Vec<Value>, String> {
    let read = |columns: &str| {
        let mut path = format!("/rest/v1/history?select={columns}&order=updated_at&limit=1000");
        if !cursor.is_empty() {
            path.push_str(&format!("&updated_at=gt.{}", store::encode(cursor)));
        }
        send(request("GET", &path, session))?.into_json().map_err(|error| error.to_string())
    };
    // La colonne des oublis n'existe qu'une fois la migration appliquée : sans
    // elle, le service répond 400 et on lit comme avant (retenu jusqu'à la fermeture).
    if !NO_FORGOTTEN.load(Ordering::Relaxed) {
        match read("url,title,visits,last,updated_at,forgotten_at") {
            Err(error) if error.starts_with("refus 400") => NO_FORGOTTEN.store(true, Ordering::Relaxed),
            other => return other,
        }
    }
    read("url,title,visits,last,updated_at")
}

/// Le service ne connaît pas encore les pages oubliées.
static NO_FORGOTTEN: AtomicBool = AtomicBool::new(false);

/// Quand l'historique du compte a été effacé pour la dernière fois.
pub fn history_cleared(session: &Session) -> Result<Option<String>, String> {
    let rows: Value = send(request("GET", "/rest/v1/history_state?select=cleared_at", session))?.into_json().map_err(|error| error.to_string())?;
    Ok(rows[0]["cleared_at"].as_str().map(str::to_string))
}

pub fn push_history(session: &Session, device: &str, rows: &[Value]) -> Result<(), String> {
    call(session, "push_history", json!({ "rows": rows, "device": device })).map(|_| ())
}

/// Retire ces pages de l'historique du compte (les autres ordinateurs les
/// retirent à leur prochaine lecture). `at` : l'instant du clic, à l'horloge d'ici.
pub fn forget_history(session: &Session, device: &str, urls: &[String], at: u64) -> Result<(), String> {
    let clicked = (at > 0).then(|| super::model::iso_date(u64::try_from(at as i64 + clock_offset()).unwrap_or(0)));
    call(session, "forget_history", json!({ "urls": urls, "device": device, "clicked_at": clicked })).map(|_| ())
}

/// Efface l'historique du compte : la date de l'effacement.
/// `at` : l'instant du clic, à l'horloge d'ici (0 : inconnu, le service prend l'heure d'arrivée).
pub fn clear_history(session: &Session, device: &str, at: u64) -> Result<Option<String>, String> {
    let clicked = (at > 0).then(|| super::model::iso_date(u64::try_from(at as i64 + clock_offset()).unwrap_or(0)));
    Ok(call(session, "clear_history", json!({ "device": device, "clicked_at": clicked }))?.as_str().map(str::to_string))
}
