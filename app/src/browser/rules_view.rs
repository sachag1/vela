//! Les liens rangés tout seuls : quel espace reçoit un nouvel onglet, la
//! section Liens des réglages, et « Toujours ouvrir ce site dans… » au clic
//! droit d'un onglet. La règle elle-même : `link_rules.rs`.

use gpui::{prelude::*, AnyElement, Context, Entity, Pixels, Point, SharedString, Window};

use super::{settings_view::Section, Browser, MenuAction, MenuMode, MenuRow, TabId};
use crate::{
    dev::t,
    keys::Command,
    link_rules::{self, LinkRule},
    store,
    text_input::TextInput,
};

pub(super) struct RulesState {
    input: Entity<TextInput>,
    /// L'espace choisi pour la règle qu'on écrit ; sinon l'espace courant.
    space: Option<String>,
    /// Le site de la règle qu'on modifie.
    editing: Option<String>,
    error: Option<SharedString>,
}

impl RulesState {
    pub fn new(cx: &mut Context<Browser>) -> Self {
        Self {
            input: cx.new(|cx| TextInput::new(("github.com", "github.com"), cx)),
            space: None,
            editing: None,
            error: None,
        }
    }
}

impl Browser {
    // ---------- où va un lien ----------

    fn rule_for(&self, url: &str) -> Option<&LinkRule> {
        link_rules::find(&self.settings.link_rules, url, |id| self.spaces.iter().any(|space| space.id == id))
    }

    /// L'espace où une règle envoie cette adresse, si ce n'est pas `here`.
    pub(super) fn ruled_space(&self, url: &str, here: &str) -> Option<String> {
        self.rule_for(url).map(|rule| rule.space.clone()).filter(|space| space != here)
    }

    /// Ouvre une adresse devant, dans l'espace que veut sa règle.
    pub(super) fn open_ruled(&mut self, url: String, window: &mut Window, cx: &mut Context<Self>) -> TabId {
        if let Some(space) = self.ruled_space(&url, &self.space_id()) {
            self.current_space = self.spaces.iter().position(|known| known.id == space).unwrap_or(self.current_space);
        }
        self.open(url, window, cx)
    }

    /// Un onglet s'est ouvert derrière, dans un autre espace : le dire.
    pub(super) fn say_ruled(&mut self, space: &str) {
        let name = self.space_name(space);
        self.say(format!("{} {name}", t("Ouvert dans", "Opened in")));
    }

    fn space_name(&self, id: &str) -> String {
        self.spaces.iter().find(|space| space.id == id).map(|space| space.name.clone()).unwrap_or_default()
    }

    // ---------- menu d'un onglet ----------

    fn rule_site(&self, id: TabId) -> Option<String> {
        let tab = self.tab(id)?;
        if self.private || !store::is_web_address(&tab.url, false) {
            return None;
        }
        link_rules::clean_site(store::host_of(&tab.url))
    }

    pub(super) fn can_rule(&self, id: TabId) -> bool {
        self.rule_site(id).is_some()
    }

    pub(super) fn open_rule_menu(&mut self, id: TabId, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        if self.can_rule(id) {
            self.open_menu(id, at, MenuMode::Rule, window, cx);
        }
    }

    pub(super) fn rule_menu_rows(&self, id: TabId) -> Vec<MenuRow> {
        let (Some(site), Some(tab)) = (self.rule_site(id), self.tab(id)) else { return Vec::new() };
        let rule = self.rule_for(&tab.url);
        let mut rows = vec![MenuRow::Heading(format!("{} {site}", t("Toujours ouvrir", "Always open")).into())];
        for (index, space) in self.spaces.iter().enumerate() {
            let chosen = rule.is_some_and(|rule| rule.space == space.id);
            let glyph = if chosen { "\u{E73E}".to_string() } else { self.space_icon(index).to_string() };
            rows.push(MenuRow::Item(glyph, space.name.clone().into(), space.name.clone(), MenuAction::RuleTo(space.id.clone())));
        }
        rows.push(MenuRow::Separator);
        if rule.is_some() {
            rows.push(MenuRow::Item("\u{E74D}".into(), t("Retirer la règle", "Remove the rule").into(), "Remove the rule".into(), MenuAction::RuleRemove));
        }
        rows.push(MenuRow::Item("\u{E713}".into(), t("Toutes les règles", "All rules").into(), "All rules".into(), MenuAction::RuleList));
        rows
    }

    pub(super) fn rule_to(&mut self, id: TabId, space: &str) {
        let Some(site) = self.rule_site(id) else { return };
        link_rules::set(&mut self.settings.link_rules, &site, space);
        self.settings.save();
        self.say(format!("{site} {} {}", t("s'ouvrira dans", "will open in"), self.space_name(space)));
    }

    pub(super) fn rule_remove(&mut self, id: TabId) {
        let Some(site) = self.tab(id).and_then(|tab| self.rule_for(&tab.url)).map(|rule| rule.site.clone()) else { return };
        self.forget_rule(&site);
        self.say(format!("{} {site}", t("Règle retirée :", "Rule removed:")));
    }

    fn forget_rule(&mut self, site: &str) {
        self.settings.link_rules.retain(|rule| rule.site != site);
        self.settings.save();
    }

    // ---------- réglages ----------

    /// Ouvre les réglages sur cette section (barre de commande, menu).
    pub(super) fn open_settings_at(&mut self, section: Section, window: &mut Window, cx: &mut Context<Self>) {
        self.panel = None;
        self.run(Command::Settings, window, cx);
        // (refusé en navigation privée)
        if self.panel.is_some() {
            self.panel = Some(section);
        }
    }

    fn chosen_space(&self) -> String {
        let wanted = self.rules.space.as_ref().filter(|id| self.spaces.iter().any(|space| space.id == **id));
        wanted.cloned().unwrap_or_else(|| self.space_id())
    }

    fn clear_rule(&mut self, cx: &mut Context<Self>) {
        self.rules.editing = None;
        self.rules.space = None;
        self.rules.error = None;
        self.rules.input.update(cx, |input, cx| input.set_text("", false, cx));
    }

    /// Entrée dans le champ, ou le bouton : garder la règle.
    pub(super) fn rules_enter(&mut self, cx: &mut Context<Self>) {
        let typed = self.rules.input.read(cx).text().to_string();
        let Some(site) = link_rules::clean_site(&typed) else {
            self.rules.error = Some(
                t(
                    "Écrivez l'adresse d'un site, comme github.com ou github.com/vela.",
                    "Type a site address, such as github.com or github.com/vela.",
                )
                .into(),
            );
            cx.notify();
            return;
        };
        let space = self.chosen_space();
        if let Some(old) = self.rules.editing.take().filter(|old| *old != site) {
            self.settings.link_rules.retain(|rule| rule.site != old);
        }
        link_rules::set(&mut self.settings.link_rules, &site, &space);
        self.settings.save();
        self.clear_rule(cx);
        cx.notify();
    }

    fn edit_rule(&mut self, rule: &LinkRule, window: &mut Window, cx: &mut Context<Self>) {
        self.rules.editing = Some(rule.site.clone());
        self.rules.space = Some(rule.space.clone());
        self.rules.error = None;
        self.rules.input.update(cx, |input, cx| input.set_text(&rule.site, true, cx));
        let field = self.rules.input.clone();
        self.focus_field(&field, window, cx);
    }

    pub(super) fn rules_rows(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let editing = self.rules.editing.is_some();
        let chosen = self.chosen_space();
        let spaces = self
            .spaces
            .iter()
            .enumerate()
            .map(|(index, space)| {
                let id = space.id.clone();
                self.pill(("rule-space", index), space.name.clone(), space.id == chosen, cx, move |this, _, _| {
                    this.rules.space = Some(id.clone())
                })
            })
            .collect();
        let save = if editing { t("Enregistrer", "Save") } else { t("Ajouter", "Add") };
        let mut controls = vec![
            self.field("rule-site", &self.rules.input, 190.0, cx),
            self.pill("rule-save", save, true, cx, |this, _, cx| this.rules_enter(cx)),
        ];
        if editing {
            controls.push(self.pill("rule-cancel", t("Annuler", "Cancel"), false, cx, |this, _, cx| this.clear_rule(cx)));
        }
        let hint = t(
            "Ses sous-domaines suivent. Un début d'adresse convient aussi : github.com/vela.",
            "Its subdomains follow. The start of an address works too: github.com/vela.",
        );
        let mut rows = vec![
            Self::setting(
                t("Ouvrir dans", "Open in"),
                t("L'espace qui reçoit les liens de ce site.", "The space that receives this site's links."),
                spaces,
            ),
            Self::setting(
                if editing { t("Modifier la règle", "Edit the rule") } else { t("Les liens de ce site", "Links from this site") },
                self.rules.error.clone().unwrap_or_else(|| hint.into()),
                controls,
            ),
        ];
        for (index, rule) in self.settings.link_rules.iter().enumerate() {
            let place = self.space_name(&rule.space);
            let detail = if place.is_empty() {
                t("Espace supprimé : cette règle ne fait rien.", "Deleted space: this rule does nothing.").to_string()
            } else {
                format!("{} {place}", t("S'ouvre dans", "Opens in"))
            };
            let (edited, site) = (rule.clone(), rule.site.clone());
            rows.push(Self::setting(
                rule.site.clone(),
                detail,
                vec![
                    self.pill(("rule-edit", index), t("Modifier", "Edit"), false, cx, move |this, window, cx| this.edit_rule(&edited, window, cx)),
                    self.pill(("rule-remove", index), t("Supprimer", "Remove"), false, cx, move |this, _, cx| {
                        if this.rules.editing.as_ref() == Some(&site) {
                            this.clear_rule(cx);
                        }
                        this.forget_rule(&site);
                    }),
                ],
            ));
        }
        rows.push(Self::setting(
            t("À savoir", "Good to know"),
            t(
                "Vaut pour les liens venus d'autres programmes et pour les nouveaux onglets. Une page déjà ouverte reste où elle est. Si deux règles conviennent, la plus haute dans la liste l'emporte. Aussi au clic droit d'un onglet : « Toujours ouvrir ce site dans… ».",
                "Applies to links from other programs and to new tabs. A page already open stays where it is. If two rules fit, the higher one in the list wins. Also on a tab's right-click: “Always open this site in…”.",
            ),
            Vec::new(),
        ));
        rows
    }

    /// Essais : `link:adresse` (comme un lien venu de Windows), `rule-menu`,
    /// `rule-to:espace`, `rule-remove`, `rule-type:texte`, `rule-space:espace`,
    /// `rule-enter`, `rule-edit:site`, `import-file:chemin`.
    pub(super) fn rules_dev(&mut self, name: &str, argument: &str, window: &mut Window, cx: &mut Context<Self>) {
        let space = self.spaces.iter().find(|space| space.name == argument).map(|space| space.id.clone());
        match name {
            "link" => {
                self.panel = None;
                self.open_ruled(argument.to_string(), window, cx);
            }
            "import-file" => self.import_arc(Some(argument.into()), cx),
            "rule-type" => self.rules.input.update(cx, |input, cx| input.set_text(argument, false, cx)),
            "rule-space" => self.rules.space = space,
            "rule-enter" => self.rules_enter(cx),
            "rule-edit" => {
                if let Some(rule) = self.settings.link_rules.iter().find(|rule| rule.site == argument).cloned() {
                    self.edit_rule(&rule, window, cx);
                }
            }
            _ => {
                let Some(id) = self.active else { return };
                match (name, space) {
                    ("rule-menu", _) => self.open_rule_menu(id, gpui::point(gpui::px(150.), gpui::px(120.)), window, cx),
                    ("rule-to", Some(space)) => self.run_menu_action(id, MenuAction::RuleTo(space), window, cx),
                    ("rule-remove", _) => self.run_menu_action(id, MenuAction::RuleRemove, window, cx),
                    _ => {}
                }
            }
        }
    }
}
