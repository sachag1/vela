//! « Les liens de github.com s'ouvrent dans Travail » : quelle règle vaut pour
//! une adresse. Un site couvre ses sous-domaines ; un chemin, s'il y en a un,
//! tout ce qui commence par lui. La première règle qui correspond l'emporte.

use serde::{Deserialize, Serialize};

use crate::store::host_of;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LinkRule {
    /// `github.com`, `localhost:3000` ou `github.com/vela` : voir `clean_site`.
    pub site: String,
    /// L'identifiant de l'espace.
    pub space: String,
}

/// Ce que la personne a tapé ou collé, ramené à un site et son chemin ; `None`
/// si ce n'en est pas un.
pub fn clean_site(text: &str) -> Option<String> {
    let text = text.trim();
    let rest = match text.split_once("://") {
        Some((scheme, rest)) if scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https") => rest,
        Some(_) => return None,
        None => text,
    };
    let host = host_of(rest).to_lowercase();
    let host = host.strip_prefix("*.").unwrap_or(&host);
    let host = host.strip_prefix("www.").unwrap_or(host).trim_matches('.');
    let (name, port) = host.split_once(':').map_or((host, None), |(name, port)| (name, Some(port)));
    let named = (name.contains('.') && !name.contains("..")) || name == "localhost";
    let letters = name.chars().all(|c| c.is_alphanumeric() || matches!(c, '-' | '.' | '_'));
    let port_ok = port.is_none_or(|port| port.parse::<u16>().is_ok());
    if !named || !letters || !port_ok {
        return None;
    }
    let path = path_of(rest).trim_end_matches('/');
    (!path.contains(char::is_whitespace)).then(|| format!("{host}{path}"))
}

/// Le chemin d'une adresse, sans ce qui suit « ? » ou « # ».
fn path_of(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let rest = &rest[..rest.find(['?', '#']).unwrap_or(rest.len())];
    rest.find('/').map_or("", |start| &rest[start..])
}

fn starts(text: &str, with: &str) -> bool {
    text.get(..with.len()).is_some_and(|start| start.eq_ignore_ascii_case(with))
}

fn matches(site: &str, url: &str) -> bool {
    if site.is_empty() || !(starts(url, "http://") || starts(url, "https://")) {
        return false;
    }
    let (wanted, path) = site.split_at(site.find('/').unwrap_or(site.len()));
    let host = host_of(url).to_lowercase();
    let mut host = host.as_str();
    // (sans port dans la règle, tous conviennent)
    if !wanted.contains(':') {
        host = host.split_once(':').map_or(host, |(name, _)| name);
    }
    let host = host.trim_end_matches('.');
    let on_site = host == wanted || host.strip_suffix(wanted).is_some_and(|start| start.ends_with('.'));
    // Un chemin s'arrête sur un « / » : github.com/vela ne prend pas /velours.
    let there = path_of(url);
    on_site && starts(there, path) && (path.is_empty() || matches!(there.as_bytes().get(path.len()), None | Some(b'/')))
}

/// La règle qui vaut pour cette adresse. Celles dont l'espace n'existe plus
/// sont passées.
pub fn find<'a>(rules: &'a [LinkRule], url: &str, exists: impl Fn(&str) -> bool) -> Option<&'a LinkRule> {
    rules.iter().find(|rule| exists(&rule.space) && matches(&rule.site, url))
}

/// Ajoute une règle, ou change l'espace de celle qui vise déjà ce site. Une
/// règle plus précise passe devant celle qui la couvre, sans quoi elle ne
/// servirait jamais.
pub fn set(rules: &mut Vec<LinkRule>, site: &str, space: &str) {
    if let Some(rule) = rules.iter_mut().find(|rule| rule.site.eq_ignore_ascii_case(site)) {
        rule.space = space.to_string();
        return;
    }
    let address = format!("https://{site}");
    let index = rules.iter().position(|rule| matches(&rule.site, &address)).unwrap_or(rules.len());
    rules.insert(index, LinkRule { site: site.to_string(), space: space.to_string() });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rules(list: &[(&str, &str)]) -> Vec<LinkRule> {
        let mut rules = Vec::new();
        list.iter().for_each(|(site, space)| set(&mut rules, site, space));
        rules
    }

    fn space<'a>(rules: &'a [LinkRule], url: &str) -> Option<&'a str> {
        find(rules, url, |_| true).map(|rule| rule.space.as_str())
    }

    #[test]
    fn sites_are_cleaned() {
        for (text, site) in [
            (" https://www.GitHub.com/ ", "github.com"),
            ("github.com/Vela/?tab=1#x", "github.com/Vela"),
            ("*.example.co.il", "example.co.il"),
            ("http://moi:secret@localhost:3000/app", "localhost:3000/app"),
            ("192.168.1.1", "192.168.1.1"),
            ("école.fr", "école.fr"),
        ] {
            assert_eq!(clean_site(text).as_deref(), Some(site), "{text}");
        }
        for text in ["", "  ", "github", "deux mots.fr", "file:///c:/a.html", "a..b", "x.fr:port", "javascript:alert(1)", "/chemin", "x.fr/a b"] {
            assert_eq!(clean_site(text), None, "{text}");
        }
    }

    #[test]
    fn domain_subdomains_and_path() {
        let list = rules(&[("github.com", "a"), ("docs.example.com/equipe", "b"), ("localhost:3000", "c")]);
        assert_eq!(space(&list, "https://github.com"), Some("a"));
        assert_eq!(space(&list, "HTTPS://www.GitHub.com:443/x?y#z"), Some("a"));
        assert_eq!(space(&list, "https://gist.github.com/x"), Some("a"));
        assert_eq!(space(&list, "https://notgithub.com/"), None);
        assert_eq!(space(&list, "https://github.com.evil.example/"), None);
        assert_eq!(space(&list, "https://github.com@evil.example/"), None);
        assert_eq!(space(&list, "https://evil.example/?u=github.com"), None);
        assert_eq!(space(&list, "file:///github.com/x"), None);
        assert_eq!(space(&list, "https://docs.example.com/Equipe/1"), Some("b"));
        assert_eq!(space(&list, "https://docs.example.com/equipe?x=1"), Some("b"));
        assert_eq!(space(&list, "https://docs.example.com/equipement"), None);
        assert_eq!(space(&list, "https://docs.example.com/é"), None);
        assert_eq!(space(&list, "http://localhost:3000/"), Some("c"));
        assert_eq!(space(&list, "http://localhost:4000/"), None);
    }

    #[test]
    fn first_match_wins_and_lost_spaces_are_skipped() {
        let mut list = rules(&[("example.com", "a"), ("docs.example.com", "b"), ("docs.example.com/x", "c")]);
        assert_eq!(space(&list, "https://docs.example.com/x/1"), Some("c"));
        assert_eq!(space(&list, "https://docs.example.com/"), Some("b"));
        assert_eq!(find(&list, "https://docs.example.com/", |space| space == "a").unwrap().space, "a");
        assert!(find(&list, "https://docs.example.com/", |_| false).is_none());
        set(&mut list, "example.com", "d");
        assert_eq!((list.len(), space(&list, "https://example.com/")), (3, Some("d")));
    }
}
