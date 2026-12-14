//! L'index : une base SQLite avec FTS5, dans le coffre (`vault`).
//!
//! `pages` garde le texte d'origine (pour l'extrait), `words` l'index des mots
//! fondus (sans copie du texte), `vectors` le sens de chaque passage quand un
//! modèle est là. Tout ce qui part est réellement retiré : SQLite remet à zéro
//! les pages libérées (`secure_delete`), FTS5 retire les mots de ses segments
//! (`secure-delete`) au lieu de les marquer, et il n'y a pas de journal WAL.

use std::{
    collections::{HashMap, HashSet},
    path::Path,
};

use rusqlite::{Connection, OpenFlags, OptionalExtension, params};

use super::{vault, words};

/// Au plus, par page (en caractères) et pour toute la base (en octets).
pub const TEXT_MAX: usize = 40_000;
pub const BASE_MAX: u64 = 250 * 1024 * 1024;
/// Passages par page pour la recherche par le sens.
const PARTS: usize = 16;
const PART: usize = 700;
/// En dessous, deux textes n'ont pas assez à voir l'un avec l'autre ; et un
/// passage bien moins proche que le meilleur n'est que du bruit. Réglé sur le
/// modèle de Vela (essai `calibrate`).
const NEAR: f32 = 0.34;
const BESIDE: f32 = 0.75;

#[derive(Clone, Debug)]
pub struct Page {
    pub url: String,
    pub title: String,
    pub text: String,
    pub at: u64,
}

/// Une page trouvée par son contenu.
#[derive(Clone, Debug, PartialEq)]
pub struct Hit {
    pub url: String,
    pub title: String,
    pub at: u64,
    pub excerpt: words::Excerpt,
}

impl Hit {
    /// L'adresse qui ouvre la page au bon passage.
    pub fn target(&self) -> String {
        words::passage_url(&self.url, &self.excerpt.anchor)
    }
}

/// Un passage à confier au modèle.
pub struct Part {
    pub place: usize,
    pub text: String,
}

#[derive(Default)]
struct Meanings {
    size: usize,
    owners: Vec<(i64, u32)>,
    data: Vec<i8>,
}

pub struct Index {
    base: Connection,
    pub limit: u64,
    meanings: Option<Meanings>,
}

type Result<T> = rusqlite::Result<T>;

fn hash(text: &str) -> i64 {
    // FNV-1a : stable d'une version de Vela à l'autre.
    text.bytes().fold(0xcbf2_9ce4_8422_2325u64, |hash, byte| (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)) as i64
}

impl Index {
    /// Ouvre (ou crée) la base chiffrée. Une base illisible est refaite.
    pub fn open(file: &Path) -> std::result::Result<Self, String> {
        if vault::unlock(file)? {
            remove(file).map_err(|error| error.to_string())?;
        }
        match Self::connect(file, true) {
            Ok(index) => Ok(index),
            Err(_) => {
                remove(file).map_err(|error| error.to_string())?;
                Self::connect(file, true).map_err(|error| error.to_string())
            }
        }
    }

    pub(super) fn connect(file: &Path, sealed: bool) -> Result<Self> {
        let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_CREATE | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        let base = if sealed { Connection::open_with_flags_and_vfs(file, flags, vault::NAME)? } else { Connection::open_with_flags(file, flags)? };
        base.execute_batch(
            "PRAGMA page_size = 4096;
             PRAGMA auto_vacuum = INCREMENTAL;
             PRAGMA temp_store = MEMORY;
             PRAGMA locking_mode = EXCLUSIVE;
             PRAGMA secure_delete = ON;
             PRAGMA synchronous = NORMAL;
             PRAGMA cache_size = -8000;",
        )?;
        base.query_row("PRAGMA journal_mode = TRUNCATE", [], |_| Ok(()))?;
        let mut index = Index { base, limit: BASE_MAX, meanings: None };
        index.prepare()?;
        Ok(index)
    }

    fn prepare(&mut self) -> Result<()> {
        self.base.execute_batch(
            "CREATE TABLE IF NOT EXISTS meta(key TEXT PRIMARY KEY, value) WITHOUT ROWID;
             CREATE TABLE IF NOT EXISTS pages(
                id INTEGER PRIMARY KEY, url TEXT NOT NULL UNIQUE, at INTEGER NOT NULL, hash INTEGER NOT NULL,
                meant INTEGER NOT NULL DEFAULT 0, title TEXT NOT NULL, text TEXT NOT NULL);
             CREATE INDEX IF NOT EXISTS pages_at ON pages(at);
             CREATE INDEX IF NOT EXISTS pages_meant ON pages(meant, at);
             CREATE TABLE IF NOT EXISTS vectors(page INTEGER, part INTEGER, place INTEGER, data BLOB, PRIMARY KEY(page, part)) WITHOUT ROWID;",
        )?;
        if self.meta("fold")? != Some(words::FOLD_VERSION) {
            self.rebuild()?;
        }
        Ok(())
    }

    /// (Re)fait l'index des mots depuis les textes gardés.
    fn rebuild(&mut self) -> Result<()> {
        let deal = self.base.transaction()?;
        deal.execute_batch(
            "DROP TABLE IF EXISTS words;
             CREATE VIRTUAL TABLE words USING fts5(title, body, extra, content='', tokenize='ascii', prefix='2 3');
             INSERT INTO words(words, rank) VALUES('secure-delete', 1);
             INSERT INTO words(words, rank) VALUES('rank', 'bm25(5.0, 1.0, 0.6)');",
        )?;
        {
            let mut all = deal.prepare("SELECT id, title, text FROM pages")?;
            let mut rows = all.query([])?;
            while let Some(row) = rows.next()? {
                write_words(&deal, false, row.get(0)?, &row.get::<_, String>(1)?, &row.get::<_, String>(2)?)?;
            }
        }
        deal.execute("INSERT OR REPLACE INTO meta VALUES('fold', ?1)", [words::FOLD_VERSION])?;
        deal.commit()
    }

    fn meta(&self, key: &str) -> Result<Option<i64>> {
        self.base.query_row("SELECT value FROM meta WHERE key = ?1", [key], |row| row.get(0)).optional()
    }

    /// Ajoute une page lue, ou la met à jour.
    pub fn put(&mut self, page: &Page) -> Result<()> {
        let text = match page.text.char_indices().nth(TEXT_MAX) {
            Some((at, _)) => &page.text[..at],
            None => page.text.as_str(),
        };
        let print = hash(text);
        let known: Option<(i64, i64, String)> =
            self.base.query_row("SELECT id, hash, title FROM pages WHERE url = ?1", [&page.url], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?))).optional()?;
        if let Some((id, old, title)) = &known {
            if *old == print && *title == page.title {
                self.base.execute("UPDATE pages SET at = ?2 WHERE id = ?1", params![id, page.at as i64])?;
                return Ok(());
            }
        }
        let deal = self.base.transaction()?;
        if let Some((id, ..)) = &known {
            erase(&deal, *id)?;
        }
        deal.execute("INSERT INTO pages(url, at, hash, title, text) VALUES(?1, ?2, ?3, ?4, ?5)", params![page.url, page.at as i64, print, page.title, text])?;
        write_words(&deal, false, deal.last_insert_rowid(), &page.title, text)?;
        deal.commit()?;
        if known.is_some() {
            self.meanings = None;
        }
        self.trim()
    }

    /// Retire ces pages pour de bon.
    pub fn forget(&mut self, urls: &[String]) -> Result<()> {
        let deal = self.base.transaction()?;
        let mut gone = HashSet::new();
        for url in urls {
            if let Some(id) = deal.query_row("SELECT id FROM pages WHERE url = ?1", [url], |row| row.get::<_, i64>(0)).optional()? {
                erase(&deal, id)?;
                gone.insert(id);
            }
        }
        deal.commit()?;
        if !gone.is_empty() {
            self.meanings = None;
            self.shrink()?;
        }
        Ok(())
    }

    /// Ne garde que les pages que l'historique connaît encore.
    pub fn keep_only(&mut self, known: &HashSet<String>) -> Result<usize> {
        let stray: Vec<String> = {
            let mut all = self.base.prepare("SELECT url FROM pages")?;
            all.query_map([], |row| row.get::<_, String>(0))?.filter_map(Result::ok).filter(|url| !known.contains(url)).collect()
        };
        if !stray.is_empty() {
            self.forget(&stray)?;
        }
        Ok(stray.len())
    }

    /// Les adresses gardées (pour retirer un site exclu après coup).
    pub fn urls(&self) -> Result<Vec<String>> {
        let mut all = self.base.prepare("SELECT url FROM pages")?;
        all.query_map([], |row| row.get(0))?.collect()
    }

    /// Rend au disque les pages libérées (déjà remises à zéro).
    fn shrink(&mut self) -> Result<()> {
        let mut free = self.base.prepare("PRAGMA incremental_vacuum")?;
        let mut rows = free.query([])?;
        while rows.next()?.is_some() {}
        Ok(())
    }

    fn pragma(&self, name: &str) -> Result<u64> {
        self.base.query_row(&format!("PRAGMA {name}"), [], |row| row.get::<_, i64>(0)).map(|value| value as u64)
    }

    pub fn bytes(&self) -> Result<u64> {
        Ok((self.pragma("page_count")? - self.pragma("freelist_count")?) * vault::PAGE as u64)
    }

    pub fn count(&self) -> Result<u64> {
        self.base.query_row("SELECT count(*) FROM pages", [], |row| row.get::<_, i64>(0)).map(|count| count as u64)
    }

    /// Au-delà du plafond, les pages lues il y a le plus longtemps partent.
    fn trim(&mut self) -> Result<()> {
        while self.bytes()? > self.limit {
            let count = self.count()?;
            if count <= 1 {
                break;
            }
            let oldest: Vec<String> = {
                let mut old = self.base.prepare("SELECT url FROM pages ORDER BY at LIMIT ?1")?;
                old.query_map([(count / 20).max(1) as i64], |row| row.get(0))?.collect::<Result<_>>()?
            };
            self.forget(&oldest)?;
        }
        Ok(())
    }

    // --------------------------------------------------------- chercher

    /// Les pages qui ont les mots, les meilleures d'abord. `loose` : accepter
    /// les pages où il en manque, si aucune ne les a tous.
    fn by_words(&self, terms: &[words::Term], loose: bool) -> Result<Vec<i64>> {
        if terms.is_empty() {
            return Ok(Vec::new());
        }
        let count = terms.len();
        let mut steps = vec![count];
        if count >= 3 {
            steps.push(count - 1);
        }
        if loose && count.div_ceil(2) < *steps.last().unwrap_or(&count) {
            steps.push(count.div_ceil(2));
        }
        let mut search = self.base.prepare_cached("SELECT rowid FROM words WHERE words MATCH ?1 ORDER BY rank LIMIT 80")?;
        for least in steps {
            let found: Vec<i64> = search.query_map([words::expression(terms, least)], |row| row.get(0))?.collect::<Result<_>>()?;
            if !found.is_empty() {
                return Ok(found);
            }
        }
        Ok(Vec::new())
    }

    /// Les pages proches par le sens, avec la place du passage le plus proche.
    fn by_meaning(&mut self, question: &[f32]) -> Result<Vec<(i64, usize)>> {
        if self.meanings.is_none() {
            self.meanings = Some(self.load_meanings()?);
        }
        let Some(meanings) = self.meanings.as_ref().filter(|meanings| meanings.size == question.len() && meanings.size > 0) else {
            return Ok(Vec::new());
        };
        let question = squeeze(question);
        let mut best: HashMap<i64, (i32, u32)> = HashMap::new();
        for (vector, (page, place)) in meanings.data.chunks_exact(meanings.size).zip(&meanings.owners) {
            let score: i32 = vector.iter().zip(&question).map(|(a, b)| i32::from(*a) * i32::from(*b)).sum();
            let known = best.entry(*page).or_insert((i32::MIN, 0));
            if score > known.0 {
                *known = (score, *place);
            }
        }
        let top = best.values().map(|(score, _)| *score).max().unwrap_or(0);
        let least = ((NEAR * 127.0 * 127.0) as i32).max((top as f32 * BESIDE) as i32);
        let mut near: Vec<(i64, (i32, u32))> = best.into_iter().filter(|(_, (score, _))| *score >= least).collect();
        near.sort_by_key(|(page, (score, _))| (std::cmp::Reverse(*score), *page));
        near.truncate(40);
        Ok(near.into_iter().map(|(page, (_, place))| (page, place as usize)).collect())
    }

    /// Cherche. `question` : le vecteur de la question, si un modèle est là ;
    /// les deux classements sont alors fondus (rang réciproque).
    pub fn search(&mut self, query: &str, question: Option<&[f32]>, limit: usize, loose: bool, now: u64) -> Result<Vec<Hit>> {
        let terms = words::terms(query);
        let exact = self.by_words(&terms, loose)?;
        let near = match question {
            Some(question) => self.by_meaning(question)?,
            None => Vec::new(),
        };
        let mut scores: HashMap<i64, f64> = HashMap::new();
        for (rank, page) in exact.iter().enumerate() {
            *scores.entry(*page).or_default() += 1.0 / (60.0 + rank as f64);
        }
        for (rank, (page, _)) in near.iter().enumerate() {
            *scores.entry(*page).or_default() += 1.0 / (60.0 + rank as f64);
        }
        let places: HashMap<i64, usize> = near.into_iter().collect();
        let mut about = self.base.prepare_cached("SELECT at, hash FROM pages WHERE id = ?1")?;
        let mut order = Vec::with_capacity(scores.len());
        for (page, score) in scores {
            let Some((at, print)) = about.query_row([page], |row| Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?))).optional()? else { continue };
            // À pertinence voisine, la page lue récemment passe devant.
            let days = now.saturating_sub(at as u64) as f64 / 86_400.0;
            order.push((score + 0.0006 / (1.0 + days / 14.0), page, print));
        }
        order.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
        let mut read = self.base.prepare_cached("SELECT url, title, at, text FROM pages WHERE id = ?1")?;
        let mut seen = HashSet::new();
        let mut hits = Vec::new();
        for (_, page, print) in order {
            if hits.len() >= limit {
                break;
            }
            if !seen.insert(print) {
                continue; // la même page sous deux adresses
            }
            let (url, title, at, text): (String, String, i64, String) = read.query_row([page], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)))?;
            let excerpt = words::excerpt(&text, &terms, places.get(&page).copied().unwrap_or(0));
            hits.push(Hit { url, title, at: at as u64, excerpt });
        }
        Ok(hits)
    }

    // --------------------------------------------------------- le sens

    /// La prochaine page dont le sens n'est pas encore connu, et ses passages.
    pub fn unmeant(&self) -> Result<Option<(i64, i64, Vec<Part>)>> {
        let mut next = self.base.prepare_cached("SELECT id, hash, title, text FROM pages WHERE meant = 0 ORDER BY at DESC LIMIT 1")?;
        next.query_row([], |row| Ok((row.get(0)?, row.get(1)?, parts(&row.get::<_, String>(2)?, &row.get::<_, String>(3)?)))).optional()
    }

    /// Range les vecteurs d'une page, si elle est toujours là et inchangée.
    pub fn set_meaning(&mut self, page: i64, print: i64, places: &[usize], vectors: &[Vec<f32>]) -> Result<()> {
        let size = vectors.first().map_or(0, Vec::len) as i64;
        let deal = self.base.transaction()?;
        let known: Option<i64> = deal.query_row("SELECT value FROM meta WHERE key = 'size'", [], |row| row.get(0)).optional()?;
        if size > 0 && known != Some(size) {
            // Un autre modèle : ses vecteurs ne se comparent pas aux anciens.
            deal.execute("DELETE FROM vectors", [])?;
            deal.execute("UPDATE pages SET meant = 0 WHERE meant = 1", [])?;
            deal.execute("INSERT OR REPLACE INTO meta VALUES('size', ?1)", [size])?;
        }
        if deal.execute("UPDATE pages SET meant = 1 WHERE id = ?1 AND hash = ?2", [page, print])? == 1 {
            for (part, (place, vector)) in places.iter().zip(vectors).enumerate() {
                let data: Vec<u8> = squeeze(vector).into_iter().map(|value| value as u8).collect();
                deal.execute("INSERT OR REPLACE INTO vectors VALUES(?1, ?2, ?3, ?4)", params![page, part as i64, *place as i64, data])?;
            }
        }
        deal.commit()?;
        self.meanings = None;
        Ok(())
    }

    fn load_meanings(&self) -> Result<Meanings> {
        let mut meanings = Meanings { size: self.meta("size")?.unwrap_or(0) as usize, ..Default::default() };
        let mut all = self.base.prepare("SELECT page, place, data FROM vectors")?;
        let mut rows = all.query([])?;
        while let Some(row) = rows.next()? {
            let data = row.get_ref(2)?.as_blob().unwrap_or_default();
            if data.len() == meanings.size {
                meanings.owners.push((row.get(0)?, row.get::<_, i64>(1)? as u32));
                meanings.data.extend(data.iter().map(|byte| *byte as i8));
            }
        }
        Ok(meanings)
    }

    /// Rend la mémoire prise par les vecteurs.
    pub fn rest(&mut self) {
        self.meanings = None;
    }
}

/// Détruit la base et sa clé, ouvertes ou non.
pub fn destroy(file: &Path) -> std::result::Result<(), String> {
    let key = vault::destroy(file);
    let base = remove(file);
    key.and(base).map_err(|error| error.to_string())
}

fn remove(file: &Path) -> std::io::Result<()> {
    let mut journal = file.as_os_str().to_owned();
    journal.push("-journal");
    vault::gone(Path::new(&journal)).and(vault::gone(file))
}

/// Écrit les mots d'une page dans l'index, ou les en retire : FTS5 demande
/// alors exactement ce qui avait été écrit.
fn write_words(base: &Connection, away: bool, id: i64, title: &str, text: &str) -> Result<()> {
    let (name, name_bare) = words::fold(title);
    let (body, bare) = words::fold(text);
    let extra = format!("{name_bare}{bare}");
    if away {
        base.prepare_cached("INSERT INTO words(words, rowid, title, body, extra) VALUES('delete', ?1, ?2, ?3, ?4)")?.execute(params![id, name, body, extra])?;
    } else {
        base.prepare_cached("INSERT INTO words(rowid, title, body, extra) VALUES(?1, ?2, ?3, ?4)")?.execute(params![id, name, body, extra])?;
    }
    Ok(())
}

fn erase(base: &Connection, id: i64) -> Result<()> {
    let (title, text): (String, String) = base.query_row("SELECT title, text FROM pages WHERE id = ?1", [id], |row| Ok((row.get(0)?, row.get(1)?)))?;
    write_words(base, true, id, &title, &text)?;
    base.execute("DELETE FROM vectors WHERE page = ?1", [id])?;
    base.execute("DELETE FROM pages WHERE id = ?1", [id])?;
    Ok(())
}

/// Un vecteur normé sur un octet par nombre : quatre fois moins de place.
fn squeeze(vector: &[f32]) -> Vec<i8> {
    vector.iter().map(|value| (value * 127.0).round().clamp(-127.0, 127.0) as i8).collect()
}

/// Découpe une page en passages, répartis sur toute sa longueur.
pub(super) fn parts(title: &str, text: &str) -> Vec<Part> {
    let mut all: Vec<Part> = Vec::new();
    let mut at = 0;
    for block in text.split_inclusive('\n') {
        match all.last_mut() {
            Some(part) if part.text.len() + block.len() <= PART => part.text.push_str(block),
            _ => {
                // Un bloc très long est coupé à son tour.
                let mut from = 0;
                while from < block.len() {
                    let to = if block.len() - from <= PART * 2 { block.len() } else { words::floor(block, from + PART) };
                    all.push(Part { place: at + from, text: block[from..to].to_string() });
                    from = to;
                }
            }
        }
        at += block.len();
    }
    if all.len() > PARTS {
        let step = all.len() as f64 / PARTS as f64;
        let chosen: HashSet<usize> = (0..PARTS).map(|index| (index as f64 * step) as usize).collect();
        let mut index = 0;
        all.retain(|_| {
            index += 1;
            chosen.contains(&(index - 1))
        });
    }
    // Le titre seul dit souvent le sujet mieux que tout un passage.
    all.push(Part { place: 0, text: title.to_string() });
    all
}
