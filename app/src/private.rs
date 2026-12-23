//! La fenêtre de navigation privée (Ctrl+Maj+N).
//!
//! Une fenêtre gpui de plus, avec son propre moteur : un second environnement
//! WebView2 sur un fil à lui, dont les pages sont InPrivate et dont le profil
//! est un dossier temporaire. Rien n'est écrit dans les données de Vela : ni
//! session, ni historique, ni compte, ni réglages (voir `Browser::private`).
//! Fermer la fenêtre ferme le moteur et efface le dossier ; Vela ne quitte que
//! quand sa dernière fenêtre, privée ou non, est fermée.

use std::rc::Rc;

use gpui::{prelude::*, App, Focusable};
use vela_shell::{dev_background, prepare_window, trace::mark, window_options};

use crate::{
    browser::Browser,
    dev::t,
    engine::{self, Cmd, Engine},
    keys::Command,
    store::{SavedSpace, Session},
};

/// Ouvre une fenêtre privée, avec un onglet vide et la barre de commande.
pub fn open(cx: &mut App) {
    mark("fenêtre privée : ouverture");
    let (engine, events) = Engine::start(engine::private_profile_dir(), crate::engine_arguments(), true);
    // Personne n'écrit dans ce canal : les liens venus de Windows vont toujours
    // à la fenêtre normale.
    let (_, urls) = futures::channel::mpsc::unbounded();
    let session = Session {
        spaces: vec![SavedSpace {
            id: "private".into(),
            name: t("Privé", "Private").into(),
            icon: String::new(),
            color: String::new(),
            folded: false,
        }],
        next_id: 1,
        ..Session::default()
    };
    let options = window_options(cx);
    let opened = cx.open_window(options, |window, cx| {
        let hwnd = prepare_window(window);
        engine.send(Cmd::Attach { parent: hwnd });
        let engine = Rc::new(engine);
        let browser = cx.new(|cx| Browser::new(engine, events, urls, session, Default::default(), hwnd, true, window, cx));
        window.focus(&browser.focus_handle(cx));
        browser.update(cx, |browser, cx| browser.run(Command::NewTab, window, cx));
        browser
    });
    let Ok(opened) = opened else {
        mark("fenêtre privée : échec");
        return;
    };
    if !dev_background() {
        cx.activate(true);
        // La fenêtre est créée cachée : on l'affiche maintenant que l'interface existe.
        let _ = opened.update(cx, |_, window, _| window.activate_window());
    }
}
