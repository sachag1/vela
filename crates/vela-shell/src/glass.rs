//! Le verre liquide de Vela.
//!
//! Deux choses, reprises du portfolio 3D de l'auteur (où le même verre est
//! un shader GLSL) :
//!
//! - la **réfraction** : le calcul de liquid-glass-js (dashersw, MIT), porté
//!   de GLSL en Rust sans en changer un coefficient : trois couches (liseré, bord, renfort des coins),
//!   ondulation dans le liseré, flou en neuf lectures ;
//! - la **matière** de ses boutons (des couches CSS, à l'origine) : une teinte très légère, un
//!   filet de lumière sur le bord, vif en haut à gauche et en bas à droite
//!   comme un bord de verre éclairé, une lueur intérieure, une ombre douce.
//!
//! Le tout en sombre et en discret : le décor derrière le verre est un gris
//! presque noir, à peine modelé, que Vela dessine lui-même ([`Scene`]). Le
//! verre de chaque pastille est calculé une fois, sur le processeur, et gardé
//! tant que ni la fenêtre ni la pastille ne bougent. gpui n'est pas modifié.
//!
//! Limite connue : la page web, elle, est une fenêtre native posée sous
//! l'interface ; gpui n'a pas ses pixels. Un verre posé par-dessus la page ne
//! peut pas la courber tant que la page n'arrive pas comme une texture.

use std::{collections::HashMap, sync::Arc};

use gpui::{
    point, px, size, Bounds, ContentMask, Corners, Pixels, Point, RenderImage, Window,
};
use image::{Frame, RgbaImage};

/// Pixels du décor par pixel de la page : le décor est doux, il est calculé à
/// demi-définition (quatre fois moins de points).
const DENSE: f32 = 0.5;

// Réglages de liquid-glass-js, tels que le portfolio les reprend.
const PUSH: [f32; 4] = [0.05, 0.01, 0.02, 0.1]; // liseré, bord, coin, ondulation
const FALL: [f32; 3] = [0.8, 0.15, 0.3]; // extinction du liseré, du bord, du coin
const REACH_PAGE: f32 = 5200.0; // hauteur de la page de référence
const GRAIN: f32 = 34.0; // taille du verre pour lequel ces réglages sont faits

/// Un verre : sa réfraction (les valeurs par défaut de liquid-glass-js) et
/// sa matière.
#[derive(Clone, Copy)]
pub struct Tune {
    pub force: f32,
    pub blur: f32,
    pub dim: f32,
    pub vivid: f32,
    pub veil: f32,
    /// Teinte blanche : en haut, au milieu, en bas (`--lg-fill`).
    pub fill: [f32; 3],
    /// Filet de lumière sur le bord : partout, en haut à gauche, en bas à
    /// droite (`--lg-rim`).
    pub rim: [f32; 3],
    /// Lueur intérieure près du bord (`inset 0 0 8px` de `--lg-shade`).
    pub glow: f32,
    /// Ombre portée : force, décalage vers le bas, étalement (pixels).
    pub shadow: [f32; 3],
}

/// Le verre de Vela : discret, sur fond sombre.
pub const BUTTON: Tune = Tune {
    force: 1.0,
    blur: 1.2,
    dim: 0.3,
    vivid: 0.0,
    veil: 0.0,
    fill: [0.05, 0.018, 0.03],
    rim: [0.03, 0.15, 0.065],
    glow: 0.018,
    shadow: [0.18, 3.0, 8.0],
};

type Rgb = [f32; 3];

struct Mip {
    width: usize,
    height: usize,
    data: Vec<Rgb>,
}

impl Mip {
    /// Lecture bilinéaire, bords répétés ; `u`, `v` de 0 à 1, `v` vers le bas.
    fn sample(&self, u: f32, v: f32) -> Rgb {
        let x = (u * self.width as f32 - 0.5).clamp(0.0, self.width as f32 - 1.0);
        let y = (v * self.height as f32 - 0.5).clamp(0.0, self.height as f32 - 1.0);
        let (x0, y0) = (x.floor() as usize, y.floor() as usize);
        let (x1, y1) = ((x0 + 1).min(self.width - 1), (y0 + 1).min(self.height - 1));
        let (fx, fy) = (x - x0 as f32, y - y0 as f32);
        let at = |x: usize, y: usize| self.data[y * self.width + x];
        let (a, b, c, d) = (at(x0, y0), at(x1, y0), at(x0, y1), at(x1, y1));
        let mut out = [0.0; 3];
        for i in 0..3 {
            let top = a[i] + (b[i] - a[i]) * fx;
            let bottom = c[i] + (d[i] - c[i]) * fx;
            out[i] = top + (bottom - top) * fy;
        }
        out
    }

    fn halved(&self) -> Mip {
        let width = (self.width / 2).max(1);
        let height = (self.height / 2).max(1);
        let mut data = Vec::with_capacity(width * height);
        for y in 0..height {
            for x in 0..width {
                let mut sum = [0.0; 3];
                for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                    let sx = (x * 2 + dx).min(self.width - 1);
                    let sy = (y * 2 + dy).min(self.height - 1);
                    let texel = self.data[sy * self.width + sx];
                    for i in 0..3 {
                        sum[i] += texel[i];
                    }
                }
                data.push([sum[0] / 4.0, sum[1] / 4.0, sum[2] / 4.0]);
            }
        }
        Mip {
            width,
            height,
            data,
        }
    }
}

/// Le décor de la fenêtre : un gris presque noir, à peine modelé. Avec ses
/// versions réduites, qui servent de flou au verre.
pub struct Scene {
    /// Taille de la fenêtre, en pixels de la page.
    view: (f32, f32),
    mips: Vec<Mip>,
}

fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn mix(a: Rgb, b: Rgb, t: f32) -> Rgb {
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
    ]
}

fn hex(color: u32) -> Rgb {
    [
        ((color >> 16) & 0xff) as f32 / 255.0,
        ((color >> 8) & 0xff) as f32 / 255.0,
        (color & 0xff) as f32 / 255.0,
    ]
}

fn hash(x: i32, y: i32, salt: u32) -> f32 {
    let mut h = (x as u32).wrapping_mul(0x9E37_79B1)
        ^ (y as u32).wrapping_mul(0x85EB_CA77)
        ^ salt.wrapping_mul(0xC2B2_AE3D);
    h ^= h >> 15;
    h = h.wrapping_mul(0x2C1B_3C6D);
    h ^= h >> 12;
    h = h.wrapping_mul(0x297A_2D39);
    h ^= h >> 15;
    (h & 0x00FF_FFFF) as f32 / 16_777_216.0
}

impl Scene {
    pub fn generate(view_width: f32, view_height: f32, palette: (u32, u32)) -> Self {
        let width = ((view_width * DENSE).ceil() as usize).max(2);
        let height = ((view_height * DENSE).ceil() as usize).max(2);
        // Un gris presque noir, neutre, un rien plus clair en haut.
        let top = hex(palette.0);
        let bottom = hex(palette.1);
        // Deux lueurs très faibles, comme une lumière rasante sur une surface
        // sombre : elles donnent au verre quelque chose à courber.
        // (centre x, centre y en fraction de la hauteur, rayon, force)
        let glows: [(f32, f32, f32, f32); 2] = [(60.0, 0.06, 300.0, 0.032), (180.0, 0.92, 360.0, 0.018)];

        let mut data = Vec::with_capacity(width * height);
        for iy in 0..height {
            let y = (iy as f32 + 0.5) / DENSE;
            let t = y / view_height;
            let base = mix(top, bottom, smoothstep(0.0, 1.0, t));
            for ix in 0..width {
                let x = (ix as f32 + 0.5) / DENSE;
                let mut light = 0.0;
                for (gx, gy, radius, strength) in glows {
                    let dx = x - gx;
                    let dy = y - gy * view_height;
                    light += (-(dx * dx + dy * dy) / (radius * radius)).exp() * strength;
                }
                // Un grain imperceptible : sans lui, un dégradé aussi doux
                // fait des bandes à l'écran.
                let grain = (hash(ix as i32, iy as i32, 7) - 0.5) * 0.008;
                data.push([
                    (base[0] + light + grain).clamp(0.0, 1.0),
                    (base[1] + light + grain).clamp(0.0, 1.0),
                    (base[2] + light * 1.04 + grain).clamp(0.0, 1.0),
                ]);
            }
        }

        let mut mips = vec![Mip {
            width,
            height,
            data,
        }];
        while mips.len() < 8 {
            let last = mips.last().unwrap();
            if last.width == 1 && last.height == 1 {
                break;
            }
            mips.push(last.halved());
        }
        Self {
            view: (view_width, view_height),
            mips,
        }
    }

    /// `textureLod` : `u`, `v` de 0 à 1 (`v` vers le haut, comme dans le shader).
    fn texture_lod(&self, u: f32, v: f32, lod: f32) -> Rgb {
        let lod = lod.clamp(0.0, (self.mips.len() - 1) as f32);
        let low = lod.floor() as usize;
        let high = (low + 1).min(self.mips.len() - 1);
        let a = self.mips[low].sample(u, 1.0 - v);
        if high == low {
            return a;
        }
        mix(a, self.mips[high].sample(u, 1.0 - v), lod - low as f32)
    }

    /// Le décor entier, comme image opaque (ordre BGRA, celui de gpui).
    fn image(&self) -> Arc<RenderImage> {
        let base = &self.mips[0];
        let mut bytes = Vec::with_capacity(base.width * base.height * 4);
        for texel in &base.data {
            bytes.extend_from_slice(&[to_byte(texel[2]), to_byte(texel[1]), to_byte(texel[0]), 255]);
        }
        render_image(base.width, base.height, bytes)
    }
}

fn to_byte(value: f32) -> u8 {
    (value.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
}

fn render_image(width: usize, height: usize, bytes: Vec<u8>) -> Arc<RenderImage> {
    let buffer = RgbaImage::from_raw(width as u32, height as u32, bytes).expect("taille d'image");
    Arc::new(RenderImage::new(vec![Frame::new(buffer)]))
}

fn luma(c: Rgb) -> f32 {
    c[0] * 0.299 + c[1] * 0.587 + c[2] * 0.114
}

/// Marges de l'image d'un verre autour de sa forme, pour son ombre portée :
/// gauche, haut, droite, bas.
const MARGIN: [f32; 4] = [14.0, 8.0, 14.0, 20.0];
/// Le nombre de verres calculés qu'on garde.
const GLASSES_KEPT: usize = 96;

/// Le fragment shader du portfolio, pour un seul verre, en un point de la
/// page. `x`, `y` : pixels de la page, `y` vers le bas. Rend la couleur (non
/// prémultipliée) et l'opacité.
fn glass_pixel(scene: &Scene, rect: [f32; 4], radius: f32, tune: Tune, x: f32, y: f32) -> [f32; 4] {
    let (view_w, view_h) = scene.view;
    let reach = [view_w, REACH_PAGE];
    // Le shader compte y vers le haut.
    let p = [x, view_h - y];
    let g = [
        rect[0] + rect[2] / 2.0,
        view_h - (rect[1] + rect[3] / 2.0),
        rect[2] / 2.0,
        rect[3] / 2.0,
    ];
    let scale = (rect[2].min(rect[3]) / GRAIN).max(1.0); // glassScale
    let d = [p[0] - g[0], p[1] - g[1]];

    // distance au contour (< 0 à l'intérieur)
    let q = [d[0].abs() - g[2] + radius, d[1].abs() - g[3] + radius];
    let sd = (q[0].max(0.0).powi(2) + q[1].max(0.0).powi(2)).sqrt() + q[0].max(q[1]).min(0.0)
        - radius;
    if sd > 40.0 {
        return [0.0; 4];
    }
    // l'ombre portée : un peu plus bas, diffuse
    let [shadow, drop, spread] = tune.shadow;
    let qd = [q[0], (d[1] + drop).abs() - g[3] + radius];
    let sdd = (qd[0].max(0.0).powi(2) + qd[1].max(0.0).powi(2)).sqrt()
        + qd[0].max(qd[1]).min(0.0)
        - radius;
    let drop_shade = shadow * (1.0 - smoothstep(-spread, spread, sdd)) * smoothstep(-1.0, 1.0, sd);
    if sd > 1.0 {
        return [0.0, 0.0, 0.0, drop_shade];
    }

    // direction de la déviation : celle qui sort de la forme
    let offset = (24.0 * (scale - 1.0)).min((g[2].min(g[3]) - radius).max(0.0));
    let qs = [q[0] + offset, q[1] + offset];
    let mut n = if qs[0] > 0.0 && qs[1] > 0.0 {
        let length = (qs[0] * qs[0] + qs[1] * qs[1]).sqrt();
        [qs[0] / length, qs[1] / length]
    } else if qs[0] > qs[1] {
        [1.0, 0.0]
    } else {
        [0.0, 1.0]
    };
    if d[0] < 0.0 {
        n[0] = -n[0];
    }
    if d[1] < 0.0 {
        n[1] = -n[1];
    }

    let inside = 1.0 - smoothstep(-1.0, 1.0, sd);
    let side = 2.0 * g[2].min(g[3]);
    let deep = (-sd).max(0.0) / scale;
    // trois couches : le liseré, le bord, le coin
    let rim = (-deep * FALL[0]).exp();
    let edge = (-deep * FALL[1]).exp();
    let corner_at = ((g[2] - d[0].abs()) / (2.0 * g[2])).max((g[3] - d[1].abs()) / (2.0 * g[3]))
        * side
        / scale;
    let corner = (-corner_at.max(0.0) * FALL[2]).exp();
    let push = PUSH[0] * rim + PUSH[1] * edge + PUSH[2] * corner;
    // l'ondulation : une déviation en travers, qui n'existe que dans le liseré
    let wave = (deep * scale / side * 25.0).sin() * PUSH[3] * rim;
    let shift = [
        inside * tune.force * (n[0] * push + n[1] * wave) * reach[0],
        inside * tune.force * (n[1] * push - n[0] * wave) * reach[1],
    ];
    let squeeze = inside
        * smoothstep(1.3, 2.6, scale)
        * tune.force
        * (n[0].abs() * reach[0] + n[1].abs() * reach[1])
        * (PUSH[0] * FALL[0] * rim + PUSH[1] * FALL[1] * edge)
        / scale;
    let mist = inside * tune.veil;
    let veil_shade = 1.0 + (0.7 - 1.0) * (0.5 - d[1] / (2.0 * g[3])).clamp(0.0, 1.0);
    let lip = inside * rim.max(edge * 0.5);
    let blur = inside * tune.blur;
    let hush = tune.dim.max(0.0) * inside;
    let vivid = tune.vivid * inside;

    let u = p[0] / view_w + shift[0] / view_w;
    let v = p[1] / view_h + shift[1] / view_h;
    // flou gaussien : neuf lectures en grille tournée, dans une version réduite du décor
    let base = &scene.mips[0];
    let texel = [1.0 / base.width as f32, 1.0 / base.height as f32];
    let spread = blur * DENSE;
    let mut lod = (spread * 0.7).max(0.001).log2().max((1.0 + squeeze * DENSE).log2() - 1.0).max(0.0);
    lod = lod.max(2.6 * lip);
    let a = [1.04 * spread * texel[0], 0.6 * spread * texel[1]];
    let b = [-0.6 * spread * texel[0], 1.04 * spread * texel[1]];
    let mut c = scene.texture_lod(u, v, lod);
    let taps: [([f32; 2], f32); 8] = [
        ([a[0], a[1]], 0.487),
        ([-a[0], -a[1]], 0.487),
        ([b[0], b[1]], 0.487),
        ([-b[0], -b[1]], 0.487),
        ([a[0] + b[0], a[1] + b[1]], 0.237),
        ([-a[0] - b[0], -a[1] - b[1]], 0.237),
        ([a[0] - b[0], a[1] - b[1]], 0.237),
        ([-a[0] + b[0], -a[1] + b[1]], 0.237),
    ];
    for (delta, weight) in taps {
        let s = scene.texture_lod(u + delta[0], v + delta[1], lod);
        for i in 0..3 {
            c[i] += s[i] * weight;
        }
    }
    for channel in &mut c {
        *channel /= 3.896;
    }
    let l = luma(c);
    for channel in &mut c {
        *channel = l + (*channel - l) * (1.0 + vivid);
    }
    // seuls les points très clairs vus à travers le verre sont atténués
    let dim = 1.0 - hush * smoothstep(0.62, 0.95, luma(c));

    // La matière (les couches CSS des boutons du portfolio) :
    // la teinte, plus claire en haut et en bas qu'au milieu ;
    let across = ((y - rect[1]) / rect[3]).clamp(0.0, 1.0);
    let fill = if across < 0.5 {
        tune.fill[0] + (tune.fill[1] - tune.fill[0]) * across * 2.0
    } else {
        tune.fill[1] + (tune.fill[2] - tune.fill[1]) * (across - 0.5) * 2.0
    };
    // la lueur intérieure, qui s'éteint en quelques pixels ;
    let depth = (-sd).max(0.0);
    let glow = tune.glow * (-depth / 4.0).exp();
    // le filet de lumière : un pixel sur le bord, vif là où le bord regarde
    // la lumière (en haut à gauche), et à l'opposé (en bas à droite).
    let outward = {
        let mut normal = if q[0] > 0.0 && q[1] > 0.0 {
            let length = (q[0] * q[0] + q[1] * q[1]).sqrt();
            [q[0] / length, q[1] / length]
        } else if q[0] > q[1] {
            [1.0, 0.0]
        } else {
            [0.0, 1.0]
        };
        if d[0] < 0.0 {
            normal[0] = -normal[0];
        }
        if d[1] < 0.0 {
            normal[1] = -normal[1];
        }
        normal
    };
    // (ici y monte : la lumière vient d'en haut à gauche, donc de (-x, +y))
    let facing = outward[0] * -0.6 + outward[1] * 0.8;
    let band = 1.0 - smoothstep(0.35, 1.5, depth);
    let line = band
        * (tune.rim[0]
            + tune.rim[1] * facing.max(0.0).powf(1.6)
            + tune.rim[2] * (-facing).max(0.0).powf(1.6));
    let white = (fill + glow + line).clamp(0.0, 1.0);

    for channel in &mut c {
        *channel = (*channel * dim) * (1.0 - mist) + veil_shade * mist;
        *channel += (1.0 - *channel) * white;
        *channel *= 1.0 - drop_shade;
    }
    // dessiné par-dessus le décor : le bord se fond dans ce qui est dessous
    let alpha = inside + (1.0 - inside) * drop_shade;
    if alpha <= 0.0 {
        return [0.0; 4];
    }
    let cover = inside / alpha;
    [c[0] * cover, c[1] * cover, c[2] * cover, alpha]
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Key([i32; 5]);

/// Le décor et les verres déjà calculés d'une fenêtre.
#[derive(Default)]
pub struct GlassLayer {
    /// Le fond, du haut vers le bas ; (0, 0) : le gris par défaut.
    palette: (u32, u32),
    scene: Option<Scene>,
    backdrop: Option<Arc<RenderImage>>,
    scale: f32,
    glasses: HashMap<Key, Arc<RenderImage>>,
    corners: HashMap<Key, Arc<RenderImage>>,
    stale: Vec<Arc<RenderImage>>,
}

impl GlassLayer {
    /// Change les couleurs du fond (un thème) : le décor et tous les verres
    /// sont à recalculer.
    pub fn set_palette(&mut self, top: u32, bottom: u32) {
        if self.palette == (top, bottom) {
            return;
        }
        self.palette = (top, bottom);
        self.scene = None;
        self.stale.extend(self.backdrop.take());
        self.stale.extend(self.glasses.drain().map(|(_, image)| image));
        self.stale.extend(self.corners.drain().map(|(_, image)| image));
    }

    /// Recalcule le décor si la fenêtre a changé de taille.
    fn ensure(&mut self, window: &mut Window) {
        let view = window.viewport_size();
        let (width, height) = (f32::from(view.width), f32::from(view.height));
        let scale = window.scale_factor();
        let current = self.scene.as_ref().map(|scene| scene.view);
        if current == Some((width, height)) && self.scale == scale {
            return;
        }
        self.stale.extend(self.backdrop.take());
        self.stale.extend(self.glasses.drain().map(|(_, image)| image));
        self.stale.extend(self.corners.drain().map(|(_, image)| image));
        let palette = if self.palette == (0, 0) { (0x1a1a1c, 0x121213) } else { self.palette };
        let scene = Scene::generate(width, height, palette);
        self.backdrop = Some(scene.image());
        self.scene = Some(scene);
        self.scale = scale;
    }

    /// Peint le décor partout sauf dans `hole` (la page), dont il arrondit les
    /// coins. Sans trou, le décor couvre toute la fenêtre. À appeler en
    /// premier, sous tout le reste de l'interface.
    pub fn paint_backdrop(
        &mut self,
        hole: Option<Bounds<Pixels>>,
        radius: Pixels,
        window: &mut Window,
    ) {
        self.ensure(window);
        for image in self.stale.drain(..) {
            let _ = window.drop_image(image);
        }
        let view = window.viewport_size();
        let full = Bounds::new(point(px(0.), px(0.)), view);
        let Some(backdrop) = self.backdrop.clone() else {
            return;
        };
        let Some(hole) = hole else {
            let _ = window.paint_image(full, Corners::default(), backdrop, 0, false);
            return;
        };
        let right = hole.origin.x + hole.size.width;
        let bottom = hole.origin.y + hole.size.height;
        let strips = [
            Bounds::new(point(px(0.), px(0.)), size(hole.origin.x, view.height)),
            Bounds::new(point(hole.origin.x, px(0.)), size(view.width - hole.origin.x, hole.origin.y)),
            Bounds::new(point(right, hole.origin.y), size(view.width - right, view.height - hole.origin.y)),
            Bounds::new(point(hole.origin.x, bottom), size(hole.size.width, view.height - bottom)),
        ];
        for strip in strips {
            window.with_content_mask(Some(ContentMask { bounds: strip }), |window| {
                let _ = window.paint_image(full, Corners::default(), backdrop.clone(), 0, false);
            });
        }

        // Les quatre coins : le décor, découpé autour d'un quart de cercle.
        let r = f32::from(radius);
        if r <= 0.0 {
            return;
        }
        let corners = [
            (hole.origin.x, hole.origin.y, 1.0, 1.0),
            (right - radius, hole.origin.y, -1.0, 1.0),
            (hole.origin.x, bottom - radius, 1.0, -1.0),
            (right - radius, bottom - radius, -1.0, -1.0),
        ];
        for (index, (x, y, dx, dy)) in corners.into_iter().enumerate() {
            let key = Key([f32::from(x) as i32, f32::from(y) as i32, index as i32, r as i32, 0]);
            let image = match self.corners.get(&key) {
                Some(image) => image.clone(),
                None => {
                    let image = self.corner_image(f32::from(x), f32::from(y), r, dx, dy);
                    self.corners.insert(key, image.clone());
                    image
                }
            };
            let bounds = Bounds::new(point(x, y), size(radius, radius));
            let _ = window.paint_image(bounds, Corners::default(), image, 0, false);
        }
    }

    fn corner_image(&self, x: f32, y: f32, radius: f32, dx: f32, dy: f32) -> Arc<RenderImage> {
        let scene = self.scene.as_ref().expect("décor");
        let side = (radius * self.scale).ceil().max(1.0) as usize;
        // Le centre du quart de cercle, à l'opposé du coin.
        let center = [
            if dx > 0.0 { radius } else { 0.0 },
            if dy > 0.0 { radius } else { 0.0 },
        ];
        let mut bytes = Vec::with_capacity(side * side * 4);
        for iy in 0..side {
            for ix in 0..side {
                let lx = (ix as f32 + 0.5) / self.scale;
                let ly = (iy as f32 + 0.5) / self.scale;
                let distance = ((lx - center[0]).powi(2) + (ly - center[1]).powi(2)).sqrt();
                let alpha = ((distance - radius) * self.scale + 0.5).clamp(0.0, 1.0);
                let c = scene.texture_lod((x + lx) / scene.view.0, 1.0 - (y + ly) / scene.view.1, 0.0);
                bytes.extend_from_slice(&[to_byte(c[2]), to_byte(c[1]), to_byte(c[0]), to_byte(alpha)]);
            }
        }
        render_image(side, side, bytes)
    }

    /// Peint un verre de la forme `bounds` (rectangle arrondi de rayon
    /// `radius`), par-dessus le décor déjà peint.
    ///
    /// `slide` : de combien l'élément est décalé à l'horizontale par une
    /// animation en cours. Le verre est calculé pour la place où l'élément
    /// s'arrêtera, et seulement peint décalé : une barre qui glisse ne
    /// recalcule donc rien d'une image à l'autre.
    pub fn paint_glass(
        &mut self,
        bounds: Bounds<Pixels>,
        radius: Pixels,
        tune: Tune,
        slide: Pixels,
        window: &mut Window,
    ) {
        let home = Bounds::new(point(bounds.origin.x - slide, bounds.origin.y), bounds.size);
        self.paint_glass_moved(home, radius, tune, point(slide, px(0.)), window);
    }

    /// Comme `paint_glass`, pour un verre en mouvement dans les deux sens : il
    /// est calculé pour `home`, la place où il était (ou sera) au repos, et
    /// seulement peint décalé de `offset`. Un verre qui voyage ne recalcule
    /// donc rien d'une image à l'autre.
    pub fn paint_glass_moved(
        &mut self,
        home: Bounds<Pixels>,
        radius: Pixels,
        tune: Tune,
        offset: Point<Pixels>,
        window: &mut Window,
    ) {
        let Some(scene) = self.scene.as_ref() else {
            return;
        };
        let rect = [
            f32::from(home.origin.x),
            f32::from(home.origin.y),
            f32::from(home.size.width),
            f32::from(home.size.height),
        ];
        let radius = f32::from(radius).min(rect[2].min(rect[3]) / 2.0);
        let key = Key([
            (rect[0] * 4.0) as i32,
            (rect[1] * 4.0) as i32,
            (rect[2] * 4.0) as i32,
            (rect[3] * 4.0) as i32,
            (radius * 4.0) as i32,
        ]);
        let outer = [
            rect[0] - MARGIN[0],
            rect[1] - MARGIN[1],
            rect[2] + MARGIN[0] + MARGIN[2],
            rect[3] + MARGIN[1] + MARGIN[3],
        ];
        let image = match self.glasses.get(&key) {
            Some(image) => image.clone(),
            None => {
                let width = (outer[2] * self.scale).ceil() as usize;
                let height = (outer[3] * self.scale).ceil() as usize;
                let mut bytes = Vec::with_capacity(width * height * 4);
                for iy in 0..height {
                    for ix in 0..width {
                        let x = outer[0] + (ix as f32 + 0.5) / self.scale;
                        let y = outer[1] + (iy as f32 + 0.5) / self.scale;
                        let c = glass_pixel(scene, rect, radius, tune, x, y);
                        bytes.extend_from_slice(&[to_byte(c[2]), to_byte(c[1]), to_byte(c[0]), to_byte(c[3])]);
                    }
                }
                let image = render_image(width, height, bytes);
                // Une liste qu'on fait défiler demande un verre par position :
                // au-delà d'une centaine, on repart de zéro plutôt que de
                // les garder tous.
                if self.glasses.len() >= GLASSES_KEPT {
                    self.stale.extend(self.glasses.drain().map(|(_, image)| image));
                }
                self.glasses.insert(key, image.clone());
                image
            }
        };
        let target = Bounds::new(
            point(px(outer[0]) + offset.x, px(outer[1]) + offset.y),
            size(px(outer[2]), px(outer[3])),
        );
        let _ = window.paint_image(target, Corners::default(), image, 0, false);
    }
}
