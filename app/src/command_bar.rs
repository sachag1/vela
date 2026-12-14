//! La barre de commande : ce qu'on y tape, et les lignes qu'elle propose.
//!
//! Reprise de celle d'Orbit (`app/src/command_bar.rs`) : même distinction
//! entre adresse et recherche, mêmes mots-clés, même calculatrice, même ordre
//! des lignes. En plus : une ligne « Demander à l'IA », qu'Orbit n'a pas.

use crate::{
    dev::t,
    engine::TabId,
    keys::{Command, PALETTE},
    settings::{Settings, KEYWORDS},
    store::{self, History},
};

// Glyphes de la police « Segoe Fluent Icons » de Windows 11.
pub const ICON_GLOBE: &str = "\u{E774}";
pub const ICON_SEARCH: &str = "\u{E721}";
pub const ICON_TAB: &str = "\u{E8A7}";
pub const ICON_HISTORY: &str = "\u{E81C}";
pub const ICON_STAR: &str = "\u{E734}";
pub const ICON_CALCULATOR: &str = "\u{E8EF}";
pub const ICON_COMMAND: &str = "\u{E756}";
pub const ICON_AI: &str = "\u{E99A}";

#[derive(Clone, Debug)]
pub enum Action {
    Go(String),
    Switch(TabId),
    Run(Command),
    Copy(String),
}

#[derive(Clone, Debug)]
pub struct Row {
    pub icon: &'static str,
    pub title: String,
    pub detail: String,
    /// Ce que fait Entrée sur cette ligne.
    pub hint: String,
    pub action: Action,
    /// Ouvre toujours un nouvel onglet, même depuis la barre d'adresse.
    pub new_tab: bool,
}

pub struct OpenTab<'a> {
    pub id: TabId,
    pub title: &'a str,
    pub url: &'a str,
}

/// Les lignes à proposer pour ce qui est tapé, la meilleure en premier :
/// réponse, mot-clé, adresse, recherche, IA, commandes, onglets ouverts,
/// historique, suggestions du moteur.
pub fn rows(
    typed: &str,
    tabs: &[OpenTab],
    history: &History,
    suggestions: &[String],
    settings: &Settings,
) -> Vec<Row> {
    let query = typed.trim();
    let mut rows = Vec::new();
    if query.is_empty() {
        for tab in tabs.iter().take(6) {
            rows.push(switch_row(tab));
        }
        return rows;
    }
    let lower = query.to_lowercase();

    // « ai … » : la question part directement à l'IA.
    if let Some(question) = lower.strip_prefix("ai ").map(|_| query[3..].trim()) {
        if !question.is_empty() {
            rows.push(ai_row(question, settings));
        }
    }

    let answer = store::calculate(query).map(|value| Row {
        icon: ICON_CALCULATOR,
        title: format!("= {value}"),
        detail: query.to_string(),
        hint: t("Copier", "Copy").into(),
        action: Action::Copy(value),
        new_tab: false,
    });
    // Une date ou une taille d'écran ressemble à un calcul : la réponse
    // passe alors après la recherche.
    let ambiguous = query.chars().filter(|c| "+-*/x".contains(*c)).count() <= 2
        && query.chars().all(|c| c.is_ascii_digit() || "-x/".contains(c));
    if !ambiguous {
        rows.extend(answer.clone());
    }

    if let Some((keyword, rest)) = query.split_once(' ') {
        let rest = rest.trim();
        if let Some((_, name, url)) = KEYWORDS.iter().find(|(name, _, _)| *name == keyword) {
            if !rest.is_empty() {
                rows.push(Row {
                    icon: ICON_SEARCH,
                    title: rest.to_string(),
                    detail: String::new(),
                    hint: format!("{} {}", t("Chercher sur", "Search"), name),
                    action: Action::Go(url.replace("%s", &store::encode(rest))),
                    new_tab: false,
                });
            }
        }
    }

    if let Some(address) = store::as_address(query) {
        rows.push(Row {
            icon: ICON_GLOBE,
            title: query.to_string(),
            detail: String::new(),
            hint: t("Ouvrir", "Open").into(),
            action: Action::Go(address),
            new_tab: false,
        });
    }

    rows.push(Row {
        icon: ICON_SEARCH,
        title: query.to_string(),
        detail: String::new(),
        hint: format!("{} {}", t("Chercher sur", "Search"), settings.engine().name),
        action: Action::Go(settings.search_url(query)),
        new_tab: false,
    });
    if ambiguous {
        rows.extend(answer);
    }
    if !lower.starts_with("ai ") && store::as_address(query).is_none() {
        rows.push(ai_row(query, settings));
    }

    if query.chars().count() >= 2 {
        let words: Vec<&str> = lower.split_whitespace().collect();
        let mut found: Vec<_> = PALETTE
            .iter()
            .filter(|(_, french, english, _)| {
                // (on trouve une commande dans l'une ou l'autre langue)
                let names = format!("{} {}", french.to_lowercase(), english.to_lowercase());
                words.iter().all(|word| names.contains(word))
            })
            .collect();
        // Le nom exact d'abord : « réglages » ouvre les réglages.
        found.sort_by_key(|(_, french, english, _)| french.to_lowercase() != lower && english.to_lowercase() != lower);
        rows.extend(found.into_iter().take(4).map(|(command, french, english, shortcut)| Row {
            icon: ICON_COMMAND,
            title: t(french, english).to_string(),
            detail: String::new(),
            hint: shortcut.replace("Maj", t("Maj", "Shift")),
            action: Action::Run(*command),
            new_tab: false,
        }));
    }

    let words: Vec<&str> = lower.split_whitespace().collect();
    let mut open: Vec<&str> = Vec::new();
    for tab in tabs
        .iter()
        .filter(|tab| {
            let haystack = format!("{} {}", tab.title.to_lowercase(), tab.url.to_lowercase());
            words.iter().all(|word| haystack.contains(word))
        })
        .take(4)
    {
        open.push(tab.url);
        rows.push(switch_row(tab));
    }

    for visit in history.search(query, 8) {
        if open.contains(&visit.url.as_str()) || rows.len() >= 12 {
            continue;
        }
        if rows.iter().filter(|row| row.icon == ICON_HISTORY || row.icon == ICON_STAR).count() >= 5 {
            break;
        }
        rows.push(Row {
            icon: if visit.bookmark { ICON_STAR } else { ICON_HISTORY },
            title: if visit.title.is_empty() {
                visit.url.clone()
            } else {
                visit.title.clone()
            },
            detail: store::display_host(&visit.url).to_string(),
            hint: String::new(),
            action: Action::Go(visit.url.clone()),
            new_tab: false,
        });
    }

    for suggestion in suggestions.iter().filter(|s| s.to_lowercase() != lower).take(5) {
        rows.push(Row {
            icon: ICON_SEARCH,
            title: suggestion.clone(),
            detail: String::new(),
            hint: String::new(),
            action: Action::Go(settings.search_url(suggestion)),
            new_tab: false,
        });
    }
    rows.truncate(14);
    rows
}

fn switch_row(tab: &OpenTab) -> Row {
    Row {
        icon: ICON_TAB,
        title: if tab.title.is_empty() {
            tab.url.to_string()
        } else {
            tab.title.to_string()
        },
        detail: store::display_host(tab.url).to_string(),
        hint: t("Aller à l'onglet", "Switch to Tab").into(),
        action: Action::Switch(tab.id),
        new_tab: false,
    }
}

pub fn ai_row(question: &str, settings: &Settings) -> Row {
    Row {
        icon: ICON_AI,
        title: question.to_string(),
        detail: String::new(),
        hint: format!("{} {}", t("Demander à", "Ask"), settings.ai().name),
        action: Action::Go(settings.ai_url(question)),
        new_tab: true,
    }
}

/// Les suggestions du moteur pour ce qui est tapé. Bloquant : à appeler hors
/// du fil de l'interface. Réponse OpenSearch : `["tapé", ["suggestion", …]]`.
pub fn fetch_suggestions(template: &str, query: &str) -> Vec<String> {
    if template.is_empty() {
        return Vec::new();
    }
    let url = template.replace("%s", &store::encode(query));
    let Ok(response) = ureq::get(&url)
        .timeout(std::time::Duration::from_secs(2))
        .call()
    else {
        return Vec::new();
    };
    let Ok(body) = response.into_string() else {
        return Vec::new();
    };
    serde_json::from_str::<serde_json::Value>(&body)
        .ok()
        .and_then(|value| value.get(1).cloned())
        .and_then(|list| serde_json::from_value::<Vec<String>>(list).ok())
        .unwrap_or_default()
}
