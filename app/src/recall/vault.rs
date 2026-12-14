//! Le coffre : un système de fichiers SQLite (VFS) qui chiffre tout ce qu'il
//! pose sur le disque.
//!
//! L'index contient le texte des pages lues : bien plus bavard que
//! l'historique. Chaque page de 4 Kio de la base est donc chiffrée en
//! AES-256-XTS (le mode des disques, celui de BitLocker) par Windows lui-même
//! (CNG), avec une clé tirée au hasard. Cette clé est gardée dans `recall.key`,
//! scellée par Windows pour la session courante (DPAPI), comme `account.bin`.
//!
//! - Base : tout est chiffré, en-tête compris.
//! - Journal de retour arrière : les copies de pages sont chiffrées ; seuls les
//!   numéros de page et les sommes de contrôle restent en clair.
//! - Fichiers provisoires de SQLite : en mémoire, jamais sur le disque.
//!
//! Ce que ça ne protège pas : un programme qui tourne déjà dans la même session
//! Windows peut demander la même clé, comme pour tout ce que DPAPI protège.

use std::{
    collections::HashMap,
    ffi::{CStr, c_char, c_int, c_void},
    fs::{File, OpenOptions},
    os::windows::fs::{FileExt, OpenOptionsExt},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock},
};

use rusqlite::ffi;
use windows::Win32::Security::Cryptography::{
    BCRYPT_FLAGS, BCRYPT_HANDLE, BCRYPT_KEY_HANDLE, BCRYPT_MESSAGE_BLOCK_LENGTH, BCRYPT_XTS_AES_ALG_HANDLE, BCryptDecrypt, BCryptDestroyKey, BCryptEncrypt,
    BCryptGenerateSymmetricKey, BCryptSetProperty,
};

pub const NAME: &CStr = c"vela-vault";
pub const PAGE: usize = 4096;
/// Le numéro d'unité d'une page du journal ne croise jamais celui de la base.
const JOURNAL: u64 = 1 << 63;

// ------------------------------------------------------------- la clé

pub struct Cipher {
    key: Mutex<BCRYPT_KEY_HANDLE>,
}

// La poignée n'est utilisée que sous le verrou.
unsafe impl Send for Cipher {}
unsafe impl Sync for Cipher {}

impl Drop for Cipher {
    fn drop(&mut self) {
        if let Ok(key) = self.key.lock() {
            let _ = unsafe { BCryptDestroyKey(*key) };
        }
    }
}

impl Cipher {
    pub fn new(secret: &[u8]) -> Option<Self> {
        let mut key = BCRYPT_KEY_HANDLE::default();
        unsafe {
            BCryptGenerateSymmetricKey(BCRYPT_XTS_AES_ALG_HANDLE, &mut key, None, secret, 0).ok().ok()?;
            BCryptSetProperty(BCRYPT_HANDLE(key.0), BCRYPT_MESSAGE_BLOCK_LENGTH, &(PAGE as u32).to_le_bytes(), 0).ok().ok()?;
        }
        Some(Cipher { key: Mutex::new(key) })
    }

    pub fn run(&self, data: &[u8], unit: u64, out: &mut [u8], seal: bool) -> bool {
        let Ok(key) = self.key.lock() else { return false };
        let mut unit = unit.to_le_bytes();
        let mut done = 0;
        let status = unsafe {
            if seal {
                BCryptEncrypt(*key, Some(data), None, Some(&mut unit), Some(out), &mut done, BCRYPT_FLAGS(0))
            } else {
                BCryptDecrypt(*key, Some(data), None, Some(&mut unit), Some(out), &mut done, BCRYPT_FLAGS(0))
            }
        };
        status.is_ok() && done as usize == data.len()
    }
}

fn key_file(database: &Path) -> PathBuf {
    database.with_extension("key")
}

/// Les clés des bases ouvertes, par chemin de la base.
fn keys() -> &'static Mutex<HashMap<String, Arc<Cipher>>> {
    static KEYS: OnceLock<Mutex<HashMap<String, Arc<Cipher>>>> = OnceLock::new();
    KEYS.get_or_init(Default::default)
}

/// Prépare l'ouverture : lit la clé, ou en crée une. `Ok(true)` si la clé est
/// neuve : une base qui traînerait à côté est illisible et doit partir.
pub fn unlock(database: &Path) -> Result<bool, String> {
    register()?;
    let file = key_file(database);
    let known = std::fs::read(&file).ok().and_then(|sealed| crate::account::protect(&sealed, false)).filter(|secret| secret.len() == 64);
    let fresh = known.is_none();
    let secret = match known {
        Some(secret) => secret,
        None => {
            // Les deux moitiés d'une clé XTS doivent différer ; au hasard elles diffèrent.
            let secret = crate::account::random(64);
            let sealed = crate::account::protect(&secret, true).ok_or("Windows refuse de sceller la clé")?;
            std::fs::write(&file, sealed).map_err(|error| error.to_string())?;
            secret
        }
    };
    let cipher = Cipher::new(&secret).ok_or("chiffrement indisponible")?;
    keys().lock().map_err(|_| "clés")?.insert(database.to_string_lossy().to_string(), Arc::new(cipher));
    Ok(fresh)
}

/// Détruit la clé (écrasée puis effacée) : ce qui resterait de la base ou de
/// ses traces sur le disque ne se relit plus.
pub fn destroy(database: &Path) -> std::io::Result<()> {
    if let Ok(mut keys) = keys().lock() {
        keys.remove(database.to_string_lossy().as_ref());
    }
    let file = key_file(database);
    if let Ok(handle) = OpenOptions::new().write(true).open(&file) {
        let length = handle.metadata().map_or(0, |data| data.len()) as usize;
        let _ = handle.seek_write(&vec![0; length], 0);
        let _ = handle.sync_all();
    }
    gone(&file)
}

/// Efface un fichier ; qu'il n'existe pas n'est pas une erreur.
pub fn gone(file: &Path) -> std::io::Result<()> {
    match std::fs::remove_file(file) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

// ------------------------------------------------------------- les fichiers

enum Store {
    Database(File, Arc<Cipher>),
    Journal(File, Arc<Cipher>),
    Memory(Vec<u8>),
}

#[repr(C)]
struct Handle {
    base: ffi::sqlite3_file,
    store: *mut Store,
}

unsafe fn store<'a>(file: *mut ffi::sqlite3_file) -> &'a mut Store {
    unsafe { &mut *(*file.cast::<Handle>()).store }
}

/// Lit autant que possible ; rend le nombre d'octets lus.
fn fill(file: &File, out: &mut [u8], mut at: u64) -> std::io::Result<usize> {
    let mut done = 0;
    while done < out.len() {
        match file.seek_read(&mut out[done..], at)? {
            0 => break,
            count => {
                done += count;
                at += count as u64;
            }
        }
    }
    Ok(done)
}

fn pour(file: &File, mut data: &[u8], mut at: u64) -> std::io::Result<()> {
    while !data.is_empty() {
        let count = file.seek_write(data, at)?;
        data = &data[count..];
        at += count as u64;
    }
    Ok(())
}

unsafe extern "C" fn close(file: *mut ffi::sqlite3_file) -> c_int {
    unsafe {
        let handle = file.cast::<Handle>();
        if !(*handle).store.is_null() {
            drop(Box::from_raw((*handle).store));
            (*handle).store = std::ptr::null_mut();
        }
        (*handle).base.pMethods = std::ptr::null();
    }
    ffi::SQLITE_OK
}

unsafe extern "C" fn read(file: *mut ffi::sqlite3_file, out: *mut c_void, count: c_int, at: ffi::sqlite3_int64) -> c_int {
    let out = unsafe { std::slice::from_raw_parts_mut(out.cast::<u8>(), count as usize) };
    let at = at as u64;
    let done = match unsafe { store(file) } {
        Store::Memory(bytes) => {
            let start = (at as usize).min(bytes.len());
            let count = out.len().min(bytes.len() - start);
            out[..count].copy_from_slice(&bytes[start..start + count]);
            count
        }
        Store::Journal(file, cipher) => {
            let Ok(done) = fill(file, out, at) else { return ffi::SQLITE_IOERR_READ };
            if done == PAGE && out.len() == PAGE {
                let sealed = out.to_vec();
                if !cipher.run(&sealed, at | JOURNAL, out, false) {
                    return ffi::SQLITE_IOERR_READ;
                }
            }
            done
        }
        Store::Database(file, cipher) => {
            // SQLite ne lit que l'en-tête par petits bouts : la page entière
            // est déchiffrée, puis on lui en donne la part voulue.
            let mut done = 0;
            let mut sealed = [0u8; PAGE];
            let mut plain = [0u8; PAGE];
            while done < out.len() {
                let here = at + done as u64;
                let unit = here / PAGE as u64;
                let inside = (here % PAGE as u64) as usize;
                let Ok(got) = fill(file, &mut sealed, unit * PAGE as u64) else { return ffi::SQLITE_IOERR_READ };
                if got < PAGE {
                    break;
                }
                if !cipher.run(&sealed, unit, &mut plain, false) {
                    return ffi::SQLITE_IOERR_READ;
                }
                let part = (PAGE - inside).min(out.len() - done);
                out[done..done + part].copy_from_slice(&plain[inside..inside + part]);
                done += part;
            }
            done
        }
    };
    if done < out.len() {
        out[done..].fill(0);
        return ffi::SQLITE_IOERR_SHORT_READ;
    }
    ffi::SQLITE_OK
}

unsafe extern "C" fn write(file: *mut ffi::sqlite3_file, data: *const c_void, count: c_int, at: ffi::sqlite3_int64) -> c_int {
    let data = unsafe { std::slice::from_raw_parts(data.cast::<u8>(), count as usize) };
    let at = at as u64;
    let written = match unsafe { store(file) } {
        Store::Memory(bytes) => {
            let end = at as usize + data.len();
            if bytes.len() < end {
                bytes.resize(end, 0);
            }
            bytes[at as usize..end].copy_from_slice(data);
            Ok(())
        }
        Store::Journal(file, cipher) => {
            if data.len() == PAGE {
                let mut sealed = [0u8; PAGE];
                if !cipher.run(data, at | JOURNAL, &mut sealed, true) {
                    return ffi::SQLITE_IOERR_WRITE;
                }
                pour(file, &sealed, at)
            } else if data.len() <= 512 {
                pour(file, data, at) // en-tête, numéro de page, somme de contrôle
            } else {
                return ffi::SQLITE_IOERR_WRITE; // rien d'autre ne doit partir en clair
            }
        }
        Store::Database(file, cipher) => {
            if at % PAGE as u64 != 0 || data.len() % PAGE != 0 {
                return ffi::SQLITE_IOERR_WRITE;
            }
            let mut sealed = [0u8; PAGE];
            let mut result = Ok(());
            for (index, page) in data.chunks(PAGE).enumerate() {
                let unit = at / PAGE as u64 + index as u64;
                if !cipher.run(page, unit, &mut sealed, true) {
                    return ffi::SQLITE_IOERR_WRITE;
                }
                result = pour(file, &sealed, unit * PAGE as u64);
                if result.is_err() {
                    break;
                }
            }
            result
        }
    };
    match written {
        Ok(()) => ffi::SQLITE_OK,
        Err(error) if matches!(error.raw_os_error(), Some(112 | 39)) => ffi::SQLITE_FULL,
        Err(_) => ffi::SQLITE_IOERR_WRITE,
    }
}

unsafe extern "C" fn truncate(file: *mut ffi::sqlite3_file, size: ffi::sqlite3_int64) -> c_int {
    let done = match unsafe { store(file) } {
        Store::Memory(bytes) => {
            bytes.truncate(size as usize);
            Ok(())
        }
        Store::Database(file, _) | Store::Journal(file, _) => file.set_len(size as u64),
    };
    if done.is_ok() { ffi::SQLITE_OK } else { ffi::SQLITE_IOERR_TRUNCATE }
}

unsafe extern "C" fn sync(file: *mut ffi::sqlite3_file, _flags: c_int) -> c_int {
    let done = match unsafe { store(file) } {
        Store::Memory(_) => Ok(()),
        Store::Database(file, _) | Store::Journal(file, _) => file.sync_data(),
    };
    if done.is_ok() { ffi::SQLITE_OK } else { ffi::SQLITE_IOERR_FSYNC }
}

unsafe extern "C" fn file_size(file: *mut ffi::sqlite3_file, out: *mut ffi::sqlite3_int64) -> c_int {
    let size = match unsafe { store(file) } {
        Store::Memory(bytes) => Ok(bytes.len() as u64),
        Store::Database(file, _) | Store::Journal(file, _) => file.metadata().map(|data| data.len()),
    };
    match size {
        Ok(size) => {
            unsafe { *out = size as i64 };
            ffi::SQLITE_OK
        }
        Err(_) => ffi::SQLITE_IOERR_FSTAT,
    }
}

// Un seul fil, une seule connexion, une seule instance de Vela par dossier de
// données : il n'y a personne à tenir à l'écart.
unsafe extern "C" fn lock(_file: *mut ffi::sqlite3_file, _level: c_int) -> c_int {
    ffi::SQLITE_OK
}

unsafe extern "C" fn reserved(_file: *mut ffi::sqlite3_file, out: *mut c_int) -> c_int {
    unsafe { *out = 0 };
    ffi::SQLITE_OK
}

unsafe extern "C" fn control(_file: *mut ffi::sqlite3_file, _op: c_int, _arg: *mut c_void) -> c_int {
    ffi::SQLITE_NOTFOUND
}

unsafe extern "C" fn sector(_file: *mut ffi::sqlite3_file) -> c_int {
    512
}

unsafe extern "C" fn traits(_file: *mut ffi::sqlite3_file) -> c_int {
    0
}

/// Version 1 : pas de mémoire partagée ni de fichier projeté, qui
/// contourneraient le chiffrement. SQLite refuse donc tout seul le mode WAL.
static METHODS: ffi::sqlite3_io_methods = ffi::sqlite3_io_methods {
    iVersion: 1,
    xClose: Some(close),
    xRead: Some(read),
    xWrite: Some(write),
    xTruncate: Some(truncate),
    xSync: Some(sync),
    xFileSize: Some(file_size),
    xLock: Some(lock),
    xUnlock: Some(lock),
    xCheckReservedLock: Some(reserved),
    xFileControl: Some(control),
    xSectorSize: Some(sector),
    xDeviceCharacteristics: Some(traits),
    xShmMap: None,
    xShmLock: None,
    xShmBarrier: None,
    xShmUnmap: None,
    xFetch: None,
    xUnfetch: None,
};

unsafe fn path_of(name: *const c_char) -> Option<String> {
    if name.is_null() {
        return None;
    }
    unsafe { CStr::from_ptr(name) }.to_str().ok().map(str::to_string)
}

unsafe extern "C" fn open(_vfs: *mut ffi::sqlite3_vfs, name: *const c_char, file: *mut ffi::sqlite3_file, flags: c_int, out: *mut c_int) -> c_int {
    let handle = file.cast::<Handle>();
    unsafe {
        (*handle).base.pMethods = std::ptr::null();
        (*handle).store = std::ptr::null_mut();
    }
    let path = unsafe { path_of(name) };
    let kept = flags & (ffi::SQLITE_OPEN_MAIN_DB | ffi::SQLITE_OPEN_MAIN_JOURNAL) != 0;
    let opened = match path {
        Some(path) if kept => {
            let journal = flags & ffi::SQLITE_OPEN_MAIN_JOURNAL != 0;
            let database = if journal { path.trim_end_matches("-journal") } else { path.as_str() };
            let cipher = keys().lock().ok().and_then(|keys| keys.get(database).cloned());
            let Some(cipher) = cipher else { return ffi::SQLITE_CANTOPEN };
            // Partage en lecture seule : un autre programme ne peut pas écrire dedans.
            let opened = OpenOptions::new().read(true).write(true).create(flags & ffi::SQLITE_OPEN_CREATE != 0).share_mode(1).open(&path);
            match opened {
                Ok(file) if journal => Store::Journal(file, cipher),
                Ok(file) => Store::Database(file, cipher),
                Err(_) => return ffi::SQLITE_CANTOPEN,
            }
        }
        _ => Store::Memory(Vec::new()),
    };
    unsafe {
        (*handle).store = Box::into_raw(Box::new(opened));
        (*handle).base.pMethods = &METHODS;
        if !out.is_null() {
            *out = flags;
        }
    }
    ffi::SQLITE_OK
}

unsafe extern "C" fn delete(_vfs: *mut ffi::sqlite3_vfs, name: *const c_char, _sync: c_int) -> c_int {
    match unsafe { path_of(name) } {
        Some(path) if gone(Path::new(&path)).is_ok() => ffi::SQLITE_OK,
        _ => ffi::SQLITE_IOERR_DELETE,
    }
}

unsafe extern "C" fn access(_vfs: *mut ffi::sqlite3_vfs, name: *const c_char, _flags: c_int, out: *mut c_int) -> c_int {
    let there = unsafe { path_of(name) }.is_some_and(|path| Path::new(&path).exists());
    unsafe { *out = there.into() };
    ffi::SQLITE_OK
}

unsafe extern "C" fn full_path(_vfs: *mut ffi::sqlite3_vfs, name: *const c_char, size: c_int, out: *mut c_char) -> c_int {
    let bytes = unsafe { CStr::from_ptr(name) }.to_bytes_with_nul();
    if bytes.len() > size as usize {
        return ffi::SQLITE_CANTOPEN;
    }
    // Vela donne toujours un chemin complet.
    unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr().cast::<c_char>(), out, bytes.len()) };
    ffi::SQLITE_OK
}

/// Déclare le coffre à SQLite, une fois. Le hasard, l'heure et l'attente
/// viennent du système habituel.
fn register() -> Result<(), String> {
    static DONE: OnceLock<bool> = OnceLock::new();
    let done = *DONE.get_or_init(|| unsafe {
        if ffi::sqlite3_initialize() != ffi::SQLITE_OK {
            return false;
        }
        let system = ffi::sqlite3_vfs_find(std::ptr::null());
        if system.is_null() {
            return false;
        }
        let mut vfs = *system;
        vfs.iVersion = 2; // (sans les appels système remplaçables de la version 3)
        vfs.szOsFile = size_of::<Handle>() as c_int;
        vfs.mxPathname = 4096;
        vfs.pNext = std::ptr::null_mut();
        vfs.zName = NAME.as_ptr();
        vfs.xOpen = Some(open);
        vfs.xDelete = Some(delete);
        vfs.xAccess = Some(access);
        vfs.xFullPathname = Some(full_path);
        ffi::sqlite3_vfs_register(Box::into_raw(Box::new(vfs)), 0) == ffi::SQLITE_OK
    });
    if done { Ok(()) } else { Err("SQLite refuse le coffre".into()) }
}
