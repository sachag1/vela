//! La fusion du document des onglets ouverts entre cet ordinateur et le
//! compte, sans réseau ni fenêtre. Règle d'or : un onglet ne disparaît jamais
//! d'un autre appareil tant que l'utilisateur ne l'a pas fermé.

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};

use super::labels::{self, Folder, Label};

/// Le nombre maximal d'onglets dans le document.
const CAP: usize = 500;

/// Un onglet du document. Seuls l'espace et l'adresse comptent pour décider :
/// le titre suit, l'ordre ne déclenche rien.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    pub uid: String,
    pub space: String,
    pub url: String,
    #[serde(default)]
    pub title: String,
    /// L'onglet est épinglé chez celui qui l'a écrit et ses épinglés sont
    /// partagés : un ordinateur qui partage aussi les épinglés le reçoit par
    /// eux, les autres le gardent comme un onglet ordinaire.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub pinned: bool,
    /// Le nom choisi par l'utilisateur et le dossier de l'onglet (`labels`) ;
    /// absents : celui qui a écrit n'en dit rien.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<Folder>,
}

/// Ce que la fusion reçoit.
pub struct Input<'a> {
    /// Le dernier document convenu avec le compte (`None` à la première fois).
    pub base: Option<&'a [Entry]>,
    /// Les onglets d'ici admis à la synchronisation, dans l'ordre de la barre.
    pub local: &'a [Entry],
    /// Les onglets fermés ici par l'utilisateur, pas encore confirmés.
    pub closed: &'a HashSet<String>,
    /// Le document du compte.
    pub remote: &'a [Entry],
    /// Faux si le document manque, est illisible ou a échoué : rien n'est alors
    /// retiré nulle part et rien n'est publié.
    pub remote_ok: bool,
    /// Les onglets d'ici que la synchronisation ne ferme ni ne fait naviguer
    /// (à l'écran, ou qui jouent un média).
    pub protected: &'a HashSet<String>,
    /// Les espaces connus.
    pub spaces: &'a HashSet<String>,
    /// Le premier espace, pour ce dont l'espace est inconnu.
    pub fallback: &'a str,
    /// Pour chaque onglet, (espace, adresse) tels qu'affichés ici après le
    /// dernier réglage sur le compte.
    pub shown: &'a HashMap<String, (String, String)>,
    /// Les adresses gardées ici alors que le compte en avait déjà une plus
    /// récente, à la dernière déconnexion : elles ne sont pas un choix d'ici.
    pub behind: &'a HashMap<String, String>,
    /// Les pages chargées ici : elles gardent leur adresse à l'écran. Celle du
    /// compte reste dans le document, et vient plus tard.
    pub keep: &'a HashSet<String>,
    /// Ce qu'on fait quand le compte retirerait la plupart des onglets d'ici.
    pub mass: Mass,
    /// Le document du compte est vide ou tronqué : jamais une suppression en masse.
    pub suspect: bool,
    /// Les onglets que cet ordinateur a écrits épinglés la dernière fois : s'ils
    /// ne le sont plus, la marque tombe ; sinon celle du compte reste.
    pub marked: &'a HashSet<String>,
}

/// Le sort d'une suppression en masse venue du compte (plus de 20 onglets et
/// plus de la moitié de ceux d'ici).
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub enum Mass {
    /// On ne retire rien et on demande à l'utilisateur.
    #[default]
    Ask,
    /// L'utilisateur a dit de fermer aussi ici.
    Close,
    /// L'utilisateur a dit de garder (ou aucune question n'est posée).
    Keep,
}

/// Au-delà de ce nombre de retraits, et de la moitié des onglets d'ici, c'est
/// une suppression en masse.
const MASS: usize = 20;

/// Ce que l'appelant doit faire ici.
#[derive(Clone, Debug, PartialEq)]
pub enum Op {
    /// Recevoir un onglet, après `after` (`None` : en tête).
    Add { entry: Entry, after: Option<String> },
    /// Retirer ici, sans l'enregistrer comme une fermeture de l'utilisateur.
    Remove { uid: String },
    /// Mettre l'onglet dans cet espace, à cette adresse.
    Update { uid: String, space: String, url: String },
    /// L'onglet d'ici prend l'identifiant du compte.
    Adopt { local: String, remote: String },
    /// L'onglet d'ici change d'identifiant (l'ancien a été retiré ailleurs).
    Readd { old: String, new: String },
}

/// Ce que la fusion décide.
#[derive(Debug, PartialEq)]
pub struct Outcome {
    /// Le document à publier.
    pub merged: Vec<Entry>,
    /// La nouvelle base à garder : `merged` plus ce qui reste à retenter.
    pub base: Vec<Entry>,
    /// Le nouvel affichage connu, pour les onglets de `base`.
    pub shown: HashMap<String, (String, String)>,
    /// Les onglets navigués ou déplacés ici, avec leur ancien affichage : il
    /// reste le leur tant que le compte n'a pas pris `merged` (`settled`).
    pub moved: HashMap<String, (String, String)>,
    pub ops: Vec<Op>,
    /// Les noms et les dossiers à changer ici, une fois `ops` fait.
    pub labels: Vec<Label>,
    /// Vrai si le compte doit recevoir `merged`.
    pub publish: bool,
    /// Vrai si une entrée du compte a un espace inconnu ici : relire les
    /// espaces d'abord.
    pub unknown_space: bool,
    /// L'ordre des onglets (identités) : celui de la barre, une fois fusionné.
    pub order: Vec<String>,
    /// Les onglets que le compte a retirés en masse et qu'on garde en attendant
    /// la réponse de l'utilisateur.
    pub held: Vec<String>,
}

/// Une place du document fusionné.
struct Slot {
    entry: Entry,
    /// Un ajout local, sacrifié en premier au-delà de la limite.
    added: bool,
}

type Place = (String, String);

/// L'espace et l'adresse où l'onglet doit se trouver ici.
fn target(entry: &Entry, input: &Input) -> Place {
    let space = if input.spaces.contains(&entry.space) { entry.space.clone() } else { input.fallback.to_string() };
    (space, entry.url.clone())
}

pub fn merge(input: &Input, new_uid: &mut dyn FnMut() -> String) -> Outcome {
    if !input.remote_ok {
        return Outcome {
            merged: input.local.iter().take(CAP).cloned().collect(),
            base: input.base.unwrap_or(&[]).to_vec(),
            shown: input.shown.clone(),
            moved: HashMap::new(),
            ops: Vec::new(),
            labels: Vec::new(),
            publish: false,
            unknown_space: false,
            order: input.local.iter().take(CAP).map(|e| e.uid.clone()).collect(),
            held: Vec::new(),
        };
    }
    let base: HashMap<&str, &Entry> = input.base.unwrap_or(&[]).iter().map(|e| (e.uid.as_str(), e)).collect();
    let remote: HashMap<&str, &Entry> = input.remote.iter().map(|e| (e.uid.as_str(), e)).collect();
    let local_uids: HashSet<&str> = input.local.iter().map(|e| e.uid.as_str()).collect();
    let mut ops = Vec::new();

    // Adoption : un onglet d'ici que le compte ne connaît pas, à la même place
    // qu'une entrée du compte que personne n'a ici, prend son identifiant.
    let mut adopted: HashSet<&str> = HashSet::new();
    let mut locals: Vec<(&str, &Entry)> = Vec::new();
    for l in input.local {
        let mut uid = l.uid.as_str();
        if !base.contains_key(uid) && !remote.contains_key(uid) {
            let twin = input.remote.iter().find(|r| {
                !base.contains_key(r.uid.as_str())
                    && !local_uids.contains(r.uid.as_str())
                    && !adopted.contains(r.uid.as_str())
                    && r.space == l.space
                    && r.url == l.url
            });
            if let Some(r) = twin {
                adopted.insert(r.uid.as_str());
                ops.push(Op::Adopt { local: l.uid.clone(), remote: r.uid.clone() });
                uid = r.uid.as_str();
            }
        }
        locals.push((uid, l));
    }

    // L'affichage convenu : ce que l'onglet montrait ici après le dernier
    // réglage sur le compte. Sans version convenue pour cet onglet
    // (déconnexion, nouveau compte), une adresse qui diffère du compte est
    // celle d'ici : elle reste, sauf si on la savait déjà remplacée.
    let agreed = |uid: &str, l: &Entry| -> Option<Place> {
        if let Some(b) = base.get(uid) {
            return Some(input.shown.get(uid).cloned().unwrap_or_else(|| target(b, input)));
        }
        let mut place = target(remote.get(uid)?, input);
        if input.behind.get(uid) == Some(&l.url) {
            place.1 = l.url.clone();
        }
        Some(place)
    };
    let changed_here = |uid: &str, l: &Entry| -> bool { agreed(uid, l).is_some_and(|place| place.0 != l.space || place.1 != l.url) };
    // Les retraits que le compte demande : une masse n'est pas appliquée.
    let removals = locals
        .iter()
        .filter(|(uid, l)| {
            !remote.contains_key(uid) && base.contains_key(uid) && !changed_here(uid, l) && !input.protected.contains(&l.uid)
        })
        .count();
    let mass_hit = removals > MASS && removals * 2 > input.local.len();
    let mut held: Vec<String> = Vec::new();
    let mut local_order: Vec<String> = Vec::new();

    // La marque « épinglé » : celle d'ici si l'onglet est épinglé, effacée si on
    // vient de le désépingler, sinon celle du compte (un ordinateur qui ne
    // partage pas les épinglés ne dit rien de plus).
    let mark = |uid: &str, l: &Entry, r: Option<&Entry>| -> bool {
        l.pinned || (!input.marked.contains(&l.uid) && !input.marked.contains(uid) && r.is_some_and(|r| r.pinned))
    };
    let mut slots: Vec<Slot> = Vec::new();
    let mut deferred: Vec<Entry> = Vec::new();
    let mut shown: HashMap<String, Place> = HashMap::new();
    let mut moved: HashMap<String, Place> = HashMap::new();
    for (uid, l) in locals {
        let here: Place = (l.space.clone(), l.url.clone());
        let prot = input.protected.contains(&l.uid);
        let b = base.get(uid).copied();
        let changed = changed_here(uid, l);
        match (remote.get(uid), b) {
            (Some(r), _) => {
                // L'espace et l'adresse se décident chacun de leur côté : ce qui a
                // bougé ici gagne, le reste suit le compte. (déplacer un onglet
                // ne renvoie pas son ancienne adresse par-dessus la nouvelle)
                let from = agreed(uid, l).unwrap_or_else(|| here.clone());
                let (space_moved, url_moved) = (from.0 != here.0, from.1 != here.1);
                let want = target(r, input);
                let mut now = here.clone();
                if !space_moved && !prot {
                    now.0 = want.0;
                }
                // Une page chargée ici garde son adresse : celle du compte
                // s'applique plus tard, et rien d'ancien ne lui est renvoyé.
                if !url_moved && !prot && !input.keep.contains(uid) {
                    now.1 = want.1;
                }
                if now != here {
                    ops.push(Op::Update { uid: uid.to_string(), space: now.0.clone(), url: now.1.clone() });
                }
                if changed {
                    let before = (if space_moved { from.0 } else { now.0.clone() }, if url_moved { from.1 } else { now.1.clone() });
                    moved.insert(uid.to_string(), before);
                }
                shown.insert(uid.to_string(), now);
                let entry = Entry {
                    uid: uid.to_string(),
                    space: if space_moved { l.space.clone() } else { r.space.clone() },
                    url: if url_moved { l.url.clone() } else { r.url.clone() },
                    title: l.title.clone(),
                    pinned: mark(uid, l, Some(r)),
                    name: None,
                    folder: None,
                };
                local_order.push(uid.to_string());
                slots.push(Slot { entry, added: false });
            }
            (None, Some(b)) => {
                let keep_aside = !changed && !prot && (input.suspect || (mass_hit && input.mass == Mass::Keep));
                if changed || keep_aside {
                    // L'utilisateur a navigué : on garde l'onglet sous un nouvel identifiant.
                    let new = new_uid();
                    ops.push(Op::Readd { old: l.uid.clone(), new: new.clone() });
                    let entry = Entry { uid: new.clone(), space: l.space.clone(), url: l.url.clone(), title: l.title.clone(), pinned: l.pinned, name: None, folder: None };
                    local_order.push(new.clone());
                    slots.push(Slot { entry, added: true });
                    shown.insert(new, here);
                } else if mass_hit && input.mass == Mass::Ask {
                    // Retrait en masse : rien ne part avant la réponse.
                    deferred.push(b.clone());
                    shown.insert(uid.to_string(), here);
                    held.push(uid.to_string());
                } else if prot {
                    // Retiré ailleurs mais protégé : on retentera plus tard.
                    deferred.push(b.clone());
                    shown.insert(uid.to_string(), here);
                } else {
                    ops.push(Op::Remove { uid: l.uid.clone() });
                }
            }
            (None, None) => {
                let entry = Entry { uid: uid.to_string(), space: l.space.clone(), url: l.url.clone(), title: l.title.clone(), pinned: l.pinned, name: None, folder: None };
                local_order.push(uid.to_string());
                slots.push(Slot { entry, added: true });
                shown.insert(uid.to_string(), here);
            }
        }
    }

    // Les entrées du compte qu'on n'a pas ici, glissées après leur voisine.
    let mut present: HashSet<String> = slots.iter().map(|s| s.entry.uid.clone()).collect();
    present.extend(deferred.iter().map(|e| e.uid.clone()));
    let mut prev: Option<String> = None;
    let mut unknown_space = false;
    for r in input.remote {
        if !input.spaces.contains(&r.space) {
            unknown_space = true;
        }
        if present.contains(&r.uid) || local_uids.contains(r.uid.as_str()) || adopted.contains(r.uid.as_str()) {
            if slots.iter().any(|s| s.entry.uid == r.uid) {
                prev = Some(r.uid.clone());
            }
            continue;
        }
        if input.closed.contains(&r.uid) {
            continue;
        }
        let (space, url) = target(r, input);
        ops.push(Op::Add {
            entry: Entry { uid: r.uid.clone(), space: space.clone(), url: url.clone(), title: r.title.clone(), pinned: r.pinned, name: None, folder: None },
            after: prev.clone(),
        });
        shown.insert(r.uid.clone(), (space, url));
        let at = prev.as_ref().and_then(|p| slots.iter().position(|s| &s.entry.uid == p)).map_or(0, |i| i + 1);
        slots.insert(at, Slot { entry: r.clone(), added: false });
        present.insert(r.uid.clone());
        prev = Some(r.uid.clone());
    }

    // L'ordre : celui d'ici s'il a changé depuis la base, sinon celui du compte.
    let mut slots = arrange(slots, &local_order, input.remote, input.base);

    // La limite : on sacrifie d'abord les ajouts locaux les plus récents.
    let mut excess = slots.len().saturating_sub(CAP);
    let mut i = slots.len();
    while excess > 0 && i > 0 {
        i -= 1;
        if slots[i].added {
            let gone = slots.remove(i);
            shown.remove(&gone.entry.uid);
            excess -= 1;
        }
    }

    let mut merged: Vec<Entry> = slots.into_iter().map(|s| s.entry).collect();
    // Les onglets d'ici, sous l'identité qu'ils auront.
    let mut own: HashMap<&str, &Entry> = input.local.iter().map(|e| (e.uid.as_str(), e)).collect();
    for op in &ops {
        if let Op::Adopt { local: old, remote: new } | Op::Readd { old, new } = op
            && let Some(entry) = own.remove(old.as_str())
        {
            own.insert(new, entry);
        }
    }
    let labels = labels::settle(&mut merged, &own, input.base.unwrap_or(&[]), input.remote);
    let mut new_base = merged.clone();
    new_base.extend(deferred);
    let kept: HashSet<&str> = new_base.iter().map(|e| e.uid.as_str()).collect();
    shown.retain(|uid, _| kept.contains(uid.as_str()));

    let triples = |list: &[Entry]| -> HashSet<(String, String, String, bool)> {
        list.iter().map(|e| (e.uid.clone(), e.space.clone(), e.url.clone(), e.pinned)).collect()
    };
    let sequence = |list: &[Entry]| -> Vec<String> { list.iter().map(|e| e.uid.clone()).collect() };
    let order = sequence(&merged);
    let publish = triples(&merged) != triples(input.remote) || order != sequence(input.remote) || labels::differ(&merged, input.remote);
    Outcome { merged, base: new_base, shown, moved, ops, labels, publish, unknown_space, order, held }
}

/// L'affichage connu à garder pendant qu'un envoi est en route : ce qui a
/// changé ici n'est pas encore convenu. Sans cela, un envoi refusé (un autre
/// ordinateur a écrit entre-temps) ou perdu passerait pour accepté au tour
/// suivant : l'adresse d'ici ne partirait jamais et l'ancienne reviendrait.
pub fn settled(outcome: &Outcome) -> HashMap<String, (String, String)> {
    let mut shown = outcome.shown.clone();
    shown.extend(outcome.moved.clone());
    shown
}

/// L'ordre du document. Les identités communes à la base, à ici et au compte
/// donnent la comparaison : si l'ordre d'ici diffère de la base, il gagne ;
/// sinon on prend celui du compte. Un onglet nouveau se place après son
/// voisin de son côté.
fn arrange(slots: Vec<Slot>, local_order: &[String], remote: &[Entry], base: Option<&[Entry]>) -> Vec<Slot> {
    let inside: HashSet<&str> = slots.iter().map(|s| s.entry.uid.as_str()).collect();
    let keep = |seq: Vec<&str>| -> Vec<String> {
        let mut seen = HashSet::new();
        seq.into_iter().filter(|u| inside.contains(u) && seen.insert(*u)).map(str::to_string).collect()
    };
    let local_seq = keep(local_order.iter().map(String::as_str).collect());
    let remote_seq = keep(remote.iter().map(|e| e.uid.as_str()).collect());
    let local_wins = match base {
        None => true,
        Some(base) => {
            let base_seq: Vec<&str> = base.iter().map(|e| e.uid.as_str()).collect();
            let common: HashSet<&str> = base_seq
                .iter()
                .copied()
                .filter(|u| local_seq.iter().any(|x| x == u) && remote_seq.iter().any(|x| x == u))
                .collect();
            let only_common = |seq: &[&str]| -> Vec<String> { seq.iter().filter(|u| common.contains(*u)).map(|u| u.to_string()).collect() };
            let local_refs: Vec<&str> = local_seq.iter().map(String::as_str).collect();
            only_common(&local_refs) != only_common(&base_seq)
        }
    };
    let (mut order, other) = if local_wins { (local_seq, remote_seq) } else { (remote_seq, local_seq) };
    for (i, uid) in other.iter().enumerate() {
        if order.contains(uid) {
            continue;
        }
        let at = other[..i].iter().rev().find_map(|before| order.iter().position(|x| x == before)).map_or(0, |p| p + 1);
        order.insert(at, uid.clone());
    }
    let mut by_uid: HashMap<String, Slot> = slots.into_iter().map(|s| (s.entry.uid.clone(), s)).collect();
    order.iter().filter_map(|uid| by_uid.remove(uid)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn e(uid: &str, space: &str, url: &str) -> Entry {
        Entry { uid: uid.into(), space: space.into(), url: url.into(), title: String::new(), pinned: false, name: None, folder: None }
    }

    fn set(items: &[&str]) -> HashSet<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    fn uids(list: &[Entry]) -> Vec<&str> {
        list.iter().map(|e| e.uid.as_str()).collect()
    }

    struct Case {
        base: Option<Vec<Entry>>,
        local: Vec<Entry>,
        closed: HashSet<String>,
        remote: Vec<Entry>,
        remote_ok: bool,
        protected: HashSet<String>,
        shown: HashMap<String, (String, String)>,
        behind: HashMap<String, String>,
        keep: HashSet<String>,
        mass: Mass,
        suspect: bool,
        marked: HashSet<String>,
    }

    impl Case {
        fn new(base: Option<Vec<Entry>>, local: Vec<Entry>, remote: Vec<Entry>) -> Self {
            Case {
                base,
                local,
                closed: HashSet::new(),
                remote,
                remote_ok: true,
                protected: HashSet::new(),
                shown: HashMap::new(),
                behind: HashMap::new(),
                keep: HashSet::new(),
                mass: Mass::Ask,
                suspect: false,
                marked: HashSet::new(),
            }
        }

        fn run(&self) -> Outcome {
            let spaces = set(&["s1", "s2"]);
            let input = Input {
                base: self.base.as_deref(),
                local: &self.local,
                closed: &self.closed,
                remote: &self.remote,
                remote_ok: self.remote_ok,
                protected: &self.protected,
                spaces: &spaces,
                fallback: "s1",
                shown: &self.shown,
                behind: &self.behind,
                keep: &self.keep,
                mass: self.mass,
                suspect: self.suspect,
                marked: &self.marked,
            };
            let mut n = 0;
            merge(&input, &mut || {
                n += 1;
                format!("new{n}")
            })
        }
    }

    fn pin(mut entry: Entry) -> Entry {
        entry.pinned = true;
        entry
    }

    #[test]
    fn pinning_keeps_the_entry_with_a_mark_and_never_removes_it() {
        // Ici l'onglet « a » vient d'être épinglé (partage des épinglés) : il
        // reste dans le document, marqué, et rien n'est retiré.
        let base = vec![e("a", "s1", "https://a/")];
        let case = Case::new(Some(base.clone()), vec![pin(e("a", "s1", "https://a/"))], base);
        let out = case.run();
        assert_eq!(out.merged, vec![pin(e("a", "s1", "https://a/"))]);
        assert!(out.publish);
        assert!(out.ops.is_empty());
    }

    #[test]
    fn marked_entry_stays_marked_through_a_device_that_does_not_share_pins() {
        // L'autre ordinateur (épinglés coupés) a l'onglet ordinaire et ne dit rien de plus.
        let base = vec![pin(e("a", "s1", "https://a/"))];
        let case = Case::new(Some(base.clone()), vec![e("a", "s1", "https://a/")], base);
        let out = case.run();
        assert_eq!(out.merged, vec![pin(e("a", "s1", "https://a/"))]);
        assert!(!out.publish);
        assert!(out.ops.is_empty());
        // Même quand sa page a changé : la marque suit toujours le compte.
        let base = vec![pin(e("a", "s1", "https://a/"))];
        let case = Case::new(Some(base.clone()), vec![e("a", "s1", "https://a/next")], base);
        assert_eq!(case.run().merged, vec![pin(e("a", "s1", "https://a/next"))]);
    }

    #[test]
    fn unpinning_clears_the_mark_only_where_it_was_set() {
        let base = vec![pin(e("a", "s1", "https://a/"))];
        let mut case = Case::new(Some(base.clone()), vec![e("a", "s1", "https://a/")], base.clone());
        case.marked = set(&["a"]);
        let out = case.run();
        assert_eq!(out.merged, vec![e("a", "s1", "https://a/")]);
        assert!(out.publish, "unpinning must reach the account");
        assert!(out.ops.is_empty());
        // Un ordinateur qui ne l'a jamais marqué ne l'efface pas.
        let case = Case::new(Some(base.clone()), vec![e("a", "s1", "https://a/")], base);
        assert!(case.run().merged[0].pinned);
    }

    #[test]
    fn first_sync_union_adopts_account_uid() {
        let case = Case::new(
            None,
            vec![e("l1", "s1", "https://a"), e("l2", "s1", "https://b")],
            vec![e("r1", "s1", "https://a"), e("r2", "s1", "https://c")],
        );
        let out = case.run();
        assert_eq!(out.ops[0], Op::Adopt { local: "l1".into(), remote: "r1".into() });
        assert!(matches!(&out.ops[1], Op::Add { entry, after } if entry.uid == "r2" && after.as_deref() == Some("r1")));
        assert_eq!(uids(&out.merged), vec!["r1", "r2", "l2"]);
        assert!(out.publish);
    }

    #[test]
    fn local_addition() {
        let a = e("a", "s1", "https://a");
        let case = Case::new(Some(vec![a.clone()]), vec![a.clone(), e("b", "s1", "https://b")], vec![a]);
        let out = case.run();
        assert_eq!(uids(&out.merged), vec!["a", "b"]);
        assert!(out.ops.is_empty());
        assert!(out.publish);
    }

    #[test]
    fn remote_addition_received() {
        let a = e("a", "s1", "https://a");
        let case = Case::new(Some(vec![a.clone()]), vec![a.clone()], vec![a, e("b", "s2", "https://b")]);
        let out = case.run();
        assert!(matches!(&out.ops[..], [Op::Add { entry, after }] if entry.uid == "b" && after.as_deref() == Some("a")));
        assert_eq!(uids(&out.merged), vec!["a", "b"]);
        assert!(!out.publish);
    }

    #[test]
    fn close_here_propagates() {
        let (a, b) = (e("a", "s1", "https://a"), e("b", "s1", "https://b"));
        let mut case = Case::new(Some(vec![a.clone(), b.clone()]), vec![a.clone()], vec![a, b]);
        case.closed = set(&["b"]);
        let out = case.run();
        assert_eq!(uids(&out.merged), vec!["a"]);
        assert!(out.ops.is_empty());
        assert!(out.publish);
    }

    #[test]
    fn missing_locally_without_close_is_re_received() {
        let (a, b) = (e("a", "s1", "https://a"), e("b", "s1", "https://b"));
        let case = Case::new(Some(vec![a.clone(), b.clone()]), vec![a.clone()], vec![a, b]);
        let out = case.run();
        assert_eq!(uids(&out.merged), vec!["a", "b"]);
        assert!(matches!(&out.ops[..], [Op::Add { entry, .. }] if entry.uid == "b"));
        assert!(!out.publish);
    }

    #[test]
    fn removal_elsewhere_removes_here() {
        let (a, b) = (e("a", "s1", "https://a"), e("b", "s1", "https://b"));
        let case = Case::new(Some(vec![a.clone(), b.clone()]), vec![a.clone(), b], vec![a]);
        let out = case.run();
        assert_eq!(out.ops, vec![Op::Remove { uid: "b".into() }]);
        assert_eq!(uids(&out.merged), vec!["a"]);
        assert!(!out.publish);
    }

    #[test]
    fn removal_elsewhere_but_navigated_is_readded() {
        let (a, b) = (e("a", "s1", "https://a"), e("b", "s1", "https://b"));
        let moved = e("b", "s1", "https://b2");
        let case = Case::new(Some(vec![a.clone(), b]), vec![a.clone(), moved], vec![a]);
        let out = case.run();
        assert_eq!(out.ops, vec![Op::Readd { old: "b".into(), new: "new1".into() }]);
        assert_eq!(uids(&out.merged), vec!["a", "new1"]);
        assert_eq!(out.merged[1].url, "https://b2");
        assert!(out.publish);
    }

    #[test]
    fn protected_tab_is_never_removed_or_updated() {
        let (a, b) = (e("a", "s1", "https://a"), e("b", "s1", "https://b"));
        let mut case = Case::new(Some(vec![a.clone(), b.clone()]), vec![a.clone(), b], vec![a.clone()]);
        case.protected = set(&["b"]);
        let out = case.run();
        assert!(out.ops.is_empty());
        assert_eq!(uids(&out.merged), vec!["a"]);
        assert_eq!(uids(&out.base), vec!["a", "b"]);
        // Plus tard, l'onglet n'est plus protégé : le retrait passe.
        case.base = Some(out.base);
        case.shown = out.shown;
        case.protected.clear();
        let out = case.run();
        assert_eq!(out.ops, vec![Op::Remove { uid: "b".into() }]);
        assert_eq!(uids(&out.base), vec!["a"]);
    }

    #[test]
    fn unreadable_remote_removes_nothing() {
        let (a, b) = (e("a", "s1", "https://a"), e("b", "s1", "https://b"));
        let mut case = Case::new(Some(vec![a.clone(), b.clone()]), vec![a.clone(), b], vec![]);
        case.remote_ok = false;
        let out = case.run();
        assert!(out.ops.is_empty());
        assert!(!out.publish);
        assert_eq!(uids(&out.merged), vec!["a", "b"]);
    }

    #[test]
    fn a_refused_send_does_not_lose_the_page_opened_here() {
        // Ici on va sur « five » ; au même moment l'autre ordinateur écrit
        // autre chose, et l'envoi est refusé : le second essai repart avec
        // l'adresse d'ici, même pour l'onglet qu'on regarde.
        for known in [true, false] {
            let base = vec![e("a", "s1", "https://a/shared"), e("b", "s1", "https://b/")];
            let mut case = Case::new(Some(base.clone()), vec![e("a", "s1", "https://a/five"), e("b", "s1", "https://b/")], base);
            if known {
                case.shown.insert("a".into(), ("s1".into(), "https://a/shared".into()));
            }
            case.protected = set(&["a"]);
            let first = case.run();
            assert!(first.publish);
            case.shown = settled(&first);
            case.remote = vec![e("a", "s1", "https://a/shared"), e("b", "s1", "https://b/next")];
            let second = case.run();
            assert!(second.publish);
            assert_eq!(second.merged, vec![e("a", "s1", "https://a/five"), e("b", "s1", "https://b/next")]);
            // Accepté : l'adresse d'ici est convenue, plus rien à dire.
            case.shown = second.shown.clone();
            case.base = Some(second.base.clone());
            case.remote = second.merged.clone();
            case.local = second.merged;
            let third = case.run();
            assert!(!third.publish && third.moved.is_empty() && third.ops.is_empty());
        }
    }

    #[test]
    fn both_changed_local_wins() {
        let base = e("a", "s1", "https://x");
        let case = Case::new(Some(vec![base]), vec![e("a", "s1", "https://y")], vec![e("a", "s1", "https://z")]);
        let out = case.run();
        assert!(out.ops.is_empty());
        assert_eq!(out.merged[0].url, "https://y");
        assert!(out.publish);
    }

    #[test]
    fn only_remote_changed_updates_here() {
        let base = e("a", "s1", "https://x");
        let case = Case::new(Some(vec![base.clone()]), vec![base], vec![e("a", "s2", "https://z")]);
        let out = case.run();
        assert_eq!(out.ops, vec![Op::Update { uid: "a".into(), space: "s2".into(), url: "https://z".into() }]);
        assert_eq!(out.merged[0].url, "https://z");
        assert!(!out.publish);
    }

    #[test]
    fn unknown_space_uses_fallback_and_keeps_real_space() {
        let r = e("a", "zz", "https://a");
        let mut case = Case::new(None, vec![], vec![r]);
        let out = case.run();
        assert!(out.unknown_space);
        assert!(matches!(&out.ops[..], [Op::Add { entry, .. }] if entry.space == "s1"));
        assert_eq!(out.merged[0].space, "zz");
        assert!(!out.publish);
        // Au tour suivant, cette différence seule ne change rien.
        case.base = Some(out.base);
        case.shown = out.shown;
        case.local = vec![e("a", "s1", "https://a")];
        let out = case.run();
        assert!(out.ops.is_empty());
        assert!(!out.publish);
    }

    #[test]
    fn titles_alone_do_not_publish() {
        let (a, b) = (e("a", "s1", "https://a"), e("b", "s1", "https://b"));
        let mut a2 = a.clone();
        a2.title = "Autre titre".into();
        let case = Case::new(Some(vec![a.clone(), b.clone()]), vec![a2, b.clone()], vec![a, b]);
        let out = case.run();
        assert!(!out.publish);
        assert!(out.ops.is_empty());
    }

    #[test]
    fn without_base_the_local_address_stays() {
        // Déconnexion puis reconnexion : pas de base, l'onglet a navigué ici.
        let case = Case::new(None, vec![e("a", "s2", "https://new")], vec![e("a", "s1", "https://old")]);
        let out = case.run();
        assert!(out.ops.is_empty());
        assert_eq!((out.merged[0].space.as_str(), out.merged[0].url.as_str()), ("s2", "https://new"));
        assert!(out.publish);
    }

    #[test]
    fn local_reorder_wins_and_publishes() {
        let (a, b, c) = (e("a", "s1", "https://a"), e("b", "s1", "https://b"), e("c", "s1", "https://c"));
        let case = Case::new(Some(vec![a.clone(), b.clone(), c.clone()]), vec![c.clone(), a.clone(), b.clone()], vec![a, b, c]);
        let out = case.run();
        assert!(out.ops.is_empty());
        assert_eq!(uids(&out.merged), vec!["c", "a", "b"]);
        assert!(out.publish);
    }

    #[test]
    fn background_page_kept_is_never_sent_back_to_the_account() {
        let old = e("t0", "s1", "https://old");
        let new = e("t0", "s1", "https://new");
        // Ici la page « old » est chargée à l'arrière-plan ; le compte a « new ».
        let mut here = Case::new(Some(vec![old.clone()]), vec![old.clone()], vec![new.clone()]);
        here.keep = set(&["t0"]);
        here.shown.insert("t0".into(), ("s1".into(), "https://old".into()));
        for turn in 0..3 {
            let out = here.run();
            assert!(!out.publish, "turn {turn}: the old address must not go back");
            assert!(!out.ops.iter().any(|op| matches!(op, Op::Update { .. })), "turn {turn}: the loaded page stays");
            assert_eq!(out.merged[0].url, "https://new", "turn {turn}");
            here.base = Some(out.base);
            here.shown = out.shown;
        }
        // L'onglet change d'espace ailleurs : il suit, la page reste, rien ne repart.
        here.remote[0].space = "s2".into();
        let out = here.run();
        assert!(!out.publish);
        assert_eq!(out.ops, vec![Op::Update { uid: "t0".into(), space: "s2".into(), url: "https://old".into() }]);
        assert_eq!((out.merged[0].space.as_str(), out.merged[0].url.as_str()), ("s2", "https://new"));
        here.local[0].space = "s2".into();
        here.base = Some(out.base);
        here.shown = out.shown;
        let out = here.run();
        assert!(!out.publish && out.ops.is_empty());
        // Une fois la page plus chargée, la nouvelle adresse s'applique, sans rien envoyer.
        here.keep.clear();
        let out = here.run();
        assert!(!out.publish);
        assert!(out.ops.iter().any(|op| matches!(op, Op::Update { url, .. } if url == "https://new")));
        // Si l'utilisateur a navigué ici, son adresse gagne même en arrière-plan.
        let mut moved = Case::new(Some(vec![old.clone()]), vec![e("t0", "s1", "https://mine")], vec![new]);
        moved.keep = set(&["t0"]);
        moved.shown.insert("t0".into(), ("s1".into(), "https://old".into()));
        let out = moved.run();
        assert!(out.publish);
        assert_eq!(out.merged[0].url, "https://mine");
    }

    #[test]
    fn a_kept_page_moved_to_another_space_here_keeps_the_newer_address_of_the_account() {
        let (old, new) = (e("t0", "s1", "https://old"), e("t0", "s1", "https://new"));
        // (la base suit déjà le compte, la page d'ici est restée sur « old »)
        let mut case = Case::new(Some(vec![new.clone()]), vec![e("t0", "s2", "https://old")], vec![new]);
        case.keep = set(&["t0"]);
        case.shown.insert("t0".into(), ("s1".into(), old.url.clone()));
        let out = case.run();
        assert!(out.publish && out.ops.is_empty());
        assert_eq!(out.merged, vec![e("t0", "s2", "https://new")]);
        // Envoi refusé : le déplacement repart, l'adresse toujours pas.
        case.shown = settled(&out);
        assert_eq!(case.shown["t0"], ("s1".to_string(), old.url.clone()));
        let again = case.run();
        assert_eq!(again.merged, out.merged);
        // Accepté : plus rien à dire, puis l'adresse vient une fois la page fermée.
        case.shown = again.shown.clone();
        case.base = Some(again.base.clone());
        case.remote = again.merged;
        let out = case.run();
        assert!(!out.publish && out.ops.is_empty());
        case.keep.clear();
        let out = case.run();
        assert!(!out.publish);
        assert_eq!(out.ops, vec![Op::Update { uid: "t0".into(), space: "s2".into(), url: "https://new".into() }]);
    }

    #[test]
    fn an_address_changed_here_does_not_undo_a_space_chosen_elsewhere() {
        let old = e("t0", "s1", "https://old");
        let mut case = Case::new(Some(vec![old.clone()]), vec![e("t0", "s1", "https://mine")], vec![e("t0", "s2", "https://old")]);
        case.shown.insert("t0".into(), ("s1".into(), old.url));
        case.keep = set(&["t0"]);
        let out = case.run();
        assert_eq!(out.merged, vec![e("t0", "s2", "https://mine")]);
        assert_eq!(out.ops, vec![Op::Update { uid: "t0".into(), space: "s2".into(), url: "https://mine".into() }]);
        // Regardé en ce moment : il ne quitte pas l'espace affiché, le compte est juste.
        case.protected = set(&["t0"]);
        let out = case.run();
        assert_eq!(out.merged, vec![e("t0", "s2", "https://mine")]);
        assert!(out.ops.is_empty());
        assert_eq!(out.shown["t0"].0, "s1");
    }

    #[test]
    fn an_address_known_as_replaced_does_not_win_after_signing_in_again() {
        let new = e("t0", "s1", "https://new");
        let mut case = Case::new(None, vec![e("t0", "s1", "https://old")], vec![new.clone()]);
        case.keep = set(&["t0"]);
        case.behind.insert("t0".into(), "https://old".into());
        let out = case.run();
        assert!(!out.publish && out.ops.is_empty());
        assert_eq!(out.merged, vec![new]);
        // Naviguée ici depuis : c'est un choix d'ici, il gagne.
        case.local[0].url = "https://mine".into();
        let out = case.run();
        assert!(out.publish);
        assert_eq!(out.merged[0].url, "https://mine");
    }

    #[test]
    fn remote_reorder_is_adopted() {
        let (a, b, c) = (e("a", "s1", "https://a"), e("b", "s1", "https://b"), e("c", "s1", "https://c"));
        let case = Case::new(Some(vec![a.clone(), b.clone(), c.clone()]), vec![a.clone(), b.clone(), c.clone()], vec![b, c, a]);
        let out = case.run();
        assert_eq!(uids(&out.merged), vec!["b", "c", "a"]);
        assert_eq!(out.order, vec!["b", "c", "a"]);
        assert!(!out.publish);
    }

    #[test]
    fn new_tabs_follow_their_neighbour() {
        let (a, b, c) = (e("a", "s1", "https://a"), e("b", "s1", "https://b"), e("c", "s1", "https://c"));
        // Ici : x après a. Compte : y après b.
        let base = vec![a.clone(), b.clone(), c.clone()];
        let local = vec![a.clone(), e("x", "s1", "https://x"), b.clone(), c.clone()];
        let remote = vec![a, b, e("y", "s1", "https://y"), c];
        let out = Case::new(Some(base), local, remote).run();
        assert_eq!(uids(&out.merged), vec!["a", "x", "b", "y", "c"]);
    }

    /// Un appareil du test : sa liste, sa base et ce qu'il affiche.
    struct Device {
        local: Vec<Entry>,
        base: Option<Vec<Entry>>,
        shown: HashMap<String, (String, String)>,
    }

    /// Un tour de fusion ; vrai si l'appareil a publié.
    fn sync_once(device: &mut Device, server: &mut Vec<Entry>) -> bool {
        let spaces = set(&["s1", "s2"]);
        let (closed, protected, keep) = (HashSet::new(), HashSet::new(), HashSet::new());
        let input = Input {
            base: device.base.as_deref(),
            local: &device.local,
            closed: &closed,
            remote: server,
            remote_ok: true,
            protected: &protected,
            spaces: &spaces,
            fallback: "s1",
            shown: &device.shown,
            behind: &HashMap::new(),
            keep: &keep,
            mass: Mass::Ask,
            suspect: false,
            marked: &HashSet::new(),
        };
        let out = merge(&input, &mut || "new".to_string());
        device.local = out.merged.clone();
        device.base = Some(out.base);
        device.shown = out.shown;
        if out.publish {
            *server = out.merged;
        }
        out.publish
    }

    #[test]
    fn two_devices_reordering_converge_without_ping_pong() {
        let mut seed: u64 = 12345;
        let mut next = move |n: usize| -> usize {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            ((seed >> 33) as usize) % n
        };
        for _ in 0..200 {
            let start: Vec<Entry> = (0..8).map(|i| e(&format!("t{i}"), "s1", &format!("https://{i}"))).collect();
            let mut server = start.clone();
            let mut devices: Vec<Device> = (0..2)
                .map(|_| Device { local: start.clone(), base: Some(start.clone()), shown: HashMap::new() })
                .collect();
            for _ in 0..6 {
                // L'un des deux déplace une ligne, au hasard.
                let who = next(2);
                let list = &mut devices[who].local;
                let (from, to) = (next(list.len()), next(list.len()));
                let moved = list.remove(from);
                list.insert(to, moved);
                // Puis tout le monde se synchronise à tour de rôle.
                let mut puts = 0;
                let mut calm = 0;
                for turn in 0..40 {
                    let published = sync_once(&mut devices[turn % 2], &mut server);
                    puts += usize::from(published);
                    calm = if published { 0 } else { calm + 1 };
                    if calm >= 2 {
                        break;
                    }
                }
                assert!(puts <= 2, "too many puts: {puts}");
                assert_eq!(uids(&devices[0].local), uids(&devices[1].local));
                assert_eq!(uids(&devices[0].local), uids(&server));
            }
        }
    }

    #[test]
    fn a_device_keeping_its_pages_never_overwrites_a_navigation() {
        let mut seed: u64 = 777;
        let mut next = move |n: usize| -> usize {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            ((seed >> 33) as usize) % n
        };
        for _ in 0..200 {
            let start: Vec<Entry> = (0..6).map(|i| e(&format!("t{i}"), "s1", &format!("https://{i}"))).collect();
            let mut server = start.clone();
            let mut a = Device { local: start.clone(), base: Some(start.clone()), shown: HashMap::new() };
            // B garde toutes ses pages chargées : ses adresses d'ici ne bougent pas.
            let mut b = Device { local: start.clone(), base: Some(start.clone()), shown: HashMap::new() };
            let all: HashSet<String> = start.iter().map(|x| x.uid.clone()).collect();
            let spaces = set(&["s1", "s2"]);
            let mut puts = 0;
            let mut moved = Vec::new();
            for round in 0..4 {
                let i = next(6);
                a.local[i].url = format!("https://moved-{round}-{i}");
                moved.push((i, a.local[i].url.clone()));
                for turn in 0..10 {
                    if turn % 2 == 0 {
                        puts += usize::from(sync_once(&mut a, &mut server));
                    } else {
                        let input = Input {
                            base: b.base.as_deref(),
                            local: &b.local,
                            closed: &HashSet::new(),
                            remote: &server,
                            remote_ok: true,
                            protected: &HashSet::new(),
                            spaces: &spaces,
                            fallback: "s1",
                            shown: &b.shown,
                            behind: &HashMap::new(),
                            keep: &all,
                            mass: Mass::Ask,
                            suspect: false,
                            marked: &HashSet::new(),
                        };
                        let out = merge(&input, &mut || "new".to_string());
                        b.base = Some(out.base);
                        b.shown = out.shown;
                        if out.publish {
                            puts += 1;
                            server = out.merged;
                        }
                    }
                }
            }
            for (i, url) in moved.iter().rev().take(1) {
                assert_eq!(&server[*i].url, url, "the account ends on the navigation");
            }
            assert!(puts <= 4, "one put per navigation at most: {puts}");
            assert_eq!(uids(&a.local), uids(&server));
        }
    }

    #[test]
    fn mass_removal_is_held_kept_or_applied() {
        let all: Vec<Entry> = (0..30).map(|i| e(&format!("t{i}"), "s1", &format!("https://{i}"))).collect();
        let remote = vec![all[0].clone(), all[1].clone()];
        // On demande : rien n'est retiré, rien ne part.
        let mut case = Case::new(Some(all.clone()), all.clone(), remote.clone());
        let out = case.run();
        assert!(out.ops.iter().all(|op| !matches!(op, Op::Remove { .. })));
        assert_eq!(out.held.len(), 28);
        // « Garder » : les onglets repartent sous de nouvelles identités.
        case.mass = Mass::Keep;
        let out = case.run();
        assert_eq!(out.ops.iter().filter(|op| matches!(op, Op::Readd { .. })).count(), 28);
        assert!(out.publish);
        // « Fermer aussi ici ».
        case.mass = Mass::Close;
        let out = case.run();
        assert_eq!(out.ops.iter().filter(|op| matches!(op, Op::Remove { .. })).count(), 28);
        // Un document vide ou tronqué n'est jamais une suppression en masse.
        let mut case = Case::new(Some(all.clone()), all.clone(), vec![]);
        case.suspect = true;
        let out = case.run();
        assert!(out.ops.iter().all(|op| !matches!(op, Op::Remove { .. })));
        assert_eq!(out.merged.len(), 30);
    }

    #[test]
    fn small_removal_is_not_a_mass() {
        let all: Vec<Entry> = (0..30).map(|i| e(&format!("t{i}"), "s1", &format!("https://{i}"))).collect();
        let remote: Vec<Entry> = all[..20].to_vec();
        let out = Case::new(Some(all.clone()), all, remote).run();
        assert_eq!(out.ops.iter().filter(|op| matches!(op, Op::Remove { .. })).count(), 10);
    }

    #[test]
    fn merged_is_capped_at_500() {
        let local: Vec<Entry> = (0..501).map(|i| e(&format!("t{i}"), "s1", &format!("https://{i}"))).collect();
        let case = Case::new(Some(vec![]), local, vec![e("r", "s1", "https://r")]);
        let out = case.run();
        assert_eq!(out.merged.len(), 500);
        assert!(out.merged.iter().any(|x| x.uid == "r"));
        assert!(out.publish);
    }

    #[test]
    fn pending_update_is_retried_after_protection_lifts() {
        let base = e("a", "s1", "https://x");
        let mut case = Case::new(Some(vec![base.clone()]), vec![base], vec![e("a", "s1", "https://z")]);
        case.protected = set(&["a"]);
        let out = case.run();
        assert!(out.ops.is_empty());
        assert_eq!(out.merged[0].url, "https://z");
        assert_eq!(out.shown["a"], ("s1".to_string(), "https://x".to_string()));
        case.base = Some(out.base);
        case.shown = out.shown;
        case.protected.clear();
        let out = case.run();
        assert_eq!(out.ops, vec![Op::Update { uid: "a".into(), space: "s1".into(), url: "https://z".into() }]);
    }
}
