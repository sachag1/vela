//! La synchronisation de l'historique avec le compte : les pages changées ici
//! partent par lots toutes les 30 s, celles des autres appareils arrivent
//! quand le service le signale. Si le partage est coupé, rien ne part et rien
//! n'est lu.

use std::time::{Duration, Instant};

use serde_json::{json, Value};
use vela_shell::trace::mark;

use super::Browser;
use crate::dev::t;
use crate::sync::{self, model};

const PUSH_EVERY: Duration = Duration::from_secs(30);
const RETRY: Duration = Duration::from_secs(5);
const BATCH: usize = 500;
const FIRST: usize = 5000;
const PAGE: usize = 1000;
/// Un service qui n'a pas encore la fonction des oublis : on ne redemande que rarement.
const FORGET_MISSING: Duration = Duration::from_secs(30 * 60);

#[derive(Default)]
pub(super) struct HistState {
    active: bool,
    want_pull: bool,
    pulling: bool,
    pushing: bool,
    /// Le lot parti, à remettre en attente s'il n'est pas arrivé.
    sent: Vec<(String, String, u32, u64)>,
    next_push: Option<Instant>,
    retry_at: Option<Instant>,
    /// La page lue était pleine : la suivante reprend là, sans reculer.
    more: bool,
    /// Un effacement est parti, sa réponse n'est pas revenue.
    clearing: bool,
    /// Une lecture partie avant un effacement : son résultat est jeté.
    discard: bool,
    /// Le service refuse l'historique : dit une fois.
    refused: bool,
    /// Un lot d'oublis est parti, sa réponse n'est pas revenue.
    forgetting: bool,
    /// Pas avant : le prochain essai d'envoi des oublis.
    forget_at: Option<Instant>,
}

impl Browser {
    /// (un historique qui n'a pas pu être lu ne reçoit rien : ce qui
    /// arriverait serait compté comme reçu, et perdu à la fermeture)
    fn history_on(&self) -> bool {
        self.history_shared() && !self.history.unreadable()
    }

    fn history_shared(&self) -> bool {
        let prefs = &self.live.live.prefs;
        !self.private && self.account.account.is_some() && prefs.enabled && self.live.live.kinds().history
    }

    /// À chaque battement : envoyer ce qui a changé, relire ce qui a changé
    /// ailleurs.
    pub(super) fn history_tick(&mut self) {
        if !self.history_on() || self.docs.state.is_none() {
            self.docs.history = HistState::default();
            return;
        }
        let now = Instant::now();
        if !self.docs.history.active {
            self.docs.history.active = true;
            self.docs.history.want_pull = true;
            // Première fois avec ce compte : les 5000 pages les plus récentes.
            let uploaded = self.docs.state.as_ref().is_some_and(|state| state.history_uploaded);
            if !uploaded {
                let recent = self.history.recent(FIRST);
                self.history.requeue(&recent);
            }
        }
        // Un effacement qui n'a pas abouti (hors ligne, échec) est refait avant
        // tout envoi ou toute lecture.
        let pending = self.docs.state.as_ref().is_some_and(|state| state.clear_pending);
        if pending {
            let flow = &mut self.docs.history;
            if !flow.clearing && flow.retry_at.is_none_or(|at| now >= at) {
                flow.clearing = true;
                let at = self.docs.state.as_ref().map_or(0, |state| state.clear_at);
                self.live.live.clear_history(at);
            }
            return;
        }
        let flow = &mut self.docs.history;
        if flow.want_pull && !flow.pulling && flow.retry_at.is_none_or(|at| now >= at) {
            flow.want_pull = false;
            flow.pulling = true;
            let cursor = self.docs.state.as_ref().map(|state| state.history_cursor.clone()).unwrap_or_default();
            let overlap = !std::mem::take(&mut flow.more);
            self.live.live.pull_history(&cursor, overlap);
        }
        // Les pages retirées d'ici partent vers le compte, par lots. Sans
        // réseau ou sans la fonction du service, la file reste sur le disque.
        let flow = &mut self.docs.history;
        if !flow.forgetting && flow.forget_at.is_none_or(|at| now >= at) && self.history.has_forgets() {
            if let Some((urls, at)) = self.history.forgets_batch(BATCH) {
                flow.forgetting = true;
                self.live.live.forget_history(urls, at);
            }
        }
        let flow = &mut self.docs.history;
        if !flow.pushing && flow.next_push.is_none_or(|at| now >= at) && self.history.has_pending() {
            let rows = self.history.take_pending(BATCH);
            if rows.is_empty() {
                return;
            }
            flow.pushing = true;
            flow.next_push = Some(now + PUSH_EVERY);
            let sent: Vec<Value> = rows.iter().map(|(url, title, visits, last)| json!({ "url": url, "title": title, "visits": visits, "last": last })).collect();
            mark(&format!("historique : {} page(s) envoyée(s)", rows.len()));
            flow.sent = rows;
            self.live.live.push_history(sent);
        }
    }

    /// Ce que le fil de synchronisation dit de l'historique.
    pub(super) fn history_event(&mut self, event: sync::Event) {
        let on = self.history_on();
        match event {
            sync::Event::HistoryChanged if on => self.docs.history.want_pull = true,
            sync::Event::History { rows, cursor, cleared_at, offset, ok } => {
                self.docs.history.pulling = false;
                if !on {
                    return;
                }
                // Lue avant un effacement : ce qu'elle porte est périmé.
                if std::mem::take(&mut self.docs.history.discard) {
                    self.docs.history.want_pull = true;
                    return;
                }
                if !ok {
                    self.docs.history.want_pull = true;
                    self.docs.history.retry_at = Some(Instant::now() + RETRY);
                    return;
                }
                let Some(state) = self.docs.state.as_mut() else { return };
                // Effacé ailleurs : les pages d'avant disparaissent d'ici aussi
                // (à la toute première lecture, on ne fait que retenir la date :
                // un ordinateur qui rejoint le compte garde ce qu'il a).
                let known = std::mem::replace(&mut state.history_read, true);
                if let Some(cleared) = cleared_at.filter(|cleared| *cleared != state.cleared_seen) {
                    // (les heures d'ici sont ramenées à l'horloge du service)
                    if known && let Some(seconds) = model::seconds(&cleared) {
                        self.history.clear_before(seconds.saturating_add_signed(-offset));
                        crate::store::drop_damaged_copy();
                    }
                    state.cleared_seen = cleared;
                }
                let count = rows.len();
                for row in &rows {
                    let url = row["url"].as_str().unwrap_or_default();
                    let title = row["title"].as_str().unwrap_or_default();
                    let visits = row["visits"].as_u64().unwrap_or(1).min(u32::MAX as u64) as u32;
                    let last = row["last"].as_u64().unwrap_or(0);
                    // Une marque d'oubli : la page disparaît d'ici si on ne l'a
                    // pas visitée depuis (l'heure du service est ramenée à la nôtre).
                    if let Some(forgotten) = row["forgotten_at"].as_str() {
                        if let Some(seconds) = model::seconds(forgotten) {
                            if self.history.apply_forgotten(url, seconds.saturating_add_signed(-offset)) {
                                crate::store::drop_damaged_copy();
                            }
                        }
                        continue;
                    }
                    self.history.merge_remote(url, title, visits, last);
                }
                if !cursor.is_empty() {
                    state.history_cursor = cursor;
                }
                state.save();
                if count >= PAGE {
                    self.docs.history.want_pull = true;
                    self.docs.history.more = true;
                }
                if count > 0 {
                    mark(&format!("historique : {count} page(s) reçue(s)"));
                }
            }
            sync::Event::HistoryPushed(sent) => {
                let flow = &mut self.docs.history;
                flow.pushing = false;
                let rows = std::mem::take(&mut flow.sent);
                if !sent {
                    self.history.requeue(&rows);
                    return;
                }
                if self.history.has_pending() {
                    // Le lot suivant part tout de suite (première synchronisation).
                    flow.next_push = None;
                } else if let Some(state) = self.docs.state.as_mut().filter(|state| !state.history_uploaded) {
                    state.history_uploaded = true;
                    state.save();
                }
            }
            sync::Event::HistoryForgotten { urls, outcome } => {
                let flow = &mut self.docs.history;
                flow.forgetting = false;
                match outcome {
                    sync::ForgetOutcome::Done => {
                        flow.forget_at = None;
                        self.history.forgets_sent(&urls);
                    }
                    sync::ForgetOutcome::Retry => flow.forget_at = Some(Instant::now() + PUSH_EVERY),
                    // (la fonction n'est pas encore sur le service : rien n'est dit,
                    // la file attend sur le disque)
                    sync::ForgetOutcome::Missing => flow.forget_at = Some(Instant::now() + FORGET_MISSING),
                }
            }
            sync::Event::HistoryCleared(Some(at)) => {
                self.docs.history.clearing = false;
                self.docs.history.want_pull = true;
                if let Some(state) = self.docs.state.as_mut() {
                    state.cleared_seen = at;
                    state.clear_pending = false;
                    state.save();
                }
            }
            sync::Event::HistoryCleared(None) => {
                let flow = &mut self.docs.history;
                flow.clearing = false;
                flow.retry_at = Some(Instant::now() + RETRY);
            }
            sync::Event::Refused { kind } if kind == "history" => {
                // (ce qui a été refusé est abandonné : le renvoyer ne changerait rien)
                self.docs.history.clearing = false;
                if let Some(state) = self.docs.state.as_mut()
                    && state.clear_pending
                {
                    state.clear_pending = false;
                    state.save();
                }
                if !std::mem::replace(&mut self.docs.history.refused, true) {
                    self.say(t("Le compte refuse l'historique envoyé d'ici", "The account refuses the history sent from here"));
                }
            }
            _ => {}
        }
    }

    /// « Effacer l'historique » : ici, et sur le compte si le partage est actif.
    pub(super) fn clear_history(&mut self) {
        self.thumbs_forget(None);
        self.past_forget_since(None);
        self.history.clear();
        self.closed.clear();
        self.closed_save();
        if self.history_shared() {
            let flow = &mut self.docs.history;
            flow.sent.clear();
            flow.discard = flow.pulling;
            flow.want_pull = true;
            flow.retry_at = None;
            // (noté d'abord : si l'envoi échoue ou si on est hors ligne,
            // l'effacement sera refait)
            if let Some(state) = self.docs.state.as_mut() {
                state.clear_pending = true;
                state.clear_at = crate::store::now();
                state.save();
            }
        }
    }
}
