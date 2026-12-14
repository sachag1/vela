//! Ce qui ne sert qu'aux essais, et la langue de l'interface.
//!
//! Les variables d'essai (`VELA_DEBUG_PORT`, `VELA_DEV_ACTIONS`,
//! `VELA_FAKE_VERSION`, `VELA_UPDATE_REPO`, `VELA_EXTENSIONS_DIR`,
//! `VELA_DOWNLOAD_DIR`) permettent
//! de piloter le navigateur de l'extérieur ou de changer d'où viennent ses
//! mises à jour. Une version publiée les ignore : elles n'existent que dans
//! un programme compilé avec `--features dev-tools`.

use std::sync::atomic::{AtomicBool, Ordering};

/// La valeur d'une variable d'essai, ou rien dans une version publiée.
pub fn var(name: &str) -> Option<String> {
    if cfg!(feature = "dev-tools") {
        std::env::var(name).ok()
    } else {
        None
    }
}

// (un atomique : le tour de bienvenue change la langue sans redémarrer)
static FRENCH: AtomicBool = AtomicBool::new(false);

/// Choisit la langue : celle demandée dans les réglages (« fr » ou « en »),
/// sinon celle de Windows. Français si Windows est en français, anglais sinon.
pub fn set_language(wanted: Option<&str>) {
    let french = match wanted {
        Some(language) => language.to_lowercase().starts_with("fr"),
        None => {
            // L'identifiant de langue de Windows : ses dix bits bas disent la
            // langue, 0x0C est le français.
            let language =
                unsafe { windows::Win32::Globalization::GetUserDefaultUILanguage() };
            language & 0x3ff == 0x0c
        }
    };
    FRENCH.store(french, Ordering::Relaxed);
}

/// Le texte dans la langue de l'interface.
pub fn t(french: &'static str, english: &'static str) -> &'static str {
    if FRENCH.load(Ordering::Relaxed) {
        french
    } else {
        english
    }
}
