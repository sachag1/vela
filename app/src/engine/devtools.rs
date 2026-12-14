//! Les questions posées à une page par le protocole DevTools, depuis un fil
//! de travail : la vidéo flottante et les captures (`pip.rs`, `capture.rs`).
//!
//! WebView2 n'accepte d'ordres que sur le fil du moteur. [`Devtools`] y envoie
//! chaque question et attend la réponse là d'où elle est posée : ce qui s'en
//! sert s'écrit comme une suite d'étapes ordinaires, sans bloquer ni
//! l'interface ni le moteur.

use std::{cell::Cell, rc::Rc, sync::mpsc, time::Duration};

use serde_json::Value;
use webview2_com::{CallDevToolsProtocolMethodCompletedHandler, Microsoft::Web::WebView2::Win32::*};
use windows::{
    core::{Interface, HSTRING},
    Win32::{
        Foundation::{LPARAM, WPARAM},
        UI::WindowsAndMessaging::PostThreadMessageW,
    },
};

use super::{Cmd, Engine, State, TabId, WM_COMMANDS};

type Answer = Result<String, String>;

/// Une question en route vers le moteur.
pub struct Call {
    tab: TabId,
    /// Le cadre visé quand il vit dans un autre processus que la page.
    session: Option<String>,
    method: &'static str,
    params: String,
    reply: mpsc::Sender<Answer>,
}

/// De quoi interroger les pages de ce moteur depuis n'importe quel fil.
#[derive(Clone)]
pub struct Devtools {
    commands: mpsc::Sender<Cmd>,
    thread: u32,
}

thread_local! {
    /// La page dont la vidéo flotte (un moteur par fil) : elle garde sa
    /// mémoire et ne s'endort pas.
    static FLOATING: Cell<Option<TabId>> = const { Cell::new(None) };
}

/// Sur le fil du moteur : la vidéo de cette page flotte-t-elle ?
pub(super) fn is_floating(id: TabId) -> bool {
    FLOATING.get() == Some(id)
}

impl Engine {
    pub fn devtools(&self) -> Devtools {
        Devtools { commands: self.commands.clone(), thread: self.thread }
    }
}

impl Devtools {
    /// Pose une question et attend la réponse, au plus `patience`.
    pub fn call(&self, tab: TabId, session: Option<&str>, method: &'static str, params: Value, patience: Duration) -> Result<Value, String> {
        let answer = self
            .ask(tab, session, method, params)
            .recv_timeout(patience)
            .unwrap_or_else(|error| Err(format!("{method} : {error}")))?;
        serde_json::from_str(&answer).map_err(|error| format!("{method} : {error}"))
    }

    /// Pose une question dont la réponse peut venir bien plus tard. Le canal
    /// se ferme sans réponse si la page disparaît avant.
    pub fn ask(&self, tab: TabId, session: Option<&str>, method: &'static str, params: Value) -> mpsc::Receiver<Answer> {
        let (reply, answer) = mpsc::channel();
        let call = Call { tab, session: session.map(str::to_string), method, params: params.to_string(), reply };
        if self.commands.send(Cmd::Devtools(call)).is_ok() {
            unsafe {
                let _ = PostThreadMessageW(self.thread, WM_COMMANDS, WPARAM(0), LPARAM(0));
            }
        }
        answer
    }

    /// Évalue une expression dans un contexte de la page et rend sa valeur.
    pub fn evaluate(&self, tab: TabId, session: Option<&str>, context: i64, expression: &str, patience: Duration) -> Result<Value, String> {
        evaluated(self.call(tab, session, "Runtime.evaluate", evaluation(context, expression), patience)?)
    }
}

/// Les paramètres d'une évaluation : elle compte comme un geste (la vidéo
/// flottante l'exige) et attend la fin des promesses.
pub fn evaluation(context: i64, expression: &str) -> Value {
    serde_json::json!({
        "expression": expression,
        "contextId": context,
        "userGesture": true,
        "awaitPromise": true,
        "returnByValue": true,
        "silent": true,
    })
}

/// La valeur rendue par `Runtime.evaluate`, ou l'exception levée.
pub fn evaluated(mut answer: Value) -> Result<Value, String> {
    if let Some(thrown) = answer.get("exceptionDetails") {
        let text = thrown["exception"]["description"].as_str().or(thrown["text"].as_str()).unwrap_or("exception");
        return Err(text.to_string());
    }
    Ok(answer["result"]["value"].take())
}

impl State {
    /// Transmet une question à la page et renvoie la réponse à qui l'a posée.
    pub(super) fn devtools(&self, call: Call) {
        let Call { tab, session, method, params, reply } = call;
        // (le moteur appelle la suite une seule fois ; s'il la jette sans
        // l'appeler, l'émetteur tombe avec elle et le canal se ferme)
        let missing = reply.clone();
        self.with(tab, |page| unsafe {
            let handler = CallDevToolsProtocolMethodCompletedHandler::create(Box::new(move |result, json| {
                let _ = reply.send(match result {
                    Ok(()) => Ok(json),
                    Err(error) => Err(if json.is_empty() { error.to_string() } else { json }),
                });
                Ok(())
            }));
            let (method, params) = (HSTRING::from(method), HSTRING::from(params.as_str()));
            let asked = match &session {
                Some(session) => page
                    .webview
                    .cast::<ICoreWebView2_11>()
                    .and_then(|webview| webview.CallDevToolsProtocolMethodForSession(&HSTRING::from(session.as_str()), &method, &params, &handler)),
                None => page.webview.CallDevToolsProtocolMethod(&method, &params, &handler),
            };
            if let Err(error) = asked {
                let _ = missing.send(Err(error.to_string()));
            }
        });
    }

    pub(super) fn set_floating(self: &Rc<Self>, id: Option<TabId>) {
        FLOATING.set(id);
        self.set_memory_levels();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn evaluation_results() {
        assert_eq!(evaluated(json!({ "result": { "type": "number", "value": 3 } })), Ok(json!(3)));
        assert_eq!(evaluated(json!({ "result": { "type": "undefined" } })), Ok(Value::Null));
        let thrown = json!({ "result": {}, "exceptionDetails": { "text": "Uncaught", "exception": { "description": "NotAllowedError: no" } } });
        assert_eq!(evaluated(thrown), Err("NotAllowedError: no".to_string()));
    }
}