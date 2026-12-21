//! Renommer un onglet, sur place dans la barre latérale : double-clic sur le
//! titre ou entrée du menu. Entrée valide, Échap annule, un nom vide rend son
//! titre à la page. Le nom suit l'onglet d'un ordinateur à l'autre (`sync::labels`)
//! et la page ne peut pas l'écraser : elle ne change que `title`.

use gpui::{div, prelude::*, px, rgba, AnyElement, Context, Entity, Window};

use super::{Browser, Tab, TabId};
use crate::{
    settings::th,
    text_input::TextInput,
};

/// Le nom le plus long qu'on garde.
const LONGEST: usize = 100;

pub(super) struct TabRename {
    /// L'onglet en cours de renommage.
    pub(super) id: Option<TabId>,
    /// Le dossier en cours de renommage (le champ est le même).
    pub(super) folder: Option<String>,
    /// Le dossier dont on demande s'il faut fermer tous les onglets.
    pub(super) confirm: Option<String>,
    pub(super) input: Entity<TextInput>,
}

impl TabRename {
    pub fn new(cx: &mut Context<Browser>) -> Self {
        Self { id: None, folder: None, confirm: None, input: cx.new(|cx| TextInput::new(("Nom de l'onglet", "Tab name"), cx)) }
    }
}

/// Ce que l'on retient d'un nom tapé : espaces ramenés à un, longueur bornée,
/// pas de caractère de contrôle. Vide : l'onglet reprend le titre de sa page.
pub(super) fn clean_name(typed: &str) -> String {
    let cleaned: String = typed.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    cleaned.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(LONGEST).collect()
}

impl Tab {
    /// Ce qu'on affiche : le nom choisi, sinon le titre de la page.
    pub(super) fn label(&self) -> &str {
        if self.name.is_empty() { &self.title } else { &self.name }
    }
}

impl Browser {
    /// Un nom est en cours de saisie (onglet ou dossier).
    pub(super) fn renaming(&self) -> bool {
        self.tab_rename.id.is_some() || self.tab_rename.folder.is_some() || self.tab_rename.confirm.is_some()
    }

    pub(super) fn start_tab_rename(&mut self, id: TabId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(current) = self.tab(id).map(|tab| tab.label().to_string()) else { return };
        self.tab_menu = None;
        self.tab_rename.folder = None;
        self.tab_rename.id = Some(id);
        self.tab_rename.input.update(cx, |input, cx| input.set_text(&current, true, cx));
        let field = self.tab_rename.input.clone();
        self.focus_field(&field, window, cx);
        cx.notify();
    }

    pub(super) fn commit_tab_rename(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.tab_rename.id.take() else { return };
        let name = clean_name(self.tab_rename.input.read(cx).text());
        if let Some(tab) = self.tabs.iter_mut().find(|tab| tab.id == id) {
            // (un nom identique au titre de la page ne sert à rien : on le laisse suivre la page)
            tab.name = if name == tab.title { String::new() } else { name };
            if tab.is_mark() {
                self.history.rename_bookmark(&tab.home, tab.label());
                self.history.save_if_dirty();
            }
        }
        self.save();
        self.keyboard_to_page();
        cx.notify();
    }

    pub(super) fn cancel_tab_rename(&mut self, cx: &mut Context<Self>) {
        let was = self.tab_rename.id.take().is_some() | self.tab_rename.folder.take().is_some() | self.tab_rename.confirm.take().is_some();
        if was {
            self.keyboard_to_page();
            cx.notify();
        }
    }

    /// Les touches pendant le renommage. Rend vrai si elle est prise.
    pub(super) fn tab_rename_key(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        match key {
            "enter" if self.tab_rename.confirm.is_some() => self.cancel_tab_rename(cx),
            "enter" if self.tab_rename.folder.is_some() => self.commit_folder_rename(cx),
            "enter" => self.commit_tab_rename(cx),
            "escape" => self.cancel_tab_rename(cx),
            _ => return false,
        }
        true
    }

    /// Actions d'essai : `tab-rename:nom` (l'onglet actif, validé), `tab-rename-start`, `tab-rename-cancel`.
    pub(super) fn tab_rename_dev(&mut self, action: &str, window: &mut Window, cx: &mut Context<Self>) {
        let (name, argument) = action.split_once(':').unwrap_or((action, ""));
        match name {
            "tab-rename-start" => {
                if let Some(id) = self.active {
                    self.start_tab_rename(id, window, cx);
                }
            }
            "tab-rename" => {
                if let Some(id) = self.active {
                    self.start_tab_rename(id, window, cx);
                    self.tab_rename.input.update(cx, |input, cx| input.set_text(argument, false, cx));
                    self.commit_tab_rename(cx);
                }
            }
            "tab-rename-cancel" => self.cancel_tab_rename(cx),
            _ => {}
        }
    }

    /// Le champ, à la place du titre dans la ligne de l'onglet.
    pub(super) fn tab_rename_field(&self) -> AnyElement {
        div()
            .flex_1()
            .min_w_0()
            .h(px(24.))
            .px(px(6.))
            .flex()
            .items_center()
            .overflow_hidden()
            .rounded(px(7.))
            .bg(rgba(0xffffff1a))
            .border_1()
            .border_color(rgba(th().stroke))
            .child(self.tab_rename.input.clone())
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::SavedTab;

    #[test]
    fn a_typed_name_is_cleaned_and_bounded() {
        assert_eq!(clean_name("  Mon   onglet \n"), "Mon onglet");
        assert_eq!(clean_name("   "), "");
        assert_eq!(clean_name("a\tb\u{7}c"), "a b c");
        assert_eq!(clean_name(&"x".repeat(500)).chars().count(), LONGEST);
    }

    #[test]
    fn a_saved_tab_from_before_renaming_still_loads_and_the_name_round_trips() {
        let old = r#"{"id":1,"kind":"normal","title":"T","url":"https://a.example/"}"#;
        let tab: SavedTab = serde_json::from_str(old).unwrap();
        assert_eq!(tab.name, "");
        let named = SavedTab { name: "Mon nom".to_string(), ..tab };
        let again: SavedTab = serde_json::from_str(&serde_json::to_string(&named).unwrap()).unwrap();
        assert_eq!(again.name, "Mon nom");
    }
}
