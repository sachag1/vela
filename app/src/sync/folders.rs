//! Les dossiers de favoris d'un ordinateur à l'autre : le document `folders`
//! du compte. Il dit seulement où sont rangés les favoris ; lesquels existent,
//! c'est le document `bookmarks` qui le dit.
//!
//! `{"v":1, "folders":{id:{name,color,icon,space,rank}}, "place":{empreinte:[dossier,rang]}}`
//!
//! Les rangs sont des entiers espacés : déplacer un élément ne change que le
//! sien, et deux ordinateurs qui rangent chacun de leur côté se contredisent
//! le moins possible.

use std::collections::{HashMap, HashSet};

use serde_json::{json, Map, Value};

/// Le dossier « Autres favoris » : même identifiant partout.
pub const OTHERS: &str = "others";
/// Au-delà, les dossiers reçus sont ignorés (un document abîmé ne remplit pas la barre).
pub const MAX_FOLDERS: usize = 500;
const STEP: i64 = 1024;

/// L'empreinte d'une adresse (FNV-1a, 16 hexadécimaux) : la même partout, et
/// des documents bien plus courts que les adresses.
pub fn place_key(url: &str) -> String {
    let hash = url.bytes().fold(0xcbf2_9ce4_8422_2325u64, |hash, byte| (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3));
    format!("{hash:016x}")
}

fn section<'a>(document: &'a Value, name: &str) -> Option<&'a Map<String, Value>> {
    document.get(name).and_then(Value::as_object)
}

/// Fusion à trois voies, clé par clé. Sans ancêtre commun : l'union. Retiré
/// d'un côté et changé de l'autre : le changement reste.
fn merge_keys(
    base: Option<&Map<String, Value>>,
    local: Option<&Map<String, Value>>,
    remote: Option<&Map<String, Value>>,
    both: impl Fn(Option<&Value>, &Value, &Value) -> Value,
) -> Map<String, Value> {
    let empty = Map::new();
    let (local, remote) = (local.unwrap_or(&empty), remote.unwrap_or(&empty));
    let mut merged = Map::new();
    for key in local.keys().chain(remote.keys()) {
        if merged.contains_key(key) {
            continue;
        }
        let before = base.and_then(|base| base.get(key));
        let kept = match (local.get(key), remote.get(key)) {
            (Some(mine), Some(theirs)) if mine == theirs || before == Some(theirs) => Some(mine.clone()),
            (Some(mine), Some(theirs)) if before == Some(mine) => Some(theirs.clone()),
            (Some(mine), Some(theirs)) => Some(both(before, mine, theirs)),
            (Some(one), None) | (None, Some(one)) => (before != Some(one)).then(|| one.clone()),
            (None, None) => None,
        };
        if let Some(value) = kept {
            merged.insert(key.clone(), value);
        }
    }
    merged
}

/// Le même dossier changé des deux côtés : champ par champ, le changement
/// d'ici d'abord ; sans ancêtre commun, celui du compte.
fn both_folders(before: Option<&Value>, mine: &Value, theirs: &Value) -> Value {
    let (Some(before), Some(local), Some(mut merged)) = (before, mine.as_object(), theirs.as_object().cloned()) else {
        return theirs.clone();
    };
    for (key, value) in local {
        if before.get(key) != Some(value) {
            merged.insert(key.clone(), value.clone());
        }
    }
    Value::Object(merged)
}

/// Le même favori rangé des deux côtés. Sans ancêtre commun, un vrai dossier
/// l'emporte sur « Autres favoris », où un favori reçu attend d'être rangé.
fn both_places(before: Option<&Value>, mine: &Value, theirs: &Value) -> Value {
    let waits = |place: &Value| place[0] == OTHERS;
    match before {
        Some(_) => mine.clone(),
        None if waits(theirs) && !waits(mine) => mine.clone(),
        None => theirs.clone(),
    }
}

/// Le document commun, et s'il faut l'envoyer au compte.
pub fn merge(base: Option<&Value>, local: &Value, remote: &Value) -> (Value, bool) {
    if section(remote, "folders").is_none() {
        return (local.clone(), true);
    }
    let of = |name: &str| base.and_then(|base| section(base, name));
    let folders = merge_keys(of("folders"), section(local, "folders"), section(remote, "folders"), both_folders);
    let mut places = merge_keys(of("place"), section(local, "place"), section(remote, "place"), both_places);
    // Une place dans un dossier disparu ne dit plus rien.
    places.retain(|_, place| place[0].as_str().is_some_and(|id| id == OTHERS || folders.contains_key(id)));
    // (ce qu'une version plus récente y ajouterait est gardé)
    let mut merged = remote.clone();
    merged["folders"] = Value::Object(folders);
    merged["place"] = Value::Object(places);
    let publish = merged != *remote;
    (merged, publish)
}

/// Un dossier, tel que le document le décrit.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub id: String,
    pub name: String,
    pub color: String,
    pub icon: String,
    pub space: String,
    pub rank: i64,
}

pub fn document(folders: &[Entry], places: impl Iterator<Item = (String, (String, i64))>) -> Value {
    let folders: Map<String, Value> = folders
        .iter()
        .map(|folder| {
            let value = json!({ "name": folder.name, "color": folder.color, "icon": folder.icon, "space": folder.space, "rank": folder.rank });
            (folder.id.clone(), value)
        })
        .collect();
    let places: Map<String, Value> = places.map(|(key, (folder, rank))| (key, json!([folder, rank]))).collect();
    json!({ "v": 1, "folders": folders, "place": places })
}

/// Relit un document : les dossiers dans l'ordre, et les places.
pub fn read(document: &Value) -> (Vec<Entry>, HashMap<String, (String, i64)>) {
    let text = |value: &Value, longest: usize| -> String {
        value.as_str().unwrap_or_default().chars().filter(|c| !c.is_control()).take(longest).collect()
    };
    let mut folders: Vec<Entry> = section(document, "folders")
        .into_iter()
        .flatten()
        .filter(|(id, value)| !id.is_empty() && id.len() <= 64 && value.is_object())
        .map(|(id, value)| Entry {
            id: id.clone(),
            name: text(&value["name"], 100),
            color: text(&value["color"], 20),
            icon: text(&value["icon"], 2),
            space: text(&value["space"], 64),
            rank: rank_of(&value["rank"]),
        })
        .collect();
    folders.sort_by(|a, b| (a.rank, &a.id).cmp(&(b.rank, &b.id)));
    folders.truncate(MAX_FOLDERS);
    let places = section(document, "place")
        .into_iter()
        .flatten()
        .filter_map(|(key, place)| Some((key.clone(), (place[0].as_str()?.to_string(), rank_of(&place[1])))))
        .collect();
    (folders, places)
}

fn rank_of(value: &Value) -> i64 {
    value.as_i64().unwrap_or_default().clamp(-(1 << 50), 1 << 50)
}

/// Les rangs d'une liste dans cet ordre, en changeant le moins possible ceux
/// qu'elle avait : ce qui n'a pas bougé garde le sien.
pub fn ranks(order: &[String], old: &HashMap<String, i64>) -> HashMap<String, i64> {
    let known: Vec<(usize, i64)> = order.iter().enumerate().filter_map(|(at, key)| Some((at, *old.get(key)?))).collect();
    // La plus longue suite déjà strictement croissante.
    let mut ends: Vec<usize> = Vec::new();
    let mut previous: Vec<Option<usize>> = vec![None; known.len()];
    for (index, (_, rank)) in known.iter().enumerate() {
        let length = ends.partition_point(|&end| known[end].1 < *rank);
        previous[index] = length.checked_sub(1).map(|before| ends[before]);
        if length == ends.len() { ends.push(index) } else { ends[length] = index }
    }
    let mut kept: Vec<(usize, i64)> = Vec::new();
    let mut walk = ends.last().copied();
    while let Some(index) = walk {
        kept.push(known[index]);
        walk = previous[index];
    }
    kept.reverse();
    let fresh = || order.iter().enumerate().map(|(at, key)| (key.clone(), (at as i64 + 1) * STEP)).collect();
    let Some(&(first, lowest)) = kept.first() else { return fresh() };
    let mut result: Vec<i64> = vec![0; order.len()];
    for (at, slot) in result.iter_mut().enumerate().take(first) {
        *slot = lowest - (first - at) as i64 * STEP;
    }
    for (index, &(at, rank)) in kept.iter().enumerate() {
        result[at] = rank;
        let next = kept.get(index + 1);
        let end = next.map_or(order.len(), |next| next.0);
        let count = (end - at - 1) as i64;
        let step = next.map_or(STEP, |next| (next.1 - rank) / (count + 1));
        if count > 0 && step < 1 {
            return fresh();
        }
        for offset in 1..=count {
            result[at + offset as usize] = rank + offset * step;
        }
    }
    order.iter().cloned().zip(result).collect()
}

/// Les identifiants de dossiers d'un document.
pub fn ids(document: &Value) -> HashSet<String> {
    section(document, "folders").into_iter().flat_map(|folders| folders.keys().cloned()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str, color: &str, rank: i64) -> Value {
        json!({ "name": name, "color": color, "icon": "", "space": "a", "rank": rank })
    }

    fn doc(folders: Value, place: Value) -> Value {
        json!({ "v": 1, "folders": folders, "place": place })
    }

    #[test]
    fn an_empty_account_gets_this_computer_s_folders() {
        let local = doc(json!({ "f": folder("F", "", 1) }), json!({}));
        assert_eq!(merge(None, &local, &Value::Null), (local.clone(), true));
        assert_eq!(merge(None, &local, &json!([])), (local, true));
    }

    #[test]
    fn a_name_changed_here_and_a_colour_changed_there_both_stay() {
        let base = doc(json!({ "f": folder("F", "", 1) }), json!({}));
        let local = doc(json!({ "f": folder("New", "", 1) }), json!({}));
        let remote = doc(json!({ "f": folder("F", "red", 1) }), json!({}));
        let (merged, publish) = merge(Some(&base), &local, &remote);
        assert!(publish);
        assert_eq!(merged["folders"]["f"], folder("New", "red", 1));
        // l'autre ordinateur reprend tout, sans rien renvoyer
        assert_eq!(merge(Some(&remote), &remote, &merged), (merged.clone(), false));
    }

    #[test]
    fn a_removal_passes_unless_the_folder_changed_meanwhile() {
        let base = doc(json!({ "f": folder("F", "", 1), "g": folder("G", "", 2) }), json!({ "k": ["f", 1], "l": ["g", 1] }));
        let local = doc(json!({}), json!({}));
        let remote = doc(json!({ "f": folder("F", "", 1), "g": folder("Changed", "", 2) }), json!({ "k": ["f", 1], "l": ["g", 5] }));
        let (merged, _) = merge(Some(&base), &local, &remote);
        assert_eq!(ids(&merged), HashSet::from(["g".to_string()]));
        assert_eq!(merged["place"], json!({ "l": ["g", 5] }));
    }

    #[test]
    fn a_place_in_a_folder_that_is_gone_is_dropped() {
        let base = doc(json!({ "f": folder("F", "", 1) }), json!({ "k": ["others", 1] }));
        let local = doc(json!({ "f": folder("F", "", 1) }), json!({ "k": ["f", 1] }));
        let remote = doc(json!({}), json!({ "k": ["others", 1] }));
        assert_eq!(merge(Some(&base), &local, &remote).0["place"], json!({}));
    }

    #[test]
    fn a_first_meeting_is_a_union_where_a_real_folder_beats_others() {
        let local = doc(json!({ "f": folder("F", "", 1) }), json!({ "k": ["f", 1], "l": ["others", 1], "m": ["f", 9] }));
        let remote = doc(json!({ "g": folder("G", "", 1) }), json!({ "k": ["others", 1], "l": ["g", 1], "m": ["g", 2] }));
        let (merged, publish) = merge(None, &local, &remote);
        assert!(publish);
        assert_eq!(merged["folders"].as_object().unwrap().len(), 2);
        assert_eq!(merged["place"], json!({ "k": ["f", 1], "l": ["g", 1], "m": ["g", 2] }));
    }

    #[test]
    fn what_a_newer_version_adds_is_kept() {
        let mut remote = doc(json!({}), json!({}));
        remote["later"] = json!(7);
        let (merged, _) = merge(None, &doc(json!({ "f": folder("F", "", 1) }), json!({})), &remote);
        assert_eq!(merged["later"], 7);
    }

    fn keys(text: &str) -> Vec<String> {
        text.chars().map(String::from).collect()
    }

    #[test]
    fn moving_one_item_changes_only_its_rank() {
        let first = ranks(&keys("abcde"), &HashMap::new());
        let moved = ranks(&keys("acdbe"), &first);
        let changed: Vec<_> = first.iter().filter(|(key, rank)| moved[*key] != **rank).map(|(key, _)| key.as_str()).collect();
        assert_eq!(changed, vec!["b"]);
        assert!(moved["d"] < moved["b"] && moved["b"] < moved["e"]);
        assert_eq!(ranks(&keys("acdbe"), &moved), moved, "nothing moves, nothing changes");
        let ends = ranks(&keys("zacdbey"), &moved);
        assert!(ends["z"] < ends["a"] && ends["e"] < ends["y"] && ends["a"] == moved["a"]);
    }

    #[test]
    fn without_room_left_the_list_is_numbered_again_in_order() {
        let tight = HashMap::from([("a".to_string(), 1), ("b".to_string(), 2)]);
        let again = ranks(&keys("axb"), &tight);
        assert!(again["a"] < again["x"] && again["x"] < again["b"]);
        let equal = HashMap::from([("a".to_string(), 5), ("b".to_string(), 5)]);
        let apart = ranks(&keys("ab"), &equal);
        assert!(apart["a"] < apart["b"]);
    }

    #[test]
    fn a_document_is_read_back_as_written() {
        let entry = |id: &str, rank| Entry { id: id.into(), name: "N".into(), color: "red".into(), icon: "\u{E8B7}".into(), space: "a".into(), rank };
        let places = [("k".to_string(), ("f".to_string(), 3))];
        let (folders, found) = read(&document(&[entry("f", 2), entry("g", 1)], places.into_iter()));
        assert_eq!(folders, vec![entry("g", 1), entry("f", 2)]);
        assert_eq!(found["k"], ("f".to_string(), 3));
        assert_eq!(read(&json!({ "folders": { "x": 3, "": {} }, "place": { "k": 1 } })), (vec![], HashMap::new()));
    }
}
