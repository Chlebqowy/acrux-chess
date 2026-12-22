//! The chat between a person and an agent. Without a person at the board it is a read-only feed of
//! what the agents say; without an agent it isn't there.

use super::ChessApp;
use super::look::{self, BLACK, WHITE};
use super::seats::avatar;
use crate::game::color_name;
use crate::player::Seat;
use crate::prompt;
use crate::table::EntryKind;
use cozy_chess::Color;
use egui::{Align, Button, Frame, Key, Label, Layout, Margin, RichText, ScrollArea, TextEdit, Ui, vec2};

impl ChessApp {
    pub(super) fn chat(&mut self, ui: &mut Ui) {
        let speaks = |c| matches!(self.table.seat(c), Seat::Agent { .. }) || self.table.speaker(c).is_some();
        if !Color::ALL.into_iter().any(speaks) && self.table.log().is_empty() {
            return;
        }
        let partner = self.table.chat_partner();
        ui.label(RichText::new(match partner {
            Some(side) => format!("Chat with {}", self.table.seat(side).name()),
            None => "What the players say".into(),
        }).font(look::semibold(13.5)));
        let writes = partner.is_some() || self.table.can_tell();
        let input = if writes { 42.0 } else { 0.0 };
        ScrollArea::vertical()
            .id_salt("chat")
            .max_height((ui.available_height() - input).max(60.0))
            .auto_shrink([false, false])
            .stick_to_bottom(true)
            .show(ui, |ui| self.entries(ui));
        if writes {
            self.composer(ui);
        }
    }

    fn entries(&self, ui: &mut Ui) {
        for entry in self.table.log() {
            match entry.kind {
                EntryKind::Said => {
                    let mv = entry.about.filter(|_| self.table.chat_partner().is_none());
                    let mv = mv.and_then(|n| self.table.game.moves().get(n - 1)).map(|m| m.shown.as_str());
                    self.say(ui, entry.from, mv, RichText::new(&entry.text));
                }
                EntryKind::Told { host: true, .. } => own(ui, RichText::new(&entry.text)),
                EntryKind::Told { host: false, .. } => {
                    let to = format!("to {}", color_name(!entry.from));
                    self.say(ui, entry.from, Some(&to), RichText::new(&entry.text));
                }
                EntryKind::Note => {
                    let text = format!("{}: {}", self.table.seat(entry.from).name(), entry.text);
                    ui.label(RichText::new(text).small().color(ui.visuals().warn_fg_color));
                }
            }
        }
        if let Some((side, text)) = self.table.commenting() {
            let text = prompt::read_answer(text).said;
            let text = if text.is_empty() { RichText::new("Commenting…").weak() } else { RichText::new(text) };
            self.say(ui, side, None, text);
        }
        let Some(side) = self.table.busy().filter(|s| matches!(self.table.seat(*s), Seat::Agent { .. })) else {
            return;
        };
        let live = self.table.live(side);
        let text = prompt::read_answer(&live.text).said;
        let text = if !text.is_empty() {
            RichText::new(text)
        } else if live.thought.is_empty() || self.table.chat_partner().is_some() {
            // Reading an opponent's thoughts would give its plans away.
            RichText::new("Thinking…").weak()
        } else {
            let start = live.thought.char_indices().rev().nth(400).map_or(0, |(i, _)| i);
            RichText::new(&live.thought[start..]).weak()
        };
        self.say(ui, side, None, text);
    }

    fn say(&self, ui: &mut Ui, from: Color, about: Option<&str>, text: RichText) {
        let seat = self.table.seat(from);
        bubble(ui, seat, &seat.name(), from, about, text);
    }

    fn composer(&mut self, ui: &mut Ui) {
        ui.allocate_ui_with_layout(vec2(ui.available_width(), 34.0), Layout::right_to_left(Align::Center), |ui| {
            let send = ui.add_sized([58.0, 32.0], Button::new(RichText::new("Send").color(BLACK)).fill(WHITE)).clicked();
            let hint = match Color::ALL.map(|c| self.table.hears(c)) {
                _ if self.table.has_human() => "Message",
                [true, true] => "Say something to both players",
                _ => "Say something to the player",
            };
            let field = TextEdit::singleline(&mut self.draft).hint_text(hint).margin(Margin::symmetric(10, 7));
            let mut field = ui.add_sized([ui.available_width(), 32.0], field);
            if !self.table.has_human() {
                field = field.on_hover_text("They read it before their next move");
            }
            let entered = field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            if (send || entered) && !self.draft.trim().is_empty() {
                self.table.send_chat(&std::mem::take(&mut self.draft));
                field.request_focus();
                ui.ctx().request_repaint();
            }
        });
    }
}

/// One message beside its player's king; a person's own are on the right, without one.
pub(super) fn bubble(ui: &mut Ui, seat: &Seat, name: &str, from: Color, about: Option<&str>, text: RichText) {
    if *seat == Seat::Human {
        own(ui, text);
        return;
    }
    ui.horizontal_top(|ui| {
        avatar(ui, seat, from, 28.0);
        Frame::new().fill(BLACK).corner_radius(10).inner_margin(Margin::symmetric(10, 7)).show(ui, |ui| {
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 3.0;
                ui.set_width(ui.available_width() - 6.0);
                ui.horizontal(|ui| {
                    ui.scope(|ui| {
                        ui.set_max_width(ui.available_width() - 70.0);
                        ui.add(Label::new(RichText::new(name).font(look::semibold(12.0))).truncate());
                    });
                    if let Some(about) = about {
                        ui.label(RichText::new(about).small().weak());
                    }
                });
                ui.label(text);
            });
        });
    });
}

/// What the person wrote.
pub(super) fn own(ui: &mut Ui, text: RichText) {
    ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
        Frame::new().fill(WHITE).corner_radius(10).inner_margin(Margin::symmetric(10, 7)).show(ui, |ui| {
            ui.set_max_width(ui.available_width() * 0.8);
            ui.add(Label::new(text.color(BLACK)).wrap());
        });
    });
}
