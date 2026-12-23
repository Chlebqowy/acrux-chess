//! A warning when an agent's plan is nearly used up. The figures and wording are Acrux's.

use super::ChessApp;
use super::look::{self, semibold};
use acrux::orbit::usage::{UsageLevel, UsageNotice};
use acrux::ui::usage::usage_colour;
use egui::{Align, Button, Color32, Layout, Rect, RichText, Sense, Ui, vec2};

impl ChessApp {
    pub(super) fn watch_usage(&mut self) {
        let agents = self.quad.as_ref().map_or_else(|| self.table.agents(), |q| q.table.agents());
        if !agents.is_empty() {
            match &mut self.quad {
                Some(quad) => quad.table.watch_usage(),
                None => self.table.watch_usage(),
            }
        }
        self.notices.clear();
        if let Some(usage) = self.quad.as_ref().map_or_else(|| self.table.usage(), |q| q.table.usage()) {
            for kind in agents {
                let view = usage.view(kind);
                self.notices.extend(view.notice.map(|n| (n, view.fraction.unwrap_or(1.0) as f32)));
            }
        }
        // At the limit, a move that may never be shown isn't worth trying.
        self.table.may_look_ahead = self.notices.iter().all(|(n, _)| n.level != UsageLevel::Limit);
    }

    pub(super) fn usage_warning(&mut self, ui: &mut Ui) {
        for (notice, fraction) in &self.notices {
            if notice.level == UsageLevel::Warn && self.dismissed.contains(&notice.key) {
                continue;
            }
            if warning(ui, notice, *fraction) {
                self.dismissed.push(notice.key.clone());
            }
        }
    }
}

/// Returns whether it was closed. A limit that was reached stays.
fn warning(ui: &mut Ui, notice: &UsageNotice, fraction: f32) -> bool {
    let tone = usage_colour(true, fraction);
    let mut closed = false;
    look::card().show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 4.0;
        ui.horizontal(|ui| {
            ui.label(RichText::new(&notice.title).font(semibold(13.0)).color(tone));
            if notice.level == UsageLevel::Warn {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let close = Button::new(RichText::new("Dismiss").small().weak()).fill(Color32::TRANSPARENT).small();
                    closed = ui.add(close).clicked();
                });
            }
        });
        let (bar, _) = ui.allocate_exact_size(vec2(ui.available_width(), 4.0), Sense::hover());
        ui.painter().rect_filled(bar, 2.0, look::LINE);
        let used = Rect::from_min_size(bar.min, vec2(bar.width() * fraction.clamp(0.0, 1.0), bar.height()));
        ui.painter().rect_filled(used, 2.0, tone);
        ui.label(RichText::new(&notice.body).small().weak());
    });
    closed
}
