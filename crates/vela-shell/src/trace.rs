//! Chronométrage du démarrage : chaque repère est daté depuis la création du
//! processus (telle que Windows l'a enregistrée), pas depuis `main`.

use std::{
    fs::OpenOptions,
    io::Write,
    sync::OnceLock,
    time::{Duration, Instant},
};

use windows::Win32::{
    Foundation::FILETIME,
    System::{
        SystemInformation::GetSystemTimePreciseAsFileTime,
        Threading::{GetCurrentProcess, GetProcessTimes},
    },
};

struct Base {
    /// Temps déjà écoulé entre la création du processus et le premier repère.
    before: Duration,
    at: Instant,
}

static BASE: OnceLock<Base> = OnceLock::new();

fn filetime_to_100ns(ft: FILETIME) -> u64 {
    ((ft.dwHighDateTime as u64) << 32) | ft.dwLowDateTime as u64
}

fn base() -> &'static Base {
    BASE.get_or_init(|| {
        let mut creation = FILETIME::default();
        let mut exit = FILETIME::default();
        let mut kernel = FILETIME::default();
        let mut user = FILETIME::default();
        let before = unsafe {
            let ok = GetProcessTimes(
                GetCurrentProcess(),
                &mut creation,
                &mut exit,
                &mut kernel,
                &mut user,
            );
            let now = GetSystemTimePreciseAsFileTime();
            if ok.is_ok() {
                let delta = filetime_to_100ns(now).saturating_sub(filetime_to_100ns(creation));
                Duration::from_nanos(delta * 100)
            } else {
                Duration::ZERO
            }
        };
        Base {
            before,
            at: Instant::now(),
        }
    })
}

/// Millisecondes écoulées depuis la création du processus.
pub fn elapsed_ms() -> f64 {
    let base = base();
    (base.before + base.at.elapsed()).as_secs_f64() * 1000.0
}

/// Note un repère sur stderr et, si `VELA_TRACE` est défini, dans ce fichier.
pub fn mark(label: &str) {
    let line = format!("[+{:8.1} ms] {label}", elapsed_ms());
    eprintln!("{line}");
    if let Some(path) = std::env::var_os("VELA_TRACE") {
        if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) {
            let _ = writeln!(file, "{line}");
        }
    }
}
