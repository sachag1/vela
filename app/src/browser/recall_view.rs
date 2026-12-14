//! « Dans vos pages » : ce que l'interface fait de l'index du texte lu
//! (`recall`). Le temps de lecture, les résultats de la page Historique et de
//! la barre de commande, les réglages. Aucune recherche ici : on demande, et
//! on redessine quand la réponse arrive.

use std::{cell::RefCell, collections::{HashMap, HashSet}, time::{Duration, Instant}};

use futures::StreamExt;
use gpui::{div, img, prelude::*, px, rgb, rgba, AnyElement, Context, Entity, FontWeight, HighlightStyle, MouseButton, SharedString, StyledText, Window};

use super::{Action, Browser, Row, Tip, ICONS};
use crate::{
    command_bar,
    dev::t,
    engine::Cmd,
    recall::{self, Hit, Page},
    settings::th,
    store,
    text_input::TextInput,
};
use vela_shell::trace::mark;

/// Une page longue ou qui se complète en route est relue une fois.
const AGAIN: Duration = Duration::from_secs(45);
/// Une page déjà relevée il y a moins que ça ne l'est pas de nouveau.
const FRESH: Duration = Duration::from_secs(600);
/// Les pages montrées en haut de la page Historique, et dans la barre.
const SHOWN: usize = 5;
const IN_BAR: usize = 3;
/// Le nombre de lignes que la barre garde quand des pages s'y ajoutent : elle
/// tient dans une fenêtre de 600 points de haut.
const BAR_ROOM: usize = 9;

/// La page qu'on a sous les yeux, et depuis combien de temps.
struct Watch {
    tab: super::TabId,
    url: String,
    read: Duration,
    /// Combien de relevés déjà demandés ; `None` : cette page n'est pas à relire.
    taken: Option<u8>,
}

pub(super) struct RecallUi {
    watch: Option<Watch>,
    last_look: Instant,
    taken: HashMap<String, Instant>,
    /// Le grand ménage, une fois l'historique chargé.
    tidy_at: Option<Instant>,

    /// Page Historique : ce qu'on a demandé, ce qu'on a reçu.
    asked: (u64, String),
    waiting: bool,
    pub(super) hits: Vec<Hit>,
    /// Change à chaque réponse : la liste se recalcule.
    pub(super) version: u64,

    /// Barre de commande : la question (tapée) et sa réponse.
    bar: (String, Vec<Hit>),
    /// Adresse -> la même, avec le passage à montrer. Ne sert qu'au moment
    /// d'ouvrir : ni l'onglet, ni la session, ni le compte n'en gardent rien.
    aims: HashMap<String, String>,

    info: RefCell<(Option<recall::Info>, Option<Instant>)>,
    site: Entity<TextInput>,
    confirm: bool,
}

impl RecallUi {
    pub fn new(cx: &mut Context<Browser>) -> Self {
        Self {
            watch: None,
            last_look: Instant::now(),
            taken: HashMap::new(),
            tidy_at: None,
            asked: (0, String::new()),
            waiting: false,
            hits: Vec::new(),
            version: 0,
            bar: Default::default(),
            aims: HashMap::new(),
            info: Default::default(),
            site: cx.new(|cx| TextInput::new(t("exemple.fr", "example.com"), cx)),
            confirm: false,
        }
    }

    /// Une première réponse est-elle encore attendue ?
    pub(super) fn waiting(&self) -> bool {
        self.waiting && self.hits.is_empty()
    }
}

/// « 18 Mo », « 640 Ko ».
fn weight(bytes: u64) -> String {
    let (kilo, mega) = (t("Ko", "KB"), t("Mo", "MB"));
    match bytes {
        0 => format!("0 {kilo}"),
        1..1_048_576 => format!("{} {kilo}", bytes.div_ceil(1024)),
        _ => format!("{} {mega}", (bytes + 524_288) / 1_048_576),
    }
}

/// « 1 234 » en français, « 1,234 » en anglais.
fn number(value: u64) -> String {
    let digits = value.to_string();
    let mut out = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index) % 3 == 0 {
            out.push(if t("fr", "en") == "fr" { '\u{202F}' } else { ',' });
        }
        out.push(digit);
    }
    out
}

/// Sur une seule ligne, l'extrait commence peu avant le premier mot trouvé.
/// Rend aussi les mots trouvés, à leur nouvelle place.
fn one_line(hit: &Hit) -> (String, Vec<std::ops::Range<usize>>) {
    let text = hit.excerpt.text.replace('\n', " ");
    let marks = hit.excerpt.marks.clone();
    let before = marks.first().and_then(|mark| text.get(..mark.start)).unwrap_or_default();
    let Some((at, _)) = before.char_indices().rev().nth(24) else { return (text, marks) };
    let word = before[at..].find(' ').map_or(at, |space| at + space + 1);
    let moved = |place: usize| place - word + '…'.len_utf8();
    (format!("…{}", &text[word..]), marks.into_iter().map(|mark| moved(mark.start)..moved(mark.end)).collect())
}

/// Coupe une ligne entre deux mots, à `room` caractères au plus.
fn cut(line: String, room: usize) -> String {
    match line.char_indices().nth(room) {
        Some((end, _)) => format!("{}…", line[..line[..end].rfind(' ').unwrap_or(end)].trim_end_matches([' ', ',', '.', ';', ':'])),
        None => line,
    }
}

/// Pour la barre : l'extrait prend la place que laisse le titre.
fn short(hit: &Hit, title: &str) -> String {
    let line = one_line(hit).0;
    // (un début de page répète souvent son titre)
    let line = line.strip_prefix(title).map(|rest| rest.trim_start_matches([' ', '·']).to_string()).filter(|rest| !rest.is_empty()).unwrap_or(line);
    cut(line, 78usize.saturating_sub(title.chars().count() * 5 / 4).max(22))
}

/// De l'hébreu ou de l'arabe : gpui n'en renverse le sens que sur une ligne
/// qui ne va pas à la suivante.
fn right_to_left(text: &str) -> bool {
    text.chars().any(|c| matches!(c, '\u{0590}'..='\u{08FF}' | '\u{FB1D}'..='\u{FDFF}' | '\u{FE70}'..='\u{FEFF}'))
}

impl Browser {
    fn recall_on(&self) -> bool {
        !self.private && self.settings.recall
    }

    // ---------- la lecture ----------

    /// L'historique vient d'être lu : le ménage viendra plus tard, au calme.
    pub(super) fn recall_start(&mut self) {
        recall::start();
        self.recall.tidy_at = Some(Instant::now() + Duration::from_secs(20));
    }

    /// Les pages sorties de l'historique (limite, autre version) ou exclues
    /// depuis quittent l'index.
    fn recall_tidy(&self) {
        let known: HashSet<String> = self.history.timeline("").into_iter().map(|(url, _, _)| url).collect();
        recall::tidy(known, self.settings.recall_excluded.clone());
    }

    /// Toutes les demi-secondes environ : la page montrée est-elle lue ?
    pub(super) fn recall_tick(&mut self, window: &Window) {
        if self.private || self.recall.last_look.elapsed() < Duration::from_millis(500) {
            return;
        }
        // (un réveil après une veille ne compte pas pour de la lecture)
        let passed = self.recall.last_look.elapsed().min(Duration::from_secs(1));
        self.recall.last_look = Instant::now();
        if self.recall.tidy_at.is_some_and(|at| at <= Instant::now()) {
            self.recall.tidy_at = None;
            self.recall_tidy();
        }
        if !self.settings.recall || !(window.is_window_active() || vela_shell::dev_background()) {
            return;
        }
        let Some(tab) = self.active.filter(|id| self.shown == Some(*id)).and_then(|id| self.tab(id)) else { return };
        if tab.loading || !tab.loaded {
            return;
        }
        let (id, url) = (tab.id, tab.url.clone());
        if !self.recall.watch.as_ref().is_some_and(|watch| watch.tab == id && watch.url == url) {
            let fresh = self.recall.taken.get(&url).is_some_and(|at| at.elapsed() < FRESH);
            let wanted = !fresh && recall::allowed(&url, &self.settings.recall_excluded);
            self.recall.watch = Some(Watch { tab: id, url, read: Duration::ZERO, taken: wanted.then_some(0) });
            return;
        }
        let Some(watch) = &mut self.recall.watch else { return };
        let Some(taken) = watch.taken else { return };
        watch.read += passed;
        if watch.read < if taken == 0 { recall::READING } else { AGAIN } {
            return;
        }
        watch.taken = (taken == 0).then_some(1);
        self.recall.taken.retain(|_, at| at.elapsed() < FRESH);
        self.recall.taken.insert(watch.url.clone(), Instant::now());
        self.engine.send(Cmd::PageText { id });
    }

    /// Le texte de la page est arrivé (ou rien, si elle est à taire).
    pub(super) fn recall_text(&mut self, id: super::TabId, json: &str) {
        #[derive(serde::Deserialize)]
        struct Text {
            url: String,
            title: String,
            text: String,
        }
        if !self.recall_on() {
            return;
        }
        let Ok(Some(found)) = serde_json::from_str::<Option<Text>>(json) else { return };
        let Some(tab) = self.tab(id) else { return };
        // (entre la demande et la réponse, la page a pu changer, ou quitter l'historique)
        let same = recall::without_passage(&found.url) == recall::without_passage(&tab.url);
        if !same || !self.history.visited(&tab.url) || !recall::allowed(&tab.url, &self.settings.recall_excluded) {
            return;
        }
        let title = if found.title.trim().is_empty() { tab.title.clone() } else { found.title };
        recall::put(Page { url: tab.url.clone(), title, text: found.text, at: store::now() });
    }

    /// L'adresse à demander au moteur : avec le passage, si l'on vient d'un
    /// résultat de contenu.
    pub(super) fn recall_aim(&mut self, url: String) -> String {
        self.recall.aims.remove(&url).unwrap_or(url)
    }

    // ---------- la page Historique ----------

    /// Demande les pages dont le texte correspond, si la recherche a changé.
    pub(super) fn recall_history_ask(&mut self, query: &str, cx: &mut Context<Self>) {
        // (une page retirée à l'instant n'attend pas la réponse pour partir)
        let history = &self.history;
        self.recall.hits.retain(|hit| history.visited(&hit.url));
        let generation = self.history.generation();
        if self.recall.asked.0 == generation && self.recall.asked.1 == query {
            return;
        }
        let changed = self.recall.asked.1 != query;
        self.recall.asked = (generation, query.to_string());
        let wanted = self.recall_on() && query.chars().count() >= 2;
        let executor = cx.background_executor().clone();
        self.recall.waiting = wanted && changed;
        if !wanted {
            if !self.recall.hits.is_empty() {
                self.recall.hits.clear();
                self.recall.version += 1;
            }
            return;
        }
        let asked = self.recall.asked.clone();
        cx.spawn(async move |this, cx| {
            // Le temps d'une frappe : on ne cherche pas à chaque lettre.
            executor.timer(Duration::from_millis(40)).await;
            let answers = this.update(cx, |this, _| (this.recall.asked == asked).then(|| recall::search(&asked.1, SHOWN, true)));
            let Ok(Some(answers)) = answers else { return };
            let mut answers = answers;
            loop {
                let hits = match &mut answers {
                    Some(answers) => answers.next().await,
                    None => None,
                };
                let last = hits.is_none();
                let alive = this.update(cx, |this, cx| {
                    if this.recall.asked != asked {
                        return false;
                    }
                    if let Some(hits) = hits {
                        this.recall.hits = hits;
                        this.recall.version += 1;
                    } else if answers.is_none() {
                        this.recall.hits.clear();
                        this.recall.version += 1;
                    }
                    this.recall.waiting = false;
                    cx.notify();
                    true
                });
                if last || !matches!(alive, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
    }

    /// Note où mener quand on ouvrira l'une des pages affichées.
    pub(super) fn recall_aim_history(&mut self) {
        self.recall.aims = self.recall.hits.iter().map(|hit| (hit.url.clone(), hit.target())).collect();
    }

    /// Un résultat de contenu : deux lignes de la liste pour un seul élément
    /// (le titre, puis l'extrait). `rest` : on dessine depuis la seconde,
    /// parce que la première est sortie de l'écran.
    pub(super) fn recall_hit(&self, hit: usize, rest: bool, selected: bool, height: f32, icon: Option<std::sync::Arc<gpui::RenderImage>>, time: String, cx: &mut Context<Self>) -> AnyElement {
        let Some(found) = self.recall.hits.get(hit) else { return div().h(px(height)).into_any_element() };
        let host = store::display_host(&found.url).to_string();
        let name = if found.title.trim().is_empty() { found.url.clone() } else { found.title.clone() };
        let group = SharedString::from(format!("recall-hit-{hit}"));
        let icon = match icon {
            Some(icon) => img(icon).size(px(16.)).rounded(px(3.)).into_any_element(),
            None => div()
                .size(px(16.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(5.))
                .bg(rgba(0xffffff1f))
                .text_size(px(10.))
                .text_color(rgb(th().text))
                .child(host.chars().next().unwrap_or('•').to_uppercase().to_string())
                .into_any_element(),
        };
        let relief = HighlightStyle { color: Some(rgb(th().text).into()), font_weight: Some(FontWeight::SEMIBOLD), ..Default::default() };
        let alone = right_to_left(&found.excerpt.text);
        let (line, marks) = if alone {
            let (line, mut marks) = one_line(found);
            let line = cut(line, 96);
            let kept = line.trim_end_matches('…').len();
            marks.retain(|mark| mark.end <= kept);
            (line, marks)
        } else {
            (found.excerpt.text.replace('\n', " "), found.excerpt.marks.clone())
        };
        let excerpt = StyledText::new(line).with_highlights(marks.into_iter().map(|mark| (mark, relief)).collect::<Vec<_>>());
        let (open_url, background_url, remove_url) = (found.url.clone(), found.url.clone(), found.url.clone());
        div()
            .h(px(height))
            .w_full()
            .relative()
            .child(
                div()
                    .id(("recall-hit", hit))
                    .group(group.clone())
                    .absolute()
                    .left_0()
                    .right_0()
                    .top(px(if rest { -height } else { 0. }))
                    .h(px(height * 2.0 - 4.0))
                    .px(px(12.))
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .rounded(px(10.))
                    .cursor_pointer()
                    .when(selected, |row| row.bg(rgba(th().hover)))
                    .hover(|style| style.bg(rgba(th().hover)))
                    .on_click(cx.listener(move |this, event: &gpui::ClickEvent, window, cx| {
                        if this.history_just_removed() {
                            return;
                        }
                        this.history_activate(open_url.clone(), event.modifiers().control, window, cx);
                    }))
                    .on_mouse_up(MouseButton::Middle, cx.listener(move |this, _, window, cx| this.history_activate(background_url.clone(), true, window, cx)))
                    .child(div().w(px(40.)).flex_none().whitespace_nowrap().text_size(px(11.5)).text_color(rgb(th().dim)).child(time))
                    .child(div().size(px(16.)).flex_none().child(icon))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .flex()
                            .flex_col()
                            .gap(px(1.))
                            .child(
                                div()
                                    .flex()
                                    .items_baseline()
                                    .gap(px(10.))
                                    .child(div().flex_1().min_w_0().overflow_hidden().line_clamp(1).text_ellipsis().text_size(px(13.)).child(name))
                                    .child(
                                        div()
                                            .min_w_0()
                                            .max_w(px(190.))
                                            .flex_none()
                                            .overflow_hidden()
                                            .line_clamp(1)
                                            .text_ellipsis()
                                            .text_size(px(11.5))
                                            .text_color(rgba(th().faint))
                                            .child(host),
                                    ),
                            )
                            .child(div().w_full().overflow_hidden().map(|line| if alone { line.whitespace_nowrap() } else { line.line_clamp(2) }).text_ellipsis().text_size(px(12.)).line_height(px(16.)).text_color(rgb(th().dim)).child(excerpt)),
                    )
                    .child(
                        div()
                            .id(("recall-remove", hit))
                            .size(px(24.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(7.))
                            .font_family(ICONS)
                            .text_size(px(9.))
                            .text_color(rgb(th().dim))
                            .when(!selected, |cross| cross.invisible().group_hover(group, |style| style.visible()))
                            .hover(|style| style.bg(rgba(0xffffff1c)).text_color(rgb(th().text)))
                            .tooltip(|_window, cx| cx.new(|_| Tip(t("Retirer de l'historique", "Remove from history").into())).into())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.history_remove(&remove_url, cx);
                            }))
                            .child("\u{E711}"),
                    ),
            )
            .into_any_element()
    }

    // ---------- la barre de commande ----------

    /// Après la frappe, sans la retenir : la réponse s'ajoute sous les
    /// résultats habituels quand elle arrive.
    pub(super) fn recall_bar_ask(&mut self, typed: &str, generation: u64, cx: &mut Context<Self>) {
        let query = typed.trim().to_string();
        if !self.recall_on() || query.chars().count() < 3 || store::as_address(&query).is_some() || query.starts_with("ai ") {
            return;
        }
        let executor = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            executor.timer(Duration::from_millis(80)).await;
            let current = |this: &Self| this.bar.as_ref().is_some_and(|bar| bar.generation == generation);
            let Ok(Some(mut answers)) = this.update(cx, |this, _| current(this).then(|| recall::search(&query, IN_BAR + 3, false)).flatten()) else { return };
            while let Some(hits) = answers.next().await {
                let alive = this.update(cx, |this, cx| {
                    if !current(this) {
                        return false;
                    }
                    this.recall.bar = (query.clone(), hits);
                    this.refresh_rows(cx);
                    cx.notify();
                    true
                });
                if !matches!(alive, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
    }

    /// Ajoute les pages trouvées par leur texte après les lignes habituelles.
    pub(super) fn recall_bar_rows(&mut self, typed: &str, rows: &mut Vec<Row>) {
        self.recall.aims.clear();
        if self.recall.bar.0 != typed.trim() || !self.recall_on() {
            return;
        }
        let mut found = Vec::new();
        for hit in &self.recall.bar.1 {
            // (une page déjà proposée au-dessus, ou ouverte, ne revient pas)
            let shown = rows.iter().any(|row| match &row.action {
                Action::Go(url) => *url == hit.url,
                Action::Switch(id) => self.tab(*id).is_some_and(|tab| tab.url == hit.url),
                _ => false,
            });
            if shown || !self.history.visited(&hit.url) || found.len() == IN_BAR {
                continue;
            }
            self.recall.aims.insert(hit.url.clone(), hit.target());
            let title = if hit.title.trim().is_empty() { store::display_host(&hit.url).to_string() } else { hit.title.clone() };
            found.push(Row {
                icon: command_bar::ICON_HISTORY,
                detail: short(hit, &title),
                title,
                hint: t("Dans vos pages", "In your pages").into(),
                action: Action::Go(hit.url.clone()),
                new_tab: false,
            });
        }
        if found.is_empty() {
            return;
        }
        rows.truncate(BAR_ROOM - found.len());
        rows.append(&mut found);
    }

    // ---------- les réglages ----------

    /// Relit la taille de l'index, hors du fil de l'interface.
    fn recall_measure(&self, cx: &mut Context<Self>) {
        {
            let mut info = self.recall.info.borrow_mut();
            if info.1.is_some_and(|at| at.elapsed() < Duration::from_secs(2)) {
                return;
            }
            info.1 = Some(Instant::now());
        }
        let Some(mut answer) = recall::info() else { return };
        cx.spawn(async move |this, cx| {
            let Some(info) = answer.next().await else { return };
            let _ = this.update(cx, |this, cx| {
                this.recall.info.borrow_mut().0 = Some(info);
                cx.notify();
            });
        })
        .detach();
    }

    fn recall_wipe(&mut self) {
        recall::clear();
        self.recall.confirm = false;
        self.recall.taken.clear();
        self.recall.watch = None;
        self.recall.hits.clear();
        self.recall.bar = Default::default();
        self.recall.aims.clear();
        self.recall.info.borrow_mut().1 = None;
        self.say(t("Texte des pages effacé", "Page text cleared"));
    }

    /// Ajoute le site écrit dans le champ à ceux qu'on ne lit jamais.
    pub(super) fn recall_exclude(&mut self, cx: &mut Context<Self>) {
        let typed = self.recall.site.read(cx).text().to_string();
        if typed.trim().is_empty() {
            return;
        }
        let Some(site) = recall::clean_site(&typed) else {
            self.say(t("Écrivez un site, comme exemple.fr", "Type a site, like example.com"));
            return cx.notify();
        };
        if !self.settings.recall_excluded.contains(&site) {
            self.settings.recall_excluded.push(site);
            self.settings.recall_excluded.sort();
            self.settings.save();
        }
        self.recall.site.update(cx, |field, cx| field.set_text("", false, cx));
        self.recall.watch = None;
        // (ce qui était déjà gardé de ce site s'en va aussi)
        self.recall_tidy();
        self.recall.info.borrow_mut().1 = None;
        cx.notify();
    }

    pub(super) fn recall_rows(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        if self.private {
            return Vec::new();
        }
        self.recall_measure(cx);
        let on = self.settings.recall;
        let info = self.recall.info.borrow().0.clone();
        let mut rows = vec![Self::setting(
            t("Retrouver une page par son texte", "Find a page by its text"),
            t(
                "Le texte des pages que vous lisez est gardé sur ce PC, chiffré, pour la recherche de l'historique et de la barre. Rien n'est envoyé. Jamais en navigation privée, ni sur les pages de banque, de paiement, de messagerie ou de connexion.",
                "The text of pages you read is kept on this PC, encrypted, for history and bar search. Nothing is sent. Never in private browsing, nor on banking, payment, messaging or sign-in pages.",
            ),
            self.on_off("recall", on, cx, |this, on| {
                this.settings.recall = on;
                this.settings.save();
            }),
        )];
        let (pages, bytes) = info.as_ref().map_or((0, 0), |info| (info.pages, info.bytes));
        let kept = match info.as_ref().and_then(|info| info.trouble.clone()) {
            Some(trouble) => format!("{} {trouble}", t("L'index ne répond pas :", "The index is not responding:")),
            None if info.is_none() => t("Calcul en cours…", "Measuring…").to_string(),
            None if pages == 0 => t("Aucune page gardée pour l'instant.", "No pages kept yet.").to_string(),
            None => format!(
                "{} {}, {}. {}",
                number(pages),
                if pages == 1 { "page" } else { "pages" },
                weight(bytes),
                t("Effacer l'historique efface aussi ce texte.", "Clearing history clears this text too.")
            ),
        };
        let controls = if bytes == 0 {
            Vec::new()
        } else if self.recall.confirm {
            vec![
                self.pill("recall-wipe-yes", t("Effacer pour de bon", "Clear for good"), true, cx, |this, _, _| this.recall_wipe()),
                self.pill("recall-wipe-no", t("Annuler", "Cancel"), false, cx, |this, _, _| this.recall.confirm = false),
            ]
        } else {
            vec![self.pill("recall-wipe", t("Effacer", "Clear"), false, cx, |this, _, _| this.recall.confirm = true)]
        };
        rows.push(Self::setting(t("Texte gardé", "Text kept"), kept, controls));
        if on {
            let excluded = &self.settings.recall_excluded;
            rows.push(Self::setting(
                t("Sites jamais lus", "Sites never read"),
                t("Leurs pages restent dans l'historique, sans leur texte.", "Their pages stay in history, without their text."),
                vec![
                    self.field("recall-site", &self.recall.site, 170., cx),
                    self.pill("recall-site-add", t("Ajouter", "Add"), false, cx, |this, _, cx| this.recall_exclude(cx)),
                ],
            ));
            if !excluded.is_empty() {
                rows.push(
                    div()
                        .py(px(12.))
                        .flex()
                        .flex_wrap()
                        .gap(px(6.))
                        .border_b_1()
                        .border_color(rgba(th().stroke))
                        .children(excluded.iter().enumerate().map(|(index, site)| {
                            let gone = site.clone();
                            self.pill(("recall-excluded", index), format!("{site}  ×"), false, cx, move |this, _, _| {
                                this.settings.recall_excluded.retain(|site| *site != gone);
                                this.settings.save();
                                this.recall.watch = None;
                            })
                        }))
                        .into_any_element(),
                );
            }
        }
        rows
    }

    /// Essais : `recall-off`, `recall-on`, `recall-wipe`, `recall-exclude:site`,
    /// `recall-pick` (choisit le premier résultat de contenu de la barre),
    /// `recall-info`.
    pub(super) fn recall_dev(&mut self, name: &str, argument: &str, cx: &mut Context<Self>) {
        match name {
            "recall-on" | "recall-off" => {
                self.settings.recall = name == "recall-on";
                self.settings.save();
            }
            "recall-pick" => {
                let aims = &self.recall.aims;
                if let Some(bar) = &mut self.bar {
                    bar.selected = bar.rows.iter().position(|row| matches!(&row.action, Action::Go(url) if aims.contains_key(url))).unwrap_or(bar.selected);
                }
            }
            "recall-wipe" if argument == "ask" => self.recall.confirm = true,
            "recall-wipe" => self.recall_wipe(),
            "recall-exclude" => {
                self.recall.site.update(cx, |field, cx| field.set_text(argument, false, cx));
                self.recall_exclude(cx);
            }
            _ => {
                let Some(mut answer) = recall::info() else { return };
                cx.spawn(async move |_, _| {
                    if let Some(info) = answer.next().await {
                        mark(&format!("index : {} pages, {} octets, {:?}", info.pages, info.bytes, info.trouble));
                    }
                })
                .detach();
            }
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bar_excerpt_starts_near_the_word() {
        let text = "Une très longue introduction sans intérêt qui précède enfin le tahini dans la sauce".to_string();
        let at = text.find("tahini").unwrap();
        let mut hit = Hit { excerpt: recall::Excerpt { text, marks: vec![at..at + 6], anchor: String::new() }, url: String::new(), title: String::new(), at: 0 };
        let (line, marks) = one_line(&hit);
        assert!(line.starts_with('…') && line.contains("tahini dans la sauce") && line.chars().count() < 55, "{line}");
        assert_eq!(&line[marks[0].clone()], "tahini");
        let tight = short(&hit, "Un titre de page plutôt long, comme souvent");
        assert!(tight.chars().count() <= 26 && tight.ends_with('…'), "{tight}");
        hit.excerpt.text = "L'eau, été\ncomme hiver".into();
        hit.excerpt.marks = vec![2..5];
        assert_eq!(short(&hit, "Saisons"), "L'eau, été comme hiver");
    }
}
