//! Retrouver une page lue par son contenu, même si on a oublié son titre.
//!
//! Le texte des pages vraiment lues est gardé sur ce PC, chiffré (`vault`),
//! dans un index de mots (`index`). Rien ne part ailleurs : ni au compte, ni à
//! un service. Un seul fil tient la base ; l'interface lui envoie des demandes
//! et n'attend jamais. Ce fil n'ouvre rien tant qu'on ne lui demande rien.
//!
//! L'index ne contient jamais une page que l'historique ne connaît plus :
//! `History` prévient ici chaque fois qu'il oublie (une page, une période,
//! tout, ici ou par la synchronisation), et `tidy` le revérifie au démarrage.

mod index;
#[cfg(test)]
mod tests;
mod vault;
mod words;

use std::{
    collections::HashSet,
    path::PathBuf,
    sync::{
        Arc, OnceLock,
        mpsc::{Receiver, RecvTimeoutError, Sender, channel},
    },
    time::{Duration, Instant},
};

use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};

pub use index::{Hit, Page};
#[cfg(test)]
pub use words::Excerpt;
pub use words::without_passage;

use index::{Index, Part};

/// Combien de temps une page reste sous les yeux avant d'être gardée.
pub const READING: Duration = Duration::from_secs(5);

// ------------------------------------------------------------- le sens

/// Le point d'accroche de la recherche par le sens : un modèle local qui
/// change des textes en vecteurs normés. Appelé sur un fil à part, peut
/// bloquer. Sans modèle prêt, la recherche par mots suffit.
pub trait Encoder: Send + Sync {
    fn ready(&self) -> bool;
    fn embed(&self, texts: &[String]) -> Option<Vec<Vec<f32>>>;
}

/// Le modèle de Vela, s'il a été téléchargé (jamais demandé d'ici).
struct Brain;

impl Encoder for Brain {
    fn ready(&self) -> bool {
        crate::brain::ready()
    }
    fn embed(&self, texts: &[String]) -> Option<Vec<Vec<f32>>> {
        crate::brain::embed(texts)
    }
}

// ------------------------------------------------------------- les demandes

/// L'état de l'index, pour les réglages.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Info {
    pub pages: u64,
    pub bytes: u64,
    /// Ce qui empêche de s'en servir, s'il y a un problème.
    pub trouble: Option<String>,
}

enum Job {
    Put(Page),
    Forget(Vec<String>),
    Clear,
    Tidy { known: HashSet<String>, excluded: Vec<String> },
    Search { query: String, limit: usize, loose: bool, reply: UnboundedSender<Vec<Hit>> },
    Meant { query: String, question: Vec<f32>, limit: usize, loose: bool, reply: UnboundedSender<Vec<Hit>> },
    Learned { page: i64, print: i64, places: Vec<usize>, vectors: Option<Vec<Vec<f32>>> },
    Info(UnboundedSender<Info>),
    Flush(Sender<()>),
}

enum Thought {
    Question { query: String, limit: usize, loose: bool, reply: UnboundedSender<Vec<Hit>> },
    Page { page: i64, print: i64, parts: Vec<Part> },
}

/// La porte vers le fil de l'index.
pub struct Recall {
    jobs: Sender<Job>,
}

impl Recall {
    pub fn new(file: PathBuf, encoder: Arc<dyn Encoder>) -> Self {
        let (jobs, inbox) = channel();
        let back = jobs.clone();
        let spawned = std::thread::Builder::new().name("vela-recall".into()).spawn(move || Worker::new(file, encoder, back).run(inbox));
        if spawned.is_err() {
            crate::mark("pages lues : le fil de l'index ne démarre pas");
        }
        Recall { jobs }
    }

    fn send(&self, job: Job) {
        let _ = self.jobs.send(job);
    }

    /// Chaque réponse remplace la précédente : d'abord les mots, puis, si un
    /// modèle est là, les mots et le sens fondus.
    pub fn search(&self, query: &str, limit: usize, loose: bool) -> UnboundedReceiver<Vec<Hit>> {
        let (reply, answers) = unbounded();
        self.send(Job::Search { query: query.to_string(), limit, loose, reply });
        answers
    }
}

static RECALL: OnceLock<Recall> = OnceLock::new();

/// Met l'index en service : la fenêtre ordinaire seulement. Une fenêtre privée
/// et les essais unitaires n'en ont pas : tout ce qui suit n'y fait rien.
pub fn start() {
    RECALL.get_or_init(|| Recall::new(crate::store::data_dir().join("recall.db"), Arc::new(Brain)));
}

pub fn put(page: Page) {
    if let Some(recall) = RECALL.get() {
        recall.send(Job::Put(page));
    }
}

/// Ces pages quittent l'historique : leur texte aussi.
pub fn forget(urls: Vec<String>) {
    if let Some(recall) = RECALL.get().filter(|_| !urls.is_empty()) {
        recall.send(Job::Forget(urls));
    }
}

/// Tout l'historique part, ou l'index seul depuis les réglages.
pub fn clear() {
    if let Some(recall) = RECALL.get() {
        recall.send(Job::Clear);
    }
}

/// Retire ce que l'historique ne connaît plus et les sites exclus.
pub fn tidy(known: HashSet<String>, excluded: Vec<String>) {
    if let Some(recall) = RECALL.get() {
        recall.send(Job::Tidy { known, excluded });
    }
}

pub fn search(query: &str, limit: usize, loose: bool) -> Option<UnboundedReceiver<Vec<Hit>>> {
    RECALL.get().map(|recall| recall.search(query, limit, loose))
}

pub fn info() -> Option<UnboundedReceiver<Info>> {
    let recall = RECALL.get()?;
    let (reply, answer) = unbounded();
    recall.send(Job::Info(reply));
    Some(answer)
}

/// À la fermeture : laisse finir ce qui est demandé (un effacement surtout).
pub fn flush() {
    if let Some(recall) = RECALL.get() {
        let (reply, done) = channel();
        recall.send(Job::Flush(reply));
        let _ = done.recv_timeout(Duration::from_secs(2));
    }
}

// ------------------------------------------------------------- le fil

struct Worker {
    file: PathBuf,
    index: Option<Index>,
    /// Le dernier refus, et quand : on ne réessaie pas à chaque demande.
    trouble: Option<(String, Instant)>,
    encoder: Arc<dyn Encoder>,
    thoughts: Option<Sender<Thought>>,
    /// Une page est chez le modèle.
    learning: bool,
    back: Sender<Job>,
}

impl Worker {
    fn new(file: PathBuf, encoder: Arc<dyn Encoder>, back: Sender<Job>) -> Self {
        Worker { file, index: None, trouble: None, encoder, thoughts: None, learning: false, back }
    }

    fn run(mut self, inbox: Receiver<Job>) {
        let mut teach = false;
        loop {
            let wait = if teach { Duration::from_millis(400) } else { Duration::from_secs(60) };
            match inbox.recv_timeout(wait) {
                Ok(job) => {
                    // Rien à apprendre tant qu'aucune base n'est ouverte.
                    self.handle(job);
                    teach = self.index.is_some() && self.encoder.ready();
                }
                Err(RecvTimeoutError::Timeout) => {
                    if teach {
                        teach = self.learn();
                    } else if let Some(index) = &mut self.index {
                        index.rest();
                    }
                }
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
    }

    /// La base, ouverte au besoin. `create` : la créer si elle n'existe pas.
    fn index(&mut self, create: bool) -> Option<&mut Index> {
        if self.index.is_none() {
            let refused = self.trouble.as_ref().is_some_and(|(_, at)| at.elapsed() < Duration::from_secs(30));
            if refused || (!create && !self.file.exists()) {
                return None;
            }
            match Index::open(&self.file) {
                Ok(index) => {
                    self.index = Some(index);
                    self.trouble = None;
                }
                Err(error) => self.fail(error),
            }
        }
        self.index.as_mut()
    }

    fn fail(&mut self, error: String) {
        crate::mark(&format!("pages lues : {error}"));
        self.trouble = Some((error, Instant::now()));
    }

    /// Note un échec ; une base abîmée est abandonnée et sera refaite.
    fn check<T>(&mut self, done: Option<rusqlite::Result<T>>) -> Option<T> {
        match done? {
            Ok(value) => Some(value),
            Err(error) => {
                use rusqlite::ErrorCode::{DatabaseCorrupt, NotADatabase};
                let broken = matches!(error.sqlite_error_code(), Some(DatabaseCorrupt | NotADatabase));
                self.fail(error.to_string());
                if broken {
                    self.clear();
                }
                None
            }
        }
    }

    fn clear(&mut self) {
        self.index = None; // (ferme la base : Windows n'efface pas un fichier ouvert)
        self.trouble = None;
        if let Err(error) = index::destroy(&self.file) {
            self.fail(error);
        }
    }

    fn handle(&mut self, job: Job) {
        match job {
            Job::Put(page) => {
                let done = self.index(true).map(|index| index.put(&page));
                self.check(done);
            }
            Job::Forget(urls) => {
                let done = self.index(false).map(|index| index.forget(&urls));
                if matches!(done, Some(Err(_))) || (done.is_none() && self.file.exists()) {
                    // Un effacement demandé n'est jamais abandonné : s'il
                    // échoue, tout l'index part plutôt que de garder la page.
                    self.check(done);
                    self.clear();
                }
            }
            Job::Clear => self.clear(),
            Job::Tidy { known, excluded } => {
                let done = self.index(false).map(|index| {
                    let keep = index.urls()?.into_iter().filter(|url| known.contains(url) && allowed(url, &excluded)).collect();
                    index.keep_only(&keep)
                });
                self.check(done);
            }
            Job::Search { query, limit, loose, reply } => {
                let done = self.index(false).map(|index| index.search(&query, None, limit, loose, crate::store::now()));
                let hits = self.check(done).unwrap_or_default();
                let _ = reply.unbounded_send(hits);
                if self.index.is_some() && self.encoder.ready() {
                    self.think(Thought::Question { query, limit, loose, reply });
                }
            }
            Job::Meant { query, question, limit, loose, reply } => {
                let done = self.index(false).map(|index| index.search(&query, Some(&question), limit, loose, crate::store::now()));
                if let Some(hits) = self.check(done) {
                    let _ = reply.unbounded_send(hits);
                }
            }
            Job::Learned { page, print, places, vectors } => {
                self.learning = false;
                if let Some(vectors) = vectors {
                    let done = self.index(false).map(|index| index.set_meaning(page, print, &places, &vectors));
                    self.check(done);
                }
            }
            Job::Info(reply) => {
                let done = self.index(false).map(|index| Ok((index.count()?, index.bytes()?)));
                let (pages, bytes) = self.check(done).unwrap_or_default();
                let trouble = self.trouble.as_ref().map(|(error, _)| error.clone());
                let _ = reply.unbounded_send(Info { pages, bytes, trouble });
            }
            Job::Flush(reply) => {
                let _ = reply.send(());
            }
        }
    }

    /// Confie au modèle la prochaine page à comprendre. Faux s'il n'y en a plus.
    fn learn(&mut self) -> bool {
        if self.learning {
            return true;
        }
        let next = self.index.as_ref().map(Index::unmeant);
        match self.check(next).flatten() {
            Some((page, print, parts)) => {
                self.learning = true;
                self.think(Thought::Page { page, print, parts });
                true
            }
            None => false,
        }
    }

    fn think(&mut self, thought: Thought) {
        let thoughts = self.thoughts.get_or_insert_with(|| {
            let (thoughts, inbox) = channel();
            let (encoder, back) = (self.encoder.clone(), self.back.clone());
            let _ = std::thread::Builder::new().name("vela-recall-sense".into()).spawn(move || ponder(&*encoder, &inbox, &back));
            thoughts
        });
        let _ = thoughts.send(thought);
    }
}

/// Le fil du modèle : une question passe avant la page suivante.
fn ponder(encoder: &dyn Encoder, inbox: &Receiver<Thought>, back: &Sender<Job>) {
    while let Ok(thought) = inbox.recv() {
        let job = match thought {
            Thought::Question { query, limit, loose, reply } => {
                if reply.is_closed() {
                    continue; // on a déjà tapé autre chose
                }
                let Some(question) = encoder.embed(&[words::gist(&query)]).and_then(|mut vectors| vectors.pop()) else { continue };
                Job::Meant { query, question, limit, loose, reply }
            }
            Thought::Page { page, print, parts } => {
                let (places, texts): (Vec<usize>, Vec<String>) = parts.into_iter().map(|part| (part.place, part.text)).unzip();
                let vectors = if texts.is_empty() { Some(Vec::new()) } else { encoder.embed(&texts) };
                Job::Learned { page, print, places, vectors }
            }
        };
        if back.send(job).is_err() {
            return;
        }
    }
}

// ------------------------------------------------------------- ce qui n'entre jamais

/// Banques, paiement, courrier, messageries, santé, coffres de mots de passe :
/// le domaine et tous ses sous-domaines.
const PRIVATE_SITES: &[&str] = &[
    // Paiement et bourse
    "paypal.com", "stripe.com", "wise.com", "revolut.com", "n26.com", "lydia-app.com", "sumeria.eu", "payoneer.com", "klarna.com", "alma.eu", "adyen.com",
    "bitpay.co.il", "payboxapp.com", "venmo.com", "cash.app", "coinbase.com", "binance.com", "kraken.com", "degiro.fr", "traderepublic.com", "interactivebrokers.com",
    "fidelity.com", "schwab.com", "etoro.com",
    // Banques sans « bank » ni « banque » dans leur nom
    "bnpparibas", "bnpparibas.net", "societegenerale.fr", "sg.fr", "credit-agricole.fr", "credit-agricole.com", "ca-paris.fr", "creditmutuel.fr", "cic.fr", "lcl.fr", "caisse-epargne.fr",
    "boursorama.com", "hsbc.com", "hsbc.fr", "hsbc.co.uk", "ccf.fr", "axa.fr", "chase.com", "wellsfargo.com", "citi.com", "capitalone.com", "americanexpress.com", "barclays.co.uk",
    "lloyds.com", "natwest.com", "santander.com", "santander.co.uk", "ing.com", "ing.de", "leumi.co.il", "fibi.co.il", "isracard.co.il", "cal-online.co.il", "max.co.il", "pepper.co.il",
    "onezerobank.com", "impots.gouv.fr", "ameli.fr", "doctolib.fr", "franceconnect.gouv.fr", "clalit.co.il", "maccabi4u.co.il", "meuhedet.co.il", "leumit.co.il",
    // Courrier et messageries
    "mail.google.com", "outlook.com", "outlook.live.com", "outlook.office.com", "outlook.office365.com", "mail.yahoo.com", "proton.me", "protonmail.com", "icloud.com", "web.whatsapp.com",
    "messenger.com", "web.telegram.org", "discord.com", "slack.com", "teams.microsoft.com", "teams.live.com", "messages.google.com", "chat.google.com",
    // Comptes et mots de passe
    "accounts.google.com", "myaccount.google.com", "passwords.google.com", "login.microsoftonline.com", "login.live.com", "appleid.apple.com", "account.apple.com", "bitwarden.com",
    "1password.com", "lastpass.com", "dashlane.com",
];

/// Un nom de machine qui annonce une connexion, un paiement ou du courrier.
const PRIVATE_LABELS: &[&str] = &[
    "login", "signin", "logon", "auth", "oauth", "sso", "idp", "account", "accounts", "secure", "banking", "ebanking", "mail", "webmail", "pay", "payment", "payments", "paiement", "checkout", "billing",
    "wallet", "vault",
];

/// Un morceau de chemin qui annonce la même chose.
const PRIVATE_PATHS: &[&str] = &[
    "login", "log-in", "log_in", "signin", "sign-in", "sign_in", "signup", "sign-up", "sign_up", "register", "logon", "logout", "auth", "oauth", "oauth2", "sso", "saml", "2fa", "mfa", "otp", "password", "passwords",
    "reset-password", "forgot-password", "connexion", "se-connecter", "inscription", "mot-de-passe", "motdepasse", "identification", "checkout", "payment", "payments", "paiement", "pay", "billing", "cart",
    "basket", "panier", "commande", "wallet", "invoice", "invoices", "facture", "factures", "account", "my-account", "compte", "mon-compte", "espace-client", "inbox", "messages",
];

/// Cette page peut-elle entrer dans l'index ? Dans le doute, non.
pub fn allowed(url: &str, excluded: &[String]) -> bool {
    if !crate::sync::model::shareable(url) || url.len() > 2000 {
        return false;
    }
    let host = crate::store::host_of(url).to_ascii_lowercase();
    // (sans le port ; une adresse IPv6 garde ses deux-points entre crochets)
    let host = host.rsplit_once(':').filter(|(_, port)| port.bytes().all(|byte| byte.is_ascii_digit())).map_or(host.as_str(), |(host, _)| host);
    let host = host.trim_end_matches('.');
    if covers(excluded, host) {
        return false;
    }
    if local(host) {
        // Les essais servent leurs pages depuis ce PC.
        return crate::dev::var("VELA_RECALL_LOCAL").is_some_and(|value| value == "1") && !private_path(url);
    }
    let private = PRIVATE_SITES.iter().any(|site| under(host, site))
        || host.split('.').any(|label| PRIVATE_LABELS.contains(&label) || label.contains("bank") || label.contains("banque"));
    !private && !private_path(url) && !answers(host, url)
}

/// Une page de résultats d'un moteur de recherche : elle contient toujours les
/// mots cherchés, et passerait devant les vraies pages.
fn answers(host: &str, url: &str) -> bool {
    const ENGINES: &[&str] = &["google", "bing", "duckduckgo", "qwant", "ecosia", "brave", "startpage", "yahoo", "yandex", "kagi", "baidu"];
    let engine = host.rsplit('.').skip(1).take(2).any(|label| ENGINES.contains(&label));
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let path = rest.find(['/', '?']).map_or("", |at| &rest[at..]);
    engine && (["/search", "/sorry", "/sp/search", "/do/", "/s?", "/images/search"].iter().any(|start| path.starts_with(start)) || path.starts_with("/?q=") || path.starts_with("?q="))
}

fn private_path(url: &str) -> bool {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let path = rest.split_once('/').map_or("", |(_, path)| path);
    let path = path.split('?').next().unwrap_or_default().to_ascii_lowercase();
    path.split(['/', '#', '.']).any(|part| PRIVATE_PATHS.contains(&part))
}

fn under(host: &str, site: &str) -> bool {
    host.strip_suffix(site).is_some_and(|left| left.is_empty() || left.ends_with('.'))
}

fn covers(sites: &[String], host: &str) -> bool {
    sites.iter().any(|site| under(host, site))
}

/// Ce PC, le réseau de la maison ou de l'entreprise.
fn local(host: &str) -> bool {
    let bare = host.trim_start_matches('[').trim_end_matches(']');
    if let Ok(address) = bare.parse::<std::net::IpAddr>() {
        return match address {
            std::net::IpAddr::V4(ip) => ip.is_private() || ip.is_loopback() || ip.is_link_local() || ip.is_unspecified() || (ip.octets()[0] == 100 && ip.octets()[1] & 0xC0 == 64),
            std::net::IpAddr::V6(_) => true,
        };
    }
    !host.contains('.') || ["localhost", "local", "internal", "intranet", "lan", "home", "corp", "test", "arpa"].iter().any(|end| under(host, end))
}

/// Le site tapé dans les réglages, ramené à son nom : « https://www.exemple.fr/a »
/// devient « exemple.fr ».
pub fn clean_site(typed: &str) -> Option<String> {
    let typed = typed.trim().to_lowercase();
    let rest = typed.split_once("://").map_or(typed.as_str(), |(_, rest)| rest);
    let host = rest.split(['/', '?', '#', ':']).next().unwrap_or_default();
    let host = host.strip_prefix("www.").unwrap_or(host).trim_matches('.');
    let valid = host.contains('.') && host.len() <= 253 && host.chars().all(|c| c.is_alphanumeric() || matches!(c, '.' | '-'));
    valid.then(|| host.to_string())
}

#[cfg(test)]
pub fn test_file(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("vela-recall-{}-{name}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    let file = dir.join("recall.db");
    let _ = index::destroy(std::path::Path::new(&file));
    file
}
