//! Les mots : comment un texte devient des mots cherchables, comment une
//! question devient une requête, et quel passage montrer.
//!
//! Tout passe par la même fonte (`tokens`) : minuscules, accents ôtés, points
//! voyelles de l'hébreu et de l'arabe ôtés, lettres finales hébraïques et
//! variantes d'alef ramenées à une seule forme. Le texte d'origine n'est jamais
//! modifié : on garde la place de chaque mot pour pouvoir le montrer.

use std::ops::Range;

/// À augmenter quand la fonte change : l'index des mots est alors refait.
pub const FOLD_VERSION: i64 = 1;

/// Signes posés sur (ou dans) un mot, sans valeur pour la recherche.
fn silent(c: char) -> bool {
    matches!(c,
        '\u{0300}'..='\u{036F}' // accents combinants
        | '\u{0591}'..='\u{05BD}' | '\u{05BF}' | '\u{05C1}' | '\u{05C2}' | '\u{05C4}' | '\u{05C5}' | '\u{05C7}' // hébreu
        | '\u{05F3}' | '\u{05F4}' // geresh, gershayim (צה״ל)
        | '\u{0610}'..='\u{061A}' | '\u{064B}'..='\u{065F}' | '\u{0670}' | '\u{0640}' // arabe
        | '\u{00AD}' | '\u{200C}'..='\u{200F}' | '\u{2060}' | '\u{FEFF}')
}

fn cjk(c: char) -> bool {
    matches!(c, '\u{3040}'..='\u{30FF}' | '\u{3400}'..='\u{4DBF}' | '\u{4E00}'..='\u{9FFF}' | '\u{F900}'..='\u{FAFF}')
}

fn hebrew(c: char) -> bool {
    matches!(c, 'א'..='ת')
}

fn arabic(c: char) -> bool {
    matches!(c, '\u{0621}'..='\u{064A}' | '\u{0671}'..='\u{06D3}')
}

fn fold_char(c: char, out: &mut String) {
    if c.is_ascii() {
        out.push(c.to_ascii_lowercase());
        return;
    }
    for c in c.to_lowercase() {
        if silent(c) {
            continue;
        }
        let plain = match c {
            'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' | 'ă' | 'ą' => "a",
            'æ' => "ae",
            'ç' | 'ć' | 'ĉ' | 'ċ' | 'č' => "c",
            'ď' | 'đ' | 'ð' => "d",
            'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ĕ' | 'ė' | 'ę' | 'ě' => "e",
            'ĝ' | 'ğ' | 'ġ' | 'ģ' => "g",
            'ĥ' | 'ħ' => "h",
            'ì' | 'í' | 'î' | 'ï' | 'ĩ' | 'ī' | 'ĭ' | 'į' | 'ı' => "i",
            'ĵ' => "j",
            'ķ' => "k",
            'ĺ' | 'ļ' | 'ľ' | 'ŀ' | 'ł' => "l",
            'ñ' | 'ń' | 'ņ' | 'ň' | 'ŉ' => "n",
            'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'ō' | 'ŏ' | 'ő' => "o",
            'œ' => "oe",
            'ŕ' | 'ŗ' | 'ř' => "r",
            'ś' | 'ŝ' | 'ş' | 'š' | 'ș' => "s",
            'ß' => "ss",
            'ţ' | 'ť' | 'ŧ' | 'ț' => "t",
            'þ' => "th",
            'ù' | 'ú' | 'û' | 'ü' | 'ũ' | 'ū' | 'ŭ' | 'ů' | 'ű' | 'ų' => "u",
            'ŵ' => "w",
            'ý' | 'ÿ' | 'ŷ' => "y",
            'ź' | 'ż' | 'ž' => "z",
            'ך' => "כ",
            'ם' => "מ",
            'ן' => "נ",
            'ף' => "פ",
            'ץ' => "צ",
            'أ' | 'إ' | 'آ' | 'ٱ' => "ا",
            'ى' | 'ئ' | 'ی' => "ي",
            'ة' => "ه",
            'ؤ' => "و",
            'ک' => "ك",
            _ => {
                match c {
                    '٠'..='٩' => out.push((b'0' + (c as u32 - '٠' as u32) as u8) as char),
                    _ => out.push(c),
                }
                continue;
            }
        };
        out.push_str(plain);
    }
}

/// Chaque mot du texte, fondu, avec sa place dans l'original. S'arrête quand
/// `each` rend faux.
pub fn tokens(text: &str, mut each: impl FnMut(&str, Range<usize>) -> bool) {
    let mut word = String::new();
    let mut start = 0;
    let mut end = 0;
    for (at, c) in text.char_indices() {
        // (un guillemet droit au milieu d'un mot hébreu : צה"ל au clavier)
        let inside = matches!(c, '"' | '\'') && word.chars().last().is_some_and(hebrew) && text[at + 1..].chars().next().is_some_and(hebrew);
        if silent(c) || inside {
            if !word.is_empty() {
                end = at + c.len_utf8();
            }
            continue;
        }
        let single = cjk(c);
        if !word.is_empty() && (single || !c.is_alphanumeric()) {
            if !each(&word, start..end) {
                return;
            }
            word.clear();
        }
        if c.is_alphanumeric() {
            if word.is_empty() {
                start = at;
            }
            fold_char(c, &mut word);
            end = at + c.len_utf8();
            if single {
                if !each(&word, start..end) {
                    return;
                }
                word.clear();
            }
        }
    }
    if !word.is_empty() {
        each(&word, start..end);
    }
}

/// Les formes sans préfixe collé d'un mot hébreu ou arabe : « בטחינה » (avec
/// du tahini) se trouve aussi en cherchant « טחינה ».
pub fn bare_forms(word: &str, mut each: impl FnMut(&str)) {
    let Some(first) = word.chars().next() else { return };
    let count = word.chars().count();
    if hebrew(first) {
        let mut rest = word;
        for _ in 0..2 {
            let Some(letter) = rest.chars().next().filter(|c| "והבלכמש".contains(*c)) else { return };
            rest = &rest[letter.len_utf8()..];
            if rest.chars().count() < 3 {
                return;
            }
            each(rest);
        }
    } else if arabic(first) {
        for prefix in ["وال", "بال", "كال", "فال", "ال", "لل"] {
            if let Some(rest) = word.strip_prefix(prefix) {
                if rest.chars().count() >= 2 {
                    each(rest);
                }
                return;
            }
        }
        if count >= 4 && "وبلفك".contains(first) {
            each(&word[first.len_utf8()..]);
        }
    }
}

/// Le texte fondu, et à part les formes sans préfixe (moins de poids).
pub fn fold(text: &str) -> (String, String) {
    let mut plain = String::with_capacity(text.len());
    let mut bare = String::new();
    tokens(text, |word, _| {
        if word.len() <= 80 {
            plain.push_str(word);
            plain.push(' ');
            bare_forms(word, |form| {
                bare.push_str(form);
                bare.push(' ');
            });
        }
        true
    });
    (plain, bare)
}

/// Mots trop courants pour aider, déjà fondus (français, anglais, hébreu, arabe).
const COMMON: &str = " a ai as au aux avec c ca ce ces cette comme d dans de des du elle en est et eu il ils j je l la le les leur lui m ma mais me mes mon n ne nos notre nous on ou par pas plus pour qu que qui quoi s sa se ses si son sont sur t ta te tes ton tu un une vos votre vous y \
 about an and are be but by can did do does for from had has have he her his how i in is it its my no not of on or our she so that the their them there they this to was we were what when where which who why will with you your \
 של את על עמ זה זו זאת אני הוא היא לא כנ גמ או אל כל מה מי כי אבל יש אינ הנ אנחנו \
 في من علي عن الي هذا هذه التي الذي ان او ما لا هو هي مع كان ";

/// Un mot cherché : ses formes fondues, et s'il suffit d'un début de mot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Term {
    pub forms: Vec<String>,
    pub prefix: bool,
}

impl Term {
    pub fn matches(&self, word: &str) -> bool {
        let hit = |word: &str| self.forms.iter().any(|form| if self.prefix { word.starts_with(form.as_str()) } else { word == form });
        if hit(word) {
            return true;
        }
        let mut found = false;
        bare_forms(word, |form| found |= hit(form));
        found
    }

    /// « (tahini OR tahini*) » : le mot exact pèse plus que le début de mot.
    fn expression(&self) -> String {
        let mut parts = Vec::new();
        for form in &self.forms {
            parts.push(format!("\"{form}\""));
            if self.prefix {
                parts.push(format!("\"{form}\"*"));
            }
        }
        format!("({})", parts.join(" OR "))
    }
}

/// Les mots qui comptent dans une question.
pub fn terms(query: &str) -> Vec<Term> {
    let mut words: Vec<String> = Vec::new();
    tokens(query, |word, _| {
        if !words.iter().any(|known| known == word) && word.len() <= 80 {
            words.push(word.to_string());
        }
        words.len() < 24
    });
    let last = words.last().cloned();
    let useful: Vec<String> = words.iter().filter(|word| !COMMON.contains(&format!(" {word} "))).cloned().collect();
    let words = if useful.is_empty() { words } else { useful };
    words
        .into_iter()
        .take(8)
        .map(|word| {
            let count = word.chars().count();
            let prefix = count >= 3 || (Some(&word) == last.as_ref() && count >= 2);
            let mut forms = Vec::new();
            // Pluriel léger : « recettes » trouve aussi « recette ».
            let single = word.strip_suffix(['s', 'x']).filter(|rest| rest.is_ascii() && rest.len() >= 4 && !rest.ends_with('s'));
            forms.push(single.unwrap_or(&word).to_string());
            bare_forms(&word, |form| forms.push(form.to_string()));
            Term { forms, prefix }
        })
        .collect()
}

/// Une question sans ses mots passe-partout, pour le modèle : il fait la
/// moyenne des mots, et « à faire du » y noierait « pain ».
pub fn gist(query: &str) -> String {
    let mut kept: Vec<&str> = Vec::new();
    tokens(query, |word, place| {
        if !COMMON.contains(&format!(" {word} ")) {
            kept.push(&query[place]);
        }
        true
    });
    if kept.is_empty() { query.to_string() } else { kept.join(" ") }
}

/// La requête FTS5 : tous les mots, ou au moins `least` d'entre eux.
pub fn expression(terms: &[Term], least: usize) -> String {
    let parts: Vec<String> = terms.iter().map(Term::expression).collect();
    if least >= parts.len() {
        return parts.join(" AND ");
    }
    let mut groups = Vec::new();
    for mask in 0u32..(1 << parts.len()) {
        if mask.count_ones() as usize == least {
            let group: Vec<&str> = parts.iter().enumerate().filter(|(index, _)| mask & (1 << index) != 0).map(|(_, part)| part.as_str()).collect();
            groups.push(format!("({})", group.join(" AND ")));
        }
    }
    groups.join(" OR ")
}

/// Le passage à montrer : du texte d'origine, et les mots trouvés dedans.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Excerpt {
    pub text: String,
    pub marks: Vec<Range<usize>>,
    /// Les mots exacts de la page pour y aller (`#:~:text=`), s'il y en a.
    pub anchor: String,
}

const EXCERPT: usize = 190; // en caractères
const LEAD: usize = 45;

/// Le passage qui réunit le plus de mots cherchés. `from` : où commencer à
/// regarder quand aucun mot n'y est (recherche par le sens).
pub fn excerpt(text: &str, terms: &[Term], from: usize) -> Excerpt {
    let mut found: Vec<(Range<usize>, usize)> = Vec::new();
    tokens(text, |word, place| {
        if let Some(term) = terms.iter().position(|term| term.matches(word)) {
            found.push((place, term));
        }
        found.len() < 400
    });
    // La fenêtre qui réunit le plus de mots différents ; à égalité la première.
    let mut best = (0usize, 0usize, 0usize); // mots différents, début, fin
    for (first, (place, _)) in found.iter().enumerate() {
        let mut seen = 0u32;
        let mut last = first;
        for (index, (other, term)) in found.iter().enumerate().skip(first) {
            if other.end - place.start > EXCERPT {
                break;
            }
            seen |= 1 << term;
            last = index;
        }
        let score = seen.count_ones() as usize;
        if score > best.0 {
            best = (score, first, last);
        }
        if best.0 == terms.len() {
            break;
        }
    }
    let center = if best.0 > 0 { found[best.1].0.start } else { floor(text, from) };
    let lead = if best.0 > 0 { LEAD } else { 0 };
    // Le début du bloc si on en est près, sinon un début de mot.
    let mut start = center;
    for (at, c) in text[..center].char_indices().rev().take(lead) {
        if c == '\n' {
            break;
        }
        start = at;
    }
    let cut = start > 0 && !text[..start].ends_with('\n') && start < center;
    if cut {
        if let Some(space) = text[start..center].find(char::is_whitespace) {
            start += space + 1;
            start = ceil(text, start);
        } else {
            start = center;
        }
    }
    let mut end = text[start..].char_indices().nth(EXCERPT).map_or(text.len(), |(at, _)| start + at);
    if end < text.len() {
        if let Some(space) = text[start..end].rfind(char::is_whitespace).filter(|space| *space > 60) {
            end = start + space;
        }
    }
    // Recopié sur une ligne, espaces réduits, places des mots suivies.
    let mut out = String::new();
    if start > 0 && !text[..start].ends_with('\n') {
        out.push('…');
        out.push(' ');
    }
    let mut marks: Vec<Range<usize>> = Vec::new();
    let mut inside: Option<(usize, usize)> = None;
    let mut next = found.iter().filter(|(place, _)| place.start >= start && place.end <= end).peekable();
    for (at, c) in text[start..end].char_indices() {
        let at = start + at;
        if let Some((open, close)) = inside {
            if at >= close {
                marks.push(open..out.len());
                inside = None;
            }
        }
        if inside.is_none() && next.peek().is_some_and(|(place, _)| place.start == at) {
            if let Some((place, _)) = next.next() {
                inside = Some((out.len(), place.end));
            }
        }
        if c == '\n' {
            let kept = out.trim_end().len();
            out.truncate(kept);
            if out.ends_with(|c: char| c.is_alphanumeric()) {
                out.push_str(" ·");
            }
            out.push(' ');
        } else if c.is_whitespace() {
            if !out.ends_with(' ') {
                out.push(' ');
            }
        } else if !c.is_control() && !matches!(c, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}') {
            out.push(c);
        }
    }
    if let Some((open, _)) = inside {
        marks.push(open..out.len());
    }
    if end < text.len() {
        out.push('…');
    }
    // On visera l'endroit où les mots se serrent le plus, dans un même bloc.
    let window = if best.0 > 0 { &found[best.1..=best.2] } else { &[] };
    let close = |place: &Range<usize>| {
        let near = window.iter().filter(|(other, _)| other.start >= place.start && other.end - place.start <= 80 && !text[place.start..other.end].contains('\n'));
        near.fold(0u32, |seen, (_, term)| seen | 1 << term).count_ones()
    };
    let target = window.iter().rev().max_by_key(|(place, _)| close(place));
    let anchor = target.map(|(place, _)| anchor(text, place)).unwrap_or_default();
    Excerpt { text: out, marks, anchor }
}

/// Quelques mots de suite autour du mot trouvé, dans son bloc : assez pour que
/// le navigateur tombe sur le bon endroit, exactement comme dans la page.
fn anchor(text: &str, place: &Range<usize>) -> String {
    let block = text[..place.start].rfind('\n').map_or(0, |at| at + 1);
    let stop = text[place.end..].find('\n').map_or(text.len(), |at| place.end + at);
    let mut start = place.start;
    if let Some(at) = text[block..place.start].rfind(char::is_whitespace) {
        start = ceil(text, block + at + 1);
    } else if place.start - block < 40 {
        start = block;
    }
    let mut end = place.end;
    let mut words = 0;
    for (at, c) in text[place.end..stop].char_indices() {
        if c.is_whitespace() {
            words += 1;
            if words == 5 {
                break;
            }
        }
        end = place.end + at + c.len_utf8();
    }
    text[start..end].trim().to_string()
}

pub fn floor(text: &str, at: usize) -> usize {
    (0..=at.min(text.len())).rev().find(|at| text.is_char_boundary(*at)).unwrap_or(0)
}

fn ceil(text: &str, at: usize) -> usize {
    (at.min(text.len())..=text.len()).find(|at| text.is_char_boundary(*at)).unwrap_or(text.len())
}

/// L'adresse qui mène au passage. Rien si la page a déjà son ancre `#` : on ne
/// casse pas une adresse dont la page se sert (`#/route`).
pub fn passage_url(url: &str, anchor: &str) -> String {
    if anchor.is_empty() || url.contains('#') {
        return url.to_string();
    }
    let mut out = format!("{url}#:~:text=");
    for byte in anchor.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'~') {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// L'adresse sans le repère de passage, si elle en porte un.
pub fn without_passage(url: &str) -> &str {
    url.split_once("#:~:").map_or_else(|| url.split_once(":~:").map_or(url, |(left, _)| left), |(left, _)| left)
}
