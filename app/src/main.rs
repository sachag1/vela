//! Vela : un navigateur pour Windows, dans l'esprit d'Arc et de Zen.
//!
//! Le démarrage est ordonné pour la vitesse : le moteur part en premier, sur
//! son propre fil, et charge la page active pendant que gpui s'initialise
//! (près d'une demi-seconde à lui seul). Voir `engine.rs`.
#![windows_subsystem = "windows"]

mod account;
mod blocker;
mod brain;
mod browser;
mod capture;
mod command_bar;
mod default_browser;
mod dev;
mod downloads;
mod engine;
mod extensions;
mod import;
mod import_arc;
mod instance;
mod keys;
mod link_rules;
mod markdown;
mod one_line;
mod pip;
mod private;
mod recall;
mod safe;
mod settings;
mod store;
mod sync;
mod translate;
mod tweaks;
mod text_input;
mod tour;
mod update;
mod whats_new;
mod zoom;

use std::{path::PathBuf, rc::Rc};

use gpui::{prelude::*, App, Application, Focusable};
use vela_shell::{after_open, dev_background, prepare_window, trace::mark, window_options};

use crate::{
    browser::Browser,
    engine::{Cmd, Engine},
    store::Session,
};

/// Les arguments du moteur, communs à la fenêtre normale et aux fenêtres privées.
pub fn engine_arguments() -> Vec<String> {
    let mut arguments = Vec::new();
    if std::env::var("VELA_MUTE").is_ok_and(|value| value == "1") {
        arguments.push("--mute-audio".to_string());
    }
    // Essais : une page de test lit son média sans qu'on clique dessus.
    if dev::var("VELA_AUTOPLAY").is_some_and(|value| value == "1") {
        arguments.push("--autoplay-policy=no-user-gesture-required".to_string());
    }
    if let Some(port) = dev::var("VELA_DEBUG_PORT") {
        arguments.push(format!("--remote-debugging-port={port}"));
    }
    if dev_background() {
        // Hors écran, Chromium croirait la page cachée et cesserait de la dessiner.
        arguments.push("--disable-features=CalculateNativeWinOcclusion".to_string());
    }
    arguments
}

fn main() {
    // Relancé par une mise à jour : laisser l'ancienne version finir, elle
    // tient encore le profil.
    if let Some(pid) = std::env::var("VELA_WAIT_PID").ok().and_then(|pid| pid.parse::<u32>().ok()) {
        use windows::Win32::{
            Foundation::CloseHandle,
            System::Threading::{OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE},
        };
        unsafe {
            if let Ok(process) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) {
                // (partir trop tôt, c'est trouver le profil encore pris et ne
                // rien ouvrir du tout)
                WaitForSingleObject(process, 30_000);
                let _ = CloseHandle(process);
            }
        }
    }
    // Une seule instance par dossier de données : deux Vela sur le même
    // profil s'écraseraient l'un l'autre leur session. Un second lancement
    // donne son adresse (un lien ouvert depuis Windows) au premier.
    let launch = instance::launch_url();
    let Some(_instance) = instance::claim() else {
        mark("déjà ouvert sur ce profil : adresse transmise, arrêt");
        instance::forward(launch.as_deref());
        return;
    };
    // Un journal par lancement, dans les données : ce qui s'est passé au
    // démarrage (moteur, extensions) s'y lit après coup. Vidé seulement une
    // fois l'instance acquise : un second lancement ne doit pas effacer le
    // journal de celle qui tourne.
    if std::env::var_os("VELA_TRACE").is_none() {
        let log = store::data_dir().join("vela.log");
        let _ = std::fs::create_dir_all(store::data_dir());
        let _ = std::fs::write(&log, "");
        // (avant l'écouteur d'instance, donc avant tout autre fil)
        unsafe { std::env::set_var("VELA_TRACE", &log) };
    }
    mark(&format!("main (Vela {})", update::current()));
    let urls = instance::listen(launch);
    default_browser::refresh();
    let settings = settings::Settings::load();
    dev::set_language(settings.language.as_deref());
    settings::set_theme(&settings.theme);
    let mut session = Session::load();
    // La session et sa copie de secours abîmées ensemble : la dernière journée gardée.
    if safe::damage("session.json") == Some(safe::Found::Lost)
        && let Some(kept) = browser::past_rescue()
    {
        session = kept;
    }
    let favorites = browser::Favorites::attach(&mut session);
    browser::past_start(&session);

    // Les restes d'une fenêtre privée d'un Vela fermé de force.
    engine::purge_private_profiles();
    let arguments = engine_arguments();
    let profile = std::env::var_os("VELA_PROFILE_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| store::data_dir().join("Profile"));
    let (engine, events) = Engine::start(profile, arguments, false);
    engine.send(Cmd::TrackingPrevention { strict: settings.strict_tracking });
    tweaks::startup(&engine);
    if let Some(tab) = session
        .active
        .and_then(|id| session.tabs.iter().find(|tab| tab.id == id))
    {
        engine.send(Cmd::Create {
            id: tab.id,
            url: tab.url.clone(),
        });
        engine.send(Cmd::Show { id: Some(tab.id) });
    }
    mark("moteur lancé");

    let application = Application::new();
    mark("gpui prêt");
    application.run(move |cx: &mut App| {
        // La police de Vela, incorporée : la même allure sur tous les PC.
        let fonts: [&'static [u8]; 3] = [
            include_bytes!("../assets/fonts/Geist-Regular.ttf"),
            include_bytes!("../assets/fonts/Geist-Medium.ttf"),
            include_bytes!("../assets/fonts/Geist-SemiBold.ttf"),
        ];
        let _ = cx
            .text_system()
            .add_fonts(fonts.into_iter().map(std::borrow::Cow::Borrowed).collect());
        text_input::bind_keys(cx);
        let options = window_options(cx);
        cx.open_window(options, |window, cx| {
            let hwnd = prepare_window(window);
            engine.send(Cmd::Attach { parent: hwnd });
            let engine = Rc::new(engine);
            let browser =
                cx.new(|cx| Browser::new(engine, events, urls, session, favorites, hwnd, false, window, cx));
            window.focus(&browser.focus_handle(cx));
            // Ce qui n'est écrit que de temps en temps (historique, favoris)
            // l'est une dernière fois avant de fermer.
            let closing = browser.downgrade();
            window.on_window_should_close(cx, move |_window, cx| {
                let _ = closing.update(cx, |browser, _cx| browser.save_all());
                true
            });
            browser
        })
        .expect("ouverture de la fenêtre");
        mark("fenêtre ouverte");
        after_open(cx);
    });
    engine::wait_private_cleanup();
}
