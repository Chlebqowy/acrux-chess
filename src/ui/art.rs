//! The pieces (`assets/pieces`) and the players' icons (`assets/players`), drawn once at a large size
//! and scaled down by the graphics card.

use crate::player::Seat;
use acrux::orbit::backend::BackendKind;
use cozy_chess::{Color, Piece};
use egui::{Color32, ColorImage, Context, Id, Painter, Rect, TextureFilter, TextureHandle, TextureOptions, pos2};
use resvg::{tiny_skia, usvg};
use std::sync::Arc;

/// Pixels a side: more than a square has on a 4K screen.
const SIZE: u32 = 320;

macro_rules! set {
    ($($name:literal)*) => { [$(include_bytes!(concat!("../../assets/", $name, ".svg"))),*] };
}

/// In the order of cozy-chess: white, then black, each from pawn to king.
static PIECES: [&[u8]; 12] = set!(
    "pieces/wP" "pieces/wN" "pieces/wB" "pieces/wR" "pieces/wQ" "pieces/wK"
    "pieces/bP" "pieces/bN" "pieces/bB" "pieces/bR" "pieces/bQ" "pieces/bK"
);

static PLAYERS: [&[u8]; 8] = set!(
    "players/person" "players/stockfish" "players/engine" "players/claude" "players/codex" "players/gemini"
    "players/kimi" "players/local"
);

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
    let textures = PIECES.iter().chain(&PLAYERS).enumerate().map(|(n, svg)| ctx.load_texture(format!("art-{n}"), render(svg), options));
    Arc::new(textures.collect())
}

fn render(svg: &[u8]) -> ColorImage {
    let size = [SIZE as usize; 2];
    let drawn = usvg::Tree::from_data(svg, &usvg::Options::default()).ok().zip(tiny_skia::Pixmap::new(SIZE, SIZE));
    let Some((tree, mut pixels)) = drawn else { return ColorImage::filled(size, Color32::TRANSPARENT) };
    let scale = SIZE as f32 / tree.size().width().max(tree.size().height());
    resvg::render(&tree, tiny_skia::Transform::from_scale(scale, scale), &mut pixels.as_mut());
    ColorImage::from_rgba_premultiplied(size, pixels.data())
}

pub(super) fn paint_piece(painter: &Painter, rect: Rect, piece: Piece, color: Color) {
    paint(painter, rect.shrink(rect.width() * 0.03), color as usize * 6 + piece as usize);
}

pub(super) fn paint_player(painter: &Painter, rect: Rect, seat: &Seat) {
    paint(painter, rect, PIECES.len() + player(seat));
}

fn paint(painter: &Painter, rect: Rect, art: usize) {
    let id = Id::unique("chess-art");
    let ctx = painter.ctx();
    let set = ctx.data(|d| d.get_temp::<Set>(id)).unwrap_or_else(|| {
        let set = load(ctx);
        ctx.data_mut(|d| d.insert_temp(id, Arc::clone(&set)));
        set
    });
    let whole = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
    painter.image(set[art].id(), rect, whole, Color32::WHITE);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_piece_is_drawn_and_different() {
        let all: Vec<_> = PIECES.iter().chain(&PLAYERS).map(|svg| render(svg)).collect();
        for (n, image) in all.iter().enumerate() {
            let filled = image.pixels.iter().filter(|p| p.a() == 255).count();
            assert!(filled > (SIZE * SIZE / 6) as usize, "piece {n}: {filled}");
            assert!(all[..n].iter().all(|other| other.pixels != image.pixels));
        }
        assert_eq!((Piece::Pawn as usize, Piece::King as usize, Color::Black as usize), (0, 5, 1));
    }
}
