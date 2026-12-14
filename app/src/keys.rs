//! Les commandes de Vela et leurs raccourcis.
//!
//! Ce sont ceux d'Orbit (`app/src/actions.rs`), Cmd devenant Ctrl, avec les
//! habitudes de Windows là où elles diffèrent (Ctrl+Tab passe à l'onglet
//! suivant, Alt+flèches pour l'historique, F5, F11).
//!
//! Une seule table sert aux deux chemins par lesquels une touche arrive :
//! gpui quand le focus est dans l'interface, WebView2 quand il est dans la page.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    NewTab,
    /// Une fenêtre de navigation privée.
    PrivateWindow,
    FocusAddress,
    CloseTab,
    ReopenTab,
    TogglePin,
    DuplicateTab,
    CopyUrl,
    ToggleSidebar,
    ClearUnpinned,
    SelectTab(usize),
    LastTab,
    NextTab,
    PreviousTab,
    NextSpace,
    PreviousSpace,
    SelectSpace(usize),
    Back,
    Forward,
    Reload,
    HardReload,
    Fullscreen,
    AskAi,
    DevTools,
    AdBlocker,
    Settings,
    Tour,
    /// La vue des téléchargements.
    Downloads,
    History,
    SearchPages,
    /// Met ou retire la page des favoris.
    ToggleBookmark,
    /// La page des favoris.
    Bookmarks,
    ClosedTabs,
    /// La recherche dans la page : ouvrir la barre, aller au suivant ou au précédent.
    Tweaks,
    Find,
    FindNext,
    FindPrevious,
    ZoomIn,
    ZoomOut,
    ZoomReset,
    Print,
    Reader,
    Translate,
    SplitToggle,
    /// Les réglages, à la section Données, puis Liens.
    ImportBrowser,
    LinkRules,
    /// La vue d'ensemble des onglets.
    Overview,
    /// La capture de la page : le choix de ce qu'on prend.
    Capture,
    /// Sort la vidéo de la page dans une petite fenêtre, ou l'y remet.
    FloatVideo,
    Tidy,
}

/// La commande d'une combinaison de touches. `key` : le nom gpui de la touche
/// (« t », « tab », « left », « f5 »…).
pub fn command_for(ctrl: bool, shift: bool, alt: bool, key: &str) -> Option<Command> {
    use Command::*;
    Some(match (ctrl, shift, alt, key) {
        (true, false, false, "t") => NewTab,
        (true, false, false, "l") | (false, false, false, "f6") => FocusAddress,
        (true, false, false, "w") | (true, false, false, "f4") => CloseTab,
        (true, true, false, "t") => ReopenTab,
        (true, true, false, "n") => PrivateWindow,
        (true, false, false, "d") => TogglePin,
        (true, true, false, "c") => CopyUrl,
        (true, false, false, "s") => ToggleSidebar,
        (true, true, false, "k") => ClearUnpinned,
        (true, false, false, "9") => LastTab,
        (true, false, false, "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8") => {
            SelectTab(key.parse::<usize>().ok()? - 1)
        }
        (false, false, true, "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9") => {
            SelectSpace(key.parse::<usize>().ok()? - 1)
        }
        (true, false, false, "tab") | (true, false, true, "down") | (true, false, false, "pagedown") => NextTab,
        (true, true, false, "tab") | (true, false, true, "up") | (true, false, false, "pageup") => PreviousTab,
        (true, false, true, "right") => NextSpace,
        (true, false, true, "left") => PreviousSpace,
        (false, false, true, "left") | (true, false, false, "[") => Back,
        (false, false, true, "right") | (true, false, false, "]") => Forward,
        (true, false, false, "r") | (false, false, false, "f5") => Reload,
        (true, true, false, "r") | (true, false, false, "f5") => HardReload,
        (false, false, false, "f11") => Fullscreen,
        (true, false, false, "e") => AskAi,
        (true, false, false, ",") => Settings,
        (true, false, false, "j") => Downloads,
        (true, false, false, "h") => History,
        (true, true, false, "d") => ToggleBookmark,
        (true, true, false, "o") => Bookmarks,
        (true, false, false, "f") => Find,
        (true, true, false, "b") => Tweaks,
        (false, false, false, "f3") => FindNext,
        (false, true, false, "f3") => FindPrevious,
        (true, _, false, "=" | "+") => ZoomIn,
        (true, false, false, "-") => ZoomOut,
        (true, false, false, "0") => ZoomReset,
        (true, false, false, "p") => Print,
        (true, true, false, "l") => Reader,
        (true, true, false, "e") => SplitToggle,
        (true, true, false, "a") => Overview,
        (true, true, false, "s") => Capture,
        (true, true, false, "p") => FloatVideo,
        _ => return None,
    })
}

/// Le nom gpui d'une touche virtuelle de Windows, pour les seules touches qui
/// portent un raccourci.
pub fn key_name(vk: u32) -> Option<&'static str> {
    Some(match vk {
        0x09 => "tab",
        0x21 => "pageup",
        0x22 => "pagedown",
        0x25 => "left",
        0x26 => "up",
        0x27 => "right",
        0x28 => "down",
        0x30..=0x39 => ["0", "1", "2", "3", "4", "5", "6", "7", "8", "9"][(vk - 0x30) as usize],
        0x42 => "b",
        0x41 => "a",
        0x43 => "c",
        0x44 => "d",
        0x45 => "e",
        0x4A => "j",
        0x48 => "h",
        0x46 => "f",
        0x4B => "k",
        0x4E => "n",
        0x4F => "o",
        0x4C => "l",
        0x50 => "p",
        0x52 => "r",
        0x53 => "s",
        0x54 => "t",
        0x57 => "w",
        0x72 => "f3",
        0x60 => "0",
        0x6B => "+",
        0x6D => "-",
        0x73 => "f4",
        0x74 => "f5",
        0x75 => "f6",
        0x7A => "f11",
        0xBB => "=",
        0xBC => ",",
        0xBD => "-",
        0xDB => "[",
        0xDD => "]",
        _ => return None,
    })
}

/// Les commandes offertes dans la barre de commande : nom français, nom
/// anglais, raccourci (« Maj » y devient « Shift » en anglais).
pub const PALETTE: &[(Command, &str, &str, &str)] = &[
    (Command::NewTab, "Nouvel onglet", "New Tab", "Ctrl+T"),
    (Command::PrivateWindow, "Nouvelle fenêtre privée", "New Private Window", "Ctrl+Maj+N"),
    (Command::CloseTab, "Fermer l'onglet", "Close Tab", "Ctrl+W"),
    (Command::ReopenTab, "Rouvrir l'onglet fermé", "Reopen Closed Tab", "Ctrl+Maj+T"),
    (Command::TogglePin, "Épingler / désépingler l'onglet", "Pin / Unpin Tab", "Ctrl+D"),
    (Command::DuplicateTab, "Dupliquer l'onglet", "Duplicate Tab", ""),
    (Command::CopyUrl, "Copier l'adresse (sans traceurs)", "Copy URL (without trackers)", "Ctrl+Maj+C"),
    (Command::ToggleSidebar, "Afficher / masquer la barre latérale", "Toggle Sidebar", "Ctrl+S"),
    (Command::ClearUnpinned, "Fermer les onglets non épinglés", "Close Unpinned Tabs", "Ctrl+Maj+K"),
    (Command::NextSpace, "Espace suivant", "Next Space", "Ctrl+Alt+→"),
    (Command::PreviousSpace, "Espace précédent", "Previous Space", "Ctrl+Alt+←"),
    (Command::Back, "Page précédente", "Back", "Alt+←"),
    (Command::Forward, "Page suivante", "Forward", "Alt+→"),
    (Command::Reload, "Recharger", "Reload", "Ctrl+R"),
    (Command::HardReload, "Recharger sans le cache", "Hard Reload", "Ctrl+Maj+R"),
    (Command::Fullscreen, "Plein écran", "Full Screen", "F11"),
    (Command::DevTools, "Outils de développement", "Developer Tools", "F12"),
    (Command::AdBlocker, "Réglages du bloqueur de publicité", "Ad Blocker Settings", ""),
    (Command::Downloads, "Téléchargements", "Downloads", "Ctrl+J"),
    (Command::History, "Historique", "History", "Ctrl+H"),
    (Command::SearchPages, "Chercher dans vos pages", "Search your pages", ""),
    (Command::ToggleBookmark, "Ajouter aux favoris / Retirer des favoris", "Add to Bookmarks / Remove from Bookmarks", "Ctrl+Maj+D"),
    (Command::Bookmarks, "Favoris", "Bookmarks", "Ctrl+Maj+O"),
    (Command::ClosedTabs, "Onglets fermés récemment", "Recently Closed Tabs", ""),
    (Command::Find, "Rechercher dans la page", "Find in Page", "Ctrl+F"),
    (Command::Tweaks, "Retouches : masquer un élément, couleurs, texte du site", "Tweaks: Hide an Element, Site Colours and Text", "Ctrl+Maj+B"),
    (Command::ZoomIn, "Zoom avant", "Zoom In", "Ctrl++"),
    (Command::ZoomOut, "Zoom arrière", "Zoom Out", "Ctrl+-"),
    (Command::ZoomReset, "Zoom à 100 %", "Actual Size", "Ctrl+0"),
    (Command::Print, "Imprimer la page", "Print Page", "Ctrl+P"),
    (Command::Reader, "Mode lecture", "Reader Mode", "Ctrl+Maj+L"),
    (Command::Translate, "Traduire avec Google", "Translate with Google", ""),
    (Command::SplitToggle, "Pages côte à côte", "Side by Side", "Ctrl+Maj+E"),
    (Command::Overview, "Vue d'ensemble des onglets", "Tab Overview", "Ctrl+Maj+A"),
    (Command::Capture, "Capturer la page", "Capture Page", "Ctrl+Maj+S"),
    (Command::FloatVideo, "Vidéo flottante", "Floating Video", "Ctrl+Maj+P"),
    (Command::Tidy, "Ranger mes onglets", "Tidy My Tabs", ""),
    (Command::Settings, "Réglages", "Settings", "Ctrl+,"),
    (Command::Tour, "Tour de bienvenue", "Welcome Tour", ""),
    (Command::ImportBrowser, "Importer depuis Arc ou un autre navigateur", "Import from Arc or Another Browser", ""),
    (Command::LinkRules, "Ouvrir un site toujours dans le même espace", "Always Open a Site in the Same Space", ""),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn downloads_shortcut_from_both_paths() {
        assert_eq!(command_for(true, false, false, "j"), Some(Command::Downloads));
        assert_eq!(key_name(0x4A).and_then(|name| command_for(true, false, false, name)), Some(Command::Downloads));
        assert_eq!(command_for(true, false, false, "h"), Some(Command::History));
        assert_eq!(key_name(0x48).and_then(|name| command_for(true, false, false, name)), Some(Command::History));
    }

    #[test]
    fn capture_and_floating_video_from_both_paths() {
        let page = |vk| key_name(vk).and_then(|name| command_for(true, true, false, name));
        assert_eq!(page(0x53), Some(Command::Capture));
        assert_eq!(page(0x50), Some(Command::FloatVideo));
    }

    #[test]
    fn bookmark_shortcuts_leave_ctrl_d_to_pinning() {
        assert_eq!(command_for(true, false, false, "d"), Some(Command::TogglePin));
        assert_eq!(command_for(true, true, false, "d"), Some(Command::ToggleBookmark));
        assert_eq!(command_for(true, true, false, "o"), Some(Command::Bookmarks));
        assert_eq!(key_name(0x4F).and_then(|name| command_for(true, true, false, name)), Some(Command::Bookmarks));
        assert_eq!(key_name(0x44).and_then(|name| command_for(true, true, false, name)), Some(Command::ToggleBookmark));
    }

    #[test]
    fn find_shortcuts_from_both_paths() {
        assert_eq!(command_for(true, false, false, "f"), Some(Command::Find));
        assert_eq!(key_name(0x42).and_then(|name| command_for(true, true, false, name)), Some(Command::Tweaks));
        assert_eq!(key_name(0x46).and_then(|name| command_for(true, false, false, name)), Some(Command::Find));
        assert_eq!(key_name(0x72).and_then(|name| command_for(false, false, false, name)), Some(Command::FindNext));
        assert_eq!(key_name(0x72).and_then(|name| command_for(false, true, false, name)), Some(Command::FindPrevious));
    }

    #[test]
    fn zoom_shortcuts_from_both_paths() {
        let page = |vk: u32, shift: bool| key_name(vk).and_then(|name| command_for(true, shift, false, name));
        assert_eq!(page(0xBB, false), Some(Command::ZoomIn));
        assert_eq!(page(0xBB, true), Some(Command::ZoomIn));
        assert_eq!(page(0x6B, false), Some(Command::ZoomIn));
        assert_eq!(page(0xBD, false), Some(Command::ZoomOut));
        assert_eq!(page(0x6D, false), Some(Command::ZoomOut));
        assert_eq!(page(0x30, false), Some(Command::ZoomReset));
        assert_eq!(page(0x60, false), Some(Command::ZoomReset));
        assert_eq!(command_for(true, false, false, "+"), Some(Command::ZoomIn));
    }

    #[test]
    fn print_shortcut_from_both_paths() {
        assert_eq!(command_for(true, false, false, "p"), Some(Command::Print));
        assert_eq!(key_name(0x50).and_then(|name| command_for(true, false, false, name)), Some(Command::Print));
    }

    #[test]
    fn reader_shortcut_from_both_paths() {
        assert_eq!(command_for(true, true, false, "l"), Some(Command::Reader));
        assert_eq!(key_name(0x45).and_then(|name| command_for(true, true, false, name)), Some(Command::SplitToggle));
        assert_eq!(key_name(0x41).and_then(|name| command_for(true, true, false, name)), Some(Command::Overview));
        assert_eq!(key_name(0x4C).and_then(|name| command_for(true, true, false, name)), Some(Command::Reader));
        // (sans Maj, Ctrl+L reste la barre d'adresse)
        assert_eq!(command_for(true, false, false, "l"), Some(Command::FocusAddress));
    }

    #[test]
    fn private_window_shortcut() {
        assert_eq!(command_for(true, true, false, "n"), Some(Command::PrivateWindow));
        // Ctrl+N seul n'est pas pris, et la touche N est connue du chemin de la page.
        assert_eq!(command_for(true, false, false, "n"), None);
        assert_eq!(key_name(0x4E), Some("n"));
    }
}
