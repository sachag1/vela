//! L'arrivée depuis Arc : ce que `import_arc` a lu trouve sa place dans la
//! fenêtre, sans rien écraser ni doubler, et un compte rendu reste affiché
//! dans Réglages > Données.

use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
};

use gpui::{AnyElement, AppContext, Context, PathPromptOptions, SharedString};

use super::{Browser, Kind, Tab, TabId};
use crate::{
    dev::t,
    import::{self, Imported, Source},
    import_arc::{self, Sidebar},
    store::{SavedFolder, SavedSpace},
};

/// Ce qu'une reprise a changé.
#[derive(Debug, Default, PartialEq)]
pub(super) struct Report {
    /// Espaces lus, dont ceux créés ici.
    spaces: usize,
    new_spaces: usize,
    tabs: usize,
    folders: usize,
    /// Onglets qu'on avait déjà.
    known: usize,
    /// Ce qui n'a pas d'équivalent dans Vela.
    skipped: usize,
    /// Les icônes à charger.
    files: Vec<(TabId, String)>,
}

/// Ajoute la barre latérale d'Arc à la session. Un espace ou un dossier déjà
/// repris se reconnaît à son identifiant, sinon à son nom (l'export en texte
/// n'a pas d'identifiants, et l'on peut avoir recréé l'espace à la main) ; ce
/// qui existe garde son nom, son icône, sa couleur et sa place.
fn merge(spaces: &mut Vec<SavedSpace>, folders: &mut Vec<SavedFolder>, tabs: &mut Vec<Tab>, next_id: &mut TabId, arc: Sidebar) -> Report {
    let mut report = Report { spaces: arc.spaces.len(), skipped: arc.skipped, ..Default::default() };
    let same_name = |a: &str, b: &str| a.trim().to_lowercase() == b.trim().to_lowercase();

    let mut place: HashMap<String, String> = HashMap::new();
    let incoming: HashSet<String> = arc.spaces.iter().map(|space| space.id.clone()).collect();
    let mut taken: HashSet<String> = HashSet::new();
    let mut first = None;
    for space in arc.spaces {
        let known = spaces.iter().find(|known| known.id == space.id).or_else(|| {
            spaces
                .iter()
                .find(|known| !taken.contains(&known.id) && !incoming.contains(&known.id) && same_name(&known.name, &space.name))
        });
        let id = match known {
            Some(known) => known.id.clone(),
            None => {
                report.new_spaces += 1;
                let id = space.id.clone();
                spaces.push(space.clone());
                id
            }
        };
        taken.insert(id.clone());
        first.get_or_insert_with(|| id.clone());
        place.insert(space.id, id);
    }

    // Ce qu'on avait avant : un onglet rangé ailleurs dans le même espace
    // depuis la dernière fois ne revient pas à son ancienne place.
    let mut before: HashSet<(String, String)> = HashSet::new();
    let mut essentials: HashSet<String> = HashSet::new();
    let mut marks: HashSet<String> = HashSet::new();
    for tab in tabs.iter() {
        for url in [&tab.home, &tab.url] {
            if tab.kind == Kind::Essential {
                essentials.insert(url.clone());
            } else {
                before.insert((tab.space.clone(), url.clone()));
            }
        }
        if tab.is_mark() {
            marks.insert(tab.home.clone());
        }
    }
    let mut fresh: HashSet<(String, String)> = HashSet::new();

    let own: HashMap<&str, &SavedFolder> = arc.folders.iter().map(|folder| (folder.id.as_str(), folder)).collect();
    // Un dossier d'Arc, le sien ici, et s'il vient d'être créé.
    let mut filed: HashMap<String, (String, bool)> = HashMap::new();
    let mut claimed: HashSet<String> = HashSet::new();

    for tab in arc.tabs {
        let space = place.get(&tab.space).cloned().or_else(|| first.clone()).or_else(|| spaces.first().map(|space| space.id.clone())).unwrap_or_default();
        let key = (space.clone(), tab.home.clone());
        if tab.kind == Kind::Essential {
            if !essentials.insert(tab.home.clone()) {
                report.known += 1;
                continue;
            }
        } else if essentials.contains(&tab.home) && tab.folder.is_empty() {
            report.known += 1;
            continue;
        }

        let mut folder = String::new();
        if let Some(wanted) = own.get(tab.folder.as_str()) {
            let (id, is_new) = match filed.get(&tab.folder) {
                Some(found) => found.clone(),
                None => {
                    let known = folders.iter().find(|known| known.id == wanted.id).or_else(|| {
                        folders.iter().find(|known| {
                            known.kind == wanted.kind
                                && known.space == space
                                && !claimed.contains(&known.id)
                                && !own.contains_key(known.id.as_str())
                                && same_name(&known.name, &wanted.name)
                        })
                    });
                    let found = known.map_or_else(|| (wanted.id.clone(), true), |known| (known.id.clone(), false));
                    filed.insert(tab.folder.clone(), found.clone());
                    claimed.insert(found.0.clone());
                    found
                }
            };
            // Un onglet épinglé dans un dossier est un favori : un seul par
            // adresse. Déjà rangé ailleurs, il reste dans son espace, épinglé
            // sans dossier ; dans un dossier déjà repris, on ne refait rien.
            let kept = tab.kind == Kind::Pinned && marks.contains(&tab.home);
            if before.contains(&key) || (kept && (!is_new || fresh.contains(&key))) {
                report.known += 1;
                continue;
            }
            if !kept {
                if !folders.iter().any(|known| known.id == id) {
                    folders.push(SavedFolder { space: space.clone(), id: id.clone(), ..(*wanted).clone() });
                    report.folders += 1;
                }
                folder = id;
            }
        } else if tab.kind != Kind::Essential && (before.contains(&key) || fresh.contains(&key)) {
            report.known += 1;
            continue;
        }

        // (un dossier déplacé depuis emmène ses nouveaux onglets avec lui)
        let space = folders.iter().find(|known| !folder.is_empty() && known.id == folder).map_or(space, |known| known.space.clone());
        let mark = tab.kind == Kind::Pinned && !folder.is_empty();
        if mark {
            marks.insert(tab.home.clone());
        }
        fresh.insert(key);
        let id = *next_id;
        *next_id += 1;
        if let Some(file) = &tab.icon {
            report.files.push((id, file.clone()));
        }
        let title = if tab.title.is_empty() { crate::store::display_host(&tab.url).to_string() } else { tab.title };
        tabs.push(Tab {
            id,
            space,
            kind: tab.kind,
            // (un favori montre toujours son nom)
            name: if tab.name.is_empty() && mark { title.clone() } else { tab.name },
            title,
            url: tab.url,
            home: tab.home,
            icon: None,
            icon_file: tab.icon,
            loaded: false,
            loading: false,
            can_back: false,
            can_forward: false,
            uid: String::new(),
            folder,
        });
        report.tabs += 1;
    }
    report
}

fn count(number: usize, one: &str, many: &str) -> String {
    format!("{number} {}", if number > 1 || (number == 0 && many != one && t("fr", "en") == "en") { many } else { one })
}

/// « 4 espaces, 37 onglets, 3 dossiers. 2 onglets déjà là. »
fn told(report: &Report, visits: usize, marks: usize) -> String {
    let tabs = |number| count(number, t("onglet", "tab"), t("onglets", "tabs"));
    if report.tabs == 0 && report.new_spaces == 0 && visits == 0 && marks == 0 {
        return t("Rien de nouveau : ces espaces et ces onglets sont déjà dans Vela.", "Nothing new: these spaces and tabs are already in Vela.").into();
    }
    let mut parts = Vec::new();
    if report.spaces > 0 {
        parts.push(count(report.spaces, t("espace", "space"), t("espaces", "spaces")));
        parts.push(tabs(report.tabs));
    }
    if report.folders > 0 {
        parts.push(count(report.folders, t("dossier", "folder"), t("dossiers", "folders")));
    }
    if marks > 0 {
        parts.push(count(marks, t("favori", "bookmark"), t("favoris", "bookmarks")));
    }
    if visits > 0 {
        parts.push(count(visits, t("adresse d'historique", "history entry"), t("adresses d'historique", "history entries")));
    }
    let mut text = format!("{} : {}.", t("Repris d'Arc", "Brought over from Arc"), parts.join(", ")).replace(" :", t(" :", ":"));
    if report.known > 0 {
        text += &format!(" {} {}.", tabs(report.known), t("déjà là", "already here"));
    }
    if report.skipped > 0 {
        text += &format!(
            " {} {}.",
            count(report.skipped, t("élément", "item"), t("éléments", "items")),
            t("sans équivalent ici (notes, pages d'Arc)", "with no equivalent here (notes, Arc pages)"),
        );
    }
    text
}

impl Browser {
    /// Ajoute ce qui vient d'Arc ; rend de quoi le raconter.
    pub(super) fn merge_arc(&mut self, arc: Sidebar) -> Report {
        merge(&mut self.spaces, &mut self.folders, &mut self.tabs, &mut self.next_id, arc)
    }

    pub(super) fn arc_icons(report: &mut Report) -> Vec<(TabId, String)> {
        std::mem::take(&mut report.files)
    }

    pub(super) fn tell_arc(&mut self, report: &Report, visits: usize, marks: usize) {
        self.report_arc(told(report, visits, marks).into());
        self.say(t("Import d'Arc terminé", "Arc import finished"));
    }

    /// Le compte rendu se lit sur la ligne d'où l'import est parti.
    fn report_arc(&mut self, text: SharedString) {
        if let Some((_, report)) = &mut self.arc_report {
            *report = text;
        }
    }

    pub(super) fn arc_report(&self, file: bool) -> Option<SharedString> {
        self.arc_report.as_ref().filter(|(from_file, _)| *from_file == file).map(|(_, text)| text.clone())
    }

    /// Lit Arc sur cet ordinateur (`None`), ou un fichier choisi.
    pub(super) fn import_arc(&mut self, file: Option<PathBuf>, cx: &mut Context<Self>) {
        if self.working || self.private {
            return;
        }
        self.working = true;
        self.arc_report = Some((file.is_some(), t("Lecture de ce qu'Arc a gardé…", "Reading what Arc kept…").into()));
        let reading = cx.background_spawn(async move {
            match file {
                Some(file) => import_arc::run_file(&file),
                None => import::run(Source::Arc),
            }
        });
        cx.spawn(async move |this, cx| {
            let result: Result<Imported, String> = reading.await;
            let _ = this.update(cx, |this, cx| {
                this.working = false;
                match result {
                    Ok(imported) => this.merge_import(imported, cx),
                    Err(error) => {
                        let text: SharedString = format!("{}{error}.", t("Import impossible : ", "Import failed: ")).into();
                        this.report_arc(text.clone());
                        this.say(text);
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn choose_arc_file(&mut self, cx: &mut Context<Self>) {
        let chosen = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: false, prompt: None });
        cx.spawn(async move |this, cx| {
            let Ok(answer) = chosen.await else { return };
            let _ = this.update(cx, |this, cx| match answer {
                Ok(Some(paths)) => {
                    if let Some(path) = paths.into_iter().next() {
                        this.import_arc(Some(path), cx);
                    }
                }
                Ok(None) => {}
                Err(_) => {
                    this.say(t("Windows n'a pas pu ouvrir le choix du fichier", "Windows could not open the file picker"));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Dans Réglages > Données : le fichier à choisir, puis le compte rendu.
    pub(super) fn arc_rows(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let detail = self.arc_report(true).unwrap_or_else(|| {
            t(
                "L'export d'Arc (Ctrl+, puis Advanced, « Export Spaces and tabs ») ou StorableSidebar.json, même venu d'un Mac.",
                "Arc's export (Ctrl+, then Advanced, “Export Spaces and tabs”) or StorableSidebar.json, even from a Mac.",
            )
            .into()
        });
        vec![Self::setting(
            t("Un fichier d'Arc", "A file from Arc"),
            detail,
            vec![self.pill("import-arc-file", t("Choisir…", "Choose…"), false, cx, |this, _, cx| this.choose_arc_file(cx))],
        )]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::import_arc::tests::sample;

    fn read(text: &str) -> Sidebar {
        let file = std::env::temp_dir().join(format!("vela-arc-merge-{}-{:?}", std::process::id(), std::thread::current().id()));
        std::fs::write(&file, text).unwrap();
        let sidebar = import_arc::run_file(&file).unwrap().arc.unwrap();
        std::fs::remove_file(&file).unwrap();
        sidebar
    }

    #[derive(Default)]
    struct Window {
        spaces: Vec<SavedSpace>,
        folders: Vec<SavedFolder>,
        tabs: Vec<Tab>,
        next: TabId,
    }

    impl Window {
        fn take(&mut self, text: &str) -> Report {
            merge(&mut self.spaces, &mut self.folders, &mut self.tabs, &mut self.next, read(text))
        }
    }

    const EXPORT: &str = "# Travail\n\n## Favorites\n- https://mail.example.com/\n- https://github.com/\n- https://docs.example.com/\n- https://sheets.example.com/\n- https://news.example.com/\n\n## Clients\n- https://client.example.com/a\n\n### Devis\n- https://client.example.com/devis\n";

    #[test]
    fn twice_changes_nothing() {
        let mut window = Window::default();
        let first = window.take(&sample().to_string());
        assert_eq!((first.spaces, first.new_spaces, first.tabs, first.folders, first.known, first.skipped), (2, 2, 8, 2, 0, 2));
        let state = |window: &Window| window.tabs.iter().map(|tab| (tab.id, tab.space.clone(), tab.folder.clone())).collect::<Vec<_>>();
        let before = state(&window);
        // Renommé depuis : il garde son nom.
        window.spaces[0].name = "Bureau".into();
        let again = window.take(&sample().to_string());
        assert_eq!((again.new_spaces, again.tabs, again.folders, again.known), (0, 0, 0, 8));
        assert_eq!(state(&window), before);
        assert_eq!((window.spaces.len(), window.spaces[0].name.as_str()), (2, "Bureau"));
        // Un favori sorti de son dossier ou déplacé ailleurs ne revient pas.
        window.tabs.iter_mut().find(|tab| tab.home.ends_with("/devis")).unwrap().space = window.spaces[1].id.clone();
        assert_eq!(window.take(&sample().to_string()).tabs, 0);
    }

    #[test]
    fn the_text_export_finds_the_same_spaces() {
        let mut window = Window::default();
        window.take(&sample().to_string());
        let text = window.take(EXPORT);
        assert_eq!((text.new_spaces, text.tabs, text.folders, text.known), (0, 0, 0, 7));
        // Et dans l'autre sens.
        let mut window = Window::default();
        assert_eq!(window.take(EXPORT).tabs, 7);
        let json = window.take(&sample().to_string());
        assert_eq!((json.new_spaces, json.folders), (1, 0));
    }

    #[test]
    fn existing_things_are_kept() {
        let mut window = Window::default();
        window.spaces.push(SavedSpace { id: "mine".into(), name: "travail ".into(), icon: "x".into(), color: "red".into(), folded: true });
        window.take(&sample().to_string());
        assert_eq!(window.spaces.len(), 2);
        assert_eq!((window.spaces[0].icon.as_str(), window.spaces[0].color.as_str()), ("x", "red"));
        assert!(window.tabs.iter().any(|tab| tab.space == "mine" && tab.kind == Kind::Normal));
        assert!(window.folders.iter().all(|folder| folder.space == "mine"));
    }

    #[test]
    fn one_address_in_two_folders_is_not_lost() {
        let mut window = Window::default();
        let text = "# A\n## Un\n- https://x.example/\n# B\n## Deux\n- https://x.example/\n- https://y.example/\n";
        let report = window.take(text);
        assert_eq!((report.tabs, report.folders, report.known), (3, 2, 0));
        let second = &window.tabs[1];
        assert!(second.folder.is_empty() && second.kind == Kind::Pinned && second.space == window.spaces[1].id);
        assert_eq!(window.take(text).tabs, 0);
    }
}
