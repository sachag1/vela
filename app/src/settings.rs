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
    /// Le ciel qui va avec, pour la fenêtre sans page.
    pub sky: Option<Sky>,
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

/// Ce que la carte graphique dessine quand aucune page n'est ouverte. Les
/// couleurs d'une planète : fond, ciel loin, ciel près, liseré, deux franges,
/// soleil, ciel chaud, second arc.
pub enum Sky {
    Planet([[f32; 3]; 9]),
    Eclipse,
    Chrome,
    Ember,
}

/// `a`, avec `part` pour cent de `b`.
const fn mix(a: u32, b: u32, part: u32) -> u32 {
    let mut mixed = 0;
    let mut shift = 0;
    while shift < 24 {
        let channel = (((a >> shift) & 0xff) * (100 - part) + ((b >> shift) & 0xff) * part + 50) / 100;
        mixed |= channel << shift;
        shift += 8;
    }
    mixed
}

const fn alpha(color: u32, alpha: u32) -> u32 {
    color << 8 | alpha
}

/// Un thème assorti à son ciel, fait comme Horizon à partir de trois couleurs :
/// le fil de lumière, sa lueur, et le verre. L'ambre de l'action principale ne
/// change pas.
const fn night_theme(id: &'static str, french: &'static str, english: &'static str, [rim, glow, glass]: [u32; 3], sky: Sky) -> Theme {
    const WHITE: u32 = 0xffffff;
    let line = mix(rim, 0x909090, 15);
    let inner = mix(rim, glow, 60);
    Theme {
        id,
        french,
        english,
        top: mix(glass, glow, 4),
        bottom: mix(glass, 0, 38),
        panel: mix(glass, glow, 5),
        text: mix(0xeeeef2, rim, 12),
        dim: mix(0xa4a4ac, rim, 25),
        faint: alpha(mix(rim, WHITE, 25), 0x59),
        note: alpha(mix(rim, WHITE, 45), 0x85),
        hover: alpha(mix(glow, WHITE, 10), 0x1c),
        stroke: alpha(rim, 0x24),
        night: Some(Night {
            glass: alpha(glass, 0xb8),
            glass_up: alpha(mix(glass, glow, 16), 0xe6),
            edge_hot: alpha(mix(rim, WHITE, 70), 0x66),
            edge_rim: alpha(line, 0x4d),
            edge_far: alpha(line, 0x1f),
            edge_inner: alpha(inner, 0x38),
            edge_glow: alpha(glow, 0x40),
            choice_hot: alpha(mix(rim, WHITE, 80), 0xff),
            choice_rim: alpha(rim, 0xcc),
            choice_far: alpha(rim, 0x33),
            choice_below: alpha(inner, 0x70),
            choice_glow: alpha(glow, 0x66),
            panel_hot: alpha(mix(rim, WHITE, 70), 0x8c),
            panel_rim: alpha(line, 0x5c),
            panel_far: alpha(line, 0x1f),
            lamp_hot: 0xfff4c8ff,
            lamp_rim: 0xfdb34cff,
            lamp_far: 0xfdb34c38,
            lamp_inner: 0xfdb34c4d,
            lamp_glow: 0xf8962d73,
            lamp_text: 0xffd068,
            lamp_text_over: 0xffecb1,
        }),
        sky: Some(sky),
    }
}

/// Les thèmes unis, avant ceux qui ont un ciel.
const PLAIN: usize = 4;

pub fn plain_themes() -> &'static [Theme] {
    &THEMES[..PLAIN]
}

/// Les thèmes assortis à un ciel ; leur identifiant est aussi celui du ciel.
pub fn skies() -> &'static [Theme] {
    &THEMES[PLAIN..]
}

static THEMES: [Theme; 12] = [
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
        sky: None,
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
        sky: None,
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
        sky: None,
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
        sky: None,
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
        sky: Some(Sky::Planet([
            [0.012, 0.016, 0.034],
            [0.03, 0.12, 0.72],
            [0.2, 0.52, 1.0],
            [0.55, 0.78, 1.0],
            [1.0, 0.56, 0.16],
            [1.0, 0.26, 0.42],
            [1.0, 0.86, 0.66],
            [1.0, 0.58, 0.28],
            [0.45, 0.35, 1.0],
        ])),
    },
    night_theme(
        "crepuscule",
        "Crépuscule",
        "Dusk",
        [0xf0aaff, 0xce5cf0, 0x12061a],
        Sky::Planet([
            [0.022, 0.01, 0.034],
            [0.34, 0.04, 0.62],
            [0.95, 0.24, 0.72],
            [1.0, 0.66, 0.88],
            [1.0, 0.5, 0.22],
            [0.62, 0.24, 1.0],
            [1.0, 0.8, 0.66],
            [1.0, 0.42, 0.4],
            [0.95, 0.3, 0.62],
        ]),
    ),
    night_theme(
        "boreale",
        "Boréale",
        "Aurora",
        [0x96ffda, 0x28d6a0, 0x031212],
        Sky::Planet([
            [0.006, 0.02, 0.024],
            [0.0, 0.3, 0.3],
            [0.08, 0.82, 0.54],
            [0.6, 1.0, 0.86],
            [0.55, 1.0, 0.36],
            [0.1, 0.62, 0.86],
            [0.92, 1.0, 0.8],
            [0.5, 0.95, 0.45],
            [0.2, 0.7, 0.85],
        ]),
    ),
    night_theme(
        "mars",
        "Mars",
        "Mars",
        [0xffba96, 0xf46234, 0x180805],
        Sky::Planet([
            [0.032, 0.012, 0.01],
            [0.52, 0.07, 0.03],
            [1.0, 0.36, 0.11],
            [1.0, 0.72, 0.48],
            [0.36, 0.66, 1.0],
            [0.2, 0.36, 1.0],
            [0.62, 0.84, 1.0],
            [0.4, 0.62, 1.0],
            [0.9, 0.32, 0.18],
        ]),
    ),
    night_theme(
        "argent",
        "Argent",
        "Silver",
        [0xe2e8f0, 0xbec8d6, 0x0a0b0e],
        Sky::Planet([
            [0.013, 0.014, 0.016],
            [0.2, 0.215, 0.24],
            [0.66, 0.69, 0.74],
            [0.9, 0.93, 0.97],
            [0.86, 0.88, 0.92],
            [0.46, 0.48, 0.54],
            [0.96, 0.97, 1.0],
            [0.55, 0.57, 0.62],
            [0.52, 0.54, 0.6],
        ]),
    ),
    night_theme(
        "eclipse",
        "Éclipse",
        "Eclipse",
        [0xbed4ff, 0x789cff, 0x050814],
        Sky::Eclipse,
    ),
    night_theme(
        "chrome",
        "Chrome",
        "Chrome",
        [0xd6e2f6, 0x96acd6, 0x080b14],
        Sky::Chrome,
    ),
    night_theme(
        "braise",
        "Braise",
        "Ember",
        [0xff9ebc, 0xec4278, 0x100616],
        Sky::Ember,
    ),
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
    /// Le fond quand aucune page n'est ouverte : un ciel (voir `skies`),
    /// "nuit" (les étoiles, sans soleil ni mouvement) ou "uni".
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

    /// Le ciel à dessiner sans page, sauf si le fond est uni. Un nom inconnu
    /// (d'une version plus récente) donne Horizon.
    pub fn sky(&self) -> Option<&'static Sky> {
        let of = |id: &str| skies().iter().find(|theme| theme.id == id).and_then(|theme| theme.sky.as_ref());
        match self.backdrop.as_str() {
            "uni" => None,
            // La nuit étoilée prend les couleurs du thème, s'il a une planète.
            "nuit" => of(&self.theme).filter(|sky| matches!(sky, Sky::Planet(_))).or_else(|| of("horizon")),
            id => of(id).or_else(|| of("horizon")),
        }
    }

    /// L'interface suit-elle les couleurs du fond ?
    pub fn matched(&self) -> bool {
        skies().iter().any(|theme| theme.id == self.theme && match self.backdrop.as_str() {
            "uni" => true,
            // La nuit étoilée n'existe que pour une planète.
            "nuit" => matches!(theme.sky, Some(Sky::Planet(_))),
            id => theme.id == id,
        })
    }

    /// Un fond sans couleurs à lui : celles d'un ciel y restent possibles.
    fn calm(&self) -> bool {
        matches!(self.backdrop.as_str(), "uni" | "nuit")
    }

    /// Le thème venu d'un autre ordinateur : le ciel qui va avec le suit, sinon
    /// l'aube d'ici garderait les boutons de là-bas.
    pub fn receive_theme(&mut self, id: &str) {
        self.theme = id.to_string();
        if !self.calm() && skies().iter().any(|theme| theme.id == id) {
            self.backdrop = id.to_string();
        }
        set_theme(id);
    }

    /// Change le fond, et les couleurs avec lui si elles lui sont assorties.
    pub fn choose_backdrop(&mut self, id: &str) {
        let matched = self.matched();
        self.backdrop = id.to_string();
        if matched && skies().iter().any(|theme| theme.id == id) {
            self.theme = id.to_string();
        } else if matched && !self.matched() {
            self.theme = "horizon".into();
        }
        set_theme(&self.theme);
    }

    /// Un thème uni, ou `None` : les couleurs du fond.
    pub fn choose_theme(&mut self, id: Option<&str>) {
        if id.is_none() && self.matched() {
            return;
        }
        let sky = skies().iter().find(|theme| theme.id == self.backdrop).map_or("horizon", |theme| theme.id);
        self.theme = id.unwrap_or(sky).to_string();
        set_theme(&self.theme);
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

    #[test]
    fn the_colors_follow_the_backdrop_only_when_matched() {
        let mut settings = Settings::default();
        settings.choose_backdrop("mars");
        assert_eq!(settings.theme, "mars");
        settings.choose_backdrop("uni");
        assert_eq!(settings.theme, "mars");
        assert!(settings.sky().is_none());
        settings.choose_theme(None);
        assert_eq!(settings.theme, "mars");
        settings.choose_theme(Some("noir"));
        settings.choose_backdrop("chrome");
        assert_eq!(settings.theme, "noir");
        assert!(matches!(settings.sky(), Some(Sky::Chrome)));
        settings.choose_theme(None);
        assert_eq!(settings.theme, "chrome");
        settings.choose_backdrop("inconnu");
        assert!(matches!(settings.sky(), Some(Sky::Planet(_))));
    }

    #[test]
    fn a_theme_from_another_computer_brings_its_sky() {
        let mut settings = Settings::default();
        settings.receive_theme("mars");
        assert_eq!(settings.backdrop, "mars");
        assert!(settings.matched());
        settings.receive_theme("noir");
        assert_eq!(settings.backdrop, "mars");
        settings.choose_backdrop("uni");
        settings.receive_theme("argent");
        assert_eq!(settings.backdrop, "uni");
    }

    #[test]
    fn the_starry_night_takes_the_colors_of_a_planet() {
        let mut settings = Settings::default();
        settings.choose_backdrop("mars");
        settings.choose_backdrop("nuit");
        assert_eq!(settings.theme, "mars");
        assert!(settings.matched());
        settings.choose_backdrop("eclipse");
        settings.choose_backdrop("nuit");
        assert_eq!(settings.theme, "horizon");
        settings.receive_theme("chrome");
        assert!(!settings.matched());
        settings.choose_theme(None);
        assert_eq!(settings.theme, "horizon");
    }

    #[test]
    fn every_sky_has_its_colors() {
        assert!(plain_themes().iter().all(|theme| theme.night.is_none() && theme.sky.is_none()));
        assert!(skies().iter().all(|theme| theme.night.is_some() && theme.sky.is_some()));
    }
}
