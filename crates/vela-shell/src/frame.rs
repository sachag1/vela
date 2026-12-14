//! Le cadre natif de la page : une fenêtre enfant de la fenêtre gpui, dans
//! laquelle le moteur (WebView2 ou CEF) place sa propre fenêtre.
//!
//! gpui ne peut pas dessiner par-dessus une fenêtre native. Ce cadre est donc
//! ce qui donne à la page ses coins arrondis : sa région de découpe s'applique
//! à tout ce qu'il contient, quel que soit le moteur.

use std::cell::Cell;

use windows::{
    core::{w, PCWSTR},
    Win32::{
        Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, WPARAM},
        Graphics::Gdi::{
            CombineRgn, CreateRectRgn, CreateRoundRectRgn, CreateSolidBrush, DeleteObject,
            SetWindowRgn, RGN_AND, RGN_DIFF, RGN_OR,
        },
        System::LibraryLoader::GetModuleHandleW,
        UI::WindowsAndMessaging::{
            CreateWindowExW, DefWindowProcW, GetWindow, RegisterClassW, SetParent,
            SetWindowLongPtrW, SetWindowPos, ShowWindow, GWL_STYLE, GW_CHILD, WS_POPUP, SWP_ASYNCWINDOWPOS, SWP_NOACTIVATE, SWP_NOZORDER, SW_HIDE,
            SW_SHOWNA, WINDOW_EX_STYLE, WNDCLASSW,
            WS_CHILD, WS_CLIPCHILDREN, WS_CLIPSIBLINGS, WS_VISIBLE,
        },
    },
};

const CLASS_NAME: PCWSTR = w!("VelaPageFrame");

unsafe extern "system" fn frame_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

/// Rectangle en pixels physiques, relatif à la zone cliente de la fenêtre.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FrameRect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

/// Une partie du cadre à ne pas montrer : le rectangle arrondi
/// `[x, y, largeur, hauteur, rayon]`, en pixels du cadre.
pub type Cutout = [i32; 5];

pub struct PageFrame {
    hwnd: HWND,
    last: Cell<Option<(FrameRect, i32)>>,
    clip: Cell<Option<(i32, i32, Option<Cutout>)>>,
    /// Le seul rectangle arrondi à montrer, quand une page flotte dans le
    /// cadre au lieu de le remplir (voir [`set_only`]).
    ///
    /// [`set_only`]: PageFrame::set_only
    only: Cell<Option<Cutout>>,
    /// Une seconde découpe, à part de la première (la carte du tour).
    extra: Cell<Option<Cutout>>,
    /// Les rectangles `[x, y, largeur, hauteur]` des pages montrées côte à
    /// côte : le cadre ne montre qu'eux, l'écart entre les deux laisse voir
    /// l'interface.
    shapes: Cell<Option<[[i32; 4]; 2]>>,
    visible: Cell<bool>,
}

impl PageFrame {
    /// Crée le cadre, vide et de taille nulle, dans la fenêtre `parent`.
    pub fn new(parent_hwnd: isize) -> Self {
        let frame = Self::create(Some(HWND(parent_hwnd as *mut _)));
        frame.visible.set(true);
        frame
    }

    /// Crée le cadre sans fenêtre parente, caché : le moteur peut y charger
    /// une page avant que la fenêtre de l'interface n'existe. [`attach`] le
    /// place ensuite dedans.
    ///
    /// [`attach`]: PageFrame::attach
    pub fn detached() -> Self {
        Self::create(None)
    }

    fn create(parent: Option<HWND>) -> Self {
        let hwnd = unsafe {
            let instance: HINSTANCE = GetModuleHandleW(None).unwrap_or_default().into();
            let class = WNDCLASSW {
                lpfnWndProc: Some(frame_proc),
                hInstance: instance,
                lpszClassName: CLASS_NAME,
                // La couleur vue un instant avant que le moteur ne dessine.
                hbrBackground: CreateSolidBrush(windows::Win32::Foundation::COLORREF(0x001c1717)),
                ..Default::default()
            };
            // Échoue sans conséquence si la classe existe déjà.
            RegisterClassW(&class);
            let style = match parent {
                Some(_) => WS_CHILD | WS_VISIBLE | WS_CLIPCHILDREN | WS_CLIPSIBLINGS,
                None => WS_POPUP | WS_CLIPCHILDREN,
            };
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                CLASS_NAME,
                PCWSTR::null(),
                style,
                0,
                0,
                0,
                0,
                parent,
                None,
                Some(instance),
                None,
            )
            .expect("création du cadre de page")
        };
        Self {
            hwnd,
            last: Cell::new(None),
            clip: Cell::new(None),
            only: Cell::new(None),
            extra: Cell::new(None),
            shapes: Cell::new(None),
            visible: Cell::new(false),
        }
    }

    /// Place un cadre créé par [`detached`] dans la fenêtre `parent`, qui peut
    /// appartenir à un autre fil. Il reste caché jusqu'à `set_visible(true)`.
    ///
    /// [`detached`]: PageFrame::detached
    pub fn attach(&self, parent_hwnd: isize) {
        unsafe {
            // D'abord le style d'une fenêtre enfant, ensuite le parent (l'ordre
            // que demande la documentation de SetParent).
            SetWindowLongPtrW(
                self.hwnd,
                GWL_STYLE,
                (WS_CHILD | WS_CLIPCHILDREN | WS_CLIPSIBLINGS).0 as isize,
            );
            let _ = SetParent(self.hwnd, Some(HWND(parent_hwnd as *mut _)));
        }
    }

    /// Le handle du cadre, à donner au moteur comme fenêtre parente.
    pub fn hwnd(&self) -> isize {
        self.hwnd.0 as isize
    }

    /// Place le cadre et arrondit ses coins. Renvoie `true` si quelque chose a
    /// changé, auquel cas le moteur doit redimensionner sa fenêtre.
    pub fn set_bounds(&self, rect: FrameRect, radius: i32) -> bool {
        if self.last.get() == Some((rect, radius)) {
            return false;
        }
        self.last.set(Some((rect, radius)));
        unsafe {
            let _ = SetWindowPos(
                self.hwnd,
                None,
                rect.x,
                rect.y,
                rect.width,
                rect.height,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
            if radius > 0 {
                // +1 : la région de CreateRoundRectRgn exclut son bord bas/droit.
                let region = CreateRoundRectRgn(
                    0,
                    0,
                    rect.width + 1,
                    rect.height + 1,
                    radius * 2,
                    radius * 2,
                );
                // Windows devient propriétaire de la région.
                SetWindowRgn(self.hwnd, Some(region), true);
            } else {
                SetWindowRgn(self.hwnd, None, true);
            }
        }
        true
    }

    /// Place le cadre sans toucher à sa découpe. Renvoie `true` si sa taille
    /// a changé, auquel cas le moteur doit redimensionner la page.
    pub fn place(&self, rect: FrameRect) -> bool {
        let previous = self.last.get().map(|(rect, _)| rect);
        if previous == Some(rect) {
            return false;
        }
        self.last.set(Some((rect, 0)));
        // La découpe dépend de la taille : à refaire.
        self.clip.set(None);
        unsafe {
            let _ = SetWindowPos(
                self.hwnd,
                None,
                rect.x,
                rect.y,
                rect.width,
                rect.height,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
        previous.map(|p| (p.width, p.height)) != Some((rect.width, rect.height))
    }

    /// Ne montre du cadre que ce qui est à droite de `left` et sous `top`,
    /// moins `cutout`.
    ///
    /// C'est ce qui laisse l'interface passer « par-dessus » la page sans la
    /// redimensionner : là où le cadre est découpé, la page n'est ni dessinée
    /// ni cliquable, et c'est gpui, dessous, qui se voit et reçoit la souris.
    pub fn set_clip(&self, left: i32, top: i32, cutout: Option<Cutout>) {
        if self.clip.get() == Some((left, top, cutout)) {
            return;
        }
        self.clip.set(Some((left, top, cutout)));
        self.apply_region();
    }

    /// Ne montre du cadre que ce rectangle arrondi : une page qui flotte
    /// au-dessus du reste (l'aperçu d'un lien). Partout ailleurs le cadre
    /// n'est ni dessiné ni cliquable, et c'est l'interface qui reçoit la
    /// souris. `None` revient à la découpe ordinaire.
    pub fn set_only(&self, only: Option<Cutout>) {
        if self.only.replace(only) != only {
            self.apply_region();
        }
    }

    /// Ne montre du cadre que ces deux rectangles (deux pages côte à côte).
    /// `None` revient au cadre entier.
    pub fn set_shapes(&self, shapes: Option<[[i32; 4]; 2]>) {
        if self.shapes.replace(shapes) != shapes {
            self.apply_region();
        }
    }

    /// Une seconde découpe, qui s'ajoute à celle de [`set_clip`] et survit
    /// aux déplacements du cadre. `None` la retire.
    ///
    /// [`set_clip`]: PageFrame::set_clip
    pub fn set_extra(&self, extra: Option<Cutout>) {
        if self.extra.replace(extra) != extra {
            self.apply_region();
        }
    }

    fn apply_region(&self) {
        let (left, top, cutout) = self.clip.get().unwrap_or((0, 0, None));
        let (width, height) = self.size();
        let extra = self.extra.get();
        let carve = |region| unsafe {
            if let Some([x, y, w, h, radius]) = extra {
                let hole = CreateRoundRectRgn(x, y, x + w + 1, y + h + 1, radius * 2, radius * 2);
                CombineRgn(Some(region), Some(region), Some(hole), RGN_DIFF);
                let _ = DeleteObject(hole.into());
            }
        };
        unsafe {
            if let Some([x, y, w, h, radius]) = self.only.get() {
                let region = CreateRoundRectRgn(x, y, x + w + 1, y + h + 1, radius * 2, radius * 2);
                // L'autre page d'une paire reste visible sous l'aperçu.
                if let Some([_, side]) = self.shapes.get() {
                    let [sx, sy, sw, sh] = side;
                    let other = CreateRectRgn(sx, sy, sx + sw, sy + sh);
                    CombineRgn(Some(region), Some(region), Some(other), RGN_OR);
                    let _ = DeleteObject(other.into());
                }
                // La barre latérale et le bandeau du haut passent toujours devant.
                if left > 0 || top > 0 {
                    let rest = CreateRectRgn(left.max(0), top.max(0), width, height);
                    CombineRgn(Some(region), Some(region), Some(rest), RGN_AND);
                    let _ = DeleteObject(rest.into());
                }
                carve(region);
                SetWindowRgn(self.hwnd, Some(region), true);
                return;
            }
            if left <= 0 && top <= 0 && cutout.is_none() && extra.is_none() && self.shapes.get().is_none() {
                SetWindowRgn(self.hwnd, None, true);
                return;
            }
            let region = CreateRectRgn(left.max(0), top.max(0), width, height);
            if let Some(shapes) = self.shapes.get() {
                // Seulement les deux pages : l'écart entre elles est découpé.
                let [[ax, ay, aw, ah], [bx, by, bw, bh]] = shapes;
                let pages = CreateRectRgn(ax, ay, ax + aw, ay + ah);
                let second = CreateRectRgn(bx, by, bx + bw, by + bh);
                CombineRgn(Some(pages), Some(pages), Some(second), RGN_OR);
                CombineRgn(Some(region), Some(region), Some(pages), RGN_AND);
                let _ = DeleteObject(pages.into());
                let _ = DeleteObject(second.into());
            }
            if let Some([x, y, w, h, radius]) = cutout {
                let hole = CreateRoundRectRgn(x, y, x + w + 1, y + h + 1, radius * 2, radius * 2);
                CombineRgn(Some(region), Some(region), Some(hole), RGN_DIFF);
                let _ = DeleteObject(hole.into());
            }
            carve(region);
            // Windows devient propriétaire de la région.
            SetWindowRgn(self.hwnd, Some(region), true);
        }
    }

    /// Montre ou cache le cadre entier (aucune page à montrer).
    pub fn set_visible(&self, visible: bool) {
        if self.visible.replace(visible) == visible {
            return;
        }
        unsafe {
            let _ = ShowWindow(self.hwnd, if visible { SW_SHOWNA } else { SW_HIDE });
        }
    }

    /// Étire la première fenêtre enfant (celle du moteur) sur tout le cadre.
    /// Asynchrone : cette fenêtre peut appartenir à un autre fil (CEF).
    pub fn fill_with_child(&self) {
        let Some((rect, _)) = self.last.get() else {
            return;
        };
        unsafe {
            if let Ok(child) = GetWindow(self.hwnd, GW_CHILD) {
                let _ = SetWindowPos(
                    child,
                    None,
                    0,
                    0,
                    rect.width,
                    rect.height,
                    SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS,
                );
            }
        }
    }

    /// La taille courante du cadre.
    pub fn size(&self) -> (i32, i32) {
        self.last
            .get()
            .map(|(rect, _)| (rect.width, rect.height))
            .unwrap_or((0, 0))
    }
}
