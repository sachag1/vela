//! Le zoom des pages : les paliers de Chrome, et le facteur retenu pour chaque
//! site (un fichier local, jamais en navigation privée).

use std::{collections::HashMap, fs};

use crate::store;

/// Les paliers de Chrome, de 25 % à 500 %.
pub const STEPS: [f64; 17] =
    [0.25, 0.33, 0.5, 0.67, 0.75, 0.8, 0.9, 1.0, 1.1, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0, 4.0, 5.0];
/// Combien de sites on retient, au plus.
const MAX_HOSTS: usize = 2000;

/// Le palier suivant (ou précédent) à partir d'un facteur quelconque (la
/// molette de la page peut laisser un facteur hors palier).
pub fn step(current: f64, up: bool) -> f64 {
    let current = if current.is_finite() { current } else { 1.0 };
    if up {
        STEPS.iter().copied().find(|step| *step > current + 0.001).unwrap_or(STEPS[STEPS.len() - 1])
    } else {
        STEPS.iter().rev().copied().find(|step| *step < current - 0.001).unwrap_or(STEPS[0])
    }
}

/// « 125 % ».
pub fn percent(factor: f64) -> String {
    format!("{} %", (factor * 100.0).round() as i32)
}

pub fn same(a: f64, b: f64) -> bool {
    (a - b).abs() < 0.001
}

/// Ce qu'on retient : un facteur par site, et celui de chaque page ouverte.
#[derive(Default)]
pub struct Zoom {
    pub hosts: HashMap<String, f64>,
    pub tabs: HashMap<u64, f64>,
}

impl Zoom {
    pub fn load(persist: bool) -> Self {
        let mut zoom = Self::default();
        if persist {
            if let Ok(text) = fs::read_to_string(store::data_dir().join("zoom.tsv")) {
                zoom.hosts = parse(&text);
            }
        }
        zoom
    }

    pub fn for_host(&self, host: &str) -> f64 {
        self.hosts.get(host).copied().unwrap_or(1.0)
    }

    /// Retient le facteur d'un site (100 % : on l'oublie) ; vrai si cela a changé.
    pub fn remember(&mut self, host: &str, factor: f64) -> bool {
        if host.is_empty() {
            return false;
        }
        let factor = factor.clamp(0.25, 5.0);
        if same(self.for_host(host), factor) {
            return false;
        }
        if same(factor, 1.0) {
            self.hosts.remove(host);
        } else if self.hosts.len() < MAX_HOSTS || self.hosts.contains_key(host) {
            self.hosts.insert(host.to_string(), factor);
        }
        true
    }

    pub fn save(&self) {
        let _ = fs::write(store::data_dir().join("zoom.tsv"), serialize(&self.hosts));
    }
}

/// Lit le fichier : une ligne « site, tabulation, facteur » ; ce qui est
/// illisible ou hors limites est ignoré.
pub fn parse(text: &str) -> HashMap<String, f64> {
    text.lines()
        .filter_map(|line| {
            let (host, factor) = line.split_once('\t')?;
            let factor: f64 = factor.trim().parse().ok()?;
            (!host.is_empty() && factor.is_finite() && (0.25..=5.0).contains(&factor) && !same(factor, 1.0))
                .then(|| (host.to_string(), factor))
        })
        .take(MAX_HOSTS)
        .collect()
}

pub fn serialize(hosts: &HashMap<String, f64>) -> String {
    let mut lines: Vec<String> = hosts.iter().map(|(host, factor)| format!("{host}\t{factor}")).collect();
    lines.sort();
    lines.join("\n") + "\n"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_follow_chrome() {
        assert_eq!(step(1.0, true), 1.1);
        assert_eq!(step(1.0, false), 0.9);
        assert_eq!(step(5.0, true), 5.0);
        assert_eq!(step(0.25, false), 0.25);
        // Hors palier (molette) : on rejoint le palier voisin.
        assert_eq!(step(1.05, true), 1.1);
        assert_eq!(step(1.05, false), 1.0);
        assert_eq!(step(f64::NAN, true), 1.1);
    }

    #[test]
    fn percent_label() {
        assert_eq!(percent(1.25), "125 %");
        assert_eq!(percent(0.33), "33 %");
    }

    #[test]
    fn remember_and_file_round_trip() {
        let mut zoom = Zoom::default();
        assert!(zoom.remember("example.org", 1.5));
        assert!(!zoom.remember("example.org", 1.5));
        assert!(!zoom.remember("", 2.0));
        assert_eq!(zoom.for_host("example.org"), 1.5);
        assert_eq!(zoom.for_host("other.net"), 1.0);
        assert_eq!(parse(&serialize(&zoom.hosts)), zoom.hosts);
        // Revenir à 100 % oublie le site.
        assert!(zoom.remember("example.org", 1.0));
        assert!(zoom.hosts.is_empty());
    }

    #[test]
    fn parse_ignores_garbage() {
        let hosts = parse("a.com\t1.25\nbad\nb.com\tx\nc.com\t99\nd.com\t1\n\t2\n");
        assert_eq!(hosts.len(), 1);
        assert_eq!(hosts["a.com"], 1.25);
    }
}
