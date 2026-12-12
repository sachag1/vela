//! La fusion des listes à clé (favoris par adresse, extensions par
//! identifiant) entre cet ordinateur et le compte, sans réseau. Une entrée
//! n'est retirée d'un autre appareil que si l'utilisateur l'a fermée ici.

use std::collections::HashSet;

/// Le résultat d'une fusion.
#[derive(Debug, PartialEq)]
pub struct Merged<T> {
    /// La liste à publier : l'ordre local, puis les entrées reçues.
    pub merged: Vec<T>,
    /// Ce qui vient du compte et manque ici : à ajouter localement.
    pub add_local: Vec<T>,
    /// Les clés retirées ailleurs : à retirer ici.
    pub remove_local: Vec<String>,
    /// Vrai si le compte doit recevoir la liste fusionnée.
    pub publish: bool,
}

/// Fusionne `local` et `remote`. `base` est la dernière liste convenue avec le
/// compte (`None` à la première synchronisation), `closed` les clés fermées
/// ici par l'utilisateur et pas encore confirmées. Si `remote_ok` est faux
/// (document absent ou illisible), rien n'est ajouté, retiré ni publié.
pub fn merge<T: Clone + PartialEq>(
    base: Option<&[T]>,
    local: &[T],
    closed: &HashSet<String>,
    remote: &[T],
    remote_ok: bool,
    key: fn(&T) -> String,
) -> Merged<T> {
    if !remote_ok {
        return Merged { merged: local.to_vec(), add_local: Vec::new(), remove_local: Vec::new(), publish: false };
    }
    let local_keys: HashSet<String> = local.iter().map(key).collect();
    let remote_keys: HashSet<String> = remote.iter().map(key).collect();
    let base_keys: HashSet<String> = base.unwrap_or(&[]).iter().map(key).collect();

    let mut merged = Vec::new();
    let mut add_local = Vec::new();
    let mut remove_local = Vec::new();
    for item in local {
        let k = key(item);
        // Convenue avant, absente du compte maintenant : retirée ailleurs.
        if !remote_keys.contains(&k) && base_keys.contains(&k) {
            remove_local.push(k);
        } else {
            merged.push(item.clone());
        }
    }
    for item in remote {
        let k = key(item);
        if local_keys.contains(&k) || closed.contains(&k) {
            continue;
        }
        add_local.push(item.clone());
        merged.push(item.clone());
    }
    // Un retrait en masse (plus de 20 et plus de la moitié d'ici), ou un
    // document vide alors qu'on en avait un, ne retire rien : ce qu'on a ici
    // reste, et repart vers le compte.
    let mass = (remove_local.len() > MASS && remove_local.len() * 2 > local.len()) || (remote.is_empty() && !remove_local.is_empty());
    if mass {
        let kept: HashSet<String> = std::mem::take(&mut remove_local).into_iter().collect();
        merged.extend(local.iter().filter(|item| kept.contains(&key(item))).cloned());
    }
    let merged_keys: HashSet<String> = merged.iter().map(key).collect();
    let publish = merged_keys != remote_keys;
    Merged { merged, add_local, remove_local, publish }
}

/// Au-delà de ce nombre de retraits, et de la moitié de la liste d'ici, un
/// retrait venu du compte n'est pas appliqué.
const MASS: usize = 20;

/// Garde de `items` ce qui tient dans `limit` octets une fois écrit en JSON,
/// en gardant les premiers : ce qui est rogné reste ici, il n'est jamais
/// compté comme retiré.
pub fn fit(items: Vec<serde_json::Value>, limit: usize) -> Vec<serde_json::Value> {
    let mut size = 2;
    let mut kept = Vec::with_capacity(items.len());
    for item in items {
        size += item.to_string().len() + 1;
        if size > limit {
            break;
        }
        kept.push(item);
    }
    kept
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(s: &&str) -> String {
        s.to_string()
    }

    fn set(items: &[&str]) -> HashSet<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn mass_or_empty_removal_is_kept() {
        let local: Vec<String> = (0..30).map(|i| format!("k{i}")).collect();
        let base: Vec<String> = local.clone();
        let remote: Vec<String> = vec!["k0".into()];
        let id = |s: &String| s.clone();
        let out = merge(Some(&base), &local, &HashSet::new(), &remote, true, id);
        assert!(out.remove_local.is_empty());
        assert!(out.publish);
        assert_eq!(out.merged.len(), 30);
        // Peu de retraits : appliqués.
        let remote: Vec<String> = local[..25].to_vec();
        let out = merge(Some(&base), &local, &HashSet::new(), &remote, true, id);
        assert_eq!(out.remove_local.len(), 5);
        // Un document vide ne retire rien.
        let out = merge(Some(&base[..3]), &local[..3], &HashSet::new(), &[], true, id);
        assert!(out.remove_local.is_empty());
    }

    #[test]
    fn fit_keeps_the_first_that_fit() {
        let items: Vec<serde_json::Value> = (0..100).map(|i| serde_json::json!({"url": format!("https://example.com/{i:04}")})).collect();
        let fitted = fit(items.clone(), 1000);
        assert!(fitted.len() < 100 && serde_json::to_string(&fitted).unwrap().len() <= 1000);
        assert_eq!(fitted[0], items[0]);
        assert_eq!(fit(items.clone(), 1_000_000).len(), 100);
    }

    #[test]
    fn first_sync_is_a_union() {
        let out = merge(None, &["a", "b"], &set(&[]), &["b", "c"], true, key);
        assert_eq!(out.merged, vec!["a", "b", "c"]);
        assert_eq!(out.add_local, vec!["c"]);
        assert!(out.remove_local.is_empty());
        assert!(out.publish);
    }

    #[test]
    fn explicit_removal_propagates() {
        let base = ["a", "b"];
        let out = merge(Some(&base), &["a"], &set(&["b"]), &["a", "b"], true, key);
        assert_eq!(out.merged, vec!["a"]);
        assert!(out.add_local.is_empty());
        assert!(out.publish);
    }

    #[test]
    fn removal_elsewhere_removes_locally() {
        let base = ["a", "b"];
        let out = merge(Some(&base), &["a", "b"], &set(&[]), &["a"], true, key);
        assert_eq!(out.merged, vec!["a"]);
        assert_eq!(out.remove_local, vec!["b"]);
        assert!(!out.publish);
    }

    #[test]
    fn missing_locally_but_not_closed_is_re_added() {
        let base = ["a", "b"];
        let out = merge(Some(&base), &["a"], &set(&[]), &["a", "b"], true, key);
        assert_eq!(out.add_local, vec!["b"]);
        assert_eq!(out.merged, vec!["a", "b"]);
        assert!(!out.publish);
    }

    #[test]
    fn unreadable_remote_changes_nothing() {
        let base = ["a", "b"];
        let out = merge(Some(&base), &["a", "c"], &set(&["b"]), &[], false, key);
        assert_eq!(out.merged, vec!["a", "c"]);
        assert!(out.add_local.is_empty() && out.remove_local.is_empty());
        assert!(!out.publish);
    }

    #[test]
    fn equal_lists_do_not_publish() {
        let base = ["a", "b"];
        let out = merge(Some(&base), &["b", "a"], &set(&[]), &["a", "b"], true, key);
        assert!(!out.publish);
        assert!(out.add_local.is_empty() && out.remove_local.is_empty());
    }
}
