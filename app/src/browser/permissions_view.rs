//! « Autorisations des sites » (réglages, section Données) : ce que les sites
//! ont reçu ou se sont vu refuser (caméra, position, notifications…), par site,
//! avec de quoi les remettre à « demander ».

use gpui::{div, prelude::*, px, rgb, rgba, AnyElement, Context, Window};

use super::Browser;
use crate::{dev::t, engine::{Cmd, SitePermission}, settings::th};

/// Le nom d'une autorisation, en français et en anglais (les valeurs du moteur).
pub fn kind_label(kind: i32) -> (&'static str, &'static str) {
    match kind {
        1 => ("Micro", "Microphone"),
        2 => ("Caméra", "Camera"),
        3 => ("Position", "Location"),
        4 => ("Notifications", "Notifications"),
        5 => ("Capteurs de mouvement", "Motion sensors"),
        6 => ("Lecture du presse-papiers", "Clipboard read"),
        7 => ("Téléchargements multiples", "Multiple downloads"),
        8 => ("Fichiers locaux", "Local files"),
        9 => ("Lecture automatique", "Autoplay"),
        10 => ("Polices locales", "Local fonts"),
        11 => ("Messages MIDI", "MIDI messages"),
        12 => ("Gestion des fenêtres", "Window management"),
        _ => ("Autre autorisation", "Other permission"),
    }
}

/// Les autorisations regroupées par site, les sites dans l'ordre alphabétique.
pub fn by_site(list: &[SitePermission]) -> Vec<(String, Vec<SitePermission>)> {
    let mut groups: Vec<(String, Vec<SitePermission>)> = Vec::new();
    for permission in list {
        match groups.iter_mut().find(|(origin, _)| *origin == permission.origin) {
            Some((_, group)) => group.push(permission.clone()),
            None => groups.push((permission.origin.clone(), vec![permission.clone()])),
        }
    }
    groups.sort_by(|a, b| a.0.cmp(&b.0));
    for (_, group) in &mut groups {
        group.sort_by_key(|permission| permission.kind);
    }
    groups
}

impl Browser {
    /// Les lignes du réglage.
    pub(super) fn permission_rows(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let reload = |this: &mut Self, _: &mut Window, _: &mut Context<Self>| this.engine.send(Cmd::ListPermissions);
        let title = t("Autorisations des sites", "Site permissions");
        let Some(list) = &self.permissions else {
            return vec![Self::setting(
                title,
                t(
                    "Ce que vous avez accepté ou refusé aux sites : caméra, micro, position, notifications.",
                    "What you allowed or blocked for sites: camera, microphone, location, notifications.",
                ),
                vec![self.pill("permissions-show", t("Afficher", "Show"), false, cx, reload)],
            )];
        };
        if list.is_empty() {
            return vec![Self::setting(
                title,
                t(
                    "Rien d'enregistré. Quand un site demande la caméra, la position ou les notifications, votre réponse apparaît ici.",
                    "Nothing saved. When a site asks for the camera, location or notifications, your answer shows up here.",
                ),
                vec![self.pill("permissions-refresh", t("Actualiser", "Refresh"), false, cx, reload)],
            )];
        }
        let mut rows = vec![Self::setting(
            title,
            t("Remettre une autorisation à « demander » : le site devra la redemander.", "Reset a permission to \"ask\": the site will have to ask again."),
            vec![self.pill("permissions-refresh", t("Actualiser", "Refresh"), false, cx, reload)],
        )];
        for (site, (origin, group)) in by_site(list).into_iter().enumerate() {
            rows.push(
                div()
                    .pt(px(12.))
                    .pb(px(2.))
                    .text_size(px(12.))
                    .text_color(rgb(th().dim))
                    .border_b_1()
                    .border_color(rgba(th().stroke))
                    .child(origin)
                    .into_any_element(),
            );
            for (index, permission) in group.into_iter().enumerate() {
                let (fr, en) = kind_label(permission.kind);
                let state = if permission.allowed { t("Autorisé", "Allowed") } else { t("Bloqué", "Blocked") };
                let (origin, kind) = (permission.origin.clone(), permission.kind);
                rows.push(Self::setting(
                    t(fr, en),
                    state,
                    vec![self.pill(("permission-reset", site * 100 + index), t("Demander à nouveau", "Ask again"), false, cx, move |this, _, _| {
                        this.engine.send(Cmd::SetPermission { origin: origin.clone(), kind, allow: None });
                    })],
                ));
            }
        }
        rows
    }

    pub(super) fn permissions_dev_action(&mut self, name: &str, argument: &str, _window: &mut Window, cx: &mut Context<Self>) {
        match name {
            "perm-list" => self.engine.send(Cmd::ListPermissions),
            // `perm-set:<origine>|<genre>|allow|deny|ask`
            _ => {
                let parts: Vec<&str> = argument.split('|').collect();
                if let [origin, kind, what] = parts[..] {
                    let allow = match what {
                        "allow" => Some(true),
                        "deny" => Some(false),
                        _ => None,
                    };
                    self.engine.send(Cmd::SetPermission { origin: origin.to_string(), kind: kind.parse().unwrap_or(0), allow });
                }
            }
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn permission(origin: &str, kind: i32, allowed: bool) -> SitePermission {
        SitePermission { origin: origin.to_string(), kind, allowed }
    }

    #[test]
    fn permissions_are_grouped_by_site() {
        let list = vec![permission("https://b.example", 3, true), permission("https://a.example", 4, false), permission("https://b.example", 2, false)];
        let groups = by_site(&list);
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].0, "https://a.example");
        assert_eq!(groups[1].1.iter().map(|p| p.kind).collect::<Vec<_>>(), vec![2, 3]);
    }

    #[test]
    fn every_kind_has_a_label() {
        assert_eq!(kind_label(2).1, "Camera");
        assert_eq!(kind_label(3).1, "Location");
        assert_eq!(kind_label(999).1, "Other permission");
    }
}
