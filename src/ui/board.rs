//! The board: click a piece and its target, or drag it. The right button draws: drag for an arrow,
//! click for a circle, again to remove it. The middle button highlights squares, held down for several. A left click or a move clears the drawings.

use crate::game::{Board, Game, Outcome, Piece, color_name};
use super::look::{OUTLINE, WHITE};
use super::art::paint_piece;
use super::effects;
use super::motion::Motion;
use crate::review::Verdict;
use crate::table::Arrow;
use cozy_chess::{Color, File, Rank, Square};
use egui::{
    Align2, Color32, CornerRadius, CursorIcon, Mesh, Painter, PointerButton, Pos2,
    Rect, Role, Sense, Shadow, Stroke, Ui, Vec2, WidgetInfo, pos2, vec2,
};

pub(super) const LIGHT: Color32 = Color32::from_rgb(0xb9, 0xc5, 0xd8);
pub(super) const DARK: Color32 = Color32::from_rgb(0x6e, 0x83, 0xaa);
pub(super) const LAST: Color32 = Color32::from_rgba_premultiplied(0x76, 0x6c, 0x38, 0x80);
pub(super) const PICKED: Color32 = Color32::from_rgba_premultiplied(0x16, 0x60, 0x40, 0x80);
pub(super) const DOT: Color32 = Color32::from_rgba_premultiplied(0x08, 0x28, 0x1a, 0x70);
/// Arrows drawn by hand.
pub(super) const MARK: Color32 = Color32::from_rgb(0xf2, 0xa6, 0x3c);
/// The mid tone of the black pieces.
const DARK_IDEA: Color32 = Color32::from_rgb(0x3d, 0x41, 0x49);
pub(super) const CHECK: Color32 = Color32::from_rgba_premultiplied(0xa8, 0x3c, 0x3c, 0xb8);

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

    /// The points an arrow goes through. Only a knight's turns.
    pub(super) fn way(self, from: Pos2, to: Pos2, cell: f32) -> Vec<Pos2> {
        let steps = ((to - from) / cell).round().abs();
        let upright = match (steps.x as i32, steps.y as i32) {
            (1, 2) => true,
            (2, 1) => false,
            _ => return vec![from, to],
        };
        match self {
            Self::Diagonal => vec![from, to],
            _ if upright == (self == Self::LongFirst) => vec![from, pos2(from.x, to.y), to],
            _ => vec![from, pos2(to.x, from.y), to],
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
    /// A rejected destination and when it was attempted.
    rejected: Option<(Square, f64)>,
    dragging: bool,
    /// The move just made by dragging.
    dropped: Option<(Square, Square)>,
    motion: Motion,
    status_started: Option<(Option<Outcome>, f64)>,
    /// The badge shown, and since when.
    stuck: Option<(usize, Square, Verdict, f64)>,
    /// Its animation is running.
    celebrating: bool,
    /// A pawn move waiting for its promotion piece.
    promoting: Option<(Square, Square)>,
    /// Arrows; a circle is one that ends where it starts.
    marks: Vec<(Square, Square)>,
    /// Squares coloured by hand.
    lit: Vec<Square>,
    /// The middle button is held, and colours squares or clears them.
    lighting: Option<bool>,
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
        self.rejected = None;
        self.dragging = false;
        self.promoting = None;
    }

    /// Whether pieces are on their way.
    pub fn animating(&self) -> bool {
        self.motion.moving()
    }

    /// Whether a badge has just been stuck on.
    pub fn celebrating(&self) -> bool {
        self.celebrating
    }

    /// The badge and how many seconds it has been there. It is stuck on once the piece has arrived.
    fn badge(&mut self, ui: &Ui, game: &Game) -> Option<(Square, Verdict, f32)> {
        let ply = game.moves().len();
        let illegal = game.moves().last().filter(|m| !m.legal).map(|m| (m.to, Verdict::Illegal));
        let Some((square, verdict)) = illegal.or(self.notes.badge).filter(|_| !self.motion.moving()) else {
            (self.stuck, self.celebrating) = (None, false);
            return None;
        };
        let now = ui.input(|i| i.time);
        let since = match self.stuck {
            Some((p, s, v, since)) if (p, s, v) == (ply, square, verdict) => since,
            _ => now,
        };
        self.stuck = Some((ply, square, verdict, since));
        let t = (now - since) as f32;
        self.celebrating = t < effects::length(verdict);
        if self.celebrating {
            ui.ctx().request_repaint();
        }
        Some((square, verdict, t.min(effects::length(verdict))))
    }

    pub fn marks(&self) -> &[(Square, Square)] {
        &self.marks
    }

    /// The squares that were highlighted.
    pub fn lit(&self) -> &[Square] {
        &self.lit
    }

    fn light(&mut self, square: Square, on: bool) {
        self.lit.retain(|s| *s != square);
        if on {
            self.lit.push(square);
        }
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
            self.lit.clear();
            self.marked = fen;
            self.rejected = None;
            self.status_started = None;
        }
        let dropped = self.dropped.take();
        self.motion.follow(ui, game, dropped);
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

        let middle = ui.input(|i| {
            let p = &i.pointer;
            (p.button_pressed(PointerButton::Middle), p.button_down(PointerButton::Middle), p.latest_pos(), p.delta())
        });
        if let (Some(on), Some(pos)) = (self.lighting, middle.2) {
            // A quick hand skips squares from one frame to the next.
            let steps = (middle.3.length() / cell * 4.0).ceil().max(1.0);
            for n in 0..=steps as usize {
                if let Some(square) = square_at(pos - middle.3 * (n as f32 / steps)) {
                    self.light(square, on);
                }
            }
        }
        if !middle.1 {
            self.lighting = None;
        }

        let (mut target, mut by_drag) = (None, false);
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
            if middle.0 && response.contains_pointer() {
                let on = !self.lit.contains(&square);
                self.lighting = Some(on);
                self.light(square, on);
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
                self.lit.clear();
                self.rejected = None;
            }
            if response.drag_started_by(PointerButton::Primary) && mine {
                self.picked = Some(square);
                self.dragging = true;
            }
            if response.drag_stopped_by(PointerButton::Primary) && self.dragging {
                self.dragging = false;
                target = response.interact_pointer_pos().and_then(square_at).filter(|s| *s != square);
                by_drag = target.is_some();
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
            // Of a checker's ways to the same square, the one that takes most.
            let moves = game.legal().iter().filter(|l| l.mv.from == from && l.mv.to == to);
            let longest = |l: &&crate::game::Legal| std::cmp::Reverse(l.mv.jumps.map_or(0, |j| j.landings().len()));
            if let Some(first) = moves.min_by_key(longest) {
                if first.mv.promotion.is_some() {
                    self.promoting = Some((from, to));
                } else {
                    chosen = Some(first.uci.clone());
                    self.dropped = by_drag.then_some((from, to));
                }
            } else {
                self.rejected = Some((to, ui.input(|i| i.time)));
            }
            self.picked = None;
        }

        let badge = self.badge(ui, game);
        let painter = ui.painter();
        self.paint(painter, game, cell, &rect_of);
        self.motion.paint(painter, game.board(), &rect_of);
        if let Some((square, verdict, t)) = badge.filter(|_| self.celebrating) {
            let rect = rect_of(square);
            effects::below(painter, board, rect, (cell * 0.12).round(), verdict, t);
            let held = self.dragging && self.picked == Some(square);
            if let Some((piece, color)) = game.board().on(square).filter(|_| !held) {
                let size = rect.size() * effects::piece(verdict, t);
                let center = rect.center() + vec2(cell * effects::shift(verdict, t), 0.0);
                paint_piece(painter, Rect::from_center_size(center, size), piece, color, game.board().kinds());
            }
        }
        let outcome = game.outcome();
        // Resigning and undoing a resignation leave the position unchanged.
        if self.status_started.is_some_and(|(previous, _)| previous != outcome) {
            self.status_started = None;
        }
        if !self.motion.moving() && (game.in_check() || outcome.is_some()) {
            let now = ui.input(|i| i.time);
            let elapsed = (now - self.status_started.get_or_insert((outcome, now)).1) as f32;
            let clipped = painter.with_clip_rect(painter.clip_rect().intersect(board));
            let king = |side| game.board().king(side).map(rect_of);
            match outcome {
                Some(Outcome::Resignation { winner }) if elapsed < effects::FINISH => {
                    ui.ctx().request_repaint();
                    if let Some(square) = king(!winner) {
                        effects::flag(&clipped, board, square, elapsed);
                    }
                }
                Some(result) if result.winner().is_none() && elapsed < effects::FINISH => {
                    ui.ctx().request_repaint();
                    for square in Color::ALL.into_iter().filter_map(king) {
                        effects::draw(&clipped, board, square, elapsed);
                    }
                }
                None | Some(Outcome::Checkmate { .. }) if game.in_check() && elapsed < effects::check_length(outcome.is_some()) => {
                    ui.ctx().request_repaint();
                    if let Some(square) = king(game.turn()) {
                        effects::check(&clipped, square, outcome.is_some(), elapsed);
                    }
                }
                _ => {}
            }
        }
        // An arrow may start where the one before it ended, so each side's plan is followed in order.
        let mut plans: [Vec<(Square, Square)>; 2] = Default::default();
        let way = |before: &[(Square, Square)], from: Square, to: Square| -> Vec<Pos2> {
            let start = rect_of(from).center();
            if let Some(corners) = game.arrow(before, from, to) {
                let side = if flipped { -cell } else { cell };
                return std::iter::once(start).chain(corners.iter().map(|(x, y)| start + vec2(*x as f32, -*y as f32) * side)).collect();
            }
            self.knight.way(start, rect_of(to).center(), cell)
        };
        for (idea, fresh) in &self.notes.ideas {
            let color = if idea.side == Color::White { WHITE } else { DARK_IDEA };
            let plan = &mut plans[idea.side as usize];
            paint_mark(painter, &way(plan, idea.from, idea.to), cell, color, if *fresh { 0.92 } else { 0.4 }, idea.reply);
            plan.push((idea.from, idea.to));
        }
        if let Some((from, to)) = self.notes.better {
            paint_mark(painter, &way(&[], from, to), cell, super::review::color(Verdict::Best), 0.92, false);
        }
        let draft = self.drawing.zip(ui.ctx().pointer_latest_pos()).and_then(|(from, pos)| Some((from, end_at(from, pos)?)));
        let marks: Vec<_> = self.marks.iter().copied().chain(draft).collect();
        for (n, (from, to)) in marks.iter().enumerate() {
            paint_mark(painter, &way(&marks[..n], *from, *to), cell, MARK, 0.92, false);
        }
        if let Some((square, since)) = self.rejected {
            let t = (ui.input(|i| i.time) - since) as f32;
            if t < effects::length(Verdict::Illegal) {
                ui.ctx().request_repaint();
                effects::illegal(painter, rect_of(square), t);
            } else {
                self.rejected = None;
            }
        }
        if let Some((square, verdict, t)) = badge {
            if self.celebrating {
                effects::above(painter, rect_of(square), verdict, t);
            }
            // On the corner, like chess.com's, but never cut off at the board's edge.
            let corner = rect_of(square).right_top();
            let radius = cell * 0.21;
            let inside = board.shrink(radius * 0.8);
            let center = inside.clamp(corner + vec2(-cell * 0.06, cell * 0.06));
            let (size, opacity) = effects::badge(verdict, t);
            let radius = radius * size;
            let mut painter = painter.clone();
            painter.multiply_opacity(opacity);
            painter.circle_filled(center + vec2(0.0, radius * 0.1), radius * 1.04, Color32::from_black_alpha(70));
            super::tiles::sign(&painter, center, radius, verdict);
            effects::accent(&painter, center, radius, verdict, t);
        }
        if self.dragging
            && let (Some(from), Some(pos)) = (self.picked, ui.ctx().pointer_latest_pos())
            && let Some(piece) = game.board().piece_on(from)
        {
            paint_piece(painter, Rect::from_center_size(pos, Vec2::splat(cell * 1.1)), piece, game.turn(), game.board().kinds());
        }
        if let Some((from, to)) = self.promoting {
            match promotion_menu(ui, board, rect_of(to), game.turn(), game.board()) {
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
            if self.lit.contains(&square) {
                painter.rect_filled(rect, corners, MARK.gamma_multiply(0.7));
            }
            if self.picked == Some(square) {
                painter.rect_filled(rect, corners, PICKED);
            }
            if game.in_check() && game.board().king(game.turn()) == Some(square) {
                painter.rect_filled(rect, corners, CHECK);
            }
            let font = super::look::semibold((cell * 0.15).max(9.0));
            if square.file() == near.0 {
                painter.text(rect.left_top() + vec2(5.0, 3.0), Align2::LEFT_TOP, square.rank(), font.clone(), ink);
            }
            if square.rank() == near.1 {
                painter.text(rect.right_bottom() - vec2(5.0, 3.0), Align2::RIGHT_BOTTOM, square.file(), font, ink);
            }
            // The animated piece is painted once above its effect.
            let animated = self.celebrating && self.stuck.is_some_and(|(_, at, _, _)| at == square);
            let hidden = animated || self.dragging && self.picked == Some(square) || self.motion.hides(square);
            if let (Some(piece), Some(color), false) =
                (game.board().piece_on(square), game.board().color_on(square), hidden)
            {
                paint_piece(painter, rect, piece, color, game.board().kinds());
            }
        }
        for l in game.legal().iter().filter(|l| Some(l.mv.from) == self.picked) {
            let rect = rect_of(l.mv.to);
            if game.board().piece_on(l.mv.to).is_some() {
                painter.circle_stroke(rect.center(), cell * 0.45, Stroke::new(cell * 0.07, DOT));
            } else {
                painter.circle_filled(rect.center(), cell * 0.15, DOT);
            }
        }
    }
}

fn label(game: &Game, square: Square) -> String {
    match (game.board().color_on(square), game.board().piece_on(square)) {
        (Some(color), Some(piece)) => format!("{square} {} {}", color_name(color), game.board().name(piece)),
        _ => square.to_string(),
    }
}

/// How thick the pieces' outline is, as a share of a square.
const EDGE: f32 = 0.053;

/// An arrow through these points, or a ring if it ends where it starts: rounded, and outlined like the
/// pieces. With a broken shaft it is a move that is only expected.
pub(super) fn paint_mark(painter: &Painter, way: &[Pos2], cell: f32, color: Color32, opacity: f32, broken: bool) {
    let (Some(from), Some(to)) = (way.first(), way.last()) else { return };
    let mut painter = painter.clone();
    painter.multiply_opacity(opacity);
    let line = Stroke::new((cell * EDGE).max(1.0), OUTLINE);
    if from == to {
        let (radius, width) = (cell * 0.32, cell * 0.13);
        painter.circle_stroke(*from, radius, Stroke::new(width, color));
        // egui draws a circle's stroke outside of its radius.
        for edge in [radius, radius + width] {
            painter.circle_stroke(*from, edge - line.width / 2.0, line);
        }
        return;
    }
    for shape in if broken { dashed(way, cell) } else { vec![arrow(way, cell)] } {
        paint_shape(&painter, rounded(&shape), color, line);
    }
}

/// A lighter arrow for an agent speaking out of turn: a slim stroked path (or dots for expected moves),
/// an open chevron head, and a dot at the tail in the speaker's own colour.
pub(super) fn paint_aside(painter: &Painter, way: &[Pos2], cell: f32, color: Color32, speaker: Color32, opacity: f32, dotted: bool) {
    let (Some(&from), Some(&to)) = (way.first(), way.last()) else { return };
    let mut painter = painter.clone();
    painter.multiply_opacity(opacity);
    let edge = (cell * EDGE).max(1.0);
    let inner = (cell * 0.062).max(1.5);
    let halo = inner + edge * 2.0;
    let tail_dot = (cell * 0.11).max(2.5);
    if from == to {
        let radius = cell * 0.34;
        painter.circle_stroke(from, radius, Stroke::new(halo, OUTLINE));
        painter.circle_stroke(from, radius, Stroke::new(inner, color));
        let badge = from + vec2(radius * 0.7, -radius * 0.7);
        painter.circle_filled(badge, tail_dot + edge, OUTLINE);
        painter.circle_filled(badge, tail_dot, speaker);
        return;
    }
    let dirs = ways(way);
    let first = dirs[0];
    let last = dirs[dirs.len() - 1];
    let start = from + first * cell * 0.32;
    let mut path = Vec::with_capacity(way.len());
    path.push(start);
    path.extend_from_slice(&way[1..]);
    let side = last.rot90() * (cell * 0.20);
    let back = to - last * (cell * 0.28);
    let (left, right) = (back + side, back - side);

    let stroke_chevron = |width: f32, tint: Color32| {
        let stroke = Stroke::new(width, tint);
        let cap = width / 2.0;
        painter.line_segment([left, to], stroke);
        painter.line_segment([right, to], stroke);
        for p in [left, to, right] {
            painter.circle_filled(p, cap, tint);
        }
    };

    if dotted {
        let radius = (cell * 0.052).max(1.4);
        let step = (cell * 0.26).max(6.0);
        let mut dots = Vec::new();
        for (n, seg) in path.windows(2).enumerate() {
            let (a, b) = (seg[0], seg[1]);
            let len = (b - a).length();
            let dir = dirs[n];
            let begin = if n == 0 { tail_dot + radius + cell * 0.11 } else { 0.0 };
            let end = if n + 1 == dirs.len() { (len - cell * 0.24).max(begin) } else { len };
            let span = end - begin;
            if span >= 0.0 {
                let count = (span / step).floor() as usize;
                let gap = if count > 0 { span / count as f32 } else { 0.0 };
                for k in 0..=count {
                    let pos = a + dir * (begin + gap * k as f32);
                    if dots.last().is_none_or(|prev: &Pos2| prev.distance(pos) > radius * 2.0) {
                        dots.push(pos);
                    }
                }
            }
        }
        for &dot in &dots {
            painter.circle_filled(dot, radius + edge, OUTLINE);
        }
        stroke_chevron(halo, OUTLINE);
        for &dot in &dots {
            painter.circle_filled(dot, radius, color);
        }
        stroke_chevron(inner, color);
    } else {
        let stroke_path = |width: f32, tint: Color32| {
            let stroke = Stroke::new(width, tint);
            let cap = width / 2.0;
            for seg in path.windows(2) {
                painter.line_segment([seg[0], seg[1]], stroke);
            }
            for &p in &path {
                painter.circle_filled(p, cap, tint);
            }
        };
        stroke_path(halo, OUTLINE);
        stroke_chevron(halo, OUTLINE);
        stroke_path(inner, color);
        stroke_chevron(inner, color);
    }
    painter.circle_filled(start, tail_dot + edge, OUTLINE);
    painter.circle_filled(start, tail_dot, speaker);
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

/// The directions of an arrow's parts.
fn ways(way: &[Pos2]) -> Vec<Vec2> {
    way.windows(2).map(|w| (w[1] - w[0]).normalized()).collect()
}

/// The dashes of an arrow and its head, as corners like those of [`arrow`].
fn dashed(way: &[Pos2], cell: f32) -> Vec<Vec<(Pos2, f32)>> {
    let (half, wing, head) = (cell * 0.085, cell * 0.21, cell * 0.33);
    let (long, gap) = (cell * 0.24, cell * 0.12);
    let dirs = ways(way);
    let (last, to) = (dirs[dirs.len() - 1], way[way.len() - 1]);
    let neck = to - last * head;
    let mut out = Vec::new();
    for (n, dir) in dirs.iter().enumerate() {
        let start = way[n] + *dir * if n == 0 { cell * 0.34 } else { half + gap };
        let end = if n + 1 == dirs.len() { neck - *dir * gap } else { way[n + 1] + *dir * half };
        let length = (end - start).dot(*dir).max(cell * 0.05);
        let count = ((length + gap) / (long + gap)).round().max(1.0);
        let dash = (length - (count - 1.0) * gap) / count;
        for n in 0..count as usize {
            let start = start + *dir * (dash + gap) * n as f32;
            let (side, end) = (dir.rot90() * half, start + *dir * dash);
            let round = half * 0.95;
            out.push(vec![(start - side, round), (start + side, round), (end + side, round), (end - side, round)]);
        }
    }
    let side = last.rot90() * wing;
    out.push(vec![(neck + side, cell * 0.075), (to, cell * 0.09), (neck - side, cell * 0.075)]);
    out
}

/// The corners of an arrow, each with how far it is rounded off.
fn arrow(way: &[Pos2], cell: f32) -> Vec<(Pos2, f32)> {
    let (half, wing, head) = (cell * 0.085, cell * 0.21, cell * 0.33);
    let dirs = ways(way);
    let (first, last, to) = (dirs[0], dirs[dirs.len() - 1], way[way.len() - 1]);
    let (a, b) = (first.rot90(), last.rot90());
    let (tail, neck) = (way[0] + first * cell * 0.34, to - last * head);

    // The round end comes as points already.
    let mut out: Vec<_> = (0..=10)
        .map(|n| {
            let angle = std::f32::consts::PI * n as f32 / 10.0;
            (tail - (a * angle.cos() + first * angle.sin()) * half, 0.0)
        })
        .collect();
    // Where the two edges meet; at a sharp turn not all the way out there.
    let bend = |n: usize, side: f32| {
        let (before, after) = (dirs[n - 1], dirs[n]);
        let middle = before.rot90() + after.rot90();
        let edge = middle / (1.0 + before.dot(after)).max(0.4) * half * side;
        (way[n] + edge, cell * if middle.dot(after) * side < 0.0 { 0.16 } else { 0.05 })
    };
    let turns = 1..way.len() - 1;
    out.extend(turns.clone().map(|n| bend(n, 1.0)));
    out.extend([
        (neck + b * half, cell * 0.03),
        (neck + b * wing, cell * 0.075),
        (to, cell * 0.09),
        (neck - b * wing, cell * 0.075),
        (neck - b * half, cell * 0.03),
    ]);
    out.extend(turns.rev().map(|n| bend(n, -1.0)));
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

fn promotion_menu(ui: &Ui, area: Rect, target: Rect, color: Color, board: &Board) -> Choice {
    let cell = target.width();
    ui.painter().rect_filled(area, 0.0, Color32::from_black_alpha(110));
    // Down from the top edge, up from the bottom one, and on in the next column towards the middle.
    let step = if target.center().y < area.center().y { cell } else { -cell };
    let aside = if target.center().x < area.center().x { cell } else { -cell };
    let mut choice = Choice::Open;
    let mut shown = target;
    for (i, piece) in board.promotions().enumerate() {
        let rect = target.translate(vec2(aside * (i / 8) as f32, step * (i % 8) as f32));
        shown = shown.union(rect);
        // Above the squares, which were laid out earlier this frame.
        let response = ui.interact(rect, ui.scope_id().with(("promote", i)), Sense::click());
        let name = format!("Promote to {}", board.name(piece));
        response.widget_info(|| WidgetInfo::labeled(Role::Button, true, &name));
        ui.painter().rect_filled(rect, 0.0, if response.hovered() { LIGHT } else { DARK });
        paint_piece(ui.painter(), rect, piece, color, board.kinds());
        if response.clicked() {
            choice = Choice::Piece(piece);
        }
    }
    let away = ui.input(|i| {
        i.key_pressed(egui::Key::Escape)
            || (i.pointer.primary_clicked() && i.pointer.interact_pos().is_some_and(|p| !shown.contains(p)))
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
        let check = |way: &[Pos2]| {
            let shape = rounded(&arrow(way, 80.0));
            let filled: f32 = triangles(&shape).iter().map(|t| size(&t.map(|n| shape[n as usize]))).sum();
            assert!((filled - size(&shape)).abs() < 1.0, "{way:?}: {filled} instead of {}", size(&shape));
        };
        // Straight, diagonal, long, and all eight ways of a knight.
        let knight = [(1, 2), (2, 1), (-1, 2), (-2, 1), (1, -2), (2, -1), (-1, -2), (-2, -1)];
        for (x, y) in [(1, 0), (0, -1), (3, 3), (-7, 7), (0, 7)].into_iter().chain(knight) {
            let from = pos2(400.0, 400.0);
            for way in Knight::ALL {
                check(&way.way(from, from + vec2(x as f32, y as f32) * 80.0, 80.0));
            }
        }
        // As fairy pieces may go: round several corners, slanted, and sharply back.
        for steps in [&[(0, 2), (1, 2), (1, 3)][..], &[(1, 1), (3, 1), (3, -2), (2, -2)], &[(1, 1), (0, 2), (1, 3)], &[(2, 0), (1, 1)]] {
            let from = pos2(400.0, 400.0);
            let points: Vec<_> = steps.iter().map(|(x, y)| from + vec2(*x as f32, *y as f32) * 80.0).collect();
            check(&[&[from], &points[..]].concat());
        }
    }

    #[test]
    fn knights_turn_as_chosen() {
        let from = pos2(100.0, 100.0);
        let turn = |way: Knight, x: f32, y: f32| {
            let way = way.way(from, from + vec2(x, y) * 10.0, 10.0);
            (way.len() == 3).then(|| ((way[1] - from) / 10.0).round())
        };
        assert_eq!(turn(Knight::LongFirst, 1.0, -2.0), Some(vec2(0.0, -2.0)));
        assert_eq!(turn(Knight::LongFirst, -2.0, 1.0), Some(vec2(-2.0, 0.0)));
        assert_eq!(turn(Knight::ShortFirst, 1.0, -2.0), Some(vec2(1.0, 0.0)));
        assert_eq!(turn(Knight::ShortFirst, -2.0, 1.0), Some(vec2(0.0, 1.0)));
        assert_eq!(turn(Knight::Diagonal, 1.0, 2.0), None);
        // Other pieces go straight.
        assert_eq!(turn(Knight::LongFirst, 2.0, 2.0), None);
    }
}
