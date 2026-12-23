//! Vela comme navigateur par défaut de Windows.
//!
//! Windows ne laisse aucun programme se désigner lui-même : Vela s'inscrit
//! dans la liste des navigateurs (pour cet utilisateur seulement, sans droits
//! d'administrateur), puis ouvre la page des réglages de Windows où c'est à
//! la personne de confirmer. Seul « Ouvrir avec » (pages, PDF, Markdown) est
//! inscrit d'office, sans rien changer aux programmes par défaut.

use windows::Win32::UI::Shell::{SHChangeNotify, SHCNE_ASSOCCHANGED, SHCNF_IDLIST};
use windows_registry::{Key, CURRENT_USER};

/// Le nom sous lequel Vela s'inscrit, et celui de son type de document.
const NAME: &str = "Vela";
const PROG_ID: &str = "VelaHTML";

/// Les fichiers que Vela sait afficher, et le type de document de chacun.
/// (le PDF par le lecteur intégré du moteur, le Markdown mis en page par Vela)
pub const FILE_TYPES: &[(&str, &str)] = &[
    (".htm", PROG_ID),
    (".html", PROG_ID),
    (".xhtml", PROG_ID),
    (".svg", PROG_ID),
    (".pdf", "VelaPDF"),
    (".md", "VelaMarkdown"),
    (".markdown", "VelaMarkdown"),
];

/// Les types de document : (identifiant, nom affiché).
const CLASSES: &[(&str, &str)] = &[
    (PROG_ID, "Vela HTML Document"),
    ("VelaPDF", "Vela PDF Document"),
    ("VelaMarkdown", "Vela Markdown Document"),
];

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

fn description() -> &'static str {
    crate::dev::t(
        "Un navigateur pour Windows, dans l'esprit d'Arc et de Zen.",
        "A browser for Windows, in the spirit of Arc and Zen.",
    )
}

/// Propose Vela dans « Ouvrir avec » pour les pages, PDF et Markdown.
/// Fait d'office au démarrage : n'en fait pas le programme par défaut.
fn register_files() -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|error| error.to_string())?;
    let exe = exe.to_string_lossy();
    let icon = format!("{exe},0");
    let open = format!("\"{exe}\" \"%1\"");
    let description = description();

    // Le type de document : ce que Windows lance pour un lien ou une page.
    for (prog_id, label) in CLASSES {
        let class = create(&format!("Classes\\{prog_id}"))?;
        set(&class, "", label)?;
        set(&class, "FriendlyTypeName", label)?;
        set(&create(&format!("Classes\\{prog_id}\\DefaultIcon"))?, "", &icon)?;
        set(&create(&format!("Classes\\{prog_id}\\shell\\open\\command"))?, "", &open)?;
        let application = create(&format!("Classes\\{prog_id}\\Application"))?;
        set(&application, "ApplicationName", NAME)?;
        set(&application, "ApplicationIcon", &icon)?;
        set(&application, "ApplicationDescription", description)?;
    }
    // « Ouvrir avec » : Vela proposé pour ces fichiers, sans en devenir le
    // programme par défaut (c'est toujours à la personne de choisir).
    for (extension, prog_id) in FILE_TYPES {
        set(&create(&format!("Classes\\{extension}\\OpenWithProgids"))?, prog_id, "")?;
    }
    Ok(())
}

/// Inscrit Vela parmi les navigateurs de cet utilisateur.
pub fn register() -> Result<(), String> {
    register_files()?;
    let exe = std::env::current_exe().map_err(|error| error.to_string())?;
    let exe = exe.to_string_lossy();
    let icon = format!("{exe},0");
    let description = description();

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
    for (extension, prog_id) in FILE_TYPES {
        set(&files, extension, prog_id)?;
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

/// Le programme d'une commande inscrite (`"C:\…\vela.exe" "%1"`).
fn command_exe(command: &str) -> &str {
    command.trim_start_matches('"').split('"').next().unwrap_or_default()
}

/// Au démarrage : « Ouvrir avec » propose Vela, et l'inscription suit le
/// programme s'il a été déplacé. Rien n'est écrit quand tout est à jour, ni
/// quand un autre Vela, toujours là, est inscrit : une copie lancée une fois
/// (un essai, une ancienne version) ne prend pas la place de celui dont on se
/// sert. Se désigner exprès comme navigateur reste possible (`register`).
pub fn refresh() {
    let Ok(exe) = std::env::current_exe() else { return };
    let current = CURRENT_USER
        .open(format!("{}\\Classes\\VelaMarkdown\\shell\\open\\command", root()))
        .and_then(|key| key.get_string(""))
        .unwrap_or_default();
    let registered_exe = std::path::Path::new(command_exe(&current));
    if registered_exe == exe || registered_exe.is_file() {
        return;
    }
    let written = if registered() { register() } else { register_files() };
    if written.is_ok() {
        announce();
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

#[cfg(test)]
mod tests {
    use super::command_exe;

    #[test]
    fn the_registered_program_is_read_from_its_command() {
        assert_eq!(command_exe("\"C:\\Mes outils\\vela.exe\" \"%1\""), "C:\\Mes outils\\vela.exe");
        assert_eq!(command_exe(""), "");
    }
}
