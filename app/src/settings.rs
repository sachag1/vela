//! Les réglages de Vela, gardés dans `settings.json`, et les thèmes.

use std::sync::atomic::{AtomicUsize, Ordering};

use serde::{Deserialize, Serialize};

use crate::{safe, store};

/// Un thème : toujours sombre, sobre, sans couleur vive. Seuls changent la
/// teinte du fond et sa profondeur.
pub struct Theme {
    pub id: &'static str,
    pub french: &'static str,
    pub english: &'static str,
    /// Le fond de l'interface, du haut vers le bas.
    pub top: u32,
    pub bottom: u32,
    /// Les panneaux posés par-dessus la page (barre de commande, réglages).
    pub panel: u32,
    pub text: u32,
    pub dim: u32,
    pub faint: u32,  // avec transparence
    /// Les petits textes discrets (adresses, dates, raccourcis) : `faint` ne
    /// sert qu'aux traits et aux icônes, trop sombre pour être lu.
    pub note: u32, // avec transparence
    pub hover: u32,  // avec transparence
    pub stroke: u32, // avec transparence
    /// La matière des boutons et des panneaux, si elle n'est pas un simple voile.
    pub night: Option<Night>,
}

/// Le verre de nuit du site (voir `browser/look.rs`), avec transparence sauf
/// les deux textes. Un bord a trois teintes : au plus près de la lumière
/// (`hot`), autour (`rim`), et à l'opposé (`far`).
pub struct Night {
    pub glass: u32,
    pub glass_up: u32,
    pub edge_hot: u32,
    pub edge_rim: u32,
    pub edge_far: u32,
    pub edge_inner: u32,
    pub edge_glow: u32,
    pub choice_hot: u32,
    pub choice_rim: u32,
    pub choice_far: u32,
    pub choice_below: u32,
    pub choice_glow: u32,
    pub panel_hot: u32,
    pub panel_rim: u32,
    pub panel_far: u32,
    pub lamp_hot: u32,
    pub lamp_rim: u32,
    pub lamp_far: u32,
    pub lamp_inner: u32,
    pub lamp_glow: u32,
    pub lamp_text: u32,
    pub lamp_text_over: u32,
}

pub static THEMES: [Theme; 5] = [
    Theme {
        id: "graphite",
        french: "Graphite",
        english: "Graphite",
        top: 0x1a1a1c,
        bottom: 0x121213,
        panel: 0x1c1c1f,
        text: 0xececee,
        dim: 0xa8a8b0,
        faint: 0xffffff59,
        note: 0xffffff7a,
        hover: 0xffffff14,
        stroke: 0xffffff14,
        night: None,
    },
    Theme {
        id: "noir",
        french: "Noir",
        english: "Black",
        top: 0x0b0b0c,
        bottom: 0x050505,
        panel: 0x101011,
        text: 0xe8e8ea,
        dim: 0x9a9aa2,
        faint: 0xffffff52,
        note: 0xffffff7a,
        hover: 0xffffff12,
        stroke: 0xffffff12,
        night: None,
    },
    Theme {
        id: "ardoise",
        french: "Ardoise",
        english: "Slate",
        top: 0x1a1d22,
        bottom: 0x111317,
        panel: 0x1b1e24,
        text: 0xe9ecf0,
        dim: 0xa3aab5,
        faint: 0xffffff59,
        note: 0xffffff7a,
        hover: 0xffffff14,
        stroke: 0xffffff14,
        night: None,
    },
    Theme {
        id: "moka",
        french: "Moka",
        english: "Mocha",
        top: 0x1e1b19,
        bottom: 0x141211,
        panel: 0x201d1b,
        text: 0xefebe7,
        dim: 0xb0a8a0,
        faint: 0xffffff59,
        note: 0xffffff7a,
        hover: 0xffffff14,
        stroke: 0xffffff14,
        night: None,
    },
    Theme {
        id: "horizon",
        french: "Horizon",
        english: "Horizon",
        top: 0x090e1b,
        bottom: 0x04070f,
        panel: 0x0a1020,
        text: 0xe9eff7,
        dim: 0x9fadc2,
        faint: 0xb4d2ff59,
        note: 0xc8dcff85,
        hover: 0x78a8ff1c,
        stroke: 0x8cb8ff24,
        night: Some(Night {
            glass: 0x040a18b8,
            glass_up: 0x0b1f3be6,
            edge_hot: 0xdff1ff66,
            edge_rim: 0x97c2f04d,
            edge_far: 0x97c2f01f,
            edge_inner: 0x73bdff38,
            edge_glow: 0x65a7fa40,
            choice_hot: 0xeaf6ffff,
            choice_rim: 0x96d1ffcc,
            choice_far: 0x96d1ff33,
            choice_below: 0x73bdff70,
            choice_glow: 0x65a7fa66,
            panel_hot: 0xdff1ff8c,
            panel_rim: 0x97c2f05c,
            panel_far: 0x97c2f01f,
            lamp_hot: 0xfff4c8ff,
            lamp_rim: 0xfdb34cff,
            lamp_far: 0xfdb34c38,
            lamp_inner: 0xfdb34c4d,
            lamp_glow: 0xf8962d73,
            lamp_text: 0xffd068,
            lamp_text_over: 0xffecb1,
        }),
    },
];

static CURRENT: AtomicUsize = AtomicUsize::new(0);

/// Le thème en cours.
pub fn th() -> &'static Theme {
    &THEMES[CURRENT.load(Ordering::Relaxed)]
}

pub fn set_theme(id: &str) {
    let index = THEMES.iter().position(|theme| theme.id == id).unwrap_or(0);
    CURRENT.store(index, Ordering::Relaxed);
}

/// Une couleur d'espace : teinte son icône et, légèrement, le fond.
pub struct SpaceColor {
    pub id: &'static str,
    pub french: &'static str,
    pub english: &'static str,
    pub rgb: u32,
}

/// Claires et peu saturées : lisibles en icône sur tous les thèmes.
pub static SPACE_COLORS: [SpaceColor; 8] = [
    SpaceColor { id: "red", french: "Rouge", english: "Red", rgb: 0xe8837e },
    SpaceColor { id: "orange", french: "Orange", english: "Orange", rgb: 0xe6a06a },
    SpaceColor { id: "yellow", french: "Jaune", english: "Yellow", rgb: 0xdcc46c },
    SpaceColor { id: "green", french: "Vert", english: "Green", rgb: 0x8fc98a },
    SpaceColor { id: "teal", french: "Turquoise", english: "Teal", rgb: 0x6fc7c0 },
    SpaceColor { id: "blue", french: "Bleu", english: "Blue", rgb: 0x7fabec },
    SpaceColor { id: "violet", french: "Violet", english: "Violet", rgb: 0xab96ec },
    SpaceColor { id: "pink", french: "Rose", english: "Pink", rgb: 0xe590bd },
];

/// La couleur de cet identifiant ; rien s'il est vide ou inconnu (une version
/// plus récente, sur un autre ordinateur, peut en avoir d'autres).
pub fn space_color(id: &str) -> Option<u32> {
    SPACE_COLORS.iter().find(|color| color.id == id).map(|color| color.rgb)
}

/// `base`, avec une part de `color`.
pub fn tint(base: u32, color: u32, part: f32) -> u32 {
    [16, 8, 0].into_iter().fold(0, |mixed, shift| {
        let channel = |value: u32| ((value >> shift) & 0xff) as f32;
        let value = channel(base) + (channel(color) - channel(base)) * part;
        mixed | (value.round() as u32) << shift
    })
}

/// Un moteur de recherche ou un assistant : identifiant, nom, adresse où `%s`
/// est ce qu'on cherche, adresse des suggestions (ou rien).
pub struct Service {
    pub id: &'static str,
    pub name: &'static str,
    pub url: &'static str,
    pub suggest: &'static str,
}

pub static SEARCH_ENGINES: [Service; 4] = [
    Service {
        id: "google",
        name: "Google",
        url: "https://www.google.com/search?q=%s",
        suggest: "https://suggestqueries.google.com/complete/search?client=chrome&q=%s",
    },
    Service {
        id: "duckduckgo",
        name: "DuckDuckGo",
        url: "https://duckduckgo.com/?q=%s",
        suggest: "https://duckduckgo.com/ac/?type=list&q=%s",
    },
    Service {
        id: "bing",
        name: "Bing",
        url: "https://www.bing.com/search?q=%s",
        suggest: "https://www.bing.com/osjson.aspx?query=%s",
    },
    Service {
        id: "brave",
        name: "Brave",
        url: "https://search.brave.com/search?q=%s",
        suggest: "https://search.brave.com/api/suggest?q=%s",
    },
];

pub static ASSISTANTS: [Service; 4] = [
    Service {
        id: "claude",
        name: "Claude",
        url: "https://claude.ai/new?q=%s",
        suggest: "",
    },
    Service {
        id: "chatgpt",
        name: "ChatGPT",
        url: "https://chatgpt.com/?q=%s",
        suggest: "",
    },
    Service {
        id: "perplexity",
        name: "Perplexity",
        url: "https://www.perplexity.ai/search?q=%s",
        suggest: "",
    },
    Service {
        id: "mistral",
        name: "Le Chat",
        url: "https://chat.mistral.ai/chat?q=%s",
        suggest: "",
    },
];

/// « gh rust » : un mot-clé, puis ce qu'on cherche sur ce site.
pub static KEYWORDS: [(&str, &str, &str); 3] = [
    ("gh", "GitHub", "https://github.com/search?q=%s"),
    ("yt", "YouTube", "https://www.youtube.com/results?search_query=%s"),
    ("w", "Wikipedia", "https://en.wikipedia.org/w/index.php?search=%s"),
];

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub theme: String,
    /// Le fond quand aucune page n'est ouverte : "horizon", "nuit" (les
    /// étoiles, sans soleil ni mouvement) ou "uni".
    pub backdrop: String,
    /// Le verre liquide sur les pastilles ; sinon un aplat discret.
    pub glass: bool,
    /// « fr » ou « en » ; sans ce réglage, la langue de Windows.
    pub language: Option<String>,
    pub search: String,
    /// Proposer des recherches pendant la frappe (envoie ce qui est tapé au
    /// moteur de recherche).
    pub suggestions: bool,
    pub assistant: String,
    /// Le bloqueur de publicité : 2 = standard, 3 = maximal.
    pub blocker_level: u8,
    /// Retirer les publicités des streams Twitch (script vaft, voir
    /// `twitch_vaft.js`).
    pub block_twitch_ads: bool,
    /// La protection contre le pistage du moteur, au niveau strict (sinon
    /// équilibré). Toujours stricte en fenêtre privée.
    pub strict_tracking: bool,
    /// Proposer, dans le panneau latéral, de faire de Vela le navigateur par
    /// défaut. Éteint dès qu'on écarte la proposition.
    pub default_prompt: bool,
    /// Mettre en pause les onglets qu'on ne regarde plus, pour la mémoire.
    pub sleep_tabs: bool,
    /// La miniature d'un onglet, quand la souris s'attarde sur sa ligne.
    pub tab_preview: bool,
    /// La vidéo d'un onglet qu'on quitte passe d'elle-même dans une petite fenêtre.
    pub float_video: bool,
    /// Le rangement des onglets par sujet : 0 sur demande, 1 proposer, 2 automatique.
    pub tidy: u8,
    /// La dernière version dont on a montré les nouveautés (ou notée à la
    /// première installation). Sans elle, on ne sait pas d'où l'on vient.
    pub last_version: Option<String>,
    /// Les sites qui s'ouvrent toujours dans le même espace.
    pub link_rules: Vec<crate::link_rules::LinkRule>,
    /// Retrouver une page par son texte : l'index local (`recall`), et les
    /// sites qu'il ne lit jamais. Propre à cet ordinateur.
    pub recall: bool,
    pub recall_excluded: Vec<String>,
    /// Fenêtre privée : les réglages n'y sont jamais écrits.
    #[serde(skip)]
    pub private: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: "horizon".into(),
            backdrop: "horizon".into(),
            glass: true,
            language: None,
            search: "google".into(),
            suggestions: true,
            assistant: "claude".into(),
            blocker_level: 3,
            block_twitch_ads: true,
            strict_tracking: false,
            default_prompt: true,
            sleep_tabs: true,
            tab_preview: true,
            float_video: true,
            tidy: 0,
            last_version: None,
            link_rules: Vec::new(),
            recall: true,
            recall_excluded: Vec::new(),
            private: false,
        }
    }
}

impl Settings {
    pub fn load() -> Self {
        let folder = store::data_dir();
        let (kept, _) = safe::read(&folder.join("settings.json"));
        let known = folder.join("session.json").exists() || folder.join("account.bin").exists();
        kept.unwrap_or_else(|| Self::first(known))
    }

    /// Les réglages d'un profil qui n'en a pas. Horizon n'accueille que les
    /// nouveaux : un profil déjà utilisé garde le thème qu'il a toujours vu.
    fn first(known: bool) -> Self {
        let mut settings = Self::default();
        if known {
            settings.theme = "graphite".into();
        }
        settings
    }

    pub fn save(&self) {
        if self.private {
            return;
        }
        if let Ok(json) = serde_json::to_vec_pretty(self) {
            safe::keep(store::data_dir().join("settings.json"), json);
        }
    }

    pub fn engine(&self) -> &'static Service {
        SEARCH_ENGINES
            .iter()
            .find(|engine| engine.id == self.search)
            .unwrap_or(&SEARCH_ENGINES[0])
    }

    pub fn ai(&self) -> &'static Service {
        ASSISTANTS
            .iter()
            .find(|assistant| assistant.id == self.assistant)
            .unwrap_or(&ASSISTANTS[0])
    }

    pub fn search_url(&self, query: &str) -> String {
        self.engine().url.replace("%s", &store::encode(query))
    }

    pub fn ai_url(&self, query: &str) -> String {
        self.ai().url.replace("%s", &store::encode(query))
    }

    /// L'adresse des suggestions, ou rien si elles sont coupées.
    pub fn suggest_template(&self) -> &'static str {
        if self.suggestions {
            self.engine().suggest
        } else {
            ""
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_new_profile_starts_in_horizon() {
        assert_eq!(Settings::first(false).theme, "horizon");
        assert_eq!(Settings::first(true).theme, "graphite");
        let kept: Settings = serde_json::from_str(r#"{ "theme": "moka" }"#).unwrap();
        assert_eq!(kept.theme, "moka");
        assert_eq!(kept.backdrop, "horizon");
    }
}
