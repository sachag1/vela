//! « Effacer les données » : on choisit quoi (historique, cookies et données
//! des sites, cache, mots de passe) et depuis quand, puis on confirme.

use gpui::{AnyElement, Context, Window};

use super::Browser;
use crate::{dev::t, engine::Cmd, store};

/// La période à effacer.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Period {
    Hour,
    Day,
    Week,
    All,
}

impl Period {
    /// Le début de la période, en secondes Unix (`None` : depuis toujours).
    pub fn since(self, now: u64) -> Option<u64> {
        match self {
            Period::Hour => Some(now.saturating_sub(3600)),
            Period::Day => Some(now.saturating_sub(86_400)),
            Period::Week => Some(now.saturating_sub(7 * 86_400)),
            Period::All => None,
        }
    }
}

/// Ce qui est coché, la période, et où en est l'effacement.
pub struct Clearing {
    pub history: bool,
    pub cookies: bool,
    pub cache: bool,
    /// Décoché par défaut : on n'efface jamais les mots de passe sans qu'on le demande.
    pub passwords: bool,
    pub period: Period,
    /// Le bouton « Effacer » a été pressé : il reste à confirmer.
    pub confirm: bool,
    /// Une demande est partie au moteur, sa fin n'est pas arrivée.
    pub busy: bool,
}

impl Default for Clearing {
    fn default() -> Self {
        Self { history: true, cookies: true, cache: true, passwords: false, period: Period::Hour, confirm: false, busy: false }
    }
}

impl Clearing {
    pub fn anything(&self) -> bool {
        self.history || self.cookies || self.cache || self.passwords
    }
}

impl Browser {
    /// Les lignes du réglage, pour la section Confidentialité.
    pub(super) fn clear_rows(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let choice = &self.clearing;
        let toggle = |id: &'static str, label: &'static str, on: bool, cx: &mut Context<Self>, set: fn(&mut Clearing, bool)| {
            self.choice(id, label, on, cx, move |this, _, _| {
                set(&mut this.clearing, !on);
                this.clearing.confirm = false;
            })
        };
        let period = |id: &'static str, label: &'static str, value: Period, cx: &mut Context<Self>| {
            self.choice(id, label, choice.period == value, cx, move |this, _, _| {
                this.clearing.period = value;
                this.clearing.confirm = false;
            })
        };
        let mut rows = vec![
            Self::setting_apart(
                t("Effacer les données", "Clear data"),
                t(
                    "Choisissez ce qui part. Les cookies vous déconnectent des sites.",
                    "Choose what goes. Cookies sign you out of sites.",
                ),
                vec![
                    toggle("clear-history", t("Historique", "History"), choice.history, cx, |c, on| c.history = on),
                    toggle("clear-cookies", t("Cookies et sites", "Cookies and sites"), choice.cookies, cx, |c, on| c.cookies = on),
                    toggle("clear-cache", t("Images et fichiers en cache", "Cached images and files"), choice.cache, cx, |c, on| c.cache = on),
                ],
            ),
            Self::setting(
                t("Période", "Period"),
                t("Les favoris restent, quelle que soit la période.", "Bookmarks stay, whatever the period."),
                vec![
                    period("clear-hour", t("Dernière heure", "Last hour"), Period::Hour, cx),
                    period("clear-day", t("24 heures", "24 hours"), Period::Day, cx),
                    period("clear-week", t("7 jours", "7 days"), Period::Week, cx),
                    period("clear-all", t("Tout", "All time"), Period::All, cx),
                ],
            ),
            Self::setting_apart(
                t("Mots de passe enregistrés", "Saved passwords"),
                t(
                    "À part, décoché par défaut : ils sont perdus pour de bon.",
                    "Kept apart, off by default: they are lost for good.",
                ),
                vec![toggle("clear-passwords", t("Les effacer aussi", "Clear them too"), choice.passwords, cx, |c, on| c.passwords = on)],
            ),
        ];
        let action = if choice.busy {
            vec![self.choice("clear-busy", t("Effacement en cours…", "Clearing…"), true, cx, |_, _, _| {})]
        } else if choice.confirm {
            vec![
                self.pill("clear-confirm", t("Confirmer l'effacement", "Confirm"), true, cx, |this, _, _| this.clear_now()),
                self.pill("clear-cancel", t("Annuler", "Cancel"), false, cx, |this, _, _| this.clearing.confirm = false),
            ]
        } else if choice.anything() {
            vec![self.pill("clear-ask", t("Effacer…", "Clear…"), false, cx, |this, _, _| this.clearing.confirm = true)]
        } else {
            Vec::new()
        };
        let detail = if choice.confirm { self.clear_summary() } else { t("Rien n'est effacé avant votre confirmation.", "Nothing is cleared before you confirm.").to_string() };
        rows.push(Self::setting(t("Lancer", "Go"), detail, action));
        rows
    }

    /// La phrase qui récapitule ce que la confirmation va effacer.
    fn clear_summary(&self) -> String {
        let choice = &self.clearing;
        let mut parts = Vec::new();
        if choice.history {
            parts.push(t("l'historique", "history"));
        }
        if choice.cookies {
            parts.push(t("les cookies et données des sites (déconnexion)", "cookies and site data (sign-out)"));
        }
        if choice.cache {
            parts.push(t("le cache", "the cache"));
        }
        if choice.passwords {
            parts.push(t("les mots de passe enregistrés", "saved passwords"));
        }
        let when = match choice.period {
            Period::Hour => t("de la dernière heure", "from the last hour"),
            Period::Day => t("des dernières 24 heures", "from the last 24 hours"),
            Period::Week => t("des 7 derniers jours", "from the last 7 days"),
            Period::All => t("de tout le temps", "from all time"),
        };
        format!("{} {} {}.", t("Effacer", "Clear"), parts.join(", "), when)
    }

    /// Efface ce qui est coché : l'historique tout de suite, le reste par le moteur.
    pub(super) fn clear_now(&mut self) {
        let choice = &self.clearing;
        let (history, cookies, cache, passwords, period) = (choice.history, choice.cookies, choice.cache, choice.passwords, choice.period);
        let now = store::now();
        let since = period.since(now);
        self.clearing.confirm = false;
        if history || cookies || cache {
            self.thumbs_forget(since);
        }
        if history {
            match since {
                None => self.clear_history(),
                Some(since) => {
                    let urls: Vec<String> =
                        self.history.timeline("").into_iter().filter(|(_, _, last)| *last >= since).map(|(url, _, _)| url).collect();
                    self.history.forget(&urls);
                    // (les onglets fermés et les copies de la période partent avec elle)
                    super::closed_panel::forget_since(&mut self.closed, since);
                    self.closed_save();
                    self.past_forget_since(Some(since));
                }
            }
        }
        if cookies || cache || passwords {
            self.clearing.busy = true;
            self.engine.send(Cmd::ClearData { cookies, cache, passwords, since });
        } else {
            self.say(t("Historique effacé", "History cleared"));
        }
    }

    /// La fin de l'effacement du moteur.
    pub(super) fn clear_finished(&mut self, ok: bool, cx: &mut Context<Self>) {
        self.clearing.busy = false;
        self.say(if ok { t("Données effacées", "Data cleared") } else { t("L'effacement a échoué", "Clearing failed") });
        cx.notify();
    }

    pub(super) fn clear_dev_action(&mut self, name: &str, argument: &str, _window: &mut Window, cx: &mut Context<Self>) {
        match (name, argument) {
            ("clear-set", what) => {
                let choice = &mut self.clearing;
                match what {
                    "hour" => choice.period = Period::Hour,
                    "day" => choice.period = Period::Day,
                    "week" => choice.period = Period::Week,
                    "all" => choice.period = Period::All,
                    "history" => choice.history = !choice.history,
                    "cookies" => choice.cookies = !choice.cookies,
                    "cache" => choice.cache = !choice.cache,
                    "passwords" => choice.passwords = !choice.passwords,
                    _ => {}
                }
            }
            ("clear-ask", _) => self.clearing.confirm = true,
            _ => self.clear_now(),
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn periods_start_at_the_right_moment() {
        assert_eq!(Period::Hour.since(10_000), Some(6_400));
        assert_eq!(Period::Day.since(100_000), Some(13_600));
        assert_eq!(Period::Week.since(1_000_000), Some(395_200));
        assert_eq!(Period::All.since(10_000), None);
        // (une horloge toute neuve ne fait pas déborder)
        assert_eq!(Period::Week.since(5), Some(0));
    }

    #[test]
    fn passwords_are_never_ticked_by_default() {
        let choice = Clearing::default();
        assert!(!choice.passwords);
        assert!(choice.anything());
        assert!(!Clearing { history: false, cookies: false, cache: false, ..Clearing::default() }.anything());
    }
}
