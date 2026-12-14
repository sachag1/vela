//! Le rangement des onglets par sujet : de la logique pure, sans interface.
//!
//! On lui donne les onglets libres (titre, adresse, description, extrait) et
//! les groupes automatiques déjà en place ; il rend les groupes à créer ou à
//! compléter, avec leur nom. Trois règles passent avant tout :
//! - un groupe réunit au moins deux onglets et porte un nom sûr (un lieu, un
//!   sujet connu, un mot que ses titres partagent), sinon une catégorie claire ;
//! - un onglet qui ne va nulle part reste seul, il n'y a pas de fourre-tout ;
//! - ce qui est déjà rangé ne bouge plus : un nouvel onglet rejoint un groupe
//!   existant ou en fonde un avec d'autres onglets libres.

use super::catalog::{self, Topic};

/// Un onglet à ranger.
#[derive(Clone, Debug, Default)]
pub struct Page {
    pub id: u64,
    pub title: String,
    pub url: String,
    /// La description de la page, si elle est connue.
    pub about: String,
    /// Le début de son texte, si elle est chargée.
    pub excerpt: String,
    /// L'onglet d'où il a été ouvert.
    pub opener: Option<u64>,
}

/// Ce que la page dit d'elle-même : sa description et le début de son texte.
/// Rendu tel quel par le moteur, en JSON : `["description", "extrait"]`.
pub const DESCRIBE_SCRIPT: &str = r#"(()=>{try{const m=n=>{const e=document.querySelector('meta[name="'+n+'"],meta[property="'+n+'"]');return e?(e.content||''):''};const d=(m('description')||m('og:description')).replace(/\s+/g,' ').trim().slice(0,300);const r=document.querySelector('main,article,[role=main]')||document.body;const t=((r&&r.innerText)||'').replace(/\s+/g,' ').trim().slice(0,400);return [d,t]}catch(e){return ['','']}})()"#;

/// Un groupe automatique déjà en place : ses membres font partie des pages données.
#[derive(Clone, Debug)]
pub struct Standing {
    pub folder: String,
    pub key: String,
    pub name: String,
    pub members: Vec<u64>,
}

/// Un groupe à créer (`folder` vide) ou à compléter, et les onglets à y mettre.
#[derive(Clone, Debug, PartialEq)]
pub struct Group {
    pub folder: Option<String>,
    pub key: String,
    pub name: String,
    pub members: Vec<u64>,
}

/// La couleur (`settings::SPACE_COLORS`) et le glyphe d'un groupe, d'après sa clé.
pub fn look(key: &str) -> (&'static str, &'static str) {
    let category = match key.split_once(':') {
        Some(("cat", category)) => category,
        Some((_, topic)) if topic.starts_with("travel-") => "travel",
        Some((_, topic)) if topic.starts_with("home-") => "home",
        Some((_, topic)) => catalog::TOPICS.iter().find(|item| item.key == topic).map_or("", |item| item.category),
        None => "",
    };
    match category {
        "work" => ("violet", "\u{E821}"),
        "code" => ("blue", "\u{E943}"),
        "shopping" => ("orange", "\u{E7BF}"),
        "videos" => ("red", "\u{E714}"),
        "social" => ("pink", "\u{E716}"),
        "news" => ("yellow", "\u{E774}"),
        "travel" => ("teal", "\u{E709}"),
        "study" => ("green", "\u{E7BE}"),
        "finance" => ("green", "\u{E8C7}"),
        "health" => ("red", "\u{EB51}"),
        "food" => ("orange", "\u{EC32}"),
        "home" => ("yellow", "\u{E80F}"),
        "games" => ("violet", "\u{E7FC}"),
        "music" => ("pink", "\u{E8D6}"),
        "admin" => ("blue", "\u{E736}"),
        "ai" => ("violet", "\u{EA80}"),
        "sport" => ("green", "\u{E7C1}"),
        "cars" => ("red", "\u{E804}"),
        // Un sujet libre (« Checkout ») : une couleur à lui, toujours la même.
        _ if key.starts_with("topic:") => {
            const COLOURS: [&str; 6] = ["blue", "teal", "violet", "green", "orange", "pink"];
            (COLOURS[key.bytes().map(usize::from).sum::<usize>() % COLOURS.len()], "")
        }
        _ => ("", ""),
    }
}

/// Les réglages du rangement, mesurés sur des sessions d'essai.
#[derive(Clone, Debug)]
pub struct Knobs {
    /// La ressemblance moyenne à partir de laquelle deux groupes se réunissent.
    pub link: f32,
    /// Ce qu'ajoute un mot rare partagé par deux titres (deux au plus).
    pub shared: f32,
    /// Ce qu'ajoute le fait d'avoir été ouvert l'un depuis l'autre.
    pub opener: f32,
    /// La ressemblance d'un groupe à un sujet connu pour en prendre le nom.
    pub topic: f32,
    /// La ressemblance d'un onglet à une catégorie pour y entrer sans site connu.
    pub category: f32,
    /// L'avance que cette catégorie doit avoir sur la suivante.
    pub margin: f32,
    /// La part des titres d'un groupe qui doivent partager le mot qui le nomme.
    pub share: f32,
    /// La ressemblance moyenne d'un onglet à un groupe en place pour le rejoindre.
    pub join: f32,
    /// Ce qu'on passe à un onglet libre qui porte le mot ou le lieu d'un groupe.
    pub carried: f32,
    /// La ressemblance d'un onglet libre au sujet connu d'un groupe pour le rejoindre.
    pub pull: f32,
}

impl Default for Knobs {
    fn default() -> Self {
        Knobs { link: 0.28, shared: 0.10, opener: 0.08, topic: 0.42, category: 0.30, margin: 0.04, share: 0.6, join: 0.36, carried: 0.10, pull: 0.30 }
    }
}

/// Le plan de rangement, ou rien si les vecteurs ne sont pas disponibles.
pub fn plan(pages: &[Page], standing: &[Standing], french: bool, embed: &dyn Fn(&[String]) -> Option<Vec<Vec<f32>>>) -> Option<Vec<Group>> {
    plan_with(&Knobs::default(), pages, standing, french, embed)
}

/// Ce qu'on sait d'un onglet une fois lu.
struct Seen {
    vector: Vec<f32>,
    /// La catégorie de son site (vide : site généraliste), s'il est connu.
    site: Option<&'static str>,
    /// Sa catégorie d'après son texte, et le sujet le plus proche.
    sense: Option<&'static str>,
    /// Le sujet connu le plus proche de son texte (sa clé), et de combien.
    topic: (&'static str, f32),
    keys: Vec<Word>,
    /// Son titre nettoyé, en mots comparables (voir `plain`).
    plain: String,
    title: String,
    places: Vec<usize>,
    /// Une page interne ou vide, qu'on ne range jamais.
    blank: bool,
}

#[derive(Clone)]
struct Word {
    key: String,
    shown: String,
    /// Écrit comme un nom propre (majuscule ailleurs qu'en tête, chiffres).
    proper: bool,
    /// Son rang dans le titre (le sujet vient d'habitude en premier).
    rank: usize,
}

pub fn plan_with(knobs: &Knobs, pages: &[Page], standing: &[Standing], french: bool, embed: &dyn Fn(&[String]) -> Option<Vec<Vec<f32>>>) -> Option<Vec<Group>> {
    if pages.is_empty() {
        return Some(Vec::new());
    }
    // Tous les textes en un seul appel : titres, descriptions, extraits, puis sujets connus.
    let mut texts = Vec::with_capacity(pages.len() * 3 + catalog::TOPICS.len());
    for page in pages {
        let host = host(&page.url).unwrap_or_default();
        texts.push(clean_title(&page.title, &host));
        texts.push(page.about.clone());
        texts.push(page.excerpt.clone());
    }
    texts.extend(catalog::TOPICS.iter().map(|topic| topic.words.to_string()));
    let vectors = embed(&texts)?;
    if vectors.len() != texts.len() {
        return None;
    }
    let anchors = &vectors[pages.len() * 3..];
    let seen: Vec<Seen> = pages
        .iter()
        .enumerate()
        .map(|(at, page)| {
            let host = host(&page.url);
            let mut vector = vec![0.0; vectors[at * 3].len()];
            for (part, weight) in [(0, 1.0), (1, 0.6), (2, 0.4)] {
                add(&mut vector, &vectors[at * 3 + part], weight);
            }
            normalize(&mut vector);
            let title = &texts[at * 3];
            let folded = format!(" {} {} ", fold(title), fold(&slug(&page.url)));
            Seen {
                sense: sense(knobs, &vector, anchors),
                site: host.as_deref().and_then(site),
                topic: catalog::TOPICS.iter().zip(anchors).filter(|(topic, _)| !topic.french.is_empty()).map(|(topic, anchor)| (topic.key, dot(&vector, anchor))).max_by(|a, b| a.1.total_cmp(&b.1)).unwrap_or(("", 0.0)),
                keys: words(title),
                plain: plain(title),
                title: title.clone(),
                places: places(&folded),
                blank: host.is_none() || vector.iter().all(|value| *value == 0.0),
                vector,
            }
        })
        .collect();

    let index = |id: u64| pages.iter().position(|page| page.id == id);
    // Ce qui est déjà rangé ne bouge plus.
    let placed: Vec<Vec<usize>> = standing.iter().map(|group| group.members.iter().filter_map(|id| index(*id)).collect()).collect();
    let mut free: Vec<usize> = (0..pages.len()).filter(|at| !seen[*at].blank && !placed.iter().any(|members| members.contains(at))).collect();
    let likeness = |a: usize, b: usize| {
        let mut value = dot(&seen[a].vector, &seen[b].vector);
        let shared = seen[a].keys.iter().filter(|word| seen[b].keys.iter().any(|other| other.key == word.key)).count()
            + seen[a].places.iter().filter(|place| seen[b].places.contains(place)).count();
        value += knobs.shared * shared.min(2) as f32;
        if pages[a].opener == Some(pages[b].id) || pages[b].opener == Some(pages[a].id) {
            value += knobs.opener;
        }
        value
    };
    let mut additions: Vec<Vec<usize>> = vec![Vec::new(); standing.len()];

    // 1. Un onglet libre rejoint le groupe de sujet en place qui lui ressemble le plus.
    free.retain(|at| {
        let best = standing
            .iter()
            .enumerate()
            .filter(|(group, standing)| !standing.key.starts_with("cat:") && !placed[*group].is_empty())
            .map(|(group, _)| (group, placed[group].iter().map(|member| likeness(*at, *member)).sum::<f32>() / placed[group].len() as f32))
            .max_by(|a, b| a.1.total_cmp(&b.1));
        match best {
            Some((group, value)) if value >= knobs.join || value >= knobs.link - knobs.carried && (carries(&seen[*at], &placed[group], &seen) || seen[*at].topic.1 >= knobs.pull && standing[group].key.strip_prefix("topic:") == Some(seen[*at].topic.0)) => {
                additions[group].push(*at);
                false
            }
            _ => true,
        }
    });

    // 2. Les onglets libres se regroupent par ressemblance.
    let mut created: Vec<(String, String, Vec<usize>)> = Vec::new();
    let mut loose: Vec<usize> = Vec::new();
    let found: Vec<Vec<usize>> = clusters(&free, knobs.link, &likeness).into_iter().flat_map(|cluster| by_place(cluster, &seen, &likeness)).collect();
    for cluster in found {
        if cluster.len() < 2 {
            loose.extend(cluster);
            continue;
        }
        match name(knobs, &cluster, &seen, anchors, french) {
            Some((key, name)) if !key.starts_with("cat:") => match created.iter_mut().find(|group| group.0 == key) {
                Some(group) => group.2.extend(cluster),
                None => created.push((key, name, cluster)),
            },
            // Sans nom sûr, ou une simple catégorie : chacun suit la sienne.
            _ => loose.extend(cluster),
        }
    }

    // Un onglet resté libre rejoint le groupe dont il porte le mot ou le lieu.
    loose.retain(|at| {
        let best = created
            .iter()
            .enumerate()
            .filter(|(_, group)| carries(&seen[*at], &group.2, &seen) || kin(&group.0, category(&seen[*at])) || seen[*at].topic.1 >= knobs.pull && group.0.strip_prefix("topic:") == Some(seen[*at].topic.0))
            .map(|(group, (_, _, members))| (group, members.iter().map(|member| likeness(*at, *member)).sum::<f32>() / members.len() as f32))
            .max_by(|a, b| a.1.total_cmp(&b.1));
        match best {
            Some((group, value)) if value >= knobs.link - knobs.carried => {
                created[group].2.push(*at);
                false
            }
            _ => true,
        }
    });

    // 3. Le reste va par catégorie, à deux au moins.
    loose.sort_unstable();
    let mut alone = Vec::new();
    for at in loose {
        let Some(category) = category(&seen[at]) else {
            alone.push(at);
            continue;
        };
        let key = format!("cat:{category}");
        match created.iter_mut().find(|group| group.0 == key) {
            Some(group) => group.2.push(at),
            None => created.push((key, category_name(category, french).to_string(), vec![at])),
        }
    }

    let mut groups = Vec::new();
    for (key, name, members) in created {
        // Un groupe en place du même nom l'accueille.
        if let Some(group) = standing.iter().position(|standing| standing.key == key) {
            additions[group].extend(members);
        } else if members.len() >= 2 {
            groups.push((None, key, name, members));
        }
    }
    for (group, members) in additions.into_iter().enumerate() {
        if !members.is_empty() {
            groups.push((Some(standing[group].folder.clone()), standing[group].key.clone(), standing[group].name.clone(), members));
        }
    }
    Some(
        groups
            .into_iter()
            .map(|(folder, key, name, mut members)| {
                members.sort_unstable();
                Group { folder, key, name, members: members.into_iter().map(|at| pages[at].id).collect() }
            })
            .collect(),
    )
}

/// Un groupe où deux lieux se partagent les titres (Rome et Tel-Aviv) en fait
/// deux : chaque onglet suit son lieu, ou à défaut ceux qui lui ressemblent.
fn by_place(cluster: Vec<usize>, seen: &[Seen], likeness: &dyn Fn(usize, usize) -> f32) -> Vec<Vec<usize>> {
    let mut counts: Vec<(usize, usize)> = Vec::new();
    for at in &cluster {
        for place in &seen[*at].places {
            match counts.iter_mut().find(|known| known.0 == *place) {
                Some(known) => known.1 += 1,
                None => counts.push((*place, 1)),
            }
        }
    }
    counts.sort_by(|a, b| b.1.cmp(&a.1));
    if counts.len() < 2 || counts[1].1 < 2 {
        return vec![cluster];
    }
    let (first, second) = (counts[0].0, counts[1].0);
    let sure = |place: usize, other: usize| -> Vec<usize> { cluster.iter().copied().filter(|at| seen[*at].places.contains(&place) && !seen[*at].places.contains(&other)).collect() };
    let mut sides = [sure(first, second), sure(second, first)];
    if sides[0].is_empty() || sides[1].is_empty() {
        return vec![cluster];
    }
    let cores = sides.clone();
    for at in cluster {
        if cores.iter().any(|core| core.contains(&at)) {
            continue;
        }
        let near = |core: &Vec<usize>| core.iter().map(|member| likeness(at, *member)).sum::<f32>() / core.len() as f32;
        sides[if near(&cores[0]) >= near(&cores[1]) { 0 } else { 1 }].push(at);
    }
    sides.into()
}

/// Un onglet d'un site de voyage va volontiers avec le voyage en cours.
fn kin(key: &str, category: Option<&str>) -> bool {
    key.starts_with("topic:travel-") && category == Some("travel")
}

/// Cet onglet nomme-t-il le lieu ou le mot que la plupart des membres partagent ?
fn carries(tab: &Seen, members: &[usize], seen: &[Seen]) -> bool {
    let most = (members.len() as f32 * 0.6).ceil() as usize;
    tab.places.iter().any(|place| members.iter().filter(|member| seen[**member].places.contains(place)).count() >= most)
        || tab.keys.iter().any(|word| members.iter().filter(|member| seen[**member].keys.iter().any(|other| other.key == word.key)).count() >= most)
}

/// Regroupement ascendant à lien moyen : on réunit les deux groupes les plus
/// proches tant que leur ressemblance moyenne atteint le seuil.
fn clusters(items: &[usize], threshold: f32, likeness: &dyn Fn(usize, usize) -> f32) -> Vec<Vec<usize>> {
    let count = items.len();
    let mut pair = vec![0.0f32; count * count];
    for a in 0..count {
        for b in a + 1..count {
            let value = likeness(items[a], items[b]);
            pair[a * count + b] = value;
            pair[b * count + a] = value;
        }
    }
    let mut groups: Vec<Vec<usize>> = (0..count).map(|at| vec![at]).collect();
    loop {
        let mut best = (threshold, 0, 0);
        for a in 0..groups.len() {
            for b in a + 1..groups.len() {
                let total: f32 = groups[a].iter().map(|x| groups[b].iter().map(|y| pair[x * count + y]).sum::<f32>()).sum();
                let mean = total / (groups[a].len() * groups[b].len()) as f32;
                if mean >= best.0 {
                    best = (mean, a, b);
                }
            }
        }
        if best.1 == best.2 {
            break;
        }
        let moved = groups.remove(best.2);
        groups[best.1].extend(moved);
    }
    groups.into_iter().map(|group| group.into_iter().map(|at| items[at]).collect()).collect()
}

/// Le nom d'un groupe et sa clé, ou rien s'il n'en mérite pas.
fn name(knobs: &Knobs, cluster: &[usize], seen: &[Seen], anchors: &[Vec<f32>], french: bool) -> Option<(String, String)> {
    let size = cluster.len();
    let most = |share: f32| ((size as f32 * share).ceil() as usize).max(2);
    let mut center = vec![0.0; seen[cluster[0]].vector.len()];
    for at in cluster {
        add(&mut center, &seen[*at].vector, 1.0);
    }
    normalize(&mut center);
    let categories: Vec<Option<&str>> = cluster.iter().map(|at| category(&seen[*at])).collect();
    let votes = |wanted: &str| categories.iter().filter(|category| **category == Some(wanted)).count();

    // Le lieu que la plupart des titres nomment.
    let place = (0..catalog::PLACES.len())
        .map(|place| (cluster.iter().filter(|at| seen[**at].places.contains(&place)).count(), place))
        .filter(|(count, _)| *count >= most(0.5))
        .max_by_key(|(count, place)| (*count, usize::MAX - place))
        .map(|(_, place)| place);
    // Le sujet connu le plus proche (les premiers du catalogue sont les catégories elles-mêmes).
    let (topic, closeness) = catalog::TOPICS
        .iter()
        .zip(anchors)
        .filter(|(topic, _)| !topic.french.is_empty())
        .map(|(topic, anchor)| (topic, dot(&center, anchor)))
        .max_by(|a, b| a.1.total_cmp(&b.1))?;
    // Le mot que les titres partagent (en lettres latines : il s'affiche tel quel).
    let mut shared: Vec<(usize, Word)> = Vec::new();
    let mut proper: Vec<(usize, usize)> = Vec::new();
    for at in cluster {
        for word in &seen[*at].keys {
            let known = shared.iter().position(|(_, known)| known.key == word.key).unwrap_or_else(|| {
                shared.push((0, word.clone()));
                proper.push((0, 0));
                shared.len() - 1
            });
            shared[known].0 += 1;
            proper[known].0 += word.proper as usize;
            proper[known].1 += word.rank;
        }
    }
    for ((count, word), (proper, rank)) in shared.iter_mut().zip(proper) {
        word.proper = proper * 2 >= *count;
        word.rank = rank * 100 / *count;
    }
    // (pas un nom de lieu : « Lyon » ne réunit pas une boulangerie et la météo)
    let is_place = |key: &str| catalog::PLACES.iter().any(|(names, ..)| names.contains(&key));
    shared.retain(|(count, word)| *count >= most(knobs.share) && word.key.chars().all(|sign| sign.is_ascii_alphanumeric()) && !is_place(&word.key));
    shared.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.rank.cmp(&b.1.rank)));
    let word = shared.first().map(|(_, word)| word);
    let listed = |topic: &Topic| {
        let known: Vec<String> = fold(topic.words).split_whitespace().map(stem).collect();
        shared.iter().any(|(_, word)| known.contains(&word.key))
    };
    // Deux onglets seulement : un air de famille ne suffit pas, il faut un mot en commun.
    let sure = if size == 2 { 1.0 } else { 0.0 };

    let travel = votes("travel") >= 1 || matches!(topic.category, "travel") && closeness >= knobs.topic - 0.1;
    if let Some(place) = place {
        let (_, to, plain) = catalog::PLACES[place];
        let housing = votes("home") >= 1 || topic.key == "apartment";
        if housing && votes("home") >= votes("travel") {
            let name = if french { format!("Appartement {to}") } else { format!("{plain} apartments") };
            return Some((format!("topic:home-{}", fold(plain)), name));
        }
        if travel {
            let name = if french { format!("Voyage {to}") } else { format!("{plain} trip") };
            return Some((format!("topic:travel-{}", fold(plain)), name));
        }
    }
    let topic_name = || (format!("topic:{}", topic.key), if french { topic.french } else { topic.english }.to_string());
    // Des outils de travail (dépôt, tickets, tableau de bord) : leurs titres parlent de tout, pas d'un sujet du quotidien.
    let tools = categories.iter().filter(|category| matches!(category, Some("code" | "work"))).count() * 2 >= size;
    let foreign = tools && !matches!(topic.category, "code" | "work" | "ai" | "study" | "games");
    if !foreign && (closeness >= knobs.topic + sure || listed(topic) && closeness >= knobs.topic - 0.12) {
        return Some(topic_name());
    }
    // Des pages d'une même sorte de site : leur catégorie suffit. Entre journaux, vidéos
    // ou réseaux, un mot partagé ne fait pas un sujet ; ailleurs (« Rust », « PS5 Pro ») si.
    let site = seen[cluster[0]].site.filter(|site| !site.is_empty() && cluster.iter().all(|at| seen[*at].site == Some(site)));
    let media = site.filter(|site| matches!(*site, "news" | "videos" | "social" | "music"));
    if let Some(site) = media {
        return Some((format!("cat:{site}"), category_name(site, french).to_string()));
    }
    if let Some(shown) = word.filter(|word| word.proper).and_then(|word| phrase(word, cluster, seen, most(knobs.share))) {
        return Some((format!("topic:{}", fold(&shown)), shown));
    }
    if let Some(site) = site {
        return Some((format!("cat:{site}"), category_name(site, french).to_string()));
    }
    for (key, ..) in catalog::CATEGORIES {
        if size > 2 && votes(key) >= most(0.6) {
            return Some((format!("cat:{key}"), category_name(key, french).to_string()));
        }
    }
    // À défaut, un mot ordinaire, s'il revient presque partout.
    shared.first().filter(|(count, _)| *count >= most(0.75).max(3)).map(|(_, word)| (format!("topic:{}", word.key), word.shown.clone()))
}

/// Un titre en mots comparables : minuscules, sans accents ni ponctuation, entouré d'espaces.
fn plain(title: &str) -> String {
    let spaced: String = fold(title).chars().map(|sign| if sign.is_alphanumeric() || sign == '-' { sign } else { ' ' }).collect();
    format!(" {} ", spaced.split_whitespace().filter(|word| *word != "-").collect::<Vec<_>>().join(" "))
}

/// Le nom que donne un mot partagé : la plus longue suite de mots autour de lui
/// que les titres ont en commun (« PS5 Pro », « Sony WH-1000XM5 »), trois mots
/// au plus. Rien si le mot est seul et trop court pour dire quelque chose (« Pro »).
fn phrase(word: &Word, cluster: &[usize], seen: &[Seen], need: usize) -> Option<String> {
    let mut best: Option<(usize, usize, String)> = None;
    for at in cluster {
        // Les mots du titre ; une ponctuation finale ferme la suite.
        let tokens: Vec<(&str, bool)> = seen[*at]
            .title
            .split_whitespace()
            .map(|raw| {
                let token = raw.trim_matches(|sign: char| !sign.is_alphanumeric());
                (token, raw.ends_with(token) && !token.is_empty())
            })
            .collect();
        let usable = |token: &str| {
            let folded = fold(token);
            !token.is_empty() && token.chars().all(|sign| sign.is_alphanumeric() || sign == '-') && folded.is_ascii() && !catalog::STOPWORDS.contains(&folded.as_str())
        };
        for (center, _) in tokens.iter().enumerate().filter(|(_, (token, _))| stem(&fold(token)) == word.key) {
            for start in center.saturating_sub(2)..=center {
                for end in center..(start + 3).min(tokens.len()) {
                    let window = &tokens[start..=end];
                    if !window.iter().all(|(token, _)| usable(token)) || window[..window.len() - 1].iter().any(|(_, open)| !open) {
                        continue;
                    }
                    let shown = window.iter().map(|(token, _)| *token).collect::<Vec<_>>().join(" ");
                    let wanted = plain(&shown);
                    let count = cluster.iter().filter(|member| seen[**member].plain.contains(&wanted)).count();
                    if count >= need && best.as_ref().is_none_or(|known| (window.len(), count) > (known.0, known.1)) {
                        best = Some((window.len(), count, shown));
                    }
                }
            }
        }
    }
    let (length, _, shown) = best?;
    let short = shown.chars().count() <= 3 && !shown.chars().any(|sign| sign.is_ascii_digit()) && shown.chars().any(char::is_lowercase);
    if length == 1 {
        return (!short).then(|| word.shown.clone());
    }
    // (un mot crié en capitales s'écrit normalement)
    Some(shown.split(' ').map(|token| if token.chars().count() > 4 && token.chars().all(|sign| !sign.is_lowercase()) && token.chars().all(char::is_alphabetic) { let mut signs = token.chars(); signs.next().map(|head| head.to_string() + &signs.as_str().to_lowercase()).unwrap_or_default() } else { token.to_string() }).collect::<Vec<_>>().join(" "))
}

/// La catégorie d'un onglet : celle de son site s'il est connu, sinon celle de son texte.
fn category(seen: &Seen) -> Option<&'static str> {
    match seen.site {
        Some("") => None,
        Some(site) => Some(site),
        None => seen.sense,
    }
}

fn category_name(key: &str, french: bool) -> &'static str {
    catalog::CATEGORIES.iter().find(|category| category.0 == key).map_or("", |category| if french { category.1 } else { category.2 })
}

/// La catégorie la plus proche du texte, si elle est nette.
fn sense(knobs: &Knobs, vector: &[f32], anchors: &[Vec<f32>]) -> Option<&'static str> {
    let mut best: Vec<(&'static str, f32)> = Vec::new();
    for (topic, anchor) in catalog::TOPICS.iter().zip(anchors) {
        let value = dot(vector, anchor);
        match best.iter_mut().find(|known| known.0 == topic.category) {
            Some(known) => known.1 = known.1.max(value),
            None => best.push((topic.category, value)),
        }
    }
    best.sort_by(|a, b| b.1.total_cmp(&a.1));
    (best[0].1 >= knobs.category && best[0].1 - best[1].1 >= knobs.margin).then_some(best[0].0)
}

/// L'hôte d'une adresse du Web, sans « www. » ; rien pour une page interne.
fn host(url: &str) -> Option<String> {
    let rest = url.strip_prefix("https://").or_else(|| url.strip_prefix("http://"))?;
    let host = rest.split(['/', '?', '#']).next()?.rsplit('@').next()?.split(':').next()?.to_lowercase();
    let host = host.strip_prefix("www.").unwrap_or(&host);
    (!host.is_empty()).then(|| host.to_string())
}

/// Le chemin d'une adresse, en mots.
fn slug(url: &str) -> String {
    let path = url.split_once("://").map_or("", |(_, rest)| rest.split_once('/').map_or("", |(_, path)| path));
    path.split(['?', '#']).next().unwrap_or("").replace(['/', '-', '_', '+', '.'], " ")
}

/// La catégorie d'un site connu (vide pour un généraliste).
fn site(host: &str) -> Option<&'static str> {
    let find = |key: &str| catalog::SITES.iter().find(|site| site.0 == key).map(|site| site.1);
    // L'hôte entier, puis ses domaines de plus en plus courts.
    let mut rest = host;
    loop {
        if rest.contains('.') || rest == "localhost" {
            if let Some(category) = find(rest) {
                return Some(category);
            }
        }
        match rest.split_once('.') {
            Some((_, shorter)) => rest = shorter,
            None => break,
        }
    }
    // Puis le nom du site, quel que soit le pays.
    let mut labels: Vec<&str> = host.split('.').collect();
    let ending = labels.pop()?;
    if labels.len() >= 2 && matches!(*labels.last()?, "co" | "com" | "org" | "net" | "ac" | "gov" | "gouv" | "edu") {
        let second = labels.pop()?;
        if matches!(second, "ac" | "edu") {
            return Some("study");
        }
    }
    if ending == "edu" {
        return Some("study");
    }
    find(labels.last()?)
}

/// Le titre sans compteur de notifications ni nom du site.
fn clean_title(title: &str, host: &str) -> String {
    let mut title = title.trim();
    if let Some(rest) = title.strip_prefix('(').and_then(|rest| rest.split_once(") ")).filter(|(count, _)| count.chars().all(|sign| sign.is_ascii_digit() || sign == '+')) {
        title = rest.1.trim();
    }
    let labels: Vec<String> = host.split('.').map(|label| label.replace('-', "")).filter(|label| label.len() >= 3).collect();
    let is_site = |part: &str| {
        let plain: String = fold(part).chars().filter(|sign| sign.is_alphanumeric()).collect();
        // (« Recherche Google » est le nom du site, « teamLab Planets Tokyo » est un titre)
        plain.len() >= 3 && labels.iter().any(|label| label.contains(&plain) || plain.contains(label.as_str()) && part.split_whitespace().count() <= 2)
    };
    let mut parts: Vec<&str> = Vec::new();
    let mut rest = title;
    while let Some((at, separator)) = [" - ", " | ", " – ", " — ", " · "].iter().filter_map(|separator| rest.find(separator).map(|at| (at, separator))).min() {
        parts.push(&rest[..at]);
        rest = &rest[at + separator.len()..];
    }
    parts.push(rest);
    let kept: Vec<&str> = parts.iter().copied().filter(|part| !is_site(part)).collect();
    if kept.is_empty() { title.to_string() } else { kept.join(" - ") }
}

/// Minuscules sans accents ni points-voyelles.
fn fold(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for sign in text.chars().flat_map(char::to_lowercase) {
        match sign {
            'à' | 'â' | 'ä' | 'á' | 'ã' | 'å' => out.push('a'),
            'ç' => out.push('c'),
            'é' | 'è' | 'ê' | 'ë' => out.push('e'),
            'î' | 'ï' | 'í' | 'ì' => out.push('i'),
            'ô' | 'ö' | 'ó' | 'ò' | 'õ' => out.push('o'),
            'ù' | 'û' | 'ü' | 'ú' => out.push('u'),
            'ñ' => out.push('n'),
            'œ' => out.push_str("oe"),
            'æ' => out.push_str("ae"),
            'ß' => out.push_str("ss"),
            '\u{300}'..='\u{36f}' | '\u{591}'..='\u{5c7}' => {}
            '’' | '\'' => out.push(' '),
            other => out.push(other),
        }
    }
    out
}

/// La forme sous laquelle un mot se compare : sans pluriel latin, sans préfixe hébreu.
fn stem(word: &str) -> String {
    let count = word.chars().count();
    if word.is_ascii() {
        return if count > 4 && word.ends_with('s') && !word.ends_with("ss") { word[..word.len() - 1].to_string() } else { word.to_string() };
    }
    let first = word.chars().next().unwrap_or(' ');
    if count >= 4 && matches!(first, 'ה' | 'ב' | 'ל' | 'מ' | 'ו' | 'ש' | 'כ') {
        return word.chars().skip(1).collect();
    }
    word.to_string()
}

/// Les mots d'un titre qui peuvent dire son sujet.
fn words(title: &str) -> Vec<Word> {
    let mut out: Vec<Word> = Vec::new();
    let mut first = true;
    for raw in title.split_inclusive(|sign: char| !(sign.is_alphanumeric() || sign == '\'' || sign == '’')) {
        let end = raw.chars().next_back().filter(|sign| !sign.is_alphanumeric());
        let raw = raw.trim_end_matches(|sign: char| !sign.is_alphanumeric());
        let leading = first;
        // Après une ponctuation, une nouvelle phrase commence.
        first = raw.is_empty() && first || matches!(end, Some('-' | '|' | ':' | '–' | '—' | '·' | '?' | '!' | '.' | '('));
        if raw.is_empty() {
            continue;
        }
        let folded = fold(raw).replace(' ', "");
        let count = folded.chars().count();
        let latin = folded.is_ascii();
        if count < if latin { 3 } else { 2 } || folded.chars().all(|sign| sign.is_ascii_digit()) || catalog::STOPWORDS.contains(&folded.as_str()) {
            continue;
        }
        let key = stem(&folded);
        if catalog::STOPWORDS.contains(&key.as_str()) {
            continue;
        }
        let capitals = raw.chars().filter(|sign| sign.is_uppercase()).count();
        let proper = latin && (raw.chars().any(|sign| sign.is_ascii_digit()) || capitals >= 2 || capitals == 1 && !leading);
        if let Some(known) = out.iter_mut().find(|word| word.key == key) {
            known.proper |= proper;
            continue;
        }
        // Affiché avec une majuscule ; un mot tout en capitales de plus de quatre lettres est un cri, pas un sigle.
        let shout = capitals == raw.chars().count() && count > 4;
        let mut shown = if shout { raw.to_lowercase() } else { raw.to_string() };
        if latin && key.len() < folded.len() && shown.ends_with(['s', 'S']) {
            shown.pop();
        }
        let mut signs = shown.chars();
        let shown = signs.next().map(|head| head.to_uppercase().chain(signs).collect()).unwrap_or_default();
        out.push(Word { key, shown, proper, rank: out.len() });
    }
    out
}

/// Les lieux nommés dans un texte déjà mis en minuscules sans accents, entouré d'espaces.
fn places(folded: &str) -> Vec<usize> {
    let spaced: String = folded.chars().map(|sign| if sign.is_alphanumeric() { sign } else { ' ' }).collect();
    let mut out = Vec::new();
    for (at, (names, ..)) in catalog::PLACES.iter().enumerate() {
        let named = names.iter().any(|name| {
            let name = name.replace('-', " ");
            if name.is_ascii() {
                spaced.contains(&format!(" {name} "))
            } else {
                // En hébreu, une préposition se colle devant le nom.
                spaced.match_indices(name.as_str()).any(|(start, _)| {
                    let before: Vec<char> = spaced[..start].chars().rev().take(2).collect();
                    let after = spaced[start + name.len()..].chars().next();
                    after == Some(' ') && (before.first() == Some(&' ') || before.get(1) == Some(&' '))
                })
            }
        });
        if named {
            out.push(at);
        }
    }
    out
}

fn dot(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

fn add(into: &mut [f32], vector: &[f32], weight: f32) {
    for (sum, value) in into.iter_mut().zip(vector) {
        *sum += value * weight;
    }
}

fn normalize(vector: &mut [f32]) {
    let length = dot(vector, vector).sqrt();
    if length > 0.0 {
        for value in vector.iter_mut() {
            *value /= length;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Des vecteurs d'essai sans modèle : chaque mot allume une case, deux
    /// textes se ressemblent par les mots qu'ils partagent.
    fn fake(texts: &[String]) -> Option<Vec<Vec<f32>>> {
        Some(
            texts
                .iter()
                .map(|text| {
                    let mut vector = vec![0.0; 256];
                    for word in fold(text).split(|sign: char| !sign.is_alphanumeric()).filter(|word| word.chars().count() > 2) {
                        let slot = word.bytes().fold(7usize, |sum, byte| (sum * 31 + byte as usize) % 256);
                        vector[slot] += 1.0;
                    }
                    normalize(&mut vector);
                    vector
                })
                .collect(),
        )
    }

    fn page(id: u64, title: &str, url: &str) -> Page {
        Page { id, title: title.into(), url: url.into(), ..Page::default() }
    }

    fn rome() -> Vec<Page> {
        vec![
            page(1, "Hôtels à Rome - Réservez en ligne | Booking.com", "https://www.booking.com/city/it/rome.fr.html"),
            page(2, "Que faire à Rome : 15 incontournables - Routard.com", "https://www.routard.com/guide/code_dest/rome.htm"),
            page(3, "Inbox (12) - Gmail", "https://mail.google.com/mail/u/0/"),
            page(4, "Nouvel onglet", "vela://newtab"),
            page(5, "ROME VLOG : 3 jours à Rome - YouTube", "https://www.youtube.com/watch?v=abc"),
            page(6, "Perceuse visseuse sans fil 18V - Leroy Merlin", "https://www.leroymerlin.fr/produits/perceuse"),
        ]
    }

    #[test]
    fn a_trip_gets_its_name_and_the_rest_stays_alone() {
        let groups = plan(&rome(), &[], true, &fake).unwrap();
        assert_eq!(groups, vec![Group { folder: None, key: "topic:travel-rome".into(), name: "Voyage à Rome".into(), members: vec![1, 2, 5] }]);
        let groups = plan(&rome(), &[], false, &fake).unwrap();
        assert_eq!(groups[0].name, "Rome trip");
    }

    #[test]
    fn unrelated_pages_of_one_kind_share_a_category_and_never_one_alone() {
        let pages = vec![
            page(1, "Le puzzle impossible - YouTube", "https://www.youtube.com/watch?v=1"),
            page(2, "Top 10 Premier League Goals - YouTube", "https://www.youtube.com/watch?v=2"),
            page(3, "Cafetière Nespresso Vertuo | Amazon.fr", "https://www.amazon.fr/dp/B0"),
            page(4, "Le Monde.fr - Actualités et Infos", "https://www.lemonde.fr/"),
        ];
        let groups = plan(&pages, &[], true, &fake).unwrap();
        assert_eq!(groups, vec![Group { folder: None, key: "cat:videos".into(), name: "Vidéos".into(), members: vec![1, 2] }]);
    }

    #[test]
    fn a_new_tab_joins_the_group_in_place_and_nothing_else_moves() {
        let mut pages = rome();
        pages.push(page(7, "Where to Eat in Rome: 21 Essential Restaurants - Eater", "https://www.eater.com/maps/best-restaurants-rome"));
        pages.push(page(8, "Les meilleurs sketchs de 2026 - YouTube", "https://www.youtube.com/watch?v=3"));
        pages.push(page(9, "Comment a été construite la tour Eiffel - YouTube", "https://www.youtube.com/watch?v=4"));
        let standing = vec![
            Standing { folder: "f1".into(), key: "topic:travel-rome".into(), name: "Voyage à Rome".into(), members: vec![1, 2, 5] },
            Standing { folder: "f2".into(), key: "cat:videos".into(), name: "Vidéos".into(), members: vec![9] },
        ];
        let groups = plan(&pages, &standing, true, &fake).unwrap();
        assert_eq!(
            groups,
            vec![
                Group { folder: Some("f1".into()), key: "topic:travel-rome".into(), name: "Voyage à Rome".into(), members: vec![7] },
                Group { folder: Some("f2".into()), key: "cat:videos".into(), name: "Vidéos".into(), members: vec![8] },
            ]
        );
    }

    #[test]
    fn two_places_in_one_cluster_make_two_groups() {
        let seen: Vec<Seen> = [vec![0], vec![0], vec![1], vec![1], vec![]]
            .into_iter()
            .map(|places| Seen { vector: Vec::new(), site: None, sense: None, topic: ("", 0.0), keys: Vec::new(), plain: String::new(), title: String::new(), places, blank: false })
            .collect();
        let near = |a: usize, b: usize| if a.max(b) == 4 && a.min(b) >= 2 { 0.9 } else { 0.1 };
        assert_eq!(by_place(vec![0, 1, 2, 3, 4], &seen, &near), vec![vec![0, 1], vec![2, 3, 4]]);
    }

    #[test]
    fn a_title_loses_its_counter_and_the_name_of_its_site() {
        assert_eq!(clean_title("(4) abstract class vs interface java - Recherche Google", "google.com"), "abstract class vs interface java");
        assert_eq!(clean_title("Comparatif poussettes 2026 - UFC-Que Choisir", "quechoisir.org"), "Comparatif poussettes 2026");
        assert_eq!(clean_title("teamLab Planets TOKYO - Billets", "teamlab.art"), "teamLab Planets TOKYO - Billets");
        assert_eq!(clean_title("WhatsApp", "web.whatsapp.com"), "WhatsApp");
    }

    #[test]
    fn a_site_is_known_by_its_host_its_domain_or_its_name() {
        assert_eq!(site("docs.google.com"), Some("work"));
        assert_eq!(site("google.com"), Some(""));
        assert_eq!(site("amazon.co.uk"), Some("shopping"));
        assert_eq!(site("login.bankhapoalim.co.il"), Some("finance"));
        assert_eq!(site("moodle.ariel.ac.il"), Some("study"));
        assert_eq!(site("max.co.il"), Some("finance"));
        assert_eq!(site("exemple-inconnu.fr"), None);
        assert_eq!(host("https://www.Example.com:8080/a?b"), Some("example.com".into()));
        assert_eq!(host("vela://newtab"), None);
    }

    #[test]
    fn words_keep_what_names_a_subject() {
        let found = words("Poussettes Cybex Libelle : le guide DDR5 - ROME vlog");
        let keys: Vec<&str> = found.iter().map(|word| word.key.as_str()).collect();
        assert_eq!(keys, ["poussette", "cybex", "libelle", "ddr5", "rome", "vlog"]);
        assert_eq!(found[0].shown, "Poussette");
        assert!(!found[0].proper && found[1].proper && found[3].proper);
        assert_eq!(found[4].shown, "ROME");
        assert_eq!(places(" que faire a rome en 3 jours "), places(" מה לעשות ברומא "));
        assert!(places(" romeo et juliette ").is_empty());
    }

    #[test]
    fn every_site_and_topic_names_a_known_category() {
        let known = |key: &str| catalog::CATEGORIES.iter().any(|category| category.0 == key);
        assert!(catalog::SITES.iter().all(|site| site.1.is_empty() || known(site.1)));
        assert!(catalog::TOPICS.iter().all(|topic| known(topic.category) && topic.french.is_empty() == topic.english.is_empty()));
    }
}
