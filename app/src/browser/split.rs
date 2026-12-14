//! Deux pages côte à côte.
//!
//! Une paire est faite de deux onglets du même espace. L'un est l'onglet
//! courant, l'autre sa compagne : le moteur les montre ensemble dans le
//! même cadre natif, séparées par un écart où gpui laisse voir le décor et
//! une poignée. La paire est à part : l'ordre des onglets (`Browser::tabs`),
//! partagé entre les ordinateurs du compte, n'est jamais touché.
//!
//! Choisir un troisième onglet quitte l'affichage double sans défaire la
//! paire : revenir sur l'un des deux le rétablit. Seuls « Séparer les
//! pages », la fermeture d'un des deux ou un onglet qui change d'espace la
//! défont.

use gpui::{div, prelude::*, px, rgba, AnyElement, Context, CursorStyle, MouseButton, Window};
use vela_shell::FrameRect;

use super::{Browser, MenuAction, TOP_HEIGHT};
use crate::{dev::t, engine::{Cmd, TabId}, settings::th};

/// L'écart entre les deux pages, en pixels logiques.
pub const GAP: f32 = 8.0;
/// La marge que l'anneau de la page active occupe autour des pages.
pub const RING: f32 = 2.0;
/// En dessous, la page active reste seule.
pub const MIN_PAGE: f32 = 700.0;
pub const MIN_RATIO: f32 = 0.25;
pub const MAX_RATIO: f32 = 0.75;

/// Les deux onglets, de gauche à droite.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pair {
    pub left: TabId,
    pub right: TabId,
}

impl Pair {
    pub fn contains(&self, id: TabId) -> bool {
        self.left == id || self.right == id
    }

    /// L'autre onglet de la paire.
    pub fn other(&self, id: TabId) -> Option<TabId> {
        if self.left == id {
            Some(self.right)
        } else if self.right == id {
            Some(self.left)
        } else {
            None
        }
    }
}

/// Ce que la paire a besoin de savoir d'un onglet : son identité, son espace
/// et s'il est un Essential (visible dans tous les espaces).
pub struct Member<'a> {
    pub id: TabId,
    pub space: &'a str,
    pub essential: bool,
}

/// La paire si elle tient encore : ses deux onglets existent, ils sont
/// différents et partagent un espace. Sinon elle se défait, sans qu'aucun
/// onglet ne soit perdu.
pub fn normalize(pair: Option<Pair>, tabs: &[Member]) -> Option<Pair> {
    let pair = pair?;
    if pair.left == pair.right {
        return None;
    }
    let left = tabs.iter().find(|tab| tab.id == pair.left)?;
    let right = tabs.iter().find(|tab| tab.id == pair.right)?;
    (left.essential || right.essential || left.space == right.space).then_some(pair)
}

/// Un rectangle en pixels logiques, relatif à la zone de la page.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Area {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

/// Où se posent les deux pages et l'écart entre elles.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Layout {
    pub left: Area,
    pub right: Area,
    pub gap: Area,
}

pub fn clamp_ratio(ratio: f32) -> f32 {
    if ratio.is_finite() { ratio.clamp(MIN_RATIO, MAX_RATIO) } else { 0.5 }
}

/// La disposition d'une zone de `width` sur `height`, ou `None` si elle est
/// trop étroite pour deux pages (la page active reste alors seule).
pub fn layout(width: f32, height: f32, ratio: f32) -> Option<Layout> {
    if width < MIN_PAGE || height <= 2.0 * RING {
        return None;
    }
    let free = width - 2.0 * RING - GAP;
    let first = (free * clamp_ratio(ratio)).round();
    let second = free - first;
    let top = RING;
    let tall = height - 2.0 * RING;
    Some(Layout {
        left: Area { x: RING, y: top, w: first, h: tall },
        right: Area { x: RING + first + GAP, y: top, w: second, h: tall },
        gap: Area { x: RING + first, y: 0.0, w: GAP, h: height },
    })
}

/// La proportion que prend la page de gauche quand la poignée est en `x`
/// (relatif à la zone de la page).
pub fn ratio_at(x: f32, width: f32) -> f32 {
    let free = width - 2.0 * RING - GAP;
    if free <= 0.0 {
        return 0.5;
    }
    clamp_ratio((x - RING - GAP / 2.0) / free)
}

fn frame_rect(area: Area, scale: f32) -> FrameRect {
    FrameRect {
        x: (area.x * scale).round() as i32,
        y: (area.y * scale).round() as i32,
        width: (area.w * scale).round() as i32,
        height: (area.h * scale).round() as i32,
    }
}

impl Browser {
    /// La paire, si elle tient encore.
    pub(super) fn split_pair(&self) -> Option<Pair> {
        let members: Vec<Member> = self
            .tabs
            .iter()
            .map(|tab| Member { id: tab.id, space: &tab.space, essential: tab.kind == crate::store::Kind::Essential })
            .collect();
        normalize(self.split, &members)
    }

    /// La compagne de l'onglet courant, si celui-ci est dans la paire (que les
    /// deux soient montrées ensemble ou non : la page ne doit pas s'endormir).
    pub(super) fn split_companion(&self) -> Option<TabId> {
        self.split_pair()?.other(self.active?)
    }

    /// La disposition, si les deux pages sont montrées ensemble dans une zone
    /// de `width` sur `height` : l'onglet courant est dans la paire, rien ne
    /// prend la page en plein écran et la place suffit.
    pub(super) fn split_layout(&self, width: f32, height: f32) -> Option<Layout> {
        if self.page_fullscreen.is_some() || self.split_companion().is_none() {
            return None;
        }
        layout(width, height, self.split_ratio)
    }

    /// Les deux rectangles du moteur (pixels du cadre) : celui de la page
    /// courante, puis celui de sa compagne.
    pub(super) fn split_frames(&self, layout: Layout, scale: f32) -> Option<(TabId, FrameRect, FrameRect)> {
        let pair = self.split_pair()?;
        let active = self.active?;
        let companion = pair.other(active)?;
        let (mine, other) = if pair.left == active { (layout.left, layout.right) } else { (layout.right, layout.left) };
        Some((companion, frame_rect(mine, scale), frame_rect(other, scale)))
    }

    /// La zone de la page, en pixels logiques de la fenêtre : de quoi poser la
    /// barre de recherche sur la page active.
    pub(super) fn split_active_span(&self, page_left: f32, layout: Option<Layout>) -> Option<(f32, f32)> {
        let layout = layout?;
        let pair = self.split_pair()?;
        let area = if pair.left == self.active? { layout.left } else { layout.right };
        Some((page_left + area.x, page_left + area.x + area.w))
    }

    /// Met la paire sur pied : l'onglet courant et `other`. Rend `false` si
    /// ce n'est pas possible.
    pub(super) fn split_with(&mut self, other: TabId, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(active) = self.active else { return false };
        if active == other || self.private_tab_missing(other) {
            return false;
        }
        self.split = Some(Pair { left: active, right: other });
        if self.split_pair().is_none() {
            self.split = None;
            return false;
        }
        self.split_ready(cx);
        self.dirty = true;
        let _ = window;
        cx.notify();
        true
    }

    fn private_tab_missing(&self, id: TabId) -> bool {
        self.tab(id).is_none()
    }

    /// Défait la paire.
    pub(super) fn split_exit(&mut self, cx: &mut Context<Self>) {
        if self.split.take().is_some() {
            self.split_drag = false;
            self.dirty = true;
            cx.notify();
        }
    }

    /// La commande : sépare si l'onglet courant est dans la paire, sinon
    /// l'associe au dernier onglet visité du même espace.
    pub(super) fn split_toggle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.split_companion().is_some() {
            self.split_exit(cx);
            return;
        }
        let Some(active) = self.active else { return };
        let space = self.space_id();
        let candidates = self.visible_tabs();
        let usable = |id: &TabId| *id != active && self.tab(*id).is_some_and(|tab| tab.space == space || tab.kind == crate::store::Kind::Essential);
        let other = self.previous.filter(usable).or_else(|| candidates.iter().copied().find(usable));
        match other {
            Some(other) => {
                self.split_with(other, window, cx);
            }
            None => self.say(t("Aucune autre page à afficher à côté", "No other page to show side by side")),
        }
    }

    /// La compagne doit avoir une page dans le moteur, même si on ne l'a pas
    /// encore regardée (au démarrage, seule la page courante est créée).
    pub(super) fn split_ready(&mut self, _cx: &mut Context<Self>) {
        let Some(id) = self.split_companion() else { return };
        let Some(tab) = self.tab_mut(id) else { return };
        if tab.loaded {
            return;
        }
        tab.loaded = true;
        let url = tab.url.clone();
        self.docs_page_created(id, &url);
        self.engine.send(Cmd::Create { id, url });
    }

    /// Un clic dans la page compagne : elle devient la page active, sans lui
    /// redonner le clavier (c'est déjà elle qui l'a).
    pub(super) fn split_focus(&mut self, id: TabId, window: &mut Window, cx: &mut Context<Self>) {
        if self.page_fullscreen.is_some() || self.active == Some(id) || self.split_companion() != Some(id) {
            return;
        }
        self.close_find(cx);
        self.active = Some(id);
        if let Some(tab) = self.tab(id) {
            let space = tab.space.clone();
            self.last_active.insert(space, id);
        }
        self.shown = self.ready.contains(&id).then_some(id);
        self.engine.send(Cmd::Show { id: Some(id) });
        self.update_title(window);
        self.dirty = true;
        cx.notify();
    }

    /// La poignée est tirée jusqu'à `x` (pixels logiques de la fenêtre).
    pub(super) fn split_drag_to(&mut self, x: f32, cx: &mut Context<Self>) {
        let width = self.split_width;
        if width <= 0.0 {
            return;
        }
        let ratio = ratio_at(x - self.split_left, width);
        if (ratio - self.split_ratio).abs() > f32::EPSILON {
            self.split_ratio = ratio;
            self.dirty = true;
            cx.notify();
        }
    }

    /// La poignée, dans l'écart entre les deux pages, et l'anneau autour de la
    /// page active.
    pub(super) fn split_chrome(
        &self,
        layout: Layout,
        page_left: f32,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let active_left = self.split_pair().is_some_and(|pair| Some(pair.left) == self.active);
        let area = if active_left { layout.left } else { layout.right };
        let ring = div()
            .absolute()
            .left(px(page_left + area.x - RING))
            .top(px(area.y - RING))
            .w(px(area.w + 2.0 * RING))
            .h(px(area.h + 2.0 * RING))
            .rounded(px(3.))
            .border_2()
            .border_color(rgba(th().faint));
        let handle = div()
            .id("split-handle")
            .absolute()
            .left(px(page_left + layout.gap.x))
            .top(px(TOP_HEIGHT))
            .w(px(layout.gap.w))
            .h(px(layout.gap.h - TOP_HEIGHT))
            .cursor(CursorStyle::ResizeLeftRight)
            .flex()
            .items_center()
            .justify_center()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &gpui::MouseDownEvent, _window, cx| {
                    if event.click_count >= 2 {
                        this.split_ratio = 0.5;
                        this.split_drag = false;
                        this.dirty = true;
                    } else {
                        this.split_drag = true;
                    }
                    cx.notify();
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _window, cx| {
                    this.split_drag = false;
                    cx.notify();
                }),
            )
            .child(
                div()
                    .w(px(3.))
                    .h(px(36.))
                    .rounded(px(2.))
                    .bg(rgba(if self.split_drag { th().faint } else { th().stroke })),
            );
        vec![ring.into_any_element(), handle.into_any_element()]
    }

    /// La zone des pages, retenue à chaque image pour traduire la souris.
    pub(super) fn split_measure(&mut self, left: f32, width: f32) {
        self.split_left = left;
        self.split_width = width;
    }

    /// Le menu d'un onglet : les entrées de l'affichage double.
    pub(super) fn split_menu_actions(&self, id: TabId) -> Vec<(&'static str, &'static str, &'static str, MenuAction)> {
        let mut rows = Vec::new();
        let in_pair = self.split_pair().is_some_and(|pair| pair.contains(id));
        if in_pair {
            rows.push(("\u{E8A0}", "Séparer les pages", "Exit side by side", MenuAction::SplitExit));
        } else if self.active.is_some_and(|active| active != id) && self.shown == self.active {
            rows.push(("\u{E8A0}", "Afficher à côté", "Show side by side", MenuAction::SplitSide));
        }
        rows
    }

    /// Les actions des essais (`VELA_DEV_ACTIONS`).
    pub(super) fn split_dev_action(&mut self, name: &str, argument: &str, window: &mut Window, cx: &mut Context<Self>) {
        match name {
            "split" => self.split_toggle(window, cx),
            // `split-with:N` : l'onglet visible n° N à côté de l'onglet courant.
            "split-with" => {
                let id = self.visible_tabs().get(argument.parse().unwrap_or(0)).copied();
                if let Some(id) = id {
                    self.split_with(id, window, cx);
                }
            }
            "split-exit" => self.split_exit(cx),
            // `split-focus` : l'autre page de la paire reçoit le clavier.
            "split-focus" => {
                if let Some(id) = self.split_companion() {
                    self.split_focus(id, window, cx);
                }
            }
            // `split-ratio:0.4` : la poignée tirée à cette proportion.
            "split-ratio" => {
                let ratio: f32 = argument.parse().unwrap_or(0.5);
                let x = self.split_left + RING + GAP / 2.0 + (self.split_width - 2.0 * RING - GAP) * ratio;
                self.split_drag_to(x, cx);
            }
            // `split-reset` : le double-clic sur la poignée.
            "split-reset" => {
                self.split_ratio = 0.5;
                self.dirty = true;
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tab(id: TabId, space: &str, essential: bool) -> Member<'_> {
        Member { id, space, essential }
    }

    #[test]
    fn pair_is_kept_when_both_tabs_share_a_space() {
        let pair = Some(Pair { left: 1, right: 2 });
        let tabs = [tab(1, "a", false), tab(2, "a", false), tab(3, "b", false)];
        assert_eq!(normalize(pair, &tabs), pair);
    }

    #[test]
    fn pair_dissolves_when_a_tab_disappears() {
        // un onglet retiré par la synchronisation
        let pair = Some(Pair { left: 1, right: 2 });
        let tabs = [tab(1, "a", false), tab(3, "a", false)];
        assert_eq!(normalize(pair, &tabs), None);
        assert_eq!(normalize(pair, &[]), None);
    }

    #[test]
    fn pair_dissolves_when_a_tab_changes_space() {
        let pair = Some(Pair { left: 1, right: 2 });
        let tabs = [tab(1, "a", false), tab(2, "b", false)];
        assert_eq!(normalize(pair, &tabs), None);
    }

    #[test]
    fn essential_tab_pairs_with_any_space() {
        let pair = Some(Pair { left: 1, right: 2 });
        let tabs = [tab(1, "a", true), tab(2, "b", false)];
        assert_eq!(normalize(pair, &tabs), pair);
    }

    #[test]
    fn pair_of_one_tab_is_refused() {
        let pair = Some(Pair { left: 1, right: 1 });
        assert_eq!(normalize(pair, &[tab(1, "a", false)]), None);
    }

    #[test]
    fn other_gives_the_companion() {
        let pair = Pair { left: 4, right: 9 };
        assert_eq!(pair.other(4), Some(9));
        assert_eq!(pair.other(9), Some(4));
        assert_eq!(pair.other(5), None);
    }

    #[test]
    fn layout_leaves_the_gap_between_pages() {
        let layout = layout(1000.0, 600.0, 0.5).unwrap();
        assert_eq!(layout.right.x - (layout.left.x + layout.left.w), GAP);
        assert_eq!(layout.left.x + layout.left.w + GAP + layout.right.w + RING, 1000.0);
        assert_eq!(layout.left.w, layout.right.w);
    }

    #[test]
    fn narrow_area_shows_one_page() {
        assert!(layout(699.0, 600.0, 0.5).is_none());
        assert!(layout(700.0, 600.0, 0.5).is_some());
    }

    #[test]
    fn ratio_stays_between_a_quarter_and_three_quarters() {
        assert_eq!(clamp_ratio(0.05), MIN_RATIO);
        assert_eq!(clamp_ratio(0.99), MAX_RATIO);
        assert_eq!(clamp_ratio(f32::NAN), 0.5);
        assert_eq!(ratio_at(0.0, 1000.0), MIN_RATIO);
        assert_eq!(ratio_at(1000.0, 1000.0), MAX_RATIO);
        let middle = ratio_at(500.0, 1000.0);
        assert!((middle - 0.5).abs() < 0.01);
    }

    #[test]
    fn handle_lands_where_it_was_dropped() {
        let layout = layout(1000.0, 600.0, 0.4).unwrap();
        let centre = layout.gap.x + GAP / 2.0;
        assert!((ratio_at(centre, 1000.0) - 0.4).abs() < 0.01);
    }

    #[test]
    fn frames_scale_to_pixels() {
        let rect = frame_rect(Area { x: 2.0, y: 2.0, w: 100.5, h: 50.0 }, 1.5);
        assert_eq!(rect, FrameRect { x: 3, y: 3, width: 151, height: 75 });
    }
}
