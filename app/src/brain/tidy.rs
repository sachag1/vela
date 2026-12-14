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

use std::collections::HashMap;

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
    /// Le poids des mots de l'adresse et du nom du site dans le vecteur d'un onglet.
    pub trail: f32,
    /// La ressemblance d'un mot à un onglet qui ne l'écrit pas mais qui en parle.
    pub about: f32,
    /// La ressemblance d'un mot au centre de son groupe pour lui donner son nom.
    pub central: f32,
    /// La ressemblance moyenne des onglets restés libres qu'un même mot réunit.
    pub sprout: f32,
}

impl Default for Knobs {
    fn default() -> Self {
        Knobs { link: 0.28, shared: 0.10, opener: 0.08, topic: 0.42, category: 0.30, margin: 0.04, share: 0.6, join: 0.36, carried: 0.10, pull: 0.30, trail: 0.6, about: 0.20, central: 0.36, sprout: 0.18 }
    }
}

/// Ce qu'on lit de chaque onglet : titre, description, extrait, mots de l'adresse.
const PARTS: usize = 4;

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
    /// Les mots que seuls son adresse et le nom de son site portent.
    hints: Vec<String>,
    /// Les noms de son site et de sa communauté (« r/crochet »).
    homes: Vec<String>,
    /// Son titre nettoyé, en mots comparables (voir `plain`).
    plain: String,
    title: String,
    places: Vec<usize>,
    /// Une page interne ou vide, qu'on ne range jamais.
    blank: bool,
    /// L'accueil d'un service (« Netflix », une boîte de réception) : son titre
    /// ne dit aucun sujet, il ne suit que la catégorie de son site.
    hub: bool,
}

impl Seen {
    /// Ce mot est-il dans son titre, son adresse ou le nom de son site ?
    fn says(&self, key: &str) -> bool {
        self.keys.iter().any(|word| word.key == key) || self.hints.iter().any(|hint| hint == key)
    }
}

/// Les mots que deux onglets au moins partagent, et leur sens.
type Lexicon = HashMap<String, Vec<f32>>;

#[derive(Clone)]
struct Word {
    key: String,
    shown: String,
    /// Tel que le titre l'écrit, pluriel compris (« Adidas » n'est pas un pluriel).
    written: String,
    /// Écrit comme un nom propre (majuscule ailleurs qu'en tête, chiffres).
    proper: bool,
    /// Une majuscule que ni la place du mot ni le style du titre n'expliquent.
    named: bool,
    /// Écrit en minuscules : un mot courant.
    common: bool,
    /// Son rang dans le titre (le sujet vient d'habitude en premier).
    rank: usize,
}

pub fn plan_with(knobs: &Knobs, pages: &[Page], standing: &[Standing], french: bool, embed: &dyn Fn(&[String]) -> Option<Vec<Vec<f32>>>) -> Option<Vec<Group>> {
    if pages.is_empty() {
        return Some(Vec::new());
    }
    // Tous les textes en un seul appel : titres, descriptions, extraits, puis sujets connus.
    let mut texts = Vec::with_capacity(pages.len() * PARTS + catalog::TOPICS.len());
    for page in pages {
        let host = host(&page.url).unwrap_or_default();
        let (title, cut) = split_title(&page.title, &host);
        texts.push(title);
        texts.push(page.about.clone());
        texts.push(page.excerpt.clone());
        texts.push(trail(&page.url, &host, &cut));
    }
    texts.extend(catalog::TOPICS.iter().map(|topic| topic.words.to_string()));
    let vectors = embed(&texts)?;
    if vectors.len() != texts.len() {
        return None;
    }
    let anchors = &vectors[pages.len() * PARTS..];
    let seen: Vec<Seen> = pages
        .iter()
        .enumerate()
        .map(|(at, page)| {
            let host = host(&page.url);
            let mut vector = vec![0.0; vectors[at * PARTS].len()];
            for (part, weight) in [(0, 1.0), (1, 0.6), (2, 0.4), (3, knobs.trail)] {
                add(&mut vector, &vectors[at * PARTS + part], weight);
            }
            normalize(&mut vector);
            let title = &texts[at * PARTS];
            let folded = format!(" {} {} ", fold(title), fold(&slug(&page.url)));
            Seen {
                sense: sense(knobs, &vector, anchors),
                site: host.as_deref().and_then(|host| section(&page.url, site(host))),
                topic: catalog::TOPICS.iter().zip(anchors).filter(|(topic, _)| !topic.french.is_empty()).map(|(topic, anchor)| (topic.key, dot(&vector, anchor))).max_by(|a, b| a.1.total_cmp(&b.1)).unwrap_or(("", 0.0)),
                hub: is_hub(title, host.as_deref().unwrap_or("")),
                homes: homes(&page.url, host.as_deref().unwrap_or("")),
                hints: words(&texts[at * PARTS + 3]).into_iter().map(|word| word.key).collect(),
                keys: words(title),
                plain: plain(title),
                title: title.clone(),
                places: places(&folded),
                blank: host.is_none() || vector.iter().all(|value| *value == 0.0),
                vector,
            }
        })
        .collect();

    // Les mots que deux onglets au moins partagent, et ce qu'ils veulent dire.
    let mut spread: HashMap<&str, (usize, &str)> = HashMap::new();
    for tab in &seen {
        for word in &tab.keys {
            spread.entry(&word.key).or_insert((0, &word.written)).0 += 1;
        }
    }
    for tab in &seen {
        for hint in tab.hints.iter().filter(|hint| tab.keys.iter().all(|word| word.key != **hint)) {
            if let Some(known) = spread.get_mut(hint.as_str()) {
                known.0 += 1;
            }
        }
    }
    let mut common: Vec<(String, String)> = spread.iter().filter(|(_, (count, _))| *count >= 2).map(|(key, (_, shown))| (key.to_string(), shown.to_string())).collect();
    common.sort_unstable();
    let (common, shown): (Vec<String>, Vec<String>) = common.into_iter().unzip();
    let lexicon: Lexicon = common.into_iter().zip(embed(&shown)?).collect();
    // Un mot partagé pèse selon sa rareté parmi ces onglets.
    let rarity = |key: &str| spread.get(key).map_or(1.0, |(count, _)| (1.4 - 1.6 * *count as f32 / pages.len().max(8) as f32).clamp(0.2, 1.0));

    let index = |id: u64| pages.iter().position(|page| page.id == id);
    // Ce qui est déjà rangé ne bouge plus.
    let placed: Vec<Vec<usize>> = standing.iter().map(|group| group.members.iter().filter_map(|id| index(*id)).collect()).collect();
    let mut free: Vec<usize> = (0..pages.len()).filter(|at| !seen[*at].blank && !placed.iter().any(|members| members.contains(at))).collect();
    let likeness = |a: usize, b: usize| {
        let mut value = dot(&seen[a].vector, &seen[b].vector);
        if seen[a].hub || seen[b].hub {
            return -1.0;
        }
        let words: f32 = seen[a].keys.iter().filter(|word| seen[b].says(&word.key)).map(|word| rarity(&word.key)).sum::<f32>()
            + seen[b].keys.iter().filter(|word| seen[a].hints.contains(&word.key) && seen[a].keys.iter().all(|own| own.key != word.key)).map(|word| rarity(&word.key)).sum::<f32>();
        let shared = words + seen[a].places.iter().filter(|place| seen[b].places.contains(place)).count() as f32;
        value += knobs.shared * shared.min(2.0);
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
        match name(knobs, &cluster, &seen, anchors, &lexicon, french) {
            Some((key, name)) => match created.iter_mut().find(|group| group.0 == key) {
                Some(group) => group.2.extend(cluster),
                None => created.push((key, name, cluster)),
            },
            // Ni nom sûr ni catégorie claire : chacun suit la sienne.
            None => loose.extend(cluster),
        }
    }

    // Un même mot réunit encore des onglets restés libres, s'ils parlent bien de lui.
    while let Some((key, name, members)) = sprout(knobs, &loose, &seen, &lexicon, &likeness, &|members| name(knobs, members, &seen, anchors, &lexicon, french)) {
        loose.retain(|at| !members.contains(at));
        match created.iter_mut().find(|group| group.0 == key) {
            Some(group) => group.2.extend(members),
            None => created.push((key, name, members)),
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

/// Le meilleur groupe qu'un mot partagé forme parmi des onglets restés libres.
fn sprout(knobs: &Knobs, loose: &[usize], seen: &[Seen], lexicon: &Lexicon, likeness: &dyn Fn(usize, usize) -> f32, name: &dyn Fn(&[usize]) -> Option<(String, String)>) -> Option<(String, String, Vec<usize>)> {
    let mut best: Option<(f32, Vec<usize>)> = None;
    let mut tried: Vec<&str> = Vec::new();
    for word in loose.iter().filter(|at| !seen[**at].hub).flat_map(|at| &seen[*at].keys) {
        let Some(vector) = lexicon.get(&word.key) else { continue };
        if tried.contains(&word.key.as_str()) || is_place(&word.key) {
            continue;
        }
        tried.push(&word.key);
        let mut members: Vec<usize> = loose.iter().copied().filter(|at| !seen[*at].hub && seen[*at].says(&word.key)).collect();
        // Chacun doit parler de ce mot, pas seulement l'écrire au passage.
        members.retain(|at| dot(vector, &seen[*at].vector) >= knobs.about);
        if members.len() < 2 {
            continue;
        }
        let pairs = (members.len() * (members.len() - 1) / 2) as f32;
        let value = members.iter().enumerate().flat_map(|(rank, a)| members[..rank].iter().map(|b| likeness(*a, *b))).sum::<f32>() / pairs;
        let score = value + 0.1 * members.len() as f32;
        if value >= knobs.sprout && best.as_ref().is_none_or(|known| score > known.0) && name(&members).is_some_and(|(key, _)| !key.starts_with("cat:")) {
            best = Some((score, members));
        }
    }
    let (_, members) = best?;
    let (key, shown) = name(&members)?;
    Some((key, shown, members))
}

/// Le sens moyen d'un groupe.
fn center(members: &[usize], seen: &[Seen]) -> Vec<f32> {
    let mut center = vec![0.0; seen[members[0]].vector.len()];
    for at in members {
        add(&mut center, &seen[*at].vector, 1.0);
    }
    normalize(&mut center);
    center
}

/// Un nom de lieu ne résume rien : « Lyon » ne réunit pas une boulangerie et la météo.
fn is_place(key: &str) -> bool {
    catalog::PLACES.iter().any(|(names, ..)| names.contains(&key))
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
        || tab.keys.iter().map(|word| &word.key).chain(&tab.hints).any(|key| members.iter().filter(|member| seen[**member].says(key)).count() >= most)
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
fn name(knobs: &Knobs, cluster: &[usize], seen: &[Seen], anchors: &[Vec<f32>], lexicon: &Lexicon, french: bool) -> Option<(String, String)> {
    let size = cluster.len();
    let most = |share: f32| ((size as f32 * share).ceil() as usize).max(2);
    let center = center(cluster, seen);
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
    shared.retain(|(count, word)| *count >= most(knobs.share) && word.key.chars().all(|sign| sign.is_ascii_alphanumeric()) && !is_place(&word.key));
    shared.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.rank.cmp(&b.1.rank)));
    let listed = |topic: &Topic| {
        let known: Vec<String> = fold(topic.words).split_whitespace().map(stem).collect();
        shared.iter().any(|(_, word)| known.contains(&word.key))
    };
    // Deux onglets seulement : un air de famille ne suffit pas, il faut un mot en commun.
    let sure = if size == 2 { 1.0 } else { 0.0 };

    let travel = votes("travel") >= 1 || matches!(topic.category, "travel") && closeness >= knobs.topic - 0.1;
    if let Some(place) = place {
        let (_, to, plain) = catalog::PLACES[place];
        let housing = votes("home") >= 1 || topic.key == "apartment" && closeness >= knobs.topic - 0.1;
        if housing && votes("home") >= votes("travel") {
            let name = if french { format!("Appartement {to}") } else { format!("{plain} apartments") };
            return Some((format!("topic:home-{}", fold(plain)), name));
        }
        if travel {
            let name = if french { format!("Voyage {to}") } else { format!("{plain} trip") };
            return Some((format!("topic:travel-{}", fold(plain)), name));
        }
    }
    // Un nom sûr (marque, nom propre) ou une expression que les titres partagent.
    let sure_name = summary(knobs, cluster, seen, &center, lexicon);
    let phrase = phrase(knobs, cluster, seen, &center, lexicon);
    let named = |name: &String| (format!("topic:{}", fold(name)), name.clone());
    let topic_name = || (format!("topic:{}", topic.key), if french { topic.french } else { topic.english }.to_string());
    // Des outils de travail (dépôt, tickets, tableau de bord) : leurs titres parlent de tout, pas d'un sujet du quotidien.
    let tools = categories.iter().filter(|category| matches!(category, Some("code" | "work"))).count() * 2 >= size;
    let foreign = tools && !matches!(topic.category, "code" | "work" | "ai" | "study" | "games");
    if let Some((fr, en)) = subject(cluster, seen, most(0.5).max(2)) {
        return Some((format!("topic:{}", fold(en)), if french { fr } else { en }.to_string()));
    }
    if let Some((name, true)) = &sure_name {
        if !listed(topic) {
            // (« Sony a7 IV » dit mieux que « Sony »)
            return Some(named(phrase.as_ref().filter(|phrase| plain(phrase).contains(plain(name).trim())).unwrap_or(name)));
        }
    }
    if !foreign && (closeness >= knobs.topic + sure || listed(topic) && closeness >= knobs.topic - 0.12) {
        return Some(topic_name());
    }
    if let Some(name) = phrase.as_ref().or(sure_name.as_ref().map(|(name, _)| name)) {
        return Some(named(name));
    }
    // Un mot courant n'est pas un nom : la catégorie claire la plus proche, ou rien.
    let site = seen[cluster[0]].site.filter(|site| !site.is_empty() && cluster.iter().all(|at| seen[*at].site == Some(site)));
    let voted = || catalog::CATEGORIES.iter().map(|category| category.0).find(|key| size > 2 && votes(key) >= most(0.6));
    let key = site.or_else(voted)?;
    Some((format!("cat:{key}"), category_name(key, french).to_string()))
}

/// « nytimes » est l'abrégé de « The New York Times ».
fn abbreviates(label: &str, part: &str) -> bool {
    fn fits(label: &str, words: &[String]) -> bool {
        let Some((word, rest)) = words.split_first() else { return label.is_empty() };
        let common = label.bytes().zip(word.bytes()).take_while(|(a, b)| a == b && a.is_ascii()).count();
        (1..=common).any(|cut| fits(&label[cut..], rest))
    }
    let words: Vec<String> = fold(part).split_whitespace().filter(|word| *word != "the").map(str::to_string).collect();
    (2..=5).contains(&words.len()) && fits(label, &words)
}

/// Le sujet courant dont les titres disent le mot (« Moto », « Potager »), écrit
/// dans la langue de Vela : lui seul peut être un nom commun.
fn subject(cluster: &[usize], seen: &[Seen], need: usize) -> Option<(&'static str, &'static str)> {
    let mut best: Option<(usize, (&str, &str))> = None;
    for (french, english, terms) in catalog::SUBJECTS {
        let terms: Vec<String> = terms.split(' ').map(stem).collect();
        let told = |word: &Word| terms.iter().any(|term| *term == word.key || !term.is_ascii() && word.key.strip_prefix(['ה', 'ב', 'ל', 'מ', 'ו', 'ש']) == Some(term.as_str()));
        let count = cluster.iter().filter(|at| seen[**at].keys.iter().any(told)).count();
        if count >= need && best.is_none_or(|known| count > known.0) {
            best = Some((count, (*french, *english)));
        }
    }
    best.map(|(_, name)| name)
}

/// Le mot sûr qui nomme un groupe, et s'il est écrit presque partout : un nom
/// propre, une marque, un sigle que le site ou la communauté porte aussi. Un mot
/// courant (« acheteur », « semaine », « adopter ») ne nomme jamais rien.
fn summary(knobs: &Knobs, cluster: &[usize], seen: &[Seen], center: &[f32], lexicon: &Lexicon) -> Option<(String, bool)> {
    let size = cluster.len() as f32;
    let mut best: Option<(f32, &Word, bool)> = None;
    for word in cluster.iter().flat_map(|at| &seen[*at].keys) {
        let Some(vector) = lexicon.get(&word.key) else { continue };
        if best.as_ref().is_some_and(|known| known.1.key == word.key) || !is_sure(&word.key, cluster, seen) {
            continue;
        }
        let titled = cluster.iter().filter(|at| seen[**at].keys.iter().any(|own| own.key == word.key) || seen[**at].homes.contains(&word.key)).count();
        let written = cluster.iter().filter(|at| seen[**at].says(&word.key)).count() as f32 / size;
        let spoken = cluster.iter().filter(|at| seen[**at].says(&word.key) || dot(vector, &seen[**at].vector) >= knobs.about).count() as f32 / size;
        let near = dot(vector, center);
        if titled < 2 || written < 0.5 || spoken < 0.75 || near < knobs.central && written < 0.75 {
            continue;
        }
        let score = near + 0.6 * written + 0.3 * spoken;
        if best.as_ref().is_none_or(|known| score > known.0) {
            best = Some((score, word, written >= 0.6));
        }
    }
    let (_, word, wide) = best?;
    Some((spelling(word, cluster, seen), wide))
}

/// Ce mot est-il un nom, et pas un mot courant ? Il faut un indice réel : une
/// majuscule que rien d'autre n'explique, une forme de marque (« RAV4 »), le nom
/// d'un site ou d'une communauté, ou la même forme dans deux écritures.
fn is_sure(key: &str, cluster: &[usize], seen: &[Seen]) -> bool {
    if !key.is_ascii() || is_place(key) || key.chars().count() < 3 && !key.contains(|sign: char| sign.is_ascii_digit()) {
        return false;
    }
    let forms: Vec<(&Seen, &Word)> = cluster.iter().flat_map(|at| seen[*at].keys.iter().filter(|word| word.key == key).map(|word| (&seen[*at], word))).collect();
    // Un nom de forum collé (« SeveranceAppleTVPlus ») n'est pas un nom.
    if forms.iter().all(|(_, word)| word.key.len() > 8 && word.written.chars().zip(word.written.chars().skip(1)).any(|(a, b)| a.is_lowercase() && b.is_uppercase())) {
        return false;
    }
    let at_home = cluster.iter().any(|at| seen[*at].homes.iter().any(|home| home == key || stem(home) == key));
    // (un verbe ou un métier peut être dans un domaine : « forumconstruire », « homebuyer »)
    let verbal = ["er", "ir", "ire", "dre", "ing"].iter().any(|end| key.ends_with(end));
    let inside = key.len() >= 5 && !verbal && cluster.iter().any(|at| seen[*at].homes.iter().any(|home| home.starts_with(key) || home.ends_with(key)));
    let shout = forms.iter().all(|(_, word)| word.written.len() > 1 && word.written.chars().all(|sign| sign.is_ascii_uppercase()));
    // Un sigle (« PSG ») doit être partout, dans des titres qui ne crient pas.
    let calm = |tab: &Seen| tab.title.split(|sign: char| !sign.is_alphabetic()).any(|word| word.len() >= 3 && word.contains(char::is_lowercase));
    if shout && (3..=5).contains(&key.len()) && cluster.len() >= 3 && forms.len() == cluster.len() && forms.iter().all(|(tab, _)| calm(tab)) {
        return true;
    }
    if shout || forms.iter().any(|(_, word)| word.common) {
        return at_home && !verbal || inside;
    }
    let hebrew = |tab: &Seen| tab.title.contains(|sign: char| ('א'..='ת').contains(&sign));
    let both = forms.iter().any(|(tab, _)| hebrew(tab)) && forms.iter().any(|(tab, _)| !hebrew(tab));
    at_home && !verbal || inside || both || forms.iter().any(|(_, word)| word.named)
}

/// Les noms d'un site et d'une communauté, en mots comparables.
fn homes(url: &str, host: &str) -> Vec<String> {
    let mut labels: Vec<&str> = host.split('.').collect();
    labels.pop();
    let mut out: Vec<String> = labels.into_iter().filter(|label| label.len() >= 3 && *label != "www").map(|label| fold(label).replace('-', "")).collect();
    if let Some((_, rest)) = url.split_once("/r/") {
        let name = rest.split(['/', '?', '#']).next().unwrap_or("");
        out.push(fold(name).replace('_', ""));
    }
    out
}

/// Le mot comme les titres l'écrivent : au singulier si l'un d'eux le montre ainsi.
fn spelling(word: &Word, cluster: &[usize], seen: &[Seen]) -> String {
    let forms: Vec<&Word> = cluster.iter().flat_map(|at| &seen[*at].keys).filter(|other| other.key == word.key).collect();
    if forms.iter().any(|form| form.written == form.shown) { word.shown.clone() } else { word.written.clone() }
}

/// Un titre en mots comparables : minuscules, sans accents ni ponctuation, entouré d'espaces.
fn plain(title: &str) -> String {
    let spaced: String = fold(title).chars().map(|sign| if sign.is_alphanumeric() || sign == '-' { sign } else { ' ' }).collect();
    format!(" {} ", spaced.split_whitespace().filter(|word| *word != "-").collect::<Vec<_>>().join(" "))
}

/// L'expression de deux ou trois mots que les titres partagent telle quelle
/// (« Pompe à chaleur », « Sony a7 IV »). Les petits mots sont permis au milieu,
/// jamais au bord. En hébreu, le premier mot peut porter un préfixe ailleurs.
fn phrase(knobs: &Knobs, cluster: &[usize], seen: &[Seen], center: &[f32], lexicon: &Lexicon) -> Option<String> {
    let need = ((cluster.len() as f32 * knobs.share).ceil() as usize).max(2);
    let mut best: Option<(usize, usize, usize, String)> = None;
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
        let solid = |token: &str| {
            let folded = fold(token);
            !token.is_empty() && !catalog::STOPWORDS.contains(&folded.as_str()) && !(folded.len() >= 4 && folded.chars().all(|sign| sign.is_ascii_digit()))
        };
        for start in 0..tokens.len() {
            for end in start + 1..(start + 5).min(tokens.len()) {
                let window = &tokens[start..=end];
                if window[..window.len() - 1].iter().any(|(_, open)| !open) {
                    break;
                }
                let full = window.iter().filter(|(token, _)| solid(token)).count();
                let small = |token: &str| token.chars().count() <= 3;
                if !solid(window[0].0) || !solid(tokens[end].0) || !(2..=3).contains(&full) || window.iter().any(|(token, _)| !solid(token) && !small(token)) {
                    continue;
                }
                // Son sens doit être celui du groupe, et ce n'est pas qu'un lieu.
                let keys: Vec<String> = window.iter().flat_map(|(token, _)| words(token)).map(|word| word.key).filter(|key| !is_place(key)).collect();
                let near = keys.iter().filter_map(|key| lexicon.get(key)).map(|vector| dot(vector, center)).fold(0.0, f32::max);
                if keys.is_empty() || near < knobs.central - 0.06 {
                    continue;
                }
                let shown = window.iter().map(|(token, _)| *token).collect::<Vec<_>>().join(" ");
                let wanted = plain(&shown);
                let wanted = wanted.trim();
                let hebrew = wanted.starts_with(|sign: char| ('א'..='ת').contains(&sign));
                let held = |text: &str| text.contains(&format!(" {wanted} ")) || hebrew && ['ה', 'ב', 'ל', 'מ', 'ו', 'ש', 'כ'].iter().any(|prefix| text.contains(&format!(" {prefix}{wanted} ")));
                let count = cluster.iter().filter(|member| held(&seen[**member].plain)).count();
                let capitals = usize::MAX - shown.split(' ').filter(|token| token.starts_with(char::is_uppercase)).count();
                if count >= need && best.as_ref().is_none_or(|known| (count, full, capitals) > (known.0, known.1, known.2)) {
                    best = Some((count, full, capitals, shown));
                }
            }
        }
    }
    let (.., shown) = best?;
    // (un mot crié en capitales s'écrit normalement)
    let calm = |token: &str| if token.chars().count() > 4 && token.chars().all(char::is_uppercase) { token.to_lowercase() } else { token.to_string() };
    let shown = shown.split(' ').map(calm).collect::<Vec<_>>().join(" ");
    let mut signs = shown.chars();
    signs.next().map(|head| head.to_uppercase().chain(signs).collect())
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
    unescape(path.split(['?', '#']).next().unwrap_or("")).replace(['/', '-', '_', '+', '.', ','], " ")
}

/// Une adresse en clair : « %D7%97 » redevient une lettre.
fn unescape(path: &str) -> String {
    let bytes = path.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let code = (bytes[at] == b'%').then(|| path.get(at + 1..at + 3)).flatten().and_then(|code| u8::from_str_radix(code, 16).ok());
        out.push(code.unwrap_or(bytes[at]));
        at += if code.is_some() { 3 } else { 1 };
    }
    String::from_utf8_lossy(&out).into_owned()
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
#[cfg(test)]
fn clean_title(title: &str, host: &str) -> String {
    split_title(title, host).0
}

/// Le titre nettoyé, et le nom du site qu'on en a retiré.
fn split_title(title: &str, host: &str) -> (String, String) {
    let mut title = title.trim();
    if let Some(rest) = title.strip_prefix('(').and_then(|rest| rest.split_once(") ")).filter(|(count, _)| count.chars().all(|sign| sign.is_ascii_digit() || sign == '+')) {
        title = rest.1.trim();
    }
    let labels: Vec<String> = host.split('.').map(|label| label.replace('-', "")).filter(|label| label.len() >= 3).collect();
    let is_site = |part: &str| {
        let plain: String = fold(part).chars().filter(|sign| sign.is_alphanumeric()).collect();
        // (« Recherche Google » est le nom du site, « teamLab Planets Tokyo » est un titre)
        plain.len() >= 3 && labels.iter().any(|label| label.contains(&plain) || plain.contains(label.as_str()) && part.split_whitespace().count() <= 2 || abbreviates(label, part))
    };
    // La signature qu'un site ajoute à chaque titre : « Travel guide at Wikivoyage »,
    // « Wikibooks, open books for an open world ».
    let signs = |part: &str| {
        let words: Vec<&str> = part.split_whitespace().collect();
        let names = |word: &str| labels.iter().any(|label| *label == fold(word));
        match words.as_slice() {
            [.., link, last] if names(last) => ["at", "on", "by", "from", "sur", "chez", "par"].contains(&fold(link).as_str()),
            [first, _, ..] => first.strip_suffix([',', ':']).is_some_and(names),
            _ => false,
        }
    };
    let mut parts: Vec<&str> = Vec::new();
    let mut rest = title;
    while let Some((at, separator)) = [" - ", " | ", " – ", " — ", " · "].iter().filter_map(|separator| rest.find(separator).map(|at| (at, separator))).min() {
        parts.push(&rest[..at]);
        rest = &rest[at + separator.len()..];
    }
    parts.push(rest);
    let last = parts.len() - 1;
    let (cut, kept): (Vec<(usize, &str)>, Vec<(usize, &str)>) = parts.into_iter().enumerate().partition(|(at, part)| is_site(part) || *at == last && last > 0 && signs(part));
    let (cut, kept): (Vec<&str>, Vec<&str>) = (cut.into_iter().map(|part| part.1).collect(), kept.into_iter().map(|part| part.1).collect());
    if kept.is_empty() { (title.to_string(), String::new()) } else { (kept.join(" - "), cut.join(" ")) }
}

/// Les mots d'une adresse qui disent un sujet : son chemin (« /r/espresso »,
/// « /permis-moto/ ») et, pour un site inconnu, son nom.
fn trail(url: &str, host: &str, cut: &str) -> String {
    let mut out: Vec<String> = Vec::new();
    if site(host).is_none() {
        out.push(cut.to_string());
        let mut labels: Vec<&str> = host.split('.').collect();
        labels.pop();
        out.extend(labels.into_iter().flat_map(|label| label.split('-')).filter(|label| label.chars().count() >= 4).map(str::to_string));
    }
    for part in slug(url).split_whitespace() {
        // Un identifiant ne dit rien ; « CampingAndHiking » dit trois mots.
        if part.chars().any(|sign| sign.is_ascii_digit()) {
            continue;
        }
        let mut word = String::new();
        let mut before = ' ';
        for sign in part.chars() {
            if sign.is_uppercase() && before.is_lowercase() {
                out.push(std::mem::take(&mut word));
            }
            word.push(sign);
            before = sign;
        }
        out.push(word);
    }
    out.retain(|word| word.chars().count() >= 3 && !catalog::PATHWORDS.contains(&word.to_lowercase().as_str()));
    out.dedup();
    out.truncate(16);
    out.join(" ")
}

/// Le titre d'un accueil de service ne dit que son nom, ou « boîte de réception ».
fn is_hub(title: &str, host: &str) -> bool {
    let labels: String = host.split('.').map(|label| label.replace('-', "")).collect::<Vec<_>>().join(" ");
    let folded = plain(title);
    catalog::INBOXES.iter().any(|name| folded.contains(&format!(" {name} ")))
        || folded.split_whitespace().all(|word| word.chars().all(|sign| sign.is_ascii_digit()) || catalog::STOPWORDS.contains(&word) || labels.contains(word))
}

/// La catégorie d'un site, précisée par la rubrique d'un journal ou d'un portail
/// (« nytimes.com/games », « mako.co.il/food »).
fn section(url: &str, site: Option<&'static str>) -> Option<&'static str> {
    if site != Some("news") {
        return site;
    }
    let path = url.split_once("://").and_then(|(_, rest)| rest.split_once('/')).map_or("", |(_, path)| path);
    let path = fold(path.split(['?', '#']).next().unwrap_or(""));
    let mut parts = path.split('/').take(2).flat_map(|part| part.split('-').take(1));
    parts.find_map(|part| catalog::SECTIONS.iter().find(|section| section.0.contains(&part)).map(|section| section.1)).or(site)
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
    // Un titre « À L'anglaise » met des majuscules partout : elles n'y disent rien.
    let sober = title.split(|sign: char| !sign.is_alphanumeric()).any(|word| word.chars().count() >= 4 && word.is_ascii() && word.starts_with(|sign: char| sign.is_ascii_lowercase()) && !["with", "from", "into", "over", "than", "that", "your", "avec", "pour", "dans"].contains(&word));
    let mut first = true;
    for raw in title.split_inclusive(|sign: char| !(sign.is_alphanumeric() || sign == '\'' || sign == '’')) {
        let end = raw.chars().next_back().filter(|sign| !sign.is_alphanumeric());
        let raw = raw.trim_end_matches(|sign: char| !sign.is_alphanumeric());
        let leading = first;
        // Après une ponctuation, une nouvelle phrase commence.
        first = raw.is_empty() && first || matches!(end, Some('-' | '|' | ':' | '–' | '—' | '·' | '?' | '!' | '.' | '('));
        // « d'occasion » et « Kant's » valent « occasion » et « Kant ».
        let raw = match raw.split_once(['\'', '’']) {
            Some((head, tail)) if head.chars().count() <= 2 || head.eq_ignore_ascii_case("qu") => tail,
            Some((head, "s" | "S")) => head,
            _ => raw,
        };
        if raw.is_empty() {
            continue;
        }
        let folded = fold(raw).replace(' ', "");
        let count = folded.chars().count();
        let latin = folded.is_ascii();
        // (« F1 », « A2 » : deux signes suffisent s'il y a une lettre et un chiffre)
        let code = latin && count == 2 && folded.starts_with(|sign: char| sign.is_ascii_alphabetic()) && folded.ends_with(|sign: char| sign.is_ascii_digit());
        if count < if latin { 3 } else { 2 } && !code || folded.chars().all(|sign| sign.is_ascii_digit()) || catalog::STOPWORDS.contains(&folded.as_str()) {
            continue;
        }
        let key = stem(&folded);
        if catalog::STOPWORDS.contains(&key.as_str()) {
            continue;
        }
        let capitals = raw.chars().filter(|sign| sign.is_uppercase()).count();
        let proper = latin && (raw.chars().any(|sign| sign.is_ascii_digit()) || capitals >= 2 || capitals == 1 && !leading);
        let shaped = latin && (raw.chars().any(|sign| sign.is_ascii_digit()) && raw.chars().any(char::is_alphabetic) || capitals >= 1 && raw.chars().zip(raw.chars().skip(1)).any(|(a, b)| a.is_lowercase() && b.is_uppercase()));
        let named = shaped || latin && capitals == 1 && !leading && sober;
        let common = latin && capitals == 0 && !shaped;
        if let Some(known) = out.iter_mut().find(|word| word.key == key) {
            known.named |= named;
            known.common |= common;
            known.proper |= proper;
            continue;
        }
        // Affiché avec une majuscule ; un mot tout en capitales de plus de quatre lettres est un cri, pas un sigle.
        let shout = capitals == raw.chars().count() && count > 4;
        let mut shown = if shout { raw.to_lowercase() } else { raw.to_string() };
        let head = |text: &str| -> String {
            let mut signs = text.chars();
            signs.next().map(|first| first.to_uppercase().chain(signs).collect()).unwrap_or_default()
        };
        let written = head(&shown);
        if latin && key.len() < folded.len() && shown.ends_with(['s', 'S']) {
            shown.pop();
        }
        out.push(Word { key, shown: head(&shown), written, proper, named, common, rank: out.len() });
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
    fn a_common_word_never_names_an_unknown_subject() {
        let pages = vec![
            page(1, "Apiculture : installer sa première ruche - Rustica", "https://www.rustica.fr/apiculture/premiere-ruche.html"),
            page(2, "Formation apiculture en Bretagne", "https://www.exemple-abeilles.fr/apiculture/formation"),
            page(3, "Extracteur à miel apiculture inox", "https://www.exemple-ruches.fr/apiculture/extracteur"),
            page(4, "Horaires de la piscine municipale", "https://www.exemple-ville.fr/piscine"),
        ];
        assert_eq!(plan(&pages, &[], true, &fake).unwrap(), vec![]);
        // Une marque, elle, en est un.
        let pages: Vec<Page> = pages.into_iter().map(|page| Page { title: page.title.replace("Apiculture", "Dadant").replace("apiculture", "Dadant"), url: page.url.replace("apiculture", "dadant"), ..page }).collect();
        let groups = plan(&pages, &[], true, &fake).unwrap();
        assert_eq!(groups, vec![Group { folder: None, key: "topic:dadant".into(), name: "Dadant".into(), members: vec![1, 2, 3] }]);
    }

    /// Les titres donnés sont-ils tous d'accord pour prendre ce mot comme nom ?
    fn sure(key: &str, pages: &[(&str, &str)]) -> bool {
        let seen: Vec<Seen> = pages
            .iter()
            .map(|(title, url)| {
                let host = url.split('/').nth(2).unwrap_or("");
                Seen { vector: Vec::new(), site: None, sense: None, topic: ("", 0.0), keys: words(title), plain: plain(title), title: title.to_string(), places: Vec::new(), blank: false, hints: Vec::new(), homes: homes(url, host), hub: false }
            })
            .collect();
        is_sure(key, &(0..seen.len()).collect::<Vec<_>>(), &seen)
    }

    #[test]
    fn only_a_real_name_is_sure() {
        assert!(!sure("buyer", &[("First-Time Home Buyer Guide", "https://a.com/1"), ("Buyer Closing Costs Explained", "https://b.com/2")]));
        assert!(!sure("adopter", &[("Adopter un chien à la SPA", "https://a.fr/1"), ("Adopter : les bonnes questions", "https://www.adopter.fr/2")]));
        assert!(!sure("מכונת", &[("מכונת כביסה", "https://a.co.il/1"), ("מכונת כביסה בוש", "https://b.co.il/2")]));
        assert!(sure("zelda", &[("Guide complet de Zelda sur Switch", "https://a.fr/1"), ("Zelda : la carte", "https://b.fr/2")]));
        assert!(sure("parcoursup", &[("Parcoursup 2026", "https://a.fr/1"), ("Dossier candidat", "https://dossier.parcoursup.fr/2")]));
    }

    #[test]
    fn a_site_is_known_by_its_short_name() {
        assert!(abbreviates("nytimes", "The New York Times"));
        assert!(!abbreviates("nytimes", "New York Trips"));
        assert!(!abbreviates("lemonde", "Le Mans"));
        assert_eq!(clean_title("Wordle - The New York Times", "www.nytimes.com"), "Wordle");
    }

    #[test]
    fn every_common_subject_is_well_formed() {
        assert!(catalog::SUBJECTS.iter().all(|(french, english, terms)| !french.is_empty() && !english.is_empty() && terms.split(' ').all(|term| !term.is_empty())));
    }

    #[test]
    fn a_service_home_page_has_no_subject() {
        assert!(is_hub("Netflix", "www.netflix.com"));
        assert!(is_hub("Boîte de réception (12) - Gmail", "mail.google.com"));
        assert!(!is_hub("Severance - Netflix", "www.allocine.fr"));
        assert!(!is_hub("Bose QuietComfort Ultra", "www.bose.fr"));
    }

    #[test]
    fn an_address_tells_its_subject_and_its_section() {
        assert_eq!(trail("https://www.reddit.com/r/CampingAndHiking/comments/1abc2/first_tent/", "www.reddit.com", "Reddit"), "Camping Hiking first tent");
        assert_eq!(trail("https://he.wikipedia.org/wiki/%D7%97%D7%AA%D7%95%D7%9C", "he.wikipedia.org", ""), "חתול");
        assert_eq!(unescape("100%-é%zz"), "100%-é%zz");
        assert_eq!(section("https://www.nytimes.com/games/wordle/index.html", Some("news")), Some("games"));
        assert_eq!(section("https://www.lemonde.fr/politique/", Some("news")), Some("news"));
    }

    #[test]
    fn an_apostrophe_does_not_hide_a_word() {
        let keys = |title: &str| words(title).into_iter().map(|word| word.key).collect::<Vec<_>>();
        assert_eq!(keys("Voiture d'occasion"), ["voiture", "occasion"]);
        assert_eq!(keys("Kant’s ethics"), ["kant", "ethic"]);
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
            .map(|places| Seen { vector: Vec::new(), site: None, sense: None, topic: ("", 0.0), keys: Vec::new(), plain: String::new(), title: String::new(), places, blank: false, hints: Vec::new(), homes: Vec::new(), hub: false })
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
        assert_eq!(clean_title("Sintra – Travel guide at Wikivoyage", "en.wikivoyage.org"), "Sintra");
        assert_eq!(clean_title("Cookbook:Focaccia - Wikibooks, open books for an open world", "en.wikibooks.org"), "Cookbook:Focaccia");
        assert_eq!(clean_title("Travel guide at Wikivoyage", "en.wikivoyage.org"), "Travel guide at Wikivoyage");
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
