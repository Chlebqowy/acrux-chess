//! The 15 by 15 board on which a piece's moves are drawn, with the piece in the middle.

use super::super::art::paint_piece;
use super::super::board::paint_mark;
use super::super::look::OUTLINE;
use super::{Workshop, checkered, choices};
use crate::game::kind::{REACH, Route, Rule, Step, between};
use cozy_chess::Color;
use egui::{Align2, Color32, PointerButton, Pos2, Rect, Role, Sense, Stroke, Ui, Vec2, WidgetInfo, vec2};

const MOVES: Color32 = Color32::from_rgb(0x3d, 0x41, 0x49);
const CAPTURES: Color32 = Color32::from_rgb(0xb8, 0x3e, 0x3a);
const DRAWN: Color32 = Color32::from_rgb(0xf2, 0xa6, 0x3c);

/// How near to a square's middle the pointer has to pass for the way to go through it, in squares.
/// Little enough for a slanted line to miss the squares beside it.
const NEAR: f32 = 0.3;

/// The squares of a way drawn so far, after it went on to `to`. Coming back to a square drops the loop.
fn go_on(trail: &mut Vec<Step>, to: Step) {
    let last = trail.last().copied().unwrap_or_default();
    if to == last {
        return;
    }
    for step in between(last, to) {
        if step == (0, 0) {
            trail.clear();
        } else if let Some(n) = trail.iter().position(|s| *s == step) {
            trail.truncate(n + 1);
        } else {
            trail.push(step);
        }
    }
}

impl Workshop {
    pub(super) fn grid(&mut self, ui: &mut Ui) {
        let (board, cell) = checkered(ui, 2 * i32::from(REACH) + 1);
        let Some(kind) = self.library.pieces.get(self.picked).cloned() else { return };
        let center = |(x, y): Step| board.center() + vec2(f32::from(x), -f32::from(y)) * cell;
        let at = |pos: Pos2| {
            let steps = (pos - board.center()) / cell;
            let step = (steps.x.round() as i8, -steps.y.round() as i8);
            (step.0.abs() <= REACH && step.1.abs() <= REACH).then_some(step)
        };

        let mut hovered = None;
        for y in (-REACH..=REACH).rev() {
            for x in -REACH..=REACH {
                let step = (x, y);
                let id = ui.scope_id().with(("step", x, y));
                let response = ui.interact(Rect::from_center_size(center(step), Vec2::splat(cell)), id, Sense::click_and_drag());
                let ways = self.routes().iter().filter(|r| r.end() == step).count();
                response.widget_info(|| WidgetInfo::labeled(Role::Button, true, label(step, ways)));
                if response.contains_pointer() {
                    hovered = Some(step);
                }
                if step == (0, 0) {
                    if kind.rule == Rule::Drawn {
                        self.draw(&response, at, center, cell);
                    }
                } else if response.clicked() && kind.rule == Rule::Drawn {
                    if self.choosing { self.next_way(step) } else { self.toggle(step) }
                }
            }
        }

        let painter = ui.painter();
        let color = if self.captures { CAPTURES } else { MOVES };
        // What isn't drawn at the moment, only as a hint.
        if let Some(captures) = &kind.captures {
            let (others, color) = if self.captures { (&kind.moves, MOVES) } else { (captures, CAPTURES) };
            for route in others {
                painter.circle_stroke(center(route.end()), cell * 0.4, Stroke::new(cell * 0.05, color.gamma_multiply(0.45)));
            }
        }
        let routes = self.routes();
        let mut lines: Vec<(Step, Step)> = Vec::new();
        for route in routes {
            let mut last = (0, 0);
            for step in &route.steps {
                if !lines.contains(&(last, *step)) {
                    lines.push((last, *step));
                }
                last = *step;
            }
        }
        for (a, b) in lines {
            painter.line_segment([center(a), center(b)], Stroke::new(cell * 0.07, color.gamma_multiply(0.4)));
        }
        for route in routes {
            let at = center(route.end());
            if route.jumps {
                painter.circle(at, cell * 0.17, Color32::WHITE, Stroke::new(cell * 0.09, color));
            } else {
                painter.circle_filled(at, cell * 0.2, color);
            }
        }
        for step in choices(routes) {
            let count = routes.iter().filter(|r| r.end() == step).count();
            let corner = center(step) + Vec2::splat(cell * 0.3);
            painter.circle_filled(corner, cell * 0.21, if self.choosing { DRAWN } else { OUTLINE });
            let font = super::look::semibold(cell * 0.3);
            painter.text(corner, Align2::CENTER_CENTER, count, font, if self.choosing { OUTLINE } else { Color32::WHITE });
        }
        let middle = Rect::from_center_size(center((0, 0)), Vec2::splat(cell * 1.25));
        paint_piece(painter, middle, kind.piece(), Color::White, &self.library.pieces);

        let show = |route: &Route, color: Color32, opacity: f32| {
            let way: Vec<Pos2> = std::iter::once(center((0, 0))).chain(route.corners().into_iter().map(center)).collect();
            paint_mark(painter, &way, cell, color, opacity, false);
        };
        if let Some((trail, _)) = self.trail.as_ref().filter(|(trail, _)| !trail.is_empty()) {
            show(&Route { steps: trail.clone(), jumps: false }, DRAWN, 0.95);
        } else if self.choosing {
            // Everywhere the way that counts.
            let shown = hovered.filter(|h| choices(routes).contains(h)).map_or_else(|| choices(routes), |h| vec![h]);
            for route in shown.iter().filter_map(|step| routes.iter().find(|r| r.end() == *step)) {
                show(route, DRAWN, 0.95);
            }
        } else if let Some(step) = hovered {
            let ways: Vec<_> = routes.iter().filter(|r| r.end() == step).collect();
            for (n, route) in ways.iter().enumerate().rev() {
                show(route, DRAWN, if n == 0 { 0.95 } else { 0.4 });
            }
        }
    }

    /// Follows the pointer from the piece on.
    fn draw(&mut self, middle: &egui::Response, at: impl Fn(Pos2) -> Option<Step>, center: impl Fn(Step) -> Pos2, cell: f32) {
        if middle.drag_started_by(PointerButton::Primary) && !self.choosing {
            self.trail = Some((Vec::new(), center((0, 0))));
        }
        let Some((trail, last)) = &mut self.trail else { return };
        if let Some(pos) = middle.interact_pointer_pos() {
            // A fast pointer skips squares.
            let count = ((pos - *last).length() / (cell / 10.0)).ceil().max(1.0);
            for n in 1..=count as usize {
                let pos = last.lerp(pos, n as f32 / count);
                if let Some(step) = at(pos).filter(|step| center(*step).distance(pos) < cell * NEAR) {
                    go_on(trail, step);
                }
            }
            *last = pos;
        }
        if middle.drag_stopped() {
            // It ends where the pointer is, even near the square's edge. Outside, it is dropped.
            let end = at(*last);
            let mut steps = self.trail.take().map(|(trail, _)| trail).unwrap_or_default();
            if let Some(end) = end.filter(|end| *end != (0, 0)) {
                go_on(&mut steps, end);
                self.drawn(Route { steps, jumps: self.jumps });
            }
        }
    }

    /// Adds a way, with those that go along with it. If it is there already, it goes.
    fn drawn(&mut self, route: Route) {
        if route.steps.is_empty() {
            return;
        }
        let first = if self.stops { 1 } else { route.steps.len() };
        let parts = (first..=route.steps.len()).map(|n| Route { steps: route.steps[..n].to_vec(), ..route });
        let all: Vec<Route> = parts.flat_map(|r| self.mirror.of(&r)).collect();
        self.change(|routes| {
            let known = all.iter().all(|r| routes.contains(r));
            routes.retain(|r| !all.iter().any(|new| new.steps == r.steps));
            if !known {
                routes.extend(all);
            }
        });
    }

    /// A click: straight there, or no longer there at all.
    fn toggle(&mut self, to: Step) {
        if self.routes().iter().any(|r| r.end() == to) {
            let ends: Vec<Step> = self.mirror.of(&Route { steps: vec![to], jumps: false }).iter().map(Route::end).collect();
            self.change(|routes| routes.retain(|r| !ends.contains(&r.end())));
        } else {
            self.drawn(Route { jumps: self.jumps, ..Route::straight(to) });
        }
    }

    /// Arrows to this square take the next of its ways, and those in the other directions follow.
    fn next_way(&mut self, to: Step) {
        let mirror = self.mirror;
        if !choices(self.routes()).contains(&to) {
            return;
        }
        self.change(|routes| {
            let Some(first) = routes.iter().find(|r| r.end() == to).cloned() else { return };
            for same in mirror.of(&first) {
                // Only where it is the way that counts now.
                if let Some(n) = routes.iter().position(|r| r.end() == same.end()).filter(|n| routes[*n] == same) {
                    let route = routes.remove(n);
                    routes.push(route);
                }
            }
        });
    }
}

fn label(step: Step, ways: usize) -> String {
    let (x, y) = step;
    let side = if x < 0 { "left" } else { "right" };
    let ahead = if y < 0 { "back" } else { "forward" };
    let place = if step == (0, 0) { "The piece".to_owned() } else { format!("{} {side}, {} {ahead}", x.abs(), y.abs()) };
    match ways {
        0 => place,
        1 => format!("{place}: goes there"),
        _ => format!("{place}: goes there in {ways} ways"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_way_has_no_loops_and_no_gaps() {
        let trail = |steps: &[Step]| {
            let mut out = Vec::new();
            steps.iter().for_each(|s| go_on(&mut out, *s));
            out
        };
        assert_eq!(trail(&[(0, 3), (2, 3)]), [(0, 1), (0, 2), (0, 3), (1, 3), (2, 3)]);
        assert_eq!(trail(&[(0, 1), (0, 2), (0, 1)]), [(0, 1)]);
        assert_eq!(trail(&[(0, 1), (1, 1), (0, 0), (1, 0)]), [(1, 0)]);
        assert_eq!(trail(&[(1, 2)]), [(1, 2)]);
    }

    #[test]
    fn labels_say_where() {
        assert_eq!(label((-1, 2), 0), "1 left, 2 forward");
        assert_eq!(label((3, -4), 2), "3 right, 4 back: goes there in 2 ways");
    }
}
