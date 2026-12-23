//! The pieces (`assets/pieces`) and the players' icons (`assets/players`), drawn once at a large size
//! and scaled down by the graphics card. The small icons (`assets/icons`) are drawn pixel by pixel.

use crate::player::Seat;
use acrux::orbit::backend::BackendKind;
use crate::game::{Kind, Piece};
use cozy_chess::Color;
use egui::{Color32, ColorImage, Context, Id, Painter, Pos2, Rect, TextureFilter, TextureHandle, TextureOptions, Vec2, pos2};
use resvg::{tiny_skia, usvg};
use std::path::Path;
use std::sync::Arc;

/// Pixels a side: more than a square has on a 4K screen.
const SIZE: u32 = 320;

macro_rules! set {
    ($($name:literal)*) => { [$(include_bytes!(concat!("../../assets/", $name))),*] };
}

/// White, then black, each from pawn to king.
static PIECES: [&[u8]; 12] = set!(
    "pieces/wP.svg" "pieces/wN.svg" "pieces/wB.svg" "pieces/wR.svg" "pieces/wQ.svg" "pieces/wK.svg"
    "pieces/bP.svg" "pieces/bN.svg" "pieces/bB.svg" "pieces/bR.svg" "pieces/bQ.svg" "pieces/bK.svg"
);

/// What fairy pieces can look like: a figure on a foot, drawn around (0, 0), about 10 units each way.
pub(super) const LOOKS: [(&str, &str); 11] = [
    ("Star", "M0-11 3-4 10.500-3.400 4.800 1.500 6.600 9 0 5-6.600 9-4.800 1.500-10.500-3.400-3-4z"),
    ("Moon", "M3.500-10A10 10 0 1 0 9.500 4.500 8 8 0 0 1 3.500-10z"),
    ("Gem", "M-5.500-9H5.500L10.500-2.500 0 10-10.500-2.500z"),
    ("Clover", "M-4.300-5.500a4.800 4.800 0 1 1 8.600 0 4.900 4.900 0 1 1-1 8.400L4 9H-4L-3.300 2.900a4.900 4.900 0 1 1-1-8.400z"),
    ("Ring", "M0-10a10 10 0 1 0 0 20 10 10 0 1 0 0-20zM0-3.800a3.800 3.800 0 1 1 0 7.600 3.800 3.800 0 1 1 0-7.600z"),
    ("Bolt", "M3-11-7.500 1.500H-1L-3.500 10 7.500-3H1z"),
    ("Horns", "M-9-10.500C-6-7-6-3.500-2.500-2.500H2.500C6-3.500 6-7 9-10.500 12.500-3.500 9.500 3.500 4.500 6V9H-4.500V6C-9.500 3.500-12.500-3.500-9-10.500z"),
    ("Flame", "M1-11.500C2-6.500 9-4 9 2.500A9 7.500 0 0 1-9 2.500C-9-1-6.500-3-5.500-6-4-5-3.500-4-3-2.500-.500-5 1-8 1-11.500z"),
    ("Knook", "M-2.3 -8.9L0.2 -6.5C6.3 -6.0 9.8 -0.7 8.8 10.1H-5.2C-4.9 6.3 -2.3 4.4 -0.2 2.6 -2.1 2.8 -3.7 3.7 -5.1 5.1L-6.8 5.8 -9.8 3.0C-8.9 -0.2 -7.0 -3.0 -4.7 -5.1z"),
    ("Checker", ""),
    ("Crowned checker", ""),
];

/// From here on they are discs, one or two of them.
const DISCS: usize = 9;

/// The one that stands on a rook's tower.
pub(super) const KNOOK: usize = 8;

static PLAYERS: [&[u8]; 9] = set!(
    "players/person.svg" "players/stockfish.png" "players/engine.svg" "players/claude.svg" "players/codex.svg"
    "players/gemini.svg" "players/kimi.svg" "players/local.svg" "players/quadriga.png"
);

/// Simpler than the board's pieces, whose thick outline and shading would blur at this size.
static ICONS: [&str; 6] = [
    include_str!("../../assets/icons/P.svg"),
    include_str!("../../assets/icons/N.svg"),
    include_str!("../../assets/icons/B.svg"),
    include_str!("../../assets/icons/R.svg"),
    include_str!("../../assets/icons/Q.svg"),
    include_str!("../../assets/icons/K.svg"),
];

fn player(seat: &Seat) -> usize {
    match seat {
        Seat::Human => 0,
        Seat::Engine { name, .. } if name.to_lowercase().contains("stockfish") => 1,
        Seat::Engine { .. } => 2,
        Seat::Agent { kind, .. } => match kind {
            BackendKind::Claude => 3,
            BackendKind::Codex => 4,
            BackendKind::Agy => 5,
            BackendKind::Kimi => 6,
            BackendKind::Local => 7,
        },
    }
}

type Set = Arc<Vec<TextureHandle>>;

fn load(ctx: &Context) -> Set {
    let options = TextureOptions { mipmap_mode: Some(TextureFilter::Linear), ..TextureOptions::LINEAR };
    let fairies = Color::ALL.into_iter().flat_map(|color| (0..LOOKS.len()).map(move |look| fairy(look, color).into_bytes()));
    let all = PIECES.iter().chain(&PLAYERS).map(|art| art.to_vec()).chain(fairies);
    let textures = all.enumerate().map(|(n, art)| ctx.load_texture(format!("art-{n}"), bundled(&art), options));
    Arc::new(textures.collect())
}

/// Stockfish's logo and Quadriga's horses only exist in pixels, the rest is SVG.
fn bundled(art: &[u8]) -> ColorImage {
    if art.starts_with(b"\x89PNG") {
        return raster(art, SIZE).unwrap_or_else(|_| ColorImage::filled([SIZE as usize; 2], Color32::TRANSPARENT));
    }
    render(art, SIZE)
}

fn render(svg: &[u8], pixels: u32) -> ColorImage {
    let size = [pixels as usize; 2];
    let drawn = usvg::Tree::from_data(svg, &usvg::Options::default()).ok().zip(tiny_skia::Pixmap::new(pixels, pixels));
    let Some((tree, mut pixels)) = drawn else { return ColorImage::filled(size, Color32::TRANSPARENT) };
    let (side, whole) = (pixels.width() as f32, tree.size());
    let scale = side / whole.width().max(whole.height());
    let (x, y) = ((side - whole.width() * scale) / 2.0, (side - whole.height() * scale) / 2.0);
    resvg::render(&tree, tiny_skia::Transform::from_row(scale, 0.0, 0.0, scale, x, y), &mut pixels.as_mut());
    ColorImage::from_rgba_premultiplied(size, pixels.data())
}

/// A piece's drawing: its place in [`Piece::ALL`], then those in [`LOOKS`].
fn figure(piece: Piece, kinds: &[Kind]) -> usize {
    let look = || kinds.iter().find(|k| k.piece() == piece).map_or(0, |k| k.look as usize % LOOKS.len());
    Piece::ALL.iter().position(|p| *p == piece).unwrap_or_else(|| Piece::ALL.len() + look())
}

/// `kinds` has the fairy pieces' looks.
pub(super) fn paint_piece(painter: &Painter, rect: Rect, piece: Piece, color: Color, kinds: &[Kind]) {
    let place = rect.shrink(rect.width() * 0.03);
    if let Some((texture, tint)) = picture(painter.ctx(), piece, color, kinds, SIZE) {
        painter.image(texture.id(), place, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), tint);
        return;
    }
    let (figure, side) = (figure(piece, kinds), color as usize);
    let art = match figure.checked_sub(Piece::ALL.len()) {
        Some(look) => PIECES.len() + PLAYERS.len() + side * LOOKS.len() + look,
        None => side * Piece::ALL.len() + figure,
    };
    paint(painter, place, art);
}

/// The picture someone chose for a piece, if it can be read, and what to tint it with. Black's piece may
/// do with a darker version of White's.
fn picture(ctx: &Context, piece: Piece, color: Color, kinds: &[Kind], pixels: u32) -> Option<(TextureHandle, Color32)> {
    let [white, black] = &kinds.iter().find(|k| k.piece() == piece)?.pictures;
    let (path, tint) = match color {
        Color::White => (white.as_ref().or(black.as_ref())?, Color32::WHITE),
        Color::Black => match black {
            Some(path) => (path, Color32::WHITE),
            None => (white.as_ref()?, Color32::from_gray(0x70)),
        },
    };
    let id = Id::unique(("chess-picture", path, pixels));
    let texture = ctx.data(|d| d.get_temp::<Option<TextureHandle>>(id)).unwrap_or_else(|| {
        let big = TextureOptions { mipmap_mode: Some(TextureFilter::Linear), ..TextureOptions::LINEAR };
        let options = if pixels == SIZE { big } else { TextureOptions::NEAREST };
        let image = read_picture(path, pixels).ok();
        let texture = image.map(|image| ctx.load_texture(format!("picture-{}", path.display()), image, options));
        ctx.data_mut(|d| d.insert_temp(id, texture.clone()));
        texture
    });
    Some((texture?, tint))
}

/// An SVG, PNG, JPEG or WebP, in the middle of a square.
pub(super) fn read_picture(path: &Path, pixels: u32) -> Result<ColorImage, String> {
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("svg")) {
        usvg::Tree::from_data(&bytes, &usvg::Options::default()).map_err(|e| e.to_string())?;
        return Ok(render(&bytes, pixels));
    }
    raster(&bytes, pixels)
}

fn raster(bytes: &[u8], pixels: u32) -> Result<ColorImage, String> {
    let image = image::load_from_memory(bytes).map_err(|e| e.to_string())?;
    let small = image.resize(pixels, pixels, image::imageops::FilterType::Triangle).into_rgba8();
    let mut square = image::RgbaImage::new(pixels, pixels);
    let (x, y) = ((pixels - small.width()) / 2, (pixels - small.height()) / 2);
    image::imageops::overlay(&mut square, &small, x.into(), y.into());
    Ok(ColorImage::from_rgba_unmultiplied([pixels as usize; 2], &square))
}

/// A fairy piece in the manner of the board's set: thick outline, shaded collar and foot.
fn fairy(look: usize, color: Color) -> String {
    let [body, collar, foot] = if color == Color::White { ["#f0f0ec", "#d9d9d4", "#bfc0bd"] } else { ["#5a5f6a", "#3d4149", "#2a2d33"] };
    if look >= DISCS {
        let disc = |y: i32| format!(r#"<path d="M13.500 {y}v9.500c0 6 10 11 22.500 11s22.500-5 22.500-11v-9.500z"/><ellipse cx="36" cy="{y}" rx="22.500" ry="11.500"/>"#);
        let face = |y: i32| {
            format!(
                r#"<g fill="{foot}">{}</g><ellipse cx="36" cy="{y}" rx="22.500" ry="11.500" fill="{body}"/><ellipse cx="36" cy="{y}" rx="14" ry="6.500" fill="{collar}"/>"#,
                disc(y)
            )
        };
        let levels: &[i32] = if look == DISCS { &[37] } else { &[45, 27] };
        let edges: String = levels.iter().map(|y| disc(*y)).collect();
        // Each disc's own edge parts it from the one below.
        let faces: String = levels
            .iter()
            .map(|y| format!(r##"<g fill="#1a1a1a" stroke="#1a1a1a" stroke-width="4">{}</g>{}"##, disc(*y), face(*y)))
            .collect();
        return format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 72 72"><g fill="#1a1a1a" stroke="#1a1a1a" stroke-width="8" stroke-linejoin="round">{edges}</g>{faces}</svg>"##
        );
    }
    let (place, trunk, shade) = if look == KNOOK {
        // The horse looks over the battlements.
        (
            "translate(37 21) scale(1.550)",
            r#"<path d="M21.500 33h7v4h4v-4h7v4h4v-4h7v9.500L46.500 46v9h-21v-9l-4-3.500z"/>"#,
            "M22 42.500h28L46.500 46h-21z",
        )
    } else {
        ("translate(36 23) scale(1.500)", r#"<path d="M31 36h10l6.500 19h-23z"/>"#, "M29.500 40.500h13l1.700 5H27.800z")
    };
    let figure = format!(r#"<path transform="{place}" fill-rule="evenodd" d="{}"/>"#, LOOKS[look].1);
    let base = r#"<path d="M23.300 54.600h25.400c1.300 0 2.500.500 3.300 1.300l1.900 1.800c.500.500.700 1.100.700 1.800v2.800c0 .700-.500 1.200-1.200 1.200H18.600c-.700 0-1.200-.500-1.200-1.200v-2.800c0-.700.200-1.300.700-1.800l1.900-1.800c.900-.800 2.100-1.300 3.300-1.300z"/>"#;
    let edge = figure.replace("<path", r#"<path stroke-width="5.300""#);
    // Between the horse and the tower in front of it.
    let (over, eye) = if look == KNOOK {
        (
            trunk.replace("<path", r##"<path fill="#1a1a1a" stroke="#1a1a1a" stroke-width="4" stroke-linejoin="round""##),
            format!(r#"<circle cx="34" cy="17.500" r="2" fill="{foot}"/>"#),
        )
    } else {
        (String::new(), String::new())
    };
    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 72 72"><g fill="#1a1a1a" stroke="#1a1a1a" stroke-width="8" stroke-linejoin="round">{edge}{trunk}{base}</g><g fill="{body}">{figure}<g>{over}</g>{trunk}{base}</g>{eye}<path d="{shade}" fill="{collar}"/><path d="M17.900 58.100h36.200c.300.400.400.900.400 1.400v2.800c0 .700-.500 1.200-1.200 1.200H18.600c-.700 0-1.200-.500-1.200-1.200v-2.800c0-.500.200-1 .500-1.400z" fill="{foot}"/></svg>"##
    )
}

/// A small piece, at most a pixel away from `at`.
pub(super) fn paint_icon(painter: &Painter, at: Pos2, size: f32, piece: Piece, color: Color, kinds: &[Kind]) {
    let (ctx, scale) = (painter.ctx(), painter.ctx().pixels_per_point());
    let pixels = (size * scale).round().max(1.0) as u32;
    let min = (at.to_vec2() * scale).round() / scale;
    let rect = Rect::from_min_size(min.to_pos2(), Vec2::splat(pixels as f32 / scale));
    if let Some((texture, tint)) = picture(ctx, piece, color, kinds, pixels) {
        painter.image(texture.id(), rect, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), tint);
        return;
    }
    let figure = figure(piece, kinds);
    let id = Id::unique(("chess-icon", figure, color as usize, pixels));
    let texture = ctx.data(|d| d.get_temp::<TextureHandle>(id)).unwrap_or_else(|| {
        let image = render(icon(figure, color).as_bytes(), pixels);
        let texture = ctx.load_texture(format!("icon-{figure}-{color}"), image, TextureOptions::NEAREST);
        ctx.data_mut(|d| d.insert_temp(id, texture.clone()));
        texture
    });
    painter.image(texture.id(), rect, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
}

/// In the colours of the board's pieces. Black's body is between two of its tones, to stand out.
fn icon(figure: usize, color: Color) -> String {
    let (fill, shade) = if color == Color::White { ("#f0f0ec", "#bfc0bd") } else { ("#4b505a", "#2a2d33") };
    let svg = ICONS.get(figure).map_or_else(|| small_fairy(figure - ICONS.len()), |svg| (*svg).to_owned());
    svg.replace("FILL", fill).replace("SHADE", shade).replace("EDGE", "#1a1a1a")
}

fn small_fairy(look: usize) -> String {
    if look >= DISCS {
        let disc = |y: i32, fill: &str| format!(r#"<path d="M2.500 {y}v2.500c0 1.500 2.500 2.800 5.500 2.800s5.500-1.300 5.500-2.800V{y}z" fill="{fill}"/>"#);
        let one = |y: i32| {
            let edge = disc(y, "EDGE").replace("/>", r#" stroke="EDGE" stroke-width="1.300"/>"#);
            format!(
                r#"{edge}<ellipse cx="8" cy="{y}" rx="5.500" ry="2.800" fill="EDGE" stroke="EDGE" stroke-width="1.300"/>{}<ellipse cx="8" cy="{y}" rx="5.500" ry="2.800" fill="FILL"/>"#,
                disc(y, "SHADE")
            )
        };
        let discs = if look == DISCS { one(8) } else { one(10) + &one(5) };
        return format!(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16">{discs}</svg>"#);
    }
    let path = LOOKS[look].1;
    let (place, trunk) = if look == KNOOK {
        ("translate(8.300 4.300) scale(.400)", "M3.500 8h2v1.200h1.700V8h1.600v1.200h1.700V8h2v2.200L11.300 11v1H4.700v-1l-1.200-.800z")
    } else {
        ("translate(8 5.300) scale(.470)", "M6.800 8.500h2.400l1 3.500H5.800z")
    };
    let figure = |more: &str| format!(r#"<path transform="{place}" fill-rule="evenodd" d="{path}" {more}/>"#);
    let rest = |more: &str| format!(r#"<g {more}><path d="{trunk}"/><rect x="3.500" y="12" width="9" height="3" rx=".700"/></g>"#);
    let edge = |width: f32| format!(r#"fill="EDGE" stroke="EDGE" stroke-width="{width}" stroke-linejoin="round""#);
    format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16">{}{}{}{}<rect x="3.500" y="12" width="9" height="3" rx=".700" fill="SHADE"/></svg>"#,
        rest(&edge(1.1)),
        figure(&edge(2.4)),
        rest(r#"fill="FILL""#),
        figure(r#"fill="FILL""#)
    )
}

pub(super) fn paint_player(painter: &Painter, rect: Rect, seat: &Seat) {
    paint(painter, rect, PIECES.len() + player(seat));
}

/// The engine for four players.
pub(super) fn paint_engine(painter: &Painter, rect: Rect) {
    paint(painter, rect, PIECES.len() + PLAYERS.len() - 1);
}

/// A white piece in another colour.
pub(super) fn paint_tinted(painter: &Painter, rect: Rect, piece: Piece, tint: Color32) {
    paint_as(painter, rect.shrink(rect.width() * 0.03), figure(piece, &[]).min(5), tint);
}

fn paint(painter: &Painter, rect: Rect, art: usize) {
    paint_as(painter, rect, art, Color32::WHITE);
}

fn paint_as(painter: &Painter, rect: Rect, art: usize, tint: Color32) {
    let id = Id::unique("chess-art");
    let ctx = painter.ctx();
    let set = ctx.data(|d| d.get_temp::<Set>(id)).unwrap_or_else(|| {
        let set = load(ctx);
        ctx.data_mut(|d| d.insert_temp(id, Arc::clone(&set)));
        set
    });
    let whole = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
    painter.image(set[art].id(), rect, whole, tint);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_icons_are_easy_to_tell_apart() {
        for color in Color::ALL {
            let all: Vec<_> = (0..ICONS.len() + LOOKS.len()).map(|figure| render(icon(figure, color).as_bytes(), 16)).collect();
            for (n, a) in all.iter().enumerate() {
                for b in &all[..n] {
                    let apart = |(a, b): (&Color32, &Color32)| (0..4).any(|i| a.to_array()[i].abs_diff(b.to_array()[i]) > 40);
                    let differing = a.pixels.iter().zip(&b.pixels).filter(|p| apart(*p)).count();
                    assert!(differing >= 25, "{n}: only {differing} pixels");
                }
            }
        }
    }

    #[test]
    fn every_piece_is_drawn_and_different() {
        let fairies = Color::ALL.into_iter().flat_map(|color| (0..LOOKS.len()).map(move |look| render(fairy(look, color).as_bytes(), SIZE)));
        let all: Vec<_> = PIECES.iter().chain(&PLAYERS).map(|art| bundled(art)).chain(fairies).collect();
        for (n, image) in all.iter().enumerate() {
            let filled = image.pixels.iter().filter(|p| p.a() == 255).count();
            assert!(filled > (SIZE * SIZE / 6) as usize, "piece {n}: {filled}");
            assert!(all[..n].iter().all(|other| other.pixels != image.pixels));
        }
        assert_eq!((figure(Piece::Pawn, &[]), figure(Piece::King, &[]), Color::Black as usize), (0, 5, 1));
    }
}
