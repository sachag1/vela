//! Les demandes au service pour les appareils et leurs onglets ouverts.
//! Tout est bloquant : c'est le fil de la synchronisation qui appelle.

use std::time::Duration;

use serde_json::{json, Value};

use super::model::{Device, OpenTabs, Remote};
use crate::account::{self, Session};

const TIMEOUT: Duration = Duration::from_secs(15);

fn request(method: &str, path: &str, session: &Session) -> ureq::Request {
    ureq::request(method, &format!("{}{path}", account::service()))
        .timeout(TIMEOUT)
        .set("apikey", account::public_key())
        .set("Authorization", &format!("Bearer {}", session.access))
}

fn call(session: &Session, function: &str, arguments: Value) -> Result<Value, String> {
    let response = request("POST", &format!("/rest/v1/rpc/{function}"), session).send_json(arguments).map_err(account::failure)?;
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
        .map_err(account::failure)?
        .into_json()
        .map_err(|error| error.to_string())
}

/// Les onglets ouverts des appareils du compte, ou d'un seul.
pub fn tabs(session: &Session, device: Option<&str>) -> Result<Vec<Remote>, String> {
    let mut path = "/rest/v1/device_tabs?select=device_id,data,rev,updated_at".to_string();
    if let Some(device) = device {
        path.push_str(&format!("&device_id=eq.{device}"));
    }
    let rows: Vec<Value> = request("GET", &path, session).call().map_err(account::failure)?.into_json().map_err(|error| error.to_string())?;
    // Une ligne illisible (écrite par une version plus récente) est sautée.
    Ok(rows.into_iter().filter_map(|row| serde_json::from_value(row).ok()).collect())
}

/// Publie les onglets ouverts de cet appareil, sous le numéro `rev`.
pub fn publish(session: &Session, device: &str, rev: u64, tabs: &OpenTabs) -> Result<(), String> {
    request("POST", "/rest/v1/device_tabs?on_conflict=device_id", session)
        .set("Prefer", "resolution=merge-duplicates,return=minimal")
        .send_json(json!({ "device_id": device, "data": tabs, "rev": rev }))
        .map_err(account::failure)
        .map(|_| ())
}

/// Efface du service les onglets de cet appareil.
pub fn unpublish(session: &Session, device: &str) -> Result<(), String> {
    request("DELETE", &format!("/rest/v1/device_tabs?device_id=eq.{device}"), session).call().map_err(account::failure).map(|_| ())
}
