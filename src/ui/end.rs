//! The card that appears over the board when a game ends: the result, and how well both sides
//! played by the review's count.

use super::art::paint_player;
use super::look::{self, BLACK, LINE, WHITE, semibold};
use super::{ChessApp, review};
use crate::game::{Outcome, color_name};
use cozy_chess::Color;
use egui::{Align, Align2, Area, Button, Color32, FontId, Frame, Id, Layout, Margin, Order, Rect, Role, Sense, Stroke, Ui, Vec2, WidgetInfo, pos2, vec2};

/// The final position is seen for a moment first.
const DELAY: f64 = 0.9;
const WIDTH: f32 = 400.0;

#[derive(Default)]
pub(super) enum End {
    #[default]
    Playing,
    /// The game ended; the card comes at this time.
    Soon(f64),
    Shown,
    Closed,
}

impl ChessApp {
    /// Notices the end of the game, and has the moves reviewed for the card.
    pub(super) fn follow_end(&mut self, ctx: &egui::Context) {
        let now = ctx.input(|i| i.time);
        let game = &self.table.game;
        if game.outcome().is_none() || game.moves().is_empty() {
            self.end = End::Playing;
        } else if matches!(self.end, End::Playing) {
            self.end = End::Soon(now + DELAY);
            if self.review.is_none() {
                self.review = self.new_review(ctx, review::MILLIS);
            }
        }
        if let End::Soon(at) = self.end {
            if now >= at && self.board.celebrating() {
                // Its frames come anyway.
            } else if now >= at {
                self.end = End::Shown;
            } else {
                ctx.request_repaint_after(std::time::Duration::from_secs_f64(at - now));
            }
        }
    }

    pub(super) fn show_end(&mut self, ui: &mut Ui) {
        let (Some(squares), board) = (self.board.squares, ui.max_rect()) else { return };
        let open = ui.ctx().animate_bool_with_time(Id::unique("end-shown"), matches!(self.end, End::Shown), 0.2);
        let Some(outcome) = self.table.game.outcome().filter(|_| matches!(self.end, End::Shown)) else { return };
        ui.painter().rect_filled(squares, 10.0, Color32::from_black_alpha((110.0 * open) as u8));
        let (mut close, mut full, mut again) = (false, false, false);
        let frame = Frame::new()
            .fill(BLACK)
            .stroke(Stroke::new(1.0, LINE))
            .corner_radius(14)
            .inner_margin(Margin::same(18))
            .shadow(egui::Shadow { offset: [0, 8], blur: 28, spread: 0, color: Color32::from_black_alpha(120) });
        let area = Area::new(Id::unique("end")).order(Order::Middle).pivot(Align2::CENTER_CENTER).fixed_pos(squares.center());
        area.constrain_to(board).show(ui.ctx(), |ui| {
            ui.set_opacity(open);
            frame.show(ui, |ui| {
                ui.set_width(WIDTH.min(board.width() - 56.0));
                self.result(ui, outcome);
                ui.add_space(6.0);
                if let Some(review) = &self.review {
                    let names = Color::ALL.map(|side| self.table.seat(side).name());
                    review::summary(ui, review, &names);
                    ui.add_space(6.0);
                    review::progress(ui, review);
                } else {
                    ui.weak("Add a UCI engine from a player menu to have the moves rated.");
                }
                ui.spacing_mut().item_spacing = Vec2::splat(6.0);
                ui.add_space(4.0);
                if self.review.is_some() {
                    full = ui.add_sized(vec2(ui.available_width(), 36.0), look::main_button("Game review")).clicked();
                }
                ui.horizontal(|ui| {
                    let size = vec2((ui.available_width() - 6.0) / 2.0, 30.0);
                    again = ui.add_sized(size, Button::new("Play again")).clicked();
                    close = ui.add_sized(size, Button::new("Close")).clicked();
                });
            });
        });
        if close || full {
            self.end = End::Closed;
        }
        if full {
            self.start_review(ui.ctx(), review::MILLIS);
        }
        if again {
            // From the same set-up.
            self.restart(self.table.game.after(0));
        }
    }

    /// Who won and how, with the players above their columns of the report.
    fn result(&self, ui: &mut Ui, outcome: Outcome) {
        const ICON: f32 = 46.0;
        let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), ICON + 26.0), Sense::hover());
        response.widget_info(|| WidgetInfo::labeled(Role::Label, true, outcome.text()));
        let painter = ui.painter().clone();
        let [white, black] = review::columns(rect.width()).map(|x| rect.left() + x);
        let middle = rect.top() + ICON / 2.0;
        let (title, reason) = (outcome.winner().map_or("Draw".to_owned(), |w| format!("{} wins", color_name(w))), outcome.reason());
        painter.text(pos2(rect.left(), middle - 9.0), Align2::LEFT_CENTER, title, semibold(21.0), WHITE);
        let room = Rect::from_min_max(pos2(rect.left(), middle + 5.0), pos2(white - ICON / 2.0 - 8.0, rect.bottom()));
        let mut text = ui.new_child(egui::UiBuilder::new().max_rect(room).layout(Layout::top_down(Align::Min)));
        text.weak(reason);
        for (side, x) in [(Color::White, white), (Color::Black, black)] {
            let seat = self.table.seat(side);
            let icon = Rect::from_center_size(pos2(x, middle), Vec2::splat(ICON));
            paint_player(&painter, icon, seat);
            if outcome.winner() == Some(side) {
                painter.rect_stroke(icon.expand(3.0), 11.0, Stroke::new(2.0, WHITE), egui::StrokeKind::Outside);
            }
            let mut name = egui::text::LayoutJob::simple_singleline(seat.name(), FontId::proportional(12.0), ui.visuals().text_color());
            name.wrap = egui::text::TextWrapping::truncate_at_width((black - white - 8.0).min(2.0 * (rect.right() - x)));
            let name = painter.layout_job(name);
            painter.galley(pos2(x - name.size().x / 2.0, icon.bottom() + 8.0), name, WHITE);
        }
        let score = outcome.score().replace("1/2", "½").replace('-', " – ");
        painter.text(pos2((white + black) / 2.0, middle), Align2::CENTER_CENTER, score, semibold(20.0), WHITE);
    }
}
