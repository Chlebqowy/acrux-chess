//! Board effects, timed in seconds from piece arrival or badge placement.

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
        Verdict::Best | Verdict::Inaccuracy => 0.3,
        Verdict::Mistake => 0.65,
        Verdict::Blunder => 1.05,
        Verdict::Illegal => 0.78,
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
        Verdict::Blunder => {
            let drop = part(t, 0.0, 0.14);
            (2.1 - 1.1 * drop * drop + 0.2 * bump(part(t, 0.14, 0.18)), part(t, 0.0, 0.08))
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

/// Keep the smallest accents on the badge, even when it shifts at the board edge.
pub(super) fn accent(painter: &Painter, center: Pos2, radius: f32, verdict: Verdict, t: f32) {
    if !matches!(verdict, Verdict::Best | Verdict::Inaccuracy) {
        return;
    }
    let life = part(t, 0.04, length(verdict) - 0.04);
    let strength = bump(life);
    if strength <= 0.0 {
        return;
    }
    match verdict {
        Verdict::Best => {
            let at = center + Vec2::angled(PI * (1.05 + 0.27 * life)) * radius;
            star(painter, at, (radius * 0.37).min(6.0) * strength, WHITE);
        }
        Verdict::Inaccuracy => {
            let stroke = Stroke::new((radius * 0.12).min(2.0), color(verdict).gamma_multiply(strength));
            for angle in [PI - 0.2, PI + 0.2] {
                let outward = Vec2::angled(angle);
                let start = center + outward * radius * (1.12 + 0.22 * life);
                painter.line_segment([start, start + outward * (radius * 0.32).min(5.0) * strength], stroke);
            }
        }
        _ => {}
    }
}

/// A short wobble for a mistake, a harder jolt when the blunder badge lands.
pub(super) fn shift(verdict: Verdict, t: f32) -> f32 {
    let (progress, amplitude, cycles) = match verdict {
        Verdict::Mistake => (part(t, 0.0, 0.46), 0.085, 2.0),
        Verdict::Blunder => (part(t, 0.14, 0.52), 0.16, 3.0),
        _ => return 0.0,
    };
    amplitude * (1.0 - progress).powi(2) * (TAU * cycles * progress).sin()
}

/// Below the piece that moved, above everything else.
pub(super) fn below(painter: &Painter, board: Rect, square: Rect, round: f32, verdict: Verdict, t: f32) {
    let (center, cell, tint) = (square.center(), square.width(), color(verdict));
    let painter = &painter.with_clip_rect(painter.clip_rect().intersect(board));
    match verdict {
        Verdict::Mistake => {
            let life = part(t, 0.0, length(verdict));
            glow(painter, center, cell, tint.gamma_multiply(bump(life) * 0.8));
            // Two pairs of amber warning marks ripple out from the sides.
            for delay in [0.0, 0.12] {
                let wave = part(t, delay, length(verdict) - 0.12);
                if wave <= 0.0 || wave >= 1.0 {
                    continue;
                }
                let radius = cell * (0.46 + 0.55 * easing::cubic_out(wave));
                for angle in [0.0, PI] {
                    let points = (0..=12).map(|i| center + Vec2::angled(angle + (i as f32 - 6.0) * 0.09) * radius).collect();
                    let line = Stroke::new(cell * 0.065, tint.gamma_multiply(bump(wave).sqrt()));
                    painter.add(Shape::line(points, line));
                }
            }
        }
        Verdict::Blunder if t >= 0.14 => {
            let life = part(t, 0.14, length(verdict) - 0.14);
            glow(painter, center, cell * 1.55, tint.gamma_multiply(1.0 - life));
            // Cracks race out from the impact, then cool from the tips inward.
            for n in 0..9 {
                let way = Vec2::angled(TAU * n as f32 / 9.0 + 0.17);
                let reach = 1.15 + 0.33 * (n % 3) as f32;
                let travel = easing::cubic_out(part(life, 0.0, 0.45));
                let mut last = center;
                for i in 1..=6 {
                    let along = i as f32 / 6.0;
                    let bend = 0.13 * ((n * 17 + i * 7) as f32 * 2.3).sin();
                    let tip = center + (way * reach * along + way.rot90() * bend) * cell;
                    let end = last.lerp(tip, ((travel - along) * 6.0 + 1.0).clamp(0.0, 1.0));
                    let heat = 1.0 - part(life, 0.6 - 0.3 * along, 0.4);
                    let width = cell * (1.2 - along) * heat;
                    painter.line_segment([last, end], Stroke::new(width * 0.095, tint));
                    painter.line_segment([last, end], Stroke::new(width * 0.033, GOLD));
                    if travel <= along {
                        break;
                    }
                    last = tip;
                }
            }
        }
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
            rays(painter, center, cell * 3.4 * burst, 0.5 * t, bright(tint).gamma_multiply(0.35 * light));
            glow(painter, center, cell * (0.9 + 0.7 * burst), bright(tint).gamma_multiply(0.9 * light));
            ring(painter, center, cell * 2.8, cell * 0.16, bright(tint), part(t, IMPACT, 0.75));
            for (offset, hue) in [(0.0, GOLD), (PI, bright(tint))] {
                comet(painter, center, cell, offset, hue, t);
            }
            let flash = 1.0 - part(t, IMPACT, 0.22);
            if t >= IMPACT {
                glow(painter, center, cell * 2.0, WHITE.gamma_multiply(0.9 * flash));
            }
        }
        _ => {}
    }
}

/// The two halves snap together, spark at the ends of the slash, then spin apart.
pub(super) fn illegal(painter: &Painter, square: Rect, t: f32) {
    let (center, cell) = (square.center(), square.width());
    let tint = color(Verdict::Illegal);
    let lock = part(t, 0.0, 0.18);
    let strike = easing::cubic_out(part(t, 0.13, 0.09));
    let recoil = bump(part(t, 0.18, 0.14));
    let release = part(t, 0.44, length(Verdict::Illegal) - 0.44);
    let light = part(t, 0.0, 0.08) * (1.0 - release * release);
    if light <= 0.0 {
        return;
    }
    let radius = cell * (0.36 + 0.04 * recoil);
    let axis = Vec2::angled(PI * 0.25);
    let offset = -axis.rot90() * cell * 0.32 * (1.0 - lock * lock);
    let turn = (1.0 - lock) * 0.75 + release * release * 1.4;
    glow(painter, center, cell * (0.64 + 0.3 * recoil), tint.gamma_multiply(light * (0.55 + 0.4 * recoil)));

    // Each half breaks into three curved pieces as the lock releases.
    for sign in [-1.0, 1.0] {
        for i in 0..3 {
            let angle = PI * (i as f32 + 0.5) / 3.0 + PI * 0.25 + turn;
            let drift = Vec2::angled(angle) * cell * release * release * (0.25 + 0.16 * i as f32);
            let origin = center + (offset + drift) * sign;
            let span = PI / 3.0 * (1.0 - release);
            let arc: Vec<_> = (0..=10).map(|j| {
                origin + Vec2::angled(angle + span * (j as f32 / 10.0 - 0.5)) * sign * radius
            }).collect();
            painter.add(Shape::line(arc.clone(), Stroke::new(cell * 0.105, tint.gamma_multiply(light))));
            painter.add(Shape::line(arc, Stroke::new(cell * 0.04, WHITE.gamma_multiply(light))));
        }
    }

    let reach = axis * radius * strike * (1.0 - easing::cubic_out(release));
    if reach.length_sq() > 0.0 {
        for (width, ink) in [(0.13, tint), (0.055, WHITE)] {
            painter.line_segment([center - reach, center + reach], Stroke::new(cell * width, ink.gamma_multiply(light)));
        }
    }
    let spark = part(t, 0.2, 0.29);
    if spark > 0.0 && spark < 1.0 {
        for sign in [-1.0, 1.0] {
            let tip = center + axis * radius * sign;
            for n in -2..=2 {
                let ray = Vec2::angled(PI * 0.25 + n as f32 * 0.43) * sign;
                let distance = cell * if n % 2 == 0 { 0.44 } else { 0.28 };
                let head = tip + ray * distance * easing::cubic_out(spark);
                let tail = tip + ray * distance * spark;
                let ink = if n == 0 { WHITE } else { bright(tint) };
                painter.line_segment([tail, head], Stroke::new(cell * 0.045 * (1.0 - spark), ink));
            }
        }
    }
}

/// Above the piece.
pub(super) fn above(painter: &Painter, square: Rect, verdict: Verdict, t: f32) {
    let (center, cell, tint) = (square.center(), square.width(), color(verdict));
    match verdict {
        Verdict::Illegal => illegal(painter, square, t),
        Verdict::Great => {
            // A few spark tips catch the light as the burst fades.
            for n in [1, 5, 9] {
                let shimmer = bump(part(t, 0.33 + n as f32 * 0.02, 0.33));
                if shimmer > 0.0 {
                    let way = Vec2::angled(TAU * (n as f32 + 0.5) / 12.0);
                    star(painter, center + way * cell * 1.35, cell * 0.14 * shimmer, WHITE);
                }
            }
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
            for n in 0..20 {
                let luck = |salt: f32| ((n as f32 * 12.9898 + salt * 78.233).sin() * 43758.547).rem_euclid(1.0);
                let life = part(t, IMPACT + 0.1 * luck(1.0), 0.8 + 0.7 * luck(2.0));
                if life <= 0.0 || life >= 1.0 {
                    continue;
                }
                let way = Vec2::angled(TAU * (n as f32 + luck(3.0)) / 20.0);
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

/// Leave room for the last slide before the result card opens.
pub(super) const FINISH: f32 = 0.64;

/// A white flag rises beside the resigning king and unfurls towards the board.
pub(super) fn flag(painter: &Painter, board: Rect, square: Rect, t: f32) {
    let cell = square.width();
    let side = if square.center().x < board.center().x { 1.0 } else { -1.0 };
    let rise = easing::cubic_out(part(t, 0.0, 0.24));
    let light = rise * (1.0 - part(t, 0.42, FINISH - 0.42));
    let base = square.center() + vec2(side * 0.41, 0.32) * cell;
    let top = base - vec2(0.0, 0.75 * cell * rise);
    let shadow = Color32::from_black_alpha((160.0 * light) as u8);
    let white = WHITE.gamma_multiply(light);
    for (width, color) in [(0.063, shadow), (0.03, white)] {
        painter.line_segment([base, top], Stroke::new(cell * width, color));
    }
    let spread = easing::cubic_out(part(t, 0.04, 0.24));
    let mut cloth = Mesh::default();
    for i in 0..=16 {
        let u = i as f32 / 16.0;
        let wave = (TAU * (u - t * 2.5)).sin();
        let edge = top + vec2(side * u * 0.57 * spread, 0.04 + wave * 0.06 * u) * cell;
        let shade = white.gamma_multiply(0.9 + wave * 0.1);
        cloth.colored_vertex(edge, shade);
        cloth.colored_vertex(edge + vec2(0.0, cell * 0.35 * rise), shade);
        if i > 0 {
            let j = 2 * i;
            cloth.add_triangle(j - 2, j - 1, j);
            cloth.add_triangle(j, j - 1, j + 1);
        }
    }
    painter.add(cloth);
}

/// The two halves of an equals sign slide into alignment beside each king.
pub(super) fn draw(painter: &Painter, board: Rect, square: Rect, t: f32) {
    let cell = square.width();
    let side = if square.center().x < board.center().x { 1.0 } else { -1.0 };
    let at = square.center() + vec2(side * 0.53, -0.24) * cell;
    let light = part(t, 0.0, 0.16) * (1.0 - part(t, 0.4, FINISH - 0.4));
    let slide = 1.0 - easing::cubic_out(part(t, 0.0, 0.25));
    painter.circle_filled(at, cell * 0.23 * light, Color32::from_black_alpha((185.0 * light) as u8));
    for sign in [-1.0, 1.0] {
        let middle = at + vec2(slide * sign * 0.35, sign * 0.05) * cell;
        let half = vec2(cell * 0.12 * light, 0.0);
        painter.line_segment([middle - half, middle + half], Stroke::new(cell * 0.05, WHITE.gamma_multiply(light)));
    }
}

pub(super) fn check_length(mate: bool) -> f32 {
    if mate { 0.66 } else { 0.48 }
}

/// Four corners snap shut around the king. At mate they lock in gold and throw off shards.
pub(super) fn check(painter: &Painter, square: Rect, mate: bool, t: f32) {
    let (center, cell) = (square.center(), square.width());
    let red = Color32::from_rgb(0xff, 0x42, 0x38);
    let close = part(t, 0.0, 0.15);
    let hit = part(t, 0.15, check_length(mate) - 0.15);
    let fade = part(close, 0.0, 0.45) * (1.0 - hit * hit);
    let reach = cell * (0.445 + 0.95 * (1.0 - close * close));
    let ink = if mate && close == 1.0 { GOLD } else { WHITE };
    for (x, y) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
        let corner = center + vec2(x, y) * reach;
        let arm = cell * if mate { 0.4 } else { 0.22 };
        for (width, color) in [(0.095, red), (0.035, ink)] {
            let line = Stroke::new(cell * width, color.gamma_multiply(fade));
            painter.add(Shape::line(vec![corner - vec2(x * arm, 0.0), corner, corner - vec2(0.0, y * arm)], line));
        }
    }
    if mate && hit > 0.0 {
        ring(painter, center, cell * 1.85, cell * 0.14, red, hit);
        for n in 0..24 {
            let way = Vec2::angled(TAU * (n as f32 + 0.5) / 24.0);
            let speed = [1.65, 0.65, 1.1][n % 3];
            let base = center + way * cell * (0.6 + speed * easing::cubic_out(hit));
            let size = cell * (1.0 - hit);
            let edge = way.rot90() * size * 0.075;
            let tip = base + way * size * speed * 0.45;
            let color = if n % 3 == 0 { GOLD } else { red };
            painter.add(Shape::convex_polygon(vec![base - edge, tip, base + edge], color.gamma_multiply(fade), Stroke::NONE));
        }
    }
}

/// Sample the same flight at earlier times so the tail follows the head through impact.
fn comet(painter: &Painter, center: Pos2, cell: f32, offset: f32, hue: Color32, t: f32) {
    let light = part(t, 0.0, 0.1) * (1.0 - part(t, 1.05, 0.65));
    if light <= 0.0 {
        return;
    }
    let position = |time| {
        let fall = part(time, 0.0, IMPACT);
        let rise = part(time, IMPACT, 1.46);
        let radius = 0.54 + 1.8 * (1.0 - fall * fall) + 1.65 * rise;
        let turn = 0.25 * fall * fall + 1.25 * (2.0 * rise - rise * rise);
        center + Vec2::angled(offset + TAU * turn) * cell * radius
    };

    let mut trail = Mesh::default();
    for i in 0..=32 {
        let age = i as f32 / 32.0;
        let time = t - age * t.min(0.23);
        let at = position(time);
        let normal = (position(time + 0.002) - position(time - 0.002)).normalized().rot90();
        let width = cell * 0.085 * (1.0 - age);
        let first = trail.vertices.len() as u32;
        trail.colored_vertex(at - normal * width, Color32::TRANSPARENT);
        trail.colored_vertex(at, hue.gamma_multiply(light * (1.0 - age)));
        trail.colored_vertex(at + normal * width, Color32::TRANSPARENT);
        if i > 0 {
            for j in [first, first + 1] {
                trail.add_triangle(j - 3, j - 2, j);
                trail.add_triangle(j, j - 2, j + 1);
            }
        }
    }
    painter.add(trail);
    let head = position(t);
    glow(painter, head, cell * 0.32, hue.gamma_multiply(light));
    star(painter, head, cell * 0.16 * light, WHITE.gamma_multiply(light));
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
        for verdict in [Verdict::Brilliant, Verdict::Great, Verdict::Best, Verdict::Inaccuracy, Verdict::Mistake, Verdict::Blunder, Verdict::Illegal] {
            let end = length(verdict);
            assert_eq!(shift(verdict, end), 0.0);
            let ((size, opacity), piece) = (badge(verdict, end), piece(verdict, end));
            assert!((size - 1.0).abs() < 1e-3 && opacity == 1.0 && (piece - 1.0).abs() < 1e-3, "{verdict:?}");
            for n in 0..100 {
                assert!(badge(verdict, end * n as f32 / 100.0).0 >= 0.6);
            }
        }
    }
}
