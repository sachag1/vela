//! Les espaces : en ajouter, les nommer, leur donner une icône et une couleur,
//! les ranger et les supprimer. Un espace supprimé l'est aussi sur les autres
//! ordinateurs du compte ; il en reste toujours au moins un.

use std::time::{Duration, Instant};

use gpui::{div, prelude::*, px, rgb, rgba, AnyElement, ClickEvent, Context, SharedString, Window};

use super::{
    folders::{glyph, label},
    Browser, Cmd, Kind, Tab, TabId, Tip, ICONS, SIDEBAR_WIDTH,
};
use crate::one_line::one_line;
use crate::{
    dev::t,
    settings::{space_color, th, tint, SPACE_COLORS},
    store::{self, SavedSpace},
    sync::folders::OTHERS,
};

/// Les glyphes qu'on peut donner à un espace (Segoe Fluent Icons). Les
/// premiers sont ceux que reçoivent, dans l'ordre, les espaces sans choix :
/// maison, travail, outils, code…
pub(super) const SPACE_ICONS: [&str; 28] = [
    "\u{E80F}", // maison
    "\u{E821}", // travail
    "\u{E90F}", // outils
    "\u{E943}", // code
    "\u{E7FC}", // jeu
    "\u{E8D6}", // musique
    "\u{E714}", // vidéo
    "\u{E7BF}", // courses
    "\u{EB51}", // cœur
    "\u{E734}", // étoile
    "\u{E774}", // globe
    "\u{E736}", // livre
    "\u{E715}", // courrier
    "\u{E8BD}", // discussion
    "\u{E722}", // appareil photo
    "\u{E709}", // avion
    "\u{E716}", // personnes
    "\u{E787}", // calendrier
    "\u{EA80}", // ampoule
    "\u{E72E}", // cadenas
    "\u{E7C1}", // drapeau
    "\u{E7BE}", // études
    "\u{E790}", // palette
    "\u{E804}", // voiture
    "\u{EC32}", // café
    "\u{E8C7}", // carte bancaire
    "\u{E707}", // lieu
    "\u{E706}", // soleil
];

/// Ce que deviennent les onglets d'un espace qu'on supprime.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Leaving {
    /// Ils passent dans l'espace voisin, avec leurs dossiers.
    Keep,
    /// Ils se ferment ; on les retrouve dans les onglets fermés.
    Close,
}

/// L'espace où l'on arrive quand celui de ce rang disparaît : celui d'avant,
/// sinon celui d'après. Rien s'il est le seul.
pub(super) fn neighbour(index: usize, count: usize) -> Option<usize> {
    match (index, count) {
        (_, 0 | 1) => None,
        (index, count) if index >= count => None,
        (0, _) => Some(1),
        (index, _) => Some(index - 1),
    }
}

/// Les onglets qui appartiennent à un espace (les Essentials sont à tous, et
/// les favoris survivent à leur espace).
fn members(tabs: &[Tab], space: &str) -> Vec<TabId> {
    tabs.iter().filter(|tab| tab.kind != Kind::Essential && !tab.is_mark() && tab.space == space).map(|tab| tab.id).collect()
}

/// La police d'une icône d'espace ou de dossier : celle des glyphes, ou celle des
/// emojis (venus d'Arc), que la première ne sait pas remplacer.
pub(super) fn icon_font(icon: &str) -> &'static str {
    let glyph = icon.chars().next().is_none_or(|first| ('\u{E000}'..='\u{F8FF}').contains(&first));
    if glyph { ICONS } else { "Segoe UI Emoji" }
}

/// Le glyphe d'un espace : le sien, sinon celui de son rang.
pub(super) fn space_glyph(space: &SavedSpace, rank: usize) -> &str {
    if space.icon.is_empty() { SPACE_ICONS[rank % SPACE_ICONS.len()] } else { &space.icon }
}

impl Browser {
    /// Le glyphe d'un espace : le sien, sinon celui de son rang.
    pub(super) fn space_icon(&self, index: usize) -> &str {
        self.spaces.get(index).map_or(SPACE_ICONS[index % SPACE_ICONS.len()], |space| space_glyph(space, index))
    }

    /// Donne au fond de l'interface une teinte de l'espace affiché. Sans
    /// couleur, c'est le fond du thème. (Sans effet si rien n'a changé.)
    pub(super) fn apply_palette(&self) {
        let color = self.spaces.get(self.current_space).and_then(|space| space_color(&space.color));
        let (top, bottom) = match color {
            Some(color) => (tint(th().top, color, 0.16), tint(th().bottom, color, 0.09)),
            None => (th().top, th().bottom),
        };
        self.glass.borrow_mut().set_palette(top, bottom);
    }

    /// Replie ou déplie les onglets épinglés de l'espace affiché.
    pub(super) fn toggle_fold(&mut self, cx: &mut Context<Self>) {
        if let Some(item) = self.spaces.get_mut(self.current_space) {
            item.folded = !item.folded;
            self.save();
        }
        cx.notify();
    }

    /// Donne une icône à un espace ou à un dossier : le sélecteur sert aux deux.
    pub(super) fn set_space_icon(&mut self, id: &str, glyph: String) {
        self.set_folder_look(id, None, Some(&glyph));
        if let Some(space) = self.spaces.iter_mut().find(|space| space.id == id) {
            space.icon = glyph;
            self.save();
        }
    }

    /// Pareil pour la couleur.
    pub(super) fn set_space_color(&mut self, id: &str, color: &str) {
        self.set_folder_look(id, Some(color), None);
        if let Some(space) = self.spaces.iter_mut().find(|space| space.id == id) {
            space.color = color.to_string();
            self.save();
        }
    }

    /// Avance ou recule un espace d'un rang.
    pub(super) fn move_space(&mut self, id: &str, delta: isize) {
        let Some(index) = self.spaces.iter().position(|space| space.id == id) else { return };
        let Some(target) = index.checked_add_signed(delta).filter(|target| *target < self.spaces.len()) else { return };
        // (sans choix, l'icône est celle du rang : elle ne doit pas changer en route)
        for rank in [index, target] {
            self.spaces[rank].icon = self.space_icon(rank).to_string();
        }
        let current = self.space_id();
        self.spaces.swap(index, target);
        self.current_space = self.spaces.iter().position(|space| space.id == current).unwrap_or(0);
        self.save();
    }

    /// Crée un espace, y bascule et ouvre son sélecteur pour le nommer.
    pub(super) fn add_space(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let number = self.spaces.len() + 1;
        // Le premier glyphe de la grille qu'aucun espace n'utilise encore.
        let used: Vec<String> = (0..self.spaces.len()).map(|index| self.space_icon(index).to_string()).collect();
        let icon = SPACE_ICONS
            .iter()
            .find(|glyph| !used.iter().any(|other| other == *glyph))
            .unwrap_or(&SPACE_ICONS[number % SPACE_ICONS.len()]);
        // Un identifiant daté : deux ordinateurs qui créent chacun un espace
        // ne doivent pas se confondre à la synchronisation.
        let mut id = format!("space-{:x}", store::now());
        while self.spaces.iter().any(|space| space.id == id) {
            id.push('x');
        }
        self.spaces.push(SavedSpace {
            id: id.clone(),
            name: format!("{} {number}", t("Espace", "Space")),
            icon: icon.to_string(),
            color: String::new(),
            folded: false,
        });
        let index = self.spaces.len() - 1;
        self.switch_space(index, window, cx);
        self.open_picker(id, window, cx);
    }

    /// Supprime un espace. Le dernier ne se supprime pas.
    pub(super) fn delete_space(&mut self, id: &str, leaving: Leaving, window: &mut Window, cx: &mut Context<Self>) {
        let Some(index) = self.spaces.iter().position(|space| space.id == id) else { return };
        let Some(next) = neighbour(index, self.spaces.len()) else { return };
        let target = self.spaces[next].id.clone();
        if self.picker.is_some() {
            self.close_picker(window, cx);
        }
        let shown = self.current_space == index;
        match leaving {
            Leaving::Keep => {
                for tab in self.tabs.iter_mut().filter(|tab| tab.kind != Kind::Essential && tab.space == id) {
                    tab.space = target.clone();
                }
                for folder in self.folders.iter_mut().filter(|folder| folder.space == id) {
                    folder.space = target.clone();
                }
                // La page qu'on regardait reste à l'écran.
                if let Some(active) = self.active.filter(|_| shown) {
                    self.last_active.insert(target.clone(), active);
                }
            }
            Leaving::Close => {
                // (d'abord ailleurs : fermer la page affichée en choisirait une
                // autre à chaque fois, dans l'espace qu'on quitte)
                if shown {
                    self.switch_space(next, window, cx);
                }
                for tab in members(&self.tabs, id) {
                    // Un onglet épinglé s'endort au lieu de se fermer : il
                    // redevient d'abord un onglet ordinaire.
                    if let Some(tab) = self.tab_mut(tab) {
                        tab.kind = Kind::Normal;
                        tab.folder.clear();
                    }
                    self.close(tab, window, cx);
                }
                // Les favoris ne se ferment pas : leurs dossiers passent à côté.
                self.folders.retain(|folder| folder.space != id || folder.kind == Kind::Pinned);
                for folder in self.folders.iter_mut().filter(|folder| folder.space == id) {
                    folder.space = target.clone();
                }
                for tab in self.tabs.iter_mut().filter(|tab| tab.is_mark() && tab.space == id) {
                    tab.space = target.clone();
                }
            }
        }
        let current = if shown { target } else { self.space_id() };
        self.spaces.retain(|space| space.id != id);
        self.current_space = self.spaces.iter().position(|space| space.id == current).unwrap_or(0);
        self.last_active.remove(id);
        // Un espace vide gardait l'écran sans page : montrer celle du voisin.
        if shown && self.active.is_none() {
            if let Some(tab) = self.landing_tab(&current) {
                self.select(tab, window, cx);
            }
        }
        self.say(t("Espace supprimé", "Space deleted"));
        self.save();
        cx.notify();
    }

    /// « Supprimer » : tout de suite si l'espace est vide, sinon on demande ce
    /// que deviennent ses onglets.
    pub(super) fn ask_delete_space(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if members(&self.tabs, id).is_empty() {
            return self.delete_space(id, Leaving::Keep, window, cx);
        }
        self.picker_confirm = true;
        cx.notify();
    }

    pub(super) fn open_picker(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        let space = self.spaces.iter().find(|space| space.id == id).map(|space| space.name.clone());
        let Some(name) = space.or_else(|| self.folder(&id).map(label)) else { return };
        self.bar = None;
        self.picker = Some(id);
        self.picker_confirm = false;
        self.picker_input.update(cx, |input, cx| input.set_text(&name, true, cx));
        let field = self.picker_input.clone();
        self.focus_field(&field, window, cx);
        cx.notify();
    }

    /// Un clic sur ce qui ouvre le sélecteur : l'ouvre, ou le referme. (Le
    /// clic qui vient de le refermer, en tombant dehors, ne le rouvre pas.)
    pub(super) fn toggle_picker(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.picker.as_deref() == Some(id) {
            self.close_picker(window, cx);
        } else if self.picker_closed.is_none_or(|at| at.elapsed() > Duration::from_millis(300)) {
            self.open_picker(id.to_string(), window, cx);
        }
    }

    pub(super) fn close_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.picker.take() else { return };
        self.picker_confirm = false;
        // Un nom vidé retrouve un nom par défaut.
        if let Some(index) = self.spaces.iter().position(|space| space.id == id) {
            if self.spaces[index].name.trim().is_empty() {
                self.spaces[index].name = format!("{} {}", t("Espace", "Space"), index + 1);
            }
        } else if let Some(folder) = self.folders.iter_mut().find(|folder| folder.id == id && folder.name.trim().is_empty()) {
            folder.name = if folder.id == OTHERS { String::new() } else { t("Nouveau dossier", "New folder").to_string() };
        }
        self.save();
        if self.bar.is_none() {
            if let Some(id) = self.active {
                self.engine.send(Cmd::Focus { id });
            }
        }
        window.focus(&self.focus);
        cx.notify();
    }

    /// Le sélecteur de l'espace (ou du dossier) choisi : son nom, sa couleur, son icône, son
    /// rang, et de quoi le supprimer.
    pub(super) fn picker_view(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let id = self.picker.clone()?;
        let index = self.spaces.iter().position(|space| space.id == id);
        let (current, chosen) = match index {
            Some(index) => (self.spaces[index].color.clone(), self.space_icon(index).to_string()),
            None => self.folder(&id).map(|folder| (folder.color.clone(), glyph(folder)))?,
        };
        let panel = div()
            .id("space-picker")
            .flex_none()
            .p(px(10.))
            .flex()
            .flex_col()
            .gap(px(10.))
            .rounded(px(14.))
            .border_1()
            .border_color(rgba(th().stroke))
            .map(|panel| super::look::card(panel, th().panel << 8 | 0xff))
            .text_size(px(12.))
            .text_color(rgb(th().text))
            .on_mouse_down_out(cx.listener(|this, _, window, cx| {
                if this.picker.is_some() {
                    this.picker_closed = Some(Instant::now());
                    this.close_picker(window, cx);
                }
            }));
        if let Some(index) = index.filter(|_| self.picker_confirm) {
            return Some(self.delete_question(panel, &id, index, cx).into_any_element());
        }

        // Les couleurs : d'abord « aucune », le fond du thème.
        let mut colors = div().flex().items_center().justify_between();
        let choices = std::iter::once(("", "Sans couleur", "No color", th().hover))
            .chain(SPACE_COLORS.iter().map(|color| (color.id, color.french, color.english, color.rgb << 8 | 0xff)));
        let plain = space_color(&current).is_none();
        for (rank, (color, french, english, fill)) in choices.enumerate() {
            let selected = if color.is_empty() { plain } else { current == color };
            let tip = SharedString::from(t(french, english));
            let id = id.clone();
            colors = colors.child(
                div()
                    .id(("space-color", rank))
                    .size(px(20.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .border_1()
                    .border_color(if selected { rgb(th().text) } else { rgba(0) })
                    .cursor_pointer()
                    .when(!selected, |dot| dot.hover(|style| style.border_color(rgba(th().faint))))
                    .tooltip(move |_window, cx| cx.new(|_| Tip(tip.clone())).into())
                    .on_click(cx.listener(move |this, _, _window, cx| {
                        this.set_space_color(&id, color);
                        cx.notify();
                    }))
                    .child(
                        div()
                            .size(px(14.))
                            .rounded_full()
                            .bg(rgba(fill))
                            .when(color.is_empty(), |dot| dot.border_1().border_color(rgba(th().faint))),
                    ),
            );
        }

        // Un dossier peut garder l'icône d'un dossier.
        let folder = index.is_none().then_some("\u{E8B7}");
        let mut icons = Vec::new();
        for (rank, glyph) in folder.into_iter().chain(SPACE_ICONS.iter().copied()).enumerate() {
            let selected = chosen == glyph;
            let id = id.clone();
            icons.push(
                div()
                    .id(("space-glyph", rank))
                    .size(px(26.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(8.))
                    .cursor_pointer()
                    .font_family(ICONS)
                    .text_size(px(13.))
                    .text_color(if selected { rgb(th().text) } else { rgb(th().dim) })
                    .when(selected, |cell| super::look::chosen(cell, 0xffffff1c))
                    .when(!selected, |cell| cell.hover(|style| style.bg(rgba(th().hover)).text_color(rgb(th().text))))
                    .on_click(cx.listener(move |this, _, _window, cx| {
                        this.set_space_icon(&id, glyph.to_string());
                        cx.notify();
                    }))
                    .child(glyph)
                    .into_any_element(),
            );
        }
        let grid = super::look::group(div().flex().flex_wrap().gap(px(3.)), "space-glyph-glow", false, icons);

        // Seul, un espace ne se range pas et ne se supprime pas.
        let count = self.spaces.len();
        let actions = index.filter(|_| count > 1).map(|index| {
            let back = self.picker_arrow(&id, -1, index > 0, cx);
            let forward = self.picker_arrow(&id, 1, index + 1 < count, cx);
            let id = id.clone();
            div().flex().items_center().gap(px(3.)).child(back).child(forward).child(div().flex_1()).child(
                div()
                    .id("space-delete")
                    .h(px(26.))
                    .px(px(9.))
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(7.))
                    .rounded(px(8.))
                    .cursor_pointer()
                    .text_color(rgb(th().dim))
                    .hover(|style| style.bg(rgba(0xff6b6b22)).text_color(rgb(0xff9a9a)))
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| this.ask_delete_space(&id, window, cx)))
                    .child(div().font_family(ICONS).text_size(px(12.)).child("\u{E74D}"))
                    .child(t("Supprimer", "Delete")),
            )
        });

        Some(
            panel
                .child(self.field("space-name", &self.picker_input, SIDEBAR_WIDTH - 2. * 10. - 2. * 10. - 2., cx))
                .child(colors)
                .child(grid)
                .children(actions)
                .into_any_element(),
        )
    }

    /// Une flèche du sélecteur : avance ou recule l'espace d'un rang.
    fn picker_arrow(&self, id: &str, delta: isize, able: bool, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        let (name, glyph, tip) = if delta < 0 {
            ("space-back", "\u{E76B}", t("Déplacer vers la gauche", "Move left"))
        } else {
            ("space-forward", "\u{E76C}", t("Déplacer vers la droite", "Move right"))
        };
        let id = id.to_string();
        div()
            .id(name)
            .size(px(26.))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(8.))
            .font_family(ICONS)
            .text_size(px(11.))
            .text_color(if able { rgb(th().dim) } else { rgba(0xffffff26) })
            .when(able, |button| {
                button
                    .cursor_pointer()
                    .hover(|style| style.bg(rgba(th().hover)).text_color(rgb(th().text)))
                    .tooltip(move |_window, cx| cx.new(|_| Tip(tip.into())).into())
                    .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                        this.move_space(&id, delta);
                        cx.notify();
                    }))
            })
            .child(glyph)
    }

    /// La question posée avant de supprimer un espace qui a des onglets.
    fn delete_question(
        &self,
        panel: gpui::Stateful<gpui::Div>,
        id: &str,
        index: usize,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let count = members(&self.tabs, id).len();
        let name = &self.spaces[index].name;
        let question = format!("{}{name}{}", t("Supprimer « ", "Delete “"), t(" » ?", "”?"));
        let detail = match count {
            1 => t("Il contient un onglet.", "It has one tab.").to_string(),
            count => format!("{} {count} {}", t("Il contient", "It has"), t("onglets.", "tabs.")),
        };
        let target = neighbour(index, self.spaces.len()).map(|next| self.spaces[next].name.clone()).unwrap_or_default();
        let choice = |name: &'static str, text: String, strong: bool| {
            div()
                .id(name)
                .h(px(30.))
                .px(px(11.))
                .flex()
                .flex_none()
                .items_center()
                .rounded(px(9.))
                .cursor_pointer()
                .map(|choice| match strong {
                    true => super::look::main(choice, 0xffffff1c, 0xffffff2e),
                    false => super::look::soft(choice, 0xffffff0a, 0xffffff2e),
                })
                .child(div().flex_1().min_w_0().overflow_hidden().child(one_line(text)))
        };
        let (keep, all) = (id.to_string(), id.to_string());
        panel
            .child(
                div()
                    .px(px(2.))
                    .flex()
                    .flex_col()
                    .gap(px(3.))
                    .child(div().text_size(px(13.)).font_weight(gpui::FontWeight::SEMIBOLD).child(question))
                    .child(div().text_color(rgb(th().dim)).child(detail)),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(5.))
                    .child(
                        choice("space-delete-keep", format!("{} {target}", t("Garder les onglets dans", "Move tabs to")), true).on_click(
                            cx.listener(move |this, _: &ClickEvent, window, cx| this.delete_space(&keep, Leaving::Keep, window, cx)),
                        ),
                    )
                    .child(
                        choice("space-delete-all", t("Fermer aussi les onglets", "Close the tabs too").to_string(), false).on_click(
                            cx.listener(move |this, _: &ClickEvent, window, cx| this.delete_space(&all, Leaving::Close, window, cx)),
                        ),
                    )
                    .child(choice("space-delete-no", t("Annuler", "Cancel").to_string(), false).on_click(cx.listener(
                        |this, _: &ClickEvent, _window, cx| {
                            this.picker_confirm = false;
                            cx.notify();
                        },
                    ))),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_last_space_stays() {
        assert_eq!(neighbour(0, 1), None);
        assert_eq!(neighbour(0, 0), None);
        assert_eq!(neighbour(5, 3), None);
    }

    #[test]
    fn tabs_go_to_the_space_before_or_to_the_next_one() {
        assert_eq!(neighbour(0, 3), Some(1));
        assert_eq!(neighbour(1, 3), Some(0));
        assert_eq!(neighbour(2, 3), Some(1));
    }
}
