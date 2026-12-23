//! Player chat and spectator controls for comments, discussion and move explanations.

use super::ChessApp;
use super::look::{self, BLACK, WHITE};
use super::seats::avatar;
use crate::game::color_name;
use crate::player::Seat;
use crate::prompt;
use crate::table::{Commentary, EntryKind};
use cozy_chess::Color;
use egui::{Align, Button, Frame, Key, Label, Layout, Margin, RichText, ScrollArea, TextEdit, Ui, vec2};

impl ChessApp {
    pub(super) fn has_chat(&self) -> bool {
        let speaks = |c| matches!(self.table.seat(c), Seat::Agent { .. }) || self.table.speaker(c).is_some();
        Color::ALL.into_iter().any(speaks) || !self.table.log().is_empty()
    }

    pub(super) fn chat(&mut self, ui: &mut Ui) {
        if !self.has_chat() {
            return;
        }
        let partner = self.table.chat_partner();
        let title = match partner {
            _ if self.table.game.outcome().is_some() => "Post-game conversation".into(),
            Some(side) => format!("Chat with {}", self.table.seat(side).name()),
            None => "What the players say".into(),
        };
        heading(ui, &title, &mut self.chat_fullscreen);
        if !self.table.has_human() {
            let (mut commentary, mut discussion) = self.table.conversation();
            ui.horizontal_wrapped(|ui| {
                let choices = [(Commentary::All, "All moves"), (Commentary::Interesting, "Interesting only"), (Commentary::Off, "Off")];
                let label = choices.iter().find(|(mode, _)| *mode == commentary).unwrap().1;
                ui.label("Commentary");
                egui::ComboBox::from_id_salt("commentary").width(128.0).selected_text(label).show_ui(ui, |ui| {
                    for (mode, name) in choices {
                        ui.selectable_value(&mut commentary, mode, name);
                    }
                }).response.on_hover_text("Move commentary");
                look::chip(ui, &mut discussion, "Player discussion").on_hover_text("Players can talk to each other during and after the game");
            });
            self.table.set_conversation(commentary, discussion);
            if commentary != Commentary::All && let Some(mv) = self.table.game.moves().last() {
                let label = format!("Explain move · {}", mv.shown);
                if let Some(side) = self.table.explaining() {
                    ui.weak(format!("Waiting for {} to explain…", color_name(side)));
                } else {
                    ui.menu_button(label, |ui| {
                        for side in Color::ALL {
                            if self.table.hears(side) {
                                let player = format!("Ask {} · {}", color_name(side), self.table.seat(side).name());
                                if ui.button(player).clicked() {
                                    self.table.explain_move(side);
                                    ui.close();
                                }
                            }
                        }
                    });
                }
            }
        }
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
                EntryKind::Said if entry.text.is_empty() => continue,
                EntryKind::Said => {
                    let mv = entry.about.filter(|_| self.table.chat_partner().is_none());
                    let mv = mv.and_then(|n| self.table.game.moves().get(n - 1)).map(|m| m.shown.as_str());
                    self.say(ui, entry.from, mv, RichText::new(&entry.text));
                }
                EntryKind::Direct { to, .. } => direct(ui, to, &entry.text),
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
        if let Some((side, text)) = self.table.commenting()
            && (self.table.has_human() || self.table.conversation().0 == Commentary::All) {
            let text = prompt::read_answer(text).said;
            let text = if text.is_empty() { RichText::new("Commenting…").weak() } else { RichText::new(text) };
            self.say(ui, side, None, text);
        }
        let Some(side) = self.table.busy().filter(|s| matches!(self.table.seat(*s), Seat::Agent { .. })) else {
            return;
        };
        if !self.table.has_human() && self.table.conversation().0 != Commentary::All && self.table.game.outcome().is_none() {
            return;
        }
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
            let spectator = !self.table.has_human();
            if spectator {
                let both = Color::ALL.into_iter().all(|side| self.table.can_address(side));
                if both || self.recipient.is_some() {
                    let label = self.recipient.map_or("Both", color_name);
                    egui::ComboBox::from_id_salt("recipient").width(79.0).selected_text(label).show_ui(ui, |ui| {
                        if both {
                            ui.selectable_value(&mut self.recipient, None, "Both");
                        }
                        for side in Color::ALL {
                            if self.table.can_address(side) {
                                ui.selectable_value(&mut self.recipient, Some(side), color_name(side));
                            }
                        }
                    }).response.on_hover_text("Who receives your message");
                }
            }
            let target = self.recipient.filter(|_| spectator);
            let hint = match target {
                Some(side) if !self.table.can_address(side) => "Choose a recipient",
                Some(_) => "Message one player",
                None if spectator => "Say something",
                None => "Message",
            };
            let field = TextEdit::singleline(&mut self.draft).hint_text(hint).margin(Margin::symmetric(10, 7));
            let mut field = ui.add_sized([ui.available_width(), 32.0], field);
            if !self.table.has_human() && self.table.game.outcome().is_none() {
                field = field.on_hover_text("They read it before their next move");
            }
            let entered = field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            if (send || entered) && !self.draft.trim().is_empty() {
                if let Some(side) = target {
                    if !self.table.can_address(side) {
                        return;
                    }
                    self.table.send_to(side, &self.draft);
                } else {
                    self.table.send_chat(&self.draft);
                }
                self.draft.clear();
                field.request_focus();
                ui.ctx().request_repaint();
            }
        });
    }
}

pub(super) fn heading(ui: &mut Ui, title: &str, fullscreen: &mut bool) {
    ui.horizontal(|ui| {
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let action = if *fullscreen { "Back to board" } else { "Fullscreen" };
            if ui.button(action).clicked() || (*fullscreen && ui.input(|i| i.key_pressed(Key::Escape))) {
                *fullscreen = !*fullscreen;
                ui.ctx().request_repaint();
            }
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                ui.add(Label::new(RichText::new(title).font(look::semibold(13.5))).truncate());
            });
        });
    });
}

/// One message beside its player's king; a person's own are on the right, without one.
pub(super) fn bubble(ui: &mut Ui, seat: &Seat, name: &str, from: Color, about: Option<&str>, text: RichText) {
    if *seat == Seat::Human {
        own(ui, text);
        return;
    }
    bubble_of(ui, |ui| avatar(ui, seat, from, 28.0), name, about, text);
}

/// The same for whoever `avatar` draws.
pub(super) fn bubble_of(ui: &mut Ui, avatar: impl FnOnce(&mut Ui), name: &str, about: Option<&str>, text: RichText) {
    ui.horizontal_top(|ui| {
        avatar(ui);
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

pub(super) fn direct(ui: &mut Ui, to: Color, text: &str) {
    own(ui, RichText::new(format!("To {} · {text}", color_name(to))));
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
