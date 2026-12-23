//! The board for four, with the players in its missing corners.

use super::voice::Pronounced;
use super::{OUT, View, color};
use crate::quad::review::Judged;
use crate::quad::table::{Seat, Table};
use crate::quad::{Fall, Game, Mode, Move, Position, SIZE, Side, Square};
use crate::review::Verdict;
use crate::ui::art::paint_tinted;
use crate::ui::board::{CHECK, DARK, DOT, LAST, LIGHT, MARK, PICKED, paint_aside, paint_mark};
use crate::ui::effects;
use crate::ui::look::{self, BLACK, WHITE};
use crate::ui::review::color as verdict_color;
use crate::ui::tiles;
use egui::{
    Align2, Color32, CornerRadius, CursorIcon, PointerButton, Pos2, Rect, Role, Sense, Stroke, StrokeKind, Ui, Vec2, WidgetInfo, pos2, vec2,
};

/// How long a piece is on its way.
const SLIDE: f64 = 0.22;

#[derive(Default)]
pub(super) struct Board {
    picked: Option<Square>,
    dragging: bool,
    /// How many turns were shown last, and since when.
    seen: (usize, f64),
    /// The last move was made by dragging, so its piece is there already.
    dropped: bool,
    /// Arrows; a circle is one that ends where it starts.
    marks: Vec<(Square, Square)>,
    lit: Vec<Square>,
    /// The middle button is held, and colours squares or clears them.
    lighting: Option<bool>,
    drawing: Option<Square>,
}

impl Board {
    pub(super) fn clear(&mut self) {
        (self.picked, self.dragging) = (None, false);
    }

    /// Shows this turn without an animation.
    pub(super) fn jump(&mut self, ply: usize) {
        self.seen = (ply, f64::NEG_INFINITY);
        self.forget_marks();
    }

    #[cfg(test)]
    pub(super) fn marks(&self) -> &[(Square, Square)] {
        &self.marks
    }

    fn forget_marks(&mut self) {
        self.marks.clear();
        self.lit.clear();
    }

    fn toggle_mark(&mut self, mark: (Square, Square)) {
        let before = self.marks.len();
        self.marks.retain(|m| *m != mark);
        if self.marks.len() == before {
            self.marks.push(mark);
        }
    }

    fn light(&mut self, square: Square, on: bool) {
        self.lit.retain(|s| *s != square);
        if on {
            self.lit.push(square);
        }
    }

    /// Draws the game as it is, or as it was after `past` turns. Returns the move a person made.
    pub(super) fn show(
        &mut self,
        ui: &mut Ui,
        table: &Table,
        view: &View,
        past: Option<usize>,
        note: Option<Judged>,
        pronounced: &[Pronounced],
    ) -> Option<Move> {
        let area = ui.available_rect_before_wrap();
        let cell = ((area.width().min(area.height()) - 16.0) / SIZE as f32).floor().max(14.0);
        let frame = Rect::from_center_size(area.center().round(), Vec2::splat(cell * SIZE as f32));
        let near = view.near;
        let rect_of = |square: Square| {
            let (file, rank) = near.sees(square);
            Rect::from_min_size(frame.min + vec2(file as f32, (SIZE - 1 - rank) as f32) * cell, Vec2::splat(cell))
        };
        let square_at = |pos: Pos2| Square::all().find(|s| rect_of(*s).contains(pos));
        let game = table.game();
        let ply = past.unwrap_or(game.played().len());
        let position = &game.positions()[ply];
        let turn = position.turn();
        let active = past.is_none() && table.human_to_move();
        if !active {
            self.clear();
        }

        // A single step forward slides, unless the piece was dragged there.
        let now = ui.input(|i| i.time);
        if self.seen.0 != ply {
            let slides = ply == self.seen.0 + 1 && !self.dropped;
            self.forget_marks();
            // The signs that follow the move are shown in any case.
            self.seen = (ply, if slides { now } else { now - SLIDE });
            self.dropped = false;
        }

        let reach = |from: Square| {
            let mut seen = position.clone();
            seen.look_as(from);
            seen.legal().into_iter().filter(move |m| m.from == from).map(|m| m.to).collect::<Vec<_>>()
        };
        let end_at = |from: Square, pos: Pos2| {
            let under = square_at(pos)?;
            if !view.snap || under == from {
                return Some(under);
            }
            let away = |s: &Square| rect_of(*s).center().distance(pos);
            Some(reach(from).into_iter().min_by(|a, b| away(a).total_cmp(&away(b))).unwrap_or(under))
        };
        let (pressed, held, at, moved) = ui.input(|i| {
            let p = &i.pointer;
            (p.button_pressed(PointerButton::Middle), p.button_down(PointerButton::Middle), p.latest_pos(), p.delta())
        });
        if let (Some(on), Some(pos)) = (self.lighting, at) {
            // A quick hand skips squares from one frame to the next.
            let steps = (moved.length() / cell * 4.0).ceil().max(1.0);
            for n in 0..=steps as usize {
                if let Some(square) = square_at(pos - moved * (n as f32 / steps)) {
                    self.light(square, on);
                }
            }
        }
        if !held {
            self.lighting = None;
        }

        let (mut target, mut by_drag) = (None, false);
        for square in Square::all() {
            let man = position.on(square);
            let mine = active && man.is_some_and(|m| m.side == turn);
            let response = ui.interact(rect_of(square), ui.scope_id().with(("quad", square)), Sense::click_and_drag());
            response.widget_info(|| {
                let label = man.map_or(square.to_string(), |m| format!("{square} {} {}", m.side.name(), m.piece.name()));
                WidgetInfo::labeled(Role::Button, active, label)
            });
            if mine && (response.hovered() || self.dragging) {
                ui.ctx().set_cursor_icon(if self.dragging { CursorIcon::Grabbing } else { CursorIcon::Grab });
            }
            if response.secondary_clicked() {
                self.toggle_mark((square, square));
            }
            if pressed && response.contains_pointer() {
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
                self.toggle_mark((from, to));
            }
            if response.clicked() || response.drag_started_by(PointerButton::Primary) {
                self.forget_marks();
            }
            if mine && response.drag_started_by(PointerButton::Primary) {
                (self.picked, self.dragging) = (Some(square), true);
            }
            if self.dragging && response.drag_stopped_by(PointerButton::Primary) {
                self.dragging = false;
                target = response.interact_pointer_pos().and_then(square_at).filter(|s| *s != square);
                by_drag = target.is_some();
            }
            if response.clicked() {
                if mine {
                    self.picked = (self.picked != Some(square)).then_some(square);
                } else {
                    target = Some(square);
                }
            }
        }
        let legal = if self.picked.is_some() { position.legal() } else { Vec::new() };
        let mut chosen = None;
        if let (Some(from), Some(to)) = (self.picked, target) {
            chosen = Some(Move { from, to }).filter(|m| legal.contains(m));
            self.picked = None;
        }
        self.dropped |= chosen.is_some() && by_drag;

        let played = ply.checked_sub(1).map(|n| &game.played()[n]);
        let last = game.played()[..ply].iter().rev().find_map(|p| p.mv);
        let since = (now - self.seen.1) as f32;
        let t = (since / SLIDE as f32).min(1.0);
        let sliding = played.and_then(|p| p.mv).filter(|_| t < 1.0);
        if sliding.is_some() {
            ui.ctx().request_repaint();
        }

        let painter = ui.painter();
        for square in Square::all() {
            let rect = rect_of(square);
            let dark = (square.x() + square.y()) % 2 == 0;
            let (fill, ink) = if dark { (DARK, LIGHT) } else { (LIGHT, DARK) };
            painter.rect_filled(rect, 0.0, fill);
            if last.is_some_and(|m| m.from == square || m.to == square) {
                painter.rect_filled(rect, 0.0, note.map_or(LAST, |j| verdict_color(j.verdict).gamma_multiply(0.55)));
            }
            if self.lit.contains(&square) {
                painter.rect_filled(rect, 0.0, MARK.gamma_multiply(0.7));
            }
            if self.picked == Some(square) {
                painter.rect_filled(rect, 0.0, PICKED);
            }
            if let Some(p) = pronounced.iter().find(|p| p.square == square) {
                painter.rect_filled(rect, 0.0, color(p.side).gamma_multiply(0.45 * p.alpha));
            }
            // The names go along the lower and left edges, also around the missing corners.
            let (file, rank) = near.sees(square);
            let name = square.to_string();
            let (letter, number) = name.split_at(1);
            let (across, up) = if (near as usize).is_multiple_of(2) { (letter, number) } else { (number, letter) };
            let font = look::semibold((cell * 0.2).clamp(8.0, 12.0));
            if near.at(file, rank - 1).is_none() {
                painter.text(rect.right_bottom() - vec2(2.0, 1.0), Align2::RIGHT_BOTTOM, across, font.clone(), ink);
            }
            if near.at(file - 1, rank).is_none() {
                painter.text(rect.left_top() + vec2(2.0, 1.0), Align2::LEFT_TOP, up, font, ink);
            }
        }
        let checked: Vec<Square> = Side::ALL.into_iter().filter(|s| position.in_check(*s)).filter_map(|s| position.king(s)).collect();
        for square in &checked {
            painter.rect_filled(rect_of(*square), 0.0, CHECK);
        }
        let tint = |side: Side| if position.alive(side) { color(side) } else { OUT };
        for (square, man) in position.men() {
            let held = self.dragging && self.picked == Some(square);
            if !held && sliding.is_none_or(|m| m.to != square) {
                paint_tinted(painter, rect_of(square), man.piece, tint(man.side));
            }
        }
        if let Some((mv, man)) = sliding.and_then(|m| Some((m, position.on(m.to)?))) {
            let way = egui::emath::easing::cubic_in_out(t);
            let center = rect_of(mv.from).center().lerp(rect_of(mv.to).center(), way);
            paint_tinted(painter, Rect::from_center_size(center, Vec2::splat(cell)), man.piece, tint(man.side));
        }
        for mv in legal.iter().filter(|m| Some(m.from) == self.picked) {
            let center = rect_of(mv.to).center();
            if position.on(mv.to).is_some() {
                painter.circle_stroke(center, cell * 0.44, Stroke::new(cell * 0.08, DOT));
            } else {
                painter.circle_filled(center, cell * 0.16, DOT);
            }
        }
        for side in Side::ALL {
            let points = if past.is_none() { game.score(side) } else { position.points(side) };
            corner(ui, game, position, side, points, table.seat(side), near, frame, cell);
        }

        // Red corners close around a checked king and turn gold at mate; whoever gives up gets a flag.
        let after = since - SLIDE as f32;
        if after >= 0.0 {
            let mut busy = false;
            for square in checked.iter().filter(|_| after < effects::check_length(false)) {
                effects::check(painter, rect_of(*square), false, after);
                busy = true;
            }
            for (side, why) in played.iter().flat_map(|p| &p.effects.fell) {
                let Some(king) = position.king(*side).map(rect_of) else { continue };
                match why {
                    Fall::Mated { .. } if after < effects::check_length(true) => effects::check(painter, king, true, after),
                    Fall::Resigned if after < effects::FINISH => effects::flag(painter, frame, king, after),
                    _ => continue,
                }
                busy = true;
            }
            if busy {
                ui.ctx().request_repaint();
            }
        }

        for p in pronounced {
            let glow = color(p.side);
            let rect = rect_of(p.square);
            let inset = (cell * 0.06).max(1.5);
            painter.rect_stroke(
                rect,
                CornerRadius::same(2),
                Stroke::new((cell * 0.11).max(2.5), glow.gamma_multiply(0.95 * p.alpha)),
                StrokeKind::Inside,
            );
            painter.rect_stroke(
                rect.shrink(inset),
                CornerRadius::same(2),
                Stroke::new((cell * 0.04).max(1.0), WHITE.gamma_multiply(0.7 * p.alpha)),
                StrokeKind::Inside,
            );
        }
        let way = |from: Square, to: Square| view.knight.way(rect_of(from).center(), rect_of(to).center(), cell);
        if view.ideas {
            let ideas = table.ideas(ply);
            for aside in [true, false] {
                for &(by, idea) in ideas.iter().filter(|(_, idea)| idea.aside == aside) {
                    // An expected move has the colour of whoever would make it.
                    let side = position.on(idea.from).map_or(by, |m| m.side);
                    let path = way(idea.from, idea.to);
                    if aside {
                        paint_aside(painter, &path, cell, color(side), color(by), 0.85, idea.reply);
                    } else {
                        paint_mark(painter, &path, cell, color(side), 0.92, idea.reply);
                    }
                }
            }
        }
        if let Some(better) = note.and_then(|j| j.better) {
            paint_mark(painter, &way(better.from, better.to), cell, verdict_color(Verdict::Best), 0.92, false);
        }
        let draft = self.drawing.zip(at).and_then(|(from, pos)| Some((from, end_at(from, pos)?)));
        for (from, to) in self.marks.iter().copied().chain(draft) {
            paint_mark(painter, &way(from, to), cell, MARK, 0.92, false);
        }
        if let (Some(judged), Some(mv), true) = (note, last, t >= 1.0) {
            let radius = cell * 0.24;
            let center = rect_of(mv.to).right_top() + vec2(-cell * 0.06, cell * 0.06);
            tiles::sign(painter, frame.shrink(radius).clamp(center), radius, judged.verdict);
        }
        if let (true, Some(from), Some(pos)) = (self.dragging, self.picked, at)
            && let Some(man) = position.on(from)
        {
            paint_tinted(painter, Rect::from_center_size(pos, Vec2::splat(cell * 1.15)), man.piece, color(man.side));
        }
        chosen
    }
}

/// Each player's name and points, in the missing corner on its left.
#[expect(clippy::too_many_arguments)]
fn corner(ui: &Ui, game: &Game, position: &Position, side: Side, points: i32, seat: &Seat, near: Side, frame: Rect, cell: f32) {
    let turned = (side as usize + 4 - near as usize) % 4;
    // Clockwise from the lower left.
    let at = [vec2(0.0, 1.0), vec2(0.0, 0.0), vec2(1.0, 0.0), vec2(1.0, 1.0)][turned];
    let size = Vec2::splat(cell * 3.0);
    let rect = Rect::from_min_size(frame.min + (frame.size() - size) * at, size).shrink(cell * 0.2);
    let (painter, alive) = (ui.painter(), position.alive(side));
    let tint = if alive { color(side) } else { OUT };
    let turn = position.turn() == side && game.end().is_none() || game.winners().contains(&side);
    painter.rect_filled(rect, CornerRadius::same(8), BLACK);
    if turn {
        painter.rect_stroke(rect, CornerRadius::same(8), Stroke::new(2.0, tint), StrokeKind::Inside);
    }
    let line = |y: f32, size: f32, text: String, color: Color32| {
        let mut size = size.max(8.0);
        let mut galley = painter.layout_no_wrap(text.clone(), look::semibold(size), color);
        if galley.size().x > rect.width() - 8.0 {
            size *= (rect.width() - 8.0) / galley.size().x;
            galley = painter.layout_no_wrap(text, look::semibold(size), color);
        }
        let center = pos2(rect.center().x, rect.top() + rect.height() * y);
        painter.galley(center - galley.size() / 2.0, galley, color);
    };
    line(0.2, cell * 0.36, side.name().into(), tint);
    match game.mode() {
        Mode::Points => {
            line(0.53, cell * 0.85, points.to_string(), if alive { WHITE } else { OUT });
            line(0.84, cell * 0.3, seat.name(), ui.visuals().weak_text_color());
        }
        Mode::LastManStanding => {
            let winners = game.winners();
            let status = if winners.contains(&side) {
                if winners.len() == 1 { "Winner" } else { "Draw" }
            } else if !alive {
                "Out"
            } else if position.in_check(side) {
                "Check"
            } else if position.turn() == side && game.end().is_none() {
                "Turn"
            } else {
                "In"
            };
            let status_color = if !alive { OUT } else if winners.contains(&side) || position.turn() == side && game.end().is_none() { tint } else { WHITE };
            line(0.53, cell * 0.56, status.into(), status_color);
            line(0.84, cell * 0.3, seat.name(), ui.visuals().weak_text_color());
        }
    }
}
