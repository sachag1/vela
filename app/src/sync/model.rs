//! Ce que la synchronisation en direct décide, sans réseau ni fenêtre : ce
//! qu'un appareil publie et quand, ce qu'il garde des autres, combien de
//! temps il attend avant de se reconnecter. Tout se vérifie par des tests.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

/// Un onglet ouvert sur un appareil. Rien de la page elle-même : son adresse,
/// son titre et où l'on en est.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct OpenTab {
    pub id: u64,
    /// L'espace où il est rangé (son identifiant).
    #[serde(default)]
    pub space: String,
    pub url: String,
    #[serde(default)]
    pub title: String,
    /// Épinglé ou essentiel sur cet appareil.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub pinned: bool,
    /// La part de la page déjà défilée, de 0 à 1.
    #[serde(default)]
    pub scroll: f64,
    /// L'instant de la vidéo ou du son, en secondes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub time: Option<f64>,
}

/// Les onglets ouverts d'un appareil, dans l'ordre de sa barre latérale.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct OpenTabs {
    #[serde(default)]
    pub v: u32,
    #[serde(default)]
    pub tabs: Vec<OpenTab>,
    /// Celui qui est à l'écran.
    #[serde(default)]
    pub active: Option<u64>,
}

impl OpenTabs {
    /// Vrai si `other` a les mêmes onglets aux mêmes adresses : seules les
    /// positions (défilement, vidéo) diffèrent, ce qui peut attendre.
    fn same_structure(&self, other: &Self) -> bool {
        self.active == other.active
            && self.tabs.len() == other.tabs.len()
            && self.tabs.iter().zip(&other.tabs).all(|(a, b)| {
                a.id == b.id && a.url == b.url && a.title == b.title && a.space == b.space && a.pinned == b.pinned
            })
    }
}

/// Un appareil du compte.
#[derive(Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Device {
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub platform: String,
    #[serde(default)]
    pub last_seen: String,
    #[serde(default)]
    pub revoked_at: Option<String>,
}

/// Les onglets d'un autre appareil, tels que le service les garde.
#[derive(Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Remote {
    #[serde(rename = "device_id")]
    pub device: String,
    #[serde(default)]
    pub rev: u64,
    #[serde(default)]
    pub data: OpenTabs,
    #[serde(default)]
    pub updated_at: String,
}

// ---------------------------------------------------------------- envoi

/// Attendre qu'une série de changements soit finie avant de l'envoyer.
const SETTLE: u64 = 1_000;
/// Une position seule (défilement, vidéo qui avance) : pas plus d'un envoi
/// toutes les cinq secondes.
const POSITION_EVERY: u64 = 5_000;
/// Jamais plus de cinq secondes entre un changement et son envoi.
const AT_MOST: u64 = 5_000;

/// Ce que cet appareil doit encore envoyer. Il n'y a jamais de file : le
/// dernier état remplace celui qui attendait. Hors ligne, il attend ; au
/// retour, c'est lui qui part.
#[derive(Default)]
pub struct Outbox {
    sent: Option<OpenTabs>,
    pending: Option<OpenTabs>,
    /// Depuis quand quelque chose attend, quand l'envoyer, date du dernier
    /// envoi : en millisecondes.
    since: u64,
    due: u64,
    last: u64,
    rev: u64,
}

impl Outbox {
    /// L'état d'ici, à chaque fois qu'il a pu changer.
    pub fn offer(&mut self, tabs: OpenTabs, now: u64) {
        if self.pending.as_ref().or(self.sent.as_ref()) == Some(&tabs) {
            return;
        }
        if self.sent.as_ref() == Some(&tabs) {
            // Revenu à ce que le service a déjà.
            self.pending = None;
            return;
        }
        let known = self.pending.as_ref().or(self.sent.as_ref());
        let structural = known.is_none_or(|known| !known.same_structure(&tabs));
        let waiting = self.pending.is_some();
        if !waiting {
            self.since = now;
        }
        let wanted = if structural { now + SETTLE } else { (self.last + POSITION_EVERY).max(now + SETTLE) };
        self.due = if waiting && !structural { self.due.min(wanted) } else { wanted }.min(self.since + AT_MOST);
        self.pending = Some(tabs);
    }

    /// Ce qu'il est temps d'envoyer, avec son numéro de version.
    pub fn due(&self, now: u64) -> Option<(u64, &OpenTabs)> {
        let pending = self.pending.as_ref().filter(|_| now >= self.due)?;
        // (le numéro ne recule jamais, même si l'horloge le fait)
        Some((now.max(self.rev + 1), pending))
    }

    /// L'envoi de `tabs` sous le numéro `rev` a réussi.
    pub fn sent(&mut self, rev: u64, tabs: OpenTabs, now: u64) {
        self.rev = rev;
        self.last = now;
        if self.pending.as_ref() == Some(&tabs) {
            self.pending = None;
        }
        self.sent = Some(tabs);
    }

    /// L'envoi a échoué : réessayer dans `wait` millisecondes.
    pub fn retry(&mut self, now: u64, wait: u64) {
        self.due = now + wait;
    }

    /// Le service n'a plus rien de cet appareil (publication coupée, appareil
    /// retiré) : le prochain état sera à envoyer en entier.
    pub fn forget(&mut self) {
        if self.pending.is_none() {
            self.pending = self.sent.take();
            self.due = 0;
        }
        self.sent = None;
    }

    #[cfg(test)]
    pub fn waiting(&self) -> bool {
        self.pending.is_some()
    }
}

// ------------------------------------------------------------- réception

/// Les autres appareils du compte et leurs onglets.
#[derive(Default)]
pub struct Roster {
    devices: Vec<Device>,
    tabs: HashMap<String, Remote>,
}

impl Roster {
    /// La liste des appareils vient d'être relue. Les onglets d'un appareil
    /// qui n'y est plus (retiré, déconnecté) disparaissent avec lui.
    pub fn set_devices(&mut self, devices: Vec<Device>) -> bool {
        let devices: Vec<Device> = devices.into_iter().filter(|device| device.revoked_at.is_none()).collect();
        let before = self.tabs.len();
        self.tabs.retain(|id, _| devices.iter().any(|device| &device.id == id));
        let changed = before != self.tabs.len() || devices != self.devices;
        self.devices = devices;
        changed
    }

    /// Des onglets relus du service. `all` : c'est la liste entière, ce qui
    /// n'y est pas n'existe plus. Une version plus ancienne que celle déjà
    /// connue est ignorée (deux lectures peuvent se croiser).
    pub fn apply(&mut self, rows: Vec<Remote>, all: bool, me: &str) -> bool {
        let mut changed = false;
        if all {
            let before = self.tabs.len();
            self.tabs.retain(|id, _| rows.iter().any(|row| &row.device == id));
            changed = before != self.tabs.len();
        }
        for row in rows {
            if row.device == me {
                continue;
            }
            if self.tabs.get(&row.device).is_some_and(|known| known.rev >= row.rev) {
                continue;
            }
            self.tabs.insert(row.device.clone(), row);
            changed = true;
        }
        changed
    }

    /// Un appareil n'a plus d'onglets publiés.
    pub fn remove(&mut self, device: &str) -> bool {
        self.tabs.remove(device).is_some()
    }

    /// Faut-il relire les onglets de cet appareil, annoncés en version `rev` ?
    pub fn stale(&self, device: &str, rev: u64) -> bool {
        self.tabs.get(device).is_none_or(|known| known.rev < rev)
    }

    pub fn has(&self, device: &str) -> bool {
        self.devices.iter().any(|known| known.id == device)
    }

    pub fn devices(&self) -> &[Device] {
        &self.devices
    }

    pub fn tabs(&self) -> Vec<Remote> {
        self.tabs.values().cloned().collect()
    }

    pub fn clear(&mut self) {
        self.devices.clear();
        self.tabs.clear();
    }
}

// ------------------------------------------------- pages qui réécrivent leur adresse

/// L'adresse sans son fragment (`#...`) : un changement de fragment seul n'est
/// pas envoyé à lui seul.
pub fn without_fragment(url: &str) -> &str {
    url.split_once('#').map_or(url, |(head, _)| head)
}

/// Le rythme d'envoi de l'adresse d'un onglet. Tant qu'elle change plus vite
/// que l'intervalle, celui-ci double (d'une seconde à une minute) ; deux
/// minutes de calme le ramènent à une seconde.
#[derive(Debug, Clone)]
pub struct Pace {
    accepted: String,
    last_accept: u64,
    interval: u64,
    held: bool,
    last_activity: u64,
}

const PACE_FIRST: u64 = 1_000;
const PACE_LONGEST: u64 = 60_000;
const PACE_QUIET: u64 = 120_000;

impl Pace {
    pub fn new(url: &str) -> Self {
        Self { accepted: without_fragment(url).to_string(), last_accept: 0, interval: PACE_FIRST, held: false, last_activity: 0 }
    }

    /// L'adresse à compter pour l'envoi à l'instant `now` (en millisecondes) :
    /// la nouvelle si l'intervalle est écoulé, sinon la précédente.
    pub fn url(&mut self, current: &str, now: u64) -> &str {
        let key = without_fragment(current);
        if key == self.accepted {
            return &self.accepted;
        }
        if self.last_accept != 0 && now < self.last_accept + self.interval {
            self.held = true;
            self.last_activity = now;
            return &self.accepted;
        }
        if now >= self.last_activity + PACE_QUIET {
            self.interval = PACE_FIRST;
        } else if self.held {
            self.interval = (self.interval * 2).min(PACE_LONGEST);
        }
        self.held = false;
        self.last_accept = now;
        self.last_activity = now;
        self.accepted = key.to_string();
        &self.accepted
    }

    /// L'intervalle en cours, en millisecondes.
    pub fn interval(&self) -> u64 {
        self.interval
    }
}

// ---------------------------------------------------------- reconnexion

/// L'attente avant une nouvelle tentative : une seconde, puis le double à
/// chaque échec, jusqu'à une minute.
#[derive(Default)]
pub struct Backoff {
    failures: u32,
}

impl Backoff {
    /// En millisecondes. `spread` (0 à 255) décale un peu l'attente, pour que
    /// tous les appareils d'un compte ne reviennent pas au même instant.
    pub fn next(&mut self, spread: u8) -> u64 {
        let base = 1_000u64 << self.failures.min(6);
        self.failures += 1;
        let wait = base.min(60_000);
        wait + wait * u64::from(spread) / 1024
    }

    pub fn reset(&mut self) {
        self.failures = 0;
    }
}

// ------------------------------------------------- ce qui est partagé

/// Les types de données qu'on peut couper un par un.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
pub struct Kinds {
    pub spaces: bool,
    pub pinned: bool,
    pub tabs: bool,
    /// Ajoutés en 0.8 : un `sync.json` plus ancien les reçoit allumés.
    #[serde(default = "yes")]
    pub history: bool,
    #[serde(default = "yes")]
    pub bookmarks: bool,
    #[serde(default = "yes")]
    pub extensions: bool,
    #[serde(default = "yes")]
    pub settings: bool,
}

fn yes() -> bool {
    true
}

impl Default for Kinds {
    fn default() -> Self {
        Self { spaces: true, pinned: true, tabs: true, history: true, bookmarks: true, extensions: true, settings: true }
    }
}

/// Le document du compte tel qu'on l'envoie : pour un type coupé, on redit ce
/// que le compte contenait déjà (`base`), si bien que rien n'y change, ni
/// ajout ni retrait.
pub fn mask_outgoing(mut local: Value, base: Option<&Value>, kinds: Kinds) -> Value {
    for (key, on) in [("spaces", kinds.spaces), ("tabs", kinds.pinned)] {
        if !on {
            local[key] = base.map(|base| base[key].clone()).filter(Value::is_array).unwrap_or_else(|| Value::Array(Vec::new()));
        }
    }
    if !kinds.settings {
        local["settings"] = base.map(|base| base["settings"].clone()).filter(Value::is_object).unwrap_or_else(|| json!({}));
    }
    local
}

/// Le document reçu tel qu'on l'applique : pour un type coupé, on garde ce
/// qu'il y a ici (`local`).
pub fn mask_incoming(mut received: Value, local: &Value, kinds: Kinds) -> Value {
    for (key, on) in [("spaces", kinds.spaces), ("tabs", kinds.pinned)] {
        if !on {
            received[key] = local[key].clone();
        }
    }
    if !kinds.settings {
        received["settings"] = local["settings"].clone();
    }
    received
}

// ------------------------------------------------------------- reprise

/// Faut-il laisser le site reprendre la vidéo lui-même ? Netflix et les
/// services du même genre retiennent l'instant sur leur propre compte, et
/// leur lecteur supporte mal qu'on le déplace de l'extérieur.
pub fn site_resumes_itself(url: &str) -> bool {
    let host = host(url);
    ["netflix.com", "disneyplus.com", "primevideo.com", "max.com", "spotify.com"]
        .iter()
        .any(|site| host == *site || host.ends_with(&format!(".{site}")))
}

fn host(url: &str) -> String {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let host = host.rsplit_once('@').map_or(host, |(_, host)| host);
    host.split(':').next().unwrap_or_default().to_lowercase()
}

/// L'adresse à ouvrir pour reprendre une vidéo à `time` secondes. YouTube
/// sait démarrer à un instant donné par son adresse ; ailleurs elle ne
/// change pas, et c'est la page qu'on déplace une fois chargée.
pub fn resume_url(url: &str, time: Option<f64>) -> String {
    let Some(seconds) = time.filter(|time| *time >= 5.0).map(|time| time as u64) else {
        return url.to_string();
    };
    let host = host(url);
    let youtube = host == "youtu.be" || host == "youtube.com" || host.ends_with(".youtube.com");
    if !youtube || !(host == "youtu.be" || url.contains("/watch")) {
        return url.to_string();
    }
    let (address, fragment) = url.split_once('#').map_or((url, None), |(address, fragment)| (address, Some(fragment)));
    let (path, query) = address.split_once('?').map_or((address, ""), |(path, query)| (path, query));
    let mut parameters: Vec<String> = query
        .split('&')
        .filter(|parameter| !parameter.is_empty() && !parameter.starts_with("t=") && !parameter.starts_with("start="))
        .map(str::to_string)
        .collect();
    parameters.push(format!("t={seconds}s"));
    let mut out = format!("{path}?{}", parameters.join("&"));
    if let Some(fragment) = fragment {
        out.push('#');
        out.push_str(fragment);
    }
    out
}

/// Vrai pour une adresse qu'un autre appareil peut rouvrir : une page du web.
/// Les pages internes et les fichiers de cet ordinateur ne sortent pas d'ici.
pub fn shareable(url: &str) -> bool {
    (url.starts_with("https://") || url.starts_with("http://")) && !sensitive(url)
}

/// Les noms de paramètres (casse ignorée) qui portent un secret : l'adresse
/// qui les contient ne quitte jamais cet ordinateur.
const SECRET_NAMES: [&str; 20] = [
    "token", "access_token", "id_token", "refresh_token", "password", "passwd", "secret", "reset", "otp", "key", "api_key", "apikey", "signature", "sig",
    "session", "sid", "auth", "jwt", "magic", "invite",
];

/// Vrai pour une adresse qui donne un accès : `user:mot-de-passe@hote`, ou un
/// paramètre (dans la requête ou après le `#`) qui est un jeton, un mot de
/// passe, une clé, un code de connexion (`code` avec `state`)... Une telle page
/// reste ici : ni onglets ouverts, ni appareils, ni historique, ni favoris.
pub fn sensitive(url: &str) -> bool {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    if rest[..end].contains('@') {
        return true;
    }
    let (mut code, mut state) = (false, false);
    for part in rest[end..].split(['?', '#', '&', ';']) {
        let Some((name, value)) = part.split_once('=') else { continue };
        let name = name.trim_start_matches('/').to_ascii_lowercase();
        if name == "code" {
            code = true;
        } else if name == "state" {
            state = true;
        }
        if !value.is_empty() && (SECRET_NAMES.contains(&name.as_str()) || name.ends_with("_token") || name.ends_with("-token")) {
            return true;
        }
    }
    code && state
}

// --------------------------------------------------------------- dates

/// Une date du service (« 2026-12-11T09:30:00.123+00:00 ») en secondes Unix.
pub fn seconds(date: &str) -> Option<u64> {
    let number = |range: std::ops::Range<usize>| date.get(range)?.parse::<i64>().ok();
    let (year, month, day) = (number(0..4)?, number(5..7)?, number(8..10)?);
    let (hour, minute, second) = (number(11..13)?, number(14..16)?, number(17..19)?);
    // Le décalage horaire, s'il n'est pas nul.
    let zone = date.get(19..).unwrap_or_default();
    let offset = zone.rfind(['+', '-']).map_or(0, |at| {
        let sign = if zone[at..].starts_with('-') { -1 } else { 1 };
        let digits: String = zone[at + 1..].chars().filter(char::is_ascii_digit).collect();
        let hours = digits.get(0..2).and_then(|hours| hours.parse::<i64>().ok()).unwrap_or(0);
        let minutes = digits.get(2..4).and_then(|minutes| minutes.parse::<i64>().ok()).unwrap_or(0);
        sign * (hours * 3600 + minutes * 60)
    });
    // Jours depuis 1970 (calendrier grégorien, années commençant en mars).
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let of_era = year.rem_euclid(400);
    let of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    let days = era * 146_097 + of_era * 365 + of_era / 4 - of_era / 100 + of_year - 719_468;
    u64::try_from(days * 86_400 + hour * 3600 + minute * 60 + second - offset).ok()
}

/// Un identifiant d'appareil tiré au hasard, de la forme d'un UUID.
pub fn device_id(random: &[u8]) -> String {
    let mut bytes = [0u8; 16];
    for (to, from) in bytes.iter_mut().zip(random) {
        *to = *from;
    }
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let hex: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
    format!("{}-{}-{}-{}-{}", &hex[0..8], &hex[8..12], &hex[12..16], &hex[16..20], &hex[20..32])
}

#[cfg(test)]
mod tests {
    #[test]
    fn pace_slows_down_a_page_that_keeps_rewriting_its_address() {
        let mut pace = super::Pace::new("https://a.test/");
        let mut accepted = 0;
        let mut previous = String::from("https://a.test/");
        // une réécriture toutes les 500 ms pendant 5 minutes
        for step in 1..=600u64 {
            let now = 1 + step * 500;
            let url = format!("https://a.test/?n={step}");
            let seen = pace.url(&url, now).to_string();
            if seen != previous {
                accepted += 1;
                previous = seen;
            }
        }
        assert!(accepted < 25, "{accepted} envois");
        assert_eq!(pace.interval(), 60_000);
        // deux minutes de calme : on repart d'une seconde
        let mut now = 1 + 600 * 500 + 130_000;
        assert_eq!(pace.url("https://a.test/?n=601", now), "https://a.test/?n=601");
        now += 500;
        pace.url("https://a.test/?n=602", now);
        assert_eq!(pace.interval(), 1_000);
    }

    #[test]
    fn pace_ignores_a_fragment_alone() {
        let mut pace = super::Pace::new("https://a.test/p");
        assert_eq!(pace.url("https://a.test/p#top", 10), "https://a.test/p");
        assert_eq!(pace.url("https://a.test/p#x", 20), "https://a.test/p");
        assert_eq!(pace.url("https://a.test/q#x", 30), "https://a.test/q");
    }

    use super::*;

    #[test]
    fn sensitive_addresses_stay_here() {
        let cases = [
            ("https://example.com/", false),
            ("https://example.com/page?id=3&q=rust", false),
            ("https://example.com/#section-2", false),
            ("https://example.com/?code=abc", false),
            ("https://example.com/cb?code=abc&state=xyz", true),
            ("https://example.com/cb#code=abc&state=xyz", true),
            ("https://user:pass@example.com/", true),
            ("https://user@example.com/", true),
            ("https://example.com/a?token=1", true),
            ("https://example.com/a?TOKEN=1", true),
            ("https://example.com/a#access_token=zz&type=bearer", true),
            ("https://example.com/a?refresh_token=1", true),
            ("https://example.com/a?csrf-token=1", true),
            ("https://example.com/a?x=1&password=hunter2", true),
            ("https://example.com/a?passwd=1", true),
            ("https://example.com/a?secret=1", true),
            ("https://example.com/reset?reset=1", true),
            ("https://example.com/a?otp=123456", true),
            ("https://example.com/a?key=AIza", true),
            ("https://example.com/a?signature=1&sig=2", true),
            ("https://example.com/a?session=1", true),
            ("https://example.com/a?sid=1", true),
            ("https://example.com/a?auth=1", true),
            ("https://example.com/a?jwt=eyJ", true),
            ("https://example.com/a?magic=1", true),
            ("https://example.com/a?invite=1", true),
            ("https://example.com/a?tokens=1", false),
            ("https://example.com/a?keyword=1", false),
            ("https://example.com/#/route?token=1", true),
            ("https://example.com/a?token=", false),
            ("https://example.com/user@home", false),
        ];
        for (url, expected) in cases {
            assert_eq!(sensitive(url), expected, "{url}");
            if expected {
                assert!(!shareable(url), "{url}");
            }
        }
    }
    use serde_json::json;

    fn tab(id: u64, url: &str) -> OpenTab {
        OpenTab { id, url: url.to_string(), ..OpenTab::default() }
    }

    fn tabs(list: &[OpenTab]) -> OpenTabs {
        OpenTabs { v: 1, tabs: list.to_vec(), active: list.first().map(|tab| tab.id) }
    }

    fn remote(device: &str, rev: u64, list: &[OpenTab]) -> Remote {
        Remote { device: device.to_string(), rev, data: tabs(list), updated_at: String::new() }
    }

    fn device(id: &str) -> Device {
        Device { id: id.to_string(), ..Device::default() }
    }

    #[test]
    fn a_burst_of_changes_is_sent_once_when_it_settles() {
        let mut outbox = Outbox::default();
        outbox.offer(tabs(&[tab(1, "https://a.example/")]), 0);
        outbox.offer(tabs(&[tab(1, "https://a.example/"), tab(2, "https://b.example/")]), 400);
        assert!(outbox.due(1_000).is_none(), "the second change restarts the wait");
        let (rev, last) = outbox.due(1_400).map(|(rev, tabs)| (rev, tabs.clone())).unwrap();
        assert_eq!(last.tabs.len(), 2);
        outbox.sent(rev, last, 1_400);
        assert!(!outbox.waiting());
        assert!(outbox.due(10_000).is_none());
    }

    #[test]
    fn changes_that_never_settle_still_leave_within_five_seconds() {
        let mut outbox = Outbox::default();
        for step in 0..20u64 {
            outbox.offer(tabs(&[tab(step, "https://a.example/")]), step * 500);
        }
        assert!(outbox.due(5_000).is_some());
    }

    #[test]
    fn a_position_alone_waits_five_seconds_after_the_last_send() {
        let mut outbox = Outbox::default();
        let first = tabs(&[tab(1, "https://a.example/")]);
        outbox.offer(first.clone(), 0);
        outbox.sent(1_000, first.clone(), 1_000);
        let mut scrolled = first.clone();
        scrolled.tabs[0].scroll = 0.5;
        outbox.offer(scrolled.clone(), 2_000);
        assert!(outbox.due(3_500).is_none());
        assert!(outbox.due(6_000).is_some());
        // Un vrai changement entre-temps part sans attendre la position.
        let mut more = scrolled.clone();
        more.tabs.push(tab(2, "https://b.example/"));
        outbox.offer(more, 2_500);
        assert!(outbox.due(3_500).is_some());
    }

    #[test]
    fn offline_keeps_only_the_latest_state_and_versions_never_go_back() {
        let mut outbox = Outbox::default();
        let first = tabs(&[tab(1, "https://a.example/")]);
        outbox.offer(first.clone(), 0);
        outbox.sent(50_000, first.clone(), 1_000);
        // Hors ligne : trois états se succèdent, l'envoi échoue.
        outbox.offer(tabs(&[tab(2, "https://b.example/")]), 2_000);
        outbox.retry(3_000, 4_000);
        assert!(outbox.due(6_000).is_none());
        outbox.offer(tabs(&[tab(3, "https://c.example/")]), 6_500);
        let (rev, latest) = outbox.due(9_000).map(|(rev, tabs)| (rev, tabs.clone())).unwrap();
        assert_eq!(latest.tabs[0].id, 3);
        assert!(rev > 50_000, "the clock went back, the version did not");
        // Revenir à ce que le service a déjà : plus rien à envoyer.
        outbox.offer(first, 9_500);
        assert!(!outbox.waiting());
    }

    #[test]
    fn forgetting_resends_everything() {
        let mut outbox = Outbox::default();
        let first = tabs(&[tab(1, "https://a.example/")]);
        outbox.offer(first.clone(), 0);
        outbox.sent(1, first.clone(), 1_000);
        outbox.forget();
        assert_eq!(outbox.due(1_000).map(|(_, tabs)| tabs.clone()), Some(first));
    }

    #[test]
    fn older_versions_and_own_rows_are_ignored() {
        let mut roster = Roster::default();
        roster.set_devices(vec![device("me"), device("laptop")]);
        assert!(roster.apply(vec![remote("laptop", 5, &[tab(1, "https://a.example/")]), remote("me", 9, &[])], true, "me"));
        assert_eq!(roster.tabs().len(), 1);
        assert!(!roster.apply(vec![remote("laptop", 4, &[])], false, "me"), "a late answer never wins");
        assert!(!roster.stale("laptop", 5));
        assert!(roster.stale("laptop", 6));
        assert!(roster.apply(vec![remote("laptop", 6, &[])], false, "me"));
        assert!(roster.tabs()[0].data.tabs.is_empty());
    }

    #[test]
    fn a_full_read_drops_what_is_gone_and_a_removed_device_takes_its_tabs() {
        let mut roster = Roster::default();
        roster.set_devices(vec![device("laptop"), device("desk")]);
        roster.apply(vec![remote("laptop", 1, &[]), remote("desk", 1, &[])], true, "me");
        assert!(roster.apply(vec![remote("desk", 1, &[])], true, "me"));
        assert_eq!(roster.tabs().len(), 1);
        let mut removed = device("desk");
        removed.revoked_at = Some("2026-12-11T10:00:00+00:00".to_string());
        assert!(roster.set_devices(vec![device("laptop"), removed]));
        assert!(roster.tabs().is_empty());
        assert!(!roster.has("desk"));
    }

    #[test]
    fn backoff_doubles_up_to_a_minute_and_resets() {
        let mut backoff = Backoff::default();
        let waits: Vec<u64> = (0..9).map(|_| backoff.next(0)).collect();
        assert_eq!(waits, [1_000, 2_000, 4_000, 8_000, 16_000, 32_000, 60_000, 60_000, 60_000]);
        assert!(backoff.next(255) < 75_000);
        backoff.reset();
        assert_eq!(backoff.next(0), 1_000);
    }

    #[test]
    fn a_kind_turned_off_neither_leaves_nor_arrives() {
        let local = json!({ "spaces": [{ "id": "here" }], "tabs": [{ "url": "https://mine.example/" }], "settings": { "theme": "dark" } });
        let base = json!({ "spaces": [{ "id": "account" }], "tabs": [] });
        let kinds = Kinds { spaces: false, ..Kinds::default() };
        let sent = mask_outgoing(local.clone(), Some(&base), kinds);
        assert_eq!(sent["spaces"], base["spaces"], "the account keeps its spaces");
        assert_eq!(sent["tabs"], local["tabs"]);
        assert_eq!(mask_outgoing(local.clone(), None, kinds)["spaces"], json!([]));
        let received = json!({ "spaces": [{ "id": "account" }, { "id": "other" }], "tabs": [], "settings": { "theme": "light" } });
        let applied = mask_incoming(received, &local, kinds);
        assert_eq!(applied["spaces"], local["spaces"]);
        assert_eq!(applied["tabs"], json!([]));
        assert_eq!(applied["settings"]["theme"], "light");
    }

    #[test]
    fn settings_off_keeps_the_accounts_settings_and_an_old_file_has_every_type_on() {
        let local = json!({ "settings": { "theme": "dark" } });
        let base = json!({ "settings": { "theme": "light", "future": 1 } });
        let kinds = Kinds { settings: false, ..Kinds::default() };
        assert_eq!(mask_outgoing(local.clone(), Some(&base), kinds)["settings"], base["settings"]);
        assert_eq!(mask_incoming(base.clone(), &local, kinds)["settings"], local["settings"]);
        // Un fichier de 0.7 : les nouveaux types sont allumés, un type coupé le reste.
        let old: Kinds = serde_json::from_str(r#"{"spaces":true,"pinned":true,"tabs":false}"#).unwrap();
        assert!(!old.tabs && old.history && old.bookmarks && old.extensions && old.settings);
    }

    #[test]
    fn youtube_resumes_by_its_address_and_other_sites_keep_theirs() {
        assert_eq!(resume_url("https://www.youtube.com/watch?v=abc&t=12s", Some(754.6)), "https://www.youtube.com/watch?v=abc&t=754s");
        assert_eq!(resume_url("https://youtu.be/abc", Some(90.0)), "https://youtu.be/abc?t=90s");
        assert_eq!(resume_url("https://www.youtube.com/watch?v=abc#top", Some(90.0)), "https://www.youtube.com/watch?v=abc&t=90s#top");
        assert_eq!(resume_url("https://www.youtube.com/watch?v=abc", Some(2.0)), "https://www.youtube.com/watch?v=abc");
        assert_eq!(resume_url("https://www.youtube.com/feed/subscriptions", Some(90.0)), "https://www.youtube.com/feed/subscriptions");
        assert_eq!(resume_url("https://vimeo.com/1?x=1", Some(90.0)), "https://vimeo.com/1?x=1");
        assert!(site_resumes_itself("https://www.netflix.com/watch/80100172?trackId=1"));
        assert!(!site_resumes_itself("https://notnetflix.com/"));
    }

    #[test]
    fn only_web_pages_are_shared() {
        assert!(shareable("https://example.com/"));
        assert!(!shareable("file:///C:/Users/me/notes.pdf"));
        assert!(!shareable("vela://settings"));
        assert!(!shareable("about:blank"));
    }

    #[test]
    fn dates_and_identifiers() {
        assert_eq!(seconds("1970-01-01T00:00:00+00:00"), Some(0));
        assert_eq!(seconds("2026-12-11T09:30:00.123456+00:00"), Some(1_796_981_400));
        assert_eq!(seconds("2026-12-11T11:30:00+02:00"), Some(1_796_981_400));
        assert_eq!(seconds("2024-02-29T00:00:00Z"), Some(1_709_164_800));
        assert_eq!(seconds("soon"), None);
        let id = device_id(&[0xff; 16]);
        assert_eq!(id, "ffffffff-ffff-4fff-bfff-ffffffffffff");
    }

    #[test]
    fn rows_from_the_service_are_read_leniently() {
        let row: Remote = serde_json::from_value(json!({
            "device_id": "laptop", "rev": 7, "updated_at": "2026-12-11T09:30:00+00:00",
            "data": { "v": 1, "active": 2, "tabs": [{ "id": 2, "url": "https://a.example/", "time": 41.0, "later": true }] },
        }))
        .unwrap();
        assert_eq!(row.data.tabs[0].time, Some(41.0));
        assert_eq!(row.data.tabs[0].scroll, 0.0);
        let sent = serde_json::to_value(tab(1, "https://a.example/")).unwrap();
        assert!(sent.get("time").is_none() && sent.get("pinned").is_none());
    }
}
