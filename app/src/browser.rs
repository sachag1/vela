//! La fenêtre de Vela : la page, qui occupe toute la fenêtre, et ce qui vient
//! par-dessus quand on le demande : la barre latérale (souris au bord gauche),
//! le bandeau des boutons de la fenêtre (souris en haut), la barre de commande.
//!
//! La page est une fenêtre native (WebView2) posée sous l'interface, visible
//! par un trou transparent. Faire glisser la barre latérale ou ouvrir la
//! barre de commande ne redimensionne donc jamais la page : on déplace
//! seulement le bord du trou et la découpe du cadre, ce qui ne coûte rien.

mod account_view;
mod arc_import;
mod rules_view;
mod downloads_view;
mod devices_view;
mod bookmarks_panel;
mod closed_panel;
mod folders;
mod tab_rename;
mod favorites;
mod star;
pub(crate) use favorites::Favorites;
mod find_bar;
mod tweaks_panel;
mod zoom_view;
mod clear_view;
mod permissions_view;
mod page_menu;
mod history_panel;
mod history_view;
mod recall_view;
mod open_view;
mod extensions_view;
mod glance;
mod horizon;
mod look;
mod spaces;
mod split;
mod motion;
mod tidy;
mod settings_view;
mod tour_art;
mod tour_view;
mod whats_new_view;
mod overview;
mod past;
pub(crate) use past::{past_rescue, past_start};
mod thumbs;
mod capture_view;
mod pip_view;

use spaces::{Leaving, SPACE_ICONS};
use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

use futures::{channel::mpsc::UnboundedReceiver, StreamExt};
use gpui::{
    canvas, deferred, div, img, ClickEvent, point, prelude::*, px, rgb, rgba, size, App, Bounds, ClipboardItem,
    Context, Entity, FocusHandle, Focusable, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, Pixels, Point,
    RenderImage, SharedString, Size, Window, WindowControlArea,
};
use image::{Frame, RgbaImage};
use vela_shell::{frame::Cutout, glass, trace::mark, FrameRect, GlassLayer};
use windows::Win32::{
    Foundation::{HWND, LPARAM, POINT, WPARAM},
    Graphics::Gdi::ScreenToClient,
    UI::{
        Input::KeyboardAndMouse::{GetAsyncKeyState, GetFocus, SetFocus, VK_LBUTTON, VK_RBUTTON},
        WindowsAndMessaging::{
            GetAncestor, GetCursorPos, IsChild, IsZoomed, PostMessageW, ShowWindowAsync, WindowFromPoint,
            GA_ROOT, SW_MAXIMIZE, SW_MINIMIZE, SW_RESTORE, WM_CLOSE,
        },
    },
};

use crate::one_line::one_line;
use crate::{
    dev::{self, t},
    blocker,
    command_bar::{self, Action, OpenTab, Row},
    default_browser,
    import::Imported,
    settings::{self, th, Settings},
    engine::{Cmd, Engine, Event, ExtensionState, TabId, WindowId},
    keys::{self, Command},
    safe::{self, Found},
    store::{self, History, Kind, SavedSpace, SavedTab, Session},
    text_input::{InputChanged, TextInput},
    update,
    whats_new::{self, Release},
};

const TOP_HEIGHT: f32 = 36.0;
const SIDEBAR_WIDTH: f32 = 248.0;
const ROW_HEIGHT: f32 = 34.0;
const BAR_WIDTH: f32 = 620.0;
/// En dessous de cette hauteur, la barre latérale défile d'un bloc.
const SHORT_WINDOW: f32 = 600.0;
const BAR_FIELD: f32 = 56.0;
const BAR_ROW: f32 = 42.0;

const ICONS: &str = "Segoe Fluent Icons";

// La barre latérale et le bandeau du haut. Orbit attend 90 ms au bord puis
// glisse en 210 ms ; ici c'est plus vif : on part presque aussitôt, et
// le gros du chemin est fait dans les premières images.
const TICK: Duration = Duration::from_millis(16); // une image à 60 Hz
const NAP: u64 = 4; // les battements passés d'un coup quand rien ne bouge
const NAP_AFTER: Duration = Duration::from_secs(1); // après le dernier dessin
const EDGE_ZONE: f32 = 16.0; // pixels du bord gauche qui font venir la barre
/// L'écart entre deux recherches de mise à jour, tant que Vela reste ouvert.
/// Court : une version qu'on vient de publier doit se voir vite.
const UPDATE_EVERY: Duration = Duration::from_secs(30 * 60);
/// Après ce temps sans être regardé, un onglet est mis en pause.
const SLEEP_AFTER: Duration = Duration::from_secs(10 * 60);
const EDGE_DELAY: Duration = Duration::from_millis(30);
/// La barre de chargement, tout en haut de la page : fine, et elle avance
/// vite puis de plus en plus lentement tant que la page n'a pas fini.
const LOAD_HEIGHT: f32 = 2.0;
const LOAD_RUN: (f32, [f32; 4]) = (14.0, [0.05, 0.75, 0.1, 1.0]);
const LOAD_END: (f32, [f32; 4]) = (0.22, [0.16, 1.0, 0.3, 1.0]);
const LOAD_IN: (f32, [f32; 4]) = (0.10, [0.0, 0.0, 1.0, 1.0]);
const LOAD_OUT: (f32, [f32; 4]) = (0.50, [0.7, 0.0, 0.84, 0.0]);
const AWAY_MARGIN: f32 = 24.0; // au-delà de sa largeur, elle repart
const AWAY_DELAY: Duration = Duration::from_millis(80);
const PEEK_IN: (f32, [f32; 4]) = (0.13, [0.16, 0.9, 0.2, 1.0]);
const PEEK_OUT: (f32, [f32; 4]) = (0.10, [0.4, 0.0, 1.0, 1.0]);
// Le bandeau du haut : il faut toucher le bord, pour ne pas gêner les pages.
const TOP_ZONE: f32 = 4.0;
const TOP_AWAY: f32 = 18.0;

/// Une valeur qui va d'un point à un autre le long d'une courbe de Bézier,
/// comme une transition CSS.
struct Anim {
    from: f32,
    to: f32,
    start: Instant,
    duration: f32,
    curve: [f32; 4],
}

impl Anim {
    fn at(value: f32) -> Self {
        Self {
            from: value,
            to: value,
            start: Instant::now(),
            duration: 0.0,
            curve: [0.0, 0.0, 1.0, 1.0],
        }
    }

    fn progress(&self) -> f32 {
        if self.duration <= 0.0 {
            return 1.0;
        }
        (self.start.elapsed().as_secs_f32() / self.duration).min(1.0)
    }

    fn value(&self) -> f32 {
        self.from + (self.to - self.from) * bezier(self.curve, self.progress())
    }

    fn done(&self) -> bool {
        self.progress() >= 1.0
    }

    /// Repart d'où elle en est : une animation interrompue ne saute pas.
    fn go(&mut self, to: f32, (duration, curve): (f32, [f32; 4])) {
        if self.to == to {
            return;
        }
        *self = Self {
            from: self.value(),
            to,
            start: Instant::now(),
            duration,
            curve,
        };
    }
}

/// `cubic-bezier(x1, y1, x2, y2)` de CSS : l'avancement pour un temps `t`.
fn bezier([x1, y1, x2, y2]: [f32; 4], t: f32) -> f32 {
    let curve = |a: f32, b: f32, s: f32| {
        let inverse = 1.0 - s;
        3.0 * inverse * inverse * s * a + 3.0 * inverse * s * s * b + s * s * s
    };
    // Cherche s tel que x(s) = t, par dichotomie.
    let (mut low, mut high) = (0.0f32, 1.0f32);
    for _ in 0..20 {
        let middle = (low + high) / 2.0;
        if curve(x1, x2, middle) < t {
            low = middle;
        } else {
            high = middle;
        }
    }
    curve(y1, y2, (low + high) / 2.0)
}

#[derive(Clone, Copy)]
enum WindowButton {
    Minimize,
    Maximize,
    Close,
}

pub struct Tab {
    pub id: TabId,
    space: String,
    kind: Kind,
    title: String,
    url: String,
    home: String,
    icon: Option<Arc<RenderImage>>,
    icon_file: Option<String>,
    /// A une page dans le moteur. Les onglets importés ou épinglés n'en ont
    /// pas tant qu'on ne les a pas ouverts.
    loaded: bool,
    loading: bool,
    can_back: bool,
    can_forward: bool,
    /// Son identité d'un ordinateur à l'autre (voir `sync/open.rs`) : vide
    /// tant qu'elle n'a pas été tirée.
    uid: String,
    /// Le nom choisi (vide : le titre de la page).
    name: String,
    /// Le dossier où il est rangé (vide : aucun).
    folder: String,
}

impl Tab {
    fn from_saved(tab: SavedTab, loaded: bool) -> Self {
        Self {
            loaded,
            id: tab.id,
            space: tab.space,
            kind: tab.kind,
            title: tab.title,
            home: if tab.home.is_empty() { tab.url.clone() } else { tab.home },
            url: tab.url,
            icon: None,
            icon_file: tab.icon,
            loading: false,
            can_back: false,
            can_forward: false,
            uid: tab.uid,
            name: tab.name,
            folder: tab.folder,
        }
    }

    fn saved(&self) -> SavedTab {
        SavedTab {
            id: self.id,
            space: self.space.clone(),
            kind: self.kind,
            title: self.title.clone(),
            url: self.url.clone(),
            home: self.home.clone(),
            icon: self.icon_file.clone(),
            uid: self.uid.clone(),
            name: self.name.clone(),
            folder: self.folder.clone(),
        }
    }
}

/// Ce que joue la page source du lecteur de la barre latérale.
struct Media {
    tab: TabId,
    playing: bool,
    title: String,
    artist: String,
    /// La page a un gestionnaire « suivant » (« précédent » marche toujours :
    /// sans gestionnaire, il revient au début du morceau).
    next: bool,
}

/// Le menu clic droit d'un onglet : l'onglet visé, et l'endroit du clic.
struct TabMenu {
    tab: TabId,
    at: Point<Pixels>,
    mode: MenuMode,
}

/// Ce que montre le menu.
#[derive(Clone, PartialEq)]
enum MenuMode {
    Tab,
    /// Le menu « … » de la page.
    Page,
    /// Dans quel dossier ranger la page (l'étoile).
    Star,
    /// Dans quel espace ouvrir toujours ce site.
    Rule,
    /// Le menu d'un dossier.
    Folder(String),
}

/// Ce que fait une entrée du menu d'un onglet.
#[derive(Clone)]
enum MenuAction {
    Rename,
    NewFolder,
    LeaveFolder,
    RenameFolder(String),
    CustomizeFolder(String),
    FolderToSpace(String, String),
    DissolveFolder(String),
    CloseFolder(String),
    Reload,
    Duplicate,
    CopyUrl,
    ToggleMute,
    TogglePin,
    Star,
    StarIn(String),
    StarInNew,
    Unstar,
    ToggleEssential,
    ResetHome,
    MoveToSpace(String),
    Close,
    CloseOthers,
    CloseBelow,
    Find,
    Print,
    Tweaks,
    Capture,
    FloatVideo,
    Reader,
    Translate,
    SplitSide,
    SplitExit,
    RuleMenu,
    RuleTo(String),
    RuleRemove,
    RuleList,
}

/// Une ligne du menu : une entrée (son glyphe, son texte, le même en anglais
/// pour les essais, ce qu'elle fait), un séparateur, ou un petit intitulé.
enum MenuRow {
    Item(String, SharedString, String, MenuAction),
    Separator,
    Heading(SharedString),
    /// La ligne de zoom du menu de la page : « − 100 % + ».
    Zoom,
}

const MENU_WIDTH: f32 = 232.0;
const MENU_ROW: f32 = 30.0;
const MENU_PAD: f32 = 6.0;
const MENU_HEADING: f32 = 24.0;
const MENU_SEPARATOR: f32 = 9.0;

/// Un onglet qu'on fait glisser : de quoi le reconnaître et dessiner son aperçu.
#[derive(Clone)]
struct DraggedTab {
    id: TabId,
    title: SharedString,
    icon: Option<Arc<RenderImage>>,
}

impl Render for DraggedTab {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .w(px(200.))
            .h(px(30.))
            .px(px(10.))
            .flex()
            .items_center()
            .gap(px(8.))
            .rounded(px(15.))
            .bg(rgb(th().panel))
            .border_1()
            .border_color(rgba(th().stroke))
            .opacity(0.9)
            .text_size(px(13.))
            .text_color(rgb(th().text))
            .when_some(self.icon.clone(), |row, icon| row.child(img(icon).size(px(14.)).rounded(px(3.))))
            .child(div().flex_1().min_w_0().overflow_hidden().child(one_line(self.title.clone())))
    }
}

/// Où l'on dépose un onglet glissé.
#[derive(Clone, Copy, Debug, PartialEq)]
enum DropTarget {
    /// Sur un autre onglet : il prend sa place (et son type, épinglé ou non).
    OnTab(TabId),
    /// Sur le nom de l'espace : en haut des épinglés.
    PinnedTop,
    /// Sur « Nouvel onglet » : en haut des onglets ordinaires.
    NormalTop,
    /// Dans le vide sous la liste : tout en bas des onglets ordinaires.
    NormalEnd,
    /// Sur la grille des Essentials (hors d'une tuile) : à la fin de la grille.
    EssentialsEnd,
}

/// Une infobulle : quelques mots dans une petite plaque.
struct Tip(SharedString);

impl Render for Tip {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .px(px(8.))
            .py(px(4.))
            .rounded(px(6.))
            .bg(rgb(th().panel))
            .border_1()
            .border_color(rgba(th().stroke))
            .text_size(px(11.))
            .text_color(rgb(th().text))
            .child(self.0.clone())
    }
}

struct Bar {
    rows: Vec<Row>,
    selected: usize,
    new_tab: bool,
    suggestions: Vec<String>,
    generation: u64,
    typed_length: usize,
    /// Dans une petite fenêtre, les propositions défilent.
    scroll: gpui::ScrollHandle,
}

pub struct Browser {
    engine: Rc<Engine>,
    /// Ce qui a été demandé en dernier au cadre de page, pour ne le redire
    /// que quand ça change.
    framed: Rc<Cell<Option<(FrameRect, i32, i32, Option<Cutout>, bool)>>>,
    hwnd: isize,
    focus: FocusHandle,
    glass: Rc<RefCell<GlassLayer>>,
    settings: Settings,
    history: History,
    /// Fenêtre de navigation privée : rien n'est écrit sur le disque.
    private: bool,
    /// Le disque refusait une écriture au dernier regard.
    write_failed: bool,

    spaces: Vec<SavedSpace>,
    current_space: usize,
    tabs: Vec<Tab>,
    active: Option<TabId>,
    next_id: TabId,
    last_active: HashMap<String, TabId>,
    /// L'affichage double : la paire, la part de la page de gauche, et la
    /// poignée en cours de glissement. Jamais dans l'ordre des onglets.
    split: Option<split::Pair>,
    split_ratio: f32,
    split_drag: bool,
    /// La zone des pages (gauche et largeur, pixels logiques), pour traduire
    /// la souris en proportion.
    split_left: f32,
    split_width: f32,
    /// Ce qui a été demandé en dernier au moteur pour la paire.
    split_framed: Rc<Cell<Option<Option<(TabId, FrameRect, FrameRect)>>>>,
    /// L'onglet regardé avant l'onglet courant.
    previous: Option<TabId>,
    closed: Vec<closed_panel::ClosedTab>,
    /// Les dossiers d'onglets (voir `folders.rs`).
    folders: Vec<store::SavedFolder>,
    favorites: Favorites,
    /// Le dernier dossier où une page a été mise en favori.
    star_folder: String,
    closed_panel: closed_panel::ClosedPanel,
    tab_rename: tab_rename::TabRename,
    /// La ligne d'onglet sous la souris : elle seule fait place à sa croix.
    row_under: Option<TabId>,
    /// Où en sont les réglages (voir `more_below`).
    settings_scroll: gpui::ScrollHandle,
    /// La section qu'ils montraient à la dernière image : une autre repart du haut.
    settings_drawn: Option<settings_view::Section>,
    /// Le fond de la fenêtre sans page.
    horizon: horizon::Horizon,
    /// Les pages déjà montrées une fois dans le cadre.
    ready: HashSet<TabId>,
    /// Dernier onglet ouvert en arrière-plan, avec l'onglet qui l'a demandé.
    last_background: Option<(TabId, TabId)>,
    /// La page réellement visible : le trou ne s'ouvre que sur elle.
    shown: Option<TabId>,

    docked: bool,
    peek: Anim,
    peek_open: bool,
    hold_peek: bool,
    /// Le clavier est-il dans la page ? Sert au retour sur la fenêtre, où
    /// Windows l'a donné entre-temps à la fenêtre elle-même.
    page_has_keyboard: bool,
    edge_since: Option<Instant>,
    away_since: Option<Instant>,
    top: Anim,
    top_open: bool,
    hold_top: bool,
    top_since: Option<Instant>,
    top_away_since: Option<Instant>,

    input: Entity<TextInput>,
    bar: Option<Bar>,
    /// Le sélecteur d'un espace (nom et icône), ouvert dans la barre latérale :
    /// l'identifiant de l'espace, et le champ de son nom.
    picker: Option<String>,
    picker_input: Entity<TextInput>,
    /// Quand un clic à côté l'a refermé : le clic qui suit sur l'icône ne le
    /// rouvre pas aussitôt.
    picker_closed: Option<Instant>,
    /// Le sélecteur demande ce que deviennent les onglets d'un espace supprimé.
    picker_confirm: bool,
    /// Le lecteur : la page qui joue, et les pages dont le son est coupé.
    media: Option<Media>,
    muted: HashSet<TabId>,
    /// Le menu clic droit d'un onglet, s'il est ouvert.
    tab_menu: Option<TabMenu>,
    fullscreen: bool,
    window_fullscreen: bool,
    /// L'onglet dont la page est en plein écran (une vidéo), s'il y en a un.
    /// Il faut l'en sortir quand on le quitte, sinon l'interface reste
    /// cachée sur les autres onglets.
    page_fullscreen: Option<TabId>,
    /// Les extensions chargées dans le moteur, avec leur état.
    extensions: Vec<ExtensionState>,
    /// La section Extensions des réglages.
    extensions_panel: extensions_view::ExtensionsState,
    /// Les règles des liens, et le compte rendu de l'import d'Arc.
    rules: rules_view::RulesState,
    arc_report: Option<(bool, SharedString)>,
    /// La page de réglages, si elle est ouverte, et sa section.
    panel: Option<settings_view::Section>,
    /// La fenêtre des nouveautés, si elle est ouverte : les versions montrées.
    whats_new: Option<Vec<&'static Release>>,
    /// Les nouveautés à montrer dès que l'interface est calme.
    whats_new_pending: Option<Vec<&'static Release>>,
    /// Le tour de bienvenue : voir `tour_view`.
    tour: tour_view::Host,
    /// Un téléchargement ou un import est en cours.
    working: bool,
    /// Une version plus récente publiée, s'il y en a une.
    update: Option<update::Release>,
    updating: bool,
    /// La dernière tentative a échoué : le bouton le dit, le message s'efface trop vite.
    update_failed: bool,
    /// La barre de chargement : son avancement, son opacité, et pour quel
    /// onglet (et quel état) elle a été réglée.
    load: Anim,
    load_alpha: Anim,
    /// Les mouvements de la barre latérale et des panneaux.
    motion: motion::Motion,
    load_tab: Option<TabId>,
    load_on: bool,
    /// Depuis quand chaque onglet chargé n'est plus celui qu'on regarde.
    unseen: HashMap<TabId, Instant>,
    /// Le message du bas, depuis quand, et combien de secondes de plus il reste.
    toast: Option<(SharedString, Instant, f32)>,
    /// L'adresse vient d'être copiée : son bouton montre une coche un instant.
    copied: Option<Instant>,
    /// Le compte Vela et sa synchronisation.
    account: account_view::AccountState,
    /// Les téléchargements et leur panneau.
    downloads: downloads_view::DownloadsState,
    /// La page Historique (Ctrl+H).
    history_panel: history_panel::HistoryPanel,
    /// Le texte des pages lues : son relevé, ses résultats.
    recall: recall_view::RecallUi,
    bookmarks_panel: bookmarks_panel::BookmarksPanel,
    /// La recherche dans la page (Ctrl+F).
    find: find_bar::FindState,
    tweaks: tweaks_panel::TweaksState,
    /// Le zoom de chaque site et de chaque page.
    zoom: crate::zoom::Zoom,
    /// Ce que le réglage « Effacer les données » va effacer.
    clearing: clear_view::Clearing,
    /// Les autorisations de sites lues dans le moteur (`None` : pas encore demandées).
    permissions: Option<Vec<crate::engine::SitePermission>>,
    /// La synchronisation en direct entre les appareils du compte.
    live: devices_view::LiveState,
    /// Ce qui est partagé avec le compte en dehors des espaces : onglets
    /// ouverts, favoris, extensions, historique.
    docs: open_view::DocsState,
    /// Vela est-il le navigateur par défaut de Windows ?
    is_default: bool,
    /// L'aperçu flottant d'une page qu'un lien ouvre « ailleurs ».
    glance: Option<glance::Glance>,
    /// Les fonds flous d'aperçus refermés, à rendre à gpui.
    glance_stale: Vec<Arc<gpui::RenderImage>>,
    /// Les onglets tout juste ouverts derrière, à faire remarquer.
    arrivals: glance::Arrivals,
    thumbs: thumbs::Thumbs,
    overview: Option<overview::Overview>,
    /// La vidéo flottante, et la capture en cours.
    pip: pip_view::PipState,
    capture: capture_view::CaptureState,
    /// La session à la dernière sauvegarde, pour la copie du jour.
    past_last: past::Last,
    dirty: bool,
    ticks: u64,
    /// `ticks` au battement d'avant : quand rien ne bouge, il avance de `NAP`.
    ticks_before: u64,
    /// La souris au battement d'avant, et le dernier dessin de la fenêtre.
    cursor: (i32, i32),
    drawn_at: Instant,
    tidy: tidy::Tidy,
    dev_actions: Vec<String>,
}

/// La nouvelle version est en place, il ne manque que le redémarrage.
fn update_waits_restart() -> &'static str {
    t("Mise à jour installée : fermez puis rouvrez Vela", "Update installed: close Vela, then open it again")
}

fn decode_icon(bytes: &[u8]) -> Option<Arc<RenderImage>> {
    let decoded = image::load_from_memory(bytes).ok()?;
    let decoded = if decoded.width() > 64 || decoded.height() > 64 {
        decoded.resize(64, 64, image::imageops::FilterType::Triangle)
    } else {
        decoded
    };
    let mut pixels = decoded.to_rgba8();
    // gpui attend l'ordre bleu, vert, rouge.
    for pixel in pixels.pixels_mut() {
        pixel.0.swap(0, 2);
    }
    let (width, height) = pixels.dimensions();
    let buffer = RgbaImage::from_raw(width, height, pixels.into_raw())?;
    Some(Arc::new(RenderImage::new(vec![Frame::new(buffer)])))
}

impl Browser {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        engine: Rc<Engine>,
        events: UnboundedReceiver<Event>,
        urls: UnboundedReceiver<String>,
        session: Session,
        favorites: Favorites,
        hwnd: isize,
        private: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let input = cx.new(|cx| TextInput::new(("Rechercher ou saisir une adresse", "Search or enter an address"), cx));
        cx.subscribe_in(&input, window, |this, _, _: &InputChanged, window, cx| {
            this.bar_changed(window, cx);
        })
        .detach();

        let picker_input = cx.new(|cx| TextInput::new(("Nom", "Name"), cx));
        cx.subscribe_in(&picker_input, window, |this, _, _: &InputChanged, _window, cx| {
            // Le nom change à chaque frappe, sans attendre qu'on ferme le sélecteur.
            let name = this.picker_input.read(cx).text().to_string();
            if let Some(space) = this.picker.clone().and_then(|id| this.spaces.iter_mut().find(|space| space.id == id)) {
                space.name = name;
            } else if let Some(folder) = this.picker.clone().and_then(|id| this.folders.iter_mut().find(|folder| folder.id == id)) {
                if folders::label(folder) != name {
                    folder.name = name;
                }
            } else {
                return;
            }
            this.dirty = true;
            cx.notify();
        })
        .detach();

        // Les événements du moteur.
        let mut events = events;
        cx.spawn_in(window, async move |this, cx| {
            while let Some(event) = events.next().await {
                if this
                    .update_in(cx, |this, window, cx| this.on_event(event, window, cx))
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();

        // Un lien ouvert depuis Windows, ou un second lancement de Vela.
        let mut urls = urls;
        cx.spawn_in(window, async move |this, cx| {
            while let Some(url) = urls.next().await {
                let opened = this.update_in(cx, |this, window, cx| {
                    mark(if url.is_empty() { "ouverture demandée : la fenêtre" } else { "ouverture demandée : un lien" });
                    if !url.is_empty() {
                        this.panel = None;
                        this.open_ruled(url, window, cx);
                    }
                    this.come_forward();
                });
                if opened.is_err() {
                    break;
                }
            }
        })
        .detach();

        // Le battement : position de la souris, sauvegardes.
        let executor = cx.background_executor().clone();
        // Le champ qui avait le clavier vient de disparaître (panneau fermé) :
        // sans cela les raccourcis de l'interface partiraient dans le vide.
        cx.on_focus_lost(window, |this, window, _cx| window.focus(&this.focus)).detach();
        // Quand la fenêtre reprend la main (Alt+Tab, retour d'une autre
        // fenêtre), Windows donne le clavier à la fenêtre elle-même, pas à la
        // page : sans ceci, plus aucune touche n'atteindrait le site.
        cx.observe_window_activation(window, |this, window, _cx| {
            if window.is_window_active() {
                this.keyboard_back();
            }
        })
        .detach();

        cx.spawn_in(window, async move |this, cx| {
            let mut beats = 1;
            loop {
                executor.timer(TICK * beats as u32).await;
                let next = this.update_in(cx, |this, window, cx| {
                    this.tick(beats, window, cx);
                    this.beats()
                });
                match next {
                    Ok(next) => beats = next,
                    Err(_) => break,
                }
            }
        })
        .detach();

        // L'historique et les icônes : lus hors du fil de l'interface, la
        // fenêtre n'attend pas après eux.
        // (jamais en navigation privée : ni lu, ni montré, ni écrit)
        let loading = cx.background_spawn(async move { if private { History::waiting() } else { History::load() } });
        cx.spawn(async move |this, cx| {
            let history = loading.await;
            let _ = this.update(cx, |this, cx| {
                let early = std::mem::replace(&mut this.history, history);
                this.history.absorb(early);
                this.favorites_ready(cx);
                // (lu après l'heure de ce message : il est dit maintenant)
                if this.ticks >= 60 && !private {
                    this.say_damage();
                }
                if !private {
                    this.recall_start();
                }
            });
        })
        .detach();
        let files: Vec<(TabId, String)> = session
            .tabs
            .iter()
            .filter_map(|tab| Some((tab.id, tab.icon.clone()?)))
            .collect();
        Self::load_icons(files, cx);

        // Y a-t-il une version plus récente ? Demandé quelques secondes après
        // le démarrage, puis de temps en temps tant que Vela reste ouvert,
        // hors du fil de l'interface.
        let executor = cx.background_executor().clone();
        // (`VELA_UPDATE_EVERY` : l'intervalle en secondes, pour les essais)
        let again = dev::var("VELA_UPDATE_EVERY")
            .and_then(|seconds| seconds.parse().ok())
            .map_or(UPDATE_EVERY, Duration::from_secs);
        cx.spawn(async move |this, cx| {
            // Pas de mise à jour depuis une fenêtre privée.
            if private {
                return;
            }
            let mut wait = Duration::from_secs(4);
            loop {
                executor.timer(wait).await;
                wait = again;
                // (déjà en place : il ne manque que le redémarrage)
                if update::installed() {
                    break;
                }
                let found = cx.background_spawn(async move { update::check() }).await.ok().flatten();
                mark(&format!("mise à jour : {}", found.as_ref().map_or("rien de nouveau", |release| release.version.as_str())));
                // Une recherche qui échoue (pas de réseau) n'efface pas une
                // version déjà trouvée.
                let alive = this.update(cx, |this, cx| {
                    if found.is_some() && !this.updating && !update::installed() {
                        this.update = found;
                        cx.notify();
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();

        let mut settings = Settings::load();
        settings.private = private;
        settings::set_theme(&settings.theme);
        // Les nouveautés : décidées avant que la session ne soit réécrite,
        // c'est elle qui dit si ce profil existait déjà.
        let whats_new_pending = if private {
            None
        } else {
            let existing = store::data_dir().join("session.json").exists() || store::data_dir().join("account.bin").exists();
            let current = update::current();
            match whats_new::decide(settings.last_version.as_deref(), &current, existing) {
                whats_new::Verdict::Show(releases) => Some(releases),
                whats_new::Verdict::Record => {
                    settings.last_version = Some(current);
                    settings.save();
                    None
                }
                whats_new::Verdict::Nothing => None,
            }
        };
        let tour = tour_view::Host::new(private);
        let glass: Rc<RefCell<GlassLayer>> = Rc::default();
        glass.borrow_mut().set_palette(th().top, th().bottom);
        // Le niveau du bloqueur : appliqué dès que l'extension est chargée.
        engine.send(Cmd::ConfigureBlocker {
            level: settings.blocker_level.clamp(2, 3),
            lists: if settings.blocker_level >= 3 {
                blocker::extra_lists(dev::t("fr", "en") == "fr")
            } else {
                Vec::new()
            },
        });

        engine.send(Cmd::SetTwitchAdBlock(settings.block_twitch_ads));

        let active = session.active;
        let tabs = session
            .tabs
            .into_iter()
            // La page de l'onglet actif a été demandée dès le démarrage.
            .map(|tab| { let loaded = Some(tab.id) == active; Tab::from_saved(tab, loaded) })
            .collect();
        let mut tabs: Vec<Tab> = tabs;
        let mut folders = session.folders;
        folders::normalize(&mut tabs, &mut folders);
        // (une fenêtre privée a ses propres actions, sinon elle rejouerait celles de l'autre)
        let dev_actions = dev::var(if private { "VELA_PRIVATE_ACTIONS" } else { "VELA_DEV_ACTIONS" })
            .map(|actions| actions.split(';').map(str::to_string).collect())
            .unwrap_or_default();

        let account = account_view::AccountState::new(private, cx);
        let extensions_panel = extensions_view::ExtensionsState::new(cx);
        let rules = rules_view::RulesState::new(cx);
        let downloads = downloads_view::DownloadsState::new(private, window, cx);
        let history_panel = history_panel::HistoryPanel::new(window, cx);
        let bookmarks_panel = bookmarks_panel::BookmarksPanel::new(window, cx);
        let find = find_bar::FindState::new(window, cx);
        let tweaks = tweaks_panel::TweaksState::new(private, &engine, window, cx);

        Self {
            engine,
            account,
            live: devices_view::LiveState::new(private, cx),
            docs: open_view::DocsState::default(),
            is_default: default_browser::is_default(),
            framed: Rc::default(),
            hwnd,
            focus: cx.focus_handle(),
            glass,
            settings,
            history: History::waiting(),
            recall: recall_view::RecallUi::new(cx),
            private,
            write_failed: false,
            spaces: session.spaces,
            current_space: session.current_space,
            tabs,
            active,
            next_id: session.next_id,
            last_active: HashMap::new(),
            split: if private { None } else { session.split.map(|[left, right]| split::Pair { left, right }) },
            split_ratio: if session.split_ratio > 0.0 { split::clamp_ratio(session.split_ratio) } else { 0.5 },
            split_drag: false,
            split_left: 0.0,
            split_width: 0.0,
            split_framed: Rc::default(),
            previous: None,
            closed: closed_panel::load(private),
            folders,
            favorites,
            closed_panel: closed_panel::ClosedPanel::new(),
            tab_rename: tab_rename::TabRename::new(cx),
            row_under: None,
            settings_scroll: gpui::ScrollHandle::new(),
            settings_drawn: None,
            horizon: horizon::Horizon::new(),
            ready: HashSet::new(),
            last_background: None,
            shown: None,
            docked: session.sidebar_docked,
            peek: Anim::at(0.0),
            peek_open: false,
            hold_peek: false,
            page_has_keyboard: false,
            edge_since: None,
            away_since: None,
            top: Anim::at(0.0),
            top_open: false,
            hold_top: false,
            top_since: None,
            top_away_since: None,
            input,
            bar: None,
            picker: None,
            star_folder: String::new(),
            picker_input,
            picker_closed: None,
            picker_confirm: false,
            media: None,
            muted: HashSet::new(),
            tab_menu: None,
            fullscreen: false,
            window_fullscreen: false,
            page_fullscreen: None,
            extensions: Vec::new(),
            extensions_panel,
            rules,
            arc_report: None,
            downloads,
            history_panel,
            bookmarks_panel,
            find,
            tweaks,
            zoom: crate::zoom::Zoom::load(!private),
            clearing: clear_view::Clearing::default(),
            permissions: None,
            panel: None,
            whats_new: None,
            whats_new_pending,
            tour,
            working: false,
            update: None,
            updating: false,
            update_failed: false,
            load: Anim::at(0.0),
            load_alpha: Anim::at(0.0),
            motion: motion::Motion::new(),
            load_tab: None,
            load_on: false,
            unseen: HashMap::new(),
            toast: None,
            copied: None,
            glance: None,
            glance_stale: Vec::new(),
            arrivals: glance::Arrivals::default(),
            thumbs: Default::default(),
            overview: None,
            pip: Default::default(),
            capture: Default::default(),
            past_last: None,
            dirty: false,
            ticks: 0,
            ticks_before: 0,
            cursor: (0, 0),
            drawn_at: Instant::now(),
            tidy: tidy::Tidy::default(),
            dev_actions,
        }
    }

    /// Décode des icônes gardées sur le disque, hors du fil de l'interface.
    fn load_icons(files: Vec<(TabId, String)>, cx: &mut Context<Self>) {
        let decoding = cx.background_spawn(async move {
            let dir = store::data_dir();
            files
                .into_iter()
                .filter_map(|(id, file)| {
                    let icon = decode_icon(&std::fs::read(dir.join(file)).ok()?)?;
                    Some((id, icon))
                })
                .collect::<Vec<_>>()
        });
        cx.spawn(async move |this, cx| {
            let icons = decoding.await;
            let _ = this.update(cx, |this, cx| {
                for (id, icon) in icons {
                    if let Some(tab) = this.tabs.iter_mut().find(|tab| tab.id == id) {
                        tab.icon.get_or_insert(icon);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Ajoute à la session ce qui vient d'un autre navigateur, sans rien
    /// retirer de ce qui est déjà là.
    fn merge_import(&mut self, imported: Imported, cx: &mut Context<Self>) {
        for space in imported.spaces {
            if !self.spaces.iter().any(|known| known.id == space.id) {
                self.spaces.push(space);
            }
        }
        let mut files = Vec::new();
        let mut added = 0;
        let mut arc = imported.arc.map(|arc| self.merge_arc(arc));
        files.extend(arc.as_mut().map(Self::arc_icons).unwrap_or_default());
        for tab in imported.tabs {
            let known = self
                .tabs
                .iter()
                .any(|other| other.home == tab.home && other.kind == tab.kind && other.space == tab.space);
            if known {
                continue;
            }
            let id = self.next_id;
            self.next_id += 1;
            if let Some(file) = &tab.icon {
                files.push((id, file.clone()));
            }
            let space = if self.spaces.iter().any(|space| space.id == tab.space) {
                tab.space
            } else {
                self.space_id()
            };
            self.tabs.push(Tab {
                id,
                space,
                kind: tab.kind,
                title: tab.title,
                url: tab.url,
                home: tab.home,
                icon: None,
                icon_file: tab.icon,
                loaded: false,
                loading: false,
                can_back: false,
                can_forward: false,
                uid: String::new(),
                name: String::new(),
                folder: String::new(),
            });
            added += 1;
        }
        // L'espace de départ, s'il est resté vide, laisse la place aux vrais.
        if self.spaces.len() > 1 {
            if let Some(index) = self.spaces.iter().position(|space| space.id == "vela") {
                if !self.tabs.iter().any(|tab| tab.space == "vela") && !self.folders.iter().any(|folder| folder.space == "vela") {
                    self.spaces.remove(index);
                    self.current_space = self.current_space.saturating_sub(usize::from(index <= self.current_space));
                }
            }
        }
        self.current_space = self.current_space.min(self.spaces.len() - 1);
        let (visits, marks) = (imported.history.len(), imported.bookmarks.len());
        let before = (self.history.size(), self.tabs.len());
        self.history.import(imported.history, Vec::new());
        let seen = self.history.size() - before.0;
        self.history.import(Vec::new(), imported.bookmarks.iter().map(|mark| (mark.url.clone(), mark.title.clone())).collect());
        files.extend(self.import_marks(imported.bookmarks));
        self.history.save_if_dirty();
        Self::load_icons(files, cx);
        self.save();
        if let Some(arc) = arc {
            return self.tell_arc(&arc, seen, self.tabs.len().saturating_sub(before.1));
        }
        self.say(format!(
            "{added} {} · {marks} {} · {visits} {}",
            t("onglets importés", "tabs imported"),
            t("favoris", "bookmarks"),
            t("adresses d'historique", "history entries"),
        ));
    }

    /// L'interface attend-elle des frappes (barre de commande, réglages,
    /// nom d'un espace) ?
    fn interface_has_keyboard(&self) -> bool {
        self.panel_over_page()
            || self.capture.wants_keyboard()
            || self.renaming()
            || self.find.open
            || self.tweaks.open
            || self.tab_menu.is_some()
            || self.tour_keys()
    }

    /// Un panneau qu'un clic dans la page referme, ou la vue d'ensemble qui la
    /// cache : ouvert, c'est qu'on s'en sert.
    fn panel_over_page(&self) -> bool {
        self.bar.is_some()
            || self.panel.is_some()
            || self.whats_new.is_some()
            || self.downloads.open
            || self.history_panel.open
            || self.bookmarks_panel.open
            || self.closed_panel.open
            || self.picker.is_some()
            || self.overview.is_some()
    }

    /// Rend le clavier à la page s'il est resté sur la fenêtre de Vela alors
    /// que l'interface n'en a pas besoin. Les raccourcis des sites (pause,
    /// plein écran, Échap…) n'arrivent que si la page a le clavier.
    fn keyboard_to_page(&mut self) {
        if !self.interface_has_keyboard() {
            self.rescue_keyboard();
        }
    }

    /// La fenêtre reprend la main : le clavier retourne où il était. Un
    /// panneau peut être resté ouvert (recherche, retouches, menu d'un onglet)
    /// alors qu'un clic avait déjà donné le clavier à la page.
    fn keyboard_back(&mut self) {
        let page_had_it = self.page_has_keyboard && !self.pressing_interface();
        if returns_to_page(page_had_it, self.interface_has_keyboard(), self.panel_over_page()) {
            self.rescue_keyboard();
        }
    }

    /// Un bouton de la souris est enfoncé sur l'interface, pas sur la page :
    /// on revient en cliquant dans un champ, c'est là qu'on va écrire.
    fn pressing_interface(&self) -> bool {
        let mut cursor = Default::default();
        unsafe {
            // (les deux : gauche et droite peuvent être échangées dans Windows)
            [VK_LBUTTON, VK_RBUTTON].iter().any(|button| GetAsyncKeyState(button.0 as i32) as u16 & 0x8000 != 0)
                && GetCursorPos(&mut cursor).is_ok()
                && WindowFromPoint(cursor) == HWND(self.hwnd as *mut _)
        }
    }

    /// Retient où est le clavier tant que la fenêtre a la main. (demandé à
    /// Windows à chaque battement : l'avis du moteur arrive avant que ce soit
    /// vrai, et l'interface reprend le clavier à bien des endroits)
    fn keyboard_watch(&mut self, window: &Window) {
        if !window.is_window_active() {
            return;
        }
        let me = HWND(self.hwnd as *mut _);
        let focus = unsafe { GetFocus() };
        if focus == me {
            self.page_has_keyboard = false;
        } else if !focus.is_invalid() && unsafe { IsChild(me, focus) }.as_bool() {
            self.page_has_keyboard = true;
        }
    }

    fn rescue_keyboard(&mut self) {
        let Some(id) = self.glance_page().or(self.active) else { return };
        let stranded = unsafe { GetFocus() } == HWND(self.hwnd as *mut _);
        if stranded {
            mark("clavier rendu à la page");
            self.engine.send(Cmd::Focus { id });
        }
    }

    fn close_panel(&mut self, cx: &mut Context<Self>) {
        if self.panel.take().is_some() {
            if let Some(id) = self.active {
                self.engine.send(Cmd::Focus { id });
            }
            cx.notify();
        }
    }

    // ---------- état ----------

    fn tab(&self, id: TabId) -> Option<&Tab> {
        self.tabs.iter().find(|tab| tab.id == id)
    }

    fn tab_mut(&mut self, id: TabId) -> Option<&mut Tab> {
        self.tabs.iter_mut().find(|tab| tab.id == id)
    }

    fn active_tab(&self) -> Option<&Tab> {
        self.active.and_then(|id| self.tab(id))
    }

    fn space_id(&self) -> String {
        self.spaces[self.current_space].id.clone()
    }

    /// Les onglets de l'espace courant, dans l'ordre de la barre latérale :
    /// essentiels, épinglés, puis les autres.
    fn visible_tabs(&self) -> Vec<TabId> {
        let space = self.space_id();
        let order = folders::display_order(&self.tabs, &self.folders);
        let of = |kind: Kind| {
            order
                .iter()
                .map(|index| &self.tabs[*index])
                .filter(move |tab| tab.kind == kind)
                .filter(|tab| kind == Kind::Essential || tab.space == space)
                .filter(|tab| !self.hidden_by_folder(tab))
                .map(|tab| tab.id)
                .collect::<Vec<_>>()
        };
        [of(Kind::Essential), of(Kind::Pinned), of(Kind::Normal)].concat()
    }

    fn save(&mut self) {
        self.dirty = false;
        folders::normalize(&mut self.tabs, &mut self.folders);
        // Un onglet mis dans un dossier d'épinglés est un favori, et l'inverse.
        self.favorites_settle();
        folders::normalize(&mut self.tabs, &mut self.folders);
        self.favorites_write();
        // Une paire dont un onglet manque ou a changé d'espace se défait.
        self.split = self.split_pair();
        // Rien n'est gardé : ni session, ni onglets fermés.
        if self.private {
            return;
        }
        let mut session = Session {
            spaces: self.spaces.clone(),
            current_space: self.current_space,
            tabs: self
                .tabs
                .iter()
                .filter(|tab| !tab.is_mark())
                .map(Tab::saved)
                .collect(),
            active: self.active,
            next_id: self.next_id,
            sidebar_docked: self.docked,
            folders: self.folders.iter().filter(|folder| folder.kind != Kind::Pinned).cloned().collect(),
            split: self.split_pair().map(|pair| [pair.left, pair.right]),
            split_ratio: self.split_ratio,
        };
        session.save();
        // (la copie du jour, elle, garde aussi les favoris)
        session.tabs.extend(self.tabs.iter().filter(|tab| tab.is_mark()).map(Tab::saved));
        session.folders.extend(self.folders.iter().filter(|folder| folder.kind == Kind::Pinned).cloned());
        self.past_note(session);
    }

    /// Écrit tout, tout de suite : la session, l'historique et les favoris.
    pub fn save_all(&mut self) {
        self.save();
        if !self.private {
            self.history.save_if_dirty();
            crate::recall::flush();
            past::flush();
        }
        safe::retry();
        safe::flush();
    }

    fn say(&mut self, text: impl Into<SharedString>) {
        self.toast = Some((text.into(), Instant::now(), 0.0));
    }

    /// Dit, une fois par panne, que le disque refuse ce qu'on y écrit.
    fn say_failing(&mut self) {
        let failing = safe::failing();
        if failing && !self.write_failed {
            let text = t(
                "Vela n’arrive plus à enregistrer : le disque est peut-être plein",
                "Vela can no longer save: the disk may be full",
            );
            self.toast = Some((text.into(), Instant::now(), 5.0));
        }
        self.write_failed = failing;
    }

    /// Dit au démarrage ce qui a été trouvé abîmé et repris.
    fn say_damage(&mut self) {
        if self.history.unreadable() {
            let text = t(
                "Historique et favoris illisibles : rien n’y sera enregistré avant de rouvrir Vela",
                "History and bookmarks could not be read: nothing will be saved there until Vela is reopened",
            );
            self.toast = Some((text.into(), Instant::now(), 8.0));
            return;
        }
        let found: Vec<Found> = ["session.json", "settings.json", "favorites.json"].into_iter().filter_map(safe::damage).collect();
        if found.is_empty() {
            if self.history.marks_damaged() {
                let text = t("La liste des favoris était abîmée : elle a été refaite", "The bookmark list was damaged: it has been rebuilt");
                self.toast = Some((text.into(), Instant::now(), 5.0));
            }
            return;
        }
        let text = if past::rescued() {
            t("Session abîmée : les onglets du dernier jour gardé sont repris", "Damaged session: the tabs of the last day kept are back")
        } else if found.contains(&Found::Lost) {
            t("Un fichier de Vela était abîmé : il est gardé à côté", "One of Vela’s files was damaged: it was set aside")
        } else {
            t("Un fichier de Vela était abîmé : sa dernière copie est reprise", "One of Vela’s files was damaged: its last copy is back")
        };
        self.toast = Some((text.into(), Instant::now(), 5.0));
    }

    // ---------- onglets ----------

    fn select(&mut self, id: TabId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tab_mut(id) else { return };
        let (space, kind, url, was_loaded) = (tab.space.clone(), tab.kind, tab.url.clone(), tab.loaded);
        tab.loaded = true;
        if kind != Kind::Essential {
            if let Some(index) = self.spaces.iter().position(|s| s.id == space) {
                self.current_space = index;
            }
        }
        if self.page_fullscreen.is_some_and(|other| other != id) {
            self.leave_page_fullscreen(window);
        }
        if self.active != Some(id) {
            self.close_find(cx);
            self.previous = self.active;
        }
        self.active = Some(id);
        self.last_active.insert(self.space_id(), id);
        if !was_loaded {
            self.docs_page_created(id, &url);
            let url = self.recall_aim(url);
            self.engine.send(Cmd::Create { id, url });
        }
        self.thumb_leaving(id);
        self.engine.send(Cmd::Show { id: Some(id) });
        self.split_ready(cx);
        // Une page déjà montrée revient tout de suite : pas d'image vide.
        self.shown = self.ready.contains(&id).then_some(id);
        if self.bar.is_none() && self.whats_new.is_none() && self.overview.is_none() {
            self.engine.send(Cmd::Focus { id });
        }
        self.update_title(window);
        self.save();
        cx.notify();
    }

    fn open(&mut self, url: String, window: &mut Window, cx: &mut Context<Self>) -> TabId {
        let id = self.next_id;
        self.next_id += 1;
        self.tabs.push(Tab {
            id,
            space: self.space_id(),
            kind: Kind::Normal,
            title: store::display_host(&url).to_string(),
            home: url.clone(),
            url,
            icon: None,
            icon_file: None,
            loaded: false,
            loading: true,
            can_back: false,
            can_forward: false,
            uid: String::new(),
            name: String::new(),
            folder: String::new(),
        });
        self.select(id, window, cx);
        id
    }

    /// Ouvre un onglet en arrière-plan, juste après l'onglet courant (et après
    /// ceux déjà ouverts de cette façon depuis lui), comme Ctrl+clic ailleurs.
    fn open_background(&mut self, url: String, asked: Option<WindowId>, cx: &mut Context<Self>) {
        let id = self.next_id;
        self.next_id += 1;
        let here = self.space_id();
        let ruled = self.ruled_space(&url, &here);
        let space = ruled.clone().unwrap_or(here);
        let position = |tabs: &[Tab], wanted: TabId| tabs.iter().position(|tab| tab.id == wanted);
        let after = match (self.active, self.last_background) {
            (Some(active), Some((parent, last))) if parent == active && position(&self.tabs, last).is_some() => {
                position(&self.tabs, last)
            }
            (Some(active), _) => position(&self.tabs, active),
            _ => None,
        };
        let index = match after {
            _ if ruled.is_some() => self.tabs.len(),
            // Après un onglet normal ; sinon (épinglé, essentiel) en tête des normaux de l'espace.
            Some(i) if self.tabs[i].kind == Kind::Normal => i + 1,
            _ => self
                .tabs
                .iter()
                .position(|tab| tab.kind == Kind::Normal && tab.space == space)
                .unwrap_or(self.tabs.len()),
        };
        self.tabs.insert(
            index,
            Tab {
                id,
                space,
                kind: Kind::Normal,
                title: store::display_host(&url).to_string(),
                home: url.clone(),
                url: url.clone(),
                icon: None,
                icon_file: None,
                loaded: true,
                loading: true,
                can_back: false,
                can_forward: false,
                uid: String::new(),
                name: String::new(),
                folder: String::new(),
            },
        );
        // Page créée cachée : elle charge sans être montrée.
        let url = self.recall_aim(url);
        self.engine.send(match asked {
            Some(window) => Cmd::Adopt { id, url, window },
            None => Cmd::Create { id, url },
        });
        match ruled {
            Some(space) => self.say_ruled(&space),
            None => {
                self.last_background = self.active.map(|active| (active, id));
                self.announce_tab(id);
            }
        }
        self.dirty = true;
        cx.notify();
    }

    fn close(&mut self, id: TabId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(index) = self.tabs.iter().position(|tab| tab.id == id) else {
            return;
        };
        let order = self.visible_tabs();
        if self.page_fullscreen == Some(id) {
            self.leave_page_fullscreen(window);
        }
        // Fermer l'une des deux pages défait la paire : l'autre prend la place.
        let companion = self.split_pair().and_then(|pair| pair.other(id));
        if companion.is_some() {
            self.split = None;
            self.split_drag = false;
        }
        self.engine.send(Cmd::Close { id });
        self.ready.remove(&id);
        // Plus de page, plus de lecteur : le son coupé ne la suit pas non plus
        // (un onglet épinglé qui revient aura une page neuve).
        if self.media.as_ref().is_some_and(|media| media.tab == id) {
            self.media = None;
        }
        self.muted.remove(&id);
        if self.tabs[index].kind == Kind::Normal {
            let tab = self.tabs.remove(index);
            self.motion.remember(tab.id, &tab.title, tab.icon.clone());
            closed_panel::push(&mut self.closed, closed_panel::ClosedTab { url: tab.url, title: if tab.name.is_empty() { tab.title } else { tab.name }, space: tab.space, at: store::now() });
            self.closed_save();
        } else {
            // Un onglet épinglé ne disparaît pas : il s'endort et revient chez lui.
            let tab = &mut self.tabs[index];
            tab.loaded = false;
            tab.loading = false;
            tab.url = tab.home.clone();
        }
        if self.active == Some(id) {
            // Le voisin éveillé le plus proche, sinon rien.
            let position = order.iter().position(|other| *other == id).unwrap_or(0);
            let awake = |candidate: &&TabId| {
                **candidate != id && self.tab(**candidate).is_some_and(|tab| tab.loaded)
            };
            let next = companion
                .filter(|other| awake(&other))
                .or_else(|| order[position..].iter().find(awake).copied())
                .or_else(|| order[..position].iter().rev().find(awake).copied());
            match next {
                Some(next) => self.select(next, window, cx),
                None => self.show_nothing(window),
            }
        }
        self.save();
        cx.notify();
    }

    /// Le moteur est mort et redémarre. La page regardée revient d'elle-même,
    /// là où l'on en était ; les autres reviendront quand on les ouvrira.
    fn engine_lost(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.page_fullscreen.is_some() {
            self.leave_page_fullscreen(window);
        }
        self.glance_drop();
        self.overview_drop();
        self.ready.clear();
        self.tweaks_resend();
        self.shown = None;
        self.media = None;
        self.muted.clear();
        for tab in self.tabs.iter_mut().filter(|tab| tab.loaded) {
            tab.loaded = false;
            tab.loading = false;
            tab.can_back = false;
            tab.can_forward = false;
            self.live.come_back(tab.id, &tab.url);
        }
        if let Some(id) = self.active {
            self.select(id, window, cx);
        }
        cx.notify();
    }

    /// Plus aucune page à l'écran, par exemple dans un espace vide.
    fn show_nothing(&mut self, window: &mut Window) {
        self.active = None;
        self.shown = None;
        self.engine.send(Cmd::Show { id: None });
        self.update_title(window);
    }

    fn reload_tab(&mut self, id: TabId, hard: bool) {
        if self.tab(id).is_some_and(|tab| tab.loaded) {
            self.engine.send(Cmd::Reload { id, hard });
        }
    }

    fn duplicate_tab(&mut self, id: TabId, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(url) = self.tab(id).map(|tab| tab.url.clone()) {
            self.open(url, window, cx);
        }
    }

    fn copy_tab_url(&mut self, id: TabId, cx: &mut Context<Self>) {
        if let Some(url) = self.tab(id).map(|tab| store::without_trackers(&tab.url)) {
            cx.write_to_clipboard(ClipboardItem::new_string(url));
            self.copied = Some(Instant::now());
            self.say(t("Adresse copiée", "URL copied"));
        }
    }

    /// Épingle un onglet ordinaire, ou désépingle un épinglé. L'adresse du
    /// moment devient celle où l'onglet revient quand on le ferme.
    fn toggle_pin_tab(&mut self, id: TabId) {
        let Some(tab) = self.tab_mut(id) else { return };
        tab.kind = match tab.kind {
            Kind::Normal => Kind::Pinned,
            Kind::Pinned => Kind::Normal,
            Kind::Essential => return,
        };
        tab.home = tab.url.clone();
        let pinned = tab.kind == Kind::Pinned;
        self.say(if pinned { t("Onglet épinglé", "Tab pinned") } else { t("Onglet désépinglé", "Tab unpinned") });
        self.save();
    }

    /// Fait d'un onglet une tuile Essentials, ou le remet parmi les onglets
    /// ordinaires de l'espace affiché.
    fn toggle_essential_tab(&mut self, id: TabId) {
        let space = self.space_id();
        let Some(tab) = self.tab_mut(id) else { return };
        if tab.kind == Kind::Essential {
            tab.kind = Kind::Normal;
            tab.space = space;
            tab.home = tab.url.clone();
        } else {
            if tab.kind == Kind::Normal {
                tab.home = tab.url.clone();
            }
            tab.kind = Kind::Essential;
        }
        self.save();
    }

    /// Un onglet épinglé retourne à l'adresse où il a été épinglé.
    fn reset_to_home(&mut self, id: TabId) {
        let Some(tab) = self.tab_mut(id) else { return };
        if tab.loaded {
            let url = tab.home.clone();
            self.docs_steered(id);
            self.engine.send(Cmd::Navigate { id, url });
        }
    }

    /// Envoie un onglet dans un autre espace. S'il est celui qu'on regarde,
    /// on le suit dans son nouvel espace.
    fn move_to_space(&mut self, id: TabId, space: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tab_mut(id) else { return };
        if tab.kind == Kind::Essential || tab.space == space {
            return;
        }
        tab.space = space;
        tab.folder.clear();
        if self.active == Some(id) {
            self.select(id, window, cx);
        }
        self.save();
    }

    /// Ferme les onglets ordinaires de l'espace de `id` que `which` retient
    /// (d'après leur rang dans la liste et celui de `id`), puis garde `id`.
    fn close_normals(
        &mut self,
        id: TabId,
        which: impl Fn(usize, usize) -> bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(space) = self.tab(id).map(|tab| tab.space.clone()) else { return };
        let list: Vec<TabId> = self
            .tabs
            .iter()
            .filter(|tab| tab.kind == Kind::Normal && tab.space == space)
            .map(|tab| tab.id)
            .collect();
        let Some(here) = list.iter().position(|other| *other == id) else { return };
        for (rank, other) in list.into_iter().enumerate() {
            if rank != here && which(rank, here) {
                self.close(other, window, cx);
            }
        }
        if self.active != Some(id) {
            self.select(id, window, cx);
        }
    }

    /// Déplace un onglet glissé : il prend le type (épinglé ou ordinaire) de
    /// l'endroit où on le lâche, et s'y insère. Retourne faux s'il ne bouge pas.
    fn move_tab(&mut self, id: TabId, target: DropTarget) -> bool {
        folders::regroup(&mut self.tabs, &self.folders);
        let space = self.space_id();
        let Some(from) = self.tabs.iter().position(|tab| tab.id == id) else { return false };
        // Le type qu'il prend, et l'onglet devant lequel il s'insère (aucun :
        // tout à la fin).
        let first_of = |kind: Kind| {
            self.tabs
                .iter()
                .find(|tab| tab.id != id && tab.kind == kind && !tab.is_mark() && tab.space == space)
                .map(|tab| tab.id)
        };
        let (kind, before) = match target {
            DropTarget::OnTab(other) => {
                let Some(other) = self.tab(other) else { return false };
                if other.id == id {
                    return false;
                }
                (other.kind, Some(other.id))
            }
            DropTarget::PinnedTop => (Kind::Pinned, first_of(Kind::Pinned)),
            DropTarget::NormalTop => (Kind::Normal, first_of(Kind::Normal)),
            DropTarget::NormalEnd => (Kind::Normal, None),
            DropTarget::EssentialsEnd => (Kind::Essential, None),
        };
        // Vers le bas dans un même groupe, il passe derrière la cible : il
        // prend sa place, comme dans une liste qu'on réordonne.
        let after = before
            .and_then(|other| self.tabs.iter().position(|tab| tab.id == other))
            .is_some_and(|to| to > from && kind == self.tabs[from].kind);
        // Lâché sur un onglet d'un dossier, il y entre ; ailleurs, il en sort.
        let folder = match target {
            DropTarget::OnTab(other) => self.tab(other).map(|other| other.folder.clone()).unwrap_or_default(),
            _ => String::new(),
        };
        let mut tab = self.tabs.remove(from);
        tab.folder = folder;
        if tab.kind != kind {
            // Une adresse d'accueil neuve dès qu'il devient ou cesse d'être
            // ordinaire ; épinglé et essentiel gardent celle qu'ils avaient.
            if tab.kind == Kind::Normal || kind == Kind::Normal {
                tab.home = tab.url.clone();
            }
            // Les Essentials sont de tous les espaces : en sortant, l'onglet
            // arrive dans l'espace affiché.
            if tab.kind == Kind::Essential {
                tab.space = space.clone();
            }
            tab.kind = kind;
        }
        let at = match before.and_then(|other| self.tabs.iter().position(|tab| tab.id == other)) {
            Some(to) => to + usize::from(after),
            None => self.tabs.len(),
        };
        self.tabs.insert(at, tab);
        self.save();
        true
    }

    // ---------- menu d'un onglet ----------

    fn open_tab_menu(&mut self, tab: TabId, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        self.open_menu(tab, at, MenuMode::Tab, window, cx);
    }

    fn open_menu(&mut self, tab: TabId, at: Point<Pixels>, mode: MenuMode, window: &mut Window, cx: &mut Context<Self>) {
        self.bar = None;
        if self.picker.is_some() {
            self.close_picker(window, cx);
        }
        self.tab_menu = Some(TabMenu { tab, at, mode });
        // Le clavier passe de la page à l'interface (pour Échap).
        unsafe {
            let _ = SetFocus(Some(HWND(self.hwnd as *mut _)));
        }
        window.focus(&self.focus);
        cx.notify();
    }

    fn close_tab_menu(&mut self, cx: &mut Context<Self>) {
        if self.tab_menu.take().is_some() {
            if self.bar.is_none() && self.picker.is_none() {
                if let Some(id) = self.active {
                    self.engine.send(Cmd::Focus { id });
                }
            }
            cx.notify();
        }
    }

    /// Les lignes du menu d'un onglet : seulement ce qui a un sens pour lui,
    /// par groupes séparés d'un trait fin.
    fn menu_rows(&self, id: TabId) -> Vec<MenuRow> {
        match self.tab_menu.as_ref().map(|menu| &menu.mode) {
            Some(MenuMode::Page) => return self.page_menu_rows(),
            Some(MenuMode::Star) => return self.star_menu_rows(id),
            Some(MenuMode::Rule) => return self.rule_menu_rows(id),
            Some(MenuMode::Folder(folder)) => return self.folder_menu_rows(folder),
            Some(MenuMode::Tab) | None => {}
        }
        let Some(tab) = self.tab(id) else { return Vec::new() };
        let item = |glyph: &str, fr: &'static str, en: &'static str, action: MenuAction| {
            MenuRow::Item(glyph.to_string(), t(fr, en).into(), en.to_string(), action)
        };
        let mut groups: Vec<Vec<MenuRow>> = Vec::new();

        let mut page = Vec::new();
        page.push(item("\u{E70F}", "Renommer", "Rename", MenuAction::Rename));
        if tab.loaded {
            page.push(item("\u{E72C}", "Recharger", "Reload", MenuAction::Reload));
        }
        page.push(item("\u{E8C8}", "Dupliquer", "Duplicate", MenuAction::Duplicate));
        page.push(item("\u{E71B}", "Copier l'adresse", "Copy address", MenuAction::CopyUrl));
        if tab.loaded {
            if self.muted.contains(&id) {
                page.push(item("\u{E767}", "Réactiver le son", "Unmute", MenuAction::ToggleMute));
            } else {
                page.push(item("\u{E74F}", "Couper le son", "Mute", MenuAction::ToggleMute));
            }
        }
        if tab.is_mark() || store::is_web_address(&tab.url, false) {
            if self.tab_is_bookmark(id) {
                page.push(item("\u{E8F4}", "Changer de dossier", "Change folder", MenuAction::Star));
                page.push(item("\u{E735}", "Retirer des favoris", "Remove from bookmarks", MenuAction::Unstar));
            } else {
                page.push(item("\u{E734}", "Ajouter aux favoris", "Add to bookmarks", MenuAction::Star));
            }
        }
        for (glyph, fr, en, action) in self.split_menu_actions(id) {
            page.push(item(glyph, fr, en, action));
        }
        groups.push(page);

        let mut place = Vec::new();
        match tab.kind {
            Kind::Normal => place.push(item("\u{E718}", "Épingler", "Pin", MenuAction::TogglePin)),
            Kind::Pinned if tab.is_mark() => {}
            Kind::Pinned => place.push(item("\u{E77A}", "Désépingler", "Unpin", MenuAction::TogglePin)),
            Kind::Essential => {}
        }
        if tab.kind == Kind::Essential {
            place.push(item("\u{E735}", "Retirer des Essentiels", "Remove from Essentials", MenuAction::ToggleEssential));
        } else {
            place.push(item("\u{E734}", "Ajouter aux Essentiels", "Add to Essentials", MenuAction::ToggleEssential));
        }
        if tab.kind == Kind::Pinned && tab.loaded {
            place.push(item("\u{E7A7}", "Revenir à l'adresse épinglée", "Back to pinned address", MenuAction::ResetHome));
        }
        groups.push(place);

        let mut folder = Vec::new();
        // (un favori change de dossier ou sort des favoris, plus haut)
        if tab.kind != Kind::Essential && !tab.is_mark() {
            folder.push(item("\u{E8F4}", "Nouveau dossier", "New folder", MenuAction::NewFolder));
        }
        if !tab.folder.is_empty() && !tab.is_mark() {
            folder.push(item("\u{E7A8}", "Sortir du dossier", "Remove from folder", MenuAction::LeaveFolder));
        }
        groups.push(folder);

        if tab.kind != Kind::Essential && !tab.is_mark() && self.spaces.len() > 1 {
            let mut spaces = vec![MenuRow::Heading(t("Déplacer vers", "Move to").into())];
            for (index, space) in self.spaces.iter().enumerate().filter(|(_, space)| space.id != tab.space) {
                spaces.push(MenuRow::Item(
                    self.space_icon(index).to_string(),
                    space.name.clone().into(),
                    format!("Move to {}", space.name),
                    MenuAction::MoveToSpace(space.id.clone()),
                ));
            }
            groups.push(spaces);
        }

        if self.can_rule(id) {
            groups.push(vec![item("\u{E8A7}", "Toujours ouvrir ce site dans…", "Always open this site in…", MenuAction::RuleMenu)]);
        }

        let mut close = Vec::new();
        if tab.loaded || tab.kind == Kind::Normal {
            close.push(item("\u{E711}", "Fermer l'onglet", "Close tab", MenuAction::Close));
        }
        if tab.kind == Kind::Normal {
            let list: Vec<TabId> = self
                .tabs
                .iter()
                .filter(|other| other.kind == Kind::Normal && other.space == tab.space)
                .map(|other| other.id)
                .collect();
            let here = list.iter().position(|other| *other == id).unwrap_or(0);
            if list.len() > 1 {
                close.push(item("\u{E8BB}", "Fermer les autres onglets", "Close other tabs", MenuAction::CloseOthers));
            }
            if here + 1 < list.len() {
                close.push(item("\u{E74B}", "Fermer ceux en dessous", "Close tabs below", MenuAction::CloseBelow));
            }
        }
        groups.push(close);

        let mut rows = Vec::new();
        for group in groups.into_iter().filter(|group| !group.is_empty()) {
            if !rows.is_empty() {
                rows.push(MenuRow::Separator);
            }
            rows.extend(group);
        }
        rows
    }

    fn run_menu_action(&mut self, id: TabId, action: MenuAction, window: &mut Window, cx: &mut Context<Self>) {
        // Le menu se referme avant l'action : elle peut changer d'onglet.
        let at = self.tab_menu.take().map(|menu| menu.at);
        match action {
            MenuAction::Rename => self.start_tab_rename(id, window, cx),
            MenuAction::NewFolder => self.new_folder_with(id, window, cx),
            MenuAction::LeaveFolder => self.leave_folder(id),
            MenuAction::RenameFolder(folder) => self.start_folder_rename(&folder, window, cx),
            MenuAction::CustomizeFolder(folder) => self.open_picker(folder, window, cx),
            MenuAction::FolderToSpace(folder, space) => self.folder_to_space(&folder, &space),
            MenuAction::DissolveFolder(folder) => self.dissolve_folder(&folder),
            MenuAction::CloseFolder(folder) => self.ask_close_folder(&folder, cx),
            MenuAction::Reload => self.reload_tab(id, false),
            MenuAction::Duplicate => self.duplicate_tab(id, window, cx),
            MenuAction::CopyUrl => self.copy_tab_url(id, cx),
            MenuAction::ToggleMute => self.toggle_mute_tab(id),
            MenuAction::TogglePin => self.toggle_pin_tab(id),
            MenuAction::Star => {
                // Le choix du dossier s'ouvre à la place du menu, et garde le clavier.
                return self.open_star_menu(id, at.unwrap_or_default(), window, cx);
            }
            MenuAction::StarIn(folder) => self.star_in(id, &folder, cx),
            MenuAction::StarInNew => self.star_in_new(id, window, cx),
            MenuAction::Unstar => self.unstar(id, cx),
            MenuAction::ToggleEssential => self.toggle_essential_tab(id),
            MenuAction::ResetHome => self.reset_to_home(id),
            MenuAction::MoveToSpace(space) => self.move_to_space(id, space, window, cx),
            MenuAction::Close => self.close(id, window, cx),
            MenuAction::CloseOthers => self.close_normals(id, |_, _| true, window, cx),
            MenuAction::CloseBelow => self.close_normals(id, |rank, here| rank > here, window, cx),
            MenuAction::Find => self.open_find(window, cx),
            MenuAction::Tweaks => self.toggle_tweaks(window, cx),
            MenuAction::Print => self.engine.send(Cmd::Print { id }),
            MenuAction::Capture => self.run(Command::Capture, window, cx),
            MenuAction::FloatVideo => self.run(Command::FloatVideo, window, cx),
            MenuAction::Reader => self.run(Command::Reader, window, cx),
            MenuAction::Translate => self.run(Command::Translate, window, cx),
            MenuAction::SplitSide => {
                self.split_with(id, window, cx);
            }
            MenuAction::SplitExit => self.split_exit(cx),
            MenuAction::RuleMenu => return self.open_rule_menu(id, at.unwrap_or_default(), window, cx),
            MenuAction::RuleTo(space) => self.rule_to(id, &space),
            MenuAction::RuleRemove => self.rule_remove(id),
            MenuAction::RuleList => return self.open_settings_at(settings_view::Section::Links, window, cx),
        }
        if self.bar.is_none() && self.picker.is_none() && !self.find.open {
            if let Some(active) = self.active {
                self.engine.send(Cmd::Focus { id: active });
            }
        }
        cx.notify();
    }

    /// La hauteur du menu, pour le garder dans la fenêtre.
    fn menu_height(rows: &[MenuRow]) -> f32 {
        2. * MENU_PAD
            + rows
                .iter()
                .map(|row| match row {
                    MenuRow::Item(..) | MenuRow::Zoom => MENU_ROW,
                    MenuRow::Heading(_) => MENU_HEADING,
                    MenuRow::Separator => MENU_SEPARATOR,
                })
                .sum::<f32>()
    }

    fn step(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        let order = self.visible_tabs();
        if order.is_empty() {
            return;
        }
        let current = self
            .active
            .and_then(|id| order.iter().position(|other| *other == id))
            .unwrap_or(0) as isize;
        let next = (current + delta).rem_euclid(order.len() as isize) as usize;
        self.select(order[next], window, cx);
    }

    fn switch_space(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if index >= self.spaces.len() || index == self.current_space {
            return;
        }
        self.current_space = index;
        let space = self.space_id();
        match self.landing_tab(&space) {
            Some(id) => self.select(id, window, cx),
            None => {
                self.leave_page_fullscreen(window);
                self.show_nothing(window);
            }
        }
        self.save();
        cx.notify();
    }

    /// L'onglet à montrer en arrivant dans un espace : celui où on en était,
    /// sinon un onglet éveillé, sinon le dernier onglet ordinaire. Un onglet
    /// épinglé sans page attend qu'on l'ouvre.
    fn landing_tab(&self, space: &str) -> Option<TabId> {
        // L'onglet retenu a pu être fermé, ou déplacé dans un autre espace :
        // le choisir ramènerait dans celui-là.
        let remembered = self.last_active.get(space).copied().filter(|id| {
            self.tab(*id).is_some_and(|tab| tab.loaded && (tab.kind == Kind::Essential || tab.space == space))
        });
        let here = || self.tabs.iter().rev().filter(move |tab| tab.kind != Kind::Essential && tab.space == space);
        remembered
            .or_else(|| here().find(|tab| tab.loaded).map(|tab| tab.id))
            .or_else(|| here().find(|tab| tab.kind == Kind::Normal).map(|tab| tab.id))
    }

    // ---------- espaces ----------

    // ---------- lecteur ----------

    fn media_action(&mut self, action: &'static str) {
        let Some(id) = self.media.as_ref().map(|media| media.tab) else { return };
        // La piste demandée ici est un choix d'ici, pas une page qui bouge seule.
        if matches!(action, "next" | "previous") {
            self.docs_steered(id);
        }
        self.engine.send(Cmd::Media { id, action });
    }

    fn toggle_mute(&mut self) {
        let Some(id) = self.media.as_ref().map(|media| media.tab) else { return };
        self.toggle_mute_tab(id);
    }

    /// Coupe le son d'une page, ou le remet.
    fn toggle_mute_tab(&mut self, id: TabId) {
        let on = self.muted.insert(id);
        if !on {
            self.muted.remove(&id);
        }
        mark(&format!("média : son {}", if on { "coupé" } else { "remis" }));
        self.engine.send(Cmd::Mute { id, on });
    }

    fn update_title(&self, window: &mut Window) {
        let title = match self.active_tab() {
            Some(tab) if !tab.title.is_empty() => format!("{} — Vela", tab.title),
            _ => "Vela".to_string(),
        };
        let title = if self.private { format!("{title} · {}", t("Navigation privée", "Private")) } else { title };
        window.set_window_title(&title);
    }

    // ---------- commandes ----------

    pub fn run(&mut self, command: Command, window: &mut Window, cx: &mut Context<Self>) {
        if self.overview_command(command, window, cx) || self.glance_command(command, window, cx) {
            return;
        }
        self.tour_saw(command, cx);
        let active = self.active;
        match command {
            Command::NewTab => self.open_bar(true, window, cx),
            // Ouverte après coup : on ne crée pas une fenêtre pendant la mise à jour de celle-ci.
            Command::PrivateWindow => cx.defer(crate::private::open),
            Command::FocusAddress => self.open_bar(self.active.is_none(), window, cx),
            Command::AskAi => {
                self.open_bar(true, window, cx);
                self.input.update(cx, |input, cx| input.set_text("ai ", false, cx));
            }
            Command::CloseTab => {
                if let Some(id) = active {
                    self.close(id, window, cx);
                }
            }
            Command::ReopenTab => {
                self.reopen_closed(0, window, cx);
            }
            Command::TogglePin => {
                if let Some(id) = active {
                    self.toggle_pin_tab(id);
                }
            }
            Command::DuplicateTab => {
                if let Some(id) = active {
                    self.duplicate_tab(id, window, cx);
                }
            }
            Command::CopyUrl => {
                if let Some(id) = active {
                    self.copy_tab_url(id, cx);
                }
            }
            Command::ToggleSidebar => {
                self.docked = !self.docked;
                self.peek_open = false;
                self.hold_peek = false;
                self.peek = Anim::at(0.0);
                self.save();
            }
            Command::ClearUnpinned => {
                let space = self.space_id();
                let gone: Vec<TabId> = self
                    .tabs
                    .iter()
                    .filter(|tab| tab.kind == Kind::Normal && tab.space == space)
                    .map(|tab| tab.id)
                    .collect();
                for id in gone {
                    self.close(id, window, cx);
                }
            }
            Command::SelectTab(index) => {
                if let Some(id) = self.visible_tabs().get(index).copied() {
                    self.select(id, window, cx);
                }
            }
            Command::LastTab => {
                if let Some(id) = self.visible_tabs().last().copied() {
                    self.select(id, window, cx);
                }
            }
            Command::NextTab => self.step(1, window, cx),
            Command::PreviousTab => self.step(-1, window, cx),
            Command::NextSpace => {
                self.switch_space((self.current_space + 1) % self.spaces.len(), window, cx)
            }
            Command::PreviousSpace => self.switch_space(
                (self.current_space + self.spaces.len() - 1) % self.spaces.len(),
                window,
                cx,
            ),
            Command::SelectSpace(index) => self.switch_space(index, window, cx),
            Command::Back => {
                if let Some(id) = active {
                    self.docs_steered(id);
                    self.engine.send(Cmd::Back { id });
                }
            }
            Command::Forward => {
                if let Some(id) = active {
                    self.docs_steered(id);
                    self.engine.send(Cmd::Forward { id });
                }
            }
            Command::Reload | Command::HardReload => {
                if let Some(id) = active {
                    self.reload_tab(id, command == Command::HardReload);
                }
            }
            Command::Fullscreen => {
                if self.page_fullscreen.is_some() {
                    self.leave_page_fullscreen(window);
                } else {
                    self.set_fullscreen(!self.window_fullscreen, window);
                }
            }
            Command::DevTools => {
                if let Some(id) = active {
                    self.engine.send(Cmd::DevTools { id });
                }
            }
            Command::ImportBrowser => self.open_settings_at(settings_view::Section::Data, window, cx),
            Command::LinkRules => self.open_settings_at(settings_view::Section::Links, window, cx),
            // Les réglages écrivent sur le disque et ouvrent le compte : pas ici.
            Command::Settings if self.private => {
                self.say(t("Réglages indisponibles en navigation privée", "Settings are not available in a private window"));
            }
            Command::Downloads => {
                self.whats_new = None;
                self.history_panel.open = false;
                self.bookmarks_panel.open = false;
                self.closed_panel.open = false;
                self.toggle_downloads(window, cx)
            }
            Command::History => {
                self.whats_new = None;
                self.toggle_history_panel(window, cx)
            }
            Command::SearchPages if self.history_panel.open => {}
            Command::SearchPages => {
                self.whats_new = None;
                self.toggle_history_panel(window, cx)
            }
            Command::Bookmarks => self.toggle_bookmarks_panel(window, cx),
            Command::ClosedTabs => self.toggle_closed_panel(window, cx),
            Command::ToggleBookmark => {
                if let Some(id) = self.active {
                    self.toggle_bookmark_tab(id, cx);
                }
            }
            Command::Find => self.open_find(window, cx),
            Command::Tweaks => self.toggle_tweaks(window, cx),
            Command::FindNext => self.find_step(true, window, cx),
            Command::FindPrevious => self.find_step(false, window, cx),
            Command::ZoomIn => self.zoom_by(Some(true), cx),
            Command::ZoomOut => self.zoom_by(Some(false), cx),
            Command::ZoomReset => self.zoom_by(None, cx),
            Command::Reader => self.toggle_reader(false),
            Command::SplitToggle => self.split_toggle(window, cx),
            // (déjà prise par overview_command)
            Command::Overview => {}
            Command::Capture => self.capture_open(window, cx),
            Command::FloatVideo => self.pip_toggle(cx),
            Command::Tidy => self.tidy_run(cx),
            Command::Translate => self.toggle_translate(),
            Command::Print => {
                if let Some(id) = self.active {
                    self.engine.send(Cmd::Print { id });
                }
            }
            Command::Tour => self.tour_start(None, window, cx),
            Command::Settings => {
                self.capture_yield(cx);
                self.bar = None;
                self.whats_new = None;
                self.downloads.open = false;
                self.history_panel.open = false;
                self.bookmarks_panel.open = false;
                self.closed_panel.open = false;
                if self.panel.is_some() {
                    self.close_panel(cx);
                } else {
                    self.panel = Some(settings_view::Section::Appearance);
                    // Le clavier passe de la page à l'interface.
                    unsafe {
                        let _ = SetFocus(Some(HWND(self.hwnd as *mut _)));
                    }
                    window.focus(&self.focus);
                }
            }
            Command::AdBlocker => match self.ad_blocker() {
                Some(id) => {
                    self.open(format!("chrome-extension://{id}/dashboard.html"), window, cx);
                }
                None => self.say(t("Le bloqueur de publicité n'est pas chargé", "The ad blocker is not loaded")),
            },
        }
        cx.notify();
    }

    fn on_event(&mut self, event: Event, window: &mut Window, cx: &mut Context<Self>) {
        // L'aperçu flottant prend d'abord ce qui le concerne.
        let Some(event) = self.glance_event(event, window, cx) else {
            return cx.notify();
        };
        let Some(event) = self.thumb_event(event, cx) else { return };
        self.live_event(&event);
        match event {
            Event::Visible { id } => {
                self.ready.insert(id);
                if self.active == Some(id) && self.shown != Some(id) {
                    self.shown = Some(id);
                    if self.bar.is_none() && self.whats_new.is_none() && self.overview.is_none() {
                        self.engine.send(Cmd::Focus { id });
                    }
                }
            }
            Event::Described { id, text } => self.tidy_described(id, &text),
            Event::Title { id, title } => {
                self.tidy_noticed(id);
                if let Some(tab) = self.tab_mut(id) {
                    if !title.is_empty() && tab.kind == Kind::Normal {
                        tab.title = title.clone();
                    }
                    let url = tab.url.clone();
                    if !self.private {
                        self.history.record(&url, &title, false);
                    }
                    self.dirty = true;
                }
                if self.active == Some(id) {
                    self.update_title(window);
                }
            }
            Event::PageText { id, json } => self.recall_text(id, &json),
            Event::Url { id, url } => {
                let url = crate::recall::without_passage(&url).to_string();
                if let Some(tab) = self.tab_mut(id) {
                    if tab.url != url {
                        let moved = crate::sync::model::page_key(&tab.url) != crate::sync::model::page_key(&url);
                        let old = std::mem::replace(&mut tab.url, url.clone());
                        if !self.private && self.docs_visit_counts(id, &url) {
                            self.history.record(&url, "", true);
                        }
                        self.docs_url_changed(id, &old);
                        if moved && self.active == Some(id) {
                            self.close_find(cx);
                        }
                        self.dirty = true;
                    }
                }
                // (même une adresse déjà connue : une page qu'on vient d'ouvrir prend le zoom de son site)
                self.zoom_navigated(id, cx);
            }
            Event::Loading { id, loading } => {
                if let Some(tab) = self.tab_mut(id) {
                    tab.loading = loading;
                }
                // La page source part ailleurs : sa musique s'arrête avec elle
                // (si elle rejoue, le script le redira).
                if loading && self.media.as_ref().is_some_and(|media| media.tab == id) {
                    self.media = None;
                }
            }
            Event::Media { id, playing, title, artist, next, previous } => {
                // (ni titre ni artiste dans le journal : ce que la personne
                // écoute ne s'écrit pas sur le disque)
                mark(&format!("média : onglet {id} playing={playing} suivant={next} précédent={previous}"));
                // Le dernier onglet à jouer devient la source ; la pause d'un
                // autre onglet ne lui prend pas la place.
                let takes = playing || self.media.as_ref().is_none_or(|media| media.tab == id);
                if takes && self.tab(id).is_some_and(|tab| tab.loaded) {
                    self.media = Some(Media { tab: id, playing, title, artist, next });
                }
            }
            Event::History { id, back, forward } => {
                if let Some(tab) = self.tab_mut(id) {
                    tab.can_back = back;
                    tab.can_forward = forward;
                }
            }
            Event::Favicon { id, png } => {
                if let Some(icon) = decode_icon(&png) {
                    let file = format!("icons/tab-{id}.png");
                    let path = store::data_dir().join(&file);
                    // (l'icône reste en mémoire en navigation privée)
                    let saved = !self.private && {
                        if let Some(parent) = path.parent() {
                            let _ = std::fs::create_dir_all(parent);
                        }
                        std::fs::write(&path, &png).is_ok()
                    };
                    if self.tabs.iter().any(|tab| tab.id == id && tab.icon.is_none()) {
                        self.motion.icon_arrived(id);
                    }
                    if let Some(tab) = self.tab_mut(id) {
                        tab.icon = Some(icon);
                        if saved {
                            tab.icon_file = Some(file);
                        }
                        self.dirty = true;
                    }
                }
            }
            // Une page demande un onglet (target=_blank, Ctrl+clic…) : il
            // s'ouvre derrière, sans quitter la page ni lui prendre le clavier.
            Event::NewTab { url, window: asked } => self.open_background(url, Some(asked), cx),
            // (pris plus haut par l'aperçu flottant)
            Event::Glance { .. } | Event::Snapshot { .. } | Event::Thumbnail { .. } | Event::Escape { .. } => {}
            Event::Closed { id } => self.close(id, window, cx),
            // (l'aperçu et la page d'à côté se voient déjà)
            Event::Reused { id } => {
                if self.tab(id).is_some() && self.active != Some(id) && self.split_companion() != Some(id) {
                    self.select(id, window, cx);
                }
            }
            Event::Lost => self.engine_lost(window, cx),
            Event::NotStarting => {
                let text = t(
                    "Les pages ne peuvent pas s’ouvrir : réparez ou réinstallez Microsoft Edge WebView2",
                    "Pages cannot open: repair or reinstall Microsoft Edge WebView2",
                );
                self.toast = Some((text.into(), Instant::now(), 12.0));
                cx.notify();
            }
            Event::Tweak { id, payload } => self.tweaks_event(id, &payload, cx),
            // (déjà noté par live_event ; rien à redessiner)
            Event::Position { .. } => return,
            Event::Steered { id } => {
                self.docs_steered(id);
                return;
            }
            Event::Dirty { id } => self.docs_steered(id),
            Event::Command(command) => self.run(command, window, cx),
            Event::Found { id, active, total } => self.find_found(id, active, total, cx),
            Event::Zoom { id, factor } => self.zoom_reported(id, factor, cx),
            Event::Cleared { ok } => self.clear_finished(ok, cx),
            Event::Permissions(list) => {
                self.permissions = Some(list);
                cx.notify();
            }
            Event::PageFocused { id } => {
                // Un clic dans la page compagne la rend active.
                self.split_focus(id, window, cx);
                // Un clic dans la page referme la barre de commande.
                if self.bar.is_some() {
                    self.bar = None;
                }
                self.panel = None;
                self.whats_new = None;
                self.downloads.open = false;
                self.history_panel.open = false;
                self.bookmarks_panel.open = false;
                self.closed_panel.open = false;
                self.close_picker(window, cx);
            }
            // Seule la page affichée peut cacher l'interface ; une page qui
            // sort du plein écran ne le défait que si c'était elle.
            Event::DownloadStarted { id, url, path, total } => self.download_started(id, url, path, total, cx),
            Event::DownloadProgress { id, received, total, phase } => {
                self.download_progress(id, received, total, phase, cx)
            }
            Event::Fullscreen { id, on } => {
                if on && self.split_companion() == Some(id) {
                    self.split_focus(id, window, cx);
                }
                if on && self.active == Some(id) {
                    self.page_fullscreen = Some(id);
                    self.set_fullscreen(true, window);
                } else if !on && self.page_fullscreen == Some(id) {
                    self.page_fullscreen = None;
                    self.set_fullscreen(false, window);
                }
            }
            Event::Extensions(list) => self.extensions = list,
            Event::SignedIn { id, url } => self.finish_oauth(id, url, window, cx),
        }
        cx.notify();
    }

    // ---------- barre latérale ----------

    /// Où est la souris dans la fenêtre (pixels de la page), ou `None` si
    /// elle est sur une autre fenêtre. Demandé à Windows et non à gpui : au-
    /// dessus de la page, c'est la page qui reçoit la souris, pas l'interface.
    fn pointer(&self, scale: f32) -> Option<(f32, f32)> {
        let hwnd = HWND(self.hwnd as *mut _);
        let mut cursor = POINT::default();
        unsafe {
            GetCursorPos(&mut cursor).ok()?;
            if GetAncestor(WindowFromPoint(cursor), GA_ROOT) != hwnd {
                return None;
            }
            // En coordonnées de la zone cliente : le bord visible de la
            // fenêtre, sans ses bordures invisibles de redimensionnement.
            if !ScreenToClient(hwnd, &mut cursor).as_bool() {
                return None;
            }
        }
        Some((cursor.x as f32 / scale, cursor.y as f32 / scale))
    }

    /// Dans combien de battements regarder de nouveau. Un seul dès que
    /// quelque chose bouge ; `NAP` quand la souris est immobile et que rien ne
    /// s'est dessiné depuis une seconde (au plus 64 ms avant de s'en rendre
    /// compte : moins qu'il n'en faut à la souris pour gagner un bord).
    fn beats(&mut self) -> u64 {
        let mut cursor = POINT::default();
        let _ = unsafe { GetCursorPos(&mut cursor) };
        let still = std::mem::replace(&mut self.cursor, (cursor.x, cursor.y)) == (cursor.x, cursor.y);
        let gesture = self.split_drag
            || self.edge_since.is_some()
            || self.away_since.is_some()
            || self.top_since.is_some()
            || self.top_away_since.is_some();
        let quiet = still && !gesture && self.dev_actions.is_empty() && self.drawn_at.elapsed() > NAP_AFTER;
        // (les premières secondes : le démarrage compte ses battements un à un)
        if quiet && self.ticks > 400 { NAP } else { 1 }
    }

    /// Vrai une fois tous les `period` battements, même quand `ticks` en saute.
    fn every(&self, period: u64) -> bool {
        self.ticks / period != self.ticks_before / period
    }

    fn tick(&mut self, beats: u64, window: &mut Window, cx: &mut Context<Self>) {
        self.ticks_before = self.ticks;
        self.ticks += beats;
        self.keyboard_watch(window);
        self.glance_tick(window, cx);
        self.thumbs_tick(window, cx);
        self.overview_tick(window, cx);
        self.arrivals_tick(cx);
        self.split_ready(cx);
        self.pip_tick(window, cx);
        self.capture_tick(window, cx);
        self.tidy_tick(cx);
        // Le bouton lâché hors de la fenêtre : la poignée est lâchée aussi.
        if self.split_drag {
            if unsafe { GetAsyncKeyState(VK_LBUTTON.0 as i32) } as u16 & 0x8000 == 0 {
                self.split_drag = false;
                self.dirty = true;
            } else if let Some((x, _)) = self.pointer(window.scale_factor()) {
                self.split_drag_to(x, cx);
            }
        }

        let pointer = if self.fullscreen { None } else { self.pointer(window.scale_factor()) };

        // La barre latérale : elle vient quand la souris reste au bord gauche,
        // repart quand elle s'en éloigne.
        // (tenue ouverte tant que le sélecteur d'espace ou le menu d'un onglet
        // l'est, et pendant qu'on y fait glisser un onglet : sortir un instant
        // de la barre ne doit pas la refermer sous le glisser)
        if !self.docked
            && !self.fullscreen
            && !self.hold_peek
            && self.picker.is_none()
            && self.tab_menu.is_none()
            && !cx.has_active_drag()
        {
            let at_edge = pointer.is_some_and(|(x, _)| x <= EDGE_ZONE);
            let near = pointer.is_some_and(|(x, _)| x <= SIDEBAR_WIDTH + AWAY_MARGIN);
            if !self.peek_open {
                self.away_since = None;
                if at_edge {
                    let since = *self.edge_since.get_or_insert_with(Instant::now);
                    if since.elapsed() >= EDGE_DELAY {
                        self.peek_open = true;
                        self.peek.go(1.0, motion::spec(PEEK_IN));
                        cx.notify();
                    }
                } else {
                    self.edge_since = None;
                }
            } else {
                self.edge_since = None;
                if near {
                    self.away_since = None;
                } else {
                    let since = *self.away_since.get_or_insert_with(Instant::now);
                    if since.elapsed() >= AWAY_DELAY {
                        self.peek_open = false;
                        self.peek.go(0.0, motion::spec(PEEK_OUT));
                        cx.notify();
                    }
                }
            }
        }

        // Le bandeau du haut : pareil, avec le bord du haut (à droite de la
        // barre latérale, qui monte jusqu'en haut).
        if !self.fullscreen && !self.hold_top {
            let sidebar = if self.docked { SIDEBAR_WIDTH } else { self.peek.value() * SIDEBAR_WIDTH };
            let at_top = pointer.is_some_and(|(x, y)| y <= TOP_ZONE && x >= sidebar);
            let near = pointer.is_some_and(|(_, y)| y <= TOP_HEIGHT + TOP_AWAY);
            if !self.top_open {
                self.top_away_since = None;
                if at_top {
                    let since = *self.top_since.get_or_insert_with(Instant::now);
                    if since.elapsed() >= EDGE_DELAY {
                        self.top_open = true;
                        self.top.go(1.0, motion::spec(PEEK_IN));
                        cx.notify();
                    }
                } else {
                    self.top_since = None;
                }
            } else {
                self.top_since = None;
                if near {
                    self.top_away_since = None;
                } else {
                    let since = *self.top_away_since.get_or_insert_with(Instant::now);
                    if since.elapsed() >= AWAY_DELAY {
                        self.top_open = false;
                        self.top.go(0.0, motion::spec(PEEK_OUT));
                        cx.notify();
                    }
                }
            }
        }

        // La barre de chargement suit l'onglet affiché.
        let loading = self.active_tab().is_some_and(|tab| tab.loading);
        if self.active != self.load_tab {
            // Un autre onglet : sa barre apparaît déjà en route, ou pas du tout.
            self.load_tab = self.active;
            self.load_on = loading;
            self.load = Anim::at(if loading { 0.3 } else { 0.0 });
            self.load_alpha = Anim::at(if loading { 1.0 } else { 0.0 });
            if loading {
                self.load.go(0.9, LOAD_RUN);
            }
            cx.notify();
        } else if loading != self.load_on {
            self.load_on = loading;
            if loading {
                self.load = Anim::at(0.0);
                self.load.go(0.9, LOAD_RUN);
                self.load_alpha.go(1.0, LOAD_IN);
            } else {
                self.load.go(1.0, LOAD_END);
                self.load_alpha.go(0.0, LOAD_OUT);
            }
            cx.notify();
        }

        if self.copied.is_some_and(|since| since.elapsed() > Duration::from_millis(1400)) {
            self.copied = None;
            cx.notify();
        }
        // (le message s'efface sur ses derniers instants : il faut le redessiner)
        if self.toast.as_ref().is_some_and(|(_, since, more)| since.elapsed().as_secs_f32() > 1.35 + more) {
            cx.notify();
        }
        if self.toast.as_ref().is_some_and(|(_, since, more)| since.elapsed().as_secs_f32() > 1.6 + more) {
            self.toast = None;
            cx.notify();
        }
        if self.dirty && self.every(125) {
            self.save();
        }
        if self.every(1900) {
            self.say_failing();
            safe::retry();
            self.history.save_if_dirty();
        }
        // (la fenêtre est là depuis une seconde : le message a une chance d'être lu)
        if self.ticks == 60 && !self.private {
            self.say_damage();
            cx.notify();
        }
        self.whats_new_tick(window, cx);
        self.tour_tick(window, cx);
        self.account_tick(cx);
        self.live_tick(cx);
        self.docs_tick(cx);
        self.recall_tick(window);
        self.extensions_tick(cx);
        self.downloads_tick(cx);

        if self.every(300) {
            self.sleep_idle_tabs();
            let is_default = default_browser::is_default();
            if is_default != self.is_default {
                self.is_default = is_default;
                cx.notify();
            }
        }

        // Essais : le fichier `VELA_DEV_FEED` donne d'autres actions (une par
        // ligne) pendant que l'application tourne ; il est vidé à la lecture.
        if self.ticks >= 95
            && self.every(30)
            && let Some(feed) = dev::var("VELA_DEV_FEED")
            && let Ok(text) = std::fs::read_to_string(&feed)
            && !text.is_empty()
        {
            let _ = std::fs::write(&feed, "");
            self.dev_actions.extend(text.lines().map(str::trim).filter(|line| !line.is_empty()).map(str::to_string));
        }
        // Essais : `VELA_DEV_ACTIONS=peek;bar;type:you` joue ces actions,
        // une toutes les demi-secondes, à partir de 1,5 s.
        if !self.dev_actions.is_empty() && self.ticks >= 95 && self.every(30) {
            let action = self.dev_actions.remove(0);
            let (name, argument) = action.split_once(':').unwrap_or((&action, ""));
            match name {
                // `key:ctrl-shift-s` : la touche suit le chemin d'une vraie.
                "key" => {
                    if let Ok(keystroke) = gpui::Keystroke::parse(argument) {
                        window.defer(cx, move |window, cx| {
                            window.dispatch_keystroke(keystroke, cx);
                        });
                    }
                }
                "glance" | "glance-close" | "glance-expand" | "glance-background" | "background" => {
                    self.glance_dev_action(name, argument, window, cx)
                }
                name if name.starts_with("overview") => self.overview_dev(name, argument, window, cx),
                "peek" => {
                    self.hold_peek = true;
                    self.peek_open = true;
                    self.peek.go(1.0, motion::spec(PEEK_IN));
                }
                "top" => {
                    self.hold_top = true;
                    self.top_open = true;
                    self.top.go(1.0, motion::spec(PEEK_IN));
                }
                // une demi-seconde sans rien faire
                "wait" => {}
                "dock" => self.run(Command::ToggleSidebar, window, cx),
                "private" => self.run(Command::PrivateWindow, window, cx),
                "bar" => self.open_bar(true, window, cx),
                "address" => self.open_bar(false, window, cx),
                "type" => {
                    self.input.update(cx, |input, cx| input.set_text(argument, false, cx));
                    self.bar_changed(window, cx);
                }
                "enter" => self.submit(false, window, cx),
                "select" => self.run(Command::SelectTab(argument.parse().unwrap_or(0)), window, cx),
                "space" => self.switch_space(argument.parse().unwrap_or(0), window, cx),
                "close" => self.run(Command::CloseTab, window, cx),
                "update" => self.start_update(cx),
                "whatsnew" => self.whats_new_dev_action(argument, window, cx),
                "tour" => self.tour_dev_action(argument, window, cx),
                "make-default" => self.make_default(cx),
                "settings" => {
                    self.panel = Some(match argument {
                        "search" => settings_view::Section::Search,
                        "privacy" => settings_view::Section::Privacy,
                        "extensions" => settings_view::Section::Extensions,
                        "data" => settings_view::Section::Data,
                        "links" => settings_view::Section::Links,
                        "account" => settings_view::Section::Account,
                        "devices" => settings_view::Section::Devices,
                        "about" => settings_view::Section::About,
                        _ => settings_view::Section::Appearance,
                    });
                }
                "live" => self.live_dev_action(argument, window, cx),
                "docs" => self.docs_dev_action(argument, window, cx),
                "theme" => {
                    self.settings.theme = argument.to_string();
                    settings::set_theme(argument);
                    self.settings.save();
                }
                "install-blocker" => self.install_blocker(cx),
                "ext-install" | "ext-off" | "ext-on" | "ext-remove" => self.extensions_dev_action(name, argument, cx),
                "pin" => self.run(Command::TogglePin, window, cx),
                "fold" => self.toggle_fold(cx),
                // Le menu de l'onglet visible n° N, puis l'une de ses entrées.
                "tab-menu" => {
                    let id = self.visible_tabs().get(argument.parse().unwrap_or(0)).copied();
                    if let Some(id) = id {
                        let at = point(px(150.), px(120. + 36. * argument.parse::<f32>().unwrap_or(0.)));
                        self.open_tab_menu(id, at, window, cx);
                    }
                }
                // Le choix du dossier de la page affichée ; le menu du dossier n° N.
                "star-menu" => {
                    if let Some(id) = self.active {
                        self.open_star_menu(id, point(px(150.), px(120.)), window, cx);
                    }
                }
                "folder-menu" => {
                    if let Some(folder) = self.folders.get(argument.parse().unwrap_or(0)).map(|folder| folder.id.clone()) {
                        self.open_folder_menu(folder, point(px(60.), px(160.)), window, cx);
                    }
                }
                // `folder-look:N:couleur:E734`
                "folder-look" => {
                    let parts: Vec<&str> = argument.split(':').collect();
                    if let [rank, color, icon] = parts[..] {
                        let icon = u32::from_str_radix(icon, 16).ok().and_then(char::from_u32).map(String::from);
                        if let Some(folder) = self.folders.get(rank.parse().unwrap_or(0)).map(|folder| folder.id.clone()) {
                            self.set_folder_look(&folder, Some(color), icon.as_deref());
                        }
                    }
                }
                "menu-item" => {
                    let wanted = argument.to_lowercase();
                    let found = self.tab_menu.as_ref().and_then(|menu| {
                        self.menu_rows(menu.tab).into_iter().find_map(|row| match row {
                            MenuRow::Item(_, _, en, action) if en.to_lowercase().starts_with(&wanted) => {
                                Some((menu.tab, action))
                            }
                            _ => None,
                        })
                    });
                    if let Some((id, action)) = found {
                        self.run_menu_action(id, action, window, cx);
                    }
                }
                // `drag:N:M` : l'onglet visible N lâché sur le M ; M peut aussi
                // être `header`, `top` (sous « Nouvel onglet ») ou `end`.
                "drag" => {
                    let (from, to) = argument.split_once(':').unwrap_or((argument, ""));
                    let order = self.visible_tabs();
                    let target = match to {
                        "header" => Some(DropTarget::PinnedTop),
                        "top" => Some(DropTarget::NormalTop),
                        "end" => Some(DropTarget::NormalEnd),
                        _ => to.parse::<usize>().ok().and_then(|n| order.get(n)).map(|id| DropTarget::OnTab(*id)),
                    };
                    if let (Some(id), Some(target)) = (from.parse::<usize>().ok().and_then(|n| order.get(n)), target) {
                        self.move_tab(*id, target);
                    }
                }
                "space-add" => self.add_space(window, cx),
                "space-picker" => {
                    let id = self.space_id();
                    self.open_picker(id, window, cx);
                }
                "space-color" => {
                    let id = self.space_id();
                    self.set_space_color(&id, argument);
                }
                "space-move" => {
                    let id = self.space_id();
                    self.move_space(&id, argument.parse().unwrap_or(1));
                }
                // « keep » ou « close » : sans demander ; sinon comme le bouton.
                "space-delete" => {
                    let id = self.space_id();
                    match argument {
                        "keep" => self.delete_space(&id, Leaving::Keep, window, cx),
                        "close" => self.delete_space(&id, Leaving::Close, window, cx),
                        _ => {
                            self.open_picker(id.clone(), window, cx);
                            self.ask_delete_space(&id, window, cx);
                        }
                    }
                }
                // Un glyphe, son code en hexadécimal, ou un rang de la grille.
                "space-icon" => {
                    let glyph = match argument.parse::<usize>() {
                        Ok(rank) => Some(SPACE_ICONS[rank % SPACE_ICONS.len()].to_string()),
                        Err(_) => u32::from_str_radix(argument, 16)
                            .ok()
                            .and_then(char::from_u32)
                            .or_else(|| argument.chars().next())
                            .map(String::from),
                    };
                    if let Some(glyph) = glyph {
                        let id = self.space_id();
                        self.set_space_icon(&id, glyph);
                    }
                }
                "media" => match argument {
                    "toggle" => self.media_action("toggle"),
                    "next" => self.media_action("next"),
                    "previous" => self.media_action("previous"),
                    "mute" => self.toggle_mute(),
                    _ => {}
                },
                "downloads" | "downloads-search" | "downloads-clear" | "download-pause" | "download-resume"
                | "download-cancel" | "download-retry" | "download-remove" => {
                    self.downloads_dev_action(name, argument, window, cx)
                }
                "print" => self.run(Command::Print, window, cx),
                "float" => self.run(Command::FloatVideo, window, cx),
                name if name.starts_with("capture") => self.capture_dev_action(name, argument, window, cx),
                "reader" => self.toggle_reader(argument == "probe"),
                "translate" => self.toggle_translate(),
                "perm-list" | "perm-set" => self.permissions_dev_action(name, argument, window, cx),
                "clear-set" | "clear-ask" | "clear-confirm" => self.clear_dev_action(name, argument, window, cx),
                "zoom-in" | "zoom-out" | "zoom-reset" => self.zoom_dev_action(name, window, cx),
                "page-menu" => self.open_page_menu(point(px(150.), px(120.)), window, cx),
                "split" | "split-with" | "split-exit" | "split-focus" | "split-ratio" | "split-reset" => {
                    self.split_dev_action(name, argument, window, cx)
                }
                "find" | "find-next" | "find-prev" | "find-close" => self.find_dev_action(name, argument, window, cx),
                name if name.starts_with("tweaks") => self.tweaks_dev_action(name, argument, window, cx),
                "history" | "history-search" | "history-remove" | "history-down" | "history-menu" | "history-clear" => {
                    self.history_dev(&format!("{name}:{argument}"), window, cx)
                }
                "recall-on" | "recall-off" | "recall-wipe" | "recall-exclude" | "recall-pick" | "recall-info" => self.recall_dev(name, argument, cx),
                "tab-rename" | "tab-rename-start" | "tab-rename-cancel" => self.tab_rename_dev(&format!("{name}:{argument}"), window, cx),
                "folder-new" | "folder-name" | "folder-toggle" | "folder-dissolve" | "folder-close" | "folder-confirm" | "folder-leave" => {
                    self.folders_dev(&format!("{name}:{argument}"), window, cx)
                }
                "tidy" | "tidy-yes" | "tidy-no" | "tidy-undo" | "tidy-mode" => self.tidy_dev(&format!("{name}:{argument}"), cx),
                "closed" | "closed-reopen" => self.closed_dev(&format!("{name}:{argument}"), window, cx),
                "star" | "marks" | "marks-search" | "marks-down" | "marks-remove" | "marks-rename" | "marks-validate" | "marks-cancel" => {
                    self.bookmarks_dev(&format!("{name}:{argument}"), window, cx)
                }
                "sign-in-test" | "sync" | "sign-out" | "first-sync" | "delete-account" | "oauth-test" => self.account_dev_action(name, cx),
                "link" | "import-file" | "rule-menu" | "rule-to" | "rule-remove" | "rule-type" | "rule-space" | "rule-enter" | "rule-edit" => {
                    self.rules_dev(name, argument, window, cx)
                }
                "import" if !self.private => {
                    let source = crate::import::detected().into_iter().find(|source| source.name().eq_ignore_ascii_case(argument));
                    if let Some(source) = source {
                        self.import_from(source, cx);
                    }
                }
                _ => {}
            }
            cx.notify();
        }
    }

    // ---------- barre de commande ----------

    fn open_bar(&mut self, new_tab: bool, window: &mut Window, cx: &mut Context<Self>) {
        let text = if new_tab {
            String::new()
        } else {
            self.active_tab().map(|tab| tab.url.clone()).unwrap_or_default()
        };
        self.capture_yield(cx);
        self.input.update(cx, |input, cx| input.set_text(&text, true, cx));
        self.downloads.open = false;
        self.history_panel.open = false;
        self.bookmarks_panel.open = false;
        self.closed_panel.open = false;
        self.whats_new = None;
        self.bar = Some(Bar {
            rows: Vec::new(),
            selected: 0,
            new_tab,
            suggestions: Vec::new(),
            generation: 0,
            typed_length: 0,
            scroll: gpui::ScrollHandle::new(),
        });
        self.refresh_rows(cx);
        // Le clavier passe de la page à l'interface.
        unsafe {
            let _ = SetFocus(Some(HWND(self.hwnd as *mut _)));
        }
        window.focus(&self.input.focus_handle(cx));
        cx.notify();
    }

    fn close_bar(&mut self, cx: &mut Context<Self>) {
        if self.bar.take().is_some() {
            if let Some(id) = self.active {
                self.engine.send(Cmd::Focus { id });
            }
            cx.notify();
        }
    }

    fn refresh_rows(&mut self, cx: &mut Context<Self>) {
        let Some(bar) = &self.bar else { return };
        // À l'ouverture sur l'adresse courante (tout sélectionné), on propose
        // les onglets ouverts plutôt que de chercher cette adresse.
        let input = self.input.read(cx);
        let typed = if !bar.new_tab && input.typed().is_empty() {
            String::new()
        } else {
            input.typed().to_string()
        };
        let order = self.visible_tabs();
        let open: Vec<OpenTab> = order
            .iter()
            .filter_map(|id| self.tab(*id))
            .filter(|tab| tab.loaded && Some(tab.id) != self.active)
            .map(|tab| OpenTab {
                id: tab.id,
                title: &tab.title,
                url: &tab.url,
            })
            .collect();
        let mut rows = command_bar::rows(&typed, &open, &self.history, &bar.suggestions, &self.settings);
        // Les onglets ouverts sur les autres appareils du compte, après la
        // première réponse.
        for row in self.remote_rows(&typed).into_iter().rev() {
            if !rows.iter().any(|known| matches!((&known.action, &row.action), (Action::Go(a), Action::Go(b)) if a == b)) {
                rows.insert(rows.len().min(1), row);
            }
        }
        // Une adresse complétée (« you » -> « youtube.com ») passe devant tout.
        if input.has_suggestion() {
            let full = input.text().to_string();
            if let Some(address) = store::as_address(&full) {
                rows.retain(|row| !matches!(&row.action, Action::Go(url) if *url == address));
                rows.insert(
                    0,
                    Row {
                        icon: command_bar::ICON_GLOBE,
                        title: full,
                        detail: String::new(),
                        hint: "Ouvrir".into(),
                        action: Action::Go(address),
                        new_tab: false,
                    },
                );
            }
        }
        self.recall_bar_rows(&typed, &mut rows);
        if let Some(bar) = &mut self.bar {
            bar.selected = bar.selected.min(rows.len().saturating_sub(1));
            bar.rows = rows;
            bar.scroll.scroll_to_item(look::nth(bar.selected));
        }
    }

    fn bar_changed(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let Some(bar) = &mut self.bar else { return };
        let typed = self.input.read(cx).typed().to_string();
        let grew = typed.len() > bar.typed_length;
        bar.typed_length = typed.len();
        bar.selected = 0;
        bar.suggestions.clear();
        bar.generation += 1;
        let generation = bar.generation;

        // Complétion : « you » propose « youtube.com », seulement en tapant.
        if grew && self.input.read(cx).text() == typed {
            if let Some(host) = self.history.completion(&typed) {
                if host.len() > typed.len() {
                    let rest = host[typed.len()..].to_string();
                    self.input.update(cx, |input, cx| input.suggest_rest(&rest, cx));
                }
            }
        }
        self.refresh_rows(cx);
        self.recall_bar_ask(&typed, generation, cx);

        // Suggestions du moteur : après 80 ms sans frappe, hors du fil de
        // l'interface, jamais pour une adresse.
        let query = typed.trim().to_string();
        if query.len() >= 2 && store::as_address(&query).is_none() && !query.starts_with("ai ") {
            let template = self.settings.suggest_template().to_string();
            let executor = cx.background_executor().clone();
            cx.spawn(async move |this, cx| {
                executor.timer(Duration::from_millis(80)).await;
                let current = this
                    .update(cx, |this, _| this.bar.as_ref().map(|bar| bar.generation))
                    .ok()
                    .flatten();
                if current != Some(generation) {
                    return;
                }
                let found = cx
                    .background_spawn(async move { command_bar::fetch_suggestions(&template, &query) })
                    .await;
                let _ = this.update(cx, |this, cx| {
                    if let Some(bar) = this.bar.as_mut().filter(|bar| bar.generation == generation) {
                        bar.suggestions = found;
                        this.refresh_rows(cx);
                        cx.notify();
                    }
                });
            })
            .detach();
        }
        cx.notify();
    }

    fn submit(&mut self, ask_ai: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(bar) = &self.bar else { return };
        let new_tab = bar.new_tab;
        let typed = self.input.read(cx).typed().trim().to_string();
        let row = if ask_ai && !typed.is_empty() {
            Some(command_bar::ai_row(&typed, &self.settings))
        } else {
            bar.rows.get(bar.selected).cloned()
        };
        // Une commande ouvre souvent un panneau : rendre d'abord le clavier à la
        // page le refermerait aussitôt, comme un clic dans la page. Elle ne le
        // reçoit qu'après, si rien ne s'est ouvert.
        if let Some(Action::Run(command)) = row.as_ref().map(|row| &row.action) {
            let command = *command;
            self.bar = None;
            window.focus(&self.focus);
            self.run(command, window, cx);
            self.keyboard_to_page();
            return cx.notify();
        }
        self.close_bar(cx);
        let Some(row) = row else { return };
        match row.action {
            Action::Go(url) => match self.active {
                Some(id) if !new_tab && !row.new_tab => {
                    if let Some(tab) = self.tab_mut(id) {
                        tab.loading = true;
                    }
                    self.docs_steered(id);
                    self.resume_if_remote(id, &url);
                    let url = self.recall_aim(url);
                    self.engine.send(Cmd::Navigate { id, url });
                }
                _ => {
                    let id = self.open_ruled(url.clone(), window, cx);
                    self.resume_if_remote(id, &url);
                }
            },
            Action::Switch(id) => self.select(id, window, cx),
            Action::Run(command) => self.run(command, window, cx),
            Action::Copy(text) => {
                cx.write_to_clipboard(ClipboardItem::new_string(text));
                self.say(t("Copié", "Copied"));
            }
        }
        cx.notify();
    }

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let keystroke = &event.keystroke;
        let modifiers = keystroke.modifiers;
        let key = keystroke.key.as_str();
        if self.overview_key(event, window, cx) {
            return;
        }
        if self.capture_key(key, window, cx) {
            return;
        }
        if key == "escape" && self.glance.is_some() && !self.interface_has_keyboard() {
            return self.glance_close(glance::After::Close, window, cx);
        }
        if self.find_visible() {
            match key {
                "escape" => return self.close_find(cx),
                "enter" => return self.find_step(!modifiers.shift, window, cx),
                _ => {}
            }
        }
        if self.tweaks_visible() && self.tweaks_key(key, modifiers.control, cx) {
            return;
        }
        if let Some(bar) = &mut self.bar {
            let count = bar.rows.len();
            match key {
                "escape" => return self.close_bar(cx),
                "enter" => return self.submit(modifiers.control, window, cx),
                "down" if count > 0 => {
                    bar.selected = (bar.selected + 1) % count;
                    bar.scroll.scroll_to_item(look::nth(bar.selected));
                    return cx.notify();
                }
                "up" if count > 0 => {
                    bar.selected = (bar.selected + count - 1) % count;
                    bar.scroll.scroll_to_item(look::nth(bar.selected));
                    return cx.notify();
                }
                "tab" if !modifiers.control => {
                    self.input.update(cx, |input, cx| input.accept_suggestion(cx));
                    return self.bar_changed(window, cx);
                }
                _ => {}
            }
        }
        if self.tab_menu.is_some() && key == "escape" {
            return self.close_tab_menu(cx);
        }
        if self.picker.is_some() && (key == "escape" || key == "enter") {
            return self.close_picker(window, cx);
        }
        if self.panel.is_some() && key == "escape" {
            return self.close_panel(cx);
        }
        if self.whats_new.is_some() && key == "escape" {
            return self.close_whats_new(cx);
        }
        if self.downloads.open && key == "escape" {
            return self.close_downloads(cx);
        }
        if self.history_panel.open && self.history_key(key, modifiers.control, window, cx) {
            return;
        }
        if self.bookmarks_panel.open && self.bookmarks_key(key, modifiers.control, window, cx) {
            return;
        }
        if self.closed_panel.open && self.closed_key(key, window, cx) {
            return;
        }
        if self.renaming() && self.tab_rename_key(key, cx) {
            return;
        }
        if self.panel == Some(settings_view::Section::Account) && key == "enter" {
            return self.account_enter(window, cx);
        }
        if self.panel == Some(settings_view::Section::Devices) && key == "enter" {
            return self.devices_enter(cx);
        }
        if self.panel == Some(settings_view::Section::Privacy) && key == "enter" {
            return self.recall_exclude(cx);
        }
        if self.panel == Some(settings_view::Section::Extensions) && key == "enter" {
            return self.extensions_enter(cx);
        }
        if !modifiers.control && !modifiers.alt && self.tour_key(key, modifiers.shift, window, cx) {
            return;
        }
        if self.panel == Some(settings_view::Section::Links) && key == "enter" {
            return self.rules_enter(cx);
        }
        if let Some(command) = keys::command_for(modifiers.control, modifiers.shift, modifiers.alt, key) {
            if self.bar.is_some() {
                self.bar = None;
            }
            self.tab_menu = None;
            return self.run(command, window, cx);
        }
        // Une touche arrivée jusqu'ici alors que l'interface n'attend rien :
        // elle était pour la page. Échap sort au moins du plein écran, et les
        // touches suivantes iront à la page.
        if !self.interface_has_keyboard() {
            if key == "escape" && self.page_fullscreen.is_some() {
                self.leave_page_fullscreen(window);
            }
            self.keyboard_to_page();
        }
    }

    // ---------- dessin ----------

    /// Le rectangle de la barre de commande, pour `rows` lignes.
    fn bar_bounds(view: Size<Pixels>, rows: usize) -> Bounds<Pixels> {
        let width = BAR_WIDTH.min(f32::from(view.width) * 0.9);
        // (sous le champ : un trait, 8 px au-dessus et au-dessous de la liste,
        // et le contour)
        let height = BAR_FIELD + if rows > 0 { rows as f32 * BAR_ROW + 19.0 } else { 0.0 };
        // Une petite fenêtre : la barre remonte d'abord, puis sa liste défile.
        let room = f32::from(view.height) - 12.0;
        let top = (f32::from(view.height) * 0.18).round().min(room - height).max(12.0);
        let height = height.min(room - top).max(BAR_FIELD);
        Bounds::new(
            point(
                px(((f32::from(view.width) - width) / 2.0).round()),
                px(top),
            ),
            size(px(width), px(height)),
        )
    }

    /// L'identifiant du bloqueur de publicité, s'il est chargé.
    fn ad_blocker(&self) -> Option<String> {
        self.extensions
            .iter()
            .find(|extension| extension.enabled && extension.name.to_lowercase().contains("ublock"))
            .map(|extension| extension.id.clone())
    }

    /// Télécharge la version publiée, se remplace par elle et redémarre.
    /// Met en pause les onglets chargés qu'on n'a pas regardés depuis un
    /// moment : leurs scripts s'arrêtent et le moteur reprend leur mémoire.
    /// Ils repartent d'eux-mêmes dès qu'on y revient.
    fn sleep_idle_tabs(&mut self) {
        // (`VELA_SLEEP_AFTER` : le délai en secondes, pour les essais)
        let after = dev::var("VELA_SLEEP_AFTER")
            .and_then(|seconds| seconds.parse().ok())
            .map_or(SLEEP_AFTER, Duration::from_secs);
        let active = self.active;
        // La page du lecteur ne dort jamais : on veut pouvoir la commander.
        let source = self.media.as_ref().map(|media| media.tab);
        // La compagne est regardée autant que la page courante.
        let companion = self.split_companion();
        let loaded: Vec<TabId> = self.tabs.iter().filter(|tab| tab.loaded).map(|tab| tab.id).collect();
        self.unseen.retain(|id, _| loaded.contains(id) && Some(*id) != active);
        if !self.settings.sleep_tabs {
            return;
        }
        for id in loaded {
            if Some(id) == active || Some(id) == source || Some(id) == companion || Some(id) == self.pip.floating {
                continue;
            }
            let since = self.unseen.entry(id).or_insert_with(Instant::now);
            if since.elapsed() >= after {
                // (redemandé à chaque délai : une page qui jouait du son
                // a pu se taire entre-temps)
                *since = Instant::now();
                self.engine.send(Cmd::Sleep { id });
            }
        }
    }

    /// Passe devant les autres fenêtres (un lien vient d'être ouvert ici).
    fn come_forward(&self) {
        if vela_shell::dev_background() {
            return;
        }
        use windows::Win32::{
            Foundation::HWND,
            UI::WindowsAndMessaging::{IsIconic, SetForegroundWindow, ShowWindow, SW_RESTORE},
        };
        let hwnd = HWND(self.hwnd as *mut _);
        unsafe {
            if IsIconic(hwnd).as_bool() {
                let _ = ShowWindow(hwnd, SW_RESTORE);
            }
            let _ = SetForegroundWindow(hwnd);
        }
    }

    /// Inscrit Vela parmi les navigateurs et ouvre la page de Windows où le
    /// choisir : Windows ne laisse aucun programme le faire à sa place.
    ///
    /// Tout se passe hors du fil de l'interface : aucun de ces appels à
    /// Windows ne doit pouvoir figer la fenêtre.
    pub(crate) fn make_default(&mut self, cx: &mut Context<Self>) {
        self.say(t("Choisissez Vela dans la fenêtre de Windows qui s'ouvre", "Choose Vela in the Windows page that opens"));
        let quiet = vela_shell::dev_background();
        let working = cx.background_spawn(async move {
            default_browser::register()?;
            if !quiet {
                default_browser::open_windows_settings();
            }
            default_browser::announce();
            Ok::<(), String>(())
        });
        cx.spawn(async move |this, cx| {
            let result = working.await;
            mark(&format!("navigateur par défaut : inscription {result:?}"));
            if let Err(error) = result {
                let _ = this.update(cx, |this, cx| {
                    this.say(format!("{} : {error}", t("Inscription impossible", "Could not register")));
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn start_update(&mut self, cx: &mut Context<Self>) {
        let Some(release) = self.update.clone() else { return };
        if self.updating {
            return;
        }
        self.updating = true;
        self.update_failed = false;
        self.say(t("Téléchargement de la mise à jour…", "Downloading the update…"));
        let installing = cx.background_spawn(async move { update::install(&release) });
        // L'avancement, redessiné tant que le téléchargement dure.
        let executor = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let mut shown = 0;
            loop {
                executor.timer(Duration::from_millis(300)).await;
                let going = this.update(cx, |this, cx| {
                    if shown != update::progress() {
                        shown = update::progress();
                        cx.notify();
                    }
                    this.updating
                });
                if !going.unwrap_or(false) {
                    break;
                }
            }
        })
        .detach();
        cx.spawn(async move |this, cx| {
            let result = installing.await;
            let _ = this.update(cx, |this, cx| match result {
                Ok(exe) => {
                    mark("mise à jour installée, redémarrage");
                    this.save_all();
                    if update::relaunch(&exe) {
                        cx.quit();
                        return;
                    }
                    // (antivirus, droits : mieux vaut rester ouvert que disparaître)
                    mark("ECHEC redémarrage après la mise à jour");
                    this.updating = false;
                    this.update = None;
                    this.toast = Some((update_waits_restart().into(), Instant::now(), 8.0));
                    cx.notify();
                }
                Err(error) => {
                    mark(&format!("ECHEC mise à jour : {error}"));
                    this.updating = false;
                    this.update_failed = true;
                    this.say(format!("{} : {error}", t("Mise à jour impossible", "Update failed")));
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    /// Réduit, agrandit ou ferme la fenêtre. Demandé directement à Windows,
    /// et de façon asynchrone : la fenêtre change de taille pendant qu'on
    /// traite encore le clic.
    fn window_button(&self, button: WindowButton) {
        let hwnd = HWND(self.hwnd as *mut _);
        unsafe {
            match button {
                WindowButton::Minimize => {
                    let _ = ShowWindowAsync(hwnd, SW_MINIMIZE);
                }
                WindowButton::Maximize => {
                    let show = if IsZoomed(hwnd).as_bool() { SW_RESTORE } else { SW_MAXIMIZE };
                    let _ = ShowWindowAsync(hwnd, show);
                }
                WindowButton::Close => {
                    let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
                }
            }
        }
    }

    /// Met la fenêtre en plein écran ou l'en sort. L'état voulu est tenu ici :
    /// gpui ne change le sien qu'un peu plus tard, on ne peut pas s'y fier
    /// pour savoir s'il faut basculer.
    /// Fait sortir la page de son plein écran et rend l'interface tout de
    /// suite, sans attendre sa réponse (elle peut ne jamais venir si
    /// l'onglet se ferme).
    fn leave_page_fullscreen(&mut self, window: &mut Window) {
        if let Some(id) = self.page_fullscreen.take() {
            self.engine.send(Cmd::ExitFullscreen { id });
            self.set_fullscreen(false, window);
        }
    }

    fn set_fullscreen(&mut self, on: bool, window: &mut Window) {
        mark(&format!("plein écran : {on}"));
        self.fullscreen = on;
        if self.window_fullscreen != on {
            self.window_fullscreen = on;
            // (pendant un essai en arrière-plan, la fenêtre ne doit pas
            // venir couvrir l'écran)
            if !vela_shell::dev_background() {
                window.toggle_fullscreen();
            }
        }
    }

    fn icon_button(
        &self,
        id: &'static str,
        glyph: &'static str,
        enabled: bool,
        command: Command,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        div()
            .id(id)
            .size(px(28.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(8.))
            .font_family(ICONS)
            .text_size(px(13.))
            .text_color(if enabled { rgb(th().dim) } else { rgba(th().faint) })
            .when(enabled, |button| {
                button
                    .hover(|style| style.bg(rgba(th().hover)).text_color(rgb(th().text)))
                    .active(|style| style.bg(rgba(0xffffff24)))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, window, cx| this.run(command, window, cx)))
            })
            .child(glyph)
    }

    /// Un bouton du lecteur : estompé et sans effet quand la page ne sait pas
    /// faire ce qu'il demande.
    fn media_button(
        &self,
        id: &'static str,
        glyph: &'static str,
        enabled: bool,
        action: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        div()
            .id(id)
            .size(px(26.))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(8.))
            .font_family(ICONS)
            .text_size(px(12.))
            .text_color(if enabled { rgb(th().text) } else { rgba(th().faint) })
            .when(enabled, |button| {
                button
                    .cursor_pointer()
                    .hover(|style| style.bg(rgba(th().hover)))
                    .on_click(cx.listener(move |this, _, window, cx| action(this, window, cx)))
            })
            .child(glyph)
    }

    fn favicon(tab: &Tab, size_px: f32) -> gpui::AnyElement {
        match &tab.icon {
            Some(icon) => img(icon.clone())
                .size(px(size_px))
                .rounded(px(3.))
                .into_any_element(),
            None => {
                let letter = store::display_host(&tab.home)
                    .chars()
                    .next()
                    .unwrap_or('•')
                    .to_uppercase()
                    .to_string();
                div()
                    .size(px(size_px))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(size_px / 3.))
                    .bg(rgba(0xffffff1f))
                    .text_size(px(size_px * 0.6))
                    .text_color(rgb(th().text))
                    .child(letter)
                    .into_any_element()
            }
        }
    }

    /// La matière d'une pastille, sous son texte : le verre, ou un simple
    /// aplat de la même forme si le verre est coupé dans les réglages.
    fn glass_under(&self, radius: f32, slide: f32) -> gpui::AnyElement {
        if !self.settings.glass {
            return div()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .rounded(px(radius))
                .bg(rgba(0xffffff14))
                .into_any_element();
        }
        let layer = self.glass.clone();
        canvas(
            |_bounds, _window, _cx| {},
            move |bounds: Bounds<Pixels>, _state, window: &mut Window, _cx: &mut App| {
                layer
                    .borrow_mut()
                    .paint_glass(bounds, px(radius), glass::BUTTON, px(slide), window);
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .into_any_element()
    }

    fn tab_row(&self, tab: &Tab, slide: f32, cx: &mut Context<Self>) -> impl IntoElement {
        let id = tab.id;
        let active = self.active == Some(id);
        let group = SharedString::from(format!("tab-{id}"));
        // Un onglet tout juste ouvert derrière : sa ligne se déplie, puis
        // reste éclairée un instant.
        let (row_height, glow) = self.arrival_row(id);
        div()
            .id(("tab", id as usize))
            .group(group.clone())
            .on_hover(cx.listener(move |this, inside: &bool, window, cx| {
                if *inside {
                    this.row_under = Some(id);
                    cx.notify();
                } else if this.row_under == Some(id) {
                    this.row_under = None;
                    cx.notify();
                }
                this.row_hovered(id, *inside, window, cx)
            }))
            .relative()
            .h(px(row_height))
            .flex_none()
            .when(row_height < ROW_HEIGHT, |row| row.overflow_hidden().opacity(row_height / ROW_HEIGHT))
            .when(glow > 0.0 && !active, |row| {
                row.child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .size_full()
                        .rounded(px(ROW_HEIGHT / 2.))
                        .bg(rgba(0xffffff24))
                        .border_1()
                        .border_color(rgba(0xffffff3d))
                        .opacity(glow),
                )
            })
            .rounded(px(ROW_HEIGHT / 2.))
            .cursor_pointer()
            // Trois états : l'onglet qu'on regarde (verre, fond clair, texte
            // plein et un peu gras), un onglet chargé (texte normal), un onglet
            // endormi (texte atténué, favicon à demi transparent).
            .text_color(if active {
                rgb(0xffffff)
            } else if tab.loaded {
                rgb(th().text)
            } else {
                rgb(th().dim)
            })
            .when(active, |row| row.font_weight(gpui::FontWeight::MEDIUM).child(self.highlight(id, slide)))
            .when(!active, |row| {
                row.hover(|style| style.bg(rgba(th().hover))).active(|style| style.bg(rgba(0xffffff24)))
            })
            // Les deux onglets affichés côte à côte portent un petit trait.
            .when(self.split_pair().is_some_and(|pair| pair.contains(id)), |row| {
                row.child(
                    div()
                        .absolute()
                        .left(px(3.))
                        .top(px(11.))
                        .w(px(2.))
                        .h(px(ROW_HEIGHT - 22.))
                        .rounded(px(1.))
                        .bg(rgba(th().faint)),
                )
            })
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                if event.click_count() >= 2 {
                    this.start_tab_rename(id, window, cx);
                } else {
                    this.select(id, window, cx);
                }
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    this.open_tab_menu(id, event.position, window, cx)
                }),
            )
            .on_drag(
                DraggedTab { id, title: tab.label().to_string().into(), icon: tab.icon.clone() },
                |dragged, _offset, _window, cx| cx.new(|_| dragged.clone()),
            )
            .drag_over::<DraggedTab>(move |style, dragged, _window, _cx| {
                if dragged.id == id { style } else { style.bg(rgba(0xffffff2e)) }
            })
            .on_drop(cx.listener(move |this, dragged: &DraggedTab, _window, cx| {
                this.move_tab(dragged.id, DropTarget::OnTab(id));
                cx.notify();
            }))
            .drag_over::<folders::DraggedFolder>(|style, _, _, _| style.bg(rgba(0xffffff2e)))
            .on_drop(cx.listener(move |this, dragged: &folders::DraggedFolder, _window, cx| {
                this.move_folder(&dragged.id, DropTarget::OnTab(id));
                cx.notify();
            }))
            .child(
                div()
                    .relative()
                    .size_full()
                    .pl(px(12.))
                    .pr(px(6.))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(
                        div()
                            .flex_none()
                            .opacity(self.motion.icon(id) * if !active && !tab.loaded { 0.5 } else { 1.0 })
                            .child(Self::favicon(tab, 16.)),
                    )
                    .child(if self.tab_rename.id == Some(id) {
                        self.tab_rename_field()
                    } else {
                        div().flex_1().min_w_0().overflow_hidden().child(one_line(tab.label().to_string())).into_any_element()
                    })
                    // La croix : sur tout onglet ordinaire, même pas encore
                    // chargé ; sur un onglet épinglé, seulement s'il est
                    // chargé (elle le décharge, elle ne le retire pas).
                    // Sa place n'est prise qu'au survol : le titre garde la sienne.
                    .when(self.row_under == Some(id) && (tab.loaded || tab.kind == Kind::Normal), |row| {
                        row.child(
                            div()
                                .id(("close", id as usize))
                                .size(px(22.))
                                .flex_none()
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded(px(6.))
                                .font_family(ICONS)
                                .text_size(px(9.))
                                .text_color(rgb(th().dim))
                                .invisible()
                                .group_hover(group.clone(), |style| style.visible())
                                .hover(|style| style.bg(rgba(th().hover)).text_color(rgb(th().text)))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    cx.stop_propagation();
                                    this.close(id, window, cx);
                                }))
                                .child("\u{E8BB}"),
                        )
                    }),
            )
    }

    fn sidebar(&self, slide: f32, height: f32, cx: &mut Context<Self>) -> impl IntoElement {
        let space = self.space_id();
        let host = self
            .active_tab()
            .map(|tab| store::display_host(&tab.url).to_string())
            .unwrap_or_else(|| t("Rechercher ou saisir une adresse", "Search or enter an address").into());

        // La barre d'adresse : une capsule de verre, qui ouvre la barre de commande.
        let address = div()
            .id("address")
            .relative()
            .h(px(ROW_HEIGHT))
            .flex_none()
            .cursor_pointer()
            .on_click(cx.listener(|this, _, window, cx| this.run(Command::FocusAddress, window, cx)))
            .child(self.glass_under(ROW_HEIGHT / 2., slide))
            .child(
                div()
                    .relative()
                    .size_full()
                    .px(px(14.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div()
                            .font_family(ICONS)
                            .text_size(px(12.))
                            .text_color(rgb(th().dim))
                            .child(command_bar::ICON_SEARCH),
                    )
                    .child(div().flex_1().min_w_0().overflow_hidden().child(one_line(host)))
                    // L'étoile : la page est-elle un favori ? Un clic propose les dossiers.
                    .when(self.active_tab().is_some_and(|tab| store::is_web_address(&tab.url, false)), |row| {
                        let marked = self.active.is_some_and(|id| self.tab_is_bookmark(id));
                        row.child(
                            div()
                                .id("bookmark-star")
                                .size(px(24.))
                                .mr(px(-8.))
                                .flex_none()
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded_full()
                                .font_family(ICONS)
                                .text_size(px(11.))
                                .text_color(rgb(if marked { th().text } else { th().dim }))
                                .hover(|style| style.bg(rgba(th().hover)).text_color(rgb(th().text)))
                                .tooltip(move |_window, cx| {
                                    cx.new(|_| {
                                        Tip(if marked {
                                            t("Changer de dossier ou retirer des favoris", "Change folder or remove bookmark").into()
                                        } else {
                                            t("Ajouter aux favoris (Ctrl+Maj+D)", "Add to bookmarks (Ctrl+Shift+D)").into()
                                        })
                                    })
                                    .into()
                                })
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, event: &gpui::MouseDownEvent, window, cx| {
                                        cx.stop_propagation();
                                        if let Some(id) = this.active {
                                            this.open_star_menu(id, event.position, window, cx);
                                        }
                                    }),
                                )
                                .child(if marked { "\u{E735}" } else { "\u{E734}" }),
                        )
                    })
                    .when(self.active.is_some(), |row| row.child(self.page_menu_button(cx)))
                    // Copier le lien de la page, sans ouvrir la barre : une
                    // coche confirme, puis le bouton revient.
                    .when(self.active.is_some(), |row| {
                        row.child(
                            div()
                                .id("copy-address")
                                .size(px(24.))
                                .mr(px(-8.))
                                .flex_none()
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded_full()
                                .font_family(ICONS)
                                .text_size(px(11.))
                                .text_color(rgb(if self.copied.is_some() { th().text } else { th().dim }))
                                .hover(|style| style.bg(rgba(th().hover)).text_color(rgb(th().text)))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    cx.stop_propagation();
                                    this.run(Command::CopyUrl, window, cx);
                                }))
                                .child(if self.copied.is_some() { "\u{E73E}" } else { "\u{E8C8}" }),
                        )
                    }),
            );

        // Les essentiels : une grille de tuiles, quatre par ligne.
        let tile = (SIDEBAR_WIDTH - 2. * 10. - 3. * 6.) / 4.;
        let dragging_tab = cx.has_active_drag();
        let mut essentials = div()
            .id("essentials")
            .flex()
            .flex_wrap()
            .gap(px(6.))
            .flex_none()
            .on_drop(cx.listener(|this, dragged: &DraggedTab, _window, cx| {
                this.move_tab(dragged.id, DropTarget::EssentialsEnd);
                cx.notify();
            }));
        // Pas encore d'Essentials : pendant un glisser, une tuile vide montre
        // où les déposer.
        if dragging_tab && !self.tabs.iter().any(|tab| tab.kind == Kind::Essential) {
            essentials = essentials.child(
                div()
                    .id("essentials-empty")
                    .w(px(tile))
                    .h(px(44.))
                    .rounded(px(12.))
                    .border_1()
                    .border_color(rgba(th().stroke))
                    .drag_over::<DraggedTab>(|style, _, _, _| style.bg(rgba(0xffffff2e))),
            );
        }
        for tab in self.tabs.iter().filter(|tab| tab.kind == Kind::Essential) {
            let id = tab.id;
            let active = self.active == Some(id);
            essentials = essentials.child(
                div()
                    .id(("essential", id as usize))
                    .relative()
                    .w(px(tile))
                    .h(px(44.))
                    .rounded(px(12.))
                    .cursor_pointer()
                    .when(active, |tile| tile.child(self.glass_under(12., slide)))
                    .when(!active, |tile| {
                        tile.bg(rgba(0xffffff0d)).hover(|style| style.bg(rgba(0xffffff1c)))
                    })
                    .on_click(cx.listener(move |this, _, window, cx| this.select(id, window, cx)))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                            this.open_tab_menu(id, event.position, window, cx)
                        }),
                    )
                    .on_drag(
                        DraggedTab { id, title: tab.label().to_string().into(), icon: tab.icon.clone() },
                        |dragged, _offset, _window, cx| cx.new(|_| dragged.clone()),
                    )
                    .drag_over::<DraggedTab>(move |style, dragged, _window, _cx| {
                        if dragged.id == id { style } else { style.bg(rgba(0xffffff38)) }
                    })
                    .on_drop(cx.listener(move |this, dragged: &DraggedTab, _window, cx| {
                        this.move_tab(dragged.id, DropTarget::OnTab(id));
                        cx.notify();
                    }))
                    .child(
                        div()
                            .relative()
                            .size_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(Self::favicon(tab, 20.)),
                    ),
            );
        }

        // Le nom de l'espace, puis ses onglets épinglés : un clic sur le nom
        // les replie (l'onglet affiché, lui, reste visible, comme dans Zen).
        let folded = self.spaces.get(self.current_space).is_some_and(|item| item.folded);
        let name = self.spaces.get(self.current_space).map(|item| item.name.clone()).unwrap_or_default();
        let (menu_id, right_id) = (self.space_id(), self.space_id());
        let header = div()
            .id("space-header")
            .group("space-header")
            .h(px(28.))
            .flex_none()
            .pl(px(10.))
            .pr(px(4.))
            .flex()
            .items_center()
            .gap(px(8.))
            .rounded(px(8.))
            .cursor_pointer()
            .text_size(px(12.))
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .text_color(rgb(th().dim))
            .hover(|style| style.bg(rgba(th().hover)).text_color(rgb(th().text)))
            .on_click(cx.listener(|this, _, _window, cx| this.toggle_fold(cx)))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, _, window, cx| this.open_picker(right_id.clone(), window, cx)),
            )
            .drag_over::<DraggedTab>(|style, _, _, _| style.bg(rgba(0xffffff2e)))
            .on_drop(cx.listener(|this, dragged: &DraggedTab, _window, cx| {
                this.move_tab(dragged.id, DropTarget::PinnedTop);
                cx.notify();
            }))
            .on_drop(cx.listener(|this, dragged: &folders::DraggedFolder, _window, cx| {
                this.move_folder(&dragged.id, DropTarget::PinnedTop);
                cx.notify();
            }))
            .child(
                div()
                    .w(px(12.))
                    .font_family(ICONS)
                    .text_size(px(9.))
                    .child(if folded { "\u{E76C}" } else { "\u{E70D}" }),
            )
            .child(div().flex_1().overflow_hidden().child(one_line(name)))
            // Au survol : de quoi personnaliser l'espace, ou le supprimer.
            .child(
                div()
                    .id("space-more")
                    .size(px(22.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(7.))
                    .font_family(ICONS)
                    .text_size(px(12.))
                    .when(self.picker.is_none(), |button| button.invisible().group_hover("space-header", |style| style.visible()))
                    .hover(|style| style.bg(rgba(0xffffff1c)))
                    .tooltip(|_window, cx| cx.new(|_| Tip(t("Personnaliser l'espace", "Customize space").into())).into())
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        cx.stop_propagation();
                        this.toggle_picker(&menu_id, window, cx);
                    }))
                    .child("\u{E712}"),
            );
        // Une fenêtre basse n'a pas la place des deux listes : les onglets, les
        // favoris et les essentiels défilent alors ensemble, entre l'adresse
        // et les boutons du bas, qui restent toujours là.
        let short = height < SHORT_WINDOW;
        // Après un changement d'espace, les deux listes arrivent en glissant.
        let (lane, lane_alpha) = self.motion.space();
        let pinned = div()
            .relative()
            .left(px(lane))
            .opacity(lane_alpha)
            .flex()
            .flex_col()
            .gap(px(2.))
            .map(|list| if short { list.flex_none() } else { list.min_h_0() })
            .child(header);
        // Beaucoup de favoris ouverts : les épinglés défilent, et laissent
        // toujours de la place aux onglets en dessous.
        let mut pinned_rows = div()
            .id("pinned-tabs")
            .mx(px(-10.))
            .px(px(10.))
            .flex()
            .flex_col()
            .gap(px(2.))
            .min_h_0()
            .overflow_y_scroll()
            .children(self.motion.ghosts_after(0, None).map(Self::ghost_row));
        pinned_rows = pinned_rows.children(self.kind_rows(Kind::Pinned, &space, slide + lane, folded, 0, cx));
        let pinned = pinned.child(pinned_rows);
        // (la liste déborde de 10 px de chaque côté, jusqu'aux bords de la
        // barre : sinon elle coupe net l'ombre du verre de l'onglet actif)
        let mut normal = div()
            .id("tabs")
            .relative()
            .left(px(lane))
            .opacity(lane_alpha)
            .mx(px(-10.))
            .px(px(10.))
            .pb(px(40.))
            .flex()
            .flex_col()
            .gap(px(2.))
            .map(|list| if short { list.flex_none() } else { list.flex_1().min_h(px(150.)) })
            .overflow_y_scroll()
            .on_drop(cx.listener(|this, dragged: &DraggedTab, _window, cx| {
                this.move_tab(dragged.id, DropTarget::NormalEnd);
                cx.notify();
            }))
            .on_drop(cx.listener(|this, dragged: &folders::DraggedFolder, _window, cx| {
                this.move_folder(&dragged.id, DropTarget::NormalEnd);
                cx.notify();
            }));
        normal = normal.children(self.motion.ghosts_after(1, None).map(Self::ghost_row));
        normal = normal.children(self.kind_rows(Kind::Normal, &space, slide + lane, false, 1, cx));
        // Le vide sous la dernière ligne : y lâcher un onglet le met en bas.
        normal = normal.child(
            div()
                .id("tabs-end")
                .flex_1()
                .min_h(px(24.))
                .rounded(px(ROW_HEIGHT / 2.))
                .drag_over::<DraggedTab>(|style, _, _, _| style.bg(rgba(0xffffff1c))),
        );

        let new_tab = div()
            .id("new-tab")
            .h(px(ROW_HEIGHT))
            .flex_none()
            .pl(px(12.))
            .flex()
            .items_center()
            .gap(px(10.))
            .rounded(px(ROW_HEIGHT / 2.))
            .cursor_pointer()
            .text_color(rgb(th().dim))
            .hover(|style| style.bg(rgba(th().hover)).text_color(rgb(th().text)))
            .on_click(cx.listener(|this, _, window, cx| this.run(Command::NewTab, window, cx)))
            .drag_over::<DraggedTab>(|style, _, _, _| style.bg(rgba(0xffffff2e)))
            .on_drop(cx.listener(|this, dragged: &DraggedTab, _window, cx| {
                this.move_tab(dragged.id, DropTarget::NormalTop);
                cx.notify();
            }))
            .on_drop(cx.listener(|this, dragged: &folders::DraggedFolder, _window, cx| {
                this.move_folder(&dragged.id, DropTarget::NormalTop);
                cx.notify();
            }))
            .child(div().w(px(16.)).font_family(ICONS).text_size(px(12.)).child("\u{E710}"))
            .child(t("Nouvel onglet", "New Tab"))
            .child(div().flex_1())
            .child(div().pr(px(12.)).text_size(px(11.)).text_color(rgba(th().note)).child("Ctrl+T"));

        // Les espaces, en bas : une icône chacun (son nom en infobulle), puis
        // « + ». Seul, l'espace tient entre les boutons ; à plusieurs, ils ont
        // leur ligne au-dessus, et en commencent une autre s'il le faut.
        let own_row = self.spaces.len() > 1;
        let tile = 26.;
        let mut switcher =
            div().flex().flex_none().items_center().gap(px(2.)).when(own_row, |row| row.flex_wrap().justify_center());
        for (index, item) in self.spaces.iter().enumerate() {
            let current = index == self.current_space;
            let id = item.id.clone();
            let right_id = item.id.clone();
            let name = SharedString::from(item.name.clone());
            // Sa couleur, plus discrète quand il n'est pas affiché.
            let color = settings::space_color(&item.color);
            let ink = match color {
                Some(color) => rgba(color << 8 | if current { 0xff } else { 0xa6 }),
                None => rgb(if current { th().text } else { th().dim }),
            };
            switcher = switcher.child(
                div()
                    .id(("space", index))
                    .size(px(tile))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(8.))
                    .cursor_pointer()
                    .font_family(spaces::icon_font(self.space_icon(index)))
                    .text_size(px(13.))
                    .text_color(ink)
                    .when(current && own_row, |icon| look::chosen(icon, 0xffffff1c))
                    .when(current && !own_row, |icon| icon.bg(rgba(0xffffff1c)))
                    .when(!current, |icon| {
                        icon.hover(|style| style.bg(rgba(th().hover)).text_color(rgb(color.unwrap_or(th().text))))
                    })
                    .tooltip(move |_window, cx| cx.new(|_| Tip(name.clone())).into())
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if index != this.current_space {
                            this.switch_space(index, window, cx);
                        } else {
                            this.toggle_picker(&id, window, cx);
                        }
                    }))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, _, window, cx| this.open_picker(right_id.clone(), window, cx)),
                    )
                    .child(self.space_icon(index).to_string()),
            );
        }
        switcher = switcher.child(
            div()
                .id("space-add")
                .size(px(tile))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(8.))
                .cursor_pointer()
                .font_family(ICONS)
                .text_size(px(12.))
                .text_color(rgb(th().dim))
                .hover(|style| style.bg(rgba(th().hover)).text_color(rgb(th().text)))
                .tooltip(|_window, cx| cx.new(|_| Tip(t("Nouvel espace", "New space").into())).into())
                .on_click(cx.listener(|this, _, window, cx| this.add_space(window, cx)))
                .child("\u{E710}"),
        );

        let (above, beside) = if own_row { (Some(switcher), None) } else { (None, Some(switcher)) };

        // Le lecteur : la page qui joue, ses commandes, son volume.
        let player = self.media.as_ref().and_then(|media| {
            let source = self.tab(media.tab)?;
            let tab_id = media.tab;
            let muted = self.muted.contains(&tab_id);
            let tip = SharedString::from(if media.artist.is_empty() {
                media.title.clone()
            } else {
                format!("{} · {}", media.title, media.artist)
            });
            Some(
                div()
                    .relative()
                    .h(px(ROW_HEIGHT))
                    .flex_none()
                    .child(self.glass_under(ROW_HEIGHT / 2., slide))
                    .child(
                        div()
                            .relative()
                            .size_full()
                            .px(px(8.))
                            .flex()
                            .items_center()
                            .child(
                                div()
                                    .id("media-source")
                                    .size(px(26.))
                                    .flex_none()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded(px(8.))
                                    .cursor_pointer()
                                    .hover(|style| style.bg(rgba(th().hover)))
                                    .tooltip(move |_window, cx| cx.new(|_| Tip(tip.clone())).into())
                                    .on_click(cx.listener(move |this, _, window, cx| this.select(tab_id, window, cx)))
                                    .child(Self::favicon(source, 16.)),
                            )
                            .child(div().flex_1())
                            .child(self.media_button("media-previous", "\u{E892}", true, |this, _, _| this.media_action("previous"), cx))
                            .child(self.media_button(
                                "media-toggle",
                                if media.playing { "\u{E769}" } else { "\u{E768}" },
                                true,
                                |this, _, _| this.media_action("toggle"),
                                cx,
                            ))
                            .child(self.media_button("media-next", "\u{E893}", media.next, |this, _, _| this.media_action("next"), cx))
                            .child(div().flex_1())
                            .child(self.pip_button(tab_id, cx))
                            .child(self.media_button(
                                "media-mute",
                                if muted { "\u{E74F}" } else { "\u{E767}" },
                                true,
                                |this, _, _| this.toggle_mute(),
                                cx,
                            )),
                    ),
            )
        });

        let picker = self.picker_view(cx);

        let blocking = self.ad_blocker().is_some();
        // Une version plus récente existe : le bouton pour l'installer.
        let update_button = self.update.as_ref().map(|release| {
            div()
                .id("update")
                .relative()
                .h(px(ROW_HEIGHT))
                .flex_none()
                .cursor_pointer()
                .on_click(cx.listener(|this, _, _window, cx| this.start_update(cx)))
                .child(self.glass_under(ROW_HEIGHT / 2., slide))
                .child(
                    div()
                        .relative()
                        .size_full()
                        .px(px(14.))
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .child(div().font_family(ICONS).text_size(px(12.)).child("\u{E896}"))
                        .child(if self.updating {
                            SharedString::from(format!("{} {} %", t("Mise à jour…", "Updating…"), update::progress()))
                        } else if self.update_failed {
                            t("Échec, réessayer", "Failed, try again").into()
                        } else {
                            t("Mettre à jour", "Update").into()
                        })
                        .child(div().flex_1())
                        .child(
                            div()
                                .text_size(px(11.))
                                .text_color(rgba(th().note))
                                .child(format!("v{}", release.version)),
                        ),
                )
        });

        // Vela n'est pas le navigateur par défaut : le proposer, sans insister
        // (la croix écarte la proposition pour de bon).
        let default_button = (!self.private && !self.is_default && self.settings.default_prompt).then(|| {
            div()
                .id("make-default")
                .relative()
                .h(px(ROW_HEIGHT))
                .flex_none()
                .cursor_pointer()
                .on_click(cx.listener(|this, _, _window, cx| {
                    this.make_default(cx);
                    cx.notify();
                }))
                .child(self.glass_under(ROW_HEIGHT / 2., slide))
                .child(
                    div()
                        .relative()
                        .size_full()
                        .pl(px(14.))
                        .pr(px(6.))
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .child(div().font_family(ICONS).text_size(px(12.)).child("\u{E774}"))
                        .child(div().flex_1().overflow_hidden().child(one_line(t("Définir par défaut", "Set as default"))))
                        .child(
                            div()
                                .id("dismiss-default")
                                .size(px(24.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded_full()
                                .font_family(ICONS)
                                .text_size(px(9.))
                                .text_color(rgba(th().note))
                                .hover(|style| style.bg(rgba(th().hover)))
                                .on_click(cx.listener(|this, _, _window, cx| {
                                    cx.stop_propagation();
                                    this.settings.default_prompt = false;
                                    this.settings.save();
                                    cx.notify();
                                }))
                                .child("\u{E711}"),
                        ),
                )
        });

        // Tout ce qui n'est pas la page est ici : la navigation d'abord.
        let tab = self.active_tab();
        let loading = tab.is_some_and(|tab| tab.loading);
        let (back, forward) = tab.map_or((false, false), |tab| (tab.can_back, tab.can_forward));
        let navigation = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(2.))
            .child(self.icon_button("back", "\u{E72B}", back, Command::Back, cx))
            .child(self.icon_button("forward", "\u{E72A}", forward, Command::Forward, cx))
            .child(self.icon_button(
                "reload",
                if loading { "\u{E711}" } else { "\u{E72C}" },
                tab.is_some(),
                Command::Reload,
                cx,
            ))
            .child(div().flex_1())
            .child(self.icon_button("overview", "\u{E8A9}", true, Command::Overview, cx))
            .child(self.icon_button("dock", "\u{E8A0}", true, Command::ToggleSidebar, cx));

        div()
            .w(px(SIDEBAR_WIDTH))
            .h_full()
            .px(px(10.))
            .pt(px(8.))
            .pb(px(10.))
            .flex()
            .flex_col()
            .gap(px(10.))
            .children(self.highlight_glide(slide))
            .child(navigation)
            .child(address)
            .map(|bar| {
                let line = div().h(px(1.)).mx(px(6.)).flex_none().bg(rgba(th().stroke));
                if !short {
                    return bar.child(essentials).child(pinned).child(line).child(new_tab).child(normal);
                }
                bar.child(
                    div()
                        .id("sidebar-lists")
                        .mx(px(-10.))
                        .px(px(10.))
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .flex()
                        .flex_col()
                        .gap(px(10.))
                        .child(essentials)
                        .child(pinned)
                        .child(line)
                        .child(new_tab)
                        .child(normal),
                )
            })
            // (ce qui peut attendre une fenêtre plus grande)
            .when(!short, |bar| bar.children(self.tidy_strip(cx)).children(default_button))
            .children(update_button)
            .children(player)
            .children(self.downloads_pill(slide, cx))
            .children(picker.map(|picker| div().flex_none().opacity(self.motion.picker()).child(picker)))
            .children(above)
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(4.))
                    .child(self.icon_button("settings", "\u{E713}", true, Command::Settings, cx))
                    .child(self.downloads_button(cx))
                    .child(self.history_button(cx))
                    .child(self.bookmarks_button(cx))
                    .children(beside)
                    .children(self.private.then(|| self.private_badge()))
                    .child(div().flex_1())
                    // Le bloqueur de publicité : allumé quand il est chargé.
                    .child(self.icon_button("shield", "\u{EA18}", blocking, Command::AdBlocker, cx)),
            )
    }

    /// La mention de la fenêtre privée : un cadenas et un mot, en gris.
    fn private_badge(&self) -> impl IntoElement {
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(6.))
            .h(px(26.))
            .px(px(10.))
            .ml(px(4.))
            .rounded(px(13.))
            .border_1()
            .border_color(rgba(th().stroke))
            .text_size(px(11.))
            .text_color(rgb(th().dim))
            .child(div().font_family(ICONS).text_size(px(11.)).child("\u{E72E}"))
            .child(t("Privé", "Private"))
    }

    /// Le menu clic droit d'un onglet. La page est une fenêtre native au-dessus
    /// de la zone de page : le menu reste donc dans la largeur de la barre
    /// latérale, et dans la hauteur de la fenêtre.
    fn tab_menu_view(&self, menu: &TabMenu, window_height: f32, cx: &mut Context<Self>) -> impl IntoElement {
        let id = menu.tab;
        let rows = self.menu_rows(id);
        let height = Self::menu_height(&rows);
        let left = f32::from(menu.at.x).min(SIDEBAR_WIDTH - MENU_WIDTH - 8.).max(8.);
        let top = f32::from(menu.at.y).min(window_height - height - 8.).max(8.);
        let (alpha, drop) = self.motion.menu();
        let mut list = div()
            .id("tab-menu")
            // (dessiné à part, il ne reçoit pas la police de la fenêtre)
            .font_family("Geist")
            .absolute()
            .left(px(left))
            .top(px(top + drop))
            .opacity(alpha)
            .w(px(MENU_WIDTH))
            .p(px(MENU_PAD))
            .flex()
            .flex_col()
            .max_h(px(window_height - 16.))
            .overflow_y_scroll()
            .rounded(px(14.))
            .bg(rgb(th().panel))
            .border_1()
            .border_color(rgba(th().stroke))
            .map(look::raised)
            .occlude()
            .on_mouse_down_out(cx.listener(|this, _, _window, cx| this.close_tab_menu(cx)));
        for (index, row) in rows.into_iter().enumerate() {
            list = match row {
                MenuRow::Separator => list.child(
                    div().h(px(MENU_SEPARATOR)).flex_none().flex().items_center().child(div().h(px(1.)).w_full().bg(rgba(th().stroke))),
                ),
                MenuRow::Zoom => list.child(self.zoom_row(cx)),
                MenuRow::Heading(text) => list.child(
                    div()
                        .h(px(MENU_HEADING))
                        .flex_none()
                        .px(px(10.))
                        .flex()
                        .items_center()
                        .text_size(px(11.))
                        .text_color(rgba(th().note))
                        .child(text),
                ),
                MenuRow::Item(glyph, text, _, action) => {
                    let group = SharedString::from(format!("menu-{index}"));
                    list.child(
                        div()
                            .id(("menu-item", index))
                            .group(group.clone())
                            .h(px(MENU_ROW))
                            .flex_none()
                            .px(px(10.))
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .rounded(px(8.))
                            .cursor_pointer()
                            .text_size(px(13.))
                            .text_color(rgb(th().text))
                            .hover(|style| style.bg(rgba(th().hover)))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.run_menu_action(id, action.clone(), window, cx)
                            }))
                            .child(
                                div()
                                    .w(px(16.))
                                    .flex_none()
                                    .flex()
                                    .justify_center()
                                    .font_family(spaces::icon_font(&glyph))
                                    .text_size(px(12.))
                                    .text_color(rgb(th().dim))
                                    .group_hover(group, |style| style.text_color(rgb(th().text)))
                                    .child(glyph),
                            )
                            .child(div().flex_1().min_w_0().overflow_hidden().child(one_line(text))),
                    )
                }
            };
        }
        deferred(list).with_priority(1)
    }

    fn command_bar(&self, bar: &Bar, bounds: Bounds<Pixels>, cx: &mut Context<Self>) -> impl IntoElement {
        let alpha = self.motion.bar_frame(bounds).1;
        let list = div()
            .id("bar-rows")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&bar.scroll)
            .px(px(8.))
            .pb(px(8.));
        let mut rows = Vec::new();
        for (index, row) in bar.rows.iter().enumerate() {
            let selected = index == bar.selected;
            let (row_alpha, row_drop) = self.motion.bar_row(index);
            rows.push(
                div()
                    .id(("row", index))
                    .relative()
                    .top(px(row_drop))
                    .opacity(row_alpha)
                    .flex_none()
                    .h(px(BAR_ROW))
                    .px(px(12.))
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .rounded(px(10.))
                    .cursor_pointer()
                    .when(selected, |line| look::chosen(line, 0xffffff14))
                    .when(!selected, |line| line.hover(|style| style.bg(rgba(0xffffff0a))))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if let Some(bar) = &mut this.bar {
                            bar.selected = index;
                        }
                        // La fin proposée n'est pas ce qu'on a cliqué.
                        this.input.update(cx, |input, cx| {
                            let typed = input.typed().to_string();
                            input.set_text(&typed, false, cx);
                        });
                        this.submit(false, window, cx);
                    }))
                    .child(
                        div()
                            .w(px(18.))
                            .flex_none()
                            .font_family(ICONS)
                            .text_size(px(14.))
                            .text_color(rgb(th().dim))
                            .child(row.icon),
                    )
                    .child(div().flex_shrink().min_w_0().overflow_hidden().text_size(px(14.)).child(one_line(row.title.clone())))
                    .when(!row.detail.is_empty(), |line| {
                        line.child(
                            div()
                                .flex_shrink()
                                .min_w_0()
                                .overflow_hidden()
                                .text_size(px(12.))
                                .text_color(rgba(th().note))
                                .child(one_line(row.detail.clone())),
                        )
                    })
                    .child(div().flex_1())
                    .when(!row.hint.is_empty(), |line| {
                        line.child(
                            div()
                                .flex_none()
                                .text_size(px(11.))
                                .text_color(if selected { rgb(th().dim) } else { rgba(th().note) })
                                .child(row.hint.clone()),
                        )
                    })
                    .into_any_element(),
            );
        }
        let list = look::group(list, "bar-glow", false, rows);

        div()
            .absolute()
            .left(bounds.origin.x)
            .top(bounds.origin.y)
            .w(bounds.size.width)
            .h(bounds.size.height)
            .rounded(px(16.))
            .bg(rgb(th().panel))
            .border_1()
            .border_color(rgba(th().stroke))
            .map(look::raised)
            .overflow_hidden()
            .flex()
            .flex_col()
            .child(
                div()
                    .h(px(BAR_FIELD))
                    .flex_none()
                    .px(px(20.))
                    .flex()
                    .items_center()
                    .gap(px(14.))
                    .text_size(px(17.))
                    .opacity(alpha)
                    .child(
                        div()
                            .font_family(ICONS)
                            .text_size(px(15.))
                            .text_color(rgb(th().dim))
                            .child(command_bar::ICON_SEARCH),
                    )
                    .child(div().flex_1().min_w_0().child(self.input.clone())),
            )
            .when(!bar.rows.is_empty(), |panel| {
                panel.child(div().h(px(1.)).mx(px(12.)).mb(px(8.)).flex_none().bg(rgba(th().stroke))).child(list)
            })
    }
}

impl Focusable for Browser {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Browser {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.drawn_at = Instant::now();
        self.apply_palette();
        let view = window.viewport_size();
        let (width, height) = (f32::from(view.width), f32::from(view.height));
        let scale = window.scale_factor();

        let load_alpha = self.load_alpha.value();
        if !self.peek.done()
            || !self.top.done()
            || !self.load.done()
            || !self.load_alpha.done()
            || self.downloads_moving()
            || self.history_panel_moving()
            || self.bookmarks_panel_moving()
            || self.closed_panel_moving()
        {
            window.request_animation_frame();
        }
        let chrome = !self.fullscreen;
        let page_visible = self.active.is_some() && self.shown == self.active && !self.overview_hides_page();
        let reveal = if self.docked { 1.0 } else { self.peek.value() };
        let slide = -(1.0 - reveal) * SIDEBAR_WIDTH;
        // Sans page à montrer, le bandeau du haut reste là : c'est lui qui
        // porte les boutons de la fenêtre.
        let top_reveal = match self.overview_reveal() {
            Some(part) => part.max(self.top.value()),
            None if page_visible => self.top.value(),
            None => 1.0,
        };

        // La page occupe toute la fenêtre (à droite de la barre latérale
        // quand elle est fixée). La barre latérale et le bandeau du haut
        // passent par-dessus : on déplace seulement les bords du trou.
        let page_left = if chrome && self.docked { SIDEBAR_WIDTH } else { 0.0 };
        let page = Bounds::new(point(px(page_left), px(0.)), size(px(width - page_left), px(height)));
        let hole_left = if chrome && !self.docked { reveal * SIDEBAR_WIDTH } else { page_left };
        // Pendant un chargement, la page laisse deux pixels à sa barre.
        let load_visible = chrome && page_visible && load_alpha > 0.01;
        let hole_top = if chrome { (top_reveal * TOP_HEIGHT).max(if load_visible { LOAD_HEIGHT } else { 0.0 }) } else { 0.0 };
        let hole = page_visible.then(|| {
            Bounds::new(
                point(px(hole_left), px(hole_top)),
                size(px(width - hole_left), px(height - hole_top)),
            )
        });
        // Deux pages côte à côte : l'écart entre elles laisse voir le décor.
        let split = if page_visible { self.split_layout(width - page_left, height) } else { None };
        self.split_measure(page_left, width - page_left);
        let split_frames = split.and_then(|layout| self.split_frames(layout, scale));

        let bar_bounds = self.bar.as_ref().map(|bar| Self::bar_bounds(view, bar.rows.len()));
        let panel_bounds = self.panel.map(|_| Self::panel_bounds(view));
        // Les mouvements : ce qui a changé depuis l'image précédente part
        // maintenant, et les deux panneaux suivent leur ouverture (la
        // découpe de la page avec eux).
        if self.sync_motion(bar_bounds.map(|bounds| f32::from(bounds.size.height))) | self.tidy.flying() {
            window.request_animation_frame();
        }
        let bar_bounds = bar_bounds.map(|rest| self.motion.bar_frame(rest).0);
        let panel_bounds = panel_bounds.map(|rest| self.motion.panel_frame(rest));
        let downloads_bounds = self.downloads.open.then(|| Self::downloads_bounds(view));
        let history_bounds = self.history_panel.open.then(|| Self::history_bounds(view));
        let bookmarks_bounds = self.bookmarks_panel.open.then(|| Self::bookmarks_bounds(view));
        let closed_bounds = self.closed_panel.open.then(|| Self::closed_bounds(view));
        let find_span = self.split_active_span(page_left, split);
        let find_bounds = self.find_visible().then(|| Self::find_bounds(view, find_span));
        let tweaks_bounds = self.tweaks_visible().then(|| Self::tweaks_bounds(view, find_span));
        let capture_bounds = self.capture_bounds(self.split_active_bounds(page, split), view).filter(|_| page_visible);
        let whats_bounds = self
            .whats_new
            .as_ref()
            .map(|releases| self.motion.whats_frame(Self::whats_new_bounds(view, releases)));

        // Le cadre natif suit : placement, découpes à gauche et en haut,
        // découpe de la barre de commande.
        let placement = {
            let framed = self.framed.clone();
            let split_framed = self.split_framed.clone();
            let engine = self.engine.clone();
            let clip_left = ((hole_left - page_left) * scale).round() as i32;
            let clip_top = (hole_top * scale).round() as i32;
            let cutout = bar_bounds.or(panel_bounds).or(downloads_bounds).or(history_bounds).or(bookmarks_bounds).or(closed_bounds).or(whats_bounds).or(capture_bounds).or(find_bounds).or(tweaks_bounds).map(|bar| {
                if self.capture.covers() && Some(bar) == capture_bounds {
                    return capture_view::whole_cutout(bar, page_left, scale);
                }
                [
                    ((f32::from(bar.origin.x) - page_left) * scale).round() as i32 + 1,
                    (f32::from(bar.origin.y) * scale).round() as i32 + 1,
                    (f32::from(bar.size.width) * scale).round() as i32 - 2,
                    (f32::from(bar.size.height) * scale).round() as i32 - 2,
                    (15.0 * scale).round() as i32,
                ]
            });
            canvas(
                move |_bounds, _window: &mut Window, _cx: &mut App| {
                    let rect = FrameRect {
                        x: (f32::from(page.origin.x) * scale).round() as i32,
                        y: 0,
                        width: (f32::from(page.size.width) * scale).round() as i32,
                        height: (f32::from(page.size.height) * scale).round() as i32,
                    };
                    if split_framed.replace(Some(split_frames)) != Some(split_frames) {
                        engine.send(Cmd::Split { pages: split_frames });
                    }
                    let wanted = (rect, clip_left, clip_top, cutout, page_visible);
                    let previous = framed.replace(Some(wanted));
                    if previous == Some(wanted) {
                        return;
                    }
                    if previous.map(|p| p.0) != Some(rect) {
                        engine.send(Cmd::Place { rect });
                    }
                    engine.send(Cmd::Clip {
                        left: clip_left,
                        top: clip_top,
                        cutout,
                    });
                    if previous.map(|p| p.4) != Some(page_visible) {
                        engine.send(Cmd::FrameVisible {
                            visible: page_visible,
                        });
                    }
                },
                |_bounds, _state, _window, _cx| {},
            )
            .absolute()
            .size_0()
        };

        // Le décor, sous l'interface : peint seulement là où la page ne se voit pas.
        let backdrop = {
            let layer = self.glass.clone();
            let needed = hole.is_none() || hole_left > 0.0 || hole_top > 0.0;
            let horizon = self.horizon_frame(window);
            canvas(
                |_bounds, _window, _cx| {},
                move |bounds, _state, window: &mut Window, _cx: &mut App| {
                    if needed {
                        layer.borrow_mut().paint_backdrop(hole, px(0.), window);
                    }
                    if let Some(look) = horizon {
                        window.paint_horizon(bounds, look);
                    }
                },
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full()
        };

        let mut root = div()
            .size_full()
            .relative()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _window, cx| {
                if this.split_drag {
                    this.split_drag_to(f32::from(event.position.x), cx);
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _window, cx| {
                    if std::mem::take(&mut this.split_drag) {
                        this.dirty = true;
                        cx.notify();
                    }
                }),
            )
            .text_color(rgb(th().text))
            .text_size(px(13.))
            .font_family("Geist")
            .child(placement)
            .child(backdrop);

        // L'aperçu flottant : sur la page, sous le reste de l'interface.
        if let Some(layer) = self.glance_layer(page, hole, scale, window, cx) {
            root = root.child(layer);
        }
        if let Some(layer) = self.overview_layer(page, hole_left, hole_top, window, cx) {
            root = root.child(layer);
        }
        if let Some(layout) = split.filter(|_| self.overview.is_none()) {
            for element in self.split_chrome(layout, page_left, cx) {
                root = root.child(element);
            }
        }

        if chrome {
            // Le bandeau du haut : il descend quand la souris touche le haut
            // de la fenêtre. Il sert à la déplacer et porte ses trois boutons.
            if top_reveal > 0.001 {
                let title = match self.overview_open() {
                    true => t("Vue d'ensemble", "Overview").to_string(),
                    false => self.active_tab().map(|tab| tab.title.clone()).unwrap_or_default(),
                };
                // Les trois boutons de la fenêtre : de simples boutons, que
                // Vela exécute lui-même plutôt que de les déclarer à Windows
                // comme zones de barre de titre.
                let caption = |id: &'static str, glyph: &'static str, button: WindowButton| {
                    div()
                        .id(id)
                        .w(px(46.))
                        .h_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .font_family(ICONS)
                        .text_size(px(10.))
                        .text_color(rgb(th().dim))
                        .hover(|style| style.bg(rgba(th().hover)).text_color(rgb(th().text)))
                        .on_click(cx.listener(move |this, _, _window, _cx| this.window_button(button)))
                        .child(glyph)
                };
                let buttons = [
                    caption("min", "\u{E921}", WindowButton::Minimize),
                    caption(
                        "max",
                        if window.is_maximized() { "\u{E923}" } else { "\u{E922}" },
                        WindowButton::Maximize,
                    ),
                    caption("close", "\u{E8BB}", WindowButton::Close),
                ];
                root = root.child(
                    div()
                        .absolute()
                        .left(px(hole_left))
                        .top_0()
                        .w(px(width - hole_left))
                        .h(px(hole_top))
                        .overflow_hidden()
                        .child(
                            div()
                                .absolute()
                                .left_0()
                                .top(px(hole_top - TOP_HEIGHT))
                                .w_full()
                                .h(px(TOP_HEIGHT))
                                .flex()
                                .items_center()
                                // (le ciel de la fenêtre sans page n'est coupé par aucun trait)
                                .when(self.active.is_some() || self.overview.is_some() || !self.living_sky(), |bar| {
                                    bar.border_b_1().border_color(rgba(th().stroke))
                                })
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .h_full()
                                        .px(px(16.))
                                        .flex()
                                        .items_center()
                                        .window_control_area(WindowControlArea::Drag)
                                        .child(
                                            div()
                                                .min_w_0()
                                                .overflow_hidden()
                                                .text_size(px(12.))
                                                .text_color(rgb(th().dim))
                                                .child(one_line(title)),
                                        ),
                                )
                                .children(buttons),
                        ),
                );
            }

            // La barre latérale : elle glisse dans la bande que le trou lui
            // laisse, sur toute la hauteur de la fenêtre.
            if reveal > 0.001 {
                root = root.child(
                    div()
                        .absolute()
                        .left_0()
                        .top_0()
                        .w(px(hole_left.max(page_left)))
                        .h(px(height))
                        .overflow_hidden()
                        .border_r_1()
                        .border_color(rgba(th().stroke))
                        // (Chrome et Braise montent jusqu'au blanc sous les titres)
                        .when(self.active.is_none() && self.overview.is_none() && self.bright_sky(), |bar| bar.bg(rgba(th().bottom << 8 | 0xd9)))
                        .child(
                            div()
                                .absolute()
                                .left(px(slide))
                                .top_0()
                                .h_full()
                                .child(self.sidebar(slide, height, cx)),
                        ),
                );
            }

            // Pas de page à montrer : son nom, ou comment en ouvrir une.
            if !page_visible && self.overview.is_none() {
                let message = match self.active_tab() {
                    Some(tab) => tab.title.clone(),
                    None => t("Ctrl+T pour ouvrir un onglet", "Ctrl+T to open a tab").to_string(),
                };
                root = root.child(
                    div()
                        .absolute()
                        .left(px(hole_left))
                        .top(px(TOP_HEIGHT))
                        .w(px(width - hole_left))
                        .h(px(height - TOP_HEIGHT))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(15.))
                        .text_color(rgb(th().dim))
                        .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, window, cx| this.horizon_touch(event.position, window, cx)))
                        .child(message),
                );
            }
        }

        if load_visible {
            let track = width - hole_left;
            root = root.child(
                div()
                    .absolute()
                    .top_0()
                    .left(px(hole_left))
                    .w(px(track * self.load.value()))
                    .h(px(LOAD_HEIGHT))
                    .rounded_r(px(LOAD_HEIGHT / 2.))
                    // (une traîne : pleine en tête, estompée vers l'arrière)
                    .bg(gpui::linear_gradient(
                        90.,
                        gpui::linear_color_stop(gpui::Hsla::from(rgb(th().text)).opacity(0.3), 0.),
                        gpui::linear_color_stop(rgb(th().text), 1.),
                    ))
                    .opacity(load_alpha * 0.6),
            );
        }

        root = root.children(self.tour_layer(view, page_left, scale, window, cx));
        if let (Some(bar), Some(bounds)) = (&self.bar, bar_bounds) {
            root = root.child(self.command_bar(bar, bounds, cx));
        }

        if self.settings_drawn != self.panel {
            self.settings_drawn = self.panel;
            self.settings_scroll = gpui::ScrollHandle::new();
        }
        if let (Some(section), Some(bounds)) = (self.panel, panel_bounds) {
            root = root.child(self.settings_panel(section, bounds, cx));
        }

        if let Some(bounds) = downloads_bounds {
            root = root.child(self.downloads_panel(bounds, cx));
        }

        if let Some(bounds) = history_bounds {
            root = root.child(self.history_panel(bounds, cx));
        }

        if let Some(bounds) = bookmarks_bounds {
            root = root.child(self.bookmarks_panel(bounds, cx));
        }

        if let Some(bounds) = closed_bounds {
            root = root.child(self.closed_panel(bounds, cx));
        }

        if let (Some(releases), Some(bounds)) = (&self.whats_new, whats_bounds) {
            root = root.child(self.whats_new_panel(releases, bounds, cx));
        }

        if let Some(bounds) = find_bounds {
            root = root.child(self.find_panel(bounds, cx));
        }

        if let Some(bounds) = tweaks_bounds {
            root = root.child(self.tweaks_panel(bounds, cx));
        }
        if let Some(bounds) = capture_bounds {
            root = root.child(self.capture_panel(bounds, scale, cx));
        }

        if let Some(menu) = &self.tab_menu {
            root = root.child(self.tab_menu_view(menu, height, cx));
        }

        if let Some(ask) = self.docs_ask_view(cx) {
            root = root.child(ask);
        }

        if let Some(card) = self.hover_card(window) {
            root = root.child(card);
        }

        if let Some(pill) = self.arrival_pill(window) {
            root = root.child(pill);
        }

        if let Some((text, since, more)) = &self.toast {
            // (le temps en plus se passe une fois le message arrivé)
            let elapsed = since.elapsed().as_secs_f32();
            let (alpha, drop) = motion::toast(elapsed.min(0.5).max(elapsed - more));
            root = root.child(
                div()
                    .absolute()
                    .bottom(px(28. - drop))
                    .left_0()
                    .w_full()
                    .flex()
                    .justify_center()
                    .child(
                        div()
                            .px(px(16.))
                            .h(px(34.))
                            .flex()
                            .items_center()
                            .rounded(px(17.))
                            .bg(rgb(th().panel))
                            .border_1()
                            .border_color(rgba(th().stroke))
                            .map(look::raised)
                            .opacity(alpha)
                            .child(text.clone()),
                    ),
            );
        }
        root
    }
}

/// Au retour sur la fenêtre, le clavier va-t-il à la page ? Oui si elle
/// l'avait, même avec un panneau resté ouvert, ou si l'interface n'attend rien.
/// Un panneau posé sur la page garde toujours le clavier.
fn returns_to_page(page_had_it: bool, interface_waits: bool, over_page: bool) -> bool {
    !over_page && (page_had_it || !interface_waits)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_keyboard_comes_back_where_it_was() {
        // La recherche ouverte, mais un clic avait donné le clavier à la page.
        assert!(returns_to_page(true, true, false));
        // Le champ de la recherche avait le clavier : il le garde.
        assert!(!returns_to_page(false, true, false));
        // Rien d'ouvert : la page, quoi qu'on ait retenu.
        assert!(returns_to_page(false, false, false));
        // Un panneau qu'un clic dans la page aurait refermé.
        assert!(!returns_to_page(true, true, true));
    }

    #[test]
    fn bar_stays_in_the_window() {
        for (width, height) in [(1360., 860.), (720., 480.), (480., 360.), (300., 120.)] {
            for rows in 0..9 {
                let bounds = Browser::bar_bounds(size(px(width), px(height)), rows);
                assert!(bounds.origin.y >= px(12.) && bounds.bottom() <= px(height - 12.), "{height} {rows}");
            }
        }
        // Une fenêtre ordinaire : la barre reste à sa place.
        assert_eq!(Browser::bar_bounds(size(px(1360.), px(860.)), 8).origin.y, px(155.));
    }
}
