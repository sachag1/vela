//! Remonter le temps, dans la vue d'ensemble : les espaces et leurs onglets
//! tels qu'ils étaient un autre jour, et de quoi en reprendre un, ou tous.
//!
//! Regarder ne change rien. Reprendre ajoute ce qui manque, sans rien fermer
//! ni charger de page : un onglet repris dort jusqu'à ce qu'on l'ouvre.

use gpui::{img, ScrollHandle};

use super::*;
use crate::{
    browser::{
        decode_icon,
        history_panel::{clock_text, day_label, day_number, local_offset_at},
        past, spaces,
    },
    store::{SavedSpace, SavedTab, Session},
};

/// Le jour qu'on regarde.
pub(super) struct Shown {
    at: u64,
    session: Session,
    icons: HashMap<usize, Arc<RenderImage>>,
    /// Des rangs dans `session.tabs`.
    selected: Option<usize>,
    hovered: Option<usize>,
    order: Vec<usize>,
    cards: Vec<Rect>,
    fade: Anim,
    /// Où en était la grille de maintenant, pour la retrouver.
    back: f32,
    /// Vient d'être montré : la grille ira à l'onglet choisi.
    fresh: bool,
    /// La rangée des jours, qui défile quand la fenêtre est étroite.
    strip: ScrollHandle,
}

/// Un onglet de ce jour-là, et celui d'aujourd'hui s'il est encore ouvert.
struct Card {
    index: usize,
    here: Option<TabId>,
}

struct Shelf {
    /// Son rang dans la copie. Aucun : les essentiels.
    space: Option<usize>,
    name: String,
    glyph: String,
    color: Option<u32>,
    cards: Vec<Card>,
}

impl Shelf {
    fn missing(&self) -> Vec<usize> {
        self.cards.iter().filter(|card| card.here.is_none()).map(|card| card.index).collect()
    }
}

fn home(tab: &SavedTab) -> &str {
    if tab.home.is_empty() { &tab.url } else { &tab.home }
}

fn is_mark(tab: &SavedTab) -> bool {
    tab.kind == Kind::Pinned && !tab.folder.is_empty()
}

fn label(tab: &SavedTab) -> &str {
    [tab.name.as_str(), tab.title.as_str()].into_iter().find(|text| !text.is_empty()).unwrap_or(store::display_host(&tab.url))
}

/// Cet onglet d'un autre jour est-il encore là ? Un onglet ordinaire se
/// reconnaît à sa page, les autres à leur page d'accueil.
fn still_here(then: &SavedTab, now: &Tab) -> bool {
    match then.kind {
        Kind::Normal => !now.is_mark() && now.url == then.url,
        _ => now.kind != Kind::Normal && now.is_mark() == is_mark(then) && now.home == home(then),
    }
}

/// L'espace d'aujourd'hui qui répond à celui de la copie : le même, ou un
/// espace du même nom.
fn same_space(spaces: &[SavedSpace], then: &SavedSpace) -> Option<usize> {
    spaces.iter().position(|space| space.id == then.id).or_else(|| spaces.iter().position(|space| space.name == then.name))
}

impl Overview {
    /// Où défiler pour voir cette carte en entier ; rien si on la voit déjà.
    fn past_reveal(&self, at: usize) -> Option<f32> {
        let past = self.past.as_ref()?;
        let (card, last) = (past.cards.get(at)?, past.cards.last()?);
        let visible = last.y + last.h + LABEL + GAP - self.reach;
        let (top, bottom, now) = (card.y - HEAD, card.y + card.h + LABEL + GAP, self.scroll.to);
        let wanted = if top < now { top } else if bottom > now + visible { bottom - visible } else { return None };
        Some(wanted.clamp(0.0, self.reach))
    }
}

impl Browser {
    /// Le bouton est là quand il y a un jour où revenir.
    fn past_ready(&self) -> bool {
        !self.private && self.overview.as_ref().is_some_and(|view| !view.days.is_empty())
    }

    pub(super) fn past_open(&self) -> bool {
        self.overview.as_ref().is_some_and(|view| view.past.is_some())
    }

    fn past_toggle(&mut self, cx: &mut Context<Self>) {
        if self.past_open() {
            self.past_close(cx);
        } else {
            self.past_show(0, cx);
        }
    }

    /// Montre un jour gardé.
    fn past_show(&mut self, day: usize, cx: &mut Context<Self>) {
        if !self.past_ready() {
            return;
        }
        let Some(view) = self.overview.as_mut() else { return };
        let Some(at) = view.days.get(day).copied() else { return };
        if view.past.as_ref().is_some_and(|past| past.at == at) {
            return;
        }
        let Some(session) = past::read(at) else {
            // Illisible : elle quitte la liste, plutôt qu'un bouton sans effet.
            view.days.remove(day);
            self.say(t("La copie de ce jour est abîmée", "That day’s copy is damaged"));
            return cx.notify();
        };
        let files: Vec<(usize, String)> =
            session.tabs.iter().enumerate().filter_map(|(index, tab)| Some((index, tab.icon.clone()?))).collect();
        let back = view.past.as_ref().map_or(view.scroll.to, |past| past.back);
        let strip = view.past.as_ref().map(|past| past.strip.clone()).unwrap_or_default();
        let mut fade = Anim::at(0.0);
        fade.go(1.0, motion::spec(FADE));
        if let Some(old) = view.past.replace(Shown {
            at,
            session,
            icons: HashMap::new(),
            selected: None,
            hovered: None,
            order: Vec::new(),
            cards: Vec::new(),
            fade,
            back,
            fresh: true,
            strip,
        }) {
            self.thumbs.stale.extend(old.icons.into_values());
        }
        view.scroll = Anim::at(0.0);
        view.hovered = None;
        self.past_select_first();
        let work = cx.background_spawn(async move {
            let folder = store::data_dir();
            let read = |(index, file): (usize, String)| Some((index, decode_icon(&std::fs::read(folder.join(file)).ok()?)?));
            files.into_iter().filter_map(read).collect::<Vec<_>>()
        });
        cx.spawn(async move |this, cx| {
            let icons = work.await;
            let _ = this.update(cx, |this, cx| {
                match this.overview.as_mut().and_then(|view| view.past.as_mut()).filter(|past| past.at == at) {
                    Some(past) => past.icons.extend(icons),
                    None => this.thumbs.stale.extend(icons.into_iter().map(|(_, icon)| icon)),
                }
                cx.notify();
            });
        })
        .detach();
        self.past_mark("jour montré");
        cx.notify();
    }

    /// Retour à maintenant, sans quitter la vue.
    pub(super) fn past_close(&mut self, cx: &mut Context<Self>) {
        let Some(view) = self.overview.as_mut() else { return };
        let Some(past) = view.past.take() else { return };
        view.scroll = Anim::at(past.back);
        self.past_drop(past);
        cx.notify();
    }

    /// Les images d'une vue qu'on oublie.
    pub(super) fn past_drop(&mut self, past: Shown) {
        self.thumbs.stale.extend(past.icons.into_values());
    }

    pub(super) fn past_select_first(&mut self) {
        // Le premier qui manque : c'est lui qu'on est venu chercher.
        let shelves = self.past_shelves();
        let cards = || shelves.iter().flat_map(|shelf| &shelf.cards);
        let first = cards().find(|card| card.here.is_none()).or(cards().next()).map(|card| card.index);
        if let Some(past) = self.overview.as_mut().and_then(|view| view.past.as_mut()) {
            past.selected = first;
        }
    }

    /// Les essentiels, puis un rayon par espace ; celui qu'on regardait d'abord.
    fn past_shelves(&self) -> Vec<Shelf> {
        let Some(view) = self.overview.as_ref() else { return Vec::new() };
        let Some(past) = view.past.as_ref() else { return Vec::new() };
        let session = &past.session;
        let shelf = |space: Option<usize>| {
            let kinds: &[Kind] = if space.is_some() { &[Kind::Pinned, Kind::Normal] } else { &[Kind::Essential] };
            let id = space.map(|space| session.spaces[space].id.as_str());
            let mut cards = Vec::new();
            for kind in kinds {
                for (index, tab) in session.tabs.iter().enumerate() {
                    if tab.kind != *kind || id.is_some_and(|id| tab.space != id) || tab.url.is_empty() {
                        continue;
                    }
                    let here = self.tabs.iter().find(|now| still_here(tab, now)).map(|now| now.id);
                    // (un favori toujours là n'apprend rien, et ils sont nombreux)
                    if here.is_some() && is_mark(tab) {
                        continue;
                    }
                    let folder = session.folders.iter().find(|folder| folder.id == tab.folder).map(folders::label).unwrap_or_default();
                    if view.query.trim().is_empty() || matches(&view.query, &[label(tab), &tab.title, store::display_host(&tab.url), &folder]) {
                        cards.push(Card { index, here });
                    }
                }
            }
            match space {
                None => Shelf { space, name: t("Essentiels", "Essentials").into(), glyph: "\u{E734}".into(), color: None, cards },
                Some(rank) => {
                    let known = &session.spaces[rank];
                    let glyph = spaces::space_glyph(known, rank).to_string();
                    Shelf { space, name: known.name.clone(), glyph, color: space_color(&known.color), cards }
                }
            }
        };
        let mut ranks: Vec<usize> = (0..session.spaces.len()).collect();
        ranks.sort_by_key(|rank| session.spaces[*rank].id != view.space);
        std::iter::once(None).chain(ranks.into_iter().map(Some)).map(shelf).filter(|shelf| !shelf.cards.is_empty()).collect()
    }

    // ---------- reprendre ----------

    /// Rouvre ces onglets de la copie, en veille, là où ils étaient.
    fn past_take(&mut self, wanted: &[usize], cx: &mut Context<Self>) {
        let Some(past) = self.overview.as_ref().and_then(|view| view.past.as_ref()) else { return };
        let session = past.session.clone();
        let icons: HashMap<usize, Arc<RenderImage>> = past.icons.clone();
        let mut taken = 0;
        let mut places: Vec<String> = Vec::new();
        for index in wanted {
            let Some(then) = session.tabs.get(*index) else { continue };
            // (deux fois la même page ce jour-là : une seule revient)
            if self.tabs.iter().any(|now| still_here(then, now)) {
                continue;
            }
            let mut tab = then.clone();
            if tab.kind != Kind::Essential {
                tab.space = self.past_space(&session, &then.space);
                if !tab.folder.is_empty() {
                    tab.folder = self.past_folder(&session, &then.folder, &tab.space);
                    if let Some(space) = self.folder(&tab.folder).map(|folder| folder.space.clone()) {
                        tab.space = space;
                    }
                }
                if let Some(space) = self.spaces.iter().find(|space| space.id == tab.space)
                    && !places.contains(&space.name)
                {
                    places.push(space.name.clone());
                }
            }
            tab.id = self.next_id;
            self.next_id += 1;
            // Un nouvel onglet pour le compte : l'ancien y est peut-être effacé.
            tab.uid = String::new();
            let kept = tab.icon.take();
            tab.icon = kept.and_then(|kept| {
                let folder = store::data_dir();
                let file = format!("icons/tab-{}.png", tab.id);
                let _ = std::fs::create_dir_all(folder.join("icons"));
                std::fs::copy(folder.join(kept), folder.join(&file)).ok().map(|_| file)
            });
            let mut tab = Tab::from_saved(tab, false);
            tab.icon = icons.get(index).cloned();
            self.tabs.push(tab);
            taken += 1;
        }
        if taken == 0 {
            return;
        }
        self.save();
        let place = match places.as_slice() {
            [one] => format!("{}{one}", t(" dans ", " in ")),
            _ => String::new(),
        };
        self.say(match taken {
            1 => format!("{}{place}", t("Onglet repris", "Tab brought back")),
            _ => format!("{taken} {}{place}", t("onglets repris", "tabs brought back")),
        });
        self.past_mark(&format!("{taken} repris"));
        cx.notify();
    }

    /// L'espace où rendre un onglet, recréé s'il n'existe plus.
    fn past_space(&mut self, session: &Session, id: &str) -> String {
        let Some(rank) = session.spaces.iter().position(|space| space.id == id) else { return self.space_id() };
        let then = &session.spaces[rank];
        if let Some(index) = same_space(&self.spaces, then) {
            return self.spaces[index].id.clone();
        }
        // Un identifiant neuf : le compte se souvient que l'ancien est supprimé.
        let mut id = format!("space-{:x}", store::now());
        while self.spaces.iter().any(|space| space.id == id) {
            id.push('x');
        }
        let icon = spaces::space_glyph(then, rank).to_string();
        self.spaces.push(SavedSpace { id: id.clone(), icon, folded: false, ..then.clone() });
        id
    }

    fn past_folder(&mut self, session: &Session, id: &str, space: &str) -> String {
        let Some(then) = session.folders.iter().find(|folder| folder.id == id) else { return String::new() };
        let same = self
            .folder(id)
            .or_else(|| self.folders.iter().find(|folder| folder.space == space && folder.kind == then.kind && folder.name == then.name))
            .filter(|folder| folder.kind == then.kind)
            .map(|folder| folder.id.clone());
        same.unwrap_or_else(|| {
            let id = self.create_folder(space.to_string(), then.kind);
            if let Some(folder) = self.folders.iter_mut().find(|folder| folder.id == id) {
                folder.name = then.name.clone();
                folder.color = then.color.clone();
                folder.icon = then.icon.clone();
            }
            id
        })
    }

    /// Une carte choisie : l'onglet encore ouvert, ou celui qu'on reprend.
    fn past_choose(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let here = self.past_shelves().iter().flat_map(|shelf| &shelf.cards).find(|card| card.index == index).and_then(|card| card.here);
        match here {
            Some(id) => self.overview_go(id, window, cx),
            None => self.past_take(&[index], cx),
        }
    }

    // ---------- clavier ----------

    /// Les touches quand on regarde un autre jour. Vrai : elle est prise.
    pub(super) fn past_key(&mut self, key: &str, back: bool, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(view) = self.overview.as_ref() else { return false };
        let Some(past) = view.past.as_ref() else { return false };
        match key {
            "escape" if view.query.is_empty() => self.past_close(cx),
            "enter" => {
                if let Some(index) = past.selected {
                    self.past_choose(index, window, cx);
                }
            }
            "up" | "down" | "left" | "right" => self.past_step(key, cx),
            "tab" => self.past_step(if back { "left" } else { "right" }, cx),
            "delete" => {}
            _ => return false,
        }
        true
    }

    pub(super) fn past_step(&mut self, key: &str, cx: &mut Context<Self>) {
        let Some(view) = self.overview.as_mut() else { return };
        let Some(past) = view.past.as_mut() else { return };
        let from = past.selected.and_then(|index| past.order.iter().position(|other| *other == index));
        let to = from.map_or(0, |from| neighbour(&past.cards, from, key));
        past.selected = past.order.get(to).copied();
        cx.notify();
        if let Some(wanted) = view.past_reveal(to) {
            view.scroll.go(wanted, motion::spec(SCROLL));
        }
    }

    // ---------- dessin ----------

    /// La grille d'un autre jour, à la place de celle de maintenant.
    pub(super) fn past_layer(&mut self, page: Rect, (left, top): (f32, f32), window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let shelves = self.past_shelves();
        let start = if self.fullscreen { 0.0 } else { TOP_HEIGHT } + TOOLS;
        let area = Rect { x: page.x, y: start, w: page.w, h: (page.h - start).max(80.0) };
        let counts: Vec<usize> = shelves.iter().map(|shelf| shelf.cards.len()).collect();
        let layout = arrange(&counts, area.w, area.h - 16.0, card_aspect(page.bounds()));
        // Un onglet encore ouvert garde sa vraie miniature.
        let open: Vec<TabId> = shelves.iter().flat_map(|shelf| &shelf.cards).filter_map(|card| card.here).take(TEXTURES).collect();
        self.overview_textures(&open, cx);
        let view = self.overview.as_mut()?;
        view.frame += 1;
        view.reach = (layout.height + 16.0 - area.h).max(0.0);
        if view.scroll.to > view.reach {
            view.scroll = Anim::at(view.reach);
        }
        let moving = view.moving();
        let past = view.past.as_mut()?;
        past.order = shelves.iter().flat_map(|shelf| &shelf.cards).map(|card| card.index).collect();
        past.cards = layout.cards.clone();
        let first = std::mem::take(&mut past.fresh).then_some(past.selected).flatten();
        let first = first.and_then(|index| past.order.iter().position(|other| *other == index));
        if let Some(wanted) = first.and_then(|at| view.past_reveal(at)) {
            view.scroll = Anim::at(wanted);
        }
        let past = view.past.as_ref()?;
        if !past.fade.done() {
            // Le jour montré, et le précédent à portée (« Maintenant » vient
            // d'abord). Redemandé tant que la vue arrive : la première image
            // ne connaît pas encore la largeur de la rangée.
            let day = view.days.iter().position(|at| *at == past.at).unwrap_or(0);
            past.strip.scroll_to_item((day + 2).min(view.days.len()));
        }
        if !past.fade.done() || moving {
            window.request_animation_frame();
        }
        let (alpha, fade, scroll) = (view.veil.value() * view.amount.value(), past.fade.value(), view.scroll.value().round());

        let view = self.overview.as_ref()?;
        let past = view.past.as_ref()?;
        let live = view.phase == Phase::Open;
        let clip = Rect { x: left, y: area.y - 6.0, w: area.x + area.w - left, h: area.h + 6.0 };
        let seen = Rect { x: 0.0, y: 0.0, w: clip.w, h: clip.h };
        let to = |rect: Rect| rect.shifted(area.x - clip.x, area.y - clip.y - scroll);
        let filtering = !view.query.trim().is_empty();
        let mut grid = div()
            .absolute()
            .left_0()
            .top(px(clip.y - top))
            .w(px(clip.w))
            .h(px(clip.h))
            .overflow_hidden()
            .opacity(fade);
        let mut at = 0;
        for (rank, shelf) in shelves.iter().enumerate() {
            let head = to(layout.groups[rank]);
            if head.meets(seen) {
                grid = grid.child(self.past_head(shelf, rank, head, live && !filtering, cx));
            }
            for card in &shelf.cards {
                let rect = to(layout.cards[at]);
                at += 1;
                if rect.grown(LABEL).meets(seen) {
                    grid = grid.child(self.past_card(card, &past.session.tabs[card.index], rect, live, cx));
                }
            }
        }
        if view.reach > 0.0 {
            let long = (clip.h * clip.h / (clip.h + view.reach)).max(36.0);
            let at = (clip.h - long - 8.0) * (scroll / view.reach);
            grid = grid.child(div().absolute().right(px(5.)).top(px(at + 4.0)).w(px(4.)).h(px(long)).rounded(px(2.)).bg(rgba(0xffffff26)));
        }
        let glass = self.glass.clone();
        let ground = canvas(|_, _, _| {}, move |_, _, window: &mut Window, _: &mut App| glass.borrow_mut().paint_backdrop(None, px(0.), window));
        let layer = div()
            .id("overview")
            .absolute()
            .left(px(left))
            .top(px(top))
            .w(px(clip.w))
            .h(px(page.h - top))
            .overflow_hidden()
            .occlude()
            .opacity(alpha)
            .capture_action(cx.listener(|this, _: &Left, _, cx| {
                cx.stop_propagation();
                this.past_step("left", cx)
            }))
            .capture_action(cx.listener(|this, _: &Right, _, cx| {
                cx.stop_propagation();
                this.past_step("right", cx)
            }))
            .capture_action(cx.listener(|_, _: &Delete, _, cx| cx.stop_propagation()))
            .on_scroll_wheel(cx.listener(|this, event: &ScrollWheelEvent, _, cx| match event.delta {
                ScrollDelta::Lines(lines) => this.overview_scroll(-lines.y * 42.0, true, cx),
                ScrollDelta::Pixels(pixels) => this.overview_scroll(-f32::from(pixels.y), false, cx),
            }))
            // Un clic à côté des cartes : retour à maintenant.
            .child(div().id("past-ground").absolute().size_full().on_click(cx.listener(|this, _, _, cx| {
                if this.overview_open() {
                    this.past_close(cx);
                }
            })))
            .child(ground.absolute().size_full())
            .child(grid)
            .child(self.overview_tools(area, (left, top), 1.0, shelves.is_empty(), cx));
        Some(layer.into_any_element())
    }

    /// Le nom d'un espace, et de quoi reprendre tout ce qui y manque.
    fn past_head(&self, shelf: &Shelf, rank: usize, rect: Rect, offer: bool, cx: &mut Context<Self>) -> AnyElement {
        let missing = shelf.missing();
        let gone = shelf.space.is_some() && missing.len() == shelf.cards.len();
        let text = match missing.len() {
            _ if gone => t("Reprendre l’espace", "Bring the space back").to_string(),
            1 => t("Reprendre 1 onglet", "Bring 1 tab back").to_string(),
            count => format!("{} {count} {}", t("Reprendre", "Bring"), t("onglets", "tabs back")),
        };
        div()
            .absolute()
            .left(px(rect.x + 2.0))
            .top(px(rect.y - 4.0))
            .w(px(rect.w))
            .h(px(HEAD - 6.0))
            .flex()
            .items_center()
            .gap(px(7.))
            .text_size(px(12.))
            .text_color(rgb(th().dim))
            .child(
                div()
                    .flex_none()
                    .font_family(spaces::icon_font(&shelf.glyph))
                    .text_size(px(12.))
                    .text_color(shelf.color.map_or(rgb(th().dim), rgb))
                    .child(shelf.glyph.clone()),
            )
            .child(div().min_w_0().overflow_hidden().child(one_line(shelf.name.clone())))
            .child(div().flex_none().text_size(px(11.)).text_color(rgba(th().note)).child(shelf.cards.len().to_string()))
            .when(offer && !missing.is_empty(), |row| {
                row.child(
                    div()
                        .id(("past-all", rank))
                        .flex_none()
                        .ml(px(5.))
                        .h(px(22.))
                        .px(px(10.))
                        .flex()
                        .items_center()
                        .rounded(px(11.))
                        .bg(rgba(0xffffff14))
                        .hover(|style| style.bg(rgba(0xffffff2b)))
                        .cursor_pointer()
                        .text_size(px(11.5))
                        .text_color(rgb(th().text))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.past_take(&missing, cx)
                        }))
                        .child(text),
                )
            })
            .into_any_element()
    }

    fn past_card(&self, card: &Card, tab: &SavedTab, rect: Rect, live: bool, cx: &mut Context<Self>) -> AnyElement {
        let Some((view, past)) = self.overview.as_ref().and_then(|view| Some((view, view.past.as_ref()?))) else {
            return div().into_any_element();
        };
        let index = card.index;
        let (chosen, over) = (past.selected == Some(index), past.hovered == Some(index));
        let icon = |side: f32| match past.icons.get(&index) {
            Some(icon) => img(icon.clone()).size(px(side)).rounded(px(side / 5.)).into_any_element(),
            None => div()
                .size(px(side))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(side / 3.5))
                .bg(rgba(0xffffff1f))
                .text_size(px(side * 0.55))
                .text_color(rgb(th().text))
                .child(store::display_host(home(tab)).chars().next().unwrap_or('•').to_uppercase().to_string())
                .into_any_element(),
        };
        let picture = card.here.and_then(|id| view.textures.get(&id)).map(|texture| texture.image.clone());
        let bare = picture.is_none();
        let accent = self.spaces.get(self.overview_space_index()).and_then(|space| space_color(&space.color)).unwrap_or(th().text);
        let host = store::display_host(&tab.url).to_string();
        div()
            .id(("past-card", index))
            .absolute()
            .left(px(rect.x))
            .top(px(rect.y))
            .w(px(rect.w))
            .h(px(rect.h + LABEL))
            .when(live, |card| {
                card.cursor_pointer()
                    .on_hover(cx.listener(move |this, inside: &bool, _, cx| {
                        if let Some(past) = this.overview.as_mut().and_then(|view| view.past.as_mut()) {
                            if *inside {
                                past.hovered = Some(index);
                            } else if past.hovered == Some(index) {
                                past.hovered = None;
                            }
                            cx.notify();
                        }
                    }))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.past_choose(index, window, cx)
                    }))
            })
            .when(chosen, |card| {
                card.child(
                    div()
                        .absolute()
                        .left(px(-4.))
                        .top(px(-4.))
                        .w(px(rect.w + 8.0))
                        .h(px(rect.h + 8.0))
                        .rounded(px(RADIUS + 4.0))
                        .border_2()
                        .border_color(Hsla::from(rgb(accent)).opacity(0.9)),
                )
            })
            .child(
                div()
                    .absolute()
                    .left_0()
                    .top_0()
                    .w_full()
                    .h(px(rect.h))
                    .rounded(px(RADIUS))
                    .overflow_hidden()
                    .bg(rgb(th().panel))
                    .when_some(picture, |card, image| card.child(img(image).absolute().size_full().rounded(px(RADIUS)).opacity(0.4)))
                    .when(bare, |inner| {
                        inner.child(
                            div()
                                .absolute()
                                .size_full()
                                .flex()
                                .flex_col()
                                .items_center()
                                .justify_center()
                                .gap(px(9.))
                                .px(px(10.))
                                .when(card.here.is_some(), |inner| inner.opacity(0.4))
                                .child(icon(mark_side(rect.w)))
                                .child(div().max_w_full().overflow_hidden().text_size(px(11.5)).text_color(rgb(th().dim)).child(one_line(host))),
                        )
                    }),
            )
            // Le bord, par-dessus l'image, et ce qu'un clic ferait.
            .child(
                div()
                    .absolute()
                    .left_0()
                    .top_0()
                    .w_full()
                    .h(px(rect.h))
                    .rounded(px(RADIUS))
                    .border_1()
                    .border_color(if over && !chosen { rgba(0xffffff4d) } else { rgba(0xffffff1a) })
                    .when(live && (over || chosen), |edge| {
                        let text = if card.here.is_some() { t("Déjà ouvert", "Already open") } else { t("Reprendre", "Bring back") };
                        edge.child(
                            div()
                                .absolute()
                                .top(px(7.))
                                .right(px(7.))
                                .h(px(24.))
                                .px(px(10.))
                                .flex()
                                .items_center()
                                .rounded_full()
                                .bg(rgba(0x000000a6))
                                .text_size(px(11.5))
                                .text_color(rgb(0xffffff))
                                .child(text),
                        )
                    }),
            )
            .child(
                div()
                    .absolute()
                    .left(px(2.))
                    .right(px(2.))
                    .top(px(rect.h + 7.0))
                    .h(px(20.))
                    .flex()
                    .items_center()
                    .gap(px(7.))
                    .text_size(px(12.))
                    .text_color(if card.here.is_none() || chosen { rgb(th().text) } else { rgb(th().dim) })
                    .child(div().flex_none().when(card.here.is_some(), |small| small.opacity(0.6)).child(icon(14.)))
                    .child(div().flex_1().min_w_0().overflow_hidden().child(one_line(label(tab).to_string()))),
            )
            .into_any_element()
    }

    /// L'horloge, à côté du filtre. Rien tant qu'il n'y a pas de jour gardé.
    pub(super) fn past_button(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.past_ready() {
            return None;
        }
        let open = self.past_open();
        let tip = SharedString::from(if open { t("Revenir à maintenant", "Back to now") } else { t("Remonter le temps", "Go back in time") });
        let button = div()
            .id("past-button")
            .flex_none()
            .size(px(30.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(15.))
            .cursor_pointer()
            .when(open, |button| button.bg(rgba(0xffffff1a)))
            .hover(|style| style.bg(rgba(th().hover)))
            .font_family(ICONS)
            .text_size(px(14.))
            .text_color(rgb(if open { th().text } else { th().dim }))
            .tooltip(move |_, cx| cx.new(|_| Tip(tip.clone())).into())
            .on_click(cx.listener(|this, _, _, cx| {
                cx.stop_propagation();
                this.past_toggle(cx)
            }))
            .child("\u{E81C}");
        Some(button.into_any_element())
    }

    /// Les jours gardés, à la place des espaces.
    pub(super) fn past_days(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let view = self.overview.as_ref()?;
        let shown = view.past.as_ref()?.at;
        let french = t("fr", "en") == "fr";
        let today = day_number(store::now(), &local_offset_at);
        let pill = |name: SharedString, current: bool| {
            div()
                .flex_none()
                .h(px(30.))
                .px(px(12.))
                .flex()
                .items_center()
                .rounded(px(15.))
                .text_size(px(13.))
                .text_color(rgb(if current { th().text } else { th().dim }))
                .when(current, |pill| pill.bg(rgba(0xffffff1a)).font_weight(gpui::FontWeight::MEDIUM))
                .when(!current, |pill| pill.cursor_pointer().hover(|style| style.bg(rgba(th().hover))))
                .child(name)
        };
        let mut row = div().id("past-days").flex().flex_1().min_w_0().overflow_x_scroll().track_scroll(&view.past.as_ref()?.strip).items_center().gap(px(4.)).child(
            pill(t("Maintenant", "Now").into(), false).id("past-now").on_click(cx.listener(|this, _, _, cx| {
                cx.stop_propagation();
                this.past_close(cx)
            })),
        );
        for (index, at) in view.days.iter().copied().enumerate() {
            let tip = SharedString::from(format!(
                "{}, {}",
                day_label(day_number(at, &local_offset_at), today, french),
                clock_text(at, &local_offset_at)
            ));
            row = row.child(
                pill(past::short_label(at, today, french, &local_offset_at).into(), at == shown)
                    .id(("past-day", index))
                    .tooltip(move |_, cx| cx.new(|_| Tip(tip.clone())).into())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.past_show(index, cx)
                    })),
            );
        }
        Some(row.into_any_element())
    }

    // ---------- essais ----------

    fn past_mark(&self, what: &str) {
        let shelves = self.past_shelves();
        let missing: usize = shelves.iter().map(|shelf| shelf.missing().len()).sum();
        let all: usize = shelves.iter().map(|shelf| shelf.cards.len()).sum();
        mark(&format!("remonter le temps : {what} ({} rayons, {} encore là, {missing} manquants)", shelves.len(), all - missing));
    }

    /// `overview-past`, `overview-past-day:N`, `overview-past-take:N` (le N-ième
    /// qui manque), `overview-past-space:N` (tout le N-ième rayon).
    pub(super) fn past_dev(&mut self, name: &str, rank: usize, cx: &mut Context<Self>) {
        match name {
            "overview-past" => self.past_toggle(cx),
            "overview-past-day" => self.past_show(rank, cx),
            "overview-past-take" => {
                let missing: Vec<usize> = self.past_shelves().iter().flat_map(Shelf::missing).collect();
                if let Some(index) = missing.get(rank) {
                    self.past_take(&[*index], cx);
                }
            }
            "overview-past-space" => {
                if let Some(missing) = self.past_shelves().get(rank).map(Shelf::missing) {
                    self.past_take(&missing, cx);
                }
            }
            _ => {}
        }
        self.past_mark(&format!("état après {name}, {} jours", self.overview.as_ref().map_or(0, |view| view.days.len())));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn then(kind: Kind, url: &str, home: &str, folder: &str) -> SavedTab {
        serde_json::from_value(serde_json::json!({
            "id": 1, "space": "a", "kind": kind, "title": "", "url": url, "home": home, "folder": folder,
        }))
        .unwrap()
    }

    #[test]
    fn a_tab_is_known_by_its_page_and_a_pinned_one_by_its_home() {
        let now = |kind, url: &str, home: &str, folder: &str| Tab::from_saved(then(kind, url, home, folder), false);
        let page = then(Kind::Normal, "https://a.fr/x", "https://a.fr", "");
        assert!(still_here(&page, &now(Kind::Normal, "https://a.fr/x", "https://b.fr", "")));
        assert!(!still_here(&page, &now(Kind::Normal, "https://a.fr/y", "https://a.fr", "")));
        // Rangée depuis dans les favoris, elle n'est plus ouverte.
        assert!(!still_here(&page, &now(Kind::Pinned, "https://a.fr/x", "https://a.fr/x", "f")));
        let pinned = then(Kind::Pinned, "https://a.fr/x", "https://a.fr", "");
        assert!(still_here(&pinned, &now(Kind::Pinned, "https://a.fr/ailleurs", "https://a.fr", "")));
        assert!(!still_here(&pinned, &now(Kind::Normal, "https://a.fr", "https://a.fr", "")));
        let mark = then(Kind::Pinned, "https://a.fr", "https://a.fr", "f");
        assert!(still_here(&mark, &now(Kind::Pinned, "https://a.fr", "https://a.fr", "autre")));
        assert!(!still_here(&mark, &now(Kind::Pinned, "https://a.fr", "https://a.fr", "")));
    }

    #[test]
    fn a_space_is_found_again_by_id_then_by_name() {
        let space = |id: &str, name: &str| SavedSpace {
            id: id.into(),
            name: name.into(),
            icon: String::new(),
            color: String::new(),
            folded: false,
        };
        let now = [space("a", "Cours"), space("b", "Travail")];
        assert_eq!(same_space(&now, &space("b", "Cours")), Some(1));
        assert_eq!(same_space(&now, &space("z", "Cours")), Some(0));
        assert_eq!(same_space(&now, &space("z", "Voyage")), None);
    }
}
