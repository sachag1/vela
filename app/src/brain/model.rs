//! Le modèle de plongements, lu dans le fichier « vela-brain » (voir
//! `tools/brain/convert.py`) : des vecteurs statiques par jeton, la moyenne de
//! ceux d'un texte fait son vecteur. Aucun calcul lourd, aucune carte graphique.
//! Les jetons et leurs scores sont gardés en mémoire (une dizaine de Mo) tant
//! qu'on s'en sert ; les lignes de la table sont lues dans le fichier, à la demande.

use std::fs::File;
use std::io::{self, Read};
use std::os::windows::fs::FileExt;
use std::path::Path;

/// La dimension des vecteurs rendus.
pub const DIM: usize = 256;

const MAGIC: &[u8; 8] = b"VELABRN1";
/// Ce qu'un caractère inconnu coûte de plus que le pire jeton (comme SentencePiece).
const UNKNOWN_PENALTY: f32 = 10.0;
/// Au-delà, le texte est coupé : un onglet n'en dit pas plus.
const MAX_BYTES: usize = 4000;
const SPACE: char = '\u{2581}';

pub struct Model {
    file: File,
    count: usize,
    unknown: u32,
    /// Où commence chaque jeton dans `bytes` (un de plus que de jetons).
    starts: Vec<u32>,
    bytes: Vec<u8>,
    scores: Vec<f32>,
    floor: f32,
    rows_at: u64,
}

fn bad(what: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, what.to_string())
}

fn words(file: &mut File, count: usize) -> io::Result<Vec<[u8; 4]>> {
    let mut raw = vec![0u8; count * 4];
    file.read_exact(&mut raw)?;
    Ok(raw.chunks_exact(4).map(|chunk| [chunk[0], chunk[1], chunk[2], chunk[3]]).collect())
}

impl Model {
    pub fn open(path: &Path) -> io::Result<Self> {
        let mut file = File::open(path)?;
        let length = file.metadata()?.len();
        let mut head = [0u8; 24];
        file.read_exact(&mut head)?;
        let field = |at: usize| u32::from_le_bytes([head[at], head[at + 1], head[at + 2], head[at + 3]]);
        let (count, dim, bits, unknown) = (field(8) as usize, field(12) as usize, field(16), field(20));
        if &head[..8] != MAGIC || dim != DIM || bits != 4 || count == 0 || count > 4_000_000 {
            return Err(bad("vela-brain: unknown format"));
        }
        let starts: Vec<u32> = words(&mut file, count + 1)?.into_iter().map(u32::from_le_bytes).collect();
        let text = starts[count] as usize;
        if starts.windows(2).any(|pair| pair[0] > pair[1]) || text as u64 > length {
            return Err(bad("vela-brain: broken token table"));
        }
        let padded = text + (4 - text % 4) % 4;
        let mut bytes = vec![0u8; padded];
        file.read_exact(&mut bytes)?;
        bytes.truncate(text);
        let scores: Vec<f32> = words(&mut file, count)?.into_iter().map(f32::from_le_bytes).collect();
        let rows_at = 24 + (count as u64 + 1) * 4 + padded as u64 + count as u64 * 4;
        if rows_at + count as u64 * Self::RECORD as u64 != length {
            return Err(bad("vela-brain: wrong size"));
        }
        let floor = scores.iter().copied().fold(f32::INFINITY, f32::min);
        Ok(Self { file, count, unknown, starts, bytes, scores, floor, rows_at })
    }

    /// Une ligne : son échelle, puis deux valeurs de 4 bits par octet.
    const RECORD: usize = 4 + DIM / 2;

    fn token(&self, rank: usize) -> &[u8] {
        &self.bytes[self.starts[rank] as usize..self.starts[rank + 1] as usize]
    }

    /// Le premier rang de `[low, high)` dont l'octet `depth` est au moins `byte`
    /// (tous les jetons de la plage ont plus de `depth` octets).
    fn bound(&self, mut low: usize, mut high: usize, depth: usize, byte: u16) -> usize {
        while low < high {
            let middle = (low + high) / 2;
            if u16::from(self.token(middle)[depth]) < byte {
                low = middle + 1;
            } else {
                high = middle;
            }
        }
        low
    }

    /// Le découpage le plus probable (Viterbi, modèle Unigram) d'un texte déjà normalisé.
    fn tokenize(&self, text: &str) -> Vec<u32> {
        let input = text.as_bytes();
        let length = input.len();
        let mut best = vec![f32::NEG_INFINITY; length + 1];
        let mut back = vec![(0usize, 0u32); length + 1];
        best[0] = 0.0;
        for start in 0..length {
            if best[start] == f32::NEG_INFINITY || !text.is_char_boundary(start) {
                continue;
            }
            let first = start + text[start..].chars().next().map_or(1, char::len_utf8);
            let (mut low, mut high, mut single) = (0, self.count, false);
            for end in start + 1..=length {
                let depth = end - start - 1;
                // (le jeton exactement égal au préfixe est le premier de la plage)
                if depth > 0 && low < high && self.token(low).len() == depth {
                    low += 1;
                }
                let byte = u16::from(input[end - 1]);
                low = self.bound(low, high, depth, byte);
                high = self.bound(low, high, depth, byte + 1);
                if low >= high {
                    break;
                }
                if self.token(low).len() == depth + 1 && text.is_char_boundary(end) {
                    let score = best[start] + self.scores[low];
                    if score > best[end] {
                        best[end] = score;
                        back[end] = (start, low as u32);
                    }
                    single |= end == first;
                }
            }
            if !single {
                let score = best[start] + self.floor - UNKNOWN_PENALTY;
                if score > best[first] {
                    best[first] = score;
                    back[first] = (start, self.unknown);
                }
            }
        }
        let mut tokens = Vec::new();
        let mut at = length;
        while at > 0 {
            let (start, token) = back[at];
            tokens.push(token);
            at = start;
        }
        tokens.reverse();
        tokens
    }

    /// Les numéros des jetons d'un texte brut (essais).
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn tokens(&self, text: &str) -> Vec<u32> {
        self.tokenize(&normalize(text))
    }

    /// Le vecteur d'un texte, de norme 1 (tout à zéro pour un texte sans aucun jeton connu).
    pub fn embed(&self, text: &str) -> io::Result<Vec<f32>> {
        let mut sum = vec![0f32; DIM];
        let mut record = [0u8; Self::RECORD];
        for token in self.tokenize(&normalize(text)) {
            if token == self.unknown {
                continue;
            }
            let mut read = 0;
            let at = self.rows_at + u64::from(token) * Self::RECORD as u64;
            while read < record.len() {
                match self.file.seek_read(&mut record[read..], at + read as u64)? {
                    0 => return Err(bad("vela-brain: truncated")),
                    more => read += more,
                }
            }
            let scale = f32::from_le_bytes([record[0], record[1], record[2], record[3]]);
            for (pair, byte) in record[4..].iter().enumerate() {
                sum[pair * 2] += scale * (f32::from(byte & 15) - 8.0);
                sum[pair * 2 + 1] += scale * (f32::from(byte >> 4) - 8.0);
            }
        }
        let norm = sum.iter().map(|value| value * value).sum::<f32>().sqrt();
        if norm > 0.0 {
            sum.iter_mut().for_each(|value| *value /= norm);
        }
        Ok(sum)
    }
}

/// Les lettres accentuées courantes écrites en deux signes (comme le font
/// certains sites et macOS) : la lettre seule, en un signe.
fn compose(letter: char, mark: char) -> Option<char> {
    const MARKS: [char; 6] = ['\u{300}', '\u{301}', '\u{302}', '\u{303}', '\u{308}', '\u{327}'];
    const TABLE: &[(char, [char; 6])] = &[
        ('a', ['à', 'á', 'â', 'ã', 'ä', '\0']),
        ('e', ['è', 'é', 'ê', 'ẽ', 'ë', 'ȩ']),
        ('i', ['ì', 'í', 'î', 'ĩ', 'ï', '\0']),
        ('o', ['ò', 'ó', 'ô', 'õ', 'ö', '\0']),
        ('u', ['ù', 'ú', 'û', 'ũ', 'ü', '\0']),
        ('y', ['ỳ', 'ý', 'ŷ', 'ỹ', 'ÿ', '\0']),
        ('n', ['ǹ', 'ń', '\0', 'ñ', '\0', 'ņ']),
        ('c', ['\0', 'ć', 'ĉ', '\0', '\0', 'ç']),
        ('A', ['À', 'Á', 'Â', 'Ã', 'Ä', '\0']),
        ('E', ['È', 'É', 'Ê', 'Ẽ', 'Ë', 'Ȩ']),
        ('I', ['Ì', 'Í', 'Î', 'Ĩ', 'Ï', '\0']),
        ('O', ['Ò', 'Ó', 'Ô', 'Õ', 'Ö', '\0']),
        ('U', ['Ù', 'Ú', 'Û', 'Ũ', 'Ü', '\0']),
        ('N', ['Ǹ', 'Ń', '\0', 'Ñ', '\0', 'Ņ']),
        ('C', ['\0', 'Ć', 'Ĉ', '\0', '\0', 'Ç']),
    ];
    let column = MARKS.iter().position(|item| *item == mark)?;
    let (_, row) = TABLE.iter().find(|(base, _)| *base == letter)?;
    Some(row[column]).filter(|composed| *composed != '\0')
}

/// Le texte tel que le modèle l'attend : formes de compatibilité ramenées aux
/// lettres simples, ponctuation ASCII isolée, blancs réduits à un seul, et « ▁ »
/// à la place de chaque blanc (un en tête).
pub fn normalize(text: &str) -> String {
    let mut plain = String::with_capacity(text.len() + 16);
    for letter in text.chars() {
        match letter {
            '\u{300}'..='\u{36F}' => match plain.pop() {
                Some(last) => match compose(last, letter) {
                    Some(composed) => plain.push(composed),
                    None => {
                        plain.push(last);
                        plain.push(letter);
                    }
                },
                None => plain.push(letter),
            },
            // (zéro de largeur, marques de sens d'écriture : des blancs pour le modèle d'origine)
            '\u{200B}'..='\u{200F}' | '\u{2028}'..='\u{202E}' | '\u{2060}' | '\u{FEFF}' => plain.push(' '),
            '\u{FF01}'..='\u{FF5E}' => plain.push(char::from_u32(letter as u32 - 0xFEE0).unwrap_or(' ')),
            '\u{2026}' => plain.push_str(" . . . "),
            '\u{FB00}' => plain.push_str("ff"),
            '\u{FB01}' => plain.push_str("fi"),
            '\u{FB02}' => plain.push_str("fl"),
            '\u{2122}' => plain.push_str("TM"),
            '\u{B2}' => plain.push('2'),
            '\u{B3}' => plain.push('3'),
            '\u{B9}' => plain.push('1'),
            '\u{BA}' => plain.push('o'),
            '\u{AA}' => plain.push('a'),
            letter if letter.is_whitespace() => plain.push(' '),
            letter if letter.is_control() => {}
            letter if letter.is_ascii_punctuation() => {
                plain.push(' ');
                plain.push(letter);
                plain.push(' ');
            }
            letter => plain.push(letter),
        }
        if plain.len() >= MAX_BYTES {
            break;
        }
    }
    let mut out = String::with_capacity(plain.len() + 8);
    for word in plain.split(' ').filter(|word| !word.is_empty()) {
        out.push(SPACE);
        out.push_str(word);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn punctuation_stands_alone_and_blanks_collapse() {
        assert_eq!(normalize("  Rome :  hôtels,\tvols\u{A0}! "), "▁Rome▁:▁hôtels▁,▁vols▁!");
        assert_eq!(normalize(""), "");
        assert_eq!(normalize("ＡＢ１ … ﬁn"), "▁AB1▁.▁.▁.▁fin");
    }

    #[test]
    fn a_letter_written_with_a_separate_accent_becomes_one_sign() {
        assert_eq!(normalize("e\u{301}te\u{301} c\u{327}a"), "▁été▁ça");
        // Les points de l'hébreu ne sont pas touchés.
        assert_eq!(normalize("שָׁלוֹם"), "▁שָׁלוֹם");
    }
}
