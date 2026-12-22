//! What happens on the board when a great or a brilliant move gets its badge. Times are in seconds since then.

use super::look::WHITE;
use super::review::color;
use crate::review::Verdict;
use egui::{Color32, Mesh, Painter, Pos2, Rect, Shape, Stroke, Vec2, emath::easing, lerp, vec2};
use std::f32::consts::{PI, TAU};

/// When the brilliant badge hits the board; the rest starts from there.
const IMPACT: f32 = 0.24;
const GOLD: Color32 = Color32::from_rgb(0xff, 0xdf, 0x8a);

/// How long it takes in all.
pub(super) fn length(verdict: Verdict) -> f32 {
    match verdict {
        Verdict::Brilliant => 1.9,
        Verdict::Great => 0.85,
        _ => 0.18,
    }
}

/// How far `t` is on the way from `start` to `start + length`.
fn part(t: f32, start: f32, length: f32) -> f32 {
    ((t - start) / length).clamp(0.0, 1.0)
}

/// Up and down again, once.
fn bump(t: f32) -> f32 {
    (t * PI).sin().max(0.0)
}

/// The size of the badge as a share, and its opacity. Never near zero, which egui's text can't draw.
pub(super) fn badge(verdict: Verdict, t: f32) -> (f32, f32) {
    match verdict {
        // Falls onto the board from above.
        Verdict::Brilliant => {
            let fall = part(t, 0.0, IMPACT);
            let bounce = 0.4 * bump(part(t, IMPACT, 0.28)) + 0.12 * bump(part(t, IMPACT + 0.28, 0.2));
            (lerp(3.2..=1.0, fall * fall) + bounce, part(t, 0.0, 0.12))
        }
        Verdict::Great => (lerp(0.6..=1.0, easing::cubic_out(part(t, 0.0, 0.18))) + 0.4 * bump(part(t, 0.06, 0.36)), 1.0),
        _ => (lerp(0.6..=1.0, easing::cubic_out(part(t, 0.0, 0.18))), 1.0),
    }
}

/// How much bigger the piece is.
pub(super) fn piece(verdict: Verdict, t: f32) -> f32 {
    match verdict {
        Verdict::Brilliant => 1.0 + 0.22 * bump(part(t, IMPACT, 0.5)),
        Verdict::Great => 1.0 + 0.1 * bump(part(t, 0.0, 0.34)),
        _ => 1.0,
    }
}

/// Below the piece that moved, above everything else.
pub(super) fn below(painter: &Painter, board: Rect, square: Rect, round: f32, verdict: Verdict, t: f32) {
    let (center, cell, tint) = (square.center(), square.width(), color(verdict));
    let painter = &painter.with_clip_rect(painter.clip_rect().intersect(board));
    match verdict {
        Verdict::Great => {
            // Deep enough for the white to stand out on light squares.
            let deep = Color32::from_rgb(0x1f, 0x62, 0xb4);
            glow(painter, center, cell * 2.1, deep.gamma_multiply(bump(part(t, 0.0, 0.85)).sqrt()));
            ring(painter, center, cell * 0.95, cell * 0.17, WHITE, part(t, 0.04, 0.5));
        }
        Verdict::Brilliant => {
            // The lights go down, and one goes on.
            let light = part(t, 0.0, IMPACT) * (1.0 - part(t, 1.25, 0.6));
            painter.rect_filled(board, round, Color32::from_black_alpha((125.0 * light) as u8));
            let burst = easing::cubic_out(part(t, IMPACT, 0.5));
            rays(painter, center, cell * 3.4 * burst, 0.5 * t, bright(tint).gamma_multiply(0.55 * light));
            rays(painter, center, cell * 2.3 * burst, 0.35 - 0.7 * t, GOLD.gamma_multiply(0.4 * light));
            glow(painter, center, cell * (0.9 + 0.7 * burst), bright(tint).gamma_multiply(0.9 * light));
            for (start, size) in [(0.0, 3.2), (0.14, 2.3)] {
                ring(painter, center, cell * size, cell * 0.2, bright(tint), part(t, IMPACT + start, 0.75));
            }
            let flash = 1.0 - part(t, IMPACT, 0.22);
            if t >= IMPACT {
                glow(painter, center, cell * 2.0, WHITE.gamma_multiply(0.9 * flash));
            }
        }
        _ => {}
    }
}

/// Above the piece.
pub(super) fn above(painter: &Painter, square: Rect, verdict: Verdict, t: f32) {
    let (center, cell, tint) = (square.center(), square.width(), color(verdict));
    match verdict {
        Verdict::Great => {
            // Sparks fly off past the ring, every other one farther.
            let life = part(t, 0.08, 0.6);
            if life > 0.0 && life < 1.0 {
                for n in 0..12 {
                    let way = Vec2::angled(TAU * (n as f32 + 0.5) / 12.0);
                    let far = if n % 2 == 0 { 1.75 } else { 1.35 };
                    let at = center + way * cell * lerp(0.6..=far, easing::cubic_out(life));
                    let long = way * cell * 0.3 * (1.0 - life);
                    let wide = way.rot90() * cell * 0.055 * (1.0 - life * life);
                    let points = vec![at + long, at + wide, at - long, at - wide];
                    painter.add(Shape::convex_polygon(points, WHITE, Stroke::NONE));
                }
            }
        }
        Verdict::Brilliant => {
            for n in 0..34 {
                let luck = |salt: f32| ((n as f32 * 12.9898 + salt * 78.233).sin() * 43758.547).rem_euclid(1.0);
                let life = part(t, IMPACT + 0.1 * luck(1.0), 0.8 + 0.7 * luck(2.0));
                if life <= 0.0 || life >= 1.0 {
                    continue;
                }
                let way = Vec2::angled(TAU * (n as f32 + luck(3.0)) / 34.0);
                let fly = way * lerp(1.0..=3.1, luck(4.0)) * easing::cubic_out(life);
                let at = center + (fly + vec2(0.0, 0.7 * life * life)) * cell;
                let twinkle = 0.75 + 0.25 * (t * 22.0 + TAU * luck(5.0)).sin();
                let size = cell * lerp(0.08..=0.21, luck(6.0)) * twinkle * (1.0 - life * life);
                star(painter, at, size, [WHITE, GOLD, bright(tint)][n % 3]);
            }
        }
        _ => {}
    }
}

/// The colour as light.
fn bright(tint: Color32) -> Color32 {
    tint.lerp_to_gamma(WHITE, 0.45)
}

/// Fades out towards its edge.
fn glow(painter: &Painter, center: Pos2, radius: f32, color: Color32) {
    const SIDES: u32 = 40;
    let mut mesh = Mesh::default();
    mesh.colored_vertex(center, color);
    // In between, so that it falls off softly and not in a straight line.
    for (share, color) in [(0.5, color.gamma_multiply(0.4)), (1.0, Color32::TRANSPARENT)] {
        for n in 0..SIDES {
            mesh.colored_vertex(center + Vec2::angled(TAU * n as f32 / SIDES as f32) * radius * share, color);
        }
    }
    for n in 0..SIDES {
        let (a, b) = (1 + n, 1 + (n + 1) % SIDES);
        mesh.add_triangle(0, a, b);
        mesh.add_triangle(a, a + SIDES, b);
        mesh.add_triangle(b, a + SIDES, b + SIDES);
    }
    painter.add(mesh);
}

/// Grows, and gets thinner and fainter.
fn ring(painter: &Painter, center: Pos2, radius: f32, width: f32, color: Color32, t: f32) {
    if t > 0.0 && t < 1.0 {
        let line = Stroke::new(width * (1.0 - t) + 0.5, color.gamma_multiply(1.0 - t * t));
        painter.circle_stroke(center, radius * lerp(0.25..=1.0, easing::cubic_out(t)), line);
    }
}

fn rays(painter: &Painter, center: Pos2, length: f32, turn: f32, color: Color32) {
    const COUNT: usize = 11;
    let mut mesh = Mesh::default();
    for n in 0..COUNT {
        let angle = turn + TAU * n as f32 / COUNT as f32;
        let first = mesh.vertices.len() as u32;
        mesh.colored_vertex(center, color);
        for side in [-0.13, 0.13] {
            mesh.colored_vertex(center + Vec2::angled(angle + side) * length, Color32::TRANSPARENT);
        }
        mesh.add_triangle(first, first + 1, first + 2);
    }
    painter.add(mesh);
}

/// Four long points.
fn star(painter: &Painter, center: Pos2, size: f32, color: Color32) {
    let tip = |n: usize| center + Vec2::angled(TAU * n as f32 / 8.0) * size * if n.is_multiple_of(2) { 1.0 } else { 0.28 };
    for n in [0, 2, 4, 6] {
        let points = vec![center, tip((n + 7) % 8), tip(n), tip(n + 1)];
        painter.add(Shape::convex_polygon(points, color, Stroke::NONE));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everything_ends_at_rest() {
        for verdict in [Verdict::Brilliant, Verdict::Great, Verdict::Best, Verdict::Blunder] {
            let end = length(verdict);
            let ((size, opacity), piece) = (badge(verdict, end), piece(verdict, end));
            assert!((size - 1.0).abs() < 1e-3 && opacity == 1.0 && (piece - 1.0).abs() < 1e-3, "{verdict:?}");
            for n in 0..100 {
                assert!(badge(verdict, end * n as f32 / 100.0).0 >= 0.6);
            }
        }
    }
}
