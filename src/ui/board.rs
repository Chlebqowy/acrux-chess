//! The board: click a piece and its target, or drag it. The right button draws: drag for an arrow,
//! click for a circle, again to remove it. A left click or a move clears the drawings.

use crate::game::{Game, color_name, piece_name};
use super::look::{OUTLINE, WHITE};
use super::art::paint_piece;
use crate::review::Verdict;
use crate::table::Arrow;
use cozy_chess::{Color, File, Piece, Rank, Square};
use egui::{
    Align2, Color32, CornerRadius, CursorIcon, Mesh, Painter, PointerButton, Pos2,
    Rect, Role, Sense, Shadow, Stroke, Ui, Vec2, WidgetInfo, pos2, vec2,
};

pub(super) const LIGHT: Color32 = Color32::from_rgb(0xb9, 0xc5, 0xd8);
pub(super) const DARK: Color32 = Color32::from_rgb(0x6e, 0x83, 0xaa);
const LAST: Color32 = Color32::from_rgba_premultiplied(0x76, 0x6c, 0x38, 0x80);
const PICKED: Color32 = Color32::from_rgba_premultiplied(0x16, 0x60, 0x40, 0x80);
const DOT: Color32 = Color32::from_rgba_premultiplied(0x08, 0x28, 0x1a, 0x70);
/// Arrows drawn by hand.
const MARK: Color32 = Color32::from_rgb(0xf2, 0xa6, 0x3c);
/// The mid tone of the black pieces.
const DARK_IDEA: Color32 = Color32::from_rgb(0x3d, 0x41, 0x49);
const CHECK: Color32 = Color32::from_rgba_premultiplied(0xa8, 0x3c, 0x3c, 0xb8);

/// How a knight's arrow gets to its square.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum Knight {
    #[default]
    LongFirst,
    ShortFirst,
    Diagonal,
}

impl Knight {
    pub const ALL: [Self; 3] = [Self::LongFirst, Self::ShortFirst, Self::Diagonal];

    pub fn name(self) -> &'static str {
        match self {
            Self::LongFirst => "2 squares, then 1",
            Self::ShortFirst => "1 square, then 2",
            Self::Diagonal => "Diagonal",
        }
    }

    /// Where the arrow turns, if it is a knight's and not to be straight.
    fn turn(self, from: Pos2, to: Pos2, cell: f32) -> Option<Pos2> {
        let steps = ((to - from) / cell).round().abs();
        let upright = match (steps.x as i32, steps.y as i32) {
            (1, 2) => true,
            (2, 1) => false,
            _ => return None,
        };
        match self {
            Self::Diagonal => None,
            _ if upright == (self == Self::LongFirst) => Some(pos2(from.x, to.y)),
            _ => Some(pos2(to.x, from.y)),
        }
    }
}

#[derive(Default)]
pub struct BoardView {
    pub knight: Knight,
    /// Arrows drawn by hand end on the nearest legal move of their piece.
    pub snap: bool,
    /// Where the squares were drawn last.
    pub(super) squares: Option<Rect>,
    pub flipped: bool,
    picked: Option<Square>,
    dragging: bool,
    /// A pawn move waiting for its promotion piece.
    promoting: Option<(Square, Square)>,
    /// Arrows; a circle is one that ends where it starts.
    marks: Vec<(Square, Square)>,
    /// Where the arrow being drawn starts.
    drawing: Option<Square>,
    /// The position the marks belong to.
    marked: String,
    /// What the review says about the position shown.
    pub notes: Notes,
}

#[derive(Default, Clone)]
pub struct Notes {
    pub better: Option<(Square, Square)>,
    /// Where the last move went, and what to think of it.
    pub badge: Option<(Square, Verdict)>,
    /// What the players have in mind, and whether it is about the last move.
    pub ideas: Vec<(Arrow, bool)>,
}

impl BoardView {
    /// Forgets a half-made move.
    pub fn clear(&mut self) {
        self.picked = None;
        self.dragging = false;
        self.promoting = None;
    }

    pub fn marks(&self) -> &[(Square, Square)] {
        &self.marks
    }

    fn toggle_mark(&mut self, from: Square, to: Square) {
        let before = self.marks.len();
        self.marks.retain(|m| *m != (from, to));
        if self.marks.len() == before {
            self.marks.push((from, to));
        }
    }

    /// Draws the board. Returns the move a person made, in UCI.
    pub fn show(&mut self, ui: &mut Ui, game: &Game, active: bool) -> Option<String> {
        if !active {
            self.clear();
        }
        let fen = game.fen();
        if self.marked != fen {
            self.marks.clear();
            self.marked = fen;
        }
        let area = ui.available_rect_before_wrap();
        let cell = ((area.width().min(area.height()) - 16.0) / 8.0).floor().max(24.0);
        let board = Rect::from_center_size(area.center().round(), Vec2::splat(cell * 8.0));
        self.squares = Some(board);
        let flipped = self.flipped;
        let rect_of = |square: Square| {
            let (x, y) = (square.file() as usize, 7 - square.rank() as usize);
            let (x, y) = if flipped { (7 - x, 7 - y) } else { (x, y) };
            Rect::from_min_size(board.min + vec2(x as f32, y as f32) * cell, Vec2::splat(cell))
        };
        let square_at = |pos: Pos2| Square::ALL.into_iter().find(|s| rect_of(*s).contains(pos));

        // Where an arrow ends if it is let go here. Back on its own square it is a circle.
        let snap = self.snap;
        let end_at = |from: Square, pos: Pos2| {
            let under = square_at(pos)?;
            let away = |s: &Square| rect_of(*s).center().distance(pos);
            let nearest = || game.targets(from).into_iter().min_by(|a, b| away(a).total_cmp(&away(b)));
            Some(if snap && under != from { nearest().unwrap_or(under) } else { under })
        };

        let mut target = None;
        for square in Square::ALL {
            let mine = active && self.promoting.is_none() && game.board().color_on(square) == Some(game.turn());
            let id = ui.scope_id().with(("square", square as usize));
            let response = ui.interact(rect_of(square), id, Sense::click_and_drag());
            response.widget_info(|| WidgetInfo::labeled(Role::Button, active, label(game, square)));
            if mine && (response.hovered() || self.dragging) {
                ui.ctx().set_cursor_icon(if self.dragging { CursorIcon::Grabbing } else { CursorIcon::Grab });
            }
            if response.secondary_clicked() {
                self.toggle_mark(square, square);
            }
            if response.drag_started_by(PointerButton::Secondary) {
                self.drawing = Some(square);
            }
            if response.drag_stopped_by(PointerButton::Secondary)
                && let Some(from) = self.drawing.take()
                && let Some(to) = response.interact_pointer_pos().and_then(|pos| end_at(from, pos))
            {
                self.toggle_mark(from, to);
            }
            if response.clicked() || response.drag_started_by(PointerButton::Primary) {
                self.marks.clear();
            }
            if response.drag_started_by(PointerButton::Primary) && mine {
                self.picked = Some(square);
                self.dragging = true;
            }
            if response.drag_stopped_by(PointerButton::Primary) && self.dragging {
                self.dragging = false;
                target = response.interact_pointer_pos().and_then(square_at).filter(|s| *s != square);
            }
            if response.clicked() && self.promoting.is_none() {
                if mine {
                    self.picked = (self.picked != Some(square)).then_some(square);
                } else {
                    target = Some(square);
                }
            }
        }

        let mut chosen = None;
        if let (Some(from), Some(to)) = (self.picked, target) {
            let mut moves = game.legal().iter().filter(|l| l.mv.from == from && l.to() == to);
            if let Some(first) = moves.next() {
                if first.mv.promotion.is_some() {
                    self.promoting = Some((from, to));
                } else {
                    chosen = Some(first.uci.clone());
                }
            }
            self.picked = None;
        }

        let painter = ui.painter();
        self.paint(painter, game, cell, &rect_of);
        for (idea, fresh) in &self.notes.ideas {
            let color = if idea.side == Color::White { WHITE } else { DARK_IDEA };
            let paint = if idea.reply { paint_dashed } else { paint_mark };
            paint(painter, self.knight, rect_of(idea.from), rect_of(idea.to), color, if *fresh { 0.92 } else { 0.4 });
        }
        if let Some((from, to)) = self.notes.better {
            paint_mark(painter, self.knight, rect_of(from), rect_of(to), super::review::color(Verdict::Best), 0.92);
        }
        let draft = self.drawing.zip(ui.ctx().pointer_latest_pos()).and_then(|(from, pos)| Some((from, end_at(from, pos)?)));
        for (from, to) in self.marks.iter().copied().chain(draft) {
            paint_mark(painter, self.knight, rect_of(from), rect_of(to), MARK, 0.92);
        }
        if let Some((square, verdict)) = self.notes.badge {
            // On the corner, like chess.com's, but never cut off at the board's edge.
            let corner = rect_of(square).right_top();
            let radius = cell * 0.21;
            let inside = board.shrink(radius * 0.8);
            let center = inside.clamp(corner + vec2(-cell * 0.06, cell * 0.06));
            let radius = radius * super::tiles::pop(ui, game.moves().len(), verdict);
            painter.circle_filled(center + vec2(0.0, radius * 0.1), radius * 1.04, Color32::from_black_alpha(70));
            super::tiles::sign(painter, center, radius, verdict);
        }
        if self.dragging
            && let (Some(from), Some(pos)) = (self.picked, ui.ctx().pointer_latest_pos())
            && let Some(piece) = game.board().piece_on(from)
        {
            paint_piece(painter, Rect::from_center_size(pos, Vec2::splat(cell * 1.1)), piece, game.turn());
        }
        if let Some((from, to)) = self.promoting {
            match promotion_menu(ui, board, rect_of(to), game.turn()) {
                Choice::Open => {}
                Choice::Cancel => self.promoting = None,
                Choice::Piece(piece) => {
                    self.promoting = None;
                    chosen = Some(format!("{from}{to}{piece}"));
                }
            }
        }
        chosen
    }

    fn paint(&self, painter: &Painter, game: &Game, cell: f32, rect_of: &impl Fn(Square) -> Rect) {
        let last = game.moves().last();
        let frame = rect_of(Square::A1).union(rect_of(Square::H8));
        let round = (cell * 0.12).round() as u8;
        let shadow = Shadow { offset: [0, 6], blur: 28, spread: 0, color: Color32::from_black_alpha(90) };
        painter.add(shadow.as_shape(frame, CornerRadius::same(round)));
        let near = if self.flipped { (File::H, Rank::Eighth) } else { (File::A, Rank::First) };
        for square in Square::ALL {
            let rect = rect_of(square);
            // Only the board's own corners are round.
            let at = |x: f32, y: f32| if rect.contains(frame.lerp_inside(vec2(x, y))) { round } else { 0 };
            let corners = CornerRadius { nw: at(0.001, 0.001), ne: at(0.999, 0.001), sw: at(0.001, 0.999), se: at(0.999, 0.999) };
            let dark = (square.file() as usize + square.rank() as usize).is_multiple_of(2);
            let (fill, ink) = if dark { (DARK, LIGHT) } else { (LIGHT, DARK) };
            painter.rect_filled(rect, corners, fill);
            if last.is_some_and(|m| m.from == square || m.to == square) {
                let tint = self.notes.badge.map_or(LAST, |(_, v)| super::review::color(v).gamma_multiply(0.55));
                painter.rect_filled(rect, corners, tint);
            }
            if self.picked == Some(square) {
                painter.rect_filled(rect, corners, PICKED);
            }
            if game.in_check() && game.board().king(game.turn()) == square {
                painter.rect_filled(rect, corners, CHECK);
            }
            let font = super::look::semibold((cell * 0.15).max(9.0));
            if square.file() == near.0 {
                painter.text(rect.left_top() + vec2(5.0, 3.0), Align2::LEFT_TOP, square.rank(), font.clone(), ink);
            }
            if square.rank() == near.1 {
                painter.text(rect.right_bottom() - vec2(5.0, 3.0), Align2::RIGHT_BOTTOM, square.file(), font, ink);
            }
            let hidden = self.dragging && self.picked == Some(square);
            if let (Some(piece), Some(color), false) =
                (game.board().piece_on(square), game.board().color_on(square), hidden)
            {
                paint_piece(painter, rect, piece, color);
            }
        }
        for l in game.legal().iter().filter(|l| Some(l.mv.from) == self.picked) {
            let rect = rect_of(l.to());
            if game.board().piece_on(l.to()).is_some() {
                painter.circle_stroke(rect.center(), cell * 0.45, Stroke::new(cell * 0.07, DOT));
            } else {
                painter.circle_filled(rect.center(), cell * 0.15, DOT);
            }
        }
    }
}

fn label(game: &Game, square: Square) -> String {
    match (game.board().color_on(square), game.board().piece_on(square)) {
        (Some(color), Some(piece)) => format!("{square} {} {}", color_name(color), piece_name(piece)),
        _ => square.to_string(),
    }
}

/// How thick the pieces' outline is, as a share of a square.
const EDGE: f32 = 0.053;

/// An arrow, or a ring if it ends where it starts: rounded, and outlined like the pieces.
fn paint_mark(painter: &Painter, knight: Knight, from: Rect, to: Rect, color: Color32, opacity: f32) {
    let mut painter = painter.clone();
    painter.multiply_opacity(opacity);
    let cell = from.width();
    let line = Stroke::new((cell * EDGE).max(1.0), OUTLINE);
    if from == to {
        let (radius, width) = (cell * 0.32, cell * 0.13);
        painter.circle_stroke(from.center(), radius, Stroke::new(width, color));
        // egui draws a circle's stroke outside of its radius.
        for edge in [radius, radius + width] {
            painter.circle_stroke(from.center(), edge - line.width / 2.0, line);
        }
        return;
    }
    paint_shape(&painter, rounded(&arrow(knight, from.center(), to.center(), cell)), color, line);
}

/// The same arrow with a broken shaft: a move that is only expected.
fn paint_dashed(painter: &Painter, knight: Knight, from: Rect, to: Rect, color: Color32, opacity: f32) {
    let mut painter = painter.clone();
    painter.multiply_opacity(opacity);
    let cell = from.width();
    let line = Stroke::new((cell * EDGE).max(1.0), OUTLINE);
    for shape in dashed(knight, from.center(), to.center(), cell) {
        paint_shape(&painter, rounded(&shape), color, line);
    }
}

fn paint_shape(painter: &Painter, shape: Vec<Pos2>, color: Color32, line: Stroke) {
    let mut fill = Mesh::default();
    for point in &shape {
        fill.colored_vertex(*point, color);
    }
    for [a, b, c] in triangles(&shape) {
        fill.add_triangle(a, b, c);
    }
    painter.add(fill);
    painter.add(egui::Shape::closed_line(shape, line));
}

/// The dashes of an arrow and its head, as corners like those of [`arrow`].
fn dashed(knight: Knight, from: Pos2, to: Pos2, cell: f32) -> Vec<Vec<(Pos2, f32)>> {
    let (half, wing, head) = (cell * 0.085, cell * 0.21, cell * 0.33);
    let (long, gap) = (cell * 0.24, cell * 0.12);
    let corner = knight.turn(from, to, cell);
    let last = (to - corner.unwrap_or(from)).normalized();
    let first = (corner.unwrap_or(to) - from).normalized();
    let (tail, neck) = (from + first * cell * 0.34, to - last * head);
    let mut out = Vec::new();
    let mut leg = |start: Pos2, end: Pos2| {
        let (length, way) = ((end - start).length(), (end - start).normalized());
        let count = ((length + gap) / (long + gap)).round().max(1.0);
        let dash = (length - (count - 1.0) * gap) / count;
        for n in 0..count as usize {
            let start = start + way * (dash + gap) * n as f32;
            let (side, end) = (way.rot90() * half, start + way * dash);
            let round = half * 0.95;
            out.push(vec![(start - side, round), (start + side, round), (end + side, round), (end - side, round)]);
        }
    };
    match corner {
        Some(corner) => {
            leg(tail, corner + first * half);
            leg(corner + last * (half + gap), neck - last * gap);
        }
        None => leg(tail, neck - last * gap),
    }
    let side = last.rot90() * wing;
    out.push(vec![(neck + side, cell * 0.075), (to, cell * 0.09), (neck - side, cell * 0.075)]);
    out
}

/// The corners of an arrow, each with how far it is rounded off.
fn arrow(knight: Knight, from: Pos2, to: Pos2, cell: f32) -> Vec<(Pos2, f32)> {
    let (half, wing, head) = (cell * 0.085, cell * 0.21, cell * 0.33);
    let corner = knight.turn(from, to, cell);
    let first = (corner.unwrap_or(to) - from).normalized();
    let last = (to - corner.unwrap_or(from)).normalized();
    let (a, b) = (first.rot90(), last.rot90());
    let (tail, neck) = (from + first * cell * 0.34, to - last * head);

    // The round end comes as points already.
    let mut out: Vec<_> = (0..=10)
        .map(|n| {
            let angle = std::f32::consts::PI * n as f32 / 10.0;
            (tail - (a * angle.cos() + first * angle.sin()) * half, 0.0)
        })
        .collect();
    let bend = |side: f32| corner.map(|c| (c + (a + b) * half * side, cell * if (a + b).dot(last) * side < 0.0 { 0.16 } else { 0.05 }));
    out.extend(bend(1.0));
    out.extend([
        (neck + b * half, cell * 0.03),
        (neck + b * wing, cell * 0.075),
        (to, cell * 0.09),
        (neck - b * wing, cell * 0.075),
        (neck - b * half, cell * 0.03),
    ]);
    out.extend(bend(-1.0));
    out
}

/// Replaces every corner by a curve that starts and ends `radius` away from it.
fn rounded(corners: &[(Pos2, f32)]) -> Vec<Pos2> {
    let count = corners.len();
    let mut out = Vec::new();
    for (n, (corner, radius)) in corners.iter().enumerate() {
        if *radius == 0.0 {
            out.push(*corner);
            continue;
        }
        let toward = |other: Pos2| {
            let way = other - *corner;
            *corner + way.normalized() * radius.min(way.length() * 0.48)
        };
        let (start, end) = (toward(corners[(n + count - 1) % count].0), toward(corners[(n + 1) % count].0));
        for step in 0..=6 {
            let t = step as f32 / 6.0;
            out.push(start.lerp(*corner, t).lerp(corner.lerp(end, t), t));
        }
    }
    out
}

/// Cuts a simple polygon into triangles, one ear after the other: arrows aren't convex.
fn triangles(points: &[Pos2]) -> Vec<[u32; 3]> {
    let cross = |a: Pos2, b: Pos2, c: Pos2| (b - a).rot90().dot(c - b);
    let area: f32 = (1..points.len().saturating_sub(1)).map(|n| (points[n] - points[0]).rot90().dot(points[n + 1] - points[0])).sum();
    let turn = area.signum();
    let mut left: Vec<usize> = (0..points.len()).collect();
    let mut out = Vec::new();
    while left.len() > 3 {
        let count = left.len();
        let ear = (0..count).find(|n| {
            let [a, b, c] = [left[(n + count - 1) % count], left[*n], left[(n + 1) % count]];
            let [pa, pb, pc] = [points[a], points[b], points[c]];
            cross(pa, pb, pc) * turn > 0.0
                && left.iter().filter(|p| ![a, b, c].contains(p)).all(|p| {
                    let p = points[*p];
                    [cross(pa, pb, p), cross(pb, pc, p), cross(pc, pa, p)].iter().any(|side| side * turn <= 0.0)
                })
        });
        // Only points on one line are left without an ear; any of them can go.
        let n = ear.unwrap_or(0);
        out.push([left[(n + count - 1) % count] as u32, left[n] as u32, left[(n + 1) % count] as u32]);
        left.remove(n);
    }
    if let [a, b, c] = left[..] {
        out.push([a as u32, b as u32, c as u32]);
    }
    out
}

enum Choice {
    Open,
    Cancel,
    Piece(Piece),
}

fn promotion_menu(ui: &Ui, board: Rect, target: Rect, color: Color) -> Choice {
    let cell = target.width();
    ui.painter().rect_filled(board, 0.0, Color32::from_black_alpha(110));
    // Down from the top edge, up from the bottom one.
    let step = if target.center().y < board.center().y { cell } else { -cell };
    let mut choice = Choice::Open;
    for (i, piece) in [Piece::Queen, Piece::Knight, Piece::Rook, Piece::Bishop].into_iter().enumerate() {
        let rect = target.translate(vec2(0.0, step * i as f32));
        // Above the squares, which were laid out earlier this frame.
        let response = ui.interact(rect, ui.scope_id().with(("promote", i)), Sense::click());
        let name = format!("Promote to {}", piece_name(piece));
        response.widget_info(|| WidgetInfo::labeled(Role::Button, true, &name));
        ui.painter().rect_filled(rect, 0.0, if response.hovered() { LIGHT } else { DARK });
        paint_piece(ui.painter(), rect, piece, color);
        if response.clicked() {
            choice = Choice::Piece(piece);
        }
    }
    let away = ui.input(|i| {
        i.key_pressed(egui::Key::Escape)
            || (i.pointer.primary_clicked()
                && i.pointer.interact_pos().is_some_and(|p| {
                    (p.x - target.center().x).abs() > cell / 2.0
                        || (p.y - target.center().y) * step.signum() > cell * 3.5
                }))
    });
    if away && matches!(choice, Choice::Open) { Choice::Cancel } else { choice }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arrows_are_filled_exactly() {
        let size = |points: &[Pos2]| {
            let ring = points.iter().zip(points.iter().cycle().skip(1));
            (ring.map(|(a, b)| a.x * b.y - b.x * a.y).sum::<f32>() / 2.0).abs()
        };
        // Straight, diagonal, long, and all eight ways of a knight.
        let knight = [(1, 2), (2, 1), (-1, 2), (-2, 1), (1, -2), (2, -1), (-1, -2), (-2, -1)];
        for (x, y) in [(1, 0), (0, -1), (3, 3), (-7, 7), (0, 7)].into_iter().chain(knight) {
            let from = pos2(400.0, 400.0);
            for way in Knight::ALL {
                let shape = rounded(&arrow(way, from, from + vec2(x as f32, y as f32) * 80.0, 80.0));
                let filled: f32 = triangles(&shape).iter().map(|t| size(&t.map(|n| shape[n as usize]))).sum();
                assert!((filled - size(&shape)).abs() < 1.0, "{way:?} {x} {y}: {filled} instead of {}", size(&shape));
            }
        }
    }

    #[test]
    fn knights_turn_as_chosen() {
        let from = pos2(100.0, 100.0);
        let turn = |way: Knight, x: f32, y: f32| way.turn(from, from + vec2(x, y) * 10.0, 10.0).map(|p| ((p - from) / 10.0).round());
        assert_eq!(turn(Knight::LongFirst, 1.0, -2.0), Some(vec2(0.0, -2.0)));
        assert_eq!(turn(Knight::LongFirst, -2.0, 1.0), Some(vec2(-2.0, 0.0)));
        assert_eq!(turn(Knight::ShortFirst, 1.0, -2.0), Some(vec2(1.0, 0.0)));
        assert_eq!(turn(Knight::ShortFirst, -2.0, 1.0), Some(vec2(0.0, 1.0)));
        assert_eq!(turn(Knight::Diagonal, 1.0, 2.0), None);
        // Other pieces go straight.
        assert_eq!(turn(Knight::LongFirst, 2.0, 2.0), None);
    }
}
