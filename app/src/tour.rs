//! Le tour de bienvenue : ses étapes, la règle qui décide quand il se lance,
//! et ce qu'on en garde d'un lancement à l'autre (`tour.json`).
//!
//! Ici, seulement la logique, sans interface : la carte et ses dessins sont
//! dans `browser/tour_view.rs` et `browser/tour_art.rs`.
//!
//! La règle :
//! - tout premier lancement (profil neuf) : le tour démarre seul ;
//! - profil qui existait déjà (venu d'une version précédente) : jamais seul,
//!   la fenêtre des nouveautés le propose ;
//! - passé ou fini : jamais seul. Il se relance depuis Réglages > À propos et
//!   la barre de commande ;
//! - fermé en plein milieu : au lancement suivant, une pastille propose une
//!   fois de le reprendre, puis se laisse oublier ;
//! - fenêtre privée : jamais.
//!
//! # Brancher les nouveautés des autres branches
//!
//! Deux étapes montrent des fonctions qui ne sont pas dans cette branche :
//! « Ranger mes onglets » et les pépites. Elles sont décrites dans [`TIDY`] et
//! [`GEMS`], chacune avec un [`Link`]. Tant que le lien est `Link::Missing`,
//! l'étape ou la pépite n'est pas montrée. Pour brancher :
//! - `Link::Command(Command::X)` si la fonction est une commande : la carte
//!   gagne un bouton « Essayer » qui la lance, et l'étape se valide dès que la
//!   commande est jouée (bouton, raccourci ou barre de commande) ;
//! - `Link::Ready` si elle n'a pas de commande à elle (la recherche dans le
//!   contenu des pages lues, qui vit dans la barre de commande).
//!
//! Vérifier aussi les noms : `name` doit reprendre le libellé exact de la
//! commande dans `keys::PALETTE`.

use std::fs;

use serde::{Deserialize, Serialize};

use crate::{keys::Command, store};

/// Ce qui relie une étape à une fonction du navigateur.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Link {
    /// La fonction n'est pas dans ce programme : rien n'est montré.
    Missing,
    /// La fonction est là, sans commande à lancer.
    #[allow(dead_code)]
    Ready,
    /// La fonction est là, et cette commande la lance.
    #[allow(dead_code)]
    Command(Command),
}

/// Quel dessin animé accompagne une fonction (`browser/tour_art.rs`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Art {
    Sidebar,
    NewTab,
    Pin,
    Tidy,
    Retouch,
    FloatingVideo,
    Overview,
    PageSearch,
}

/// Une fonction présentée : son nom, une phrase, son raccourci.
/// Chaque texte existe en français puis en anglais.
pub struct Feature {
    pub link: Link,
    pub art: Art,
    pub name: (&'static str, &'static str),
    pub text: (&'static str, &'static str),
    /// Les touches du raccourci, à dessiner une par une (« Maj » devient
    /// « Shift » en anglais). Vide : pas de raccourci.
    pub keys: &'static [&'static str],
}

/// « Ranger mes onglets », par l'IA locale. À BRANCHER : mettre
/// `Link::Command(Command::…)` avec la commande de cette fonction.
pub static TIDY: Feature = Feature {
    link: Link::Command(Command::Tidy),
    art: Art::Tidy,
    name: ("Ranger mes onglets", "Tidy my tabs"),
    text: (
        "Vela regroupe vos onglets par sujet. L'IA tourne sur votre ordinateur : rien n'en sort.",
        "Vela groups your tabs by topic. The AI runs on your computer: nothing leaves it.",
    ),
    keys: &[],
};

/// Les pépites, dans l'ordre où elles défilent. À BRANCHER : un lien par
/// fonction présente (voir le haut du fichier).
pub static GEMS: [Feature; 4] = [
    Feature {
        link: Link::Command(Command::Tweaks),
        art: Art::Retouch,
        name: ("Retouches", "Touch-ups"),
        text: (
            "Masquez ce qui vous gêne sur un site. Il ne reviendra pas.",
            "Hide what bothers you on a site. It will not come back.",
        ),
        keys: &["Ctrl", "Maj", "B"],
    },
    Feature {
        link: Link::Command(Command::FloatVideo),
        art: Art::FloatingVideo,
        name: ("Vidéo flottante", "Floating video"),
        text: (
            "La vidéo se détache et vous suit d'un onglet à l'autre.",
            "The video pops out and follows you from tab to tab.",
        ),
        keys: &["Ctrl", "Maj", "P"],
    },
    Feature {
        link: Link::Command(Command::Overview),
        art: Art::Overview,
        name: ("Vue d'ensemble", "Overview"),
        text: (
            "Tous vos onglets d'un coup d'œil, pour retrouver le bon.",
            "All your tabs at a glance, to find the right one.",
        ),
        keys: &["Ctrl", "Maj", "A"],
    },
    Feature {
        link: Link::Ready,
        art: Art::PageSearch,
        name: ("Recherche dans les pages lues", "Search inside pages you read"),
        text: (
            "La barre de commande retrouve une page par ce qu'elle disait, pas seulement par son titre.",
            "The command bar finds a page by what it said, not just by its title.",
        ),
        keys: &["Ctrl", "T"],
    },
];

/// Les étapes, dans l'ordre.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// Bienvenue, langue et thème.
    Welcome,
    /// Reprendre ses affaires d'un autre navigateur.
    Import,
    /// La barre latérale vient du bord gauche.
    Sidebar,
    /// Ctrl+T.
    NewTab,
    /// Épingler, et les espaces.
    Pin,
    /// Ranger ses onglets (fonction d'une autre branche).
    Tidy,
    /// Les pépites (fonctions d'autres branches).
    Gems,
    /// Bloqueur, navigateur par défaut, compte, fin.
    Finish,
}

impl Step {
    /// Le nom gardé dans `tour.json`.
    pub fn id(self) -> &'static str {
        match self {
            Step::Welcome => "welcome",
            Step::Import => "import",
            Step::Sidebar => "sidebar",
            Step::NewTab => "new-tab",
            Step::Pin => "pin",
            Step::Tidy => "tidy",
            Step::Gems => "gems",
            Step::Finish => "finish",
        }
    }

    /// Une étape qui se passe dans le navigateur lui-même : la carte se
    /// range dans un coin pour laisser voir la page.
    pub fn aside(self) -> bool {
        matches!(self, Step::Sidebar | Step::NewTab | Step::Pin | Step::Tidy | Step::Gems)
    }

    /// Une étape qui attend un geste au clavier ou à la souris dans le
    /// navigateur : la carte lui laisse le clavier, et passe à la suite
    /// d'elle-même une fois le geste fait.
    pub fn gesture(self) -> bool {
        matches!(self, Step::Sidebar | Step::NewTab | Step::Pin)
    }
}

const ORDER: [Step; 8] = [
    Step::Welcome,
    Step::Import,
    Step::Sidebar,
    Step::NewTab,
    Step::Pin,
    Step::Tidy,
    Step::Gems,
    Step::Finish,
];

/// Les étapes à montrer : sans l'import s'il n'y a aucun autre navigateur,
/// sans les fonctions qui ne sont pas dans ce programme. `everything` les
/// montre toutes (essais).
pub fn steps(import: bool, everything: bool) -> Vec<Step> {
    ORDER
        .into_iter()
        .filter(|step| match step {
            Step::Import => import,
            Step::Tidy => everything || TIDY.link != Link::Missing,
            Step::Gems => !gems(everything).is_empty(),
            _ => true,
        })
        .collect()
}

/// Les pépites à montrer.
pub fn gems(everything: bool) -> Vec<&'static Feature> {
    GEMS.iter().filter(|gem| everything || gem.link != Link::Missing).collect()
}

/// L'étape où reprendre : celle du nom gardé si elle existe encore, sinon la
/// suivante dans l'ordre qui existe (une étape peut avoir disparu entre deux
/// lancements).
pub fn resume_index(steps: &[Step], id: &str) -> usize {
    let Some(rank) = ORDER.iter().position(|step| step.id() == id) else {
        return 0;
    };
    steps
        .iter()
        .position(|step| ORDER.iter().position(|known| known == step).is_some_and(|at| at >= rank))
        .unwrap_or(0)
}

/// Ce qu'on garde d'un lancement à l'autre.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Saved {
    /// « running », « done » ou « skipped ».
    pub state: String,
    /// L'étape en cours quand le tour tournait.
    pub step: String,
}

pub const RUNNING: &str = "running";
pub const DONE: &str = "done";
pub const SKIPPED: &str = "skipped";

fn file() -> std::path::PathBuf {
    store::data_dir().join("tour.json")
}

impl Saved {
    pub fn load() -> Option<Self> {
        serde_json::from_slice(&fs::read(file()).ok()?).ok()
    }

    /// Écrit l'état. Une erreur d'écriture ne casse rien : au pire le tour
    /// est proposé une fois de plus.
    pub fn save(state: &str, step: &str) {
        let dir = store::data_dir();
        let _ = fs::create_dir_all(&dir);
        let saved = Saved { state: state.into(), step: step.into() };
        if let Ok(json) = serde_json::to_vec_pretty(&saved) {
            let _ = fs::write(file(), json);
        }
    }
}

/// Ce que le lancement doit faire du tour.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Start {
    /// Le lancer seul : tout premier lancement.
    Auto,
    /// Proposer une fois de le reprendre à cette étape (nom gardé).
    Offer(String),
    Nothing,
}

/// La décision. `saved` : ce que `tour.json` contenait ; `existing` : ce
/// profil existait-il avant ce lancement ?
pub fn decide(saved: Option<&Saved>, existing: bool, private: bool) -> Start {
    if private {
        return Start::Nothing;
    }
    match saved {
        None if existing => Start::Nothing,
        None => Start::Auto,
        Some(saved) if saved.state == RUNNING => Start::Offer(saved.step.clone()),
        Some(_) => Start::Nothing,
    }
}

/// La décision de ce lancement, lue sur le disque. À appeler avant que la
/// session ne soit réécrite : c'est elle qui dit si le profil existait.
pub fn at_launch(private: bool) -> Start {
    if private {
        return Start::Nothing;
    }
    let dir = store::data_dir();
    let existing = dir.join("session.json").exists() || dir.join("account.bin").exists();
    decide(Saved::load().as_ref(), existing, private)
}

/// La fenêtre des nouveautés propose-t-elle le tour ? Oui tant qu'il n'a
/// jamais été vu : ni lancé, ni passé.
pub fn never_seen() -> bool {
    !file().exists()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn saved(state: &str, step: &str) -> Saved {
        Saved { state: state.into(), step: step.into() }
    }

    #[test]
    fn first_launch_starts_alone() {
        assert_eq!(decide(None, false, false), Start::Auto);
    }

    #[test]
    fn existing_profile_is_never_forced() {
        // Un profil 0.9 n'a pas de `tour.json` : rien ne se lance.
        assert_eq!(decide(None, true, false), Start::Nothing);
    }

    #[test]
    fn skipped_or_done_never_comes_back() {
        for state in [DONE, SKIPPED] {
            assert_eq!(decide(Some(&saved(state, "pin")), true, false), Start::Nothing);
            assert_eq!(decide(Some(&saved(state, "pin")), false, false), Start::Nothing);
        }
        // Un état inconnu (fichier abîmé, version future) : rien non plus.
        assert_eq!(decide(Some(&saved("", "")), true, false), Start::Nothing);
    }

    #[test]
    fn interrupted_tour_is_offered_once() {
        assert_eq!(decide(Some(&saved(RUNNING, "new-tab")), true, false), Start::Offer("new-tab".into()));
    }

    #[test]
    fn private_window_never_shows_it() {
        assert_eq!(decide(None, false, true), Start::Nothing);
        assert_eq!(decide(Some(&saved(RUNNING, "pin")), true, true), Start::Nothing);
    }

    #[test]
    fn steps_leave_out_what_is_missing() {
        let all = steps(true, true);
        assert_eq!(all.len(), 8);
        assert_eq!(all.first(), Some(&Step::Welcome));
        assert_eq!(all.last(), Some(&Step::Finish));
        // Sans autre navigateur : pas d'étape d'import.
        assert!(!steps(false, true).contains(&Step::Import));
        // Les fonctions absentes ne sont pas montrées, les présentes le sont.
        let shipped = steps(true, false);
        assert_eq!(shipped.contains(&Step::Tidy), TIDY.link != Link::Missing);
        assert_eq!(shipped.contains(&Step::Gems), GEMS.iter().any(|gem| gem.link != Link::Missing));
        assert!((6..=8).contains(&shipped.len()));
    }

    #[test]
    fn resume_finds_the_step_or_the_next_one() {
        let all = steps(true, true);
        assert_eq!(all[resume_index(&all, "pin")], Step::Pin);
        // L'étape gardée n'existe plus : on reprend à la suivante.
        let fewer: Vec<Step> = all.iter().copied().filter(|step| *step != Step::Tidy).collect();
        assert_eq!(fewer[resume_index(&fewer, "tidy")], Step::Gems);
        assert_eq!(resume_index(&fewer, "inconnue"), 0);
    }

    #[test]
    fn step_ids_are_unique() {
        let mut ids: Vec<&str> = ORDER.iter().map(|step| step.id()).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), ORDER.len());
    }

    #[test]
    fn no_long_dash_and_both_languages() {
        for feature in GEMS.iter().chain([&TIDY]) {
            for text in [feature.name.0, feature.name.1, feature.text.0, feature.text.1] {
                assert!(!text.is_empty());
                assert!(!text.contains('\u{2014}') && !text.contains('\u{2013}'), "{text}");
            }
        }
    }
}
