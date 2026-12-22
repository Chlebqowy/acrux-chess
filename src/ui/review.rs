//! The review screen: the board at any point of the game, the engine's evaluation and its verdict
//! on each move.

use super::look::{BLACK, WHITE};
use super::{ChessApp, backdrop, side_panel, tiles};
use super::board::Notes;
use crate::game::color_name;
use crate::game::Skill;
use crate::player::engine::{Found, skill};
use crate::review::{Review, Verdict};
use cozy_chess::Color;
use egui::{
    Align, Align2, Button, CentralPanel, Color32, FontId, Key, Panel, ProgressBar, Rect, Role, Sense, Stroke, Ui,
    WidgetInfo, pos2, vec2,
};
use std::sync::Arc;

/// Engine time per position.
pub(super) const MILLIS: u64 = 300;

/// chess.com's colour code, which viewers know.
pub(super) fn color(verdict: Verdict) -> Color32 {
    match verdict {
        Verdict::Brilliant => Color32::from_rgb(0x1b, 0xac, 0xa6),
        Verdict::Great => Color32::from_rgb(0x5c, 0x8b, 0xb0),
        Verdict::Best | Verdict::Excellent => Color32::from_rgb(0x81, 0xb6, 0x4c),
        Verdict::Good | Verdict::Forced => Color32::from_rgb(0x77, 0x91, 0x5f),
        Verdict::Book => Color32::from_rgb(0xa8, 0x88, 0x65),
        Verdict::Inaccuracy => Color32::from_rgb(0xf7, 0xc6, 0x31),
        Verdict::Mistake => Color32::from_rgb(0xff, 0xa4, 0x59),
        Verdict::Miss => Color32::from_rgb(0xff, 0x77, 0x69),
        Verdict::Blunder => Color32::from_rgb(0xfa, 0x41, 0x2d),
        Verdict::Illegal => Color32::from_rgb(0x7d, 0x55, 0xc7),
    }
}

/// For the symbol on [`color`].
pub(super) fn ink(verdict: Verdict) -> Color32 {
    match verdict {
        Verdict::Inaccuracy | Verdict::Mistake => Color32::from_rgb(0x1b, 0x1e, 0x27),
        _ => WHITE,
    }
}

impl ChessApp {
    /// The players' plans as arrows. Where the review shows a better move, that one matters more.
    pub(super) fn show_ideas(&mut self, ply: usize) {
        if self.arrows && self.board.notes.better.is_none() {
            self.board.notes.ideas = self.table.ideas(ply);
        }
    }

    /// The strongest engine that can make sense of the whole game.
    pub(super) fn reviewer(&self) -> Option<&Found> {
        let rank = |e: &&Found| match skill(&e.path) {
            Skill::Any => 3,
            Skill::Fairy => 1,
            Skill::Chess if e.name.to_lowercase().contains("stockfish") => 0,
            Skill::Chess => 2,
        };
        let able = |e: &&Found| self.table.game.unreviewable(skill(&e.path)).is_none();
        self.engines.iter().filter(able).min_by_key(rank)
    }

    pub(super) fn review_button(&mut self, ui: &mut Ui, size: egui::Vec2) {
        // While a person is still playing, an engine's opinion is help, so only the live review gives it.
        let over = self.table.game.outcome().is_some() || self.table.waiting();
        let ready = (over || self.review.is_some()) && !self.table.game.moves().is_empty() && self.reviewer().is_some();
        let why = if self.reviewer().is_none() {
            "Needs a UCI engine: add one from a player menu"
        } else {
            "Available when the game is over"
        };
        if ui.add_enabled(ready, Button::new("Review").min_size(size)).on_disabled_hover_text(why).clicked() {
            self.start_review(ui.ctx(), MILLIS);
        }
    }

    /// Keeps the live review up with the game, or drops it when it isn't wanted.
    pub(super) fn follow_review(&mut self, ctx: &egui::Context) {
        let live = self.live;
        let over = self.table.game.outcome().is_some();
        if !live && !self.reviewing && !over {
            self.review = None;
        }
        if !live {
            if let Some(review) = &mut self.review {
                review.tick();
            }
            return;
        }
        if self.review.as_mut().is_none_or(|r| !r.follow(&self.table.game)) {
            self.review = self.new_review(ctx, MILLIS);
        }
        if let Some(review) = &mut self.review {
            review.tick();
        }
    }

    pub(super) fn new_review(&self, ctx: &egui::Context, millis: u64) -> Option<Review> {
        let wake = ctx.clone();
        let wake = Arc::new(move || wake.request_repaint());
        Some(Review::start(self.table.runtime(), &self.table.game, self.reviewer()?, millis, wake))
    }

    /// The live review on the normal screen: the graph under the board and the bar beside it.
    pub(super) fn show_live(&mut self, ui: &mut Ui) {
        let live = self.live;
        let Some(review) = self.review.as_mut().filter(|_| live) else { return };
        let last = review.positions.len() - 1;
        Panel::bottom("live-graph").exact_size(104.0).resizable(false).show_separator_line(false).frame(backdrop()).show(ui, |ui| {
            ui.add_space(4.0);
            if let Some(why) = &review.trouble {
                ui.colored_label(ui.visuals().error_fg_color, why);
                return;
            }
            // The first native frame can leave no space after the sidebar.
            let gap = ui.spacing().item_spacing.x;
            if ui.available_width() <= gap {
                return;
            }
            ui.horizontal(|ui| {
                let half = (ui.available_width() - gap) * 0.55;
                ui.vertical(|ui| {
                    ui.set_width(half);
                    tiles::banner(ui, review, last, 58.0);
                    let [white, black] = Color::ALL.map(|c| review.accuracy(c).map_or("…".into(), |a| format!("{a:.0}%")));
                    ui.label(format!("Accuracy: White {white}, Black {black}"));
                });
                if graph(ui, review, 84.0) {
                    self.reviewing = true;
                }
            });
        });
        let eval = review.newest_eval().map(|e| (e.chance, e.text.clone()));
        Panel::left("live-eval").exact_size(56.0).resizable(false).show_separator_line(false).frame(backdrop()).show(ui, |ui| {
            bar(ui, eval, self.board.flipped);
        });
        self.board.notes = notes(review, last);
    }

    pub fn start_review(&mut self, ctx: &egui::Context, millis: u64) {
        if self.review.is_none() {
            self.review = self.new_review(ctx, millis);
        }
        self.reviewing = self.review.is_some();
        self.board.clear();
    }

    pub(super) fn show_review(&mut self, ui: &mut Ui) {
        let Some(mut review) = self.review.take() else { return };
        review.tick();
        keys(ui, &mut review);
        let shown = review.ply;
        let mut open = true;

        side_panel("review", ui, |ui| {
            ui.horizontal(|ui| {
                ui.heading("Game review");
                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                    if ui.button("Close").clicked() {
                        open = false;
                    }
                    if ui.button("Flip").clicked() {
                        self.board.flipped = !self.board.flipped;
                    }
                });
            });
            if let Some(outcome) = review.outcome {
                ui.label(outcome.text());
            }
            progress(ui, &review);
            ui.add_space(4.0);
            tiles::banner(ui, &review, review.ply, 58.0);
            graph(ui, &mut review, 76.0);
            steps(ui, &mut review);
            ui.add_space(2.0);
            let near = [Color::White, Color::Black].map(|side| self.table.seat(side).name());
            summary(ui, &review, &near);
            ui.add_space(2.0);
            let height = ui.available_height();
            if let Some(ply) = tiles::moves(ui, &self.table.game, Some(&review), shown, height).filter(|_| review.ply == shown) {
                review.ply = ply;
            }
        });

        let eval = review.evals[review.ply].as_ref().map(|e| (e.chance, e.text.clone()));
        Panel::left("eval").exact_size(56.0).resizable(false).show_separator_line(false).frame(backdrop()).show(ui, |ui| {
            bar(ui, eval, self.board.flipped);
        });
        CentralPanel::default().frame(backdrop()).show(ui, |ui| {
            let game = &review.positions[review.ply];
            self.board.notes = notes(&review, review.ply);
            self.show_ideas(review.ply);
            self.board.show(ui, game, false);
        });
        if review.ply != shown {
            ui.ctx().request_repaint();
        }
        self.review = Some(review);
        if !open {
            self.reviewing = false;
            self.board.notes = Notes::default();
            self.follow_review(ui.ctx());
        }
    }
}

/// Whether it went on quietly, with Shift.
pub(super) fn keys(ui: &Ui, review: &mut Review) -> bool {
    if ui.ctx().egui_wants_keyboard_input() {
        return false;
    }
    let last = review.positions.len() - 1;
    ui.input(|i| {
        if i.key_pressed(Key::ArrowLeft) {
            review.ply = review.ply.saturating_sub(1);
        }
        let next = i.key_pressed(Key::ArrowRight) || i.key_pressed(Key::Space);
        if next {
            review.ply = (review.ply + 1).min(last);
        }
        if i.key_pressed(Key::Home) {
            review.ply = 0;
        }
        if i.key_pressed(Key::End) {
            review.ply = last;
        }
        next && i.modifiers.shift
    })
}

pub(super) fn notes(review: &Review, ply: usize) -> Notes {
    let Some(at) = ply.checked_sub(1) else { return Notes::default() };
    let Some(judged) = &review.judged[at] else { return Notes::default() };
    let better = judged.better.as_ref().filter(|_| judged.verdict.is_error()).map(|b| (b.from, b.to));
    let badge = review.positions[ply].moves().last().map(|m| (m.to, judged.verdict));
    Notes { better, badge, ideas: Vec::new() }
}

/// `12. Qe2` or `12... Kd8`.
pub(super) fn numbered(review: &Review, ply: usize) -> String {
    numbered_in(&review.positions[ply], ply)
}

pub(super) fn numbered_in(game: &crate::game::Game, ply: usize) -> String {
    let mv = &game.moves()[ply - 1];
    let dots = if mv.by == Color::White { "." } else { "..." };
    format!("{}{dots} {}", game.positions()[ply - 1].fullmove_number(), mv.shown)
}

/// White's winning chances over the game: the light part is White's. Hover for a move, click to go
/// there: then it returns `true`.
pub(super) fn graph(ui: &mut Ui, review: &mut Review, height: f32) -> bool {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::click_and_drag());
    response.widget_info(|| WidgetInfo::labeled(Role::Image, true, "White's winning chances by move"));
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 4.0, BLACK);
    let plot = rect.shrink2(vec2(6.0, 6.0));
    let last = review.positions.len() - 1;
    let x = |ply: usize| plot.left() + plot.width() * ply as f32 / last.max(1) as f32;
    let y = |chance: f64| plot.bottom() - plot.height() * (chance / 100.0) as f32;
    let points: Vec<_> =
        review.evals.iter().enumerate().map_while(|(n, e)| Some(pos2(x(n), y(e.as_ref()?.chance)))).collect();
    let mut area = egui::Mesh::default();
    for point in &points {
        area.colored_vertex(*point, WHITE);
        area.colored_vertex(pos2(point.x, plot.bottom()), WHITE);
    }
    for n in 1..points.len() as u32 {
        area.add_triangle(2 * n - 2, 2 * n - 1, 2 * n);
        area.add_triangle(2 * n - 1, 2 * n, 2 * n + 1);
    }
    painter.add(area);
    let muted = Color32::from_gray(0x80);
    painter.hline(plot.x_range(), y(50.0), Stroke::new(1.0, muted));
    painter.vline(x(review.ply), plot.y_range(), Stroke::new(2.0, muted));
    for (n, judged) in review.judged.iter().enumerate() {
        use Verdict::{Blunder, Brilliant, Great, Illegal, Miss, Mistake};
        if let Some(judged) = judged.as_ref().filter(|j| matches!(j.verdict, Brilliant | Great | Mistake | Miss | Blunder | Illegal)) {
            let radius = if matches!(judged.verdict, Brilliant | Blunder) { 5.5 } else { 4.0 };
            // A file may have ratings without evaluations.
            if let Some(point) = points.get(n + 1) {
                painter.circle(*point, radius, color(judged.verdict), Stroke::new(1.5, BLACK));
            }
        }
    }
    let mut picked = false;
    if let Some(pos) = response.hover_pos() {
        let ply = ((pos.x - plot.left()) / plot.width() * last as f32).round().clamp(0.0, last as f32) as usize;
        painter.vline(x(ply), plot.y_range(), Stroke::new(1.0, muted));
        let mut text = if ply == 0 { "Start".into() } else { numbered(review, ply) };
        if let Some(judged) = ply.checked_sub(1).and_then(|n| review.judged[n].as_ref()) {
            text += &format!("  {}", judged.verdict.name());
        }
        if let Some(eval) = &review.evals[ply] {
            text += &format!("\n{}, White {:.0}%", eval.text, eval.chance);
        }
        if response.clicked() || response.dragged() {
            review.ply = ply;
            picked = true;
        }
        response.on_hover_text_at_pointer(text);
    }
    picked
}

pub(super) fn steps(ui: &mut Ui, review: &mut Review) {
    let last = review.positions.len() - 1;
    ui.horizontal(|ui| {
        let ply = review.ply;
        for (label, to, on) in [
            ("Start", 0, ply > 0),
            ("Back", ply.saturating_sub(1), ply > 0),
            ("Next", (ply + 1).min(last), ply < last),
            ("End", last, ply < last),
        ] {
            if ui.add_enabled(on, Button::new(label)).clicked() {
                review.ply = to;
            }
        }
        let next = (ply + 1..=last).find(|n| review.judged[n - 1].as_ref().is_some_and(|j| j.verdict.is_error()));
        if ui.add_enabled(next.is_some(), Button::new("Next error")).clicked() {
            review.ply = next.unwrap_or(ply);
        }
    });
}

/// How far the engine is, until it is done.
pub(super) fn progress(ui: &mut Ui, review: &Review) {
    if let Some(why) = &review.trouble {
        ui.colored_label(ui.visuals().error_fg_color, why);
    } else if !review.done() {
        let (done, all) = (review.analysed(), review.evals.len());
        let text = format!("{} is looking at position {} of {all}", review.engine, done + 1);
        let bar = ui.add(ProgressBar::new(done as f32 / all as f32).text(&text));
        bar.widget_info(|| WidgetInfo::labeled(Role::ProgressIndicator, true, &text));
    }
}

/// Where the report's columns for White and Black are.
pub(super) fn columns(width: f32) -> [f32; 2] {
    [width * 0.5, width * 0.86]
}

/// The report: accuracy, and how many moves of each kind both sides made.
pub(super) fn summary(ui: &mut Ui, review: &Review, names: &[String; 2]) {
    let width = ui.available_width();
    let columns = columns(width);
    let strong = ui.visuals().strong_text_color();
    let row = |ui: &mut Ui, height: f32| ui.allocate_exact_size(vec2(width, height), Sense::hover()).0;
    let head = row(ui, 40.0);
    ui.painter().text(head.left_center(), Align2::LEFT_CENTER, "Accuracy", FontId::proportional(14.0), strong);
    for (side, x) in Color::ALL.into_iter().zip(columns) {
        let (back, ink) = if side == Color::White { (WHITE, BLACK) } else { (BLACK, WHITE) };
        let tile = Rect::from_center_size(pos2(head.left() + x, head.center().y), vec2(84.0, 34.0));
        ui.painter().rect_filled(tile, 5.0, back);
        ui.painter().rect_stroke(tile, 5.0, ui.visuals().window_stroke, egui::StrokeKind::Outside);
        let text = review.accuracy(side).map_or("…".into(), |a| format!("{a:.1}"));
        ui.painter().text(tile.center(), Align2::CENTER_CENTER, &text, super::look::semibold(17.0), ink);
        let label = format!("{}, {}: accuracy {text}", color_name(side), names[side as usize]);
        let hover = ui.interact(tile, ui.scope_id().with(("accuracy", side as usize)), Sense::hover());
        hover.widget_info(|| WidgetInfo::labeled(Role::Label, true, &label));
        hover.on_hover_text(label);
    }
    ui.spacing_mut().item_spacing.y = 1.0;
    for verdict in Verdict::ALL {
        let counts = Color::ALL.map(|side| review.count(side, verdict));
        if counts == [0, 0] && matches!(verdict, Verdict::Illegal | Verdict::Forced) {
            continue;
        }
        let (line, response) = ui.allocate_exact_size(vec2(width, 20.0), Sense::hover());
        response.widget_info(|| WidgetInfo::labeled(Role::Label, true, format!("{}: White {}, Black {}", verdict.name(), counts[0], counts[1])));
        let y = line.center().y;
        ui.painter().text(line.left_center(), Align2::LEFT_CENTER, verdict.name(), FontId::proportional(14.0), ui.visuals().text_color());
        tiles::sign(ui.painter(), pos2(line.left() + width * 0.68, y), 8.5, verdict);
        for (count, x) in counts.into_iter().zip(columns) {
            let ink = if count == 0 { ui.visuals().weak_text_color() } else { strong };
            ui.painter().text(pos2(line.left() + x, y), Align2::CENTER_CENTER, count, FontId::proportional(14.0), ink);
        }
    }
}

/// White's share of the board's height, White's side matching the board's.
pub(super) fn bar(ui: &mut Ui, eval: Option<(f64, String)>, flipped: bool) {
    let area = ui.available_rect_before_wrap().shrink2(vec2(6.0, 12.0));
    let (chance, text) = eval.unwrap_or((50.0, "…".into()));
    let (white, black) = (WHITE, BLACK);
    let bar = Rect::from_min_max(area.min + vec2(4.0, 18.0), area.max - vec2(4.0, 0.0));
    let share = bar.height() * ui.ctx().animate_value_with_time(egui::Id::unique("eval-bar"), chance as f32 / 100.0, 0.15);
    ui.painter().rect_filled(bar, 3.0, black);
    let part = if flipped {
        Rect::from_min_max(bar.min, pos2(bar.right(), bar.top() + share))
    } else {
        Rect::from_min_max(pos2(bar.left(), bar.bottom() - share), bar.max)
    };
    ui.painter().rect_filled(part, 3.0, white);
    ui.painter().rect_stroke(bar, 3.0, ui.visuals().window_stroke, egui::StrokeKind::Outside);
    let font = FontId::proportional(12.0);
    ui.painter().text(area.center_top(), Align2::CENTER_TOP, text, font, ui.visuals().strong_text_color());
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::player::Seat;
    use egui_kittest::{Harness, kittest::Queryable};

    #[test]
    fn live_review_recovers_when_the_sidebar_takes_the_whole_window() {
        let mut h = Harness::builder().with_size([400.0, 600.0]).build_ui_state(
            |ui, app: &mut Option<ChessApp>| {
                let Some(app) = app else {
                    let mut game = ChessApp::with_players(ui.ctx(), Seat::Human, Seat::Human, vec![], vec![]).unwrap();
                    game.live = true;
                    game.review = Some(Review::recorded(&game.table.game, "Test", vec![], "*"));
                    *app = Some(game);
                    return;
                };
                side_panel("side", ui, |_| {});
                app.show_live(ui);
            },
            None,
        );
        h.run_steps(2);
        let graph = "White's winning chances by move";
        assert!(h.query_by_label(graph).is_none());
        h.set_size(vec2(1100.0, 600.0)).run_steps(2);
        h.get_by_label(graph);
    }
}
