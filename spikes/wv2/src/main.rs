#![windows_subsystem = "windows"]
//! Prototype : la fenêtre de Vela (gpui) autour de WebView2, le moteur d'Edge
//! déjà installé avec Windows. Un contrôleur WebView2 par onglet, tous dans le
//! même environnement (un seul processus navigateur).
//!
//! Variables utiles aux essais :
//! - `VELA_PROFILE_DIR` : dossier de profil (sinon `%LOCALAPPDATA%\Vela\spike-wv2`)
//! - `VELA_DEBUG_PORT`  : ouvre le protocole DevTools sur ce port (essais seulement)
//! - `VELA_EAGER=1`     : charge tous les onglets au démarrage
//! - `VELA_MUTE=1`      : coupe le son
//! - `VELA_TRACE`       : fichier où écrire les repères de temps

use std::{
    cell::{Cell, RefCell},
    path::PathBuf,
    rc::Rc,
};

use gpui::{prelude::*, App, Application};
use vela_shell::{prepare_window, trace::mark, window_options, PageFrame, PageHost, Shell, TabInfo};
use webview2_com::{
    CoreWebView2EnvironmentOptions, CreateCoreWebView2ControllerCompletedHandler,
    CreateCoreWebView2EnvironmentCompletedHandler, Microsoft::Web::WebView2::Win32::*,
    NavigationCompletedEventHandler,
};
use windows::{
    core::{Interface, HSTRING, PCWSTR},
    Win32::Foundation::{E_POINTER, HWND, RECT},
};

struct Tab {
    url: String,
    requested: bool,
    controller: Option<ICoreWebView2Controller>,
}

struct Inner {
    frame: isize,
    environment: RefCell<Option<ICoreWebView2Environment>>,
    tabs: RefCell<Vec<Tab>>,
    active: Cell<usize>,
    size: Cell<(i32, i32)>,
}

#[derive(Clone)]
struct Wv2Host(Rc<Inner>);

fn env_flag(name: &str) -> bool {
    std::env::var(name).is_ok_and(|value| value == "1")
}

fn profile_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("VELA_PROFILE_DIR") {
        return PathBuf::from(dir);
    }
    let base = std::env::var_os("LOCALAPPDATA").map_or_else(std::env::temp_dir, PathBuf::from);
    base.join("Vela").join("spike-wv2")
}

impl Wv2Host {
    fn new(frame: isize, urls: &[String]) -> Self {
        let host = Self(Rc::new(Inner {
            frame,
            environment: RefCell::new(None),
            tabs: RefCell::new(
                urls.iter()
                    .map(|url| Tab {
                        url: url.clone(),
                        requested: false,
                        controller: None,
                    })
                    .collect(),
            ),
            active: Cell::new(0),
            size: Cell::new((0, 0)),
        }));
        if let Err(error) = host.start() {
            mark(&format!("ECHEC environnement WebView2 : {error}"));
        }
        host
    }

    fn start(&self) -> windows::core::Result<()> {
        let mut arguments = Vec::new();
        if let Ok(port) = std::env::var("VELA_DEBUG_PORT") {
            arguments.push(format!("--remote-debugging-port={port}"));
        }
        if env_flag("VELA_MUTE") {
            arguments.push("--mute-audio".to_string());
        }
        if vela_shell::dev_background() {
            // Hors écran, Chromium croirait la page cachée et cesserait de la dessiner.
            arguments.push("--disable-features=CalculateNativeWinOcclusion".to_string());
        }

        let options = CoreWebView2EnvironmentOptions::default();
        unsafe { options.set_additional_browser_arguments(arguments.join(" ")) };
        let options: ICoreWebView2EnvironmentOptions = options.into();

        let host = self.clone();
        let handler = CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(
            move |result, environment| {
                result?;
                let environment = environment.ok_or(windows::core::Error::from(E_POINTER))?;
                mark("WebView2 : environnement prêt");
                *host.0.environment.borrow_mut() = Some(environment);
                if env_flag("VELA_EAGER") {
                    let count = host.0.tabs.borrow().len();
                    for index in 0..count {
                        host.ensure_tab(index);
                    }
                } else {
                    host.ensure_tab(host.0.active.get());
                }
                Ok(())
            },
        ));

        let user_data = HSTRING::from(profile_dir().as_os_str());
        unsafe {
            CreateCoreWebView2EnvironmentWithOptions(
                PCWSTR::null(),
                &user_data,
                &options,
                &handler,
            )
        }
    }

    /// Crée le contrôleur de l'onglet s'il ne l'a pas encore été.
    fn ensure_tab(&self, index: usize) {
        let Some(environment) = self.0.environment.borrow().clone() else {
            return;
        };
        let url = {
            let mut tabs = self.0.tabs.borrow_mut();
            let Some(tab) = tabs.get_mut(index) else {
                return;
            };
            if tab.requested {
                return;
            }
            tab.requested = true;
            tab.url.clone()
        };

        let host = self.clone();
        let handler = CreateCoreWebView2ControllerCompletedHandler::create(Box::new(
            move |result, controller| {
                result?;
                let controller = controller.ok_or(windows::core::Error::from(E_POINTER))?;
                if index == 0 {
                    mark("WebView2 : contrôleur du premier onglet prêt");
                }
                let (width, height) = host.0.size.get();
                unsafe {
                    controller.SetBounds(RECT {
                        left: 0,
                        top: 0,
                        right: width,
                        bottom: height,
                    })?;
                    controller.SetIsVisible(index == host.0.active.get())?;

                    let webview = controller.CoreWebView2()?;
                    // Enregistrement des mots de passe et remplissage des
                    // formulaires : coupés par défaut dans WebView2.
                    if let Ok(settings) = webview.Settings()?.cast::<ICoreWebView2Settings4>() {
                        settings.SetIsPasswordAutosaveEnabled(true)?;
                        settings.SetIsGeneralAutofillEnabled(true)?;
                    }

                    let mut token = 0i64;
                    let done_url = url.clone();
                    webview.add_NavigationCompleted(
                        &NavigationCompletedEventHandler::create(Box::new(
                            move |_sender, _args| {
                                mark(&format!("page chargée : {done_url}"));
                                Ok(())
                            },
                        )),
                        &mut token,
                    )?;
                    webview.Navigate(&HSTRING::from(url.as_str()))?;
                }
                if let Some(tab) = host.0.tabs.borrow_mut().get_mut(index) {
                    tab.controller = Some(controller);
                }
                Ok(())
            },
        ));

        let result = unsafe {
            environment.CreateCoreWebView2Controller(HWND(self.0.frame as *mut _), &handler)
        };
        if let Err(error) = result {
            mark(&format!("ECHEC contrôleur WebView2 : {error}"));
        }
    }
}

impl PageHost for Wv2Host {
    fn resize(&self, width: i32, height: i32) {
        self.0.size.set((width, height));
        for tab in self.0.tabs.borrow().iter() {
            if let Some(controller) = &tab.controller {
                unsafe {
                    let _ = controller.SetBounds(RECT {
                        left: 0,
                        top: 0,
                        right: width,
                        bottom: height,
                    });
                }
            }
        }
    }

    fn select(&self, index: usize) {
        self.0.active.set(index);
        self.ensure_tab(index);
        for (other, tab) in self.0.tabs.borrow().iter().enumerate() {
            if let Some(controller) = &tab.controller {
                unsafe {
                    let _ = controller.SetIsVisible(other == index);
                }
            }
        }
    }
}

fn main() {
    mark("main");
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

    let application = Application::new();
    mark("gpui : Application::new() rendu");
    application.run(move |cx: &mut App| {
        mark("gpui : entrée dans run");
        let options = window_options(cx);
        cx.open_window(options, |window, cx| {
            mark("gpui : fenêtre créée (dans open_window)");
            let frame = Rc::new(PageFrame::new(prepare_window(window)));
            let host = Wv2Host::new(frame.hwnd(), &urls);
            let tabs = urls.iter().map(|url| TabInfo::from_url(url)).collect();
            cx.new(|_cx| Shell::new(frame, Rc::new(host), tabs, "WebView2"))
        })
        .expect("ouverture de la fenêtre");
        mark("fenêtre gpui ouverte");
        vela_shell::after_open(cx);
    });
}
