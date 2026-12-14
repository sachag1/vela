//! Les téléchargements : leur liste, ce qu'on en garde, et les gestes de
//! Windows autour d'un fichier (l'ouvrir, le montrer dans son dossier, son
//! icône).
//!
//! Le moteur prévient du début, de l'avancée et de la fin de chaque
//! téléchargement (`Event::DownloadStarted`, `Event::DownloadProgress`). La
//! liste vit ici, la plus récente en tête, et s'écrit dans `downloads.json`.
//! Une fenêtre privée garde la sienne en mémoire seulement.

use std::{
    fs,
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    time::Instant,
};

use serde::{Deserialize, Serialize};
use windows::{
    core::PCWSTR,
    Win32::{
        Graphics::Gdi::{
            CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, SelectObject, BITMAPINFO,
            BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS,
        },
        Storage::FileSystem::FILE_ATTRIBUTE_NORMAL,
        System::Com::CoTaskMemFree,
        UI::{
            Shell::{
                FOLDERID_Downloads, SHGetFileInfoW, SHGetKnownFolderPath, ShellExecuteW, KF_FLAG_DEFAULT,
                SHFILEINFOW, SHGFI_ICON, SHGFI_LARGEICON, SHGFI_USEFILEATTRIBUTES,
            },
            WindowsAndMessaging::{DestroyIcon, DrawIconEx, GetSystemMetrics, DI_NORMAL, SM_CXICON, SW_SHOWNORMAL},
        },
    },
};

use crate::store;

/// On ne garde pas plus de lignes que cela ; les plus anciennes partent.
const KEPT: usize = 300;

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Running,
    Paused,
    Done,
    #[default]
    Failed,
    Cancelled,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct Download {
    pub id: u64,
    /// Où le fichier s'écrit.
    pub path: String,
    pub url: String,
    /// La taille annoncée, si le serveur la donne.
    pub total: Option<u64>,
    pub received: u64,
    pub status: Status,
    /// Quand il a commencé (secondes Unix).
    pub started: u64,
    /// Le débit, lissé (octets par seconde).
    #[serde(skip)]
    pub speed: f64,
    #[serde(skip)]
    sample: Option<(Instant, u64)>,
}

impl Download {
    pub fn name(&self) -> &str {
        self.path.rsplit(['\\', '/']).next().unwrap_or(&self.path)
    }

    /// Le site d'où il vient.
    pub fn host(&self) -> &str {
        if self.url.starts_with("blob:") || self.url.starts_with("data:") {
            return "";
        }
        store::display_host(&self.url)
    }

    pub fn active(&self) -> bool {
        matches!(self.status, Status::Running | Status::Paused)
    }

    /// L'avancement, de 0 à 1, quand la taille est connue.
    pub fn fraction(&self) -> Option<f32> {
        let total = self.total.filter(|total| *total > 0)?;
        Some((self.received as f64 / total as f64).clamp(0.0, 1.0) as f32)
    }

    /// Les secondes qui restent, au débit actuel.
    pub fn remaining(&self) -> Option<u64> {
        let total = self.total?;
        if self.speed < 1.0 || self.status != Status::Running {
            return None;
        }
        Some((total.saturating_sub(self.received) as f64 / self.speed).ceil() as u64)
    }

    pub fn exists(&self) -> bool {
        Path::new(&self.path).is_file()
    }

    /// Note une mesure d'octets reçus et en tire le débit. Deux mesures trop
    /// proches ne disent rien : on attend un tiers de seconde entre deux.
    fn measure(&mut self, received: u64, now: Instant) {
        match self.sample {
            Some((since, before)) => {
                let elapsed = now.duration_since(since).as_secs_f64();
                if elapsed >= 0.33 {
                    let instant = received.saturating_sub(before) as f64 / elapsed;
                    self.speed = if self.speed > 0.0 { self.speed * 0.6 + instant * 0.4 } else { instant };
                    self.sample = Some((now, received));
                }
            }
            None => self.sample = Some((now, received)),
        }
        self.received = received;
    }
}

/// Ce qu'une nouvelle du moteur a changé, pour que la fenêtre le dise.
#[derive(Debug, PartialEq, Eq)]
pub enum Change {
    None,
    Finished,
    Failed,
}

pub struct Downloads {
    /// Le plus récent en tête.
    pub items: Vec<Download>,
    /// Faux dans une fenêtre privée : rien ne va sur le disque.
    persist: bool,
    dirty: bool,
}

impl Downloads {
    pub fn load(persist: bool) -> Self {
        let mut items: Vec<Download> = if persist {
            fs::read(file())
                .ok()
                .and_then(|bytes| serde_json::from_slice(&bytes).ok())
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        // Ce qui était en cours quand Vela s'est fermé ne reprendra pas.
        for item in &mut items {
            if item.active() {
                item.status = Status::Failed;
            }
        }
        Self { items, persist, dirty: false }
    }

    pub fn started(&mut self, id: u64, url: String, path: String, total: Option<u64>) {
        self.items.retain(|item| item.id != id);
        self.items.insert(
            0,
            Download { id, path, url, total, status: Status::Running, started: store::now(), ..Default::default() },
        );
        // Les plus anciens partent, jamais un téléchargement en cours.
        while self.items.len() > KEPT {
            match self.items.iter().rposition(|item| !item.active()) {
                Some(index) => {
                    self.items.remove(index);
                }
                None => break,
            }
        }
        self.dirty = true;
    }

    pub fn progress(&mut self, id: u64, received: u64, total: Option<u64>, status: Status) -> Change {
        let Some(item) = self.items.iter_mut().find(|item| item.id == id) else { return Change::None };
        let before = item.status;
        item.measure(received, Instant::now());
        if total.is_some() {
            item.total = total;
        }
        item.status = status;
        if status != Status::Running {
            item.speed = 0.0;
            item.sample = None;
        }
        if status == Status::Done && item.total.is_none() {
            item.total = Some(received);
        }
        if before == status {
            return Change::None;
        }
        self.dirty = true;
        match status {
            Status::Done => Change::Finished,
            Status::Failed => Change::Failed,
            _ => Change::None,
        }
    }

    pub fn get(&self, id: u64) -> Option<&Download> {
        self.items.iter().find(|item| item.id == id)
    }

    pub fn active(&self) -> impl Iterator<Item = &Download> {
        self.items.iter().filter(|item| item.active())
    }

    /// L'avancement de l'ensemble des téléchargements en cours : leur nombre
    /// et la part reçue (aucune si une taille manque).
    pub fn overall(&self) -> Option<(usize, Option<f32>)> {
        let count = self.active().count();
        if count == 0 {
            return None;
        }
        let known = self.active().all(|item| item.total.is_some());
        let total: u64 = self.active().filter_map(|item| item.total).sum();
        let received: u64 = self.active().map(|item| item.received).sum();
        let fraction = (known && total > 0).then(|| (received as f64 / total as f64).clamp(0.0, 1.0) as f32);
        Some((count, fraction))
    }

    /// Retire une ligne de la liste. Le fichier, lui, reste où il est.
    pub fn remove(&mut self, id: u64) {
        self.items.retain(|item| item.id != id);
        self.dirty = true;
    }

    /// Vide la liste, sauf ce qui est en cours.
    pub fn clear(&mut self) {
        self.items.retain(|item| item.active());
        self.dirty = true;
    }

    /// Les lignes dont le nom ou le site contient ce qu'on cherche.
    pub fn matching(&self, query: &str) -> Vec<&Download> {
        let query = query.trim().to_lowercase();
        self.items
            .iter()
            .filter(|item| {
                query.is_empty()
                    || item.name().to_lowercase().contains(&query)
                    || item.host().to_lowercase().contains(&query)
            })
            .collect()
    }

    pub fn save_if_dirty(&mut self) {
        if !std::mem::take(&mut self.dirty) || !self.persist {
            return;
        }
        let dir = store::data_dir();
        let _ = fs::create_dir_all(&dir);
        if let Ok(json) = serde_json::to_vec_pretty(&self.items) {
            // Écrit à côté puis renommé, comme la session.
            let temporary = dir.join("downloads.json.tmp");
            if fs::write(&temporary, json).is_ok() {
                let _ = fs::rename(&temporary, file());
            }
        }
    }
}

fn file() -> PathBuf {
    store::data_dir().join("downloads.json")
}

// ---------- textes ----------

/// Une taille lisible : « 3,4 Mo » en français, « 3.4 MB » en anglais.
pub fn size_text(bytes: u64, french: bool) -> String {
    let units = if french { ["o", "Ko", "Mo", "Go", "To"] } else { ["B", "KB", "MB", "GB", "TB"] };
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1000.0 && unit < units.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    let number = if unit == 0 || value >= 100.0 {
        format!("{value:.0}")
    } else {
        format!("{value:.1}")
    };
    let number = if french { number.replace('.', ",") } else { number };
    format!("{number} {}", units[unit])
}

/// Le temps qui reste : « 8 s », « 3 min », « 1 h 05 ».
pub fn duration_text(seconds: u64) -> String {
    if seconds < 60 {
        format!("{} s", seconds.max(1))
    } else if seconds < 3600 {
        format!("{} min", (seconds + 30) / 60)
    } else {
        format!("{} h {:02}", seconds / 3600, seconds % 3600 / 60)
    }
}

/// Quand : « 14:05 » aujourd'hui, sinon « 12/03 » (jour et mois, heure locale).
pub fn date_text(started: u64, now: u64, french: bool) -> String {
    let offset = local_offset();
    let local = |time: u64| (time as i64 + offset).max(0) as u64;
    let (then, today) = (local(started), local(now));
    if then / 86400 == today / 86400 {
        return format!("{:02}:{:02}", then % 86400 / 3600, then % 3600 / 60);
    }
    let (_, month, day) = civil(then / 86400);
    if french {
        format!("{day:02}/{month:02}")
    } else {
        format!("{month:02}/{day:02}")
    }
}

/// L'année, le mois et le jour d'un nombre de jours depuis 1970.
pub(crate) fn civil(days: u64) -> (u64, u64, u64) {
    let z = days + 719_468;
    let era = z / 146_097;
    let doe = z % 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + u64::from(month <= 2), month, day)
}

/// Le décalage de l'heure locale, en secondes.
fn local_offset() -> i64 {
    use windows::Win32::System::Time::{GetTimeZoneInformation, TIME_ZONE_INFORMATION};
    let mut zone = TIME_ZONE_INFORMATION::default();
    let kind = unsafe { GetTimeZoneInformation(&mut zone) };
    let bias = zone.Bias + if kind == 2 { zone.DaylightBias } else { zone.StandardBias };
    -(bias as i64) * 60
}

// ---------- Windows ----------

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(Some(0)).collect()
}

/// Le dossier Téléchargements de Windows.
pub fn folder() -> PathBuf {
    unsafe {
        if let Ok(path) = SHGetKnownFolderPath(&FOLDERID_Downloads, KF_FLAG_DEFAULT, None) {
            let text = path.to_string().unwrap_or_default();
            CoTaskMemFree(Some(path.0 as *const _));
            if !text.is_empty() {
                return PathBuf::from(text);
            }
        }
    }
    PathBuf::from(std::env::var_os("USERPROFILE").unwrap_or_default()).join("Downloads")
}

/// Ouvre un fichier avec le programme que Windows lui associe.
pub fn open(path: &str) {
    let (verb, file) = (wide("open"), wide(path));
    unsafe {
        ShellExecuteW(None, PCWSTR(verb.as_ptr()), PCWSTR(file.as_ptr()), None, None, SW_SHOWNORMAL);
    }
}

/// Ouvre le dossier du fichier, le fichier sélectionné.
pub fn reveal(path: &str) {
    if Path::new(path).exists() {
        let _ = std::process::Command::new("explorer").raw_arg(format!("/select,\"{path}\"")).spawn();
    } else if let Some(parent) = Path::new(path).parent().filter(|parent| parent.is_dir()) {
        let _ = std::process::Command::new("explorer").arg(parent).spawn();
    }
}

pub fn open_folder() {
    let _ = std::process::Command::new("explorer").arg(folder()).spawn();
}

/// L'icône que Windows donne à ce genre de fichier (d'après son extension,
/// le fichier n'a pas besoin d'exister) : largeur, hauteur, puis les pixels en
/// bleu, vert, rouge, alpha.
pub fn shell_icon(name: &str) -> Option<(u32, u32, Vec<u8>)> {
    let name = wide(name);
    unsafe {
        let mut info = SHFILEINFOW::default();
        let found = SHGetFileInfoW(
            PCWSTR(name.as_ptr()),
            FILE_ATTRIBUTE_NORMAL,
            Some(&mut info),
            std::mem::size_of::<SHFILEINFOW>() as u32,
            SHGFI_ICON | SHGFI_LARGEICON | SHGFI_USEFILEATTRIBUTES,
        );
        if found == 0 || info.hIcon.is_invalid() {
            return None;
        }
        let side = GetSystemMetrics(SM_CXICON).clamp(16, 256);
        let header = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: side,
                // (négatif : la première ligne en haut)
                biHeight: -side,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let context = CreateCompatibleDC(None);
        let mut bits = std::ptr::null_mut();
        let bitmap = CreateDIBSection(Some(context), &header, DIB_RGB_COLORS, &mut bits, None, 0);
        let mut pixels = None;
        if let Ok(bitmap) = bitmap {
            if !bits.is_null() {
                let previous = SelectObject(context, bitmap.into());
                let length = (side * side * 4) as usize;
                std::ptr::write_bytes(bits as *mut u8, 0, length);
                if DrawIconEx(context, 0, 0, info.hIcon, side, side, 0, None, DI_NORMAL).is_ok() {
                    let mut copy = std::slice::from_raw_parts(bits as *const u8, length).to_vec();
                    straighten(&mut copy);
                    pixels = Some((side as u32, side as u32, copy));
                }
                SelectObject(context, previous);
            }
            let _ = DeleteObject(bitmap.into());
        }
        let _ = DeleteDC(context);
        let _ = DestroyIcon(info.hIcon);
        pixels
    }
}

/// Windows rend les couleurs déjà multipliées par l'alpha ; gpui les veut
/// telles quelles. Une vieille icône sans alpha devient opaque là où elle
/// a de la couleur.
fn straighten(pixels: &mut [u8]) {
    let no_alpha = pixels.chunks_exact(4).all(|pixel| pixel[3] == 0);
    for pixel in pixels.chunks_exact_mut(4) {
        if no_alpha {
            if pixel[0] != 0 || pixel[1] != 0 || pixel[2] != 0 {
                pixel[3] = 255;
            }
            continue;
        }
        let alpha = pixel[3] as u32;
        if alpha > 0 && alpha < 255 {
            for channel in &mut pixel[..3] {
                *channel = ((*channel as u32 * 255 + alpha / 2) / alpha).min(255) as u8;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn list() -> Downloads {
        Downloads { items: Vec::new(), persist: false, dirty: false }
    }

    #[test]
    fn sizes_in_both_languages() {
        assert_eq!(size_text(0, false), "0 B");
        assert_eq!(size_text(999, true), "999 o");
        assert_eq!(size_text(1536, false), "1.5 KB");
        assert_eq!(size_text(1536, true), "1,5 Ko");
        assert_eq!(size_text(3 * 1024 * 1024 + 400_000, true), "3,4 Mo");
        assert_eq!(size_text(250 * 1024 * 1024, false), "250 MB");
        assert_eq!(size_text(5 * 1024 * 1024 * 1024, false), "5.0 GB");
    }

    #[test]
    fn remaining_time_reads_naturally() {
        assert_eq!(duration_text(0), "1 s");
        assert_eq!(duration_text(42), "42 s");
        assert_eq!(duration_text(200), "3 min");
        assert_eq!(duration_text(3900), "1 h 05");
    }

    #[test]
    fn dates_from_day_numbers() {
        assert_eq!(civil(0), (1970, 1, 1));
        assert_eq!(civil(19_782), (2024, 2, 29));
        assert_eq!(civil(20_798), (2026, 12, 11));
    }

    #[test]
    fn name_and_site() {
        let item = Download {
            path: r"C:\Users\me\Downloads\rapport final.pdf".into(),
            url: "https://www.example.com/files/r.pdf?x=1".into(),
            ..Default::default()
        };
        assert_eq!(item.name(), "rapport final.pdf");
        assert_eq!(item.host(), "example.com");
        let blob = Download { url: "blob:https://example.com/123".into(), ..Default::default() };
        assert_eq!(blob.host(), "");
    }

    #[test]
    fn a_download_runs_then_finishes() {
        let mut downloads = list();
        downloads.started(1, "https://example.com/a.zip".into(), r"C:\d\a.zip".into(), Some(1000));
        assert_eq!(downloads.overall(), Some((1, Some(0.0))));
        assert_eq!(downloads.progress(1, 500, Some(1000), Status::Running), Change::None);
        assert_eq!(downloads.get(1).unwrap().fraction(), Some(0.5));
        assert_eq!(downloads.progress(1, 500, Some(1000), Status::Paused), Change::None);
        assert!(downloads.get(1).unwrap().active());
        assert_eq!(downloads.progress(1, 1000, Some(1000), Status::Done), Change::Finished);
        // Redit par le moteur, il ne s'annonce pas deux fois.
        assert_eq!(downloads.progress(1, 1000, Some(1000), Status::Done), Change::None);
        assert_eq!(downloads.overall(), None);
    }

    #[test]
    fn speed_comes_from_spaced_measures() {
        let mut item = Download { total: Some(10_000_000), status: Status::Running, ..Default::default() };
        let start = Instant::now();
        item.measure(0, start);
        item.measure(100_000, start + Duration::from_millis(50));
        assert_eq!(item.speed, 0.0);
        item.measure(1_000_000, start + Duration::from_secs(1));
        assert!((item.speed - 1_000_000.0).abs() < 1.0);
        assert_eq!(item.remaining(), Some(9));
    }

    #[test]
    fn clearing_keeps_what_is_running() {
        let mut downloads = list();
        downloads.started(1, String::new(), r"C:\d\a.zip".into(), None);
        downloads.started(2, String::new(), r"C:\d\b.zip".into(), None);
        downloads.progress(1, 10, None, Status::Done);
        assert_eq!(downloads.get(1).unwrap().total, Some(10));
        downloads.clear();
        assert_eq!(downloads.items.len(), 1);
        assert_eq!(downloads.items[0].id, 2);
        downloads.remove(2);
        assert!(downloads.items.is_empty());
    }

    #[test]
    fn search_by_name_or_site() {
        let mut downloads = list();
        downloads.started(1, "https://example.com/x".into(), r"C:\d\Facture.pdf".into(), None);
        downloads.started(2, "https://files.test/y".into(), r"C:\d\photo.png".into(), None);
        assert_eq!(downloads.matching("fact").len(), 1);
        assert_eq!(downloads.matching("files.test")[0].id, 2);
        assert_eq!(downloads.matching("  ").len(), 2);
    }

    #[test]
    fn what_was_running_at_exit_is_marked_failed() {
        let json = r#"[{"id":7,"path":"C:\\d\\a.zip","status":"running","received":5},{"id":8,"path":"C:\\d\\b.zip","status":"done"}]"#;
        let mut items: Vec<Download> = serde_json::from_str(json).unwrap();
        for item in &mut items {
            if item.active() {
                item.status = Status::Failed;
            }
        }
        assert_eq!(items[0].status, Status::Failed);
        assert_eq!(items[1].status, Status::Done);
    }

    #[test]
    fn premultiplied_pixels_are_straightened() {
        let mut pixels = vec![64, 32, 0, 128, 0, 0, 0, 0];
        straighten(&mut pixels);
        assert_eq!(&pixels[..4], &[128, 64, 0, 128]);
    }
}
