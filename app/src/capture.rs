//! Les captures de page : la partie visible ou la page entière, en image, puis
//! dans le presse-papiers et dans un fichier.
//!
//! L'image vient du moteur (`Page.captureScreenshot`), en pixels d'écran, sans
//! l'interface. Une page entière est prise par tranches, collées ensuite : une
//! texture a une hauteur limite. Tout ici bloque : à appeler hors du fil de
//! l'interface (`browser/capture_view.rs` s'en charge).

use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use image::{GenericImage, RgbImage};
use serde_json::{json, Value};
use vela_shell::trace::mark;

use crate::{
    dev,
    engine::{Devtools, TabId},
};

const SCRIPT: &str = include_str!("capture.js");
const QUICK: Duration = Duration::from_secs(6);
const SLOW: Duration = Duration::from_secs(25);
/// La hauteur d'une tranche, en pixels d'écran.
const SLICE: u32 = 4096;
/// Photographier hors de l'écran oblige le moteur à refaire toute la mise en
/// page, à chaque tranche : sept secondes pour « France » sur Wikipédia, contre
/// un vingtième pour un écran. Au-delà de tant d'éléments, ou dès qu'une
/// tranche traîne, la page est prise écran par écran.
const HEAVY_ELEMENTS: f64 = 12_000.0;
const HEAVY_SLICE: Duration = Duration::from_millis(1500);
/// Au-delà, l'image s'arrête (300 Mo en mémoire, et peu de programmes
/// l'ouvriraient).
const MOST_PIXELS: u64 = 100_000_000;
/// Au-delà, le presse-papiers ne reçoit plus l'image brute, seulement le PNG.
const MOST_RAW_PIXELS: u64 = 50_000_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shot {
    Visible,
    Full,
}

pub struct Picture {
    pub image: RgbImage,
    /// La page était trop longue : l'image s'arrête avant la fin.
    pub cut: bool,
    /// La page défile dans un cadre à elle : seul ce qu'on voit est pris.
    pub inner: bool,
}

/// Photographie une page. `scale` : l'échelle de l'écran.
pub fn take(devtools: &Devtools, tab: TabId, shot: Shot, scale: f32) -> Result<Picture, String> {
    let started = Instant::now();
    let tree = devtools.call(tab, None, "Page.getFrameTree", json!({}), QUICK)?;
    let frame = tree["frameTree"]["frame"]["id"].as_str().ok_or("pas de cadre")?.to_string();
    let world = json!({ "frameId": frame, "worldName": "vela-capture" });
    let world = devtools.call(tab, None, "Page.createIsolatedWorld", world, QUICK)?;
    let context = world["executionContextId"].as_i64().ok_or("pas de contexte")?;
    let script = |op: &str, patience| devtools.evaluate(tab, None, context, &format!("({})({op:?})", SCRIPT.trim_end()), patience);
    let picture = match shot {
        Shot::Visible => visible(devtools, tab, &script("view", QUICK)?),
        Shot::Full => {
            let bars = |hidden: bool| devtools.call(tab, None, "Emulation.setScrollbarsHidden", json!({ "hidden": hidden }), QUICK);
            let _ = bars(true);
            let picture = script("prepare", SLOW).and_then(|size| full(devtools, tab, &size, scale, &script));
            // (quoi qu'il arrive, la page est rendue comme on l'a trouvée)
            let _ = bars(false);
            let _ = script("restore", QUICK);
            picture
        }
    };
    match &picture {
        Ok(picture) => mark(&format!(
            "capture : onglet {tab}, {} x {} px, {} ms",
            picture.image.width(),
            picture.image.height(),
            started.elapsed().as_millis()
        )),
        Err(error) => mark(&format!("ECHEC capture : onglet {tab} : {error}")),
    }
    picture
}

fn shoot(devtools: &Devtools, tab: TabId, params: Value) -> Result<RgbImage, String> {
    shoot_within(devtools, tab, params, SLOW)
}

fn shoot_within(devtools: &Devtools, tab: TabId, params: Value, patience: Duration) -> Result<RgbImage, String> {
    let answer = devtools.call(tab, None, "Page.captureScreenshot", params, patience)?;
    let bytes = from_base64(answer["data"].as_str().unwrap_or(""));
    let image = image::load_from_memory(&bytes).map_err(|error| error.to_string())?;
    Ok(image.into_rgb8())
}

/// Ce qu'on voit, tel quel, sans la barre de défilement.
fn visible(devtools: &Devtools, tab: TabId, size: &Value) -> Result<Picture, String> {
    let mut image = shoot(devtools, tab, json!({ "format": "png", "optimizeForSpeed": true }))?;
    let side = |name: &str| (size[name].as_f64().unwrap_or(0.0) * size["ratio"].as_f64().unwrap_or(1.0)).round() as u32;
    let (width, height) = (side("width"), side("height"));
    // (une mesure absurde, dans un document qui n'est pas du HTML : tout garder)
    let width = if width >= 50 { width.min(image.width()) } else { image.width() };
    let height = if height >= 50 { height.min(image.height()) } else { image.height() };
    if (width, height) != image.dimensions() {
        image = image::imageops::crop_imm(&image, 0, 0, width, height).to_image();
    }
    Ok(Picture { image, cut: false, inner: false })
}

/// Les tranches d'une page : où chacune commence et sa hauteur, dans l'unité
/// du moteur (des pixels d'écran divisés par l'échelle). Chaque début tombe
/// sur un pixel d'écran entier : pas de couture visible.
fn slices(height: f64, scale: f64) -> Vec<(f64, f64)> {
    // (toutes les échelles de Windows sont des multiples de 1/4 : des pas de
    // quatre tombent juste)
    let step = ((SLICE as f64 / scale / 4.0).floor() * 4.0).max(4.0);
    let mut found = Vec::new();
    let mut at = 0.0;
    while at < height {
        found.push((at, step.min(height - at)));
        at += step;
    }
    found
}

type Script<'a> = &'a dyn Fn(&str, Duration) -> Result<Value, String>;

fn full(devtools: &Devtools, tab: TabId, size: &Value, scale: f32, script: Script) -> Result<Picture, String> {
    let scale = scale as f64;
    let ratio = size["ratio"].as_f64().unwrap_or(scale);
    let side = |name: &str| size[name].as_f64().unwrap_or(0.0) * ratio;
    let (width, mut height) = (side("pageWidth").floor().max(1.0), side("pageHeight").floor().max(1.0));
    if width < 50.0 {
        return Err("mesures absentes".into());
    }
    let most = (MOST_PIXELS as f64 / width).floor();
    let cut = height > most;
    height = height.min(most);
    let mut whole = RgbImage::from_pixel(width as u32, height as u32, image::Rgb([255, 255, 255]));
    // (plus large que la fenêtre, une page ne se prend que hors de l'écran)
    let narrow = size["pageWidth"].as_f64().unwrap_or(0.0) <= size["width"].as_f64().unwrap_or(0.0) + 1.0;
    let heavy = size["elements"].as_f64().unwrap_or(0.0) > HEAVY_ELEMENTS;
    let mut done = 0;
    for (at, tall) in slices(height / scale, scale) {
        if narrow && heavy {
            break;
        }
        let started = Instant::now();
        let part = shoot(
            devtools,
            tab,
            json!({
                "format": "png",
                "optimizeForSpeed": true,
                "captureBeyondViewport": true,
                "clip": { "x": 0, "y": at, "width": width / scale, "height": tall, "scale": 1 },
            }),
        )?;
        let top = (at * scale).round() as u32;
        let fits = (part.width().min(whole.width()), part.height().min(whole.height().saturating_sub(top)));
        if fits.0 == 0 || fits.1 == 0 {
            continue;
        }
        let part = if part.dimensions() == fits { part } else { image::imageops::crop_imm(&part, 0, 0, fits.0, fits.1).to_image() };
        whole.copy_from(&part, 0, top).map_err(|error| error.to_string())?;
        done = top + fits.1;
        if narrow && started.elapsed() > HEAVY_SLICE {
            break;
        }
    }
    if done < whole.height() {
        done = by_screens(devtools, tab, &mut whole, done, size, ratio, script)?;
        if done < whole.height() {
            whole = image::imageops::crop_imm(&whole, 0, 0, whole.width(), done.max(1)).to_image();
        }
    }
    Ok(Picture { image: whole, cut, inner: size["inner"].as_bool().unwrap_or(false) })
}

/// La suite d'une très grande page, à partir du pixel `done` : on défile, on
/// prend l'écran, on colle. Rend le nombre de lignes obtenues.
fn by_screens(devtools: &Devtools, tab: TabId, whole: &mut RgbImage, mut done: u32, size: &Value, ratio: f64, script: Script) -> Result<u32, String> {
    let screen = size["height"].as_f64().unwrap_or(0.0);
    let step = ((screen / 4.0).floor() * 4.0).max(4.0);
    let mut target = (done as f64 / ratio / 4.0).floor() * 4.0;
    // (une page qui raccourcit en route ne tourne pas sans fin)
    let mut stuck = 0;
    while done < whole.height() && stuck < 2 {
        let y = script(&format!("at:{target}"), QUICK)?["y"].as_f64().ok_or("défilement perdu")?;
        let part = shoot_within(devtools, tab, json!({ "format": "png", "optimizeForSpeed": true }), QUICK)?;
        let top = (y * ratio).round() as u32;
        // Le bas de la page arrête le défilement : le haut est déjà pris.
        let skip = done.saturating_sub(top);
        let height = part.height().saturating_sub(skip).min(whole.height() - done);
        if top > done || height == 0 {
            stuck += 1;
            target = (done as f64 / ratio / 4.0).floor() * 4.0;
            continue;
        }
        let strip = image::imageops::crop_imm(&part, 0, skip, part.width().min(whole.width()), height).to_image();
        whole.copy_from(&strip, 0, done).map_err(|error| error.to_string())?;
        done += height;
        target = y + step;
        stuck = 0;
    }
    Ok(done)
}

// ---------- l'image : PNG, fichier, presse-papiers ----------

pub fn png(image: &RgbImage) -> Vec<u8> {
    use image::{codecs::png, ExtendedColorType, ImageEncoder};
    let mut bytes = Vec::new();
    // (une très grande page : essayer tous les filtres prendrait des secondes)
    let large = image.width() as u64 * image.height() as u64 > 20_000_000;
    let filter = if large { png::FilterType::Up } else { png::FilterType::Adaptive };
    let encoder = png::PngEncoder::new_with_quality(&mut bytes, png::CompressionType::Fast, filter);
    let _ = encoder.write_image(image.as_raw(), image.width(), image.height(), ExtendedColorType::Rgb8);
    bytes
}

/// Le dossier des captures : `Images\Vela`, à côté de celles de Windows. Les
/// Téléchargements se vident d'un geste ; une capture est une image qu'on
/// retrouve dans Photos.
/// (`VELA_CAPTURE_DIR` : un autre dossier, pour les essais)
fn folder() -> PathBuf {
    use windows::Win32::{
        System::Com::CoTaskMemFree,
        UI::Shell::{FOLDERID_Pictures, SHGetKnownFolderPath, KF_FLAG_DEFAULT},
    };
    if let Some(dir) = dev::var("VELA_CAPTURE_DIR") {
        return PathBuf::from(dir);
    }
    unsafe {
        if let Ok(path) = SHGetKnownFolderPath(&FOLDERID_Pictures, KF_FLAG_DEFAULT, None) {
            let text = path.to_string().unwrap_or_default();
            CoTaskMemFree(Some(path.0 as *const _));
            if !text.is_empty() {
                return PathBuf::from(text).join("Vela");
            }
        }
    }
    PathBuf::from(std::env::var_os("USERPROFILE").unwrap_or_default()).join("Pictures").join("Vela")
}

/// « Capture www.site.fr 2026-12-14 15-32-10 », sans rien que Windows refuse.
fn file_name(host: &str, when: [u16; 6]) -> String {
    let host = host.split(':').next().unwrap_or_default();
    let host: String = host.chars().filter(|c| c.is_alphanumeric() || matches!(c, '.' | '-')).take(60).collect();
    let host = host.trim_matches('.');
    let [year, month, day, hour, minute, second] = when;
    let space = if host.is_empty() { "" } else { " " };
    format!("Capture{space}{host} {year:04}-{month:02}-{day:02} {hour:02}-{minute:02}-{second:02}")
}

/// Écrit l'image dans le dossier des captures, sans rien écraser.
pub fn save(png: &[u8], host: &str) -> Result<String, String> {
    let now = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    let name = file_name(host, [now.wYear, now.wMonth, now.wDay, now.wHour, now.wMinute, now.wSecond]);
    let path = save_in(&folder(), &name, png).map_err(|error| error.to_string())?;
    Ok(path.to_string_lossy().into_owned())
}

fn save_in(folder: &Path, name: &str, png: &[u8]) -> std::io::Result<PathBuf> {
    use std::io::Write;
    std::fs::create_dir_all(folder)?;
    let mut copy = 1;
    loop {
        let path = folder.join(if copy == 1 { format!("{name}.png") } else { format!("{name} ({copy}).png") });
        match std::fs::File::create_new(&path) {
            Ok(mut file) => {
                if let Err(error) = file.write_all(png) {
                    drop(file);
                    let _ = std::fs::remove_file(&path);
                    return Err(error);
                }
                return Ok(path);
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists && copy < 100 => copy += 1,
            Err(error) => return Err(error),
        }
    }
}

/// L'image au format qu'attendent les programmes Windows : un en-tête, puis
/// les lignes de bas en haut, en bleu, vert, rouge, complétées à quatre octets.
fn dib(image: &RgbImage) -> Vec<u8> {
    let (width, height) = image.dimensions();
    let stride = (width as usize * 3).div_ceil(4) * 4;
    let mut bytes = Vec::with_capacity(40 + stride * height as usize);
    for value in [40, width, height, 1 | 24 << 16, 0, (stride * height as usize) as u32, 0, 0, 0, 0] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    for row in image.as_raw().chunks_exact((width as usize * 3).max(1)).rev() {
        let start = bytes.len();
        bytes.extend(row.chunks_exact(3).flat_map(|pixel| [pixel[2], pixel[1], pixel[0]]));
        bytes.resize(start + stride, 0);
    }
    bytes
}

/// Met l'image dans le presse-papiers : en PNG (exact, pour les programmes
/// récents) et en image brute (tous les autres).
/// (Essais : `VELA_CLIPBOARD_FILE` reçoit le PNG à sa place ; en arrière-plan,
/// le vrai presse-papiers n'est jamais touché.)
pub fn copy(image: &RgbImage, png: &[u8]) -> Result<(), String> {
    use windows::{
        core::w,
        Win32::{
            Foundation::{GlobalFree, HANDLE},
            System::{
                DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, RegisterClipboardFormatW, SetClipboardData},
                Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE},
            },
        },
    };
    const CF_DIB: u32 = 8;
    if let Some(file) = dev::var("VELA_CLIPBOARD_FILE") {
        return std::fs::write(file, png).map_err(|error| error.to_string());
    }
    if vela_shell::dev_background() {
        return Ok(());
    }
    let raw = (image.width() as u64 * image.height() as u64 <= MOST_RAW_PIXELS).then(|| dib(image));
    unsafe {
        // (un autre programme peut le tenir un instant)
        let mut tries = 0;
        while let Err(error) = OpenClipboard(None) {
            tries += 1;
            if tries > 20 {
                return Err(error.to_string());
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        let put = |format: u32, bytes: &[u8]| -> windows::core::Result<()> {
            let memory = GlobalAlloc(GMEM_MOVEABLE, bytes.len())?;
            let target = GlobalLock(memory);
            if target.is_null() {
                let _ = GlobalFree(Some(memory));
                return Err(windows::core::Error::from_win32());
            }
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), target as *mut u8, bytes.len());
            let _ = GlobalUnlock(memory);
            // (réussi, la mémoire appartient à Windows)
            if let Err(error) = SetClipboardData(format, Some(HANDLE(memory.0))) {
                let _ = GlobalFree(Some(memory));
                return Err(error);
            }
            Ok(())
        };
        let result = EmptyClipboard().and_then(|_| {
            let exact = put(RegisterClipboardFormatW(w!("PNG")), png);
            match &raw {
                Some(raw) => put(CF_DIB, raw),
                None => exact,
            }
        });
        let _ = CloseClipboard();
        result.map_err(|error| error.to_string())
    }
}

/// Décode du base64 ; ce qui n'en est pas est ignoré.
fn from_base64(text: &str) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(text.len() / 4 * 3);
    let (mut held, mut bits) = (0u32, 0);
    for byte in text.bytes() {
        let value = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => continue,
        };
        held = held << 6 | value as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            bytes.push((held >> bits) as u8);
        }
    }
    bytes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64() {
        assert_eq!(from_base64("VmVsYQ=="), b"Vela");
        assert_eq!(from_base64("+/8="), [0xfb, 0xff]);
        assert_eq!(from_base64(""), b"");
    }

    #[test]
    fn slices_cover_the_page_on_whole_pixels() {
        for scale in [1.0, 1.25, 1.5, 1.75, 2.0, 2.25, 3.0] {
            let height = 30_001.0 / scale;
            let found = slices(height, scale);
            assert!((found.iter().map(|slice| slice.1).sum::<f64>() - height).abs() < 1e-6);
            for (at, tall) in found {
                assert_eq!((at * scale).fract(), 0.0);
                assert!(tall * scale <= SLICE as f64);
            }
        }
        assert_eq!(slices(100.0, 1.0), [(0.0, 100.0)]);
    }

    #[test]
    fn names_are_safe_and_never_overwrite() {
        assert_eq!(file_name("fr.wikipedia.org", [2026, 12, 4, 9, 5, 7]), "Capture fr.wikipedia.org 2026-12-04 09-05-07");
        assert_eq!(file_name("a/..\\c?:8080", [2026, 1, 1, 0, 0, 0]), "Capture a..c 2026-01-01 00-00-00");
        assert_eq!(file_name("", [2026, 1, 1, 0, 0, 0]), "Capture 2026-01-01 00-00-00");
        let folder = std::env::temp_dir().join(format!("vela-capture-test-{}", std::process::id()));
        let first = save_in(&folder, "x", b"1").unwrap();
        let second = save_in(&folder, "x", b"2").unwrap();
        assert_eq!(std::fs::read(&first).unwrap(), b"1");
        assert_eq!(second.file_name().unwrap(), "x (2).png");
        for file in [first, second] {
            std::fs::remove_file(file).unwrap();
        }
        std::fs::remove_dir(folder).unwrap();
    }

    #[test]
    fn clipboard_image_is_bottom_up_and_padded() {
        let image = RgbImage::from_raw(1, 2, vec![1, 2, 3, 4, 5, 6]).unwrap();
        let bytes = dib(&image);
        assert_eq!(bytes[..4], 40u32.to_le_bytes());
        assert_eq!(bytes[40..], [6, 5, 4, 0, 3, 2, 1, 0]);
    }

    #[test]
    fn png_round_trip() {
        let image = RgbImage::from_fn(37, 21, |x, y| image::Rgb([x as u8 * 3, y as u8 * 9, 77]));
        assert_eq!(image::load_from_memory(&png(&image)).unwrap().into_rgb8(), image);
    }
}
