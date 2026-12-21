//! Les extensions du Chrome Web Store : les trouver sur le disque, en installer
//! une depuis son lien, la retirer.
//!
//! Le moteur ne sait charger que des extensions décompressées, au format
//! récent (Manifest V3), dans `<données>/Extensions/<dossier>` (voir
//! `engine.rs`). Vela télécharge donc le CRX du Store, le décompresse à
//! côté, et le met en place d'un coup. Il ajoute au manifeste la clé publique
//! du CRX : sans elle, le moteur donnerait à l'extension un identifiant tiré
//! de son chemin, et ses adresses `chrome-extension://…` ne seraient plus
//! celles du Store.

use std::{
    fs,
    io::Read,
    path::{Component, Path, PathBuf},
    time::Duration,
};

use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::{dev::t, store};

/// Une extension trouvée dans le dossier des extensions.
#[derive(PartialEq)]
pub struct Installed {
    pub folder: String,
    pub name: String,
    pub version: String,
    /// Sa page d'options, relative à la racine de l'extension.
    pub options: Option<String>,
    /// Sa fenêtre (le clic sur son icône dans la barre d'outils d'un autre navigateur).
    pub popup: Option<String>,
}

const MAX_CRX: u64 = 60 * 1024 * 1024;

pub fn folder() -> PathBuf {
    crate::dev::var("VELA_EXTENSIONS_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| store::data_dir().join("Extensions"))
}

/// La date de modification du dossier : de quoi savoir s'il faut le relire.
pub fn stamp() -> Option<std::time::SystemTime> {
    fs::metadata(folder()).and_then(|meta| meta.modified()).ok()
}

/// Ce que contient le dossier des extensions, par nom.
pub fn list() -> Vec<Installed> {
    let Ok(entries) = fs::read_dir(folder()) else {
        return Vec::new();
    };
    let mut found: Vec<Installed> = entries
        .flatten()
        .filter(|entry| entry.path().is_dir())
        .filter_map(|entry| read_installed(&entry.path()))
        .collect();
    found.sort_by_key(|extension| extension.name.to_lowercase());
    found
}

fn read_manifest(path: &Path) -> Option<Value> {
    let text = fs::read_to_string(path.join("manifest.json")).ok()?;
    serde_json::from_str(text.trim_start_matches('\u{feff}')).ok()
}

fn read_installed(path: &Path) -> Option<Installed> {
    let folder = path.file_name()?.to_string_lossy().to_string();
    // Un dossier en cours de décompression n'est pas une extension.
    if folder.ends_with(".nouveau") {
        return None;
    }
    let manifest = read_manifest(path)?;
    let name = manifest["name"]
        .as_str()
        .map(|name| localized(path, &manifest, name))
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| folder.clone());
    let page = |value: &Value| value.as_str().filter(|page| !page.is_empty()).map(|page| page.trim_start_matches('/').to_string());
    Some(Installed {
        version: manifest["version"].as_str().unwrap_or_default().to_string(),
        options: page(&manifest["options_page"]).or_else(|| page(&manifest["options_ui"]["page"])),
        popup: page(&manifest["action"]["default_popup"]),
        folder,
        name,
    })
}

/// Résout un nom `__MSG_xxx__` avec les traductions de l'extension.
fn localized(path: &Path, manifest: &Value, name: &str) -> String {
    let Some(key) = name.strip_prefix("__MSG_").and_then(|rest| rest.strip_suffix("__")) else {
        return name.to_string();
    };
    let default = manifest["default_locale"].as_str().unwrap_or("en");
    for locale in [default, "en"] {
        let messages = fs::read_to_string(path.join("_locales").join(locale).join("messages.json"))
            .ok()
            .and_then(|text| serde_json::from_str::<Value>(text.trim_start_matches('\u{feff}')).ok());
        // Les clés des messages ne tiennent pas compte des majuscules.
        let found = messages
            .as_ref()
            .and_then(Value::as_object)
            .and_then(|messages| messages.iter().find(|(name, _)| name.eq_ignore_ascii_case(key)))
            .and_then(|(_, entry)| entry["message"].as_str());
        if let Some(message) = found {
            return message.to_string();
        }
    }
    name.to_string()
}

pub fn is_store_id(text: &str) -> bool {
    text.len() == 32 && text.bytes().all(|byte| (b'a'..=b'p').contains(&byte))
}

/// L'identifiant d'une extension d'après ce qu'on a collé : un lien de la
/// page de l'extension dans le Chrome Web Store, ou l'identifiant seul.
pub fn store_id(text: &str) -> Option<String> {
    let text = text.trim();
    if is_store_id(text) {
        return Some(text.to_string());
    }
    let lower = text.to_lowercase();
    if !(lower.contains("chromewebstore.google.com/detail/") || lower.contains("chrome.google.com/webstore/detail/")) {
        return None;
    }
    let rest = &text[lower.find("/detail/")? + "/detail/".len()..];
    let path = rest.split(['?', '#']).next()?;
    path.split('/').find(|part| is_store_id(part)).map(str::to_string)
}

// ---------- le CRX ----------

/// Sépare un CRX3 en son en-tête (un message protobuf) et son archive ZIP.
fn split_crx(bytes: &[u8]) -> Result<(&[u8], &[u8]), String> {
    let number = |at: usize| bytes.get(at..at + 4).map(|value| u32::from_le_bytes([value[0], value[1], value[2], value[3]]));
    if bytes.get(..4) != Some(b"Cr24") {
        return Err(t("Ce n'est pas une extension (fichier inattendu).", "That is not an extension (unexpected file).").into());
    }
    if number(4) != Some(3) {
        return Err(t("Format d'extension trop ancien.", "Extension format too old.").into());
    }
    let length = number(8).ok_or("en-tête CRX tronqué")? as usize;
    let end = 12usize.checked_add(length).filter(|end| *end <= bytes.len()).ok_or("en-tête CRX tronqué")?;
    Ok((&bytes[12..end], &bytes[end..]))
}

/// Un champ protobuf : un entier (lu par les tests seulement), ou une suite d'octets.
#[allow(dead_code)]
enum Field<'a> {
    Varint(u64),
    Bytes(&'a [u8]),
}

fn read_varint(data: &[u8], at: &mut usize) -> Option<u64> {
    let mut value = 0u64;
    for shift in (0..64).step_by(7) {
        let byte = *data.get(*at)?;
        *at += 1;
        value |= u64::from(byte & 0x7f) << shift;
        if byte & 0x80 == 0 {
            return Some(value);
        }
    }
    None
}

/// Les champs d'un message protobuf, dans l'ordre. S'arrête au premier
/// morceau illisible.
fn fields(data: &[u8]) -> Vec<(u64, Field<'_>)> {
    let mut found = Vec::new();
    let mut at = 0;
    while at < data.len() {
        let Some(tag) = read_varint(data, &mut at) else { break };
        let field = match tag & 7 {
            0 => read_varint(data, &mut at).map(Field::Varint),
            1 => data.get(at..at + 8).map(|bytes| {
                at += 8;
                Field::Bytes(bytes)
            }),
            2 => read_varint(data, &mut at).and_then(|length| {
                let end = at.checked_add(usize::try_from(length).ok()?)?;
                let bytes = data.get(at..end)?;
                at = end;
                Some(Field::Bytes(bytes))
            }),
            5 => data.get(at..at + 4).map(|bytes| {
                at += 4;
                Field::Bytes(bytes)
            }),
            _ => None,
        };
        match field {
            Some(field) => found.push((tag >> 3, field)),
            None => break,
        }
    }
    found
}

fn bytes_of<'a>(data: &'a [u8], number: u64) -> impl Iterator<Item = &'a [u8]> {
    fields(data).into_iter().filter_map(move |(field, value)| match value {
        Field::Bytes(bytes) if field == number => Some(bytes),
        _ => None,
    })
}

/// L'identifiant d'une extension d'après sa clé publique : les 16 premiers
/// octets de l'empreinte, un demi-octet par lettre de « a » à « p ».
fn id_of_key(key: &[u8]) -> String {
    Sha256::digest(key)[..16].iter().flat_map(|byte| [byte >> 4, byte & 15]).map(|half| (b'a' + half) as char).collect()
}

/// La clé publique (DER) de l'extension `id`, si le paquet est bien signé avec
/// elle. L'identifiant est l'empreinte de cette clé : une signature juste
/// prouve que le contenu est celui de l'extension demandée, d'où qu'il vienne.
fn verified_key(id: &str, header: &[u8], archive: &[u8]) -> Result<Vec<u8>, String> {
    let refused = || t("Signature de l'extension invalide : elle n'a pas été installée.", "The extension's signature is invalid: it was not installed.").to_string();
    let signed = bytes_of(header, 10000).next().ok_or_else(refused)?;
    // Ce qui est signé : une marque, l'en-tête signé et sa taille, l'archive.
    let mut hash = Sha256::new();
    hash.update(b"CRX3 SignedData\0");
    hash.update((signed.len() as u32).to_le_bytes());
    hash.update(signed);
    hash.update(archive);
    let digest = hash.finalize();
    // Les preuves RSA (champ 2) : {1: clé publique, 2: signature}. Les clés
    // d'extension du Store sont toutes RSA.
    bytes_of(header, 2)
        .filter_map(|proof| Some((bytes_of(proof, 1).next()?, bytes_of(proof, 2).next()?)))
        .find(|(key, signature)| id_of_key(key) == id && rsa_verifies(key, &digest, signature))
        .map(|(key, _)| key.to_vec())
        .ok_or_else(refused)
}

/// Une signature RSA (PKCS#1 v1.5, SHA-256) vérifiée par Windows.
fn rsa_verifies(key: &[u8], digest: &[u8], signature: &[u8]) -> bool {
    use windows::Win32::Security::Cryptography::{
        BCryptDestroyKey, BCryptVerifySignature, CryptDecodeObjectEx, CryptImportPublicKeyInfoEx2, BCRYPT_KEY_HANDLE, BCRYPT_PAD_PKCS1,
        BCRYPT_PKCS1_PADDING_INFO, BCRYPT_SHA256_ALGORITHM, CERT_PUBLIC_KEY_INFO, CRYPT_IMPORT_PUBLIC_KEY_FLAGS, X509_ASN_ENCODING,
        X509_PUBLIC_KEY_INFO,
    };
    // SAFETY: les tampons vivent pendant tous les appels ; `info` pointe dans
    // `decoded`, aligné sur 8 octets et assez grand (Windows refuse sinon).
    unsafe {
        let mut decoded = vec![0u64; 1024];
        let mut size = (decoded.len() * 8) as u32;
        if CryptDecodeObjectEx(X509_ASN_ENCODING, X509_PUBLIC_KEY_INFO, key, 0, None, Some(decoded.as_mut_ptr().cast()), &mut size).is_err() {
            return false;
        }
        let info = decoded.as_ptr().cast::<CERT_PUBLIC_KEY_INFO>();
        let mut handle = BCRYPT_KEY_HANDLE::default();
        if CryptImportPublicKeyInfoEx2(X509_ASN_ENCODING, info, CRYPT_IMPORT_PUBLIC_KEY_FLAGS(0), None, &mut handle).is_err() {
            return false;
        }
        let padding = BCRYPT_PKCS1_PADDING_INFO { pszAlgId: BCRYPT_SHA256_ALGORITHM };
        let valid = BCryptVerifySignature(handle, Some(std::ptr::from_ref(&padding).cast()), digest, signature, BCRYPT_PAD_PKCS1).is_ok();
        let _ = BCryptDestroyKey(handle);
        valid
    }
}

fn base64(data: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut text = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let group = chunk.iter().enumerate().fold(0u32, |group, (index, byte)| group | u32::from(*byte) << (16 - 8 * index));
        for index in 0..4 {
            if index <= chunk.len() {
                text.push(ALPHABET[(group >> (18 - 6 * index) & 63) as usize] as char);
            } else {
                text.push('=');
            }
        }
    }
    text
}

// ---------- installer, retirer ----------

fn download(id: &str) -> Result<Vec<u8>, String> {
    let url = format!(
        "https://clients2.google.com/service/update2/crx?response=redirect&acceptformat=crx2,crx3&prodversion=131.0.0.0&x=id%3D{id}%26uc"
    );
    // (le silence est limité, pas la durée : la connexion peut être lente)
    let response = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(30))
        .timeout_read(Duration::from_secs(30))
        .user_agent("vela-browser")
        .build()
        .get(&url)
        .call()
        .map_err(|error| format!("{} ({error})", t("Téléchargement impossible", "Download failed")))?;
    let mut bytes = Vec::new();
    response
        .into_reader()
        .take(MAX_CRX + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| format!("{} ({error})", t("Téléchargement interrompu", "Download interrupted")))?;
    if bytes.len() as u64 > MAX_CRX {
        return Err(t("Extension trop volumineuse (plus de 60 Mo).", "Extension too large (over 60 MB).").into());
    }
    if bytes.is_empty() {
        return Err(t("Le Chrome Web Store ne connaît pas cette extension.", "The Chrome Web Store does not know this extension.").into());
    }
    Ok(bytes)
}

/// Télécharge l'extension du Store, la décompresse et la met en place sous
/// son identifiant. Bloquant : à appeler hors du fil de l'interface.
pub fn install(id: &str) -> Result<Installed, String> {
    if !is_store_id(id) {
        return Err(t("Identifiant d'extension invalide.", "Invalid extension identifier.").into());
    }
    let bytes = download(id)?;
    let (header, archive) = split_crx(&bytes)?;
    let key = verified_key(id, header, archive)?;

    let parent = folder();
    fs::create_dir_all(&parent).map_err(|error| error.to_string())?;
    let staging = parent.join(format!("{id}.nouveau"));
    let target = parent.join(id);
    let _ = fs::remove_dir_all(&staging);
    fs::create_dir_all(&staging).map_err(|error| error.to_string())?;
    let prepared = prepare(archive, &staging, &key);
    if let Err(error) = prepared {
        let _ = fs::remove_dir_all(&staging);
        return Err(error);
    }
    if target.exists() {
        fs::remove_dir_all(&target).map_err(|error| format!("{} ({error})", t("Remplacement impossible", "Could not replace the old version")))?;
    }
    fs::rename(&staging, &target).map_err(|error| error.to_string())?;
    read_installed(&target).ok_or_else(|| "extension illisible".to_string())
}

/// Décompresse dans `staging`, vérifie le manifeste et y inscrit la clé.
fn prepare(archive: &[u8], staging: &Path, key: &[u8]) -> Result<(), String> {
    crate::blocker::unzip(archive, staging)?;
    // Le moteur refuse une extension décompressée qui contient ce dossier.
    let _ = fs::remove_dir_all(staging.join("_metadata"));
    let mut manifest = read_manifest(staging).ok_or(t("Manifeste de l'extension illisible.", "The extension's manifest is unreadable."))?;
    if manifest["manifest_version"].as_u64() != Some(3) {
        return Err(t(
            "Cette extension est d'un ancien format (Manifest V2) : le moteur de Vela ne sait charger que le format récent (Manifest V3).",
            "This extension uses the old format (Manifest V2): Vela's engine only loads the recent format (Manifest V3).",
        )
        .into());
    }
    manifest["key"] = Value::String(base64(key));
    let text = serde_json::to_string_pretty(&manifest).map_err(|error| error.to_string())?;
    fs::write(staging.join("manifest.json"), text).map_err(|error| error.to_string())
}

/// Supprime le dossier d'une extension, et seulement un dossier du dossier
/// des extensions.
pub fn remove(name: &str) -> Result<(), String> {
    let mut parts = Path::new(name).components();
    if !matches!((parts.next(), parts.next()), (Some(Component::Normal(_)), None)) {
        return Err("dossier refusé".into());
    }
    let path = folder().join(name);
    if !path.is_dir() {
        return Ok(());
    }
    fs::remove_dir_all(&path).map_err(|error| format!("{} ({error})", t("Suppression impossible", "Could not remove")))
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "eimadpbcbfnmbkopoojfekhnkhdbieeh";

    #[test]
    fn store_ids() {
        let new = format!("https://chromewebstore.google.com/detail/dark-reader/{ID}?hl=fr");
        assert_eq!(store_id(&new).as_deref(), Some(ID));
        let old = format!("https://chrome.google.com/webstore/detail/dark-reader/{ID}");
        assert_eq!(store_id(&old).as_deref(), Some(ID));
        assert_eq!(store_id(&format!("  {ID}\n")).as_deref(), Some(ID));
        assert_eq!(store_id(&format!("https://chromewebstore.google.com/detail/{ID}/")).as_deref(), Some(ID));
        assert_eq!(store_id("https://example.com/detail/dark-reader"), None);
        assert_eq!(store_id(&format!("https://example.com/detail/x/{ID}")), None);
        assert_eq!(store_id("eimadpbcbfnmbkopoojfekhnkhdbiee"), None);
        assert_eq!(store_id("zimadpbcbfnmbkopoojfekhnkhdbieeh"), None);
        assert_eq!(store_id("bonjour"), None);
    }

    #[test]
    fn base64_examples() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(b"foobar"), "Zm9vYmFy");
    }

    #[test]
    fn protobuf_reader() {
        // champ 1 = 150 (varint), champ 2 = "hi", champ 2 = "yo".
        let data = [0x08, 0x96, 0x01, 0x12, 2, b'h', b'i', 0x12, 2, b'y', b'o'];
        let all = fields(&data);
        assert_eq!(all.len(), 3);
        assert!(matches!(all[0], (1, Field::Varint(150))));
        let texts: Vec<&[u8]> = bytes_of(&data, 2).collect();
        assert_eq!(texts, [b"hi".as_slice(), b"yo".as_slice()]);
        // Un message coupé en deux ne donne que ce qui est entier.
        assert_eq!(fields(&data[..5]).len(), 1);
    }

    /// Un champ à longueur variable.
    fn field(number: u32, payload: &[u8]) -> Vec<u8> {
        let mut tag = number << 3 | 2;
        let mut out = Vec::new();
        while tag >= 0x80 {
            out.push((tag & 0x7f) as u8 | 0x80);
            tag >>= 7;
        }
        out.push(tag as u8);
        out.push(payload.len() as u8);
        out.extend_from_slice(payload);
        out
    }

    #[test]
    fn crx_header() {
        let key = b"une fausse cle publique".to_vec();
        let other = b"une autre cle".to_vec();
        let crx_id = Sha256::digest(&key)[..16].to_vec();
        let proof = |key: &[u8]| [field(1, key), field(2, b"signature")].concat();
        let header = [
            field(2, &proof(&other)),
            field(2, &proof(&key)),
            field(10000, &field(1, &crx_id)),
        ]
        .concat();
        let mut crx = b"Cr24".to_vec();
        crx.extend_from_slice(&3u32.to_le_bytes());
        crx.extend_from_slice(&(header.len() as u32).to_le_bytes());
        crx.extend_from_slice(&header);
        crx.extend_from_slice(b"PK-archive");

        let (cut, archive) = split_crx(&crx).unwrap();
        assert_eq!(cut, header);
        assert_eq!(archive, b"PK-archive");
        // La bonne clé, mais une signature inventée : refusé.
        assert!(verified_key(&id_of_key(&key), cut, archive).is_err());
        assert!(verified_key(ID, &[], archive).is_err());

        assert!(split_crx(b"PK\x03\x04").is_err());
        assert!(split_crx(&crx[..20]).is_err());
        let mut old = crx.clone();
        old[4] = 2;
        assert!(split_crx(&old).is_err());
    }

    /// Un vrai paquet, signé avec une clé jetable : accepté tel quel, refusé
    /// dès qu'un octet change ou sous un autre identifiant.
    #[test]
    fn signed_package() {
        const SIGNED: &str = "bdffmedeelndfajgnapgakfipmhiemhh";
        let crx = include_bytes!("fixtures/signed.crx");
        let (header, archive) = split_crx(crx).unwrap();
        let key = verified_key(SIGNED, header, archive).unwrap();
        assert_eq!(id_of_key(&key), SIGNED);
        assert!(verified_key(ID, header, archive).is_err());
        let mut changed = archive.to_vec();
        changed[40] ^= 1;
        assert!(verified_key(SIGNED, header, &changed).is_err());
    }
}
