//! La traduction d'une page par Google : on rouvre la même page sur
//! `<hôte transformé>.translate.goog`, dans le même onglet. Que des fonctions
//! pures (la transformation et son inverse), testées plus bas.

/// Le suffixe des pages traduites.
const SUFFIX: &str = ".translate.goog";
/// Les hôtes qu'on ne traduit pas : réseau local.
const LOCAL_ENDS: [&str; 6] = [".local", ".lan", ".internal", ".home", ".localdomain", ".localhost"];

/// Découpe `https://hôte:port/chemin?x#y` en (schéma, autorité, reste).
fn split(url: &str) -> Option<(&str, &str, &str)> {
    let (scheme, rest) = url.split_once("://")?;
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    Some((scheme, &rest[..end], &rest[end..]))
}

/// Le nom d'hôte seul (sans identifiants ni port), en minuscules.
fn host_only(authority: &str) -> Option<String> {
    if authority.contains('@') || authority.starts_with('[') {
        return None;
    }
    let host = authority.split(':').next()?.trim_end_matches('.').to_ascii_lowercase();
    (!host.is_empty()).then_some(host)
}

/// Un nom de domaine « public » : pas une IP, pas un hôte local ni sans point.
fn public_host(host: &str) -> bool {
    let numeric = host.chars().all(|c| c.is_ascii_digit() || c == '.');
    let valid = host.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.');
    valid
        && !numeric
        && host.contains('.')
        && host != "localhost"
        && !LOCAL_ENDS.iter().any(|end| host.ends_with(end))
}

/// L'adresse de la page traduite vers `lang`, ou `None` si la page ne s'y
/// prête pas (fichier, réseau local, identifiants, déjà traduite).
pub fn translate_url(url: &str, lang: &str) -> Option<String> {
    let (scheme, authority, rest) = split(url.trim())?;
    if !scheme.eq_ignore_ascii_case("http") && !scheme.eq_ignore_ascii_case("https") {
        return None;
    }
    let host = host_only(authority)?;
    if !public_host(&host) || host.ends_with(SUFFIX) {
        return None;
    }
    if lang.len() < 2 || lang.len() > 8 || !lang.chars().all(|c| c.is_ascii_alphabetic() || c == '-') {
        return None;
    }
    let (before, fragment) = match rest.split_once('#') {
        Some((before, fragment)) => (before, Some(fragment)),
        None => (rest, None),
    };
    let (path, query) = match before.split_once('?') {
        Some((path, query)) => (path, Some(query)),
        None => (before, None),
    };
    let path = if path.is_empty() { "/" } else { path };
    let mut out = format!("https://{}{}{}", host.replace('-', "--").replace('.', "-"), SUFFIX, path);
    out.push('?');
    if let Some(query) = query.filter(|q| !q.is_empty()) {
        out.push_str(query);
        out.push('&');
    }
    out.push_str(&format!("_x_tr_sl=auto&_x_tr_tl={lang}"));
    if let Some(fragment) = fragment {
        out.push('#');
        out.push_str(fragment);
    }
    Some(out)
}

/// Une page déjà traduite ?
pub fn is_translated(url: &str) -> bool {
    split(url).and_then(|(_, authority, _)| host_only(authority)).is_some_and(|host| host.ends_with(SUFFIX))
}

/// L'adresse d'origine d'une page traduite (sans les réglages de traduction).
/// Le port d'origine, s'il y en avait un, est perdu par la transformation.
pub fn original_url(url: &str) -> Option<String> {
    let (_, authority, rest) = split(url.trim())?;
    let host = host_only(authority)?;
    let encoded = host.strip_suffix(SUFFIX)?;
    if encoded.is_empty() {
        return None;
    }
    let host = encoded.replace("--", "\u{0}").replace('-', ".").replace('\u{0}', "-");
    let (before, fragment) = match rest.split_once('#') {
        Some((before, fragment)) => (before, Some(fragment)),
        None => (rest, None),
    };
    let (path, query) = match before.split_once('?') {
        Some((path, query)) => (path, query),
        None => (before, ""),
    };
    let kept: Vec<&str> = query.split('&').filter(|p| !p.is_empty() && !p.starts_with("_x_tr_")).collect();
    let mut out = format!("https://{}{}", host, if path.is_empty() { "/" } else { path });
    if !kept.is_empty() {
        out.push('?');
        out.push_str(&kept.join("&"));
    }
    if let Some(fragment) = fragment {
        out.push('#');
        out.push_str(fragment);
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_rule() {
        assert_eq!(
            translate_url("https://www.exemple-site.co.uk/a/b?x=1#top", "fr").unwrap(),
            "https://www-exemple--site-co-uk.translate.goog/a/b?x=1&_x_tr_sl=auto&_x_tr_tl=fr#top"
        );
        assert_eq!(
            translate_url("http://example.com:8080", "en").unwrap(),
            "https://example-com.translate.goog/?_x_tr_sl=auto&_x_tr_tl=en"
        );
    }

    #[test]
    fn refuses_what_is_not_public() {
        for url in [
            "http://localhost:3000/", "https://127.0.0.1/", "https://192.168.1.2/", "https://[::1]/",
            "file:///C:/a.html", "https://user:pw@example.com/", "https://nas.local/", "https://box.lan/",
            "https://intranet/", "about:blank", "https://exemple.translate.goog/", "ftp://example.com/",
        ] {
            assert!(translate_url(url, "fr").is_none(), "{url}");
        }
        assert!(translate_url("https://example.com/", "f r").is_none());
    }

    #[test]
    fn round_trip() {
        for url in [
            "https://www.exemple-site.co.uk/a/b?x=1#top",
            "https://example.com/",
            "https://a--b.example.org/p?q=1&r=2",
        ] {
            let translated = translate_url(url, "fr").unwrap();
            assert!(is_translated(&translated));
            assert_eq!(original_url(&translated).unwrap(), url);
        }
        assert!(original_url("https://example.com/").is_none());
        assert!(!is_translated("https://example.com/"));
    }
}
