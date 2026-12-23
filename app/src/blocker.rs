//! Le bloqueur de publicité : uBlock Origin Lite, que Vela installe lui-même.
//!
//! L'extension n'est pas livrée avec Vela. À la demande, Vela télécharge sa
//! dernière version (celle pour Edge, le moteur de WebView2) depuis son dépôt
//! officiel, la vérifie contre l'empreinte que GitHub publie pour ce fichier,
//! et la décompresse dans `<données>/Extensions/ublock-origin-lite`, où le
//! moteur la charge (`engine.rs`).

use std::{
    fs,
    io::{Cursor, Read},
    path::{Component, Path, PathBuf},
    time::Duration,
};

use sha2::{Digest, Sha256};

use crate::store;

const RELEASES: &str = "https://api.github.com/repos/uBlockOrigin/uBOL-home/releases/latest";
const DOWNLOADS: &str = "https://github.com/uBlockOrigin/uBOL-home/releases/download/";

pub fn folder() -> PathBuf {
    store::data_dir().join("Extensions").join("ublock-origin-lite")
}

pub fn installed() -> bool {
    folder().join("manifest.json").exists()
}

/// Les listes ajoutées aux listes par défaut quand le bloqueur est réglé au
/// maximum : bandeaux de cookies, fenêtres qui recouvrent la page, demandes
/// de notification, et la liste de la langue de l'interface.
pub fn extra_lists(french: bool) -> Vec<String> {
    let mut lists = vec![
        "annoyances-cookies",
        "annoyances-overlays",
        "annoyances-notifications",
        "annoyances-others",
    ];
    if french {
        lists.push("fra-0");
    }
    lists.into_iter().map(String::from).collect()
}

/// Seul le silence du serveur est limité, pas la durée totale : une connexion
/// lente finit par y arriver.
fn get(url: &str) -> Result<ureq::Response, String> {
    ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(30))
        .timeout_read(Duration::from_secs(30))
        .user_agent("vela-browser")
        .build()
        .get(url)
        .call()
        .map_err(|error| error.to_string())
}

/// Télécharge, vérifie et installe la dernière version. Rend sa version.
/// Bloquant : à appeler hors du fil de l'interface.
pub fn install() -> Result<String, String> {
    let body = get(RELEASES)?.into_string().map_err(|error| error.to_string())?;
    let release: serde_json::Value = serde_json::from_str(&body).map_err(|error| error.to_string())?;
    let version = release["tag_name"].as_str().unwrap_or("").to_string();
    let asset = release["assets"]
        .as_array()
        .and_then(|assets| {
            assets
                .iter()
                .find(|asset| asset["name"].as_str().is_some_and(|name| name.ends_with(".edge.zip")))
        })
        .ok_or("version introuvable")?;
    let url = asset["browser_download_url"].as_str().unwrap_or("");
    let expected = asset["digest"]
        .as_str()
        .and_then(|digest| digest.strip_prefix("sha256:"))
        .ok_or("empreinte introuvable")?
        .to_lowercase();
    if !url.starts_with(DOWNLOADS) {
        return Err("adresse inattendue".into());
    }

    let mut bytes = Vec::new();
    get(url)?
        .into_reader()
        .take(100 * 1024 * 1024)
        .read_to_end(&mut bytes)
        .map_err(|error| error.to_string())?;
    if format!("{:x}", Sha256::digest(&bytes)) != expected {
        return Err("le fichier téléchargé ne correspond pas à son empreinte".into());
    }

    // Décompressé à côté, puis mis en place d'un coup.
    let target = folder();
    let parent = target.parent().ok_or("dossier introuvable")?;
    let staging = parent.join("ublock-origin-lite.nouveau");
    let _ = fs::remove_dir_all(&staging);
    fs::create_dir_all(&staging).map_err(|error| error.to_string())?;
    unzip(&bytes, &staging)?;
    if !staging.join("manifest.json").exists() {
        return Err("archive inattendue".into());
    }
    let _ = fs::remove_dir_all(&target);
    fs::rename(&staging, &target).map_err(|error| error.to_string())?;
    Ok(version)
}

pub(crate) fn unzip(bytes: &[u8], into: &Path) -> Result<(), String> {
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|error| error.to_string())?;
    for index in 0..archive.len() {
        let mut entry = archive.by_index(index).map_err(|error| error.to_string())?;
        // Aucun fichier ne doit pouvoir sortir du dossier d'extraction.
        let Some(relative) = entry.enclosed_name() else {
            return Err("archive refusée : chemin douteux".into());
        };
        if relative.components().any(|part| !matches!(part, Component::Normal(_))) {
            return Err("archive refusée : chemin douteux".into());
        }
        let path = into.join(relative);
        if entry.is_dir() {
            fs::create_dir_all(&path).map_err(|error| error.to_string())?;
            continue;
        }
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        let mut data = Vec::new();
        entry.read_to_end(&mut data).map_err(|error| error.to_string())?;
        fs::write(&path, data).map_err(|error| error.to_string())?;
    }
    Ok(())
}

/// Le script joué dans une page de l'extension pour régler son niveau de
/// filtrage (2 = optimal, 3 = complet) et ajouter des listes aux siennes.
pub fn configure_script(level: u8, lists: &[String]) -> String {
    let lists = serde_json::to_string(lists).unwrap_or_else(|_| "[]".into());
    format!(
        r#"(async () => {{
  const send = (message) => chrome.runtime.sendMessage(message);
  const level = await send({{ what: "setDefaultFilteringMode", level: {level} }});
  const enabled = (await send({{ what: "getEnabledRulesets" }})) || [];
  const wanted = [...new Set([...enabled, ...{lists}])];
  if (wanted.length !== enabled.length) {{
    await send({{ what: "applyRulesets", enabledRulesets: wanted }});
  }}
  return "niveau " + level + ", " + wanted.length + " listes";
}})()"#
    )
}
