//! Une seule instance de Vela par dossier de données, et le passage des
//! adresses à celle qui tourne déjà.
//!
//! Quand Windows ouvre un lien avec Vela alors qu'il est déjà lancé, le
//! second processus donne l'adresse au premier par un canal nommé, puis
//! s'arrête : deux Vela sur le même profil s'écraseraient leur session.

use std::{
    fs::{File, OpenOptions},
    io::{Read, Write},
    mem::ManuallyDrop,
    os::windows::io::FromRawHandle,
    thread,
    time::Duration,
};

use futures::channel::mpsc;
use windows::{
    core::HSTRING,
    Win32::{
        Foundation::{GetLastError, ERROR_ALREADY_EXISTS, HANDLE},
        Storage::FileSystem::{FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_INBOUND},
        System::{
            Pipes::{ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_WAIT},
            Threading::CreateMutexW,
        },
        UI::WindowsAndMessaging::{AllowSetForegroundWindow, ASFW_ANY},
    },
};

use crate::store;

/// Un nom propre à ce dossier de données.
fn name(kind: &str) -> String {
    let folder = store::data_dir().to_string_lossy().to_lowercase();
    let mut hash = 0xcbf29ce484222325u64;
    for byte in folder.bytes() {
        hash = (hash ^ byte as u64).wrapping_mul(0x100000001b3);
    }
    format!("{kind}Vela-{hash:016x}")
}

/// Prend la place d'instance unique. Rend `None` si un Vela tourne déjà sur
/// ce profil ; sinon ce qu'il faut garder en vie jusqu'à la fin du programme.
pub fn claim() -> Option<HANDLE> {
    let mutex = unsafe { CreateMutexW(None, true, &HSTRING::from(name("Local\\"))) }.ok()?;
    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        return None;
    }
    Some(mutex)
}

/// Donne une adresse (ou rien : seulement « viens devant ») au Vela qui
/// tourne déjà.
pub fn forward(url: Option<&str>) {
    // Le Vela déjà ouvert a le droit de passer devant les autres fenêtres.
    unsafe {
        let _ = AllowSetForegroundWindow(ASFW_ANY);
    }
    let path = name("\\\\.\\pipe\\");
    for _ in 0..20 {
        if let Ok(mut pipe) = OpenOptions::new().write(true).open(&path) {
            let _ = pipe.write_all(url.unwrap_or_default().as_bytes());
            return;
        }
        // Occupé par un autre envoi, ou pas encore prêt.
        thread::sleep(Duration::from_millis(50));
    }
}

/// Écoute ce que d'autres lancements envoient. Chaque message est une
/// adresse à ouvrir, ou une chaîne vide pour seulement montrer la fenêtre.
pub fn listen(first: Option<String>) -> mpsc::UnboundedReceiver<String> {
    let (sender, receiver) = mpsc::unbounded();
    if let Some(url) = first {
        let _ = sender.unbounded_send(url);
    }
    let path = HSTRING::from(name("\\\\.\\pipe\\"));
    thread::spawn(move || {
        let pipe = open_pipe(&path);
        // (le canal vit autant que le programme : refermé entre deux messages,
        // un autre programme pourrait en prendre le nom)
        let mut file = ManuallyDrop::new(unsafe { File::from_raw_handle(pipe.0 as _) });
        loop {
            // (un client déjà là avant l'attente donne une « erreur » qui n'en est pas une)
            let _ = unsafe { ConnectNamedPipe(pipe, None) };
            let mut message = Vec::new();
            let _ = (&mut *file).take(8192).read_to_end(&mut message);
            let _ = unsafe { DisconnectNamedPipe(pipe) };
            if sender.unbounded_send(accepted(&String::from_utf8_lossy(&message))).is_err() {
                return;
            }
        }
    });
    receiver
}

/// Le canal, au nom que ce programme est seul à tenir. Refusé si un autre l'a
/// déjà pris : le Vela d'avant qui finit de se fermer, ou un programme qui
/// voudrait lire les adresses à sa place. On attend alors qu'il le rende.
fn open_pipe(path: &HSTRING) -> HANDLE {
    let mut told = false;
    loop {
        let pipe = unsafe {
            CreateNamedPipeW(
                path,
                PIPE_ACCESS_INBOUND | FILE_FLAG_FIRST_PIPE_INSTANCE,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                1,
                0,
                4096,
                0,
                None,
            )
        };
        if !pipe.is_invalid() {
            return pipe;
        }
        if !told {
            told = true;
            crate::mark("ECHEC canal : les liens ouverts depuis Windows attendent");
        }
        thread::sleep(Duration::from_secs(1));
    }
}

/// Ce qu'on garde d'un message reçu : une adresse du web ou d'un fichier, ou
/// rien (la fenêtre vient seulement devant). L'expéditeur n'est pas forcément
/// Vela : tout programme de cette session peut écrire dans le canal, et ne
/// doit rien pouvoir faire ouvrir d'autre (`javascript:`, page interne…).
fn accepted(message: &str) -> String {
    let message = message.trim();
    let plain = !message.chars().any(|c| c.is_control() || c.is_whitespace());
    if plain && crate::store::is_web_address(message, true) {
        message.to_string()
    } else {
        String::new()
    }
}

/// L'adresse donnée sur la ligne de commande, quand Windows ouvre un lien ou
/// un fichier (HTML, PDF, Markdown…) avec Vela. Seuls le web et les fichiers
/// sont acceptés.
pub fn launch_url() -> Option<String> {
    let argument = std::env::args().skip(1).find(|argument| !argument.starts_with('-'))?;
    let lower = argument.to_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") || lower.starts_with("file:///") {
        return Some(argument);
    }
    let path = std::path::Path::new(&argument);
    let readable = crate::default_browser::FILE_TYPES.iter().any(|(extension, _)| lower.ends_with(extension));
    if path.is_file() && readable {
        let full = path.canonicalize().ok()?;
        let text = full.to_string_lossy().trim_start_matches("\\\\?\\").replace('\\', "/");
        let encoded: String = text
            .chars()
            .map(|c| match c {
                ' ' => "%20".to_string(),
                '#' => "%23".to_string(),
                '?' => "%3F".to_string(),
                '%' => "%25".to_string(),
                c => c.to_string(),
            })
            .collect();
        return Some(format!("file:///{encoded}"));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::accepted;

    #[test]
    fn only_web_and_file_addresses_are_accepted() {
        assert_eq!(accepted(" https://example.com/a?b=1\n"), "https://example.com/a?b=1");
        assert_eq!(accepted("HTTP://example.com"), "HTTP://example.com");
        assert_eq!(accepted("file:///C:/notes/a%20b.md"), "file:///C:/notes/a%20b.md");
        assert_eq!(accepted(""), "");
        for refused in [
            "javascript:alert(1)",
            "javascript://example.com/%0aalert(1)",
            "edge://settings",
            "chrome-extension://abc/page.html",
            "ms-settings:defaultapps",
            "data:text/html,<script>alert(1)</script>",
            "file://serveur/partage/a.html",
            "https://example.com/\nhttps://autre.example",
            "--remote-debugging-port=9222",
        ] {
            assert_eq!(accepted(refused), "", "{refused}");
        }
    }
}
