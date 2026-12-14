//! Les essais de l'index : trente pages (français, anglais, hébreu, un peu
//! d'arabe), l'effacement vérifié octet par octet, et un faux modèle.

use std::path::Path;

use super::{index::Index, words::*, *};

const DAY: u64 = 86_400;
const NOW: u64 = 1_790_000_000;

/// (adresse, titre, texte)
const PAGES: [(&str, &str, &str); 31] = [
    ("https://cuisine.example/boulettes", "Les boulettes du vendredi", "Une recette de famille.\nMélangez la viande avec l'oignon râpé et le persil.\nPour la sauce, délayez trois cuillères de tahini dans de l'eau froide avec du citron, jusqu'à obtenir une crème lisse."),
    ("https://cuisine.example/tarte", "Tarte aux pommes normande", "Préchauffez le four à 180 degrés.\nÉpluchez les pommes, coupez-les en lamelles et disposez-les sur la pâte brisée.\nVersez l'appareil à la crème fraîche et au calvados."),
    ("https://cuisine.example/ratatouille", "Ratatouille niçoise", "Aubergines, courgettes, poivrons et tomates cuisent séparément avant d'être réunis. Les recettes anciennes ajoutent du basilic à la fin."),
    ("https://jardin.example/tomates", "Réussir ses tomates", "Semez en mars sous abri. Le mildiou arrive avec l'humidité : espacez les plants et arrosez au pied, jamais les feuilles."),
    ("https://jardin.example/compost", "Un compost sans odeur", "Alternez déchets verts et matières brunes, comme le carton. Un compost bien aéré ne sent rien et nourrit le potager au printemps."),
    ("https://voyage.example/lisbonne", "Trois jours à Lisbonne", "Le tramway 28 traverse l'Alfama. Les pastéis de nata de Belém se mangent tièdes, avec de la cannelle."),
    ("https://voyage.example/islande", "L'Islande en camping-car", "La route circulaire fait 1 300 kilomètres. Les sources chaudes de Landmannalaugar sont gratuites, et les aurores boréales visibles dès septembre."),
    ("https://histoire.example/vauban", "Vauban et ses forteresses", "Le maréchal de Louis XIV dessina des citadelles en étoile. Ses fortifications protègent encore Besançon et Neuf-Brisach."),
    ("https://science.example/abeilles", "La danse des abeilles", "Karl von Frisch montra que les ouvrières indiquent la direction des fleurs par une danse en huit, dont l'angle suit le soleil."),
    ("https://maison.example/fuite", "Réparer un robinet qui fuit", "Coupez l'eau, dévissez la tête et changez le joint. Un joint en caoutchouc coûte quelques centimes."),
    ("https://droit.example/bail", "Résilier son bail", "Le préavis est d'un mois en zone tendue. Envoyez une lettre recommandée avec accusé de réception à votre bailleur."),
    ("https://kitchen.example/hummus", "The smoothest hummus", "Overcook the chickpeas with baking soda, then blend them while hot with tahini, ice water and lemon juice."),
    ("https://kitchen.example/sourdough", "Sourdough for beginners", "Feed the starter twice a day. The dough ferments overnight in the fridge and bakes in a cast iron pot."),
    ("https://dev.example/borrow", "Fighting the borrow checker", "Rust lifetimes describe how long a reference stays valid. Clone first, then optimise once the program works."),
    ("https://dev.example/sqlite", "Full-text search with SQLite", "The FTS5 extension builds an inverted index. Ranking uses the bm25 formula, and prefix indexes speed up typing."),
    ("https://dev.example/css-grid", "A guide to CSS grid", "Define columns with fractions. Subgrid lets nested cards align with their parent without extra wrappers."),
    ("https://health.example/sleep", "Why we sleep", "Caffeine blocks adenosine for hours. A dark, cool room and a regular schedule help more than any pill."),
    ("https://space.example/voyager", "Voyager leaves the heliosphere", "Launched in 1977, the probe still sends faint signals from interstellar space, powered by decaying plutonium."),
    ("https://bikes.example/chain", "How to clean a bike chain", "Degrease, rinse, dry, then put one drop of lubricant on each roller. Wipe off the excess or it will collect grit."),
    ("https://music.example/tuning", "Why pianos are slightly out of tune", "Equal temperament spreads the Pythagorean comma over twelve fifths, so every key sounds equally imperfect."),
    ("https://money.example/inflation", "Inflation explained simply", "When prices rise faster than wages, purchasing power falls. Central banks answer with higher interest rates."),
    ("https://food.example/salat", "סלט ירקות קצוץ", "קוצצים עגבניות ומלפפונים דק דק.\nמתבלים בשמן זית, לימון ומלח.\nמגישים עם כף גדושה של טחינה גולמית."),
    ("https://food.example/shakshuka", "שקשוקה של שבת בבוקר", "מטגנים בצל ופלפל, מוסיפים עגבניות מרוסקות ומבשלים על אש קטנה. שוברים את הביצים ישר לתוך הרוטב."),
    ("https://travel.example/negev", "מסלול טיול במכתש רמון", "יוצאים מוקדם בבוקר עם שלושה ליטר מים לאדם. השביל יורד אל הפריזמה, תופעה גאולוגית נדירה במדבר."),
    ("https://army.example/history", "תולדות צה״ל", "הצבא הוקם בשנת 1948. הספר מתאר את המבצעים הראשונים ואת הקמת חיל האוויר."),
    ("https://home.example/plants", "עציצים שקשה להרוג", "הסנסיווריה שורדת גם בלי אור. משקים אותה פעם בשלושה שבועות ולא יותר, אחרת השורשים נרקבים."),
    ("https://kids.example/story", "שָׁלוֹם כִּתָּה א", "הַיְלָדִים לוֹמְדִים לִקְרֹא. הַמּוֹרָה מְסַפֶּרֶת עַל פַּרְפַּר צִבְעוֹנִי בַּגִּנָּה."),
    ("https://tech.example/battery", "איך לשמור על הסוללה", "לא כדאי לטעון את הטלפון עד מאה אחוז כל לילה. חום הוא האויב הגדול של סוללות ליתיום."),
    ("https://cuisine.example/ful", "طبق الفول بالطحينة", "نهرس الفول مع الثوم والليمون، ثم نضيف الطحينة وزيت الزيتون. يقدم مع الخبز الساخن."),
    ("https://city.example/cairo", "القاهرة القديمة", "شارع المعز مليء بالمساجد والأسواق. أفضل وقت للزيارة هو الصباح الباكر."),
    ("https://art.example/hokusai", "北斎の波", "「神奈川沖浪裏」は葛飾北斎の木版画である。富士山が波の向こうに見える。"),
];

fn filled(file: &Path, sealed: bool) -> Index {
    let mut index = if sealed { Index::open(file).unwrap() } else { Index::connect(file, false).unwrap() };
    for (at, (url, title, text)) in PAGES.iter().enumerate() {
        index.put(&Page { url: url.to_string(), title: title.to_string(), text: text.to_string(), at: NOW - DAY * at as u64 }).unwrap();
    }
    index
}

fn first(index: &mut Index, query: &str) -> String {
    index.search(query, None, 5, true, NOW).unwrap().first().map(|hit| hit.url.clone()).unwrap_or_default()
}

fn bytes_contain(file: &Path, needle: &str) -> bool {
    let mut journal = file.as_os_str().to_owned();
    journal.push("-journal");
    [PathBuf::from(file), journal.into()].iter().any(|file| std::fs::read(file).is_ok_and(|bytes| bytes.windows(needle.len()).any(|window| window == needle.as_bytes())))
}

#[test]
fn finds_pages_by_content() {
    let file = test_file("content");
    let mut index = filled(&file, true);
    let cases = [
        ("recette avec du tahini", "https://cuisine.example/boulettes"),
        ("sauce tahini citron", "https://cuisine.example/boulettes"),
        ("recipe with tahini chickpeas", "https://kitchen.example/hummus"),
        ("aurore boreale", "https://voyage.example/islande"),
        ("aurores boréales", "https://voyage.example/islande"),
        ("ECREME fraiche calvados", "https://cuisine.example/tarte"),
        ("pommes", "https://cuisine.example/tarte"),
        ("l'humidité des plants de tomate", "https://jardin.example/tomates"),
        ("lettre recommandee bailleur", "https://droit.example/bail"),
        ("changer le joint du robinet", "https://maison.example/fuite"),
        ("danse angle soleil", "https://science.example/abeilles"),
        ("how long is a reference valid", "https://dev.example/borrow"),
        ("inverted ind", "https://dev.example/sqlite"),
        ("plutonium", "https://space.example/voyager"),
        ("twelve fifths", "https://music.example/tuning"),
        ("coffee caffeine", "https://health.example/sleep"),
        ("טחינה", "https://food.example/salat"),
        ("סלט עם טחינה", "https://food.example/salat"),
        ("ביצים ברוטב עגבניות", "https://food.example/shakshuka"),
        ("מדבר", "https://travel.example/negev"),
        ("צהל", "https://army.example/history"),
        ("צה\"ל", "https://army.example/history"),
        ("פרפר", "https://kids.example/story"),
        ("גינה", ""),
        ("הסוללה", "https://tech.example/battery"),
        ("طحينة", "https://cuisine.example/ful"),
        ("الأسواق", "https://city.example/cairo"),
        ("اسواق", "https://city.example/cairo"),
        ("富士山", "https://art.example/hokusai"),
        ("introuvable", ""),
        ("", ""),
        ("\" OR * ) NEAR(", ""),
    ];
    let wrong: Vec<String> = cases.iter().filter_map(|(query, url)| { let got = first(&mut index, query); (got != *url).then(|| format!("{query} : {got} au lieu de {url}")) }).collect();
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn strict_search_wants_every_word() {
    let file = test_file("strict");
    let mut index = filled(&file, true);
    assert!(index.search("tahini plutonium", None, 5, false, NOW).unwrap().is_empty());
    assert_eq!(index.search("tahini plutonium", None, 5, true, NOW).unwrap().len(), 3);
}

#[test]
fn excerpt_shows_the_words_in_relief() {
    let text = PAGES[0].2;
    let found = excerpt(text, &terms("recette avec du tahini citron"), 0);
    let marked: Vec<&str> = found.marks.iter().map(|mark| &found.text[mark.clone()]).collect();
    assert_eq!(marked, ["recette", "tahini", "citron"]);
    assert!(text.contains(&found.anchor) && found.anchor.contains("tahini"), "{}", found.anchor);
    assert!(found.text.chars().count() <= 200);
    // Hébreu : le mot entier est en relief, préfixe compris.
    let found = excerpt(PAGES[23].2, &terms("מדבר"), 0);
    assert_eq!(&found.text[found.marks[0].clone()], "במדבר");
    // Accents combinés, points voyelles : le relief suit l'original.
    let found = excerpt(PAGES[26].2, &terms("פרפר"), 0);
    assert_eq!(&found.text[found.marks[0].clone()], "פַּרְפַּר");
    let found = excerpt("un cafe\u{301} noir", &terms("café"), 0);
    assert_eq!(&found.text[found.marks[0].clone()], "cafe\u{301}");
    // Rien de trouvé, texte vide, passage demandé au milieu d'une lettre.
    assert_eq!(excerpt("", &terms("a"), 12), Excerpt::default());
    assert!(excerpt("éééé", &[], 3).marks.is_empty());
}

#[test]
fn passage_address_is_exact() {
    assert_eq!(passage_url("https://a.example/p", "l'eau, 50 %-là & co"), "https://a.example/p#:~:text=l%27eau%2C%2050%20%25%2Dl%C3%A0%20%26%20co");
    assert_eq!(passage_url("https://a.example/#/route", "eau"), "https://a.example/#/route");
    assert_eq!(passage_url("https://a.example/p", ""), "https://a.example/p");
    assert_eq!(without_passage("https://a.example/p#:~:text=eau"), "https://a.example/p");
    assert_eq!(without_passage("https://a.example/p#titre:~:text=eau"), "https://a.example/p#titre");
    assert_eq!(without_passage("https://a.example/p#titre"), "https://a.example/p#titre");
}

#[test]
fn private_pages_never_enter() {
    let excluded = vec!["exemple.fr".to_string()];
    let yes = ["https://fr.wikipedia.org/wiki/Banque", "https://news.example.com/2026/login-pages-are-broken", "http://example.com/recette?id=3", "https://monexemple.fr/a", "https://example.com:8443/a", "https://8.8.8.8/a", "https://blog.google.com/ideas", "https://example.com/search?q=a"];
    let no = [
        "https://exemple.fr/", "https://blog.exemple.fr/a", "http://localhost:3000/", "http://app.localhost/", "http://127.0.0.1:80/", "http://192.168.1.1/admin", "http://10.0.0.4/", "http://172.20.0.1/", "http://100.90.1.2/",
        "http://[::1]:8080/", "http://routeur/", "https://wiki.corp/", "https://nas.local/", "vela://settings", "file:///C:/a.html", "about:blank", "https://mabanque.bnpparibas/fr", "https://www.paypal.com/myaccount",
        "https://www.bankhapoalim.co.il/", "https://login.example.com/", "https://example.com/login", "https://example.com/fr/Connexion", "https://example.com/login.php?next=/", "https://shop.example/checkout/step-2", "https://shop.example/panier",
        "https://mail.google.com/mail/u/0/#inbox", "https://web.whatsapp.com/", "https://example.com/a?token=1", "https://user:pass@example.com/", "https://example.com/#/login",
        "https://www.google.com/search?q=sauce+tahini", "https://www.google.co.il/search?q=a", "https://duckduckgo.com/?q=a", "https://www.bing.com/search?q=a", "https://search.brave.com/search?q=a",
    ];
    for url in yes {
        assert!(allowed(url, &excluded), "{url}");
    }
    for url in no {
        assert!(!allowed(url, &excluded), "{url}");
    }
    assert_eq!(clean_site(" https://www.Exemple.fr/a?b "), Some("exemple.fr".into()));
    assert_eq!(clean_site("exemple"), None);
    assert_eq!(clean_site("a b.fr"), None);
}

#[test]
fn nothing_readable_reaches_the_disk() {
    let file = test_file("sealed");
    let index = filled(&file, true);
    drop(index);
    for word in ["tahini", "boulettes", "cuisine.example", "SQLite format", "טחינה", "CREATE"] {
        assert!(!bytes_contain(&file, word), "{word}");
    }
    // Rouverte, elle se relit ; avec une autre clé, elle est refaite vide.
    assert_eq!(first(&mut Index::open(&file).unwrap(), "plutonium"), "https://space.example/voyager");
    std::fs::remove_file(file.with_extension("key")).unwrap();
    assert_eq!(Index::open(&file).unwrap().count().unwrap(), 0);
}

#[test]
fn forgotten_text_is_really_gone() {
    // Sans chiffrement, pour voir les octets : c'est SQLite qu'on vérifie ici.
    let file = test_file("erase");
    let mut index = filled(&file, false);
    // (FTS5 range ses mots triés et ne réécrit pas le début commun avec le
    // précédent : c'est la fin des mots qu'il faut chercher)
    assert!(bytes_contain(&file, "utonium") && bytes_contain(&file, "thagorean"));
    index.put(&Page { url: PAGES[17].0.into(), title: "Voyager".into(), text: "Une autre version, zibeline.".into(), at: NOW }).unwrap();
    assert!(!bytes_contain(&file, "utonium") && !bytes_contain(&file, "eliosphere"));
    index.forget(&[PAGES[17].0.into(), PAGES[19].0.into(), "https://inconnue.example/".into()]).unwrap();
    for word in ["ibeline", "thagorean", "mperament", "music.example", "space.example"] {
        assert!(!bytes_contain(&file, word), "{word}");
    }
    assert!(bytes_contain(&file, "enosine"));
    let bare = test_file("bare");
    drop(Index::connect(&bare, false).unwrap());
    let rest: Vec<String> = PAGES.iter().map(|page| page.0.to_string()).collect();
    index.forget(&rest).unwrap();
    for (_, _, text) in PAGES {
        let mut left = None;
        tokens(text, |word, _| {
            let end: String = word.chars().skip(2).collect();
            if end.chars().count() > 3 && !bytes_contain(&bare, &end) && bytes_contain(&file, &end) {
                left = Some(end);
            }
            left.is_none()
        });
        assert_eq!(left, None);
    }
}

#[test]
fn clearing_destroys_the_key_and_the_base() {
    let file = test_file("clear");
    let recall = Recall::new(file.clone(), Arc::new(NoEncoder));
    let (url, title, text) = PAGES[0];
    recall.send(Job::Put(Page { url: url.into(), title: title.into(), text: text.into(), at: NOW }));
    assert_eq!(wait(recall.search("tahini", 5, true)).len(), 1);
    recall.send(Job::Clear);
    assert!(wait(recall.search("tahini", 5, true)).is_empty());
    assert!(!file.exists() && !file.with_extension("key").exists());
    // Oublier ou chercher ne recrée rien ; lire une page, si.
    recall.send(Job::Forget(vec![url.into()]));
    assert!(wait(recall.search("tahini", 5, true)).is_empty() && !file.exists());
    recall.send(Job::Put(Page { url: url.into(), title: title.into(), text: text.into(), at: NOW }));
    recall.send(Job::Tidy { known: HashSet::from([url.to_string()]), excluded: vec![] });
    assert_eq!(wait(recall.search("tahini", 5, true)).len(), 1);
    recall.send(Job::Tidy { known: HashSet::from([url.to_string()]), excluded: vec!["cuisine.example".into()] });
    assert!(wait(recall.search("tahini", 5, true)).is_empty());
}

fn wait(answers: UnboundedReceiver<Vec<Hit>>) -> Vec<Hit> {
    futures::executor::block_on(async {
        use futures::StreamExt;
        let mut answers = answers;
        let mut last = Vec::new();
        while let Some(hits) = answers.next().await {
            last = hits;
        }
        last
    })
}

#[test]
fn oldest_pages_leave_first() {
    let file = test_file("cap");
    let mut index = Index::open(&file).unwrap();
    index.limit = 600 * 1024;
    let text = |n: u64| (0..1200).map(|i| format!("mot{} ", (n * 7919 + i * 104_729) % 50_000)).collect::<String>();
    for n in 0..120 {
        index.put(&Page { url: format!("https://a.example/{n}"), title: format!("Page {n}"), text: text(n), at: NOW + n }).unwrap();
    }
    assert!(index.bytes().unwrap() <= 600 * 1024, "{}", index.bytes().unwrap());
    let urls = index.urls().unwrap();
    assert!(urls.len() > 5 && urls.len() < 119, "{}", urls.len());
    assert!(urls.contains(&"https://a.example/119".to_string()) && !urls.contains(&"https://a.example/0".to_string()));
    assert!(std::fs::metadata(&file).unwrap().len() <= 900 * 1024);
    // Une page démesurée est coupée, pas refusée.
    index.put(&Page { url: "https://b.example/".into(), title: "é".into(), text: "é ".repeat(index::TEXT_MAX), at: NOW * 2 }).unwrap();
    assert!(index.urls().unwrap().contains(&"https://b.example/".to_string()));
}

/// Un faux modèle : chaque mot connu désigne un sujet, une dimension par sujet.
/// Sans modèle : les mots seuls.
struct NoEncoder;

impl Encoder for NoEncoder {
    fn ready(&self) -> bool {
        false
    }
    fn embed(&self, _texts: &[String]) -> Option<Vec<Vec<f32>>> {
        None
    }
}

struct Subjects;

impl Encoder for Subjects {
    fn ready(&self) -> bool {
        true
    }
    fn embed(&self, texts: &[String]) -> Option<Vec<Vec<f32>>> {
        const SUBJECTS: [&[&str]; 4] = [&["insomnie", "sleep", "caffeine", "dormir"], &["velo", "bike", "chain"], &["pain", "sourdough", "dough"], &["espace", "probe", "interstellar"]];
        Some(
            texts
                .iter()
                .map(|text| {
                    let mut vector = vec![0.0f32; 5];
                    vector[4] = 0.1;
                    tokens(text, |word, _| {
                        for (index, subject) in SUBJECTS.iter().enumerate() {
                            vector[index] += f32::from(subject.contains(&word));
                        }
                        true
                    });
                    let length = vector.iter().map(|value| value * value).sum::<f32>().sqrt();
                    vector.iter().map(|value| value / length).collect()
                })
                .collect(),
        )
    }
}

#[test]
fn meaning_joins_the_words() {
    let file = test_file("meaning");
    let recall = Recall::new(file, Arc::new(Subjects));
    for (url, title, text) in PAGES {
        recall.send(Job::Put(Page { url: url.into(), title: title.into(), text: text.into(), at: NOW }));
    }
    // Le modèle apprend les pages une par une, quand on ne demande rien.
    let start = Instant::now();
    let mut hits = Vec::new();
    while hits.is_empty() && start.elapsed() < Duration::from_secs(60) {
        std::thread::sleep(Duration::from_millis(1500));
        hits = wait(recall.search("insomnie", 5, true));
    }
    // Le mot n'est dans aucune page : seul le sens la trouve.
    assert_eq!(hits[0].url, "https://health.example/sleep");
    assert!(hits[0].excerpt.marks.is_empty() && !hits[0].excerpt.text.is_empty());
    // Les mots exacts restent devant quand les deux s'accordent.
    assert_eq!(wait(recall.search("bike chain", 5, true))[0].url, "https://bikes.example/chain");
}

#[test]
fn forgotten_pages_lose_their_meaning() {
    let file = test_file("vectors");
    let mut index = filled(&file, true);
    while let Some((page, print, parts)) = index.unmeant().unwrap() {
        let (places, texts): (Vec<usize>, Vec<String>) = parts.into_iter().map(|part| (part.place, part.text)).unzip();
        index.set_meaning(page, print, &places, &Subjects.embed(&texts).unwrap()).unwrap();
    }
    let question = Subjects.embed(&["insomnie".to_string()]).unwrap().remove(0);
    assert_eq!(index.search("insomnie", Some(&question), 5, true, NOW).unwrap().len(), 1);
    index.forget(&["https://health.example/sleep".into()]).unwrap();
    assert!(index.search("insomnie", Some(&question), 5, true, NOW).unwrap().is_empty());
    // Un vecteur d'une autre taille (autre modèle) est ignoré, sans erreur.
    assert!(index.search("insomnie", Some(&[1.0; 9]), 5, true, NOW).unwrap().is_empty());
}

/// À la main : `cargo test --release -p vela recall::tests::speed -- --ignored --nocapture`.
#[test]
#[ignore]
fn speed() {
    let file = test_file("speed");
    let mut index = Index::open(&file).unwrap();
    // Un vocabulaire aux fréquences naturelles (Zipf) et des mots réels semés.
    let mut seed = 42u64;
    let mut random = move || {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (seed >> 33) as f64 / (1u64 << 31) as f64
    };
    let syllables = ["ba", "ri", "to", "lu", "ne", "ma", "so", "ti", "ca", "vé", "dro", "pel", "gan", "chi", "ur", "est"];
    let word = |rank: usize| {
        let (mut left, mut out) = (rank + 16, String::new());
        while left > 0 {
            out.push_str(syllables[left % 16]);
            left /= 16;
        }
        out
    };
    let start = Instant::now();
    for n in 0..5000u64 {
        let (url, title, seeded) = PAGES[n as usize % PAGES.len()];
        let mut text = String::new();
        for i in 0..900 {
            text.push_str(&word((30_000f64.powf(random()) - 1.0) as usize));
            text.push(if i % 60 == 59 { '\n' } else { ' ' });
        }
        if n % 10 == 0 {
            text.push_str(seeded);
        }
        index.put(&Page { url: format!("{url}/{n}"), title: format!("{title} {n}"), text, at: NOW - n * 600 }).unwrap();
    }
    println!("5000 pages en {:?}, {} Mo", start.elapsed(), index.bytes().unwrap() / 1024 / 1024);
    for query in ["recette avec du tahini", "ta", "tah", "טחינה", "ba", "ririba rito", "bari rito lune mato", "bike chain lubricant", "introuvable mot rare", "un deux trois quatre cinq six sept huit"] {
        let mut times: Vec<Duration> = (0..20)
            .map(|_| {
                let start = Instant::now();
                index.search(query, None, 20, true, NOW).unwrap();
                start.elapsed()
            })
            .collect();
        let cold = times[0];
        times.sort();
        println!("{query:45} premier {cold:>10.2?}  médiane {:>10.2?}  pire {:>10.2?}", times[10], times[19]);
    }
    let start = Instant::now();
    index.forget(&[format!("{}/0", PAGES[0].0)]).unwrap();
    println!("oublier une page : {:?}", start.elapsed());
}

/// Le vrai modèle, pour régler `NEAR` : `VELA_DATA_DIR` doit contenir
/// `brain/vela-brain-1.bin`. À la main, comme `speed`.
#[test]
#[ignore]
fn calibrate() {
    assert!(crate::brain::ready(), "modèle absent");
    let questions = [
        "apprendre à faire du pain", "how to sleep better", "réparer son vélo", "dessert avec des fruits", "plat israélien aux oeufs", "vacances au Portugal", "bees disappearing",
        "droits du locataire", "space exploration", "מתכון לסלט", "טיול במדבר", "hausse des prix", "jardinage", "database indexes", "musique classique", "football", "assurance voiture", "recette avec du tahini",
    ];
    let mut owners = Vec::new();
    let mut texts = Vec::new();
    for (url, title, text) in &PAGES {
        for part in super::index::parts(title, text) {
            owners.push(*url);
            texts.push(part.text);
        }
    }
    let vectors = crate::brain::embed(&texts).unwrap();
    for question in questions {
        let asked = crate::brain::embed(&[super::words::gist(question)]).unwrap().remove(0);
        let mut near: Vec<(f32, &str)> = vectors.iter().zip(&owners).map(|(part, url)| (part.iter().zip(&asked).map(|(a, b)| a * b).sum(), *url)).collect();
        near.sort_by(|a, b| b.0.total_cmp(&a.0));
        let mut seen = std::collections::HashSet::new();
        near.retain(|(_, url)| seen.insert(*url));
        println!("{question} : {}", near.iter().take(5).map(|(score, url)| format!("{score:.2} {}", url.rsplit('/').next().unwrap())).collect::<Vec<_>>().join(", "));
    }
}
