//! Le côté CEF : un navigateur Chromium par onglet, chacun dans une fenêtre
//! enfant du cadre de page.
//!
//! CEF tourne ici avec sa propre boucle de messages sur son propre fil
//! (`multi_threaded_message_loop`), pour laisser à gpui la boucle du fil
//! principal. Tout ce qui est partagé entre les deux fils passe par [`Shared`].

use std::sync::{Arc, Mutex};

use cef::*;
use vela_shell::trace::mark;
use windows::Win32::{
    Foundation::HWND as WinHwnd,
    UI::WindowsAndMessaging::{
        SetWindowPos, ShowWindowAsync, SWP_ASYNCWINDOWPOS, SWP_NOACTIVATE, SWP_NOZORDER, SW_HIDE,
        SW_SHOW,
    },
};

struct TabState {
    url: String,
    wanted: bool,
    requested: bool,
    hwnd: isize,
}

struct State {
    context_ready: bool,
    frame: isize,
    size: (i32, i32),
    active: usize,
    tabs: Vec<TabState>,
}

pub struct Shared {
    state: Mutex<State>,
    alloy: bool,
}

impl Shared {
    pub fn new(urls: &[String], eager: bool, alloy: bool) -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new(State {
                context_ready: false,
                frame: 0,
                size: (0, 0),
                active: 0,
                tabs: urls
                    .iter()
                    .enumerate()
                    .map(|(index, url)| TabState {
                        url: url.clone(),
                        wanted: eager || index == 0,
                        requested: false,
                        hwnd: 0,
                    })
                    .collect(),
            }),
            alloy,
        })
    }

    /// Le cadre de page existe : les onglets peuvent être créés dedans.
    pub fn set_frame(self: &Arc<Self>, frame: isize) {
        self.state.lock().unwrap().frame = frame;
        self.pump();
    }

    fn context_initialized(self: &Arc<Self>) {
        self.state.lock().unwrap().context_ready = true;
        self.pump();
    }

    /// Crée les navigateurs voulus qui ne l'ont pas encore été, dès que CEF
    /// et le cadre sont tous les deux prêts.
    fn pump(self: &Arc<Self>) {
        let mut to_create = Vec::new();
        let (frame, size) = {
            let mut state = self.state.lock().unwrap();
            if !state.context_ready || state.frame == 0 {
                return;
            }
            for (index, tab) in state.tabs.iter_mut().enumerate() {
                if tab.wanted && !tab.requested {
                    tab.requested = true;
                    to_create.push((index, tab.url.clone()));
                }
            }
            (state.frame, state.size)
        };

        for (index, url) in to_create {
            let window_info = WindowInfo {
                runtime_style: if self.alloy {
                    RuntimeStyle::ALLOY
                } else {
                    RuntimeStyle::CHROME
                },
                ..Default::default()
            }
            .set_as_child(
                sys::HWND(frame as *mut _),
                &Rect {
                    x: 0,
                    y: 0,
                    width: size.0.max(1),
                    height: size.1.max(1),
                },
            );
            let mut client = TabClient::new(self.clone(), index);
            let created = browser_host_create_browser(
                Some(&window_info),
                Some(&mut client),
                Some(&CefString::from(url.as_str())),
                Some(&BrowserSettings::default()),
                None,
                None,
            );
            if created != 1 {
                mark(&format!("ECHEC création du navigateur CEF pour {url}"));
            }
        }
    }

    fn browser_created(&self, index: usize, hwnd: isize) {
        let (active, size) = {
            let mut state = self.state.lock().unwrap();
            if let Some(tab) = state.tabs.get_mut(index) {
                tab.hwnd = hwnd;
            }
            (state.active, state.size)
        };
        if index == 0 {
            mark("CEF : navigateur du premier onglet créé");
        }
        place(hwnd, size);
        show(hwnd, index == active);
    }

    fn url_of(&self, index: usize) -> String {
        self.state
            .lock()
            .unwrap()
            .tabs
            .get(index)
            .map(|tab| tab.url.clone())
            .unwrap_or_default()
    }

    pub fn resize(&self, width: i32, height: i32) {
        let handles: Vec<isize> = {
            let mut state = self.state.lock().unwrap();
            state.size = (width, height);
            state.tabs.iter().map(|tab| tab.hwnd).collect()
        };
        for hwnd in handles {
            place(hwnd, (width, height));
        }
    }

    pub fn select(self: &Arc<Self>, index: usize) {
        let handles: Vec<isize> = {
            let mut state = self.state.lock().unwrap();
            state.active = index;
            if let Some(tab) = state.tabs.get_mut(index) {
                tab.wanted = true;
            }
            state.tabs.iter().map(|tab| tab.hwnd).collect()
        };
        self.pump();
        for (other, hwnd) in handles.into_iter().enumerate() {
            show(hwnd, other == index);
        }
    }
}

/// Asynchrone : la fenêtre appartient au fil de CEF, pas au nôtre.
fn place(hwnd: isize, size: (i32, i32)) {
    if hwnd == 0 {
        return;
    }
    unsafe {
        let _ = SetWindowPos(
            WinHwnd(hwnd as *mut _),
            None,
            0,
            0,
            size.0,
            size.1,
            SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS,
        );
    }
}

fn show(hwnd: isize, visible: bool) {
    if hwnd == 0 {
        return;
    }
    unsafe {
        let _ = ShowWindowAsync(
            WinHwnd(hwnd as *mut _),
            if visible { SW_SHOW } else { SW_HIDE },
        );
    }
}

wrap_app! {
    pub struct VelaApp {
        shared: Arc<Shared>,
        mute: bool,
    }

    impl App {
        fn on_before_command_line_processing(
            &self,
            _process_type: Option<&CefString>,
            command_line: Option<&mut CommandLine>,
        ) {
            let Some(command_line) = command_line else {
                return;
            };
            if self.mute {
                command_line.append_switch(Some(&CefString::from("mute-audio")));
            }
            if vela_shell::dev_background() {
                // Hors écran, Chromium croirait la page cachée et cesserait de la dessiner.
                // Ajouté à la liste existante : la remplacer rallumerait les
                // fonctions que CEF éteint lui-même, et il plante.
                let name = CefString::from("disable-features");
                let existing =
                    CefString::from(&command_line.switch_value(Some(&name))).to_string();
                let value = if existing.is_empty() {
                    "CalculateNativeWinOcclusion".to_string()
                } else {
                    format!("{existing},CalculateNativeWinOcclusion")
                };
                command_line
                    .append_switch_with_value(Some(&name), Some(&CefString::from(value.as_str())));
            }
        }

        fn browser_process_handler(&self) -> Option<BrowserProcessHandler> {
            Some(VelaBrowserProcessHandler::new(self.shared.clone()))
        }
    }
}

wrap_browser_process_handler! {
    struct VelaBrowserProcessHandler {
        shared: Arc<Shared>,
    }

    impl BrowserProcessHandler {
        fn on_context_initialized(&self) {
            mark("CEF : contexte initialisé");
            self.shared.context_initialized();
        }
    }
}

wrap_client! {
    struct TabClient {
        shared: Arc<Shared>,
        index: usize,
    }

    impl Client {
        fn life_span_handler(&self) -> Option<LifeSpanHandler> {
            Some(TabLifeSpan::new(self.shared.clone(), self.index))
        }

        fn load_handler(&self) -> Option<LoadHandler> {
            Some(TabLoad::new(self.shared.clone(), self.index))
        }
    }
}

wrap_life_span_handler! {
    struct TabLifeSpan {
        shared: Arc<Shared>,
        index: usize,
    }

    impl LifeSpanHandler {
        fn on_after_created(&self, browser: Option<&mut Browser>) {
            let hwnd = browser
                .and_then(|browser| browser.host())
                .map(|host| host.window_handle().0 as isize)
                .unwrap_or(0);
            self.shared.browser_created(self.index, hwnd);
        }
    }
}

wrap_load_handler! {
    struct TabLoad {
        shared: Arc<Shared>,
        index: usize,
    }

    impl LoadHandler {
        fn on_loading_state_change(
            &self,
            _browser: Option<&mut Browser>,
            is_loading: ::std::os::raw::c_int,
            _can_go_back: ::std::os::raw::c_int,
            _can_go_forward: ::std::os::raw::c_int,
        ) {
            if is_loading == 0 {
                mark(&format!("page chargée : {}", self.shared.url_of(self.index)));
            }
        }
    }
}
