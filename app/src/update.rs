//! Les mises à jour : Vela regarde s'il existe une version plus récente sur
//! GitHub et, si on le lui demande, la télécharge et se remplace.
//!
//! Rien n'est installé sans qu'on clique : au démarrage, puis toutes les
//! trente minutes tant qu'il reste ouvert, Vela ne fait que lire la dernière
//! version publiée. Le fichier téléchargé est vérifié contre
//! l'empreinte SHA-256 que GitHub donne pour lui avant de remplacer quoi que
//! ce soit, et l'ancienne version est gardée à côté (`vela-precedent.exe`).

use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
    time::Duration,
};

use sha2::{Digest, Sha256};

/// La version de ce programme.
pub fn current() -> String {
    // (`VELA_FAKE_VERSION` : pour essayer la mise à jour sans attendre une vraie)
    crate::dev::var("VELA_FAKE_VERSION").unwrap_or_else(|| env!("CARGO_PKG_VERSION").to_string())
}

fn repository() -> String {
    crate::dev::var("VELA_UPDATE_REPO").unwrap_or_else(|| "sachag1/vela".to_string())
}

#[derive(Clone, Debug)]
pub struct Release {
    pub version: String,
    url: String,
    sha256: String,
}

fn numbers(version: &str) -> Vec<u64> {
    version
        .trim_start_matches('v')
        .split(['.', '-', '+'])
        .map_while(|part| part.parse().ok())
        .collect()
}

/// `candidate` est-elle une version plus récente que `current` ?
pub fn newer(candidate: &str, current: &str) -> bool {
    numbers(candidate) > numbers(current)
}

fn get(url: &str) -> Result<ureq::Response, String> {
    ureq::get(url)
        .set("User-Agent", "vela-browser")
        .set("Accept", "application/vnd.github+json")
        .timeout(Duration::from_secs(20))
        .call()
        .map_err(|error| error.to_string())
}

/// La dernière version publiée, si elle est plus récente que celle-ci.
/// Bloquant : à appeler hors du fil de l'interface.
/// Une erreur : la recherche n'a pas abouti (réseau, GitHub injoignable),
/// à ne pas confondre avec « rien de nouveau ».
pub fn check() -> Result<Option<Release>, String> {
    match check_with_api() {
        Ok(found) => Ok(found),
        // L'API de GitHub n'accepte que 60 demandes par heure et par adresse :
        // au-delà, la page publique des versions, qui n'a pas cette limite.
        Err(error) => check_without_api().map_err(|other| format!("{error} / {other}")),
    }
}

fn check_with_api() -> Result<Option<Release>, String> {
    let url = format!("https://api.github.com/repos/{}/releases/latest", repository());
    let body = get(&url)?.into_string().map_err(|error| error.to_string())?;
    let release: serde_json::Value = serde_json::from_str(&body).map_err(|error| error.to_string())?;
    let version = release
        .get("tag_name")
        .and_then(|tag| tag.as_str())
        .ok_or("réponse sans version")?
        .trim_start_matches('v')
        .to_string();
    if !newer(&version, &current()) {
        return Ok(None);
    }
    Ok(release_from_api(&release, version))
}

/// Sans l'API : `releases/latest` renvoie vers la page de la dernière
/// version, dont l'adresse donne le numéro ; l'empreinte est publiée à côté
/// de l'exécutable (`vela.exe.sha256`).
fn check_without_api() -> Result<Option<Release>, String> {
    let page = get(&format!("https://github.com/{}/releases/latest", repository()))?;
    let tag = page
        .get_url()
        .rsplit_once("/releases/tag/")
        .map(|(_, tag)| tag.to_string())
        .filter(|tag| !tag.is_empty() && tag.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-'))
        .ok_or("page des versions inattendue")?;
    let version = tag.trim_start_matches('v').to_string();
    if !newer(&version, &current()) {
        return Ok(None);
    }
    let base = format!("https://github.com/{}/releases/download/{tag}", repository());
    let text = get(&format!("{base}/vela.exe.sha256"))?.into_string().map_err(|error| error.to_string())?;
    let sha256 = text.split_whitespace().next().unwrap_or_default().to_lowercase();
    if sha256.len() != 64 || !sha256.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err("empreinte illisible".into());
    }
    Ok(Some(Release {
        version,
        url: format!("{base}/vela.exe"),
        sha256,
    }))
}

fn release_from_api(release: &serde_json::Value, version: String) -> Option<Release> {
    let asset = release
        .get("assets")?
        .as_array()?
        .iter()
        .find(|asset| asset.get("name").and_then(|name| name.as_str()) == Some("vela.exe"))?;
    let sha256 = asset
        .get("digest")
        .and_then(|digest| digest.as_str())
        .and_then(|digest| digest.strip_prefix("sha256:"))?
        .to_lowercase();
    // Le fichier ne peut venir que des versions publiées de ce dépôt.
    let url = asset.get("browser_download_url")?.as_str()?.to_string();
    if !url.starts_with(&format!("https://github.com/{}/releases/download/", repository())) {
        return None;
    }
    Some(Release {
        version,
        url,
        sha256,
    })
}

/// Télécharge la version, la vérifie et la met à la place de celle-ci.
/// Rend le chemin de l'exécutable à relancer.
pub fn install(release: &Release) -> Result<PathBuf, String> {
    let exe = std::env::current_exe().map_err(|error| error.to_string())?;
    let folder = exe.parent().ok_or("dossier introuvable")?;
    let incoming = folder.join("vela-nouveau.tmp");
    let previous = folder.join("vela-precedent.exe");

    let mut bytes = Vec::new();
    get(&release.url)?
        .into_reader()
        .take(200 * 1024 * 1024)
        .read_to_end(&mut bytes)
        .map_err(|error| error.to_string())?;
    let found = format!("{:x}", Sha256::digest(&bytes));
    if found != release.sha256 {
        return Err(crate::dev::t(
            "le fichier téléchargé ne correspond pas à son empreinte",
            "the downloaded file does not match its checksum",
        )
        .into());
    }
    fs::write(&incoming, &bytes).map_err(|error| error.to_string())?;
    swap(&exe, &incoming, &previous)?;
    Ok(exe)
}

/// Windows laisse renommer un programme en cours d'exécution : l'ancien
/// s'écarte, le nouveau prend son nom.
fn swap(exe: &Path, incoming: &Path, previous: &Path) -> Result<(), String> {
    let _ = fs::remove_file(previous);
    fs::rename(exe, previous).map_err(|error| format!("impossible d'écarter l'ancienne version : {error}"))?;
    if let Err(error) = fs::rename(incoming, exe) {
        // On remet l'ancienne à sa place plutôt que de rester sans programme.
        let _ = fs::rename(previous, exe);
        return Err(format!("impossible de placer la nouvelle version : {error}"));
    }
    Ok(())
}

/// Lance la nouvelle version, qui attendra la fin de celle-ci avant d'ouvrir
/// le profil.
pub fn relaunch(exe: &Path) {
    let _ = std::process::Command::new(exe)
        .env("VELA_WAIT_PID", std::process::id().to_string())
        .env_remove("VELA_FAKE_VERSION")
        .spawn();
}

#[cfg(test)]
mod tests {
    use super::newer;

    #[test]
    fn compares_versions() {
        assert!(newer("0.2.0", "0.1.9"));
        assert!(newer("v0.10.0", "0.9.3"));
        assert!(newer("1.0", "0.9.9"));
        assert!(!newer("0.1.0", "0.1.0"));
        assert!(!newer("0.1.0", "0.1.1"));
    }
}
