//! Les nouveautés de chaque version, gardées dans le programme, et la règle
//! qui décide quand les montrer : une fois, au premier lancement normal après
//! une mise à jour.
//!
//! Les notes sont écrites à la main, version par version, la plus récente en
//! premier. Une version sans notes ne montre rien (un test échoue tant que la
//! version du programme n'a pas les siennes).

use crate::update::newer;

/// Ce qu'un bouton de note peut faire.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// Ouvrir Réglages > Appareils.
    Devices,
}

/// Une nouveauté : un début en gras, une phrase, et au besoin un bouton.
/// Chaque texte existe en français puis en anglais.
pub struct Note {
    pub lead: (&'static str, &'static str),
    pub text: (&'static str, &'static str),
    /// Le bouton : ce qu'il fait, son libellé en français et en anglais.
    pub action: Option<(Action, &'static str, &'static str)>,
}

pub struct Release {
    pub version: &'static str,
    pub notes: &'static [Note],
}

/// Les versions qui ont des notes, la plus récente en premier.
pub static RELEASES: [Release; 12] = [
    Release {
        version: "1.2.0",
        notes: &[
            Note {
                lead: ("Un nouveau style.", "A new look."),
                text: (
                    "Quand aucune page n'est ouverte, un lever de soleil vous accueille. Avec les couleurs assorties au fond, les boutons et les panneaux passent au verre sombre.",
                    "When no page is open, a sunrise greets you. With colors that match the background, buttons and panels turn to dark glass.",
                ),
                action: None,
            },
            Note {
                lead: ("Huit fonds au choix.", "Eight backgrounds to choose from."),
                text: (
                    "Horizon, Crépuscule, Boréale, Mars, Argent, Éclipse, Chrome et Braise suivent votre souris, avec des couleurs assorties. Choisissez dans Réglages > Apparence.",
                    "Horizon, Dusk, Aurora, Mars, Silver, Eclipse, Chrome and Ember follow your mouse, with colors to match. Choose in Settings > Appearance.",
                ),
                action: None,
            },
            Note {
                lead: ("Le clavier répond au retour.", "The keyboard answers when you come back."),
                text: (
                    "Quand vous revenez sur Vela depuis un autre programme, vos touches vont de nouveau à la page.",
                    "When you come back to Vela from another program, your keys go to the page again.",
                ),
                action: None,
            },
            Note {
                lead: ("Une page ouverte reste en place.", "An open page stays put."),
                text: (
                    "Un autre ordinateur synchronisé ne recharge plus la page que vous avez ouverte.",
                    "Another synced computer no longer reloads the page you have open.",
                ),
                action: None,
            },
        ],
    },
    Release {
        version: "1.1.3",
        notes: &[
            Note {
                lead: ("La connexion au compte tient mieux.", "Your account stays signed in."),
                text: (
                    "Un fichier occupé un instant par un autre programme ne vous déconnecte plus du compte Vela.",
                    "A file held for a moment by another program no longer signs you out of your Vela account.",
                ),
                action: None,
            },
            Note {
                lead: ("Vos pages arrivent sur l'autre ordinateur.", "Your pages reach your other computer."),
                text: (
                    "Changer de page juste après avoir ouvert un onglet synchronisé est maintenant bien envoyé.",
                    "Going to another page right after opening a synced tab is now sent as it should be.",
                ),
                action: None,
            },
            Note {
                lead: ("Un envoi refusé est refait.", "A refused update is sent again."),
                text: (
                    "Quand deux ordinateurs changent leurs onglets en même temps, aucune page ouverte ne se perd en route.",
                    "When two computers change their tabs at the same time, no page you opened gets lost on the way.",
                ),
                action: None,
            },
        ],
    },
    Release {
        version: "1.1.2",
        notes: &[
            Note {
                lead: ("Les formulaires arrivent entiers.", "Forms arrive in full."),
                text: (
                    "Quand un site envoie un formulaire dans une nouvelle fenêtre, ce que vous avez rempli n'est plus perdu et la page ne tombe plus sur une erreur.",
                    "When a site sends a form to a new window, what you filled in is no longer lost and the page no longer ends in an error.",
                ),
                action: None,
            },
            Note {
                lead: ("Les fenêtres de connexion répondent.", "Sign-in windows report back."),
                text: (
                    "Une connexion ouverte dans une nouvelle fenêtre peut maintenant prévenir le site, puis se fermer toute seule.",
                    "A sign-in opened in a new window can now tell the site it is done, then close by itself.",
                ),
                action: None,
            },
            Note {
                lead: ("L'onglet réutilisé passe devant.", "A reused tab comes to the front."),
                text: (
                    "Quand un site rouvre un lien dans un onglet qu'il avait déjà ouvert, Vela vous montre cet onglet.",
                    "When a site opens a link in a tab it had already opened, Vela shows you that tab.",
                ),
                action: None,
            },
        ],
    },
    Release {
        version: "1.1.1",
        notes: &[
            Note {
                lead: ("Rien ne se perd quand Windows s'éteint.", "Nothing is lost when Windows shuts down."),
                text: (
                    "Vos onglets et votre historique sont enregistrés avant l'arrêt, et un fichier abîmé est récupéré autant que possible.",
                    "Your tabs and history are saved before it shuts down, and a damaged file is recovered as far as possible.",
                ),
                action: None,
            },
            Note {
                lead: ("Une synchronisation plus sûre.", "Safer syncing."),
                text: (
                    "Un onglet épinglé ou un espace changé pendant un échange n'est plus effacé.",
                    "A pinned tab or a space you change during a sync is no longer undone.",
                ),
                action: None,
            },
            Note {
                lead: ("Vos mots de passe restent hors des recherches.", "Passwords stay out of searches."),
                text: (
                    "Une adresse de site tapée avec un nom et un mot de passe ne part plus au moteur de recherche.",
                    "A site address typed with a name and password no longer goes to the search engine.",
                ),
                action: None,
            },
            Note {
                lead: ("Plus léger au repos.", "Lighter at rest."),
                text: (
                    "Vela demande environ deux fois moins de processeur quand vous ne faites rien.",
                    "Vela uses about half as much processor when you are not doing anything.",
                ),
                action: None,
            },
        ],
    },
    Release {
        version: "1.1.0",
        notes: &[
            Note {
                lead: ("Remontez le temps.", "Go back in time."),
                text: (
                    "Ctrl+Maj+A, puis l'horloge : vos onglets d'hier ou de lundi, à reprendre un par un ou par espace entier. La première journée arrive demain, et tout reste sur ce PC.",
                    "Ctrl+Shift+A, then the clock: your tabs from yesterday or Monday, to take back one by one or a whole space at a time. The first day arrives tomorrow, and it all stays on this PC.",
                ),
                action: None,
            },
            Note {
                lead: ("Vos onglets survivent à une coupure.", "Your tabs survive a power cut."),
                text: (
                    "Si le fichier de vos onglets ou de vos réglages est abîmé, Vela reprend la dernière copie saine.",
                    "If the file that holds your tabs or settings is damaged, Vela picks up the last good copy.",
                ),
                action: None,
            },
            Note {
                lead: ("Noms et dossiers vous suivent.", "Names and folders follow you."),
                text: (
                    "Un onglet renommé ou rangé dans un dossier l'est aussi sur vos autres PC.",
                    "A tab you rename or put in a folder is renamed and filed on your other PCs too.",
                ),
                action: None,
            },
            Note {
                lead: ("Vos extensions demandent avant d'entrer.", "Extensions ask before coming in."),
                text: (
                    "Celles de votre compte ne s'installent sur ce PC qu'avec votre accord, après vérification de leur signature.",
                    "The ones from your account are only installed on this PC if you agree, once their signature is checked.",
                ),
                action: None,
            },
            Note {
                lead: ("Plus facile à lire.", "Easier to read."),
                text: (
                    "Des petits textes plus clairs, des titres en hébreu dans le bon sens, et une petite fenêtre où tout reste accessible.",
                    "Clearer small text, Hebrew titles the right way round, and a small window where everything stays within reach.",
                ),
                action: None,
            },
        ],
    },
    Release {
        version: "1.0.2",
        notes: &[
            Note {
                lead: ("Arc s'arrête, vos onglets restent.", "Arc is ending, your tabs are staying."),
                text: (
                    "L'import retrouve maintenant les onglets qu'Arc oublie de citer dans ses dossiers. Il est dans les réglages.",
                    "The import now finds the tabs Arc forgets to list in its folders. You will find it in settings.",
                ),
                action: None,
            },
            Note {
                lead: ("Un import d'Arc plus propre.", "A cleaner Arc import."),
                text: (
                    "Les petites fenêtres « Little Arc » ne deviennent plus un espace en trop, et les favoris n'arrivent plus en double.",
                    "Little Arc windows no longer turn into an extra space, and favourites no longer arrive twice.",
                ),
                action: None,
            },
            Note {
                lead: ("Les pubs de Twitch bloquées.", "Twitch ads, blocked."),
                text: (
                    "Arrivé avec la 1.0.1 et activé d'office. Le réglage est dans Confidentialité.",
                    "Added in 1.0.1 and on by default. The setting is under Privacy.",
                ),
                action: None,
            },
        ],
    },
    Release {
        version: "1.0.0",
        notes: &[
            Note {
                lead: ("Vos onglets rangés en un clic.", "Your tabs, tidied in one click."),
                text: (
                    "Une IA les regroupe par sujet, dans des dossiers déjà nommés. Elle tourne sur votre PC, et peut le faire toute seule : voyez les réglages.",
                    "An AI groups them by topic, in folders it names for you. It runs on your PC, and can do it on its own: see the settings.",
                ),
                action: None,
            },
            Note {
                lead: ("Tous vos onglets d'un coup d'œil.", "All your tabs at a glance."),
                text: (
                    "Ctrl+Maj+A : la page recule et vos onglets apparaissent en miniatures. Tapez pour filtrer, cliquez pour y plonger.",
                    "Ctrl+Shift+A: the page steps back and your tabs appear as thumbnails. Type to filter, click to dive in.",
                ),
                action: None,
            },
            Note {
                lead: ("La vidéo vous suit.", "The video follows you."),
                text: (
                    "Quittez l'onglet, elle continue dans une petite fenêtre. Revenez, elle reprend sa place.",
                    "Leave the tab and it carries on in a small window. Come back and it returns to its place.",
                ),
                action: None,
            },
            Note {
                lead: ("Masquez ce qui vous gêne.", "Hide what bothers you."),
                text: (
                    "Ctrl+Maj+B, puis un clic sur l'élément : il ne reviendra pas. Réglez aussi les couleurs et le texte de chaque site.",
                    "Ctrl+Shift+B, then click the element: it will not come back. Adjust each site's colours and text too.",
                ),
                action: None,
            },
            Note {
                lead: ("Retrouvez une page par ce qu'elle disait.", "Find a page by what it said."),
                text: (
                    "La barre de commande cherche dans le texte des pages que vous avez lues. Tout reste sur votre PC, et se coupe dans les réglages.",
                    "The command bar searches the text of the pages you have read. Everything stays on your PC, and you can turn it off in settings.",
                ),
                action: None,
            },
            Note {
                lead: ("Capturez la page entière.", "Capture the whole page."),
                text: (
                    "Ctrl+Maj+S prend toute la page, la partie visible ou une zone. L'image est copiée et enregistrée.",
                    "Ctrl+Shift+S takes the full page, the visible part or an area. The image is copied and saved.",
                ),
                action: None,
            },
            Note {
                lead: ("Vous venez d'Arc ?", "Coming from Arc?"),
                text: (
                    "Vela reprend vos espaces, vos dossiers et vos onglets. Et chaque site peut s'ouvrir toujours dans le même espace.",
                    "Vela brings over your spaces, folders and tabs. And each site can always open in the same space.",
                ),
                action: None,
            },
        ],
    },
    Release {
        version: "0.9.0",
        notes: &[
            Note {
                lead: ("Vos favoris dans la barre latérale.", "Your bookmarks in the sidebar."),
                text: (
                    "L'étoile range une page dans un dossier, avec sa couleur et son icône. Ceux de Chrome arrivent avec leurs dossiers, depuis les réglages.",
                    "The star puts a page in a folder, with its own colour and icon. Import from Chrome in Settings and its folders come along.",
                ),
                action: None,
            },
            Note {
                lead: ("Deux pages côte à côte.", "Two pages side by side."),
                text: (
                    "Ctrl+Maj+E, ou un clic droit sur un onglet. Tirez la séparation pour donner plus de place à l'une.",
                    "Ctrl+Shift+E, or right-click a tab. Drag the divider to give one of them more room.",
                ),
                action: None,
            },
            Note {
                lead: ("Espaces, dossiers et noms à vous.", "Your own spaces, folders and names."),
                text: (
                    "Donnez une couleur à chaque espace, ou supprimez-le. Double-cliquez sur un onglet pour le renommer, clic droit pour un dossier.",
                    "Give each space a colour, or delete it. Double-click a tab to rename it, right-click it for a folder.",
                ),
                action: None,
            },
            Note {
                lead: ("Lire et traduire.", "Read and translate."),
                text: (
                    "Ctrl+Maj+L ne garde que le texte d'un article. Le menu de la page la traduit avec Google, seulement quand vous le demandez.",
                    "Ctrl+Shift+L keeps only the text of an article. The page menu translates it with Google, only when you ask.",
                ),
                action: None,
            },
            Note {
                lead: ("Chercher, zoomer, imprimer.", "Find, zoom, print."),
                text: (
                    "Ctrl+H ouvre tout ce que vous avez visité. Ctrl+F a sa propre barre, et Vela retient le zoom de chaque site.",
                    "Ctrl+H opens everything you have visited. Ctrl+F has its own bar, and Vela remembers the zoom of each site.",
                ),
                action: None,
            },
            Note {
                lead: ("Vous décidez de ce qui reste.", "You decide what stays."),
                text: (
                    "Le menu de la page règle la caméra, le micro et la position site par site. Dans les réglages, choisissez quoi effacer et sur quelle période.",
                    "The page menu sets camera, microphone and location site by site. In Settings, choose what to clear and how far back.",
                ),
                action: None,
            },
        ],
    },
    Release {
        version: "0.8.2",
        notes: &[
            Note {
                lead: ("Les mises à jour vont au bout.", "Updates get there."),
                text: (
                    "Sur une connexion lente, le téléchargement était abandonné au bout de 20 secondes. Il prend maintenant le temps qu'il faut.",
                    "On a slow connection, the download was dropped after 20 seconds. It now takes the time it needs.",
                ),
                action: None,
            },
            Note {
                lead: ("Une coupure ne fait plus tout recommencer.", "A cut no longer starts it over."),
                text: (
                    "Le téléchargement reprend là où il s'était arrêté.",
                    "The download picks up where it stopped.",
                ),
                action: None,
            },
            Note {
                lead: ("Le bouton dit où il en est.", "The button tells you where it is."),
                text: (
                    "Il affiche l'avancement, et le dit clairement si la mise à jour échoue.",
                    "It shows the progress, and says so clearly if the update fails.",
                ),
                action: None,
            },
        ],
    },
    Release {
        version: "0.8.1",
        notes: &[
            Note {
                lead: ("Fini les pages invisibles.", "No more invisible pages."),
                text: (
                    "Quand le moteur web s'arrêtait, les pages restaient vides et chargeaient sans fin. Vela le relance maintenant tout seul, et votre page revient d'elle-même.",
                    "When the web engine stopped, pages stayed empty and kept loading forever. Vela now restarts it by itself, and your page comes back on its own.",
                ),
                action: None,
            },
            Note {
                lead: ("Une page plantée se recharge.", "A crashed page reloads."),
                text: (
                    "Plus besoin de la fermer et de la rouvrir.",
                    "No need to close it and open it again.",
                ),
                action: None,
            },
            Note {
                lead: ("Une page qui ne s'ouvre pas insiste.", "A page that won't open tries again."),
                text: (
                    "Vela réessaie plusieurs fois au lieu de laisser l'onglet charger dans le vide.",
                    "Vela retries a few times instead of leaving the tab loading for nothing.",
                ),
                action: None,
            },
        ],
    },
    Release {
        version: "0.8.0",
        notes: &[
            Note {
                lead: ("Vos onglets ouverts, partout.", "Your open tabs, everywhere."),
                text: (
                    "La barre latérale montre les mêmes onglets sur tous vos PC, en direct. Fermez-en un ici, il se ferme là-bas.",
                    "The sidebar now shows the same tabs on all your PCs, live. Close one here, it closes there.",
                ),
                action: None,
            },
            Note {
                lead: ("Tout le reste suit aussi.", "Everything else follows too."),
                text: (
                    "Historique, favoris, extensions et réglages se synchronisent par défaut dès que vous êtes connecté, avec un interrupteur pour chaque type. Les extensions des autres PC s'installent toutes seules, avec un message. Les mots de passe et les connexions aux sites ne quittent jamais ce PC.",
                    "History, bookmarks, extensions and settings sync by default once you are signed in, with one switch per type. Extensions from your other PCs install by themselves, with a message. Passwords and site sign-ins never leave this PC.",
                ),
                action: Some((Action::Devices, "Choisir ce qui est synchronisé", "Choose what is synced")),
            },
            Note {
                lead: ("Les nouveautés, ici même.", "What's new, right here."),
                text: (
                    "Après chaque mise à jour, cette fenêtre vous dit ce qui a changé.",
                    "After each update, this window tells you what changed.",
                ),
                action: None,
            },
        ],
    },
    Release {
        version: "0.7.0",
        notes: &[
            Note {
                lead: ("Aperçu flottant.", "Glance."),
                text: (
                    "Un lien qui s'ouvre dans un nouvel onglet flotte maintenant au-dessus de la page, qui reste floue derrière : ouvrez-le en onglet, gardez-le derrière ou fermez-le.",
                    "A link that opens a new tab now floats over the current page, blurred behind it: open it as a tab, keep it behind, or close it.",
                ),
                action: None,
            },
            Note {
                lead: ("Panneau des téléchargements.", "Downloads panel."),
                text: (
                    "Ctrl+J ouvre un panneau avec la progression, la pause, la reprise, l'annulation et l'accès au dossier.",
                    "Ctrl+J opens a panel with progress, pause, resume, cancel, open and show in folder.",
                ),
                action: None,
            },
            Note {
                lead: ("Synchronisation en direct.", "Live sync across devices."),
                text: (
                    "Onglets ouverts, onglets épinglés et espaces vous suivent d'un PC à l'autre en temps réel, avec la position de défilement et le moment de la vidéo.",
                    "Open tabs, pinned tabs and spaces follow you between your PCs in real time, with scroll position and video time.",
                ),
                action: None,
            },
            Note {
                lead: ("Du mouvement.", "Motion."),
                text: (
                    "La barre latérale, la barre de commande et les panneaux bougent par de courtes animations discrètes, qui suivent le réglage Windows de réduction des animations.",
                    "The sidebar, command bar and panels move with short, quiet animations that follow Windows' reduce animations setting.",
                ),
                action: None,
            },
            Note {
                lead: ("Sécurité.", "Security."),
                text: (
                    "Les mises à jour ne s'installent qu'avec la signature de Vela, la protection contre le pistage est active et chaque adresse est vérifiée avant de s'ouvrir.",
                    "Updates install only with Vela's own signature, tracking prevention is on, and addresses are checked before they open.",
                ),
                action: None,
            },
        ],
    },
];

/// Ce que Vela doit faire de ces notes à ce lancement.
pub enum Verdict {
    /// Les montrer (la plus récente en premier), puis noter la version.
    Show(Vec<&'static Release>),
    /// Rien à montrer, mais noter la version (première installation, version
    /// sans notes).
    Record,
    /// Rien du tout (même version, ou une plus ancienne).
    Nothing,
}

fn same(a: &str, b: &str) -> bool {
    !newer(a, b) && !newer(b, a)
}

/// Les notes de cette version exactement, s'il y en a.
pub fn release_for(version: &str) -> Option<&'static Release> {
    RELEASES.iter().find(|release| same(release.version, version))
}

/// Les versions qui ont des notes, plus récentes que `last` et au plus égales
/// à `current`, la plus récente en premier.
pub fn between(last: &str, current: &str) -> Vec<&'static Release> {
    RELEASES
        .iter()
        .filter(|release| newer(release.version, last) && !newer(release.version, current))
        .collect()
}

/// La décision. `last` est la version notée au dernier affichage (rien si le
/// réglage manque) ; `existing` dit si ce profil existait avant ce lancement.
pub fn decide(last: Option<&str>, current: &str, existing: bool) -> Verdict {
    let shown = |releases: Vec<&'static Release>| {
        if releases.is_empty() {
            Verdict::Record
        } else {
            Verdict::Show(releases)
        }
    };
    match last {
        // Pas de réglage : un profil qui existait déjà vient de mettre à
        // jour ; une première installation n'a rien à apprendre.
        None if existing => shown(release_for(current).into_iter().collect()),
        None => Verdict::Record,
        // Même version, ou retour en arrière : jamais.
        Some(last) if !newer(current, last) => Verdict::Nothing,
        Some(last) => shown(between(last, current)),
    }
}

/// « 0.8.0 » s'écrit « 0.8 » dans un titre ; « 0.8.1 » reste tel quel.
pub fn short(version: &str) -> &str {
    version.strip_suffix(".0").unwrap_or(version)
}

/// La page des notes complètes de cette version, sur GitHub.
pub fn release_url(version: &str) -> String {
    format!("https://github.com/sachag1/vela/releases/tag/v{}", version.trim_start_matches('v'))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn versions(verdict: Verdict) -> Option<Vec<&'static str>> {
        match verdict {
            Verdict::Show(releases) => Some(releases.iter().map(|release| release.version).collect()),
            _ => None,
        }
    }

    #[test]
    fn current_version_has_notes() {
        let version = env!("CARGO_PKG_VERSION");
        assert!(release_for(version).is_some(), "pas de notes pour Vela {version} (app/src/whats_new.rs)");
    }

    #[test]
    fn notes_are_well_formed() {
        for pair in RELEASES.windows(2) {
            assert!(newer(pair[0].version, pair[1].version), "les versions doivent aller de la plus récente à la plus ancienne");
        }
        for release in &RELEASES {
            assert!((3..=7).contains(&release.notes.len()), "{} : 3 à 7 notes", release.version);
            for note in release.notes {
                let texts = [note.lead.0, note.lead.1, note.text.0, note.text.1];
                for text in texts {
                    assert!(!text.trim().is_empty());
                    assert!(!text.contains('\u{2014}'), "pas de tiret cadratin : {text}");
                }
                if let Some((_, french, english)) = note.action {
                    assert!(!french.is_empty() && !english.is_empty());
                }
            }
        }
    }

    #[test]
    fn missing_setting_existing_profile_shows_current() {
        assert_eq!(versions(decide(None, "0.8.0", true)), Some(vec!["0.8.0"]));
    }

    #[test]
    fn missing_setting_fresh_install_only_records() {
        assert!(matches!(decide(None, "0.8.0", false), Verdict::Record));
    }

    #[test]
    fn same_version_shows_nothing() {
        assert!(matches!(decide(Some("0.8.0"), "0.8.0", true), Verdict::Nothing));
    }

    #[test]
    fn older_version_shows_current() {
        assert_eq!(versions(decide(Some("0.7.0"), "0.8.0", true)), Some(vec!["0.8.0"]));
    }

    #[test]
    fn skipped_versions_show_all_newest_first() {
        assert_eq!(versions(decide(Some("0.6.0"), "0.8.0", true)), Some(vec!["0.8.0", "0.7.0"]));
    }

    #[test]
    fn downgrade_shows_nothing() {
        assert!(matches!(decide(Some("0.8.0"), "0.7.0", true), Verdict::Nothing));
    }

    #[test]
    fn version_without_notes_only_records() {
        // (une version plus récente que toutes les notes : on ne montre pas les anciennes)
        assert!(matches!(decide(None, "0.9.1", true), Verdict::Record));
        assert!(matches!(decide(Some("0.9.0"), "0.9.1", true), Verdict::Record));
        assert_eq!(versions(decide(Some("0.7.0"), "0.9.1", true)), Some(vec!["0.9.0", "0.8.2", "0.8.1", "0.8.0"]));
    }

    #[test]
    fn titles_and_links() {
        assert_eq!(short("0.8.0"), "0.8");
        assert_eq!(short("0.8.1"), "0.8.1");
        assert_eq!(release_url("0.8.0"), "https://github.com/sachag1/vela/releases/tag/v0.8.0");
    }
}
