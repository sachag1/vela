//! Le nom choisi d'un onglet et le dossier où il est rangé, dans le document
//! des onglets ouverts. Un Vela plus ancien réécrit ce document sans ces
//! champs : un champ absent veut donc dire « rien à en dire », jamais
//! « effacé ». Un nom retiré ou un onglet sorti de son dossier est écrit vide.

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};

use super::open::Entry;

/// Le dossier d'un onglet, écrit en entier dans chaque onglet qu'il range : il
/// n'existe que par eux. `id` vide : l'onglet n'est dans aucun dossier.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Folder {
    pub id: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub name: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub color: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub icon: String,
}

/// Ce qu'il faut changer ici sur un onglet (`None` : rien).
#[derive(Clone, Debug, PartialEq)]
pub struct Label {
    pub uid: String,
    pub name: Option<String>,
    pub folder: Option<Folder>,
}

/// Une valeur changée ici depuis la dernière version convenue l'emporte ;
/// sinon celle du compte. Sans version convenue, celle d'ici reste si elle dit
/// quelque chose. `here` absent : cet ordinateur n'en parle pas.
fn choose<'a>(base: Option<&'a str>, here: Option<&'a str>, remote: Option<&'a str>) -> Option<&'a str> {
    let Some(mine) = here else { return remote };
    if mine != base.unwrap_or_default() {
        return Some(mine);
    }
    // (vide partout et jamais écrit : inutile de l'écrire)
    remote.or_else(|| base.is_some().then_some(mine))
}

/// La description de chaque dossier d'une liste.
fn folders<'a>(list: impl Iterator<Item = &'a Entry>) -> HashMap<&'a str, &'a Folder> {
    let mut found = HashMap::new();
    for folder in list.filter_map(|entry| entry.folder.as_ref()).filter(|folder| !folder.id.is_empty()) {
        found.entry(folder.id.as_str()).or_insert(folder);
    }
    found
}

/// Écrit dans `merged` les noms et les dossiers convenus, et rend ce qui
/// change ici. `own` : les onglets d'ici, sous leur identité dans `merged`.
pub fn settle(merged: &mut [Entry], own: &HashMap<&str, &Entry>, base: &[Entry], remote: &[Entry]) -> Vec<Label> {
    let known: HashMap<&str, &Entry> = base.iter().map(|entry| (entry.uid.as_str(), entry)).collect();
    let theirs: HashMap<&str, &Entry> = remote.iter().map(|entry| (entry.uid.as_str(), entry)).collect();
    let (old, mine, other) = (folders(base.iter()), folders(own.values().copied()), folders(remote.iter()));
    // Un dossier, champ par champ : renommé ici et coloré ailleurs garde les deux.
    let describe = |id: &str| -> Folder {
        let field = |get: fn(&Folder) -> &str| -> String {
            let pick = |side: &HashMap<&str, &Folder>| side.get(id).map(|folder| get(folder).to_string());
            let (old, mine, other) = (pick(&old), pick(&mine), pick(&other));
            choose(old.as_deref(), mine.as_deref(), other.as_deref()).or(old.as_deref()).unwrap_or_default().to_string()
        };
        Folder { id: id.to_string(), name: field(|folder| &folder.name), color: field(|folder| &folder.color), icon: field(|folder| &folder.icon) }
    };
    let mut described: HashMap<String, Folder> = HashMap::new();
    let mut labels = Vec::new();
    for entry in merged {
        let uid = entry.uid.as_str();
        let (before, here, there) = (known.get(uid), own.get(uid), theirs.get(uid));
        let name = |side: Option<&&'_ Entry>| side.and_then(|entry| entry.name.clone());
        let place = |side: Option<&&'_ Entry>| side.and_then(|entry| entry.folder.as_ref().map(|folder| folder.id.clone()));
        entry.name = choose(name(before).as_deref(), name(here).as_deref(), name(there).as_deref()).map(str::to_string);
        entry.folder = choose(place(before).as_deref(), place(here).as_deref(), place(there).as_deref()).map(|id| {
            if id.is_empty() { Folder::default() } else { described.entry(id.to_string()).or_insert_with(|| describe(id)).clone() }
        });
        // Ce qui diffère ici ; un onglet qui arrive n'a encore ni nom ni dossier.
        // (un onglet d'ici qui ne parle pas du sien le garde)
        let speaks = |said: bool| here.is_none() || said;
        let name = entry.name.clone().filter(|name| speaks(here.is_some_and(|here| here.name.is_some())) && *name != here.and_then(|here| here.name.clone()).unwrap_or_default());
        let folder = entry.folder.clone().filter(|folder| speaks(here.is_some_and(|here| here.folder.is_some())) && *folder != here.and_then(|here| here.folder.clone()).unwrap_or_default());
        if name.is_some() || folder.is_some() {
            labels.push(Label { uid: entry.uid.clone(), name, folder });
        }
    }
    labels
}

/// Vrai si le compte n'a pas ces noms et ces dossiers.
pub fn differ(merged: &[Entry], remote: &[Entry]) -> bool {
    fn said(list: &[Entry]) -> HashSet<String> {
        list.iter().filter(|entry| entry.name.is_some() || entry.folder.is_some()).map(|entry| format!("{:?}", (&entry.uid, &entry.name, &entry.folder))).collect()
    }
    said(merged) != said(remote)
}

#[cfg(test)]
mod tests {
    use super::super::open::{merge, Input, Mass, Outcome};
    use super::*;

    fn tab(uid: &str) -> Entry {
        Entry { uid: uid.into(), space: "s".into(), url: format!("https://{uid}.example/"), title: String::new(), pinned: false, name: Some(String::new()), folder: Some(Folder::default()) }
    }

    fn named(uid: &str, name: &str) -> Entry {
        Entry { name: Some(name.into()), ..tab(uid) }
    }

    fn filed(uid: &str, id: &str, name: &str, color: &str) -> Entry {
        Entry { folder: Some(Folder { id: id.into(), name: name.into(), color: color.into(), icon: String::new() }), ..tab(uid) }
    }

    /// Ce qu'écrit un Vela plus ancien : le même document sans ces champs.
    fn older(list: &[Entry]) -> Vec<Entry> {
        list.iter().map(|entry| Entry { name: None, folder: None, ..entry.clone() }).collect()
    }

    fn run(base: Option<&[Entry]>, local: &[Entry], remote: &[Entry]) -> Outcome {
        let empty = HashSet::new();
        let spaces = HashSet::from(["s".to_string()]);
        let mut count = 0;
        merge(
            &Input {
                base,
                local,
                closed: &empty,
                remote,
                remote_ok: true,
                protected: &empty,
                spaces: &spaces,
                fallback: "s",
                shown: &HashMap::new(),
                behind: &HashMap::new(),
                keep: &empty,
                mass: Mass::Ask,
                suspect: false,
                marked: &empty,
            },
            &mut || {
                count += 1;
                format!("new{count}")
            },
        )
    }

    fn name(list: &[Entry], uid: &str) -> Option<String> {
        list.iter().find(|entry| entry.uid == uid).and_then(|entry| entry.name.clone())
    }

    #[test]
    fn a_name_given_here_goes_to_the_account_and_one_given_elsewhere_comes_here() {
        let base = older(&[tab("a"), tab("b")]);
        let here = run(Some(&base), &[named("a", "Budget"), tab("b")], &base);
        assert!(here.publish && here.labels.is_empty());
        assert_eq!(name(&here.merged, "a").as_deref(), Some("Budget"));
        assert_eq!(name(&here.merged, "b"), None, "nothing to say about a tab never named");

        let there = run(Some(&base), &[tab("a"), tab("b")], &here.merged);
        assert!(!there.publish);
        assert_eq!(there.labels, vec![Label { uid: "a".into(), name: Some("Budget".into()), folder: None }]);
        // Une fois convenu, plus rien ne bouge d'aucun côté.
        let quiet = run(Some(&there.base), &[named("a", "Budget"), tab("b")], &here.merged);
        assert!(!quiet.publish && quiet.labels.is_empty());
    }

    #[test]
    fn a_name_removed_is_removed_elsewhere_too() {
        let base = [named("a", "Budget")];
        let here = run(Some(&base), &[tab("a")], &base);
        assert!(here.publish);
        assert_eq!(name(&here.merged, "a").as_deref(), Some(""));
        let there = run(Some(&base), &base, &here.merged);
        assert!(!there.publish);
        assert_eq!(there.labels, vec![Label { uid: "a".into(), name: Some(String::new()), folder: None }]);
    }

    #[test]
    fn an_older_vela_that_drops_the_fields_erases_nothing() {
        let base = [named("a", "Budget"), filed("b", "f", "Travail", "")];
        let after = run(Some(&base), &base, &older(&base));
        assert!(after.labels.is_empty(), "nothing changes here");
        assert!(after.publish, "and the account gets them back");
        assert_eq!(after.merged, base);
    }

    #[test]
    fn a_tab_that_arrives_brings_its_name_and_its_folder() {
        let remote = [Entry { name: Some("Budget".into()), ..filed("a", "f", "Travail", "red") }];
        let there = run(None, &[], &remote);
        assert!(!there.publish);
        assert_eq!(there.labels, vec![Label { uid: "a".into(), name: Some("Budget".into()), folder: remote[0].folder.clone() }]);
    }

    #[test]
    fn a_folder_renamed_here_and_coloured_elsewhere_keeps_both() {
        let base = [filed("a", "f", "Dossier", ""), filed("b", "f", "Dossier", "")];
        let local = [filed("a", "f", "Voyage", ""), filed("b", "f", "Voyage", "")];
        // (et un onglet de plus y a été rangé là-bas)
        let remote = [filed("a", "f", "Dossier", "blue"), filed("b", "f", "Dossier", "blue"), filed("c", "f", "Dossier", "blue")];
        let after = run(Some(&base), &local, &remote);
        assert!(after.publish);
        for entry in &after.merged {
            assert_eq!(entry.folder, filed("x", "f", "Voyage", "blue").folder, "one description for the whole folder");
        }
        assert_eq!(after.labels.len(), 3);
    }

    #[test]
    fn a_tab_taken_out_of_a_folder_leaves_it_everywhere() {
        let base = [filed("a", "f", "Travail", ""), filed("b", "f", "Travail", "")];
        let here = run(Some(&base), &[tab("a"), filed("b", "f", "Travail", "")], &base);
        let there = run(Some(&base), &base, &here.merged);
        assert_eq!(there.labels, vec![Label { uid: "a".into(), name: None, folder: Some(Folder::default()) }]);
        assert!(!there.publish);
    }

    #[test]
    fn a_computer_that_does_not_speak_of_a_tab_keeps_what_the_account_says() {
        // (un onglet épinglé, quand les épinglés ne sont pas partagés)
        let base = [named("a", "Budget")];
        let after = run(Some(&base), &older(&base), &base);
        assert!(!after.publish && after.labels.is_empty());
        assert_eq!(name(&after.merged, "a").as_deref(), Some("Budget"));
    }

    #[test]
    fn a_document_from_an_older_vela_reads_and_an_unnamed_tab_writes_nothing_more() {
        let old = r#"{"uid":"a","space":"s","url":"https://a.example/","title":"A"}"#;
        let entry: Entry = serde_json::from_str(old).unwrap();
        assert_eq!((entry.name.clone(), entry.folder.clone()), (None, None));
        assert_eq!(serde_json::to_string(&entry).unwrap(), old);
    }
}
