//! Les mises à jour : Vela regarde s'il existe une version plus récente sur
//! GitHub et, si on le lui demande, la télécharge et se remplace.
//!
//! Rien n'est installé sans qu'on clique : au démarrage, puis toutes les
//! trente minutes tant qu'il reste ouvert, Vela ne fait que lire la dernière
//! version publiée. Le fichier téléchargé n'est installé que s'il porte la
//! signature de Vela (`vela.exe.sig`, voir [`verify`]) : l'empreinte SHA-256
//! que GitHub donne pour lui ne prouve que l'intégrité du transfert, pas
//! d'où vient le fichier. L'ancienne version est gardée à côté
//! (`vela-precedent.exe`).

use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
    time::Duration,
};

use ed25519_dalek::{Signature, VerifyingKey};
use sha2::{Digest, Sha256};

/// La clé publique (Ed25519) des mises à jour. Sa clé privée n'est pas dans
/// le dépôt : elle signe chaque version au moment de sa publication (voir
/// `.github/workflows/release.yml`). Qui prendrait la main sur le dépôt ou
/// sur le téléchargement ne pourrait donc pas faire installer son fichier.
const PUBLIC_KEY: &str = "b8b98b75fa781c83622f500300ed7552e91d2409469707c41b065e228caa23fc";

/// (`VELA_UPDATE_KEY` : la clé d'un dépôt d'essai, jamais dans une version publiée)
fn public_key() -> String {
    crate::dev::var("VELA_UPDATE_KEY").unwrap_or_else(|| PUBLIC_KEY.to_string())
}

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
    /// Le dossier des fichiers de cette version (`…/releases/download/<tag>`).
    base: String,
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
    let tag = release.get("tag_name").and_then(|tag| tag.as_str()).unwrap_or_default();
    let published = release
        .get("assets")
        .and_then(|assets| assets.as_array())
        .is_some_and(|assets| assets.iter().any(|asset| asset.get("name").and_then(|name| name.as_str()) == Some("vela.exe")));
    Ok(if published { release_at(tag, version) } else { None })
}

/// La version publiée sous cette étiquette. Les adresses sont construites
/// ici, jamais reprises d'une réponse : le fichier ne peut venir que des
/// versions publiées de ce dépôt.
fn release_at(tag: &str, version: String) -> Option<Release> {
    let plain = !tag.is_empty() && tag.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-');
    plain.then(|| Release {
        version,
        base: format!("https://github.com/{}/releases/download/{tag}", repository()),
    })
}

/// Sans l'API : `releases/latest` renvoie vers la page de la dernière
/// version, dont l'adresse donne le numéro.
fn check_without_api() -> Result<Option<Release>, String> {
    let page = get(&format!("https://github.com/{}/releases/latest", repository()))?;
    let tag = page
        .get_url()
        .rsplit_once("/releases/tag/")
        .map(|(_, tag)| tag.to_string())
        .ok_or("page des versions inattendue")?;
    let version = tag.trim_start_matches('v').to_string();
    if !newer(&version, &current()) {
        return Ok(None);
    }
    release_at(&tag, version).map(Some).ok_or_else(|| "page des versions inattendue".to_string())
}

/// Ce que la signature d'une version couvre : son numéro et l'empreinte de
/// son exécutable. Le numéro en fait partie pour qu'une ancienne version,
/// signée en son temps, ne puisse pas être resservie comme la dernière.
fn manifest(version: &str, sha256: &str) -> String {
    format!("vela-update\nversion={version}\nsha256={sha256}\n")
}

fn from_hex(text: &str) -> Option<Vec<u8>> {
    let text = text.trim();
    if text.len() % 2 != 0 || !text.is_ascii() {
        return None;
    }
    (0..text.len()).step_by(2).map(|at| u8::from_str_radix(&text[at..at + 2], 16).ok()).collect()
}

/// Ce fichier est-il bien la version `version` publiée par Vela ?
/// `signature` est le contenu de `vela.exe.sig` : la signature Ed25519, en
/// hexadécimal, de [`manifest`].
fn verify(bytes: &[u8], version: &str, signature: &str, key: &str) -> bool {
    let key = from_hex(key).and_then(|key| <[u8; 32]>::try_from(key).ok()).and_then(|key| VerifyingKey::from_bytes(&key).ok());
    let signature = from_hex(signature).and_then(|signature| <[u8; 64]>::try_from(signature).ok());
    let (Some(key), Some(signature)) = (key, signature) else {
        return false;
    };
    let signed = manifest(version, &format!("{:x}", Sha256::digest(bytes)));
    key.verify_strict(signed.as_bytes(), &Signature::from_bytes(&signature)).is_ok()
}

/// Télécharge la version, la vérifie et la met à la place de celle-ci.
/// Rend le chemin de l'exécutable à relancer.
pub fn install(release: &Release) -> Result<PathBuf, String> {
    let exe = std::env::current_exe().map_err(|error| error.to_string())?;
    let folder = exe.parent().ok_or("dossier introuvable")?;
    let incoming = folder.join("vela-nouveau.tmp");
    let previous = folder.join("vela-precedent.exe");
    // Jamais vers une version plus ancienne, même signée.
    if !newer(&release.version, &current()) {
        return Err(crate::dev::t("cette version n'est pas plus récente", "this version is not newer").into());
    }

    let mut signature = String::new();
    get(&format!("{}/vela.exe.sig", release.base))?
        .into_reader()
        .take(1024)
        .read_to_string(&mut signature)
        .map_err(|error| error.to_string())?;
    let mut bytes = Vec::new();
    get(&format!("{}/vela.exe", release.base))?
        .into_reader()
        .take(200 * 1024 * 1024)
        .read_to_end(&mut bytes)
        .map_err(|error| error.to_string())?;
    if !verify(&bytes, &release.version, &signature, &public_key()) {
        return Err(crate::dev::t(
            "le fichier téléchargé ne porte pas la signature de Vela : rien n'a été installé",
            "the downloaded file does not carry Vela's signature: nothing was installed",
        )
        .into());
    }
    let _ = fs::remove_file(&incoming);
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
    use super::*;

    #[test]
    fn compares_versions() {
        assert!(newer("0.2.0", "0.1.9"));
        assert!(newer("v0.10.0", "0.9.3"));
        assert!(newer("1.0", "0.9.9"));
        assert!(!newer("0.1.0", "0.1.0"));
        assert!(!newer("0.1.0", "0.1.1"));
    }

    /// Une signature faite comme le fait la publication (`openssl pkeyutl
    /// -sign -rawin`), avec la vraie clé, pour une version « 0.0.0 » qui ne
    /// peut jamais être installée.
    const SIGNATURE: &str = "6f685ba3bae7d3c72f32eb1793ba28523d073fcf97aaf619868f37d9170a920c2927b4e2773ed7d0879d760dddee3524dc769b4d161c8be269f789c7cd137e02";

    #[test]
    fn accepts_only_what_vela_signed() {
        assert!(verify(b"essai", "0.0.0", SIGNATURE, PUBLIC_KEY));
        assert!(verify(b"essai", "0.0.0", &format!("{SIGNATURE}\n"), PUBLIC_KEY));
        // Un autre fichier, ou le même sous un autre numéro de version.
        assert!(!verify(b"essai2", "0.0.0", SIGNATURE, PUBLIC_KEY));
        assert!(!verify(b"essai", "9.9.9", SIGNATURE, PUBLIC_KEY));
        // Une signature abîmée, absente, ou d'une autre clé.
        let mut other = SIGNATURE.to_string();
        other.replace_range(0..2, "70");
        assert!(!verify(b"essai", "0.0.0", &other, PUBLIC_KEY));
        assert!(!verify(b"essai", "0.0.0", "", PUBLIC_KEY));
        assert!(!verify(b"essai", "0.0.0", "pas de l'hexadécimal", PUBLIC_KEY));
        assert!(!verify(b"essai", "0.0.0", &"00".repeat(64), PUBLIC_KEY));
        assert!(!verify(b"essai", "0.0.0", SIGNATURE, &"00".repeat(32)));
        assert!(!verify(b"essai", "0.0.0", SIGNATURE, ""));
    }

    #[test]
    fn another_key_is_refused() {
        use ed25519_dalek::{Signer, SigningKey};
        let key = SigningKey::from_bytes(&[7u8; 32]);
        let signed = manifest("1.2.3", &format!("{:x}", Sha256::digest(b"programme")));
        let signature: String = key.sign(signed.as_bytes()).to_bytes().iter().map(|byte| format!("{byte:02x}")).collect();
        let public: String = key.verifying_key().to_bytes().iter().map(|byte| format!("{byte:02x}")).collect();
        assert!(verify(b"programme", "1.2.3", &signature, &public));
        assert!(!verify(b"programme", "1.2.3", &signature, PUBLIC_KEY));
    }

    #[test]
    fn release_addresses_stay_in_the_repository() {
        let release = release_at("v1.2.3", "1.2.3".into()).unwrap();
        assert!(release.base.ends_with("/releases/download/v1.2.3"));
        assert!(release.base.starts_with("https://github.com/"));
        assert!(release_at("", "1".into()).is_none());
        assert!(release_at("v1/../../autre", "1".into()).is_none());
        assert!(release_at("v1?x=1", "1".into()).is_none());
    }
}
