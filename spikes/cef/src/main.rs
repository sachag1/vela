#![windows_subsystem = "windows"]
//! Prototype : la fenêtre de Vela (gpui) autour de Chromium embarqué par CEF,
//! comme Orbit sur macOS, mais en style « Chrome » : sur Windows, CEF accepte
//! ce style dans une fenêtre enfant, ce qui garde les interfaces de Chrome
//! (enregistrement des mots de passe, passkeys) qu'Orbit doit recréer.
//!
//! Variables utiles aux essais :
//! - `VELA_PROFILE_DIR` : dossier de profil (sinon `%LOCALAPPDATA%\Vela\spike-cef`)
//! - `VELA_DEBUG_PORT`  : ouvre le protocole DevTools sur ce port (essais seulement)
//! - `VELA_EAGER=1`     : charge tous les onglets au démarrage
//! - `VELA_MUTE=1`      : coupe le son
//! - `VELA_CEF_STYLE=alloy` : style Alloy, pour comparer
//! - `VELA_TRACE`       : fichier où écrire les repères de temps

mod engine;

use std::{path::PathBuf, rc::Rc, sync::Arc};

use gpui::{prelude::*, App, Application};
use vela_shell::{prepare_window, trace::mark, window_options, PageFrame, PageHost, Shell, TabInfo};

struct CefHost(Arc<engine::Shared>);

impl PageHost for CefHost {
    fn resize(&self, width: i32, height: i32) {
        self.0.resize(width, height);
    }

    fn select(&self, index: usize) {
        self.0.select(index);
    }
}

fn env_flag(name: &str) -> bool {
    std::env::var(name).is_ok_and(|value| value == "1")
}

fn profile_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("VELA_PROFILE_DIR") {
        return PathBuf::from(dir);
    }
    let base = std::env::var_os("LOCALAPPDATA").map_or_else(std::env::temp_dir, PathBuf::from);
    base.join("Vela").join("spike-cef")
}

fn main() {
    let args = cef::args::Args::new();
    let _ = cef::api_hash(cef::sys::CEF_API_VERSION_LAST, 0);

    // Les processus enfants de Chromium (rendu, GPU, réseau) relancent ce même
    // exécutable : ils s'arrêtent ici.
    let code = cef::execute_process(
        Some(args.as_main_args()),
        None::<&mut cef::App>,
        std::ptr::null_mut(),
    );
    if code >= 0 {
        std::process::exit(code);
    }

    mark("main (processus navigateur)");
    let mut urls: Vec<String> = std::env::args()
        .skip(1)
        .filter(|arg| !arg.starts_with("--"))
        .collect();
    if urls.is_empty() {
        urls = [
            "https://example.com/",
            "https://www.youtube.com/",
            "https://github.com/",
            "https://fr.wikipedia.org/",
        ]
        .map(String::from)
        .to_vec();
    }

    let alloy = std::env::var("VELA_CEF_STYLE").is_ok_and(|style| style == "alloy");
    let shared = engine::Shared::new(&urls, env_flag("VELA_EAGER"), alloy);

    let profile = profile_dir();
    let _ = std::fs::create_dir_all(&profile);
    let profile = cef::CefString::from(profile.to_string_lossy().as_ref());
    let settings = cef::Settings {
        no_sandbox: 1,
        // gpui garde la boucle de messages du fil principal.
        multi_threaded_message_loop: 1,
        // Les deux égaux : le profil par défaut, enregistré sur le disque.
        root_cache_path: profile.clone(),
        cache_path: profile,
        remote_debugging_port: std::env::var("VELA_DEBUG_PORT")
            .ok()
            .and_then(|port| port.parse().ok())
            .unwrap_or(0),
        ..Default::default()
    };
    let mut app = engine::VelaApp::new(shared.clone(), env_flag("VELA_MUTE"));
    let initialized = cef::initialize(
        Some(args.as_main_args()),
        Some(&settings),
        Some(&mut app),
        std::ptr::null_mut(),
    );
    assert_eq!(initialized, 1, "CEF n'a pas démarré");
    mark("CEF : initialize() rendu");

    Application::new().run(move |cx: &mut App| {
        let options = window_options(cx);
        cx.open_window(options, |window, cx| {
            let frame = Rc::new(PageFrame::new(prepare_window(window)));
            shared.set_frame(frame.hwnd());
            let host = CefHost(shared.clone());
            let tabs = urls.iter().map(|url| TabInfo::from_url(url)).collect();
            let label = if alloy { "CEF · Alloy" } else { "CEF · Chrome" };
            cx.new(|_cx| Shell::new(frame, Rc::new(host), tabs, label))
        })
        .expect("ouverture de la fenêtre");
        mark("fenêtre gpui ouverte");
        vela_shell::after_open(cx);
    });

    cef::shutdown();
}
