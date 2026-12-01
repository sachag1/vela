//! Vela comme navigateur par défaut de Windows.
//!
//! Windows ne laisse aucun programme se désigner lui-même : Vela s'inscrit
//! dans la liste des navigateurs (pour cet utilisateur seulement, sans droits
//! d'administrateur), puis ouvre la page des réglages de Windows où c'est à
//! la personne de confirmer. Rien n'est inscrit tant qu'on ne le demande pas.

use windows::Win32::UI::Shell::{SHChangeNotify, SHCNE_ASSOCCHANGED, SHCNF_IDLIST};
use windows_registry::{Key, CURRENT_USER};

/// Le nom sous lequel Vela s'inscrit, et celui de son type de document.
const NAME: &str = "Vela";
const PROG_ID: &str = "VelaHTML";

/// (`VELA_REGISTRY_TEST` : inscrit ailleurs, pour essayer sans toucher aux
/// vrais réglages de Windows)
fn root() -> String {
    if crate::dev::var("VELA_REGISTRY_TEST").is_some() {
        "Software\\VelaTest".to_string()
    } else {
        "Software".to_string()
    }
}

fn create(path: &str) -> Result<Key, String> {
    CURRENT_USER.create(format!("{}\\{path}", root())).map_err(|error| error.to_string())
}

fn set(key: &Key, name: &str, value: &str) -> Result<(), String> {
    key.set_string(name, value).map_err(|error| error.to_string())
}

/// Inscrit Vela parmi les navigateurs de cet utilisateur.
pub fn register() -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|error| error.to_string())?;
    let exe = exe.to_string_lossy();
    let icon = format!("{exe},0");
    let open = format!("\"{exe}\" \"%1\"");
    let description = crate::dev::t(
        "Un navigateur pour Windows, dans l'esprit d'Arc et de Zen.",
        "A browser for Windows, in the spirit of Arc and Zen.",
    );

    // Le type de document : ce que Windows lance pour un lien ou une page.
    let class = create(&format!("Classes\\{PROG_ID}"))?;
    set(&class, "", "Vela HTML Document")?;
    set(&class, "FriendlyTypeName", "Vela HTML Document")?;
    set(&create(&format!("Classes\\{PROG_ID}\\DefaultIcon"))?, "", &icon)?;
    set(&create(&format!("Classes\\{PROG_ID}\\shell\\open\\command"))?, "", &open)?;
    let application = create(&format!("Classes\\{PROG_ID}\\Application"))?;
    set(&application, "ApplicationName", NAME)?;
    set(&application, "ApplicationIcon", &icon)?;
    set(&application, "ApplicationDescription", description)?;

    // Le navigateur lui-même, et ce qu'il sait ouvrir.
    let client = format!("Clients\\StartMenuInternet\\{NAME}");
    set(&create(&client)?, "", NAME)?;
    set(&create(&format!("{client}\\DefaultIcon"))?, "", &icon)?;
    set(&create(&format!("{client}\\shell\\open\\command"))?, "", &format!("\"{exe}\""))?;
    let capabilities = create(&format!("{client}\\Capabilities"))?;
    set(&capabilities, "ApplicationName", NAME)?;
    set(&capabilities, "ApplicationIcon", &icon)?;
    set(&capabilities, "ApplicationDescription", description)?;
    set(&create(&format!("{client}\\Capabilities\\StartMenu"))?, "StartMenuInternet", NAME)?;
    let links = create(&format!("{client}\\Capabilities\\URLAssociations"))?;
    for scheme in ["http", "https"] {
        set(&links, scheme, PROG_ID)?;
    }
    let files = create(&format!("{client}\\Capabilities\\FileAssociations"))?;
    for extension in [".htm", ".html"] {
        set(&files, extension, PROG_ID)?;
    }
    set(&create("RegisteredApplications")?, NAME, &format!("{}\\{client}\\Capabilities", root()))?;
    Ok(())
}

/// Dit à Windows de relire la liste des programmes.
pub fn announce() {
    unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None) };
}

/// Vela est-il déjà inscrit parmi les navigateurs ?
pub fn registered() -> bool {
    CURRENT_USER
        .open(format!("{}\\RegisteredApplications", root()))
        .and_then(|key| key.get_string(NAME))
        .is_ok()
}

/// Après un déplacement du programme : l'inscription suit.
pub fn refresh() {
    if !registered() {
        return;
    }
    let Ok(exe) = std::env::current_exe() else { return };
    let current = CURRENT_USER
        .open(format!("{}\\Classes\\{PROG_ID}\\shell\\open\\command", root()))
        .and_then(|key| key.get_string(""))
        .unwrap_or_default();
    if !current.contains(exe.to_string_lossy().as_ref()) {
        let _ = register();
    }
}

/// Les liens du web s'ouvrent-ils avec Vela ?
pub fn is_default() -> bool {
    ["http", "https"].iter().all(|scheme| {
        CURRENT_USER
            .open(format!("{}\\Microsoft\\Windows\\Shell\\Associations\\UrlAssociations\\{scheme}\\UserChoice", root()))
            .and_then(|key| key.get_string("ProgId"))
            .is_ok_and(|choice| choice == PROG_ID)
    })
}

/// Ouvre la page de Windows où choisir le navigateur par défaut, sur Vela
/// quand Windows sait le faire (Windows 11).
///
/// Par un processus à part, lancé sans l'attendre : l'appel direct à Windows
/// (`ShellExecute`) peut ne jamais revenir, et figeait toute l'interface.
/// Pas par `explorer.exe <adresse>` : sur certains PC l'Explorateur ignore
/// l'adresse et ouvre simplement le dossier Documents.
pub fn open_windows_settings() {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let _ = std::process::Command::new("cmd.exe")
        .raw_arg(format!("/d /c start \"\" \"ms-settings:defaultapps?registeredAppUser={NAME}\""))
        .creation_flags(CREATE_NO_WINDOW)
        .spawn();
}
