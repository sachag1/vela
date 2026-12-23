//! Ce que Vela garde sur le disque : la session (espaces et onglets),
//! l'historique et les favoris. Tout est dans `%LOCALAPPDATA%\Vela`
//! (`VELA_DATA_DIR` pour un autre dossier, par exemple pendant les essais).

use std::{
    borrow::Cow,
    collections::{HashMap, HashSet},
    fmt::Write as _,
    fs,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize};
use vela_shell::trace::mark;

use crate::safe;

pub fn data_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("VELA_DATA_DIR") {
        return PathBuf::from(dir);
    }
    std::env::var_os("LOCALAPPDATA")
        .map_or_else(std::env::temp_dir, PathBuf::from)
        .join("Vela")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// Toujours là, dans tous les espaces, en tuile.
    Essential,
    Pinned,
    Normal,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SavedTab {
    pub id: u64,
    #[serde(default)]
    pub space: String,
    pub kind: Kind,
    pub title: String,
    pub url: String,
    /// Où un onglet épinglé revient quand on le ferme.
    #[serde(default)]
    pub home: String,
    #[serde(default)]
    pub icon: Option<String>,
    /// Son identité d'un ordinateur à l'autre (16 hexadécimaux), vide tant qu'elle
    /// n'a pas été tirée.
    #[serde(default)]
    pub uid: String,
    /// Le nom choisi par l'utilisateur (vide : le titre de la page). Suit l'onglet d'un ordinateur à l'autre.
    #[serde(default)]
    pub name: String,
    /// Le dossier où il range (vide : aucun). Partagé, comme le nom.
    #[serde(default)]
    pub folder: String,
}

/// Un dossier d'onglets : un seul niveau, dans un espace, pour des onglets
/// épinglés ou ordinaires (jamais les deux).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SavedFolder {
    pub id: String,
    #[serde(default)]
    pub space: String,
    pub kind: Kind,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub collapsed: bool,
    /// Sa couleur (`settings::SPACE_COLORS`) et son glyphe, vides : ceux d'un dossier ordinaire.
    #[serde(default)]
    pub color: String,
    #[serde(default)]
    pub icon: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SavedSpace {
    pub id: String,
    pub name: String,
    /// Le glyphe de l'espace dans la barre latérale (vide : celui de son rang).
    #[serde(default)]
    pub icon: String,
    /// Sa couleur (`settings::SPACE_COLORS`), vide : celle du thème.
    #[serde(default)]
    pub color: String,
    /// Ses onglets épinglés repliés sous son nom, dans la barre latérale.
    #[serde(default)]
    pub folded: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Session {
    #[serde(default)]
    pub spaces: Vec<SavedSpace>,
    #[serde(default)]
    pub current_space: usize,
    #[serde(default)]
    pub tabs: Vec<SavedTab>,
    #[serde(default)]
    pub active: Option<u64>,
    #[serde(default)]
    pub next_id: u64,
    #[serde(default)]
    pub sidebar_docked: bool,
    #[serde(default)]
    pub folders: Vec<SavedFolder>,
    /// Les deux onglets affichés côte à côte, et la part de celui de gauche
    /// (0 : la moitié). Gardés ici seulement : ni synchronisés, ni en privé.
    #[serde(default)]
    pub split: Option<[u64; 2]>,
    #[serde(default)]
    pub split_ratio: f32,
}

impl Session {
    pub fn load() -> Self {
        let mut session: Session = safe::read(&data_dir().join("session.json")).0.unwrap_or_default();
        session.settle();
        let highest = session.tabs.iter().map(|tab| tab.id).max().unwrap_or(0);
        session.next_id = session.next_id.max(highest + 1);
        session
    }

    /// Toujours au moins un espace : une première installation n'en a qu'un,
    /// les autres s'ajoutent à la main.
    fn settle(&mut self) {
        if self.spaces.is_empty() {
            self.spaces.push(SavedSpace {
                id: "vela".into(),
                name: "Vela".into(),
                icon: String::new(),
                color: String::new(),
                folded: false,
            });
        }
        self.current_space = self.current_space.min(self.spaces.len() - 1);
    }

    pub fn save(&self) {
        if let Ok(json) = serde_json::to_vec_pretty(self) {
            safe::keep(data_dir().join("session.json"), json);
        }
    }
}

#[cfg(test)]
mod space_tests {
    use super::*;

    #[test]
    fn an_old_session_without_icons_still_loads() {
        let old = r#"{"spaces":[{"id":"vela","name":"Vela"}],"tabs":[]}"#;
        let session: Session = serde_json::from_str(old).unwrap();
        assert_eq!(session.spaces[0].icon, "");
    }
}

pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}

#[derive(Clone, Debug)]
pub struct Visit {
    pub url: String,
    pub title: String,
    pub visits: u32,
    pub last: u64,
    pub bookmark: bool,
    /// Adresse et titre en minuscules, pour chercher.
    haystack: String,
}

impl Visit {
    fn new(url: String, title: String, visits: u32, last: u64, bookmark: bool) -> Self {
        let haystack = format!("{} {}", url.to_lowercase(), title.to_lowercase());
        Self {
            url,
            title,
            visits,
            last,
            bookmark,
            haystack,
        }
    }

    /// Fréquence et fraîcheur : chaque visite compte, et son poids est divisé
    /// par deux tous les 14 jours (le classement d'Orbit).
    fn score(&self, now: u64) -> f32 {
        let age_days = now.saturating_sub(self.last) as f32 / 86_400.0;
        let fresh = 0.5f32.powf(age_days / 14.0);
        (1.0 + self.visits as f32).ln() * (0.15 + fresh) + if self.bookmark { 1.5 } else { 0.0 }
    }
}

/// L'historique et les favoris, en mémoire.
#[derive(Default)]
pub struct History {
    visits: Vec<Visit>,
    by_url: HashMap<String, usize>,
    dirty: bool,
    /// Les pages changées ici et pas encore envoyées au compte.
    pending: HashSet<String>,
    /// Combien en contenait le fichier `history-pending.txt` la dernière fois.
    pending_saved: usize,
    /// Les pages oubliées ici, pas encore annoncées au compte : (instant du
    /// clic, adresse). Gardées sur le disque tant que le compte ne les a pas reçues.
    forgets: Vec<(u64, String)>,
    forgets_dirty: bool,
    /// Le fichier n'est pas encore lu : rien ne doit être écrit par-dessus.
    waiting: bool,
    /// Le fichier n'a pas pu être lu (tenu par un autre programme).
    unreadable: bool,
    /// Le dernier fichier lu était abîmé ; puis, celui des favoris.
    damaged: bool,
    /// Un favori a été retiré : l'original abîmé, qui l'a encore, doit partir.
    mark_removed: bool,
    /// L'historique de ce PC (pas un provisoire, ni celui d'un essai) : ce qui
    /// en sort quitte aussi l'index du texte des pages (`recall`).
    indexed: bool,
    /// Change à chaque modification de ce qu'on voit (le panneau d'historique
    /// ne recalcule sa liste que si ce nombre a bougé).
    generation: u64,
}

impl History {
    /// Lit `history.tsv` et `bookmarks.tsv`. Appelé hors du fil de l'interface.
    pub fn load() -> Self {
        let mut history = History { indexed: true, ..History::default() };
        let dir = data_dir();
        safe::flush();
        {
            let text = history.text(&dir.join("history.tsv"));
            for line in text.lines() {
                let mut fields = line.splitn(4, '\t');
                let (Some(last), Some(visits), Some(url)) =
                    (fields.next(), fields.next(), fields.next())
                else {
                    continue;
                };
                let title = fields.next().unwrap_or("").to_string();
                history.insert(Visit::new(
                    url.to_string(),
                    title,
                    visits.parse().unwrap_or(1),
                    last.parse().unwrap_or(0),
                    false,
                ));
            }
        }
        {
            history.damaged = false;
            let text = history.text(&dir.join("bookmarks.tsv"));
            for line in text.lines() {
                let mut fields = line.splitn(2, '\t');
                let Some(url) = fields.next() else { continue };
                let title = fields.next().unwrap_or("").to_string();
                match history.by_url.get(url) {
                    Some(&index) => {
                        history.visits[index].bookmark = true;
                        // (le nom gardé avec le favori l'emporte sur le titre de la page)
                        history.rename_bookmark(url, &title);
                    }
                    None => history.insert(Visit::new(url.to_string(), title, 1, 0, true)),
                }
            }
        }
        // Les pages pas encore envoyées au compte quand l'application s'est fermée.
        if let Ok(text) = fs::read_to_string(dir.join("history-pending.txt")) {
            for url in text.lines() {
                if history.by_url.contains_key(url) {
                    history.pending.insert(url.to_string());
                }
            }
        }
        history.pending_saved = history.pending.len();
        // Les oublis pas encore annoncés au compte.
        if let Ok(text) = fs::read_to_string(dir.join("history-forget.txt")) {
            for line in text.lines() {
                if let Some((at, url)) = line.split_once('\t') {
                    if let Ok(at) = at.parse() {
                        history.forgets.push((at, url.to_string()));
                    }
                }
            }
        }
        history.dirty = false;
        history
    }

    /// Le texte d'un de ces fichiers. Abîmé (une coupure de courant y laisse
    /// des zéros), ses lignes saines sont reprises et l'original est gardé à
    /// côté. Tenu par un autre programme, il n'est pas écrasé : rien ne
    /// s'écrira avant le prochain démarrage.
    fn text(&mut self, file: &Path) -> String {
        let bytes = match safe::contents(file) {
            Ok(bytes) => bytes.unwrap_or_default(),
            Err(error) => {
                mark(&format!("ECHEC lecture {} : {error}", file.display()));
                self.waiting = true;
                self.unreadable = true;
                return String::new();
            }
        };
        let (text, damaged) = match String::from_utf8(bytes) {
            Ok(text) => {
                let damaged = text.contains('\0');
                (text, damaged)
            }
            Err(error) => (String::from_utf8_lossy(error.as_bytes()).into_owned(), true),
        };
        if damaged {
            self.damaged = true;
            mark(&format!("{} abîmé : lignes saines reprises", file.display()));
            let _ = fs::copy(file, file.with_extension("tsv.bad"));
        }
        text.replace('\0', "")
    }

    /// Vrai si un fichier n'a pas pu être lu : rien ne sera enregistré avant
    /// le prochain démarrage.
    pub fn unreadable(&self) -> bool {
        self.unreadable
    }

    /// Vrai si la liste des favoris était abîmée : il peut en manquer.
    pub fn marks_damaged(&self) -> bool {
        self.damaged
    }

    /// L'historique provisoire du démarrage, le temps de lire le fichier.
    pub fn waiting() -> Self {
        History { waiting: true, ..History::default() }
    }

    /// Reprend ce qui a été visité ou mis en favori pendant la lecture du fichier.
    pub fn absorb(&mut self, early: History) {
        for visit in early.visits {
            self.record(&visit.url, &visit.title, false);
            if visit.bookmark {
                self.set_bookmark(&visit.url, &visit.title, true);
            }
        }
    }

    fn touch(&mut self) {
        self.dirty = true;
        self.generation += 1;
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    fn insert(&mut self, visit: Visit) {
        match self.by_url.get(&visit.url) {
            Some(&index) => {
                let known = &mut self.visits[index];
                known.visits += visit.visits;
                known.last = known.last.max(visit.last);
            }
            None => {
                self.by_url.insert(visit.url.clone(), self.visits.len());
                self.visits.push(visit);
            }
        }
    }

    /// Combien de pages.
    pub fn size(&self) -> usize {
        self.visits.len()
    }

    /// Ajoute ce qui vient d'un autre navigateur.
    pub fn import(&mut self, history: Vec<(String, String, u32, u64)>, bookmarks: Vec<(String, String)>) {
        for (url, title, visits, last) in history {
            if !self.by_url.contains_key(&url) {
                self.insert(Visit::new(url, title, visits, last, false));
            }
        }
        for (url, title) in bookmarks {
            match self.by_url.get(&url) {
                Some(&index) => self.visits[index].bookmark = true,
                // (une date : sans elle, un favori ne serait pas gardé sur le disque)
                None => self.insert(Visit::new(url, title, 1, now(), true)),
            }
        }
        self.touch();
    }

    /// Une page de l'historique du compte : on garde le plus grand nombre de
    /// visites et la visite la plus récente ; un titre vide ne remplace pas
    /// celui d'ici. Rend vrai si cette page est nouvelle ici.
    pub fn merge_remote(&mut self, url: &str, title: &str, visits: u32, last: u64) -> bool {
        // (une adresse qui donne un accès n'entre pas ici, même venue du compte)
        if !crate::sync::model::shareable(url) || url.len() > 2000 {
            return false;
        }
        // Une page qu'on vient de retirer d'ici, et que le compte a encore :
        // elle ne revient pas (sauf si elle a été visitée après le clic).
        if self.forgets.iter().any(|(at, known)| known == url && last <= *at) {
            return false;
        }
        match self.by_url.get(url) {
            Some(&index) => {
                let known = &mut self.visits[index];
                // Ce qu'on a de plus que le compte lui sera renvoyé.
                if known.visits > visits || known.last > last {
                    self.pending.insert(url.to_string());
                }
                let title_changed = !title.is_empty() && (known.title.is_empty() || last >= known.last) && title != known.title;
                if title_changed {
                    known.title = title.to_string();
                    known.haystack = format!("{} {}", url.to_lowercase(), title.to_lowercase());
                }
                let changed = known.visits < visits || known.last < last;
                known.visits = known.visits.max(visits);
                known.last = known.last.max(last);
                if changed || title_changed {
                    self.touch();
                }
                false
            }
            None => {
                self.insert(Visit::new(url.to_string(), title.to_string(), visits.max(1), last, false));
                self.touch();
                true
            }
        }
    }

    /// Ce qui a changé ici depuis le dernier envoi, par lots : (adresse,
    /// titre, visites, dernière visite).
    pub fn take_pending(&mut self, max: usize) -> Vec<(String, String, u32, u64)> {
        let urls: Vec<String> = self.pending.iter().take(max).cloned().collect();
        let mut rows = Vec::new();
        for url in urls {
            self.pending.remove(&url);
            if let Some(&index) = self.by_url.get(&url) {
                let visit = &self.visits[index];
                if visit.last > 0 && crate::sync::model::shareable(&visit.url) {
                    rows.push((visit.url.clone(), visit.title.clone(), visit.visits, visit.last));
                }
            }
        }
        rows
    }

    /// Un lot qui n'est pas parti : à renvoyer.
    pub fn requeue(&mut self, rows: &[(String, String, u32, u64)]) {
        // (une page retirée entre-temps ne repart pas)
        let known = |url: &String| self.by_url.get(url).is_some_and(|&index| self.visits[index].last > 0);
        let again: Vec<String> = rows.iter().map(|row| row.0.clone()).filter(known).collect();
        self.pending.extend(again);
    }

    pub fn has_pending(&self) -> bool {
        !self.pending.is_empty()
    }

    /// Les `max` pages les plus récentes (première synchronisation).
    pub fn recent(&self, max: usize) -> Vec<(String, String, u32, u64)> {
        let mut rows: Vec<&Visit> = self.visits.iter().filter(|visit| visit.last > 0 && visit.url.len() <= 2000 && crate::sync::model::shareable(&visit.url)).collect();
        rows.sort_by_key(|visit| std::cmp::Reverse(visit.last));
        rows.into_iter().take(max).map(|visit| (visit.url.clone(), visit.title.clone(), visit.visits, visit.last)).collect()
    }

    /// L'historique a été effacé sur un autre ordinateur à cette date : les
    /// pages d'avant disparaissent d'ici aussi (les favoris restent).
    pub fn clear_before(&mut self, cleared: u64) {
        let before = self.visits.len();
        if self.indexed {
            let gone = self.visits.iter().filter(|visit| visit.last > 0 && visit.last < cleared);
            crate::recall::forget(gone.map(|visit| visit.url.clone()).collect());
        }
        self.visits.retain(|visit| visit.bookmark || visit.last >= cleared);
        // (un favori d'avant reste, mais n'est plus une page visitée)
        for visit in self.visits.iter_mut().filter(|visit| visit.last < cleared) {
            visit.visits = 1;
            visit.last = 0;
        }
        if self.visits.len() != before {
            self.by_url = self.visits.iter().enumerate().map(|(index, visit)| (visit.url.clone(), index)).collect();
            self.pending.retain(|url| self.by_url.contains_key(url));
            self.touch();
        }
    }

    /// Les favoris : (adresse, titre).
    /// Les favoris, les plus récemment visités d'abord.
    pub fn bookmarks_recent(&self) -> Vec<(String, String)> {
        let mut found: Vec<&Visit> = self.visits.iter().filter(|visit| visit.bookmark).collect();
        found.sort_by_key(|visit| std::cmp::Reverse(visit.last));
        found.into_iter().map(|visit| (visit.url.clone(), visit.title.clone())).collect()
    }

    pub fn bookmarks(&self) -> Vec<(String, String)> {
        self.visits.iter().filter(|visit| visit.bookmark).map(|visit| (visit.url.clone(), visit.title.clone())).collect()
    }

    /// Cette page est-elle un favori ?
    pub fn is_bookmark(&self, url: &str) -> bool {
        self.by_url.get(url).is_some_and(|&index| self.visits[index].bookmark)
    }

    /// Change le nom d'un favori (jamais celui d'une page qui n'en est pas un).
    /// Rend vrai si le nom a changé.
    pub fn rename_bookmark(&mut self, url: &str, title: &str) -> bool {
        let title: String = title.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(200).collect();
        let Some(&index) = self.by_url.get(url) else { return false };
        let visit = &mut self.visits[index];
        if !visit.bookmark || title.is_empty() || visit.title == title {
            return false;
        }
        visit.haystack = format!("{} {}", visit.url.to_lowercase(), title.to_lowercase());
        visit.title = title;
        self.touch();
        true
    }

    /// Met ou retire un favori (la page est créée, sans visite, si besoin).
    pub fn set_bookmark(&mut self, url: &str, title: &str, on: bool) {
        self.mark_removed |= !on;
        match self.by_url.get(url) {
            Some(&index) => self.visits[index].bookmark = on,
            None if on => self.insert(Visit::new(url.to_string(), title.to_string(), 1, 0, true)),
            None => {}
        }
        self.touch();
    }

    /// Oublie tout l'historique, sur le disque aussi (sauf les favoris).
    pub fn clear(&mut self) {
        // (les favoris restent : ils ne sont pas de l'historique)
        self.visits.retain(|visit| visit.bookmark);
        for visit in &mut self.visits {
            visit.visits = 1;
            visit.last = 0;
        }
        self.by_url = self.visits.iter().enumerate().map(|(index, visit)| (visit.url.clone(), index)).collect();
        self.pending.clear();
        // (l'effacement du compte couvre aussi ce qui attendait d'être oublié)
        self.forgets.clear();
        self.forgets_dirty = false;
        // (par le fil d'écriture : une écriture encore en route ne ramène rien)
        for name in ["history-forget.txt", "history-pending.txt", "history.tsv", "history.tsv.bad"] {
            safe::remove(data_dir().join(name));
        }
        safe::flush();
        self.pending_saved = 0;
        self.dirty = false;
        self.generation += 1;
        if self.indexed {
            crate::recall::clear();
        }
    }

    /// Cette page est-elle dans l'historique (pas seulement un favori) ?
    pub fn visited(&self, url: &str) -> bool {
        self.by_url.get(url).is_some_and(|&index| self.visits[index].last > 0)
    }

    /// Les pages visitées (une visite au moins), la plus récente d'abord,
    /// dont l'adresse ou le titre contient tous les mots (sans tenir compte
    /// des majuscules) : (adresse, titre, dernière visite).
    pub fn timeline(&self, query: &str) -> Vec<(String, String, u64)> {
        let query = query.to_lowercase();
        let words: Vec<&str> = query.split_whitespace().collect();
        let mut rows: Vec<&Visit> = self
            .visits
            .iter()
            .filter(|visit| visit.last > 0 && visit.visits > 0)
            .filter(|visit| words.iter().all(|word| visit.haystack.contains(word)))
            .collect();
        rows.sort_by_key(|visit| std::cmp::Reverse(visit.last));
        rows.into_iter().map(|visit| (visit.url.clone(), visit.title.clone(), visit.last)).collect()
    }

    /// Combien de pages `timeline` rendrait sans recherche.
    pub fn pages(&self) -> usize {
        self.visits.iter().filter(|visit| visit.last > 0 && visit.visits > 0).count()
    }

    /// Retire une page de la liste : un favori reste, sans visite ; le reste disparaît.
    fn remove_visit(&mut self, index: usize) {
        if self.visits[index].bookmark {
            self.visits[index].visits = 1;
            self.visits[index].last = 0;
            return;
        }
        let gone = self.visits.swap_remove(index);
        self.by_url.remove(&gone.url);
        // (la page qui a pris sa place change d'index)
        if let Some(moved) = self.visits.get(index) {
            self.by_url.insert(moved.url.clone(), index);
        }
    }

    /// L'utilisateur retire ces pages de l'historique. Les favoris restent
    /// (sans visite). L'oubli est mis en file pour le compte, et le tout est
    /// écrit tout de suite : un arrêt brutal ne le défait pas.
    pub fn forget(&mut self, urls: &[String]) {
        let at = now();
        if self.indexed {
            crate::recall::forget(urls.to_vec());
        }
        for url in urls {
            let Some(&index) = self.by_url.get(url) else { continue };
            if self.visits[index].last == 0 {
                continue;
            }
            self.remove_visit(index);
            self.pending.remove(url);
            if crate::sync::model::shareable(url) && url.len() <= 2000 {
                // (déjà en file, puis revisitée : c'est ce clic-ci qui compte)
                self.forgets.retain(|(_, known)| known != url);
                self.forgets.push((at, url.clone()));
            }
        }
        // (la file ne grossit pas sans fin si le compte ne répond jamais)
        if self.forgets.len() > 20_000 {
            let extra = self.forgets.len() - 20_000;
            self.forgets.drain(..extra);
        }
        self.forgets_dirty = true;
        self.touch();
        self.save_if_dirty();
        drop_damaged_copy();
    }

    pub fn has_forgets(&self) -> bool {
        !self.forgets.is_empty()
    }

    /// Le prochain lot d'oublis à annoncer : les adresses retirées par un même
    /// clic, et son instant (le compte garde une page visitée après le clic :
    /// deux clics ne peuvent pas partager une date). Une page revisitée depuis le clic n'est plus à
    /// oublier : elle sort de la file (la visite repart avec le reste).
    pub fn forgets_batch(&mut self, max: usize) -> Option<(Vec<String>, u64)> {
        let before = self.forgets.len();
        let by_url = &self.by_url;
        let visits = &self.visits;
        self.forgets.retain(|(at, url)| by_url.get(url).is_none_or(|&index| visits[index].last <= *at));
        if self.forgets.len() != before {
            self.forgets_dirty = true;
        }
        let at = self.forgets.first()?.0;
        let urls = self.forgets.iter().filter(|(clicked, _)| *clicked == at).take(max).map(|(_, url)| url.clone()).collect();
        Some((urls, at))
    }

    /// Ces oublis sont arrivés au compte.
    pub fn forgets_sent(&mut self, urls: &[String]) {
        let before = self.forgets.len();
        self.forgets.retain(|(_, url)| !urls.contains(url));
        if self.forgets.len() != before {
            self.forgets_dirty = true;
            self.save_if_dirty();
        }
    }

    /// Le compte dit qu'une page a été oubliée ailleurs à cet instant : on
    /// l'oublie ici aussi, sauf si on l'a visitée depuis (elle repart alors
    /// vers le compte, qui la reprend). Rend vrai si elle a disparu d'ici.
    pub fn apply_forgotten(&mut self, url: &str, at: u64) -> bool {
        let Some(&index) = self.by_url.get(url) else { return false };
        if self.visits[index].last == 0 {
            return false;
        }
        if self.visits[index].last > at {
            self.pending.insert(url.to_string());
            return false;
        }
        self.remove_visit(index);
        self.pending.remove(url);
        if self.indexed {
            crate::recall::forget(vec![url.to_string()]);
        }
        self.touch();
        true
    }

    /// Note une visite (ou seulement le titre d'une page déjà notée).
    pub fn record(&mut self, url: &str, title: &str, counts: bool) {
        if !url.starts_with("http") {
            return;
        }
        self.touch();
        match self.by_url.get(url) {
            Some(&index) => {
                self.pending.insert(url.to_string());
                let known = &mut self.visits[index];
                if counts {
                    known.visits += 1;
                }
                known.last = now();
                // (le nom d'un favori reste celui que la personne lui a donné)
                if !title.is_empty() && title != known.title && (!known.bookmark || known.title.is_empty()) {
                    known.title = title.to_string();
                    known.haystack = format!("{} {}", url.to_lowercase(), title.to_lowercase());
                }
            }
            None => {
                self.pending.insert(url.to_string());
                self.insert(Visit::new(url.to_string(), title.to_string(), 1, now(), false));
            }
        }
    }

    /// Les pages dont l'adresse ou le titre contient tous les mots, les
    /// meilleures d'abord.
    pub fn search(&self, query: &str, limit: usize) -> Vec<&Visit> {
        let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
        if words.is_empty() {
            return Vec::new();
        }
        let now = now();
        let mut found: Vec<(f32, &Visit)> = self
            .visits
            .iter()
            .filter(|visit| words.iter().all(|word| visit.haystack.contains(word.as_str())))
            .map(|visit| (visit.score(now), visit))
            .collect();
        found.sort_by(|a, b| b.0.total_cmp(&a.0));
        found.into_iter().take(limit).map(|(_, visit)| visit).collect()
    }

    /// La meilleure adresse qui commence par ce qui est tapé, pour la
    /// complétion (« you » propose « youtube.com »).
    pub fn completion(&self, typed: &str) -> Option<String> {
        let typed = typed.to_lowercase();
        if typed.len() < 2 || typed.contains(' ') {
            return None;
        }
        let now = now();
        self.visits
            .iter()
            .filter_map(|visit| {
                let host = host_of(&visit.url);
                let host = host.strip_prefix("www.").unwrap_or(host);
                host.starts_with(&typed)
                    .then(|| (visit.score(now), host.to_string()))
            })
            .max_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, host)| host)
    }

    /// Confie au fil d'écriture ce qui a changé. L'interface ne l'attend pas.
    pub fn save_if_dirty(&mut self) {
        if self.waiting {
            return;
        }
        let dir = data_dir();
        let put = |name: &str, text: String| {
            if text.is_empty() {
                safe::remove(dir.join(name));
            } else {
                safe::keep_text(dir.join(name), text);
            }
        };
        if self.pending.len() != self.pending_saved {
            // Ce qui reste à envoyer survit à la fermeture : renvoyé au prochain démarrage.
            self.pending_saved = self.pending.len();
            put("history-pending.txt", self.pending.iter().filter(|url| !url.contains(['\n', '\r'])).map(|url| format!("{url}\n")).collect());
        }
        if self.forgets_dirty {
            self.forgets_dirty = false;
            put(
                "history-forget.txt",
                self.forgets
                    .iter()
                    .filter(|(_, url)| !url.contains(['\n', '\r', '\t']))
                    .map(|(at, url)| format!("{at}\t{url}\n"))
                    .collect(),
            );
        }
        if std::mem::take(&mut self.mark_removed) {
            safe::remove(dir.join("bookmarks.tsv.bad"));
        }
        if !self.dirty {
            return;
        }
        self.dirty = false;
        safe::keep_text(dir.join("history.tsv"), self.history_text());
        // Les favoris, relus au démarrage (ceux reçus d'un autre ordinateur
        // n'ont pas de visite à garder).
        put(
            "bookmarks.tsv",
            self.visits
                .iter()
                .filter(|visit| visit.bookmark)
                .map(|visit| format!("{}\t{}\n", visit.url, one_line(&visit.title)))
                .collect(),
        );
    }

    fn history_text(&self) -> String {
        let mut text = String::with_capacity(self.visits.len() * 140);
        for visit in self.visits.iter().filter(|visit| visit.last > 0) {
            let _ = writeln!(text, "{}\t{}\t{}\t{}", visit.last, visit.visits, visit.url, one_line(&visit.title));
        }
        text
    }
}

/// Un titre sur une seule ligne et dans une seule colonne.
fn one_line(title: &str) -> Cow<'_, str> {
    if title.contains(['\t', '\n', '\r']) { title.replace(['\t', '\n', '\r'], " ").into() } else { title.into() }
}

/// L'hôte d'une adresse : « https://www.exemple.fr/a » -> « www.exemple.fr ».
pub fn host_of(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    // (la barre oblique inversée finit l'hôte elle aussi : le moteur la lit
    // comme une barre oblique, et `https://faux.example\@banque.example`
    // mène bien à faux.example)
    let end = rest.find(['/', '?', '#', '\\']).unwrap_or(rest.len());
    let host = &rest[..end];
    host.rsplit_once('@').map_or(host, |(_, host)| host)
}

/// L'hôte tel qu'on l'affiche : sans « www. ».
pub fn display_host(url: &str) -> &str {
    let host = host_of(url);
    host.strip_prefix("www.").unwrap_or(host)
}

/// Les genres d'adresse qu'on peut taper dans la barre ou recevoir d'un autre
/// programme. (`edge` et `chrome` : les pages internes du moteur)
const NAVIGABLE: &[&str] = &["http", "https", "file", "view-source", "edge", "chrome", "chrome-extension"];

fn is_scheme(text: &str) -> bool {
    text.starts_with(|c: char| c.is_ascii_alphabetic())
        && text.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
}

/// Cette adresse vient-elle du web (ou d'un fichier, si `files`) ? Pour tout
/// ce qui n'est pas tapé par la personne : une page qui ouvre un onglet, un
/// autre programme, un onglet reçu d'un autre appareil.
pub fn is_web_address(url: &str, files: bool) -> bool {
    let lower = url.trim_start().to_ascii_lowercase();
    lower.starts_with("https://") || lower.starts_with("http://") || (files && lower.starts_with("file:///"))
}

/// L'original d'un historique abîmé, gardé à côté, contient encore les pages
/// retirées depuis : il part avec elles (ses lignes saines sont déjà reprises).
pub fn drop_damaged_copy() {
    safe::remove(data_dir().join("history.tsv.bad"));
}

/// « nom:motdepasse@site.example », sans schéma : une adresse, même si le mot
/// de passe contient « # », « / » ou « ? ». L'envoyer en recherche donnerait
/// le mot de passe au moteur.
fn with_password(typed: &str) -> Option<String> {
    // (ces mots-là, suivis de deux-points, ne sont pas un nom d'utilisateur)
    const OTHER: &[&str] = &["mailto", "sip", "sips", "xmpp", "acct", "tel", "sms", "data", "blob", "javascript", "vbscript"];
    let (user, rest) = typed.split_once(':')?;
    if user.is_empty() || user.contains(['/', '?', '#']) || OTHER.contains(&user.to_ascii_lowercase().as_str()) {
        return None;
    }
    // (« exemple.fr:8080/@moi » : un port, pas un mot de passe)
    let port = rest.split(['/', '?', '#']).next().unwrap_or(rest);
    if port.len() < rest.len() && port.parse::<u16>().is_ok() && (user.contains('.') || user == "localhost") {
        return None;
    }
    let host = |after: &str| after.split(['/', '?', '#']).next().unwrap_or(after).to_string();
    let is_site = |after: &str| {
        let host = host(after);
        let name = host.split(':').next().unwrap_or(&host);
        let last = name.rsplit('.').next().unwrap_or("");
        name == "localhost"
            || name.parse::<std::net::Ipv4Addr>().is_ok()
            || (name.contains('.')
                && !name.starts_with('.')
                && last.starts_with(char::is_alphabetic)
                && name.chars().all(|c| c.is_alphanumeric() || matches!(c, '-' | '.' | '_')))
    };
    // La lecture ordinaire d'abord : le site suit le dernier « @ » avant la
    // première barre. Sinon, cette barre fait partie du mot de passe.
    let ordinary = port.rfind('@').filter(|&at| is_site(&rest[at + 1..]));
    let at = ordinary.or_else(|| rest.match_indices('@').map(|(at, _)| at).find(|&at| is_site(&rest[at + 1..])))?;
    let (password, site) = (&rest[..at], &rest[at + 1..]);
    if password.is_empty() {
        return None;
    }
    let safe = |text: &str| text.replace('/', "%2F").replace('?', "%3F").replace('#', "%23").replace('@', "%40").replace('\\', "%5C");
    let scheme = if matches!(host(site).split(':').next(), Some("localhost" | "127.0.0.1")) { "http" } else { "https" };
    Some(format!("{scheme}://{}:{}@{site}", safe(user), safe(password)))
}

/// Ce qui est tapé est-il une adresse (et non une recherche) ? Les règles
/// d'Orbit : un schéma, ou un hôte sans espace (pointé, ou local).
pub fn as_address(typed: &str) -> Option<String> {
    let typed = typed.trim();
    if typed.is_empty() || typed.contains(char::is_whitespace) {
        return None;
    }
    // Une adresse complète n'est suivie que si son genre est connu : tout
    // autre (`javascript://…`, un programme extérieur comme `ms-msdt://…`)
    // part en recherche ou est lu comme un hôte.
    if let Some((scheme, _)) = typed.split_once(':') {
        let scheme = scheme.to_ascii_lowercase();
        if scheme == "about" || (typed.contains("://") && NAVIGABLE.contains(&scheme.as_str())) {
            return Some(typed.to_string());
        }
        if is_scheme(&scheme) && typed[scheme.len()..].starts_with("://") {
            return None;
        }
    }
    if let Some(address) = with_password(typed) {
        return Some(address);
    }
    let host = typed.split(['/', '?', '#']).next().unwrap_or(typed);
    let name = host.split(':').next().unwrap_or(host);
    if name == "localhost" || name == "127.0.0.1" || host.starts_with("[::1]") {
        return Some(format!("http://{typed}"));
    }
    // (« fichier.rs:abc » n'est pas une adresse : ce qui suit doit être un port)
    if host.split_once(':').is_some_and(|(_, port)| !port.is_empty() && port.parse::<u16>().is_err()) {
        return None;
    }
    let last = name.rsplit('.').next().unwrap_or("");
    (name.contains('.') && !last.is_empty() && !name.starts_with('.'))
        .then(|| format!("https://{typed}"))
}

pub fn encode(text: &str) -> String {
    let mut out = String::new();
    for byte in text.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char)
            }
            b' ' => out.push('+'),
            other => out.push_str(&format!("%{other:02X}")),
        }
    }
    out
}

/// L'adresse sans ses paramètres de pistage (la liste d'Orbit).
pub fn without_trackers(url: &str) -> String {
    const EXACT: &[&str] = &[
        "fbclid", "gclid", "dclid", "gbraid", "wbraid", "msclkid", "yclid", "twclid", "igshid",
        "mc_cid", "mc_eid", "_hsenc", "_hsmi", "mkt_tok", "oly_anon_id", "oly_enc_id", "vero_id",
        "__s", "ref_src",
    ];
    let (before_fragment, fragment) = match url.split_once('#') {
        Some((before, fragment)) => (before, Some(fragment)),
        None => (url, None),
    };
    let Some((base, query)) = before_fragment.split_once('?') else {
        return url.to_string();
    };
    let host = host_of(base);
    let media = host.contains("youtube.") || host.contains("youtu.be") || host.contains("spotify.");
    let kept: Vec<&str> = query
        .split('&')
        .filter(|pair| {
            let name = pair.split('=').next().unwrap_or("");
            !(name.starts_with("utm_") || EXACT.contains(&name) || (media && name == "si"))
        })
        .collect();
    let mut clean = base.to_string();
    if !kept.is_empty() {
        clean.push('?');
        clean.push_str(&kept.join("&"));
    }
    if let Some(fragment) = fragment {
        clean.push('#');
        clean.push_str(fragment);
    }
    clean
}

/// Un calcul tapé dans la barre : « 12*(3+4) » -> 84. Il faut un opérateur et
/// un résultat fini (les règles d'Orbit).
pub fn calculate(input: &str) -> Option<String> {
    let text: String = input
        .trim()
        .replace(['x', '×'], "*")
        .replace('÷', "/")
        .replace(',', ".");
    if text.len() > 200 || !text.contains(['+', '-', '*', '/', '%', '^']) {
        return None;
    }
    let tokens: Vec<char> = text.chars().filter(|c| !c.is_whitespace()).collect();
    let mut parser = Parser { tokens: &tokens, at: 0 };
    let value = parser.sum()?;
    if parser.at != tokens.len() || !value.is_finite() {
        return None;
    }
    let rounded = format!("{value:.10}");
    let rounded = rounded.trim_end_matches('0').trim_end_matches('.');
    Some(if rounded.is_empty() || rounded == "-" { "0".into() } else { rounded.to_string() })
}

struct Parser<'a> {
    tokens: &'a [char],
    at: usize,
}

impl Parser<'_> {
    fn peek(&self) -> Option<char> {
        self.tokens.get(self.at).copied()
    }

    fn sum(&mut self) -> Option<f64> {
        let mut value = self.product()?;
        while let Some(operator @ ('+' | '-')) = self.peek() {
            self.at += 1;
            let right = self.product()?;
            value = if operator == '+' { value + right } else { value - right };
        }
        Some(value)
    }

    fn product(&mut self) -> Option<f64> {
        let mut value = self.power()?;
        while let Some(operator @ ('*' | '/' | '%')) = self.peek() {
            self.at += 1;
            let right = self.power()?;
            value = match operator {
                '*' => value * right,
                '/' => value / right,
                _ => value % right,
            };
        }
        Some(value)
    }

    fn power(&mut self) -> Option<f64> {
        let base = self.unary()?;
        if self.peek() == Some('^') {
            self.at += 1;
            return Some(base.powf(self.power()?));
        }
        Some(base)
    }

    fn unary(&mut self) -> Option<f64> {
        match self.peek()? {
            '-' => {
                self.at += 1;
                Some(-self.unary()?)
            }
            '(' => {
                self.at += 1;
                let value = self.sum()?;
                (self.peek() == Some(')')).then(|| self.at += 1)?;
                Some(value)
            }
            _ => {
                let start = self.at;
                while self.peek().is_some_and(|c| c.is_ascii_digit() || c == '.') {
                    self.at += 1;
                }
                self.tokens[start..self.at].iter().collect::<String>().parse().ok()
            }
        }
    }
}

#[cfg(test)]
mod address_tests {
    use super::*;

    #[test]
    fn typed_addresses() {
        assert_eq!(as_address("example.com").as_deref(), Some("https://example.com"));
        assert_eq!(as_address("localhost:3000/x").as_deref(), Some("http://localhost:3000/x"));
        assert_eq!(as_address("https://example.com/a").as_deref(), Some("https://example.com/a"));
        assert_eq!(as_address("HTTPS://example.com").as_deref(), Some("HTTPS://example.com"));
        assert_eq!(as_address("file:///C:/a.html").as_deref(), Some("file:///C:/a.html"));
        assert_eq!(as_address("about:blank").as_deref(), Some("about:blank"));
        assert_eq!(as_address("view-source:https://example.com").as_deref(), Some("view-source:https://example.com"));
        assert_eq!(as_address("edge://gpu").as_deref(), Some("edge://gpu"));
        // Un port, puis une adresse en paramètre : un hôte, pas un genre d'adresse.
        assert_eq!(as_address("example.com:8080/?u=http://a.example").as_deref(), Some("https://example.com:8080/?u=http://a.example"));
        assert_eq!(as_address("deux mots"), None);
        // Ce qui suit les deux-points doit être un port.
        assert_eq!(as_address("foo.bar:baz"), None);
        assert_eq!(as_address("example.com:99999"), None);
        assert_eq!(as_address("jean.dupont:secret@site.example/a").as_deref(), Some("https://jean.dupont:secret@site.example/a"));
        assert_eq!(as_address("jean.dupont:secret@site.example:8080").as_deref(), Some("https://jean.dupont:secret@site.example:8080"));
        // Même mal écrit, un mot de passe ne part jamais en recherche.
        for (typed, address) in [
            ("jean.dupont:secret@site.example:abc", "https://jean.dupont:secret@site.example:abc"),
            ("jean.dupont:se#cret@site.example", "https://jean.dupont:se%23cret@site.example"),
            ("jean.dupont:se/cr?et@site.example/a?b#c", "https://jean.dupont:se%2Fcr%3Fet@site.example/a?b#c"),
            ("admin:secret@site.example", "https://admin:secret@site.example"),
            ("admin:s@cret@site.example/@moi", "https://admin:s%40cret@site.example/@moi"),
            ("admin:s@cr/et@site.example", "https://admin:s%40cr%2Fet@site.example"),
            ("admin:secret@192.168.1.1", "https://admin:secret@192.168.1.1"),
            ("admin:secret@localhost:3000", "http://admin:secret@localhost:3000"),
            ("jean@mail.example:secret@site.example", "https://jean%40mail.example:secret@site.example"),
        ] {
            assert_eq!(as_address(typed).as_deref(), Some(address), "{typed}");
        }
        // Un « @ » plus loin n'en fait pas un mot de passe.
        for (typed, address) in [
            ("example.com/a:b@c.example", Some("https://example.com/a:b@c.example")),
            ("example.com:8080/@moi.example", Some("https://example.com:8080/@moi.example")),
            ("localhost:3000/@vite.js", Some("http://localhost:3000/@vite.js")),
            ("mailto:moi@exemple.fr", None),
            ("npm:lodash@4.17.21", None),
            ("to:@exemple.fr", None),
        ] {
            assert_eq!(as_address(typed).as_deref(), address, "{typed}");
        }
        assert_eq!(as_address("example.com:/a").as_deref(), Some("https://example.com:/a"));
    }

    #[test]
    fn unknown_schemes_are_never_navigated() {
        for typed in [
            "javascript://example.com/%0aalert(1)",
            "JavaScript://x/%0aalert(1)",
            "javascript:alert(1)",
            "vbscript://x",
            "ms-msdt://x",
            "search-ms://query=x",
            "data:text/html,<script>alert(1)</script>",
        ] {
            assert_eq!(as_address(typed), None, "{typed}");
        }
    }

    #[test]
    fn web_addresses() {
        assert!(is_web_address("https://example.com", false));
        assert!(is_web_address(" HTTP://example.com", false));
        assert!(!is_web_address("file:///C:/a.html", false));
        assert!(is_web_address("file:///C:/a.html", true));
        assert!(!is_web_address("file://serveur/partage/a.html", true));
        for refused in ["javascript:alert(1)", "edge://settings", "chrome-extension://a/b.html", "about:blank", "data:text/html,x", ""] {
            assert!(!is_web_address(refused, true), "{refused}");
        }
    }

    #[test]
    fn shown_host_is_the_real_one() {
        assert_eq!(host_of("https://example.com/a"), "example.com");
        assert_eq!(host_of("https://user:pass@example.com:8080/a"), "example.com:8080");
        assert_eq!(host_of("https://banque.example@faux.example/"), "faux.example");
        assert_eq!(host_of("https://faux.example\\@banque.example/"), "faux.example");
        assert_eq!(display_host("https://www.example.com?x=@autre.example"), "example.com");
    }
}

/// Les essais qui écrivent sur le disque passent un par un (la variable
/// d'environnement est la même pour tous).
#[cfg(test)]
static DISK: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(test)]
mod history_sync_tests {
    use super::*;

    #[test]
    fn remote_rows_merge_by_greatest_and_keep_a_local_title() {
        let mut history = History::default();
        history.merge_remote("https://a.example/", "Mine", 3, 100);
        history.take_pending(10);
        // Le compte a moins de visites et une date plus ancienne, sans titre : rien ne baisse.
        history.merge_remote("https://a.example/", "", 1, 50);
        let rows = history.recent(10);
        assert_eq!(rows, vec![("https://a.example/".to_string(), "Mine".to_string(), 3, 100)]);
        // Ce qu'on a de plus que le compte lui est renvoyé.
        assert_eq!(history.take_pending(10).len(), 1);
        // Plus de visites ailleurs : on prend le plus grand.
        history.merge_remote("https://a.example/", "", 7, 200);
        assert_eq!(history.recent(10)[0].2, 7);
        assert_eq!(history.recent(10)[0].3, 200);
    }

    #[test]
    fn what_happens_while_the_file_is_read_is_neither_lost_nor_written_over_it() {
        let _disk = DISK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("vela-early-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        unsafe { std::env::set_var("VELA_DATA_DIR", &dir) };
        let mut old = History::default();
        old.record("https://old.example/", "Old", true);
        old.save_if_dirty();
        safe::flush();
        let mut early = History::waiting();
        early.record("https://new.example/", "New", true);
        early.set_bookmark("https://new.example/", "New", true);
        early.save_if_dirty();
        assert!(fs::read_to_string(dir.join("history.tsv")).unwrap().contains("old.example"));
        let mut loaded = History::load();
        loaded.absorb(early);
        loaded.save_if_dirty();
        safe::flush();
        let written = fs::read_to_string(dir.join("history.tsv")).unwrap();
        assert!(written.contains("old.example") && written.contains("new.example"));
        assert!(loaded.is_bookmark("https://new.example/") && !loaded.is_bookmark("https://old.example/"));
        unsafe { std::env::remove_var("VELA_DATA_DIR") };
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_damaged_history_keeps_its_healthy_lines() {
        let _disk = DISK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = scratch_dir("damaged");
        let mut history = History::default();
        history.record("https://a.example/", "Été\tà la mer", true);
        history.record("https://b.example/", "B", true);
        history.save_if_dirty();
        safe::flush();
        // Une coupure de courant : la fin n'est pas du texte.
        let file = dir.join("history.tsv");
        let mut bytes = fs::read(&file).unwrap();
        bytes.extend([0xff, 0, 0, 0, 0]);
        fs::write(&file, &bytes).unwrap();
        let again = History::load();
        assert_eq!(again.timeline("").len(), 2);
        assert_eq!(again.pages(), 2);
        assert!(!again.search("été", 5).is_empty());
        assert_eq!(fs::read(dir.join("history.tsv.bad")).unwrap(), bytes, "the original is set aside");
        // Une page retirée ne doit pas y rester.
        let mut again = again;
        again.forget(&["https://b.example/".to_string()]);
        safe::flush();
        assert!(!dir.join("history.tsv.bad").exists(), "a removed page stays in no file");
        assert!(!fs::read_to_string(&file).unwrap().contains("b.example"));
        unsafe { std::env::remove_var("VELA_DATA_DIR") };
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn damaged_bookmarks_are_known_to_be_incomplete() {
        let _disk = DISK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = scratch_dir("marks");
        let mut history = History::default();
        history.set_bookmark("https://a.example/", "A", true);
        history.set_bookmark("https://b.example/", "B", true);
        history.save_if_dirty();
        assert!(!History::load().marks_damaged());
        // La première ligne tient encore, la suite est perdue.
        let file = dir.join("bookmarks.tsv");
        fs::write(&file, b"https://a.example/\tA\n\xff\0\0\0").unwrap();
        let mut again = History::load();
        assert!(again.marks_damaged() && again.is_bookmark("https://a.example/") && !again.is_bookmark("https://b.example/"));
        assert!(dir.join("bookmarks.tsv.bad").exists());
        // Un favori retiré ne doit pas y rester.
        again.set_bookmark("https://a.example/", "", false);
        again.save_if_dirty();
        safe::flush();
        assert!(!dir.join("bookmarks.tsv.bad").exists());
        // Un historique abîmé ne dit rien des favoris.
        fs::write(dir.join("history.tsv"), b"\xff\0").unwrap();
        assert!(!History::load().marks_damaged());
        unsafe { std::env::remove_var("VELA_DATA_DIR") };
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_full_disk_never_shortens_the_history() {
        let _disk = DISK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = scratch_dir("full");
        let mut history = History::default();
        history.record("https://a.example/", "A", true);
        history.save_if_dirty();
        safe::flush();
        // (l'écriture est refusée, comme sur un disque plein)
        fs::create_dir(dir.join("history.tsv.tmp")).unwrap();
        history.record("https://b.example/", "B", true);
        history.save_if_dirty();
        assert_eq!(History::load().timeline("").len(), 1, "what was there is still there");
        fs::remove_dir(dir.join("history.tsv.tmp")).unwrap();
        // Rien de neuf entre-temps, et pourtant la page finit par y être.
        safe::retry();
        assert_eq!(History::load().timeline("").len(), 2);
        unsafe { std::env::remove_var("VELA_DATA_DIR") };
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_cleared_history_leaves_no_file() {
        let _disk = DISK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = scratch_dir("cleared");
        let mut history = History::default();
        history.record("https://a.example/", "A", true);
        history.save_if_dirty();
        history.clear();
        for name in ["history.tsv", "history-pending.txt", "history-forget.txt"] {
            assert!(!dir.join(name).exists(), "{name}");
        }
        unsafe { std::env::remove_var("VELA_DATA_DIR") };
        let _ = fs::remove_dir_all(&dir);
    }

    /// `cargo test --release -p vela saving_a_big_history -- --ignored --nocapture`
    #[test]
    #[ignore = "a measure"]
    fn saving_a_big_history() {
        let _disk = DISK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = scratch_dir("big");
        for size in [6_000, 50_000] {
            let mut history = History::default();
            for index in 0..size {
                history.record(&format!("https://site{index}.example/une/page/assez/longue?id={index}"), "Un titre de page de longueur ordinaire", true);
            }
            let mut times: Vec<u128> = (0..3)
                .map(|_| {
                    history.touch();
                    let start = std::time::Instant::now();
                    history.save_if_dirty();
                    let spent = start.elapsed().as_micros();
                    safe::flush();
                    spent
                })
                .collect();
            times.sort();
            println!("{size} pages: {} µs on the interface thread", times[1]);
        }
        unsafe { std::env::remove_var("VELA_DATA_DIR") };
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn visits_not_yet_sent_survive_a_restart() {
        let _disk = DISK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("vela-pending-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        // (la variable ne sert qu'à ce test : les autres tests n'écrivent pas sur le disque)
        unsafe { std::env::set_var("VELA_DATA_DIR", &dir) };
        let mut history = History::default();
        history.record("https://a.example/", "A", true);
        history.record("https://b.example/", "B", true);
        history.save_if_dirty();
        let mut again = History::load();
        let mut sent: Vec<String> = again.take_pending(10).into_iter().map(|row| row.0).collect();
        sent.sort();
        assert_eq!(sent, vec!["https://a.example/".to_string(), "https://b.example/".to_string()]);
        // Une fois envoyé, plus rien n'est à refaire au démarrage suivant.
        again.save_if_dirty();
        assert!(!History::load().has_pending());
        unsafe { std::env::remove_var("VELA_DATA_DIR") };
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn addresses_that_give_access_never_leave_and_never_come_in() {
        let secrets = [
            "https://a.example/cb?token=SECRETVALUE",
            "https://a.example/reset?reset=SECRETVALUE",
            "https://user:SECRETVALUE@a.example/",
            "https://a.example/#access_token=SECRETVALUE",
        ];
        let mut history = History::default();
        for url in secrets {
            history.record(url, "Secret", true);
        }
        history.record("https://fine.example/", "Fine", true);
        let sent: Vec<String> = history.take_pending(100).into_iter().map(|row| row.0).collect();
        assert_eq!(sent, vec!["https://fine.example/".to_string()], "outgoing batches");
        let first: Vec<String> = history.recent(100).into_iter().map(|row| row.0).collect();
        assert_eq!(first, vec!["https://fine.example/".to_string()], "first upload");
        for url in secrets {
            assert!(!history.merge_remote(url, "Secret", 1, 10), "{url}");
        }
        assert_eq!(history.recent(100).len(), 1, "nothing came in from the account");
    }

    /// Un dossier d'essai neuf, désigné par `VELA_DATA_DIR` le temps du test.
    fn scratch_dir(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("vela-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        unsafe { std::env::set_var("VELA_DATA_DIR", &dir) };
        dir
    }

    #[test]
    fn a_forgotten_page_stays_forgotten_after_a_crash_and_is_queued() {
        let _disk = DISK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = scratch_dir("forget");
        let mut history = History::default();
        history.record("https://a.example/", "A", true);
        history.record("https://b.example/", "B", true);
        history.save_if_dirty();
        history.forget(&["https://a.example/".to_string()]);
        // (aucun autre enregistrement : comme après un arrêt brutal)
        let mut again = History::load();
        let urls: Vec<String> = again.timeline("").into_iter().map(|row| row.0).collect();
        assert_eq!(urls, vec!["https://b.example/".to_string()]);
        let sent: Vec<String> = again.take_pending(10).into_iter().map(|row| row.0).collect();
        assert!(!sent.contains(&"https://a.example/".to_string()), "no longer waiting to be sent");
        // L'oubli attend d'être annoncé au compte, et survit aussi.
        let (batch, _) = again.forgets_batch(10).expect("queued");
        assert_eq!(batch, vec!["https://a.example/".to_string()]);
        again.forgets_sent(&batch);
        assert!(!History::load().has_forgets());
        unsafe { std::env::remove_var("VELA_DATA_DIR") };
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn forgetting_keeps_a_bookmark_and_drops_a_revisited_page_from_the_queue() {
        let _disk = DISK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = scratch_dir("forget-mark");
        let mut history = History::default();
        history.record("https://a.example/", "A", true);
        history.set_bookmark("https://a.example/", "A", true);
        history.record("https://b.example/", "B", true);
        history.forget(&["https://a.example/".to_string(), "https://b.example/".to_string()]);
        assert!(history.timeline("").is_empty());
        assert_eq!(history.bookmarks().len(), 1, "the bookmark stays");
        assert!(history.search("a.example", 5).iter().any(|visit| visit.bookmark));
        // Revisitée après le clic : plus à oublier côté compte.
        for entry in &mut history.forgets {
            entry.0 = 0;
        }
        history.record("https://a.example/", "A", true);
        history.record("https://b.example/", "B", true);
        assert!(history.forgets_batch(10).is_none(), "revisited pages leave the queue");
        unsafe { std::env::remove_var("VELA_DATA_DIR") };
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn each_batch_of_forgotten_pages_carries_its_own_click() {
        let _disk = DISK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = scratch_dir("forget-batch");
        let mut history = History::default();
        history.forgets = vec![(100, "https://a.example/".into()), (200, "https://b.example/".into())];
        let (urls, at) = history.forgets_batch(10).expect("queued");
        assert_eq!((urls.len(), at), (1, 100), "a later click is announced on its own");
        history.forgets_sent(&urls);
        assert_eq!(history.forgets_batch(10).expect("queued").1, 200);
        // Revisitée puis retirée à nouveau : la date du dernier clic l'emporte.
        history.record("https://b.example/", "B", true);
        history.forget(&["https://b.example/".to_string()]);
        let (urls, at) = history.forgets_batch(10).expect("queued");
        assert_eq!(urls.len(), 1);
        assert!(at > 200);
        unsafe { std::env::remove_var("VELA_DATA_DIR") };
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_received_mark_removes_an_older_visit_and_spares_a_newer_one() {
        let mut history = History::default();
        history.merge_remote("https://old.example/", "Old", 1, 100);
        history.merge_remote("https://new.example/", "New", 1, 300);
        history.take_pending(10);
        assert!(history.apply_forgotten("https://old.example/", 200));
        assert!(!history.apply_forgotten("https://new.example/", 200));
        let urls: Vec<String> = history.timeline("").into_iter().map(|row| row.0).collect();
        assert_eq!(urls, vec!["https://new.example/".to_string()]);
        // La visite plus récente repart vers le compte, qui la reprendra.
        assert_eq!(history.take_pending(10).len(), 1);
        // (l'index de la page déplacée reste juste)
        assert_eq!(history.search("new.example", 5).len(), 1);
        assert!(!history.apply_forgotten("https://unknown.example/", 200));
    }

    #[test]
    fn the_timeline_is_newest_first_and_filters_on_every_word() {
        let mut history = History::default();
        history.merge_remote("https://a.example/rust", "Learning Rust", 1, 100);
        history.merge_remote("https://b.example/", "Cooking pasta", 1, 300);
        history.merge_remote("https://c.example/", "Rust Cookbook", 1, 200);
        history.set_bookmark("https://never.example/", "Never visited", true);
        let all: Vec<u64> = history.timeline("").into_iter().map(|row| row.2).collect();
        assert_eq!(all, vec![300, 200, 100], "never-visited bookmarks are left out");
        assert_eq!(history.timeline("RUST cook").len(), 1);
        assert_eq!(history.timeline("rust").len(), 2);
        assert!(history.timeline("zzz").is_empty());
    }

    #[test]
    fn clearing_before_a_date_keeps_bookmarks_and_newer_pages() {
        let mut history = History::default();
        history.merge_remote("https://old.example/", "Old", 1, 10);
        history.merge_remote("https://new.example/", "New", 1, 500);
        history.set_bookmark("https://old.example/", "Old", true);
        history.clear_before(100);
        let urls: Vec<String> = history.recent(10).into_iter().map(|row| row.0).collect();
        assert_eq!(urls, vec!["https://new.example/".to_string()]);
        assert_eq!(history.bookmarks().len(), 1, "the bookmark stays");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_first_install_has_a_single_space() {
        let mut session: Session = serde_json::from_str("{}").unwrap_or_default();
        session.settle();
        assert_eq!(session.spaces.len(), 1);
        assert_eq!(session.current_space, 0);
        assert!(session.spaces[0].color.is_empty());
    }

    #[test]
    fn an_account_row_we_already_have_does_not_make_the_history_dirty() {
        let mut history = History::default();
        assert!(history.merge_remote("https://a.example/", "A", 3, 1_000));
        history.dirty = false;
        // (relue après un recul du curseur : rien de neuf)
        assert!(!history.merge_remote("https://a.example/", "A", 3, 1_000));
        assert!(!history.merge_remote("https://a.example/", "A", 2, 900));
        assert!(!history.dirty, "nothing changed, nothing to write");
        assert!(!history.merge_remote("https://a.example/", "A", 4, 1_000));
        assert!(history.dirty, "a real change is written");
    }
}

#[cfg(test)]
mod bookmark_tests {
    use super::*;

    fn marked() -> History {
        let mut history = History::default();
        history.record("https://a.example/", "A", true);
        history.record("https://b.example/", "B", true);
        history.set_bookmark("https://a.example/", "A", true);
        history
    }

    #[test]
    fn clearing_history_never_removes_a_bookmark() {
        // (clear() efface des fichiers : un dossier à part, sous le verrou des essais disque)
        let _disk = DISK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("vela-marks-clear-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        unsafe { std::env::set_var("VELA_DATA_DIR", &dir) };
        let mut history = marked();
        history.forget(&["https://a.example/".to_string()]);
        assert!(history.is_bookmark("https://a.example/"));
        history.clear_before(u64::MAX);
        assert!(history.is_bookmark("https://a.example/"));
        assert!(history.timeline("").is_empty());
        history.clear();
        assert_eq!(history.bookmarks(), vec![("https://a.example/".to_string(), "A".to_string())]);
        unsafe { std::env::remove_var("VELA_DATA_DIR") };
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_renamed_bookmark_keeps_its_name_after_a_visit() {
        let mut history = marked();
        assert!(history.rename_bookmark("https://a.example/", "  Mon   site "));
        assert_eq!(history.bookmarks()[0].1, "Mon site");
        // La page change de titre : le nom choisi reste.
        history.record("https://a.example/", "Autre titre", true);
        assert_eq!(history.bookmarks()[0].1, "Mon site");
        // Une page qui n'est pas un favori ne se renomme pas, un nom vide non plus.
        assert!(!history.rename_bookmark("https://b.example/", "B2"));
        assert!(!history.rename_bookmark("https://a.example/", "   "));
        // La recherche suit le nouveau nom.
        assert!(history.search("mon", 5).iter().any(|visit| visit.url == "https://a.example/"));
    }

    #[test]
    fn bookmarks_survive_a_restart() {
        let _disk = DISK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("vela-marks-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        unsafe { std::env::set_var("VELA_DATA_DIR", &dir) };
        let mut history = marked();
        history.rename_bookmark("https://a.example/", "Nom");
        history.save_if_dirty();
        let again = History::load();
        assert_eq!(again.bookmarks(), vec![("https://a.example/".to_string(), "Nom".to_string())]);
        // Retiré : le fichier suit.
        let mut again = again;
        again.set_bookmark("https://a.example/", "", false);
        again.save_if_dirty();
        assert!(History::load().bookmarks().is_empty());
        unsafe { std::env::remove_var("VELA_DATA_DIR") };
        let _ = fs::remove_dir_all(&dir);
    }
}
