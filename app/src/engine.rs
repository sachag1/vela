//! Le moteur : WebView2, sur son propre fil.
//!
//! Tout ce qui touche à WebView2 vit ici, sur un fil qui a sa propre boucle
//! de messages. L'interface lui envoie des [`Cmd`] et reçoit des [`Event`].
//!
//! Pourquoi un fil à part : l'initialisation de gpui prend à elle seule près
//! d'une demi-seconde, pendant laquelle le fil principal ne traite aucun
//! message. Lancé avant elle, ce fil démarre le processus du navigateur, crée
//! la première page et commence à la charger pendant ce temps. Quand la
//! fenêtre existe enfin, la page y est déjà.
//!
//! Le cadre de page (la fenêtre native où vivent les pages) appartient à ce
//! fil : WebView2 exige que le parent d'une page soit du même fil qu'elle,
//! sans quoi la page devient une fenêtre à part. Il est créé caché, sans
//! parent ; `Cmd::Attach` le glisse dans la fenêtre de l'interface. Les pages,
//! elles, ne changent jamais de parent.

use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    path::PathBuf,
    rc::Rc,
    sync::mpsc,
    time::{Duration, Instant},
};

use futures::channel::mpsc::{unbounded, UnboundedReceiver, UnboundedSender};
use vela_shell::{frame::Cutout, trace::mark, FrameRect, PageFrame};
use webview2_com::{
    take_pwstr, AcceleratorKeyPressedEventHandler, ContainsFullScreenElementChangedEventHandler,
    BytesReceivedChangedEventHandler, DownloadStartingEventHandler, StateChangedEventHandler,
    CoreWebView2EnvironmentOptions, CreateCoreWebView2ControllerCompletedHandler,
    CreateCoreWebView2EnvironmentCompletedHandler, DocumentTitleChangedEventHandler,
    ContentLoadingEventHandler, DOMContentLoadedEventHandler, FaviconChangedEventHandler,
    FocusChangedEventHandler, GetFaviconCompletedHandler, WebMessageReceivedEventHandler,
    AddScriptToExecuteOnDocumentCreatedCompletedHandler,
    HistoryChangedEventHandler, Microsoft::Web::WebView2::Win32::*, NavigationCompletedEventHandler,
    CallDevToolsProtocolMethodCompletedHandler, ClearBrowsingDataCompletedHandler, TrySuspendCompletedHandler,
    NavigationStartingEventHandler, NewWindowRequestedEventHandler, PermissionRequestedEventHandler,
    CapturePreviewCompletedHandler, ContextMenuRequestedEventHandler, FindActiveMatchIndexChangedEventHandler,
    FindMatchCountChangedEventHandler, FindStartCompletedHandler, ZoomFactorChangedEventHandler, FrameCreatedEventHandler,
    FrameWebMessageReceivedEventHandler, ProcessFailedEventHandler,
    BrowserExtensionEnableCompletedHandler, BrowserExtensionRemoveCompletedHandler,
    ProfileAddBrowserExtensionCompletedHandler, ProfileGetBrowserExtensionsCompletedHandler,
    SourceChangedEventHandler, GetNonDefaultPermissionSettingsCompletedHandler, SetPermissionStateCompletedHandler,
    ExecuteScriptCompletedHandler,
    WindowCloseRequestedEventHandler,
};
use windows::{
    core::{Interface, BOOL, HRESULT, HSTRING, PCWSTR, PWSTR},
    Win32::{
        Foundation::{E_POINTER, HWND, LPARAM, RECT, WPARAM},
        System::{
            Com::{CoInitializeEx, IStream, COINIT_APARTMENTTHREADED, STREAM_SEEK_SET},
            Threading::GetCurrentThreadId,
        },
        UI::{
            Input::KeyboardAndMouse::{GetKeyState, VK_CONTROL, VK_ESCAPE, VK_MENU, VK_SHIFT},
            Shell::SHCreateMemStream,
            WindowsAndMessaging::{
                DispatchMessageW, EnumWindows, GetClassNameW, GetMessageW, GetWindowThreadProcessId,
                IsWindowVisible, PeekMessageW, PostMessageW, PostThreadMessageW, ShowWindow,
                TranslateMessage, MSG, PM_NOREMOVE, SW_HIDE, WM_APP, WM_CLOSE, WM_QUIT, WM_USER,
            },
        },
    },
};

use crate::keys::{self, Command};

pub mod tweaks;
mod devtools;
pub use devtools::{evaluated, evaluation, Devtools};

pub type TabId = u64;
pub type DownloadId = u64;
/// Une fenêtre demandée par une page, que le moteur tient en attente.
pub type WindowId = u64;

const WM_COMMANDS: u32 = WM_APP + 1;
const WM_EXTENSIONS: u32 = WM_APP + 2;
const WM_SERVICE_DONE: u32 = WM_APP + 3;
/// Le moteur est mort : tout lâcher, prévenir l'interface.
const WM_ENGINE_LOST: u32 = WM_APP + 4;
/// Le temps laissé à une page quittée pour finir sa miniature.
const POSE: Duration = Duration::from_millis(800);
/// Le relancer.
const WM_ENGINE_START: u32 = WM_APP + 5;
/// Recréer les pages dont la création a échoué.
const WM_CREATE_AGAIN: u32 = WM_APP + 6;
/// Recharger la page montrée si son processus est mort.
const WM_RECOVER: u32 = WM_APP + 7;

/// `ERROR_INVALID_STATE` : ce que répond une page dont le moteur n'est plus là.
const INVALID_STATE: HRESULT = HRESULT(0x8007139F_u32 as i32);
/// Combien de fois on retente de créer une page, une seconde entre deux.
const CREATE_TRIES: u8 = 5;
/// Une page qui meurt de nouveau aussi vite après son rechargement n'est plus
/// rechargée d'office : le moteur montre sa page d'erreur et son bouton.
const CRASH_LOOP: Duration = Duration::from_secs(20);

/// Au-delà, les rechargements ne sont plus notés : une page qui se recharge
/// sans fin ne remplit pas le journal.
const RELOADS_NOTED: u32 = 2000;

/// Le script posé dans chaque page : il dit ce qu'elle joue (voir `media.js`).
const MEDIA_SCRIPT: &str = include_str!("media.js");
/// Le mode lecture, lancé à la demande (voir `reader.js`).
const READER_SCRIPT: &str = include_str!("reader.js");
/// Et celui qui dit avec quoi l'on vient d'y cliquer (voir `click.js`).
const CLICK_SCRIPT: &str = include_str!("click.js");

/// Le script vaft (TwitchAdSolutions, MIT) : il remplace les pubs des streams
/// Twitch par le flux sans pub. WebView2 ignore l'en-tête `@match` : le
/// script est donc enveloppé d'un test sur le nom d'hôte, et rien ne tourne
/// ailleurs que sur twitch.tv.
const TWITCH_PREFIX: &str = "(function () {\n\
    var host = location.hostname;\n\
    if (host !== 'twitch.tv' && !host.endsWith('.twitch.tv')) return;\n";
const TWITCH_SUFFIX: &str = "\n})();\n";
static TWITCH_SCRIPT: std::sync::LazyLock<String> =
    std::sync::LazyLock::new(|| format!("{TWITCH_PREFIX}{}{TWITCH_SUFFIX}", include_str!("twitch_vaft.js")));

/// Le dernier geste fait dans une page, d'après son script : ce qui décide
/// où s'ouvre la fenêtre qu'elle demande ensuite.
#[derive(Clone, Copy)]
enum Intent {
    /// Un clic gauche sans touche tenue (ou Entrée sur un lien), et son
    /// endroit dans la page quand on le connaît.
    Plain(Option<(f32, f32)>),
    /// Clic du milieu, Ctrl ou Maj tenu, menu contextuel : « ouvrir à côté ».
    Aside,
}

impl Intent {
    fn read(message: &serde_json::Value) -> Self {
        let aside = message["kind"] == "contextmenu"
            || message["button"].as_i64().unwrap_or(0) != 0
            || message["held"].as_bool().unwrap_or(false);
        if aside {
            return Intent::Aside;
        }
        let at = match (message["top"].as_bool(), message["x"].as_f64(), message["y"].as_f64()) {
            (Some(true), Some(x), Some(y)) => Some((x as f32, y as f32)),
            _ => None,
        };
        Intent::Plain(at)
    }
}
/// Le script qui dit où l'on en est dans la page (défilement, instant de la
/// vidéo), pour la reprendre ailleurs : voir `position.js`.
const POSITION_SCRIPT: &str = include_str!("position.js");

pub enum Cmd {
    /// La fenêtre de l'interface existe : y glisser le cadre de page.
    Attach { parent: isize },
    /// Où est le cadre dans la fenêtre (pixels physiques).
    Place { rect: FrameRect },
    /// Ce qu'on en montre : à droite de `left`, sous `top`, moins `cutout`.
    Clip { left: i32, top: i32, cutout: Option<Cutout> },
    /// Une seconde découpe du cadre, à part (la carte du tour).
    Extra { cutout: Option<Cutout> },
    FrameVisible { visible: bool },
    Create { id: TabId, url: String },
    /// Créer la page `id` pour la fenêtre `window` qu'une page a demandée
    /// ([`Event::NewTab`], [`Event::Glance`]) : le moteur l'y ouvre lui-même.
    /// `url` ne sert que s'il n'y arrive pas.
    Adopt { id: TabId, url: String, window: WindowId },
    Close { id: TabId },
    /// La seule page à montrer (ou aucune).
    Show { id: Option<TabId> },
    Navigate { id: TabId, url: String },
    Back { id: TabId },
    Forward { id: TabId },
    Reload { id: TabId, hard: bool },
    Focus { id: TabId },
    /// Fait sortir la page de son plein écran (vidéo, visionneuse).
    ExitFullscreen { id: TabId },
    DevTools { id: TabId },
    /// Met en pause une page qu'on ne regarde plus, pour rendre sa mémoire.
    /// Sans effet sur la page montrée, ni sur une page qu'on écoute.
    Sleep { id: TabId },
    /// Le dossier des extensions a changé : relire ce que le profil a chargé.
    SyncExtensions,
    /// Active ou désactive une extension du profil.
    ExtensionEnable { id: String, on: bool },
    /// Retire une extension du profil (son dossier est à supprimer à part).
    ExtensionRemove { id: String },
    /// Règle le bloqueur : son niveau (2 standard, 3 maximal) et des listes
    /// à ajouter aux siennes.
    ConfigureBlocker { level: u8, lists: Vec<String> },
    /// Pose ou retire le script anti-pub de Twitch sur toutes les pages ;
    /// il joue au prochain chargement d'une page Twitch.
    SetTwitchAdBlock(bool),
    /// Efface ce qu'on a choisi (cookies et données des sites, cache, mots de
    /// passe), depuis `since` (secondes Unix) ou depuis toujours. La fin revient
    /// par [`Event::Cleared`].
    ClearData { cookies: bool, cache: bool, passwords: bool, since: Option<u64> },
    /// Cherche dans la page : `step` 0 = nouvelle recherche, 1 = suivant,
    /// -1 = précédent. Le résultat revient par [`Event::Found`].
    Find { id: TabId, text: String, step: i8 },
    /// Termine la recherche dans la page (retire la mise en évidence).
    FindStop { id: TabId },
    /// Règle le zoom d'une page (1.0 = 100 %).
    Zoom { id: TabId, factor: f64 },
    /// Ouvre la fenêtre d'impression du moteur.
    Print { id: TabId },
    /// Ouvre (ou ferme) le mode lecture de la page ; `probe` : noter ce que la
    /// copie propre contient (essais).
    Reader { id: TabId, dark: bool, french: bool, probe: bool },
    /// Le texte affiché, pour l'index local (réponse : `Event::PageText`).
    PageText { id: TabId },
    /// Demande à la page sa description et le début de son texte (rangement des onglets).
    Describe { id: TabId },
    /// Relit les autorisations de sites qui ne sont pas « demander ».
    ListPermissions,
    /// Règle une autorisation (`None` : la remettre à « demander »), puis relit la liste.
    SetPermission { origin: String, kind: i32, allow: Option<bool> },
    /// Appuie sur un bouton du lecteur de la page (`toggle`, `next`, `previous`).
    Media { id: TabId, action: &'static str },
    /// Remet la page où un autre appareil en était : la part déjà défilée
    /// (0 à 1) et l'instant de la vidéo en secondes (négatif : aucun).
    Restore { id: TabId, scroll: f64, time: f64 },
    /// Coupe ou remet le son d'une page.
    Mute { id: TabId, on: bool },
    /// La protection contre le pistage : stricte, ou équilibrée (le réglage
    /// d'origine). Une fenêtre privée reste stricte quoi qu'on demande.
    TrackingPrevention { strict: bool },
    /// Photographie une page (JPEG), rendue par [`Event::Snapshot`].
    Snapshot { id: TabId },
    /// La même photographie, pour les miniatures, rendue par [`Event::Thumbnail`].
    /// Vide si la page n'est pas à l'écran : jamais de quoi en réveiller une.
    Thumbnail { id: TabId },
    /// L'aperçu flottant : cette page seule est montrée, dans ce rectangle
    /// arrondi du cadre (pixels du cadre, puis le rayon), à la place de la
    /// page courante. `None` : retour à la page de [`Cmd::Show`].
    Overlay { page: Option<(TabId, FrameRect, i32)> },
    /// Deux pages côte à côte : la page de [`Cmd::Show`] dans le premier
    /// rectangle, la compagne (son identifiant, puis son rectangle) dans le
    /// second, en pixels du cadre. `None` : une seule page.
    Split { pages: Option<(TabId, FrameRect, FrameRect)> },
    /// Suspend, reprend ou abandonne un téléchargement en cours.
    DownloadPause { id: DownloadId },
    DownloadResume { id: DownloadId },
    DownloadCancel { id: DownloadId },
    /// Redemande où en est chaque téléchargement : WebView2 ne prévient pas
    /// toujours de la fin d'un fichier (un programme, par exemple).
    DownloadsPoll,
    /// Les retouches : voir `engine/tweaks.rs`.
    Tweaks(tweaks::TweakCmd),
    /// Une question posée à une page par le protocole DevTools.
    Devtools(devtools::Call),
    /// La page dont la vidéo flotte : elle garde sa mémoire.
    FloatingVideo { id: Option<TabId> },
}

/// Où en est un téléchargement, vu du moteur.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DownloadPhase {
    Running,
    Paused,
    Done,
    Cancelled,
    Failed,
}

/// Une extension chargée dans le profil.
#[derive(Clone)]
pub struct ExtensionState {
    pub id: String,
    pub name: String,
    pub enabled: bool,
}

pub enum Event {
    /// La page est dans le cadre et montrée : on peut la découvrir.
    Visible { id: TabId },
    Title { id: TabId, title: String },
    Described { id: TabId, text: String },
    Url { id: TabId, url: String },
    /// Le texte de la page, en JSON (`null` : page à ne pas garder).
    PageText { id: TabId, json: String },
    Loading { id: TabId, loading: bool },
    History { id: TabId, back: bool, forward: bool },
    Favicon { id: TabId, png: Vec<u8> },
    /// La page demande une nouvelle fenêtre « à côté » (clic du milieu,
    /// Ctrl+clic, menu contextuel) : ce sera un onglet, derrière.
    /// À chaque `window` doit répondre un [`Cmd::Adopt`] : la page attend.
    NewTab { url: String, window: WindowId },
    /// La page `source` demande une nouvelle fenêtre après un clic ordinaire
    /// (lien `target=_blank`, `window.open`) : ce sera un aperçu flottant.
    /// `at` : l'endroit du clic dans la page, quand on le connaît.
    Glance { source: TabId, url: String, window: WindowId, at: Option<(f32, f32)> },
    /// Un clic, dans une autre page, vient de charger quelque chose dans la page
    /// cachée `id` : un site réutilise la fenêtre qu'il avait ouverte.
    Reused { id: TabId },
    /// L'utilisateur a cliqué dans la page, ou y a appuyé sur Entrée.
    /// (`IsUserInitiated` ne le dit pas : vrai aussi pour les adresses que
    /// Vela ouvre elle-même.)
    Steered { id: TabId },
    /// La photographie demandée par [`Cmd::Snapshot`] (vide si elle a échoué).
    Snapshot { id: TabId, jpeg: Vec<u8> },
    /// La photographie demandée par [`Cmd::Thumbnail`] (vide si elle a échoué).
    Thumbnail { id: TabId, jpeg: Vec<u8> },
    /// Échap tapé dans la page de l'aperçu flottant.
    Escape { id: TabId },
    /// La page s'est fermée elle-même.
    Closed { id: TabId },
    /// Un raccourci de Vela tapé alors que le focus était dans la page.
    Command(Command),
    /// La page a pris le focus (un clic dedans).
    PageFocused { id: TabId },
    /// Une page entre en plein écran (vidéo, visionneuse) ou en sort.
    Fullscreen { id: TabId, on: bool },
    /// Les extensions du profil et leur état, après chaque changement.
    Extensions(Vec<ExtensionState>),
    /// Une page est arrivée à l'adresse de retour d'une connexion au compte.
    SignedIn { id: TabId, url: String },
    /// Ce que la page joue, d'après son script (`media.js`).
    Media { id: TabId, playing: bool, title: String, artist: String, next: bool, previous: bool },
    /// Un téléchargement commence : d'où il vient, où il s'écrit, sa taille si
    /// le serveur la donne.
    DownloadStarted { id: DownloadId, url: String, path: String, total: Option<u64> },
    /// Il avance ou change d'état.
    DownloadProgress { id: DownloadId, received: u64, total: Option<u64>, phase: DownloadPhase },
    /// Où l'on en est dans la page : la part déjà défilée (0 à 1) et, s'il y
    /// a une vidéo, son instant en secondes.
    Position { id: TabId, scroll: f64, time: Option<f64> },
    /// Quelque chose a été écrit dans la page (un champ de saisie).
    Dirty { id: TabId },
    /// Le résultat de la recherche dans la page : la correspondance courante
    /// (à partir de 1, 0 s'il n'y en a pas) et leur nombre ; `total` négatif :
    /// le moteur ne sait pas chercher.
    Found { id: TabId, active: i32, total: i32 },
    /// Le zoom de la page a changé (par nous, ou par la molette).
    Zoom { id: TabId, factor: f64 },
    /// L'effacement demandé par `ClearData` est fini (`ok` faux : il a échoué).
    Cleared { ok: bool },
    /// Les autorisations de sites changées (réponse à `ListPermissions`).
    Permissions(Vec<SitePermission>),
    /// Le moteur est mort et redémarre : plus aucune page n'existe, celles
    /// qu'on regarde sont à redemander.
    Lost,
    /// Le moteur ne démarre pas, malgré plusieurs essais (WebView2 absent ou
    /// abîmé) : aucune page ne peut s'ouvrir.
    NotStarting,
    /// Ce que le script des retouches de cette page avait à dire.
    Tweak { id: TabId, payload: String },
}

/// Une autorisation donnée ou refusée à un site : son origine, ce qu'elle
/// couvre (`kind`, une valeur du moteur) et si elle est accordée.
#[derive(Clone, Debug)]
pub struct SitePermission {
    pub origin: String,
    pub kind: i32,
    pub allowed: bool,
}

pub struct Engine {
    commands: mpsc::Sender<Cmd>,
    thread: u32,
}

impl Drop for Engine {
    /// La fenêtre qui le portait est fermée : le fil du moteur ferme ses pages
    /// et s'arrête (pour une fenêtre privée, il efface aussi son profil).
    fn drop(&mut self) {
        unsafe {
            let _ = PostThreadMessageW(self.thread, WM_QUIT, WPARAM(0), LPARAM(0));
        }
    }
}

impl Engine {
    /// `private` : navigation privée (InPrivate). Le profil est alors un
    /// dossier temporaire, effacé quand le moteur s'arrête.
    pub fn start(profile: PathBuf, arguments: Vec<String>, private: bool) -> (Self, UnboundedReceiver<Event>) {
        let (commands, inbox) = mpsc::channel();
        let (events, outbox) = unbounded();
        let (ready, thread) = mpsc::channel();
        if private {
            PRIVATE_CLEANUPS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
        std::thread::Builder::new()
            .name("moteur".into())
            .spawn(move || run(inbox, events, profile, arguments, private, ready))
            .expect("fil du moteur");
        let thread = thread.recv().expect("le moteur n'a pas démarré");
        (Self { commands, thread }, outbox)
    }

    pub fn send(&self, command: Cmd) {
        if self.commands.send(command).is_ok() {
            unsafe {
                let _ = PostThreadMessageW(self.thread, WM_COMMANDS, WPARAM(0), LPARAM(0));
            }
        }
    }
}

struct Tab {
    controller: ICoreWebView2Controller,
    webview: ICoreWebView2,
}

/// Une fenêtre demandée par une page, que le moteur tient en attente. Il
/// l'ouvre lui-même dans la page qu'on lui donne : ce qu'un formulaire envoie
/// (POST), la page d'où l'on vient et `window.opener` y sont. Rouvrir la seule
/// adresse les perdait. Quoi qu'il arrive, la page qui attend est libérée.
struct Opening {
    arguments: ICoreWebView2NewWindowRequestedEventArgs,
    deferral: ICoreWebView2Deferral,
}

impl Drop for Opening {
    fn drop(&mut self) {
        let _ = unsafe { self.deferral.Complete() };
    }
}

/// Ce qui se dit au journal d'une page qui se charge de nouveau : un
/// rechargement, ou la même adresse ouverte encore. Rien pour une autre page.
fn loads_again(reload: bool, here: &str, there: &str) -> Option<&'static str> {
    let page = |url: &str| url.split('#').next().unwrap_or_default().to_owned();
    if reload {
        return Some("se recharge");
    }
    (!here.is_empty() && page(here) == page(there)).then_some("ouvre encore la même adresse")
}

/// Une page demandée au moteur et pas encore là.
struct Pending {
    /// Quelle demande : une réponse à une demande remplacée ou annulée est jetée.
    serial: u32,
    /// Où aller, à jour si l'adresse a changé entre-temps.
    url: String,
    tries: u8,
    failed: bool,
    /// La fenêtre demandée qui s'ouvrira dans cette page.
    opening: Option<Opening>,
}

struct State {
    events: UnboundedSender<Event>,
    environment: RefCell<Option<ICoreWebView2Environment>>,
    arguments: Vec<String>,
    /// Le combien-tième moteur depuis l'ouverture : les pages d'un moteur mort
    /// n'ont plus rien à dire.
    generation: Cell<u32>,
    /// Les derniers redémarrages, pour les espacer s'ils s'enchaînent.
    restarts: RefCell<Vec<Instant>>,
    /// L'échec du démarrage a déjà été dit (une fois par panne).
    told: Cell<bool>,
    /// Les pages demandées et pas encore créées.
    pending: RefCell<HashMap<TabId, Pending>>,
    /// Les fenêtres demandées par des pages, avant que l'interface leur donne
    /// un onglet ou un aperçu.
    openings: RefCell<HashMap<WindowId, Opening>>,
    next_window: Cell<WindowId>,
    /// Les pages ouvertes par une autre, qui peut encore les réutiliser. Vrai
    /// une fois leur première adresse chargée.
    adopted: RefCell<HashMap<TabId, bool>>,
    next_serial: Cell<u32>,
    /// Les pages dont le processus est mort, à recharger quand on les montre,
    /// et l'heure du dernier rechargement de chacune.
    crashed: RefCell<HashSet<TabId>>,
    recovered: RefCell<HashMap<TabId, Instant>>,
    /// Combien de rechargements déjà notés au journal (`RELOADS_NOTED` au plus).
    reloads: Cell<u32>,
    tabs: RefCell<HashMap<TabId, Tab>>,
    /// Les pages qui ont commencé à dessiner : tant qu'une page n'a rien
    /// peint, son cadre natif est vide (noir, ou transparent) et le décor de
    /// la fenêtre reste à sa place.
    painted: RefCell<HashSet<TabId>>,
    /// Les pages dont la recherche est déjà branchée sur ses événements.
    finding: RefCell<HashSet<TabId>>,
    /// Les téléchargements en cours, pour les suspendre ou les annuler.
    downloads: RefCell<HashMap<DownloadId, ICoreWebView2DownloadOperation>>,
    /// De quelle page vient chaque téléchargement en cours.
    download_tabs: RefCell<HashMap<DownloadId, TabId>>,
    /// Les pages fermées pendant qu'un de leurs fichiers arrivait encore :
    /// WebView2 arrête un téléchargement dont la page disparaît. Elles restent
    /// donc en coulisse, cachées et muettes, jusqu'au dernier octet.
    lingering: RefCell<HashMap<TabId, Tab>>,
    /// Les téléchargements que WebView2 dit en cours mais qui n'avancent plus :
    /// à combien d'octets, et depuis combien de passages (`settle_downloads`).
    settled: RefCell<HashMap<DownloadId, (i64, u8)>>,
    /// Combien d'essais pour chaque téléchargement en cours : seul le dernier
    /// a encore la parole.
    attempts: RefCell<HashMap<DownloadId, u32>>,
    next_download: Cell<DownloadId>,
    /// Le cadre de page. Il appartient à ce fil : WebView2 exige que le
    /// parent d'une page soit du même fil qu'elle.
    frame: PageFrame,
    attached: Cell<bool>,
    profile: PathBuf,
    /// Le profil du moteur, par lequel on charge les extensions.
    extensions: RefCell<Option<ICoreWebView2Profile7>>,
    extension_tries: Cell<u32>,
    thread: u32,
    /// L'identifiant du bloqueur une fois chargé, et le réglage demandé.
    blocker: RefCell<Option<String>>,
    blocker_config: RefCell<Option<(u8, Vec<String>)>>,
    /// Le script anti-pub de Twitch est-il voulu, et son identifiant par page.
    twitch_ads: Cell<bool>,
    twitch_scripts: RefCell<HashMap<TabId, String>>,
    /// La page cachée qui sert à régler le bloqueur, le temps de le faire.
    service: RefCell<Option<ICoreWebView2Controller>>,
    size: Cell<(i32, i32)>,
    shown: Cell<Option<TabId>>,
    /// L'aperçu flottant, quand il y en a un : sa page, son rectangle dans le
    /// cadre et son rayon. Il est alors seul montré.
    overlay: Cell<Option<(TabId, FrameRect, i32)>>,
    /// La page qu'on photographie pour sa miniature, et depuis quand.
    posing: Cell<Option<(TabId, Instant)>>,
    /// L'affichage double : la page compagne, puis les rectangles de la page
    /// montrée et de la compagne dans le cadre.
    split: Cell<Option<(TabId, FrameRect, FrameRect)>>,
    /// Navigation privée : pages InPrivate, bloqueur de publicité seul, pas de mots de passe.
    private: bool,
    /// La protection stricte contre le pistage, demandée dans les réglages.
    strict_tracking: Cell<bool>,
    /// Les retouches : le script posé dans les pages, le sombre forcé.
    tweaks: Rc<tweaks::Injector>,
}

fn run(
    inbox: mpsc::Receiver<Cmd>,
    events: UnboundedSender<Event>,
    profile: PathBuf,
    arguments: Vec<String>,
    private: bool,
    ready: mpsc::Sender<u32>,
) {
    let mut message = MSG::default();
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        // Crée la file de messages du fil, sans quoi PostThreadMessage échoue.
        let _ = PeekMessageW(&mut message, None, WM_USER, WM_USER, PM_NOREMOVE);
        let _ = ready.send(GetCurrentThreadId());
    }
    let profile_dir = profile.clone();
    let state = Rc::new(State {
        tweaks: tweaks::Injector::new(events.clone()),
        events,
        environment: RefCell::new(None),
        arguments,
        generation: Cell::new(0),
        restarts: RefCell::new(Vec::new()),
        told: Cell::new(false),
        pending: RefCell::new(HashMap::new()),
        openings: RefCell::new(HashMap::new()),
        next_window: Cell::new(0),
        adopted: RefCell::new(HashMap::new()),
        next_serial: Cell::new(0),
        crashed: RefCell::new(HashSet::new()),
        recovered: RefCell::new(HashMap::new()),
        reloads: Cell::new(0),
        tabs: RefCell::new(HashMap::new()),
        painted: RefCell::new(HashSet::new()),
        finding: RefCell::new(HashSet::new()),
        downloads: RefCell::new(HashMap::new()),
        download_tabs: RefCell::new(HashMap::new()),
        lingering: RefCell::new(HashMap::new()),
        settled: RefCell::new(HashMap::new()),
        attempts: RefCell::new(HashMap::new()),
        // Partir de l'heure : un numéro ne revient pas d'un lancement à l'autre,
        // la liste gardée sur le disque peut donc s'en servir.
        next_download: Cell::new(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(1, |elapsed| elapsed.as_millis() as u64),
        ),
        frame: PageFrame::detached(),
        attached: Cell::new(false),
        profile: profile.clone(),
        extensions: RefCell::new(None),
        extension_tries: Cell::new(0),
        thread: unsafe { GetCurrentThreadId() },
        blocker: RefCell::new(None),
        blocker_config: RefCell::new(None),
        // (lu tout de suite : la première page rouverte se charge avant que
        // le navigateur n'envoie ses réglages)
        twitch_ads: Cell::new(crate::settings::Settings::load().block_twitch_ads),
        twitch_scripts: RefCell::new(HashMap::new()),
        service: RefCell::new(None),
        size: Cell::new((0, 0)),
        shown: Cell::new(None),
        overlay: Cell::new(None),
        posing: Cell::new(None),
        split: Cell::new(None),
        private,
        strict_tracking: Cell::new(false),
    });
    state.clone().start();
    unsafe {
        while GetMessageW(&mut message, None, 0, 0).0 > 0 {
            if message.hwnd.0.is_null() && message.message == WM_COMMANDS {
                while let Ok(command) = inbox.try_recv() {
                    state.clone().handle(command);
                }
            } else if message.hwnd.0.is_null() && message.message == WM_EXTENSIONS {
                state.clone().sync_extensions();
            } else if message.hwnd.0.is_null() && message.message == WM_SERVICE_DONE {
                let service = state.service.borrow_mut().take();
                if let Some(service) = service {
                    let _ = service.Close();
                }
            } else if message.hwnd.0.is_null() && message.message == WM_ENGINE_LOST {
                state.lose();
            } else if message.hwnd.0.is_null() && message.message == WM_ENGINE_START {
                state.clone().start();
            } else if message.hwnd.0.is_null() && message.message == WM_CREATE_AGAIN {
                state.clone().create_again();
            } else if message.hwnd.0.is_null() && message.message == WM_RECOVER {
                state.recover();
            } else {
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
        // La fenêtre est fermée : on ferme les pages et on lâche
        // l'environnement, pour que le moteur libère son dossier.
        let tabs = state.tabs.take();
        for (_, tab) in tabs {
            let _ = tab.controller.Close();
        }
        if let Some(service) = state.service.borrow_mut().take() {
            let _ = service.Close();
        }
        *state.extensions.borrow_mut() = None;
        *state.environment.borrow_mut() = None;
    }
    if private {
        // Le profil privé ne survit pas à la fenêtre. Le moteur met un peu de
        // temps à lâcher ses fichiers : on réessaie ; sinon, le prochain
        // démarrage de Vela balaie les restes (`purge_private_profiles`).
        for _ in 0..40 {
            if std::fs::remove_dir_all(&profile_dir).is_ok() || !profile_dir.exists() {
                break;
            }
            std::thread::sleep(Duration::from_millis(500));
        }
        PRIVATE_CLEANUPS.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
    }
}

/// Les fenêtres privées dont le profil n'est pas encore effacé.
static PRIVATE_CLEANUPS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// À l'arrêt de Vela : laisse aux fenêtres privées le temps d'effacer leur
/// profil (sinon la dernière, fermée avec l'application, laisserait le sien).
pub fn wait_private_cleanup() {
    for _ in 0..80 {
        if PRIVATE_CLEANUPS.load(std::sync::atomic::Ordering::SeqCst) == 0 {
            return;
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}

/// Le dossier du profil d'une fenêtre privée : unique par fenêtre, dans le
/// dossier temporaire (jamais dans les données de Vela).
pub fn private_profile_dir() -> PathBuf {
    static COUNT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let number = COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    std::env::temp_dir().join(format!("vela-private-{}-{number}", std::process::id()))
}

/// Efface les profils privés laissés par un Vela fermé de force.
pub fn purge_private_profiles() {
    let Ok(entries) = std::fs::read_dir(std::env::temp_dir()) else { return };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        let Some(rest) = name.strip_prefix("vela-private-") else { continue };
        // Le processus qui l'a créé tourne-t-il encore ? Alors on n'y touche pas.
        let pid = rest.split('-').next().and_then(|pid| pid.parse::<u32>().ok());
        if pid == Some(std::process::id()) || pid.is_some_and(process_alive) {
            continue;
        }
        let _ = std::fs::remove_dir_all(entry.path());
    }
}

fn process_alive(pid: u32) -> bool {
    use windows::Win32::{
        Foundation::CloseHandle,
        System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION},
    };
    unsafe {
        match OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
            Ok(handle) => {
                let _ = CloseHandle(handle);
                true
            }
            Err(_) => false,
        }
    }
}

/// Une page a-t-elle le droit de demander une autorisation (caméra, micro,
/// position…) ? Seulement une page chiffrée, locale, ou un fichier.
fn may_ask_permission(origin: &str) -> bool {
    let lower = origin.to_ascii_lowercase();
    let host = crate::store::host_of(&lower);
    let name = host.rsplit_once(':').map_or(host, |(name, port)| if port.bytes().all(|b| b.is_ascii_digit()) { name } else { host });
    lower.starts_with("https://")
        || lower.starts_with("file:///")
        || lower.starts_with("chrome-extension://")
        || (lower.starts_with("http://") && (name == "localhost" || name == "127.0.0.1" || name == "[::1]" || name.ends_with(".localhost")))
}

fn pwstr(read: impl FnOnce(*mut PWSTR) -> windows::core::Result<()>) -> String {
    let mut value = PWSTR::null();
    if read(&mut value).is_ok() && !value.is_null() {
        take_pwstr(value)
    } else {
        String::new()
    }
}

impl State {
    fn emit(&self, event: Event) {
        let _ = self.events.unbounded_send(event);
    }

    /// Envoie un message à la boucle de ce fil, tout de suite ou plus tard.
    /// Rien de ce qui détruit une page ne se fait depuis un rappel du moteur.
    fn post(&self, message: u32, after: Duration) {
        let thread = self.thread;
        let send = move || unsafe {
            let _ = PostThreadMessageW(thread, message, WPARAM(0), LPARAM(0));
        };
        if after.is_zero() {
            send();
        } else {
            std::thread::spawn(move || {
                std::thread::sleep(after);
                send();
            });
        }
    }

    /// Démarre le moteur, ou le redémarre après sa mort.
    fn start(self: Rc<Self>) {
        if self.environment.borrow().is_some() {
            return;
        }
        if let Err(error) = self.clone().create_environment() {
            self.start_failed(&error);
        }
    }

    /// Le moteur n'a pas démarré. Plusieurs fois de suite, ce n'est plus un
    /// hasard : on le dit, tout en continuant d'essayer.
    fn start_failed(&self, error: &windows::core::Error) {
        mark(&format!("ECHEC environnement WebView2 : {error}"));
        self.start_later();
        if self.restarts.borrow().len() >= 4 && !self.told.replace(true) {
            self.emit(Event::NotStarting);
        }
    }

    /// Redémarre un peu plus tard : vite d'abord, puis de moins en moins.
    fn start_later(&self) {
        let recent = {
            let mut restarts = self.restarts.borrow_mut();
            restarts.retain(|at| at.elapsed() < Duration::from_secs(120));
            restarts.push(Instant::now());
            restarts.len() as u32
        };
        self.post(WM_ENGINE_START, Duration::from_millis(250 * (1 << recent.min(7)) / 2));
    }

    /// Le processus principal du moteur est mort (plantage, arrêt forcé par
    /// Windows) : toutes les pages sont vides, et le resteraient. On lâche
    /// tout, on prévient l'interface et on relance.
    fn lose(&self) {
        // (chaque page annonce la même mort : une seule compte)
        if self.environment.borrow_mut().take().is_none() {
            return;
        }
        mark("moteur : perdu, on le relance");
        self.generation.set(self.generation.get() + 1);
        let tabs: Vec<Tab> = self.tabs.borrow_mut().drain().map(|(_, tab)| tab).collect();
        let lingering: Vec<Tab> = self.lingering.borrow_mut().drain().map(|(_, tab)| tab).collect();
        let service = self.service.borrow_mut().take();
        for controller in tabs.iter().chain(&lingering).map(|tab| &tab.controller).chain(&service) {
            let _ = unsafe { controller.Close() };
        }
        // (sortis des listes avant d'être libérés, ce qui peut rappeler Vela)
        let abandoned = (self.pending.take(), self.openings.take());
        drop(abandoned);
        self.adopted.borrow_mut().clear();
        self.painted.borrow_mut().clear();
        self.crashed.borrow_mut().clear();
        self.recovered.borrow_mut().clear();
        *self.extensions.borrow_mut() = None;
        self.extension_tries.set(0);
        if self.overlay.take().is_some() {
            self.frame.set_only(None);
        }
        let downloads: Vec<DownloadId> = self.downloads.borrow().keys().copied().collect();
        for id in downloads {
            self.finish_download(id, DownloadPhase::Failed);
            self.emit(Event::DownloadProgress { id, received: 0, total: None, phase: DownloadPhase::Failed });
        }
        self.emit(Event::Lost);
        self.start_later();
    }

    /// Recharge la page montrée si son processus est mort. Les pages cachées
    /// attendent qu'on les regarde.
    fn recover(&self) {
        let companion = self.pair().map(|(id, ..)| id);
        if let Some(id) = companion {
            self.recover_page(id);
        }
        let Some(id) = self.overlay.get().map(|(page, ..)| page).or(self.shown.get()) else { return };
        self.recover_page(id);
    }

    fn recover_page(&self, id: TabId) {
        if !self.crashed.borrow().contains(&id) {
            return;
        }
        if self.recovered.borrow().get(&id).is_some_and(|last| last.elapsed() < CRASH_LOOP) {
            // (y revenir plus tard la rechargera)
            mark(&format!("moteur : page {id} meurt en boucle, laissée en erreur"));
            return;
        }
        self.crashed.borrow_mut().remove(&id);
        self.recovered.borrow_mut().insert(id, Instant::now());
        mark(&format!("moteur : page {id} rechargée"));
        self.with(id, |tab| unsafe {
            let _ = tab.webview.Reload();
        });
    }

    fn create_environment(self: Rc<Self>) -> windows::core::Result<()> {
        let options = CoreWebView2EnvironmentOptions::default();
        unsafe {
            options.set_additional_browser_arguments(self.arguments.join(" "));
            // Pour le bloqueur de publicité (uBlock Origin Lite), chargé aussi
            // en navigation privée (seul, sans les autres extensions).
            options.set_are_browser_extensions_enabled(true);
            // La protection contre le pistage du moteur (son niveau est réglé
            // sur le profil, voir `apply_tracking`).
            options.set_enable_tracking_prevention(true);
            // Les rapports de plantage du moteur restent sur cet ordinateur,
            // dans le dossier du profil : rien n'est envoyé à Microsoft.
            options.set_is_custom_crash_reporting_enabled(true);
        }
        let options: ICoreWebView2EnvironmentOptions = options.into();
        let state = self.clone();
        let handler = CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(
            move |result, environment| {
                let environment = match result.and(environment.ok_or(windows::core::Error::from(E_POINTER))) {
                    Ok(environment) => environment,
                    Err(error) => {
                        state.start_failed(&error);
                        return Ok(());
                    }
                };
                mark("moteur : environnement prêt");
                *state.environment.borrow_mut() = Some(environment);
                state.told.set(false);
                let waiting: Vec<TabId> = state.pending.borrow().keys().copied().collect();
                for id in waiting {
                    state.clone().request(id);
                }
                Ok(())
            },
        ));
        let user_data = HSTRING::from(self.profile.as_os_str());
        unsafe {
            CreateCoreWebView2EnvironmentWithOptions(PCWSTR::null(), &user_data, &options, &handler)
        }
    }

    fn handle(self: Rc<Self>, command: Cmd) {
        match command {
            Cmd::Create { id, url } => self.create(id, url, None),
            Cmd::Adopt { id, url, window } => {
                let opening = self.openings.borrow_mut().remove(&window);
                self.create(id, url, opening);
            }
            Cmd::Tweaks(command) => self.tweaks.command(command, &self),
            Cmd::Attach { parent } => {
                self.frame.attach(parent);
                self.attached.set(true);
                for tab in self.tabs.borrow().values() {
                    unsafe {
                        let _ = tab.controller.NotifyParentWindowPositionChanged();
                    }
                }
                self.apply();
            }
            Cmd::Place { rect } => {
                if self.frame.place(rect) {
                    self.size.set((rect.width, rect.height));
                    self.apply();
                }
            }
            Cmd::Clip { left, top, cutout } => self.frame.set_clip(left, top, cutout),
            Cmd::Extra { cutout } => self.frame.set_extra(cutout),
            Cmd::FrameVisible { visible } => self.frame.set_visible(visible),
            Cmd::Show { id } => {
                self.shown.set(id);
                self.apply();
                self.set_memory_levels();
                self.recover();
            }
            Cmd::Sleep { id } => {
                if self.shown.get() != Some(id) && self.pair().map(|(other, ..)| other) != Some(id) {
                    self.with(id, |tab| unsafe {
                        let mut playing = BOOL(0);
                        if let Ok(webview) = tab.webview.cast::<ICoreWebView2_8>() {
                            let _ = webview.IsDocumentPlayingAudio(&mut playing);
                        }
                        if playing.as_bool() {
                            return;
                        }
                        if let Ok(webview) = tab.webview.cast::<ICoreWebView2_3>() {
                            let _ = webview.TrySuspend(&TrySuspendCompletedHandler::create(Box::new(move |_, done| {
                                mark(&format!("moteur : page {id} en veille ({done})"));
                                Ok(())
                            })));
                        }
                    });
                }
            }
            Cmd::Overlay { page } => {
                self.overlay.set(page);
                self.frame.set_only(page.map(|(_, rect, radius)| [rect.x, rect.y, rect.width, rect.height, radius]));
                self.apply();
                self.set_memory_levels();
            }
            Cmd::Split { pages } => {
                self.split.set(pages);
                self.apply();
                self.set_memory_levels();
                self.recover();
            }
            Cmd::Snapshot { id } => self.snapshot(id, |id, jpeg| Event::Snapshot { id, jpeg }),
            Cmd::Thumbnail { id } => {
                let answer = |id, jpeg| Event::Thumbnail { id, jpeg };
                if self.shown.get() == Some(id) && self.attached.get() && self.painted.borrow().contains(&id) {
                    self.posing.set(Some((id, Instant::now())));
                    self.snapshot(id, answer);
                } else {
                    self.emit(answer(id, Vec::new()));
                    // (une page quittée posait encore, en vain : on la range)
                    if self.posing.take().is_some() {
                        self.apply();
                    }
                }
            }
            Cmd::Devtools(call) => self.devtools(call),
            Cmd::FloatingVideo { id } => self.set_floating(id),
            Cmd::Close { id } => {
                if self.overlay.get().is_some_and(|(page, ..)| page == id) {
                    self.overlay.set(None);
                    self.frame.set_only(None);
                    self.apply();
                }
                self.painted.borrow_mut().remove(&id);
                self.crashed.borrow_mut().remove(&id);
                self.recovered.borrow_mut().remove(&id);
                // (pas encore créée : elle sera jetée en arrivant)
                let abandoned = self.pending.borrow_mut().remove(&id);
                drop(abandoned);
                self.adopted.borrow_mut().remove(&id);
                self.twitch_scripts.borrow_mut().remove(&id);
                // (sorti de la liste avant `Close`, qui peut rappeler Vela)
                let closed = self.tabs.borrow_mut().remove(&id);
                if let Some(tab) = closed {
                    if self.download_tabs.borrow().values().any(|tab| *tab == id) {
                        unsafe {
                            let _ = tab.controller.SetIsVisible(false);
                            if let Ok(webview) = tab.webview.cast::<ICoreWebView2_8>() {
                                let _ = webview.SetIsMuted(true);
                            }
                        }
                        self.lingering.borrow_mut().insert(id, tab);
                    } else {
                        unsafe {
                            let _ = tab.controller.Close();
                        }
                    }
                }
            }
            Cmd::Navigate { id, url } => {
                let waiting = self.pending.borrow_mut().get_mut(&id).map(|pending| {
                    pending.url = url.clone();
                    pending.opening.take()
                });
                if waiting.is_none() {
                    self.with(id, |tab| self.navigate(id, &tab.webview, &url));
                }
            }
            Cmd::Back { id } => self.with(id, |tab| unsafe {
                let _ = tab.webview.GoBack();
            }),
            Cmd::Forward { id } => self.with(id, |tab| unsafe {
                let _ = tab.webview.GoForward();
            }),
            Cmd::Reload { id, hard } => self.with(id, |tab| unsafe {
                mark(&format!("moteur : page {id}, rechargement demandé dans Vela"));
                if hard {
                    // Le rechargement sans cache passe par le protocole DevTools.
                    let _ = tab.webview.CallDevToolsProtocolMethod(
                        &HSTRING::from("Page.reload"),
                        &HSTRING::from(r#"{"ignoreCache":true}"#),
                        None,
                    );
                } else {
                    let _ = tab.webview.Reload();
                }
            }),
            Cmd::Focus { id } => self.with(id, |tab| unsafe {
                let _ = tab
                    .controller
                    .MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC);
            }),
            Cmd::ExitFullscreen { id } => self.with(id, |tab| unsafe {
                let script = "document.fullscreenElement && document.exitFullscreen()";
                let _ = tab.webview.ExecuteScript(&HSTRING::from(script), None);
            }),
            Cmd::DevTools { id } => self.with(id, |tab| unsafe {
                let _ = tab.webview.OpenDevToolsWindow();
            }),
            Cmd::TrackingPrevention { strict } => {
                self.strict_tracking.set(strict);
                // (le profil est commun à toutes les pages : une suffit)
                if let Some(tab) = self.tabs.borrow().values().next() {
                    self.apply_tracking(&tab.webview);
                }
            }
            Cmd::SyncExtensions => {
                self.extension_tries.set(0);
                self.sync_extensions();
            }
            Cmd::ExtensionEnable { id, on } => self.clone().with_extension(id.clone(), move |state, extension| {
                let handler = BrowserExtensionEnableCompletedHandler::create(Box::new(move |result| {
                    mark(&format!("extension {id} : {} ({result:?})", if on { "activée" } else { "désactivée" }));
                    state.publish_extensions();
                    Ok(())
                }));
                if let Err(error) = unsafe { extension.Enable(on, &handler) } {
                    mark(&format!("ECHEC activation d'extension : {error}"));
                }
            }),
            Cmd::ExtensionRemove { id } => self.clone().with_extension(id.clone(), move |state, extension| {
                // Le moteur ouvre parfois la « page d'adieu » de l'extension dans
                // une fenêtre à lui, hors de Vela : on la referme aussitôt.
                let mut process = 0u32;
                if let Some(tab) = state.tabs.borrow().values().next() {
                    let _ = unsafe { tab.webview.BrowserProcessId(&mut process) };
                }
                if process != 0 {
                    close_stray_windows(process);
                }
                let handler = BrowserExtensionRemoveCompletedHandler::create(Box::new(move |result| {
                    mark(&format!("extension {id} : retirée ({result:?})"));
                    // Sans cette ligne, le registre la ferait recharger au prochain démarrage.
                    forget_in_ledger(&state.profile.join("vela-extensions.txt"), &id);
                    state.publish_extensions();
                    Ok(())
                }));
                if let Err(error) = unsafe { extension.Remove(&handler) } {
                    mark(&format!("ECHEC retrait d'extension : {error}"));
                }
            }),
            Cmd::Media { id, action } => self.with(id, |tab| unsafe {
                let script = format!("window.__velaMedia && window.__velaMedia(\"{action}\")");
                let _ = tab.webview.ExecuteScript(&HSTRING::from(script), None);
            }),
            Cmd::Restore { id, scroll, time } => self.with(id, |tab| unsafe {
                let script = format!("window.__velaRestore && window.__velaRestore({scroll}, {time})");
                let _ = tab.webview.ExecuteScript(&HSTRING::from(script), None);
            }),
            Cmd::Mute { id, on } => self.with(id, |tab| unsafe {
                if let Ok(webview) = tab.webview.cast::<ICoreWebView2_8>() {
                    let _ = webview.SetIsMuted(on);
                }
            }),
            Cmd::ConfigureBlocker { level, lists } => {
                *self.blocker_config.borrow_mut() = Some((level, lists));
                self.configure_blocker();
            }
            Cmd::SetTwitchAdBlock(on) => {
                self.twitch_ads.set(on);
                let tabs: Vec<(TabId, ICoreWebView2)> =
                    self.tabs.borrow().iter().map(|(id, tab)| (*id, tab.webview.clone())).collect();
                for (id, webview) in tabs {
                    if on {
                        self.clone().twitch_script_add(id, &webview);
                    } else {
                        self.twitch_script_remove(id, &webview);
                    }
                }
            }
            Cmd::DownloadPause { id } => self.with_download(id, |operation| unsafe {
                let _ = operation.Pause();
            }),
            Cmd::DownloadResume { id } => self.with_download(id, |operation| unsafe {
                let _ = operation.Resume();
            }),
            Cmd::DownloadCancel { id } => self.with_download(id, |operation| unsafe {
                let _ = operation.Cancel();
            }),
            Cmd::DownloadsPoll => {
                let running: Vec<_> =
                    self.downloads.borrow().iter().map(|(id, operation)| (*id, operation.clone())).collect();
                for (id, operation) in running {
                    self.report_download(id, &operation);
                }
                self.settle_downloads();
            }
            Cmd::Find { id, text, step } => self.find(id, &text, step),
            Cmd::FindStop { id } => self.with(id, |tab| unsafe {
                if let Some(find) = tab.webview.cast::<ICoreWebView2_28>().ok().and_then(|view| view.Find().ok()) {
                    let _ = find.Stop();
                }
            }),
            Cmd::ListPermissions => self.list_permissions(),
            Cmd::SetPermission { origin, kind, allow } => {
                let Some(profile) = self.any_profile().and_then(|profile| profile.cast::<ICoreWebView2Profile4>().ok()) else {
                    self.emit(Event::Permissions(Vec::new()));
                    return;
                };
                let state = self.clone();
                let handler = SetPermissionStateCompletedHandler::create(Box::new(move |result| {
                    mark(&format!("autorisation réglée : {result:?}"));
                    state.list_permissions();
                    Ok(())
                }));
                let started = unsafe {
                    profile.SetPermissionState(
                        COREWEBVIEW2_PERMISSION_KIND(kind),
                        &HSTRING::from(origin.as_str()),
                        match allow {
                            None => COREWEBVIEW2_PERMISSION_STATE_DEFAULT,
                            Some(true) => COREWEBVIEW2_PERMISSION_STATE_ALLOW,
                            Some(false) => COREWEBVIEW2_PERMISSION_STATE_DENY,
                        },
                        &handler,
                    )
                };
                if started.is_err() {
                    self.list_permissions();
                }
            }
            Cmd::Reader { id, dark, french, probe } => self.with(id, |tab| unsafe {
                // (que des booléens dans les options : rien à échapper)
                let script = format!("window.__velaReaderOptions={{dark:{dark},fr:{french},probe:{probe}}};{READER_SCRIPT}");
                let handler = ExecuteScriptCompletedHandler::create(Box::new(move |_, result| {
                    if probe {
                        mark(&format!("lecture : {result}"));
                    }
                    Ok(())
                }));
                let _ = tab.webview.ExecuteScript(&HSTRING::from(script), &handler);
            }),
            Cmd::PageText { id } => self.with(id, |tab| unsafe {
                let script = format!("window.__velaReaderOptions={{extract:true}};{READER_SCRIPT}");
                let state = self.clone();
                let handler = ExecuteScriptCompletedHandler::create(Box::new(move |_, json| {
                    state.emit(Event::PageText { id, json });
                    Ok(())
                }));
                let _ = tab.webview.ExecuteScript(&HSTRING::from(script), &handler);
            }),
            Cmd::Describe { id } => {
                let state = self.clone();
                self.with(id, |tab| unsafe {
                    let handler = ExecuteScriptCompletedHandler::create(Box::new(move |_, text| {
                        state.emit(Event::Described { id, text });
                        Ok(())
                    }));
                    let _ = tab.webview.ExecuteScript(&HSTRING::from(crate::brain::tidy::DESCRIBE_SCRIPT), &handler);
                })
            }
            Cmd::Print { id } => self.with(id, |tab| unsafe {
                match tab.webview.cast::<ICoreWebView2_16>() {
                    Ok(webview) => {
                        let result = webview.ShowPrintUI(COREWEBVIEW2_PRINT_DIALOG_KIND_BROWSER);
                        mark(&format!("impression : {result:?}"));
                    }
                    Err(error) => mark(&format!("impression indisponible : {error:?}")),
                }
            }),
            Cmd::Zoom { id, factor } => {
                if let Some(tab) = self.tabs.borrow().get(&id) {
                    unsafe {
                        let _ = tab.controller.SetZoomFactor(factor.clamp(0.25, 5.0));
                    }
                }
            }
            Cmd::ClearData { cookies, cache, passwords, since } => {
                let mut kinds = 0i32;
                if cookies {
                    kinds |= COREWEBVIEW2_BROWSING_DATA_KINDS_ALL_SITE.0;
                }
                if cache {
                    kinds |= COREWEBVIEW2_BROWSING_DATA_KINDS_DISK_CACHE.0 | COREWEBVIEW2_BROWSING_DATA_KINDS_CACHE_STORAGE.0;
                }
                if passwords {
                    kinds |= COREWEBVIEW2_BROWSING_DATA_KINDS_PASSWORD_AUTOSAVE.0;
                }
                let kinds = COREWEBVIEW2_BROWSING_DATA_KINDS(kinds);
                let state = self.clone();
                let profile = self
                    .extensions
                    .borrow()
                    .as_ref()
                    .and_then(|profile| profile.cast::<ICoreWebView2Profile2>().ok())
                    // (pas encore de profil d'extensions : celui de n'importe quelle page)
                    .or_else(|| {
                        self.tabs.borrow().values().find_map(|tab| unsafe {
                            tab.webview
                                .cast::<ICoreWebView2_13>()
                                .and_then(|webview| webview.Profile())
                                .and_then(|profile| profile.cast::<ICoreWebView2Profile2>())
                                .ok()
                        })
                    });
                if profile.is_none() && kinds.0 != 0 {
                    mark("effacement impossible : aucun profil");
                }
                let Some(profile) = profile.filter(|_| kinds.0 != 0) else {
                    // (rien à effacer côté moteur : l'historique se règle ailleurs)
                    self.emit(Event::Cleared { ok: kinds.0 == 0 });
                    return;
                };
                let handler = ClearBrowsingDataCompletedHandler::create(Box::new(move |result| {
                    mark(&format!("données de navigation effacées : {result:?}"));
                    state.emit(Event::Cleared { ok: result.is_ok() });
                    Ok(())
                }));
                let started = unsafe {
                    match since {
                        Some(since) => profile.ClearBrowsingDataInTimeRange(kinds, since as f64, f64::from(u32::MAX), &handler),
                        None => profile.ClearBrowsingData(kinds, &handler),
                    }
                };
                if started.is_err() {
                    self.emit(Event::Cleared { ok: false });
                }
            }
        }
    }

    /// Le profil du moteur : celui des extensions, sinon celui d'une page ouverte.
    fn any_profile(&self) -> Option<ICoreWebView2Profile> {
        self.tabs.borrow().values().find_map(|tab| unsafe {
            tab.webview.cast::<ICoreWebView2_13>().and_then(|webview| webview.Profile()).ok()
        })
    }

    /// Lit les autorisations qui ne sont pas « demander » et les envoie à l'interface.
    fn list_permissions(self: &Rc<Self>) {
        let Some(profile) = self.any_profile().and_then(|profile| profile.cast::<ICoreWebView2Profile4>().ok()) else {
            self.emit(Event::Permissions(Vec::new()));
            return;
        };
        let state = self.clone();
        let handler = GetNonDefaultPermissionSettingsCompletedHandler::create(Box::new(move |result, list| {
            let mut found = Vec::new();
            if let (Ok(()), Some(list)) = (result, list) {
                let mut count = 0u32;
                unsafe {
                    let _ = list.Count(&mut count);
                }
                // (borné : une liste démesurée ne doit pas peser sur l'interface)
                for index in 0..count.min(500) {
                    let Ok(setting) = (unsafe { list.GetValueAtIndex(index) }) else { continue };
                    let mut kind = COREWEBVIEW2_PERMISSION_KIND::default();
                    let mut permission = COREWEBVIEW2_PERMISSION_STATE::default();
                    unsafe {
                        let _ = setting.PermissionKind(&mut kind);
                        let _ = setting.PermissionState(&mut permission);
                    }
                    let origin = pwstr(|value| unsafe { setting.PermissionOrigin(value) });
                    if origin.is_empty() || origin.len() > 300 || permission == COREWEBVIEW2_PERMISSION_STATE_DEFAULT {
                        continue;
                    }
                    found.push(SitePermission { origin, kind: kind.0, allowed: permission == COREWEBVIEW2_PERMISSION_STATE_ALLOW });
                }
            }
            state.emit(Event::Permissions(found));
            Ok(())
        }));
        if unsafe { profile.GetNonDefaultPermissionSettings(&handler) }.is_err() {
            self.emit(Event::Permissions(Vec::new()));
        }
    }

    /// La recherche dans la page, par l'interface `Find` du moteur. Sans elle
    /// (moteur trop ancien), on le dit à l'interface par un total négatif.
    fn find(self: &Rc<Self>, id: TabId, text: &str, step: i8) {
        let found = self.tabs.borrow().get(&id).and_then(|tab| {
            let find = tab.webview.cast::<ICoreWebView2_28>().ok().and_then(|view| unsafe { view.Find().ok() })?;
            Some(find)
        });
        let Some(find) = found else {
            self.emit(Event::Found { id, active: 0, total: -1 });
            return;
        };
        unsafe {
            // Les compteurs : branchés une fois par page.
            if self.finding.borrow_mut().insert(id) {
                let state = self.clone();
                let mut token = 0i64;
                let report = move |find: &ICoreWebView2Find| {
                    let (mut active, mut total) = (-1i32, 0i32);
                    unsafe {
                        let _ = find.ActiveMatchIndex(&mut active);
                        let _ = find.MatchCount(&mut total);
                    }
                    state.emit(Event::Found { id, active: if total > 0 { active.max(1) } else { 0 }, total });
                };
                let first = report.clone();
                let _ = find.add_ActiveMatchIndexChanged(
                    &FindActiveMatchIndexChangedEventHandler::create(Box::new(move |find, _| {
                        if let Some(find) = find {
                            first(&find);
                        }
                        Ok(())
                    })),
                    &mut token,
                );
                let _ = find.add_MatchCountChanged(
                    &FindMatchCountChangedEventHandler::create(Box::new(move |find, _| {
                        if let Some(find) = find {
                            report(&find);
                        }
                        Ok(())
                    })),
                    &mut token,
                );
            }
            match step {
                1 => {
                    let _ = find.FindNext();
                }
                -1 => {
                    let _ = find.FindPrevious();
                }
                _ => {
                    let options = self
                        .environment
                        .borrow()
                        .as_ref()
                        .and_then(|environment| environment.cast::<ICoreWebView2Environment15>().ok())
                        .and_then(|environment| environment.CreateFindOptions().ok());
                    let Some(options) = options else {
                        self.emit(Event::Found { id, active: 0, total: -1 });
                        return;
                    };
                    let _ = options.SetFindTerm(&HSTRING::from(text));
                    let _ = options.SetShouldHighlightAllMatches(true);
                    let _ = options.SetSuppressDefaultFindDialog(true);
                    let state = self.clone();
                    let handler = FindStartCompletedHandler::create(Box::new(move |result| {
                        if result.is_err() {
                            state.emit(Event::Found { id, active: 0, total: 0 });
                        }
                        Ok(())
                    }));
                    let _ = find.Start(&options, &handler);
                }
            }
        }
    }

    /// Envoie la page à cette adresse. Refusée (mal écrite), la page cesse au
    /// moins de faire semblant de charger.
    fn navigate(&self, id: TabId, webview: &ICoreWebView2, url: &str) {
        if let Err(error) = unsafe { webview.Navigate(&HSTRING::from(url)) } {
            mark(&format!("page {id} : adresse refusée ({error})"));
            self.emit(Event::Loading { id, loading: false });
        }
    }

    fn with(&self, id: TabId, action: impl FnOnce(&Tab)) {
        if let Some(tab) = self.tabs.borrow().get(&id) {
            action(tab);
        }
    }

    /// Règle sur le profil le niveau de la protection contre le pistage :
    /// strict en fenêtre privée ou sur demande, équilibré sinon.
    fn apply_tracking(&self, webview: &ICoreWebView2) {
        let level = if self.private || self.strict_tracking.get() {
            COREWEBVIEW2_TRACKING_PREVENTION_LEVEL_STRICT
        } else {
            COREWEBVIEW2_TRACKING_PREVENTION_LEVEL_BALANCED
        };
        let set = unsafe {
            webview
                .cast::<ICoreWebView2_13>()
                .and_then(|webview| webview.Profile())
                .and_then(|profile| profile.cast::<ICoreWebView2Profile3>())
                .and_then(|profile| profile.SetPreferredTrackingPreventionLevel(level))
        };
        if let Err(error) = set {
            mark(&format!("ECHEC protection contre le pistage : {error}"));
        }
    }

    /// Agit sur un téléchargement puis dit où il en est. L'opération est
    /// sortie de la table avant l'appel : WebView2 peut prévenir du changement
    /// d'état pendant l'appel lui-même.
    fn with_download(&self, id: DownloadId, action: impl FnOnce(&ICoreWebView2DownloadOperation)) {
        let operation = self.downloads.borrow().get(&id).cloned();
        if let Some(operation) = operation {
            action(&operation);
            self.report_download(id, &operation);
        }
    }

    /// Suit un téléchargement qui commence : ses octets, ses changements d'état.
    fn follow_download(self: Rc<Self>, tab: TabId, operation: ICoreWebView2DownloadOperation, path: String) {
        // Une connexion coupée : le moteur réessaie de lui-même, et annonce
        // chaque essai comme un téléchargement neuf, vers le même fichier.
        // C'est le même pour nous : il garde son numéro et sa ligne.
        let retried = self
            .downloads
            .borrow()
            .iter()
            .find(|(_, other)| pwstr(|value| unsafe { other.ResultFilePath(value) }) == path)
            .map(|(id, _)| *id);
        let id = retried.unwrap_or_else(|| {
            let id = self.next_download.get();
            self.next_download.set(id + 1);
            id
        });
        self.download_tabs.borrow_mut().insert(id, tab);
        let attempt = {
            let mut attempts = self.attempts.borrow_mut();
            let attempt = attempts.entry(id).or_insert(0);
            *attempt += 1;
            *attempt
        };
        // (sans le nom du fichier, qui en dit autant qu'une adresse)
        mark(&format!("téléchargement {id}"));
        if retried.is_none() {
            let url = pwstr(|value| unsafe { operation.Uri(value) });
            self.emit(Event::DownloadStarted { id, url, path, total: download_total(&operation) });
        }
        let mut token = 0i64;
        let state = self.clone();
        // Les octets arrivent par centaines de paquets à la seconde : on n'en
        // dit pas plus de huit fois par seconde à l'interface.
        let last = Cell::new(Instant::now());
        let bytes = BytesReceivedChangedEventHandler::create(Box::new(move |operation, _| {
            if let Some(operation) = operation.filter(|_| state.attempts.borrow().get(&id) == Some(&attempt)) {
                if last.get().elapsed() >= Duration::from_millis(120) {
                    last.set(Instant::now());
                    state.report_download(id, &operation);
                }
            }
            Ok(())
        }));
        let state = self.clone();
        let changed = StateChangedEventHandler::create(Box::new(move |operation, _| {
            // (un essai remplacé par le suivant n'a plus rien à dire)
            if let Some(operation) = operation.filter(|_| state.attempts.borrow().get(&id) == Some(&attempt)) {
                state.report_download(id, &operation);
            }
            Ok(())
        }));
        unsafe {
            let _ = operation.add_BytesReceivedChanged(&bytes, &mut token);
            let _ = operation.add_StateChanged(&changed, &mut token);
        }
        self.downloads.borrow_mut().insert(id, operation);
    }

    /// Deux cas où WebView2 dit « en cours » pour toujours, vus à chaque
    /// passage de `DownloadsPoll` :
    /// - un programme (.exe, .msi…) arrivé en entier sous son nom définitif :
    ///   il attend l'accord que donnait la bulle d'Edge. Vu complet deux fois
    ///   de suite, il est tenu pour terminé ;
    /// - une connexion perdue que le moteur a renoncé à reprendre : l'état
    ///   reste « en cours », avec une raison d'interruption et plus un octet.
    ///   Après huit passages sans rien de neuf, il est annulé et dit échoué.
    fn settle_downloads(&self) {
        let running: Vec<_> = self.downloads.borrow().iter().map(|(id, operation)| (*id, operation.clone())).collect();
        for (id, operation) in running {
            let mut state = COREWEBVIEW2_DOWNLOAD_STATE_IN_PROGRESS;
            let mut reason = COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_NONE;
            let mut received = 0i64;
            unsafe {
                let _ = operation.State(&mut state);
                let _ = operation.InterruptReason(&mut reason);
                let _ = operation.BytesReceived(&mut received);
            }
            let path = pwstr(|value| unsafe { operation.ResultFilePath(value) });
            let running = state == COREWEBVIEW2_DOWNLOAD_STATE_IN_PROGRESS;
            // Un programme attend la réponse de l'utilisateur dans la bulle :
            // il n'est terminé que quand le moteur le dit.
            let complete = running
                && !needs_confirmation(&path)
                && received > 0
                && download_total(&operation) == Some(received as u64)
                && std::fs::metadata(&path).is_ok_and(|file| file.len() == received as u64);
            let lost = running && !complete && reason != COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_NONE;
            let seen = {
                let mut settled = self.settled.borrow_mut();
                if !complete && !lost {
                    settled.remove(&id);
                    continue;
                }
                let entry = settled.entry(id).or_insert((received, 0));
                if entry.0 != received {
                    *entry = (received, 0);
                }
                entry.1 += 1;
                entry.1
            };
            let phase = if complete && seen >= 2 {
                DownloadPhase::Done
            } else if lost && seen >= 8 {
                unsafe {
                    let _ = operation.Cancel();
                }
                DownloadPhase::Failed
            } else {
                continue;
            };
            // (`Cancel` peut avoir prévenu, et tout rangé, pendant l'appel)
            if self.downloads.borrow().contains_key(&id) {
                self.finish_download(id, phase);
                self.emit(Event::DownloadProgress {
                    id,
                    received: received.max(0) as u64,
                    total: download_total(&operation),
                    phase,
                });
            }
        }
    }

    /// Oublie un téléchargement fini, et la page restée en coulisse pour lui.
    fn finish_download(&self, id: DownloadId, phase: DownloadPhase) {
        self.downloads.borrow_mut().remove(&id);
        self.attempts.borrow_mut().remove(&id);
        self.settled.borrow_mut().remove(&id);
        mark(&format!("téléchargement {id} : {phase:?}"));
        let tab = self.download_tabs.borrow_mut().remove(&id);
        if let Some(tab) = tab.filter(|tab| !self.download_tabs.borrow().values().any(|other| other == tab)) {
            let tab = self.lingering.borrow_mut().remove(&tab);
            if let Some(tab) = tab {
                unsafe {
                    let _ = tab.controller.Close();
                }
            }
        }
    }

    fn report_download(&self, id: DownloadId, operation: &ICoreWebView2DownloadOperation) {
        let mut state = COREWEBVIEW2_DOWNLOAD_STATE_IN_PROGRESS;
        let mut reason = COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_NONE;
        let mut received = 0i64;
        unsafe {
            let _ = operation.State(&mut state);
            let _ = operation.InterruptReason(&mut reason);
            let _ = operation.BytesReceived(&mut received);
        }
        let phase = if state == COREWEBVIEW2_DOWNLOAD_STATE_COMPLETED {
            DownloadPhase::Done
        } else if state == COREWEBVIEW2_DOWNLOAD_STATE_INTERRUPTED {
            if reason == COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_USER_PAUSED {
                DownloadPhase::Paused
            } else if reason == COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_USER_CANCELED {
                DownloadPhase::Cancelled
            } else {
                DownloadPhase::Failed
            }
        } else {
            DownloadPhase::Running
        };
        if matches!(phase, DownloadPhase::Done | DownloadPhase::Cancelled | DownloadPhase::Failed) {
            self.finish_download(id, phase);
        }
        self.emit(Event::DownloadProgress {
            id,
            received: received.max(0) as u64,
            total: download_total(operation),
            phase,
        });
    }

    /// La page montrée garde toute sa mémoire ; les autres disent au moteur
    /// qu'il peut reprendre la leur (il la range sur le disque au besoin).
    fn set_memory_levels(&self) {
        let shown = self.shown.get();
        let floating = self.overlay.get().map(|(page, ..)| page);
        let companion = self.pair().map(|(id, ..)| id);
        for (id, tab) in self.tabs.borrow().iter() {
            let level = if shown == Some(*id) || floating == Some(*id) || companion == Some(*id) || devtools::is_floating(*id) {
                COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL
            } else {
                COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW
            };
            unsafe {
                if let Ok(webview) = tab.webview.cast::<ICoreWebView2_19>() {
                    let _ = webview.SetMemoryUsageTargetLevel(level);
                }
            }
        }
    }

    /// Note qu'une page a de quoi montrer ; si c'est celle qu'on attend, le
    /// trou s'ouvre sur elle.
    fn mark_painted(&self, id: TabId) {
        if self.painted.borrow_mut().insert(id) {
            self.apply();
        }
    }

    /// La page compagne et les rectangles de la paire, si deux pages sont
    /// montrées ensemble (la page montrée doit exister et différer d'elle).
    fn pair(&self) -> Option<(TabId, FrameRect, FrameRect)> {
        let pair = self.split.get()?;
        let shown = self.shown.get()?;
        (shown != pair.0).then_some(pair)
    }

    /// Met chaque page à la bonne taille, montre la bonne, cache les autres.
    fn apply(&self) {
        let (width, height) = self.size.get();
        let attached = self.attached.get();
        let shown = self.shown.get();
        let overlay = self.overlay.get();
        let pair = self.pair();
        let rect_of = |rect: FrameRect| RECT { left: rect.x, top: rect.y, right: rect.x + rect.width, bottom: rect.y + rect.height };
        self.frame.set_shapes(pair.map(|(_, a, b)| {
            [[a.x, a.y, a.width, a.height], [b.x, b.y, b.width, b.height]]
        }));
        for (id, tab) in self.tabs.borrow().iter() {
            // La page compagne reste montrée, même sous un aperçu flottant.
            // Avec un aperçu flottant, lui seul est montré, dans son rectangle.
            let (visible, bounds) = match overlay {
                _ if pair.is_some_and(|(other, ..)| other == *id) => (attached, rect_of(pair.unwrap().2)),
                Some((page, rect, _)) => (
                    attached && page == *id,
                    RECT { left: rect.x, top: rect.y, right: rect.x + rect.width, bottom: rect.y + rect.height },
                ),
                None => match pair {
                    Some((_, rect, _)) => (attached && shown == Some(*id), rect_of(rect)),
                    None => (attached && shown == Some(*id), RECT { left: 0, top: 0, right: width, bottom: height }),
                },
            };
            // Une page cachée ne finit jamais sa photo : celle qu'on quitte
            // pose encore un instant, hors du cadre.
            if !visible && attached && self.posing.get().is_some_and(|(page, since)| page == *id && since.elapsed() < POSE) {
                let _ = unsafe { tab.controller.SetBounds(RECT { left: -width - 8, top: 0, right: -8, bottom: height }) };
                continue;
            }
            unsafe {
                if visible {
                    let _ = tab.controller.SetBounds(bounds);
                    self.tweaks.shown(*id, &tab.webview);
                }
                // Une page dont le moteur est mort refuse d'être montrée : on
                // l'apprend ici si l'annonce de sa mort s'est perdue.
                if tab.controller.SetIsVisible(visible).is_err_and(|error| visible && error.code() == INVALID_STATE) {
                    mark(&format!("moteur : page {id} impossible à montrer"));
                    self.post(WM_ENGINE_LOST, Duration::ZERO);
                    return;
                }
            }
            if visible && width > 0 && self.painted.borrow().contains(id) {
                self.emit(Event::Visible { id: *id });
            }
        }
    }

    /// Photographie la page, pour le fond flou de l'aperçu flottant. La
    /// réponse arrive toujours, vide si la page n'a rien pu donner.
    fn snapshot(self: Rc<Self>, id: TabId, answer: fn(TabId, Vec<u8>) -> Event) {
        let started = Instant::now();
        let stream = unsafe { SHCreateMemStream(None) };
        let asked = match (self.tabs.borrow().get(&id), stream) {
            (Some(tab), Some(stream)) => {
                let state = self.clone();
                let filled = stream.clone();
                let handler = CapturePreviewCompletedHandler::create(Box::new(move |result| {
                    let jpeg = result.ok().and_then(|_| read_capture(&filled)).unwrap_or_default();
                    mark(&format!(
                        "moteur : page {id} photographiée ({} ko, {} ms)",
                        jpeg.len() / 1024,
                        started.elapsed().as_millis()
                    ));
                    state.emit(answer(id, jpeg));
                    if state.posing.get().is_some_and(|(page, _)| page == id) {
                        state.posing.set(None);
                        if state.shown.get() != Some(id) {
                            state.apply();
                        }
                    }
                    Ok(())
                }));
                unsafe {
                    tab.webview
                        .CapturePreview(COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_JPEG, &stream, &handler)
                        .is_ok()
                }
            }
            _ => false,
        };
        if !asked {
            self.emit(answer(id, Vec::new()));
        }
    }

    fn create(self: Rc<Self>, id: TabId, url: String, opening: Option<Opening>) {
        let replaced = self.pending.borrow_mut().insert(id, Pending { serial: 0, url, tries: 0, failed: false, opening });
        drop(replaced);
        self.request(id);
    }

    /// Retente les créations qui ont échoué.
    fn create_again(self: Rc<Self>) {
        let failed: Vec<TabId> =
            self.pending.borrow().iter().filter(|(_, pending)| pending.failed).map(|(id, _)| *id).collect();
        for id in failed {
            self.clone().request(id);
        }
    }

    /// Une création a échoué : encore quelques essais, puis la page cesse au
    /// moins de faire semblant de charger.
    fn creation_failed(&self, id: TabId, error: &windows::core::Error) {
        mark(&format!("ECHEC création de la page {id} : {error}"));
        // Sans autre page, personne d'autre ne dirait que le moteur est mort :
        // à la deuxième fois, on le relance.
        let last_chance = self.pending.borrow().get(&id).is_some_and(|page| page.tries == 1);
        if last_chance && self.tabs.borrow().is_empty() {
            self.post(WM_ENGINE_LOST, Duration::ZERO);
            return;
        }
        let tries = {
            let mut pending = self.pending.borrow_mut();
            let Some(page) = pending.get_mut(&id) else { return };
            page.tries += 1;
            page.failed = true;
            page.tries
        };
        if tries < CREATE_TRIES {
            self.post(WM_CREATE_AGAIN, Duration::from_secs(1));
        } else {
            let abandoned = self.pending.borrow_mut().remove(&id);
            drop(abandoned);
            self.emit(Event::Loading { id, loading: false });
        }
    }

    /// Demande au moteur une page de `pending`. Sans moteur, elle attend.
    fn request(self: Rc<Self>, id: TabId) {
        let Some(environment) = self.environment.borrow().clone() else { return };
        let serial = self.next_serial.get() + 1;
        self.next_serial.set(serial);
        match self.pending.borrow_mut().get_mut(&id) {
            Some(pending) => (pending.serial, pending.failed) = (serial, false),
            None => return,
        }
        let state = self.clone();
        let handler = CreateCoreWebView2ControllerCompletedHandler::create(Box::new(
            move |result, controller| {
                // Fermée, ou redemandée, entre-temps : cette page-ci ne sert plus.
                if state.pending.borrow().get(&id).is_none_or(|pending| pending.serial != serial) {
                    if let Some(controller) = controller {
                        let _ = unsafe { controller.Close() };
                    }
                    return Ok(());
                }
                let made = result.and(controller.ok_or(windows::core::Error::from(E_POINTER)));
                let made = made.and_then(|controller| {
                    state.clone().furnish(id, controller.clone()).inspect_err(|_| {
                        let _ = unsafe { controller.Close() };
                    })
                });
                if let Err(error) = made {
                    state.creation_failed(id, &error);
                }
                Ok(())
            },
        ));
        let parent = HWND(self.frame.hwnd() as *mut _);
        let created = unsafe {
            if self.private {
                // Une page InPrivate : ni cookies, ni historique, ni cache sur le disque.
                environment
                    .cast::<ICoreWebView2Environment10>()
                    .and_then(|environment| {
                        let options = environment.CreateCoreWebView2ControllerOptions()?;
                        options.SetIsInPrivateModeEnabled(true)?;
                        environment.CreateCoreWebView2ControllerWithOptions(parent, &options, &handler)
                    })
            } else {
                environment.CreateCoreWebView2Controller(parent, &handler)
            }
        };
        if let Err(error) = created {
            self.creation_failed(id, &error);
        }
    }

    /// Règle une page neuve, l'envoie à son adresse et la range avec les autres.
    fn furnish(self: Rc<Self>, id: TabId, controller: ICoreWebView2Controller) -> windows::core::Result<()> {
        let state = self;
        let webview = unsafe { controller.CoreWebView2()? };
        unsafe {
            // Le fond vu avant que la page ne dessine : sombre, pas blanc.
            if let Ok(controller) = controller.cast::<ICoreWebView2Controller2>() {
                let _ = controller.SetDefaultBackgroundColor(COREWEBVIEW2_COLOR {
                    A: 255,
                    R: 0x1b,
                    G: 0x1b,
                    B: 0x20,
                });
            }
            // Aucune page ne reçoit d'objet de Vela : le seul pont est
            // le message du lecteur, filtré dans `listen`.
            let settings = webview.Settings()?;
            settings.SetAreHostObjectsAllowed(false)?;
            // SmartScreen (sites et téléchargements dangereux) : allumé
            // d'origine, et dit ici pour qu'il le reste.
            if let Ok(settings) = settings.cast::<ICoreWebView2Settings8>() {
                settings.SetIsReputationCheckingRequired(true)?;
            }
            state.apply_tracking(&webview);
            // Enregistrement des mots de passe et remplissage des
            // formulaires : coupés par défaut dans WebView2.
            if let Ok(settings) = webview.Settings()?.cast::<ICoreWebView2Settings4>() {
                // (rien n'est retenu en navigation privée)
                settings.SetIsPasswordAutosaveEnabled(!state.private)?;
                settings.SetIsGeneralAutofillEnabled(!state.private)?;
            }
            state.clone().listen(id, &controller, &webview)?;
            let url = state.pending.borrow().get(&id).map(|pending| pending.url.clone()).unwrap_or_default();
            state.tweaks.furnish(id, &webview, &url);
            let opening = state.pending.borrow_mut().get_mut(&id).and_then(|pending| pending.opening.take());
            match opening {
                Some(opening) => state.clone().hand_over(id, &webview, url, opening),
                // (une adresse que le moteur refuse n'est pas une page à refaire)
                None => state.navigate(id, &webview, &url),
            }
        }
        state.pending.borrow_mut().remove(&id);
        mark(&format!("moteur : page {id} créée"));
        if state.extensions.borrow().is_none() {
            let profile = unsafe {
                webview
                    .cast::<ICoreWebView2_13>()
                    .and_then(|webview| webview.Profile())
                    .and_then(|profile| profile.cast::<ICoreWebView2Profile7>())
            };
            match profile {
                Ok(profile) => {
                    *state.extensions.borrow_mut() = Some(profile);
                    state.clone().sync_extensions();
                }
                Err(error) => mark(&format!("extensions indisponibles : {error}")),
            }
        }
        let replaced = state.tabs.borrow_mut().insert(id, Tab { controller, webview });
        if let Some(old) = replaced {
            let _ = unsafe { old.controller.Close() };
        }
        state.apply();
        Ok(())
    }

    /// Donne une page neuve au moteur pour qu'il y ouvre la fenêtre demandée.
    /// Il veut que les scripts de la page soient déjà posés, et ils arrivent
    /// dans l'ordre : on attend la réponse d'un dernier, vide.
    fn hand_over(self: Rc<Self>, id: TabId, webview: &ICoreWebView2, url: String, opening: Opening) {
        self.adopted.borrow_mut().insert(id, false);
        let opening = Rc::new(Cell::new(Some(opening)));
        let (state, page, waiting, address) = (self.clone(), webview.clone(), opening.clone(), url.clone());
        let handler = AddScriptToExecuteOnDocumentCreatedCompletedHandler::create(Box::new(move |_, _| {
            let Some(opening) = waiting.take() else { return Ok(()) };
            if let Err(error) = unsafe { opening.arguments.SetNewWindow(&page) } {
                mark(&format!("ECHEC fenêtre demandée, page {id} : {error}"));
                state.navigate(id, &page, &address);
            }
            Ok(())
        }));
        if let Err(error) = unsafe { webview.AddScriptToExecuteOnDocumentCreated(&HSTRING::from(";"), &handler) } {
            mark(&format!("ECHEC fenêtre demandée, page {id} : {error}"));
            drop(opening.take());
            self.navigate(id, webview, &url);
        }
    }

    /// Une page ouverte par une autre naît visible, même si son cadre est
    /// caché : derrière, elle dessinerait pour rien. Redire « cachée » ne fait
    /// rien, il faut la montrer d'abord (elle n'a pas encore de taille).
    fn hide_adopted(&self, id: TabId) {
        if self.adopted.borrow().get(&id) != Some(&false) {
            return;
        }
        self.with(id, |tab| unsafe {
            let mut visible = BOOL(1);
            if tab.controller.IsVisible(&mut visible).is_ok() && !visible.as_bool() {
                let _ = tab.controller.SetIsVisible(true);
                let _ = tab.controller.SetIsVisible(false);
            }
        });
    }

    /// Pose le script anti-pub de Twitch dans une page et retient son identifiant.
    fn twitch_script_add(self: Rc<Self>, id: TabId, webview: &ICoreWebView2) {
        if self.twitch_scripts.borrow().contains_key(&id) {
            return;
        }
        let state = self.clone();
        let handler = AddScriptToExecuteOnDocumentCreatedCompletedHandler::create(Box::new(move |result, script| {
            match result {
                Ok(()) if state.twitch_ads.get() && !state.twitch_scripts.borrow().contains_key(&id) => {
                    state.twitch_scripts.borrow_mut().insert(id, script);
                }
                Ok(()) => {
                    // (réglage coupé entre-temps, ou déjà posé : on le retire)
                    let webview = state.tabs.borrow().get(&id).map(|tab| tab.webview.clone());
                    if let Some(webview) = webview {
                        let _ = unsafe { webview.RemoveScriptToExecuteOnDocumentCreated(&HSTRING::from(script)) };
                    }
                }
                Err(error) => mark(&format!("ECHEC script Twitch : {error}")),
            }
            Ok(())
        }));
        let result = unsafe {
            webview.AddScriptToExecuteOnDocumentCreated(&HSTRING::from(TWITCH_SCRIPT.as_str()), &handler)
        };
        if let Err(error) = result {
            mark(&format!("ECHEC script Twitch : {error}"));
        }
    }

    /// Retire le script anti-pub de Twitch d'une page, s'il y est.
    fn twitch_script_remove(&self, id: TabId, webview: &ICoreWebView2) {
        if let Some(script) = self.twitch_scripts.borrow_mut().remove(&id) {
            let _ = unsafe { webview.RemoveScriptToExecuteOnDocumentCreated(&HSTRING::from(script)) };
        }
    }

    #[allow(unsafe_op_in_unsafe_fn)]
    unsafe fn listen(
        self: Rc<Self>,
        id: TabId,
        controller: &ICoreWebView2Controller,
        webview: &ICoreWebView2,
    ) -> windows::core::Result<()> {
        let mut token = 0i64;

        // La mort d'un processus du moteur. Sans rien faire, la page resterait
        // vide pour toujours, et l'on verrait le bureau à travers la fenêtre.
        let state = self.clone();
        let generation = self.generation.get();
        webview.add_ProcessFailed(
            &ProcessFailedEventHandler::create(Box::new(move |_, arguments| {
                if state.generation.get() != generation {
                    return Ok(());
                }
                let mut kind = COREWEBVIEW2_PROCESS_FAILED_KIND::default();
                let mut reason = COREWEBVIEW2_PROCESS_FAILED_REASON::default();
                let mut code = 0i32;
                if let Some(arguments) = arguments {
                    unsafe {
                        let _ = arguments.ProcessFailedKind(&mut kind);
                        if let Ok(arguments) = arguments.cast::<ICoreWebView2ProcessFailedEventArgs2>() {
                            let _ = arguments.Reason(&mut reason);
                            let _ = arguments.ExitCode(&mut code);
                        }
                    }
                }
                mark(&format!("moteur : processus perdu, page {id}, type {}, raison {}, code {code}", kind.0, reason.0));
                if kind == COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED {
                    state.post(WM_ENGINE_LOST, Duration::ZERO);
                } else if kind == COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED {
                    state.crashed.borrow_mut().insert(id);
                    state.emit(Event::Loading { id, loading: false });
                    state.post(WM_RECOVER, Duration::ZERO);
                }
                Ok(())
            })),
            &mut token,
        )?;

        // Le lecteur : un script dans chaque page, et ses messages. Posé avant
        // la première navigation, il est là dès le premier document.
        webview.AddScriptToExecuteOnDocumentCreated(
            &HSTRING::from(format!("{MEDIA_SCRIPT}\n{POSITION_SCRIPT}")),
            &AddScriptToExecuteOnDocumentCreatedCompletedHandler::create(Box::new(|result, _| {
                if let Err(error) = result {
                    mark(&format!("ECHEC script du lecteur : {error}"));
                }
                Ok(())
            })),
        )?;
        // Le dernier geste fait dans la page : son script le dit à chaque
        // clic, d'où qu'il vienne (la page ou l'un de ses cadres).
        let intent = Rc::new(Cell::new(Intent::Plain(None)));
        if self.twitch_ads.get() {
            self.clone().twitch_script_add(id, webview);
        }
        webview.AddScriptToExecuteOnDocumentCreated(
            &HSTRING::from(CLICK_SCRIPT),
            &AddScriptToExecuteOnDocumentCreatedCompletedHandler::create(Box::new(|result, _| {
                if let Err(error) = result {
                    mark(&format!("ECHEC script des clics : {error}"));
                }
                Ok(())
            })),
        )?;
        if let Ok(webview) = webview.cast::<ICoreWebView2_4>() {
            let intent = intent.clone();
            webview.add_FrameCreated(
                &FrameCreatedEventHandler::create(Box::new(move |_, args| {
                    let frame = args.and_then(|args| unsafe { args.Frame().ok() });
                    let Some(frame) = frame.and_then(|frame| frame.cast::<ICoreWebView2Frame2>().ok()) else {
                        return Ok(());
                    };
                    let intent = intent.clone();
                    let mut token = 0i64;
                    unsafe {
                        frame.add_WebMessageReceived(
                            &FrameWebMessageReceivedEventHandler::create(Box::new(move |_, args| {
                                let Some(args) = args else { return Ok(()) };
                                let json = pwstr(|value| args.WebMessageAsJson(value));
                                if let Ok(message) = serde_json::from_str::<serde_json::Value>(&json) {
                                    if message["vela"] == "click" {
                                        intent.set(Intent::read(&message));
                                    }
                                }
                                Ok(())
                            })),
                            &mut token,
                        )
                    }
                })),
                &mut token,
            )?;
        }
        // Le menu contextuel, que la page ait pu le dire ou non (« Ouvrir le
        // lien dans un nouvel onglet » : derrière, pas en aperçu).
        if let Ok(webview) = webview.cast::<ICoreWebView2_11>() {
            let intent = intent.clone();
            webview.add_ContextMenuRequested(
                &ContextMenuRequestedEventHandler::create(Box::new(move |_, _| {
                    intent.set(Intent::Aside);
                    Ok(())
                })),
                &mut token,
            )?;
        }

        let state = self.clone();
        let clicked = intent.clone();
        webview.add_WebMessageReceived(
            &WebMessageReceivedEventHandler::create(Box::new(move |_, args| {
                let Some(args) = args else { return Ok(()) };
                let json = pwstr(|value| unsafe { args.WebMessageAsJson(value) });
                // Les pages peuvent écrire ici elles aussi : on ne garde que
                // ce qui a la forme attendue.
                let Ok(message) = serde_json::from_str::<serde_json::Value>(&json) else { return Ok(()) };
                if message["vela"] == "click" {
                    clicked.set(Intent::read(&message));
                    state.emit(Event::Steered { id });
                }
                if message["vela"] == "media" {
                    let text = |key: &str| message[key].as_str().unwrap_or_default().chars().take(200).collect::<String>();
                    state.emit(Event::Media {
                        id,
                        playing: message["playing"].as_bool().unwrap_or(false),
                        title: text("title"),
                        artist: text("artist"),
                        next: message["next"].as_bool().unwrap_or(false),
                        previous: message["previous"].as_bool().unwrap_or(false),
                    });
                } else if message["vela"] == "enter" {
                    state.emit(Event::Steered { id });
                } else if message["vela"] == "dirty" {
                    state.emit(Event::Dirty { id });
                } else if message["vela"] == "position" {
                    let number = |key: &str| message[key].as_f64().filter(|value| value.is_finite());
                    state.emit(Event::Position {
                        id,
                        scroll: number("scroll").unwrap_or(0.0).clamp(0.0, 1.0),
                        time: number("time").filter(|time| *time >= 0.0),
                    });
                }
                Ok(())
            })),
            &mut token,
        )?;

        // Les téléchargements : Vela les montre lui-même (`downloads.rs`), la
        // bulle d'Edge ne s'ouvre pas. Le fichier va où WebView2 l'aurait mis,
        // dans le dossier Téléchargements, sans rien demander.
        // (essais : `VELA_DOWNLOAD_DIR` range les fichiers ailleurs que dans le
        // vrai dossier Téléchargements)
        if let Some(folder) = crate::dev::var("VELA_DOWNLOAD_DIR") {
            if let Ok(profile) = webview.cast::<ICoreWebView2_13>().and_then(|webview| webview.Profile()) {
                let _ = profile.SetDefaultDownloadFolderPath(&HSTRING::from(folder));
            }
        }
        if let Ok(webview) = webview.cast::<ICoreWebView2_4>() {
            let state = self.clone();
            webview.add_DownloadStarting(
                &DownloadStartingEventHandler::create(Box::new(move |webview, arguments| {
                    let Some(arguments) = arguments else { return Ok(()) };
                    let path = pwstr(|value| unsafe { arguments.ResultFilePath(value) });
                    if !needs_confirmation(&path) {
                        unsafe { arguments.SetHandled(true)? };
                    }
                    let operation = unsafe { arguments.DownloadOperation()? };
                    state.clone().follow_download(id, operation, path);
                    // Un lien de téléchargement ouvert dans un nouvel onglet
                    // laisse une page vide : elle se referme.
                    let source = webview.map(|webview| pwstr(|value| unsafe { webview.Source(value) }));
                    if source.is_some_and(|source| source.is_empty() || source == "about:blank") {
                        state.emit(Event::Closed { id });
                    }
                    Ok(())
                })),
                &mut token,
            )?;
        }

        let state = self.clone();
        webview.add_DocumentTitleChanged(
            &DocumentTitleChangedEventHandler::create(Box::new(move |webview, _| {
                if let Some(webview) = webview {
                    let title = pwstr(|value| unsafe { webview.DocumentTitle(value) });
                    state.emit(Event::Title { id, title });
                }
                Ok(())
            })),
            &mut token,
        )?;

        let state = self.clone();
        webview.add_SourceChanged(
            &SourceChangedEventHandler::create(Box::new(move |webview, _| {
                if let Some(webview) = webview {
                    let url = pwstr(|value| unsafe { webview.Source(value) });
                    state.emit(Event::Url { id, url });
                }
                Ok(())
            })),
            &mut token,
        )?;

        let state = self.clone();
        webview.add_NavigationStarting(
            &NavigationStartingEventHandler::create(Box::new(move |webview, arguments| {
                // Le retour d'une connexion au compte Vela : cette adresse
                // n'existe pas, on arrête là et on la donne à la fenêtre.
                if let Some(arguments) = arguments {
                    let url = pwstr(|value| unsafe { arguments.Uri(value) });
                    if url.starts_with(crate::account::REDIRECT) {
                        unsafe {
                            let _ = arguments.SetCancel(true);
                        }
                        state.emit(Event::SignedIn { id, url });
                        return Ok(());
                    }
                    state.with(id, |tab| state.tweaks.navigating(id, &tab.webview, &url));
                    let (mut clicked, mut redirected) = (BOOL(0), BOOL(0));
                    unsafe {
                        let _ = arguments.IsUserInitiated(&mut clicked);
                        let _ = arguments.IsRedirected(&mut redirected);
                    }
                    // Une page qui se recharge laisse une trace, sans son
                    // adresse : de quoi savoir qui l'a demandé.
                    if !redirected.as_bool() && state.reloads.get() < RELOADS_NOTED {
                        let mut kind = COREWEBVIEW2_NAVIGATION_KIND_NEW_DOCUMENT;
                        if let Ok(arguments) = arguments.cast::<ICoreWebView2NavigationStartingEventArgs3>() {
                            let _ = unsafe { arguments.NavigationKind(&mut kind) };
                        }
                        let here = webview.map(|webview| pwstr(|value| unsafe { webview.Source(value) })).unwrap_or_default();
                        if let Some(what) = loads_again(kind == COREWEBVIEW2_NAVIGATION_KIND_RELOAD, &here, &url) {
                            let by = if clicked.as_bool() { "geste ou Vela" } else { "la page seule" };
                            state.reloads.set(state.reloads.get() + 1);
                            let seen = state.shown.get() == Some(id)
                                || state.pair().is_some_and(|(beside, ..)| beside == id)
                                || state.overlay.get().is_some_and(|(floating, ..)| floating == id);
                            let place = if seen { "affichée" } else { "en arrière-plan" };
                            mark(&format!("moteur : page {id} {what} ({by}, {place})"));
                        }
                    }
                    let reusable = state.adopted.borrow().get(&id) == Some(&true);
                    if reusable && clicked.as_bool() && !redirected.as_bool() && state.shown.get() != Some(id) {
                        state.emit(Event::Reused { id });
                    }
                }
                state.emit(Event::Loading { id, loading: true });
                Ok(())
            })),
            &mut token,
        )?;

        // Le fond par défaut est sombre tant que rien n'est dessiné, pour ne
        // pas éblouir au premier chargement. Mais une page qui ne fixe pas son
        // propre fond compte sur du blanc : dès que son contenu est là, le
        // fond par défaut redevient blanc, comme dans tout navigateur.
        if let (Ok(webview), Some(controller)) = (
            webview.cast::<ICoreWebView2_2>(),
            controller.cast::<ICoreWebView2Controller2>().ok(),
        ) {
            let done = Cell::new(false);
            webview.add_DOMContentLoaded(
                &DOMContentLoadedEventHandler::create(Box::new(move |_, _| {
                    if !done.replace(true) {
                        let _ = controller.SetDefaultBackgroundColor(COREWEBVIEW2_COLOR { A: 255, R: 255, G: 255, B: 255 });
                    }
                    Ok(())
                })),
                &mut token,
            )?;
        }

        // La page commence à dessiner : on peut ouvrir le trou sur elle.
        let state = self.clone();
        webview.add_ContentLoading(
            &ContentLoadingEventHandler::create(Box::new(move |_, _| {
                // (rechargée à la main, elle n'est plus à recharger)
                state.crashed.borrow_mut().remove(&id);
                state.hide_adopted(id);
                state.mark_painted(id);
                Ok(())
            })),
            &mut token,
        )?;

        let state = self.clone();
        let first = Cell::new(true);
        webview.add_NavigationCompleted(
            &NavigationCompletedEventHandler::create(Box::new(move |webview, _| {
                if first.replace(false) {
                    mark(&format!("moteur : page {id} chargée"));
                }
                // Un fichier Markdown local : mis en page à la place du texte brut.
                if let Some(webview) = webview {
                    let source = pwstr(|value| unsafe { webview.Source(value) });
                    if source != "about:blank"
                        && let Some(loaded) = state.adopted.borrow_mut().get_mut(&id)
                    {
                        *loaded = true;
                    }
                    if let Some(script) = crate::markdown::local_file(&source).and_then(|path| crate::markdown::script(&path)) {
                        let _ = unsafe { webview.ExecuteScript(&HSTRING::from(script), None) };
                    }
                }
                // Une page en erreur ne passe pas toujours par ContentLoading.
                state.mark_painted(id);
                state.emit(Event::Loading { id, loading: false });
                Ok(())
            })),
            &mut token,
        )?;

        let state = self.clone();
        webview.add_HistoryChanged(
            &HistoryChangedEventHandler::create(Box::new(move |webview, _| {
                if let Some(webview) = webview {
                    let (mut back, mut forward) = (BOOL(0), BOOL(0));
                    unsafe {
                        let _ = webview.CanGoBack(&mut back);
                        let _ = webview.CanGoForward(&mut forward);
                    }
                    state.emit(Event::History {
                        id,
                        back: back.as_bool(),
                        forward: forward.as_bool(),
                    });
                }
                Ok(())
            })),
            &mut token,
        )?;

        let state = self.clone();
        webview.add_NewWindowRequested(
            &NewWindowRequestedEventHandler::create(Box::new(move |webview, args| {
                if let Some(args) = args {
                    let url = pwstr(|value| unsafe { args.Uri(value) });
                    // Une page du web n'ouvre que des pages du web : jamais un
                    // fichier, une page interne du moteur ou d'une extension.
                    // (un fichier local, lui, peut ouvrir un autre fichier)
                    let opener = webview.map(|webview| pwstr(|value| unsafe { webview.Source(value) })).unwrap_or_default();
                    let from_file = opener.to_ascii_lowercase().starts_with("file:///");
                    // (une fenêtre vide, que la page remplit ou envoie ensuite
                    // quelque part : c'est ainsi que s'ouvrent des connexions)
                    let empty = url.is_empty() || url.eq_ignore_ascii_case("about:blank");
                    if !empty && !crate::store::is_web_address(&url, from_file) {
                        unsafe { args.SetHandled(true)? };
                        mark("ouverture refusée : adresse qui n'est pas du web");
                        return Ok(());
                    }
                    let mut wanted = BOOL(0);
                    unsafe {
                        let _ = args.IsUserInitiated(&mut wanted);
                        args.SetHandled(true)?;
                    }
                    // Une fenêtre que personne n'a demandée (pas de clic) est
                    // une fenêtre surgissante : elle n'est pas ouverte.
                    if !wanted.as_bool() {
                        mark("fenêtre surgissante bloquée");
                        return Ok(());
                    }
                    // WebView2 ne dit pas comment on l'a demandée : on se fie
                    // au dernier geste fait dans la page, et aux touches
                    // encore tenues. Un clic ordinaire : aperçu flottant.
                    // Tout le reste : un onglet, derrière.
                    let window = state.next_window.get() + 1;
                    state.next_window.set(window);
                    let opening = unsafe { Opening { deferral: args.GetDeferral()?, arguments: args } };
                    state.openings.borrow_mut().insert(window, opening);
                    let down = |key| unsafe { GetKeyState(key) } < 0;
                    let held = down(VK_CONTROL.0 as i32) || down(VK_SHIFT.0 as i32);
                    match intent.get() {
                        Intent::Plain(at) if !held => {
                            mark("nouvelle fenêtre : clic ordinaire, aperçu");
                            state.emit(Event::Glance { source: id, url, window, at });
                        }
                        _ => {
                            mark("nouvelle fenêtre : ouverte à côté, onglet derrière");
                            state.emit(Event::NewTab { url, window });
                        }
                    }
                }
                Ok(())
            })),
            &mut token,
        )?;

        // Caméra, micro, position, notifications, presse-papiers… : le moteur
        // demande à la personne et retient sa réponse pour ce site (dans le
        // profil ; une fenêtre privée l'oublie en se fermant). Vela ne répond
        // jamais « oui » à sa place, et refuse d'emblée ce qui ne vient pas
        // d'une page sûre.
        webview.add_PermissionRequested(
            &PermissionRequestedEventHandler::create(Box::new(move |_, args| {
                let Some(args) = args else { return Ok(()) };
                let origin = pwstr(|value| unsafe { args.Uri(value) });
                if !may_ask_permission(&origin) {
                    unsafe { args.SetState(COREWEBVIEW2_PERMISSION_STATE_DENY)? };
                    mark("autorisation refusée : page non sûre");
                }
                Ok(())
            })),
            &mut token,
        )?;

        let state = self.clone();
        webview.add_WindowCloseRequested(
            &WindowCloseRequestedEventHandler::create(Box::new(move |_, _| {
                state.emit(Event::Closed { id });
                Ok(())
            })),
            &mut token,
        )?;

        let state = self.clone();
        webview.add_ContainsFullScreenElementChanged(
            &ContainsFullScreenElementChangedEventHandler::create(Box::new(move |webview, _| {
                if let Some(webview) = webview {
                    let mut on = BOOL(0);
                    unsafe {
                        let _ = webview.ContainsFullScreenElement(&mut on);
                    }
                    state.emit(Event::Fullscreen { id, on: on.as_bool() });
                }
                Ok(())
            })),
            &mut token,
        )?;

        if let Ok(webview) = webview.cast::<ICoreWebView2_15>() {
            let state = self.clone();
            webview.add_FaviconChanged(
                &FaviconChangedEventHandler::create(Box::new(move |webview, _| {
                    let Some(webview) = webview.and_then(|w| w.cast::<ICoreWebView2_15>().ok())
                    else {
                        return Ok(());
                    };
                    let state = state.clone();
                    unsafe {
                        webview.GetFavicon(
                            COREWEBVIEW2_FAVICON_IMAGE_FORMAT_PNG,
                            &GetFaviconCompletedHandler::create(Box::new(move |result, stream| {
                                result?;
                                if let Some(png) = stream.and_then(read_stream) {
                                    state.emit(Event::Favicon { id, png });
                                }
                                Ok(())
                            })),
                        )
                    }
                })),
                &mut token,
            )?;
        }

        // Les raccourcis de Vela, quand c'est la page qui a le clavier.
        let state = self.clone();
        controller.add_AcceleratorKeyPressed(
            &AcceleratorKeyPressedEventHandler::create(Box::new(move |_, args| {
                let Some(args) = args else { return Ok(()) };
                let mut kind = COREWEBVIEW2_KEY_EVENT_KIND::default();
                let mut key = 0u32;
                unsafe {
                    args.KeyEventKind(&mut kind)?;
                    args.VirtualKey(&mut key)?;
                }
                if kind != COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN
                    && kind != COREWEBVIEW2_KEY_EVENT_KIND_SYSTEM_KEY_DOWN
                {
                    return Ok(());
                }
                // Échap dans l'aperçu flottant le referme (sauf si sa page
                // est en plein écran : elle en sort d'abord).
                if key == VK_ESCAPE.0 as u32 && state.overlay.get().is_some_and(|(page, ..)| page == id) {
                    let mut full = BOOL(0);
                    state.with(id, |tab| unsafe {
                        let _ = tab.webview.ContainsFullScreenElement(&mut full);
                    });
                    if !full.as_bool() {
                        unsafe { args.SetHandled(true)? };
                        state.emit(Event::Escape { id });
                        return Ok(());
                    }
                }
                let down = |key| unsafe { GetKeyState(key) } < 0;
                let (ctrl, shift, alt) = (
                    down(VK_CONTROL.0 as i32),
                    down(VK_SHIFT.0 as i32),
                    down(VK_MENU.0 as i32),
                );
                if let Some(command) =
                    keys::key_name(key).and_then(|name| keys::command_for(ctrl, shift, alt, name))
                {
                    unsafe { args.SetHandled(true)? };
                    state.emit(Event::Command(command));
                }
                Ok(())
            })),
            &mut token,
        )?;

        // Le zoom : changé par nous ou par Ctrl+molette dans la page.
        let state = self.clone();
        controller.add_ZoomFactorChanged(
            &ZoomFactorChangedEventHandler::create(Box::new(move |controller, _| {
                let mut factor = 1.0f64;
                if let Some(controller) = controller {
                    if unsafe { controller.ZoomFactor(&mut factor) }.is_ok() {
                        state.emit(Event::Zoom { id, factor });
                    }
                }
                Ok(())
            })),
            &mut token,
        )?;

        let state = self.clone();
        controller.add_GotFocus(
            &FocusChangedEventHandler::create(Box::new(move |_, _| {
                state.emit(Event::PageFocused { id });
                Ok(())
            })),
            &mut token,
        )?;
        Ok(())
    }
}

/// Les fichiers qui s'exécutent d'un double-clic. Pour eux, la bulle du
/// moteur reste affichée : c'est elle qui avertit d'un fichier dangereux
/// (SmartScreen) et demande de le garder ; le panneau suit quand même.
fn needs_confirmation(path: &str) -> bool {
    const RISKY: [&str; 43] = [
        "exe", "msi", "msix", "msixbundle", "appx", "appxbundle", "bat", "cmd", "com", "scr",
        "ps1", "vbs", "vbe", "js", "jse", "wsf", "hta", "jar", "lnk", "reg", "dll", "cpl",
        "msc", "pif",
        // Ce qui se monte, s'installe ou mène ailleurs d'un double clic.
        "iso", "img", "vhd", "vhdx", "url", "website", "chm", "msp", "mst", "application",
        "appref-ms", "appinstaller", "settingcontent-ms", "diagcab", "xll", "wsh", "library-ms",
        "search-ms", "rdp",
    ];
    std::path::Path::new(path)
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| RISKY.iter().any(|risky| extension.eq_ignore_ascii_case(risky)))
}

/// La taille annoncée d'un téléchargement ; le serveur ne la donne pas toujours.
fn download_total(operation: &ICoreWebView2DownloadOperation) -> Option<u64> {
    let mut total = -1i64;
    unsafe {
        let _ = operation.TotalBytesToReceive(&mut total);
    }
    (total > 0).then_some(total as u64)
}

fn read_stream(stream: IStream) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        let mut read = 0u32;
        let result = unsafe {
            stream.Read(chunk.as_mut_ptr() as *mut _, chunk.len() as u32, Some(&mut read))
        };
        if result.is_err() || read == 0 {
            break;
        }
        bytes.extend_from_slice(&chunk[..read as usize]);
        if bytes.len() > 1 << 20 {
            return None;
        }
    }
    (!bytes.is_empty()).then_some(bytes)
}

/// Lit une photographie de page depuis le début de son flux.
fn read_capture(stream: &IStream) -> Option<Vec<u8>> {
    unsafe { stream.Seek(0, STREAM_SEEK_SET, None).ok()? };
    let mut bytes = Vec::new();
    let mut chunk = vec![0u8; 1 << 16];
    loop {
        let mut read = 0u32;
        let result = unsafe { stream.Read(chunk.as_mut_ptr() as *mut _, chunk.len() as u32, Some(&mut read)) };
        if result.is_err() || read == 0 {
            break;
        }
        bytes.extend_from_slice(&chunk[..read as usize]);
        if bytes.len() > 48 << 20 {
            return None;
        }
    }
    (!bytes.is_empty()).then_some(bytes)
}

// ---------- extensions ----------
//
// Vela charge dans le profil les extensions décompressées qu'il trouve dans
// `<données>/Extensions` (aujourd'hui : uBlock Origin Lite, le bloqueur de
// publicité, installé par `blocker.rs`).
//
// WebView2 garde une extension d'un lancement à l'autre, mais peut aussi la
// retirer (dossier modifié, profil refait). À chaque démarrage, on demande
// donc au profil ce qu'il a réellement, et on ajoute ce qui manque. Un ajout
// qui échoue est retenté, et tout est écrit dans le journal.
fn extension_objects(list: &ICoreWebView2BrowserExtensionList) -> Vec<ICoreWebView2BrowserExtension> {
    let mut count = 0u32;
    unsafe {
        let _ = list.Count(&mut count);
        (0..count).filter_map(|index| list.GetValueAtIndex(index).ok()).collect()
    }
}

fn read_extensions(list: &ICoreWebView2BrowserExtensionList) -> Vec<ExtensionState> {
    extension_objects(list)
        .into_iter()
        .map(|extension| {
            let mut enabled = BOOL::default();
            unsafe {
                let _ = extension.IsEnabled(&mut enabled);
            }
            ExtensionState {
                id: pwstr(|value| unsafe { extension.Id(value) }),
                name: pwstr(|value| unsafe { extension.Name(value) }),
                enabled: enabled.as_bool(),
            }
        })
        .collect()
}

/// Les fenêtres visibles de premier niveau que le processus du navigateur
/// possède. Les pages de Vela n'en sont pas : elles vivent dans son cadre.
fn browser_windows(process: u32) -> Vec<isize> {
    unsafe extern "system" fn visit(hwnd: HWND, data: LPARAM) -> BOOL {
        let (process, found) = unsafe { &mut *(data.0 as *mut (u32, Vec<isize>)) };
        let mut owner = 0u32;
        unsafe {
            GetWindowThreadProcessId(hwnd, Some(&mut owner));
            if owner == *process && IsWindowVisible(hwnd).as_bool() {
                let mut class = [0u16; 64];
                let length = GetClassNameW(hwnd, &mut class).max(0) as usize;
                if String::from_utf16_lossy(&class[..length]) == "Chrome_WidgetWin_1" {
                    found.push(hwnd.0 as isize);
                }
            }
        }
        BOOL(1)
    }
    let mut data = (process, Vec::new());
    unsafe {
        let _ = EnumWindows(Some(visit), LPARAM(&mut data as *mut _ as isize));
    }
    data.1
}

/// Pendant quelques secondes, referme toute nouvelle fenêtre que le
/// navigateur ouvrirait de lui-même (la page d'adieu d'une extension qu'on
/// retire) : rien ne doit surgir hors de Vela.
fn close_stray_windows(process: u32) {
    let before = browser_windows(process);
    std::thread::spawn(move || {
        let end = Instant::now() + Duration::from_secs(6);
        while Instant::now() < end {
            for window in browser_windows(process) {
                if !before.contains(&window) {
                    unsafe {
                        let hwnd = HWND(window as *mut _);
                        let _ = ShowWindow(hwnd, SW_HIDE);
                        let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
                    }
                    mark("moteur : fenêtre ouverte par une extension refermée");
                }
            }
            std::thread::sleep(Duration::from_millis(8));
        }
    });
}

/// Enlève du registre les lignes d'une extension (`dossier<TAB>version<TAB>id`).
fn forget_in_ledger(ledger: &std::path::Path, id: &str) {
    let suffix = format!("\t{id}");
    let kept: Vec<String> = std::fs::read_to_string(ledger)
        .unwrap_or_default()
        .lines()
        .filter(|line| !line.ends_with(suffix.as_str()))
        .map(str::to_string)
        .collect();
    let _ = std::fs::write(ledger, kept.iter().map(|line| format!("{line}\n")).collect::<String>());
}

impl State {
    fn extensions_folder(&self) -> Option<PathBuf> {
        // Le profil privé est un dossier temporaire : ses extensions viennent
        // du dossier de Vela.
        if self.private {
            return crate::blocker::folder().parent().map(PathBuf::from);
        }
        crate::dev::var("VELA_EXTENSIONS_DIR")
            .map(PathBuf::from)
            .or_else(|| self.profile.parent().map(|data| data.join("Extensions")))
    }

    fn sync_extensions(self: Rc<Self>) {
        let Some(profile) = self.extensions.borrow().clone() else {
            return;
        };
        let state = self.clone();
        let handler = ProfileGetBrowserExtensionsCompletedHandler::create(Box::new(
            move |result, list| {
                let mut installed = Vec::new();
                if let (Ok(()), Some(list)) = (result, list) {
                    installed = read_extensions(&list);
                }
                state.emit(Event::Extensions(installed.clone()));
                state.clone().add_missing_extensions(installed.into_iter().map(|e| (e.id, e.name)).collect());
                Ok(())
            },
        ));
        if let Err(error) = unsafe { profile.GetBrowserExtensions(&handler) } {
            mark(&format!("ECHEC liste des extensions : {error}"));
        }
    }

    fn add_missing_extensions(self: Rc<Self>, installed: Vec<(String, String)>) {
        let Some(profile) = self.extensions.borrow().clone() else {
            return;
        };
        let Some(folder) = self.extensions_folder() else {
            return;
        };
        let Ok(entries) = std::fs::read_dir(&folder) else {
            mark(&format!("extensions : pas de dossier {}", folder.display()));
            return;
        };
        // Le registre : dossier, version, identifiant donné par le moteur.
        let ledger = self.profile.join("vela-extensions.txt");
        let known = std::fs::read_to_string(&ledger).unwrap_or_default();
        for entry in entries.flatten() {
            let path = entry.path();
            // En navigation privée, seulement le bloqueur de publicité.
            if self.private && path != crate::blocker::folder() {
                continue;
            }
            let Ok(manifest) = std::fs::read_to_string(path.join("manifest.json")) else {
                continue;
            };
            let version = manifest
                .lines()
                .find(|line| line.contains("\"version\""))
                .unwrap_or("")
                .trim()
                .to_string();
            let key = format!("{}\t{}\t", path.display(), version);
            let present = known
                .lines()
                .filter_map(|line| line.strip_prefix(key.as_str()))
                .find_map(|id| installed.iter().find(|(installed_id, _)| installed_id == id));
            if let Some((id, name)) = present {
                mark(&format!("extension présente : {name}"));
                self.clone().extension_ready(id.clone(), name.clone());
                continue;
            }

            let state = self.clone();
            let ledger = ledger.clone();
            let folder_name = entry.file_name().to_string_lossy().to_string();
            let prefix = format!("{}\t", path.display());
            let handler = ProfileAddBrowserExtensionCompletedHandler::create(Box::new(
                move |result, extension| {
                    match (result, extension) {
                        (Ok(()), Some(extension)) => {
                            let id = pwstr(|value| unsafe { extension.Id(value) });
                            let name = pwstr(|value| unsafe { extension.Name(value) });
                            mark(&format!("extension chargée : {name} ({folder_name})"));
                            let mut lines: Vec<String> = std::fs::read_to_string(&ledger)
                                .unwrap_or_default()
                                .lines()
                                .filter(|line| !line.starts_with(prefix.as_str()))
                                .map(str::to_string)
                                .collect();
                            lines.push(format!("{key}{id}"));
                            let _ = std::fs::write(&ledger, lines.join("\n") + "\n");
                            state.clone().extension_ready(id, name);
                        }
                        (result, _) => {
                            mark(&format!("ECHEC extension {folder_name} : {result:?}"));
                            state.retry_extensions();
                        }
                    }
                    Ok(())
                },
            ));
            if let Err(error) =
                unsafe { profile.AddBrowserExtension(&HSTRING::from(path.as_os_str()), &handler) }
            {
                mark(&format!("ECHEC ajout d'extension : {error}"));
                self.retry_extensions();
            }
        }
    }

    fn extension_ready(self: Rc<Self>, id: String, name: String) {
        if name.to_lowercase().contains("ublock") {
            *self.blocker.borrow_mut() = Some(id.clone());
            self.clone().configure_blocker();
        }
        self.publish_extensions();
    }

    /// Relit le profil et dit à l'interface ce qu'il a, avec l'état de chaque extension.
    fn publish_extensions(self: Rc<Self>) {
        let Some(profile) = self.extensions.borrow().clone() else {
            return;
        };
        let state = self.clone();
        let handler = ProfileGetBrowserExtensionsCompletedHandler::create(Box::new(move |result, list| {
            if let (Ok(()), Some(list)) = (result, list) {
                state.emit(Event::Extensions(read_extensions(&list)));
            }
            Ok(())
        }));
        if let Err(error) = unsafe { profile.GetBrowserExtensions(&handler) } {
            mark(&format!("ECHEC liste des extensions : {error}"));
        }
    }

    /// Retrouve une extension du profil par son identifiant et lui applique `action`.
    fn with_extension(
        self: Rc<Self>,
        id: String,
        action: impl FnOnce(Rc<Self>, ICoreWebView2BrowserExtension) + 'static,
    ) {
        let Some(profile) = self.extensions.borrow().clone() else {
            return;
        };
        let state = self.clone();
        let handler = ProfileGetBrowserExtensionsCompletedHandler::create(Box::new(move |result, list| {
            let found = match (result, list) {
                (Ok(()), Some(list)) => extension_objects(&list).into_iter().find(|extension| pwstr(|value| unsafe { extension.Id(value) }) == id),
                _ => None,
            };
            match found {
                Some(extension) => action(state, extension),
                None => mark(&format!("extension {id} : introuvable dans le profil")),
            }
            Ok(())
        }));
        if let Err(error) = unsafe { profile.GetBrowserExtensions(&handler) } {
            mark(&format!("ECHEC liste des extensions : {error}"));
        }
    }

    /// Règle le bloqueur comme demandé, dès que lui et le réglage sont là.
    ///
    /// uBlock Origin Lite n'offre pas d'interface de programmation pour ça :
    /// on ouvre sa page d'options dans une page cachée, et on y envoie les
    /// messages qu'elle envoie elle-même quand on y clique.
    fn configure_blocker(self: Rc<Self>) {
        let Some(id) = self.blocker.borrow().clone() else {
            return;
        };
        let Some((level, lists)) = self.blocker_config.borrow().clone() else {
            return;
        };
        let Some(environment) = self.environment.borrow().clone() else {
            return;
        };
        let state = self.clone();
        let handler = CreateCoreWebView2ControllerCompletedHandler::create(Box::new(
            move |result, controller| {
                result?;
                let controller = controller.ok_or(windows::core::Error::from(E_POINTER))?;
                let webview = unsafe { controller.CoreWebView2()? };
                unsafe { controller.SetIsVisible(false)? };
                let script = crate::blocker::configure_script(level, &lists);
                let parameters = serde_json::json!({
                    "expression": script,
                    "awaitPromise": true,
                    "returnByValue": true,
                })
                .to_string();
                let done = state.clone();
                let mut token = 0i64;
                unsafe {
                    webview.add_NavigationCompleted(
                        &NavigationCompletedEventHandler::create(Box::new(move |webview, _| {
                            let Some(webview) = webview else { return Ok(()) };
                            let done = done.clone();
                            let finished = CallDevToolsProtocolMethodCompletedHandler::create(
                                Box::new(move |result, json| {
                                    let answer: String = json.chars().take(200).collect();
                                    mark(&format!("bloqueur réglé : {result:?} {answer}"));
                                    // La page cachée ne peut pas être fermée d'ici, depuis
                                    // son propre rappel : la boucle de messages s'en charge.
                                    unsafe {
                                        let _ = PostThreadMessageW(done.thread, WM_SERVICE_DONE, WPARAM(0), LPARAM(0));
                                    }
                                    Ok(())
                                }),
                            );
                            webview.CallDevToolsProtocolMethod(
                                &HSTRING::from("Runtime.evaluate"),
                                &HSTRING::from(parameters.as_str()),
                                &finished,
                            )
                        })),
                        &mut token,
                    )?;
                    webview.Navigate(&HSTRING::from(format!(
                        "chrome-extension://{id}/dashboard.html"
                    )))?;
                }
                *state.service.borrow_mut() = Some(controller);
                Ok(())
            },
        ));
        let parent = HWND(self.frame.hwnd() as *mut _);
        if let Err(error) = unsafe { environment.CreateCoreWebView2Controller(parent, &handler) } {
            mark(&format!("ECHEC réglage du bloqueur : {error}"));
        }
    }

    /// Réessaie dans deux secondes, trois fois au plus.
    fn retry_extensions(&self) {
        let tries = self.extension_tries.get();
        if tries >= 3 {
            return;
        }
        self.extension_tries.set(tries + 1);
        let thread = self.thread;
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_secs(2));
            unsafe {
                let _ = PostThreadMessageW(thread, WM_EXTENSIONS, WPARAM(0), LPARAM(0));
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::loads_again;

    #[test]
    fn only_a_page_loading_again_is_noted() {
        assert_eq!(loads_again(true, "https://a.example/", "https://a.example/"), Some("se recharge"));
        assert_eq!(loads_again(false, "https://a.example/#top", "https://a.example/"), Some("ouvre encore la même adresse"));
        assert_eq!(loads_again(false, "https://a.example/", "https://a.example/b"), None);
        assert_eq!(loads_again(false, "", "https://a.example/"), None);
    }
}
