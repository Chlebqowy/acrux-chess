//! The sidebar with what is said.

use super::{Quad, avatar, color};
use crate::quad::Side;
use crate::quad::table::{Kind, Line, Seat};
use crate::table::Commentary;
use crate::ui::chat::{bubble_of, heading, own};
use crate::ui::look::{self, BLACK, WHITE};
use egui::{Align, Button, ComboBox, Key, Layout, Margin, RichText, ScrollArea, TextEdit, Ui, vec2};

impl Quad {
    pub(super) fn chat(&mut self, ui: &mut Ui) {
        let over = self.table.game().end().is_some();
        heading(ui, if over { "Post-game conversation" } else { "Table talk" }, &mut self.fullscreen);
        let (mut commentary, mut discussion) = self.table.conversation();
        ui.horizontal_wrapped(|ui| {
            look::chip(ui, &mut discussion, "Player discussion")
                .on_hover_text("Players can talk to each other, openly or in private, even between turns, and team up");
            if !self.table.has_human() {
                let choices = [(Commentary::All, "All moves"), (Commentary::Interesting, "Interesting only"), (Commentary::Off, "Off")];
                let label = choices.iter().find(|(mode, _)| *mode == commentary).map_or("", |(_, name)| name);
                let menu = ComboBox::from_id_salt("quad-commentary").width(112.0).selected_text(label);
                let menu = menu.show_ui(ui, |ui| {
                    for (mode, name) in choices {
                        ui.selectable_value(&mut commentary, mode, name);
                    }
                });
                menu.response.on_hover_text("Move commentary");
            }
        });
        self.table.set_conversation(commentary, discussion);
        self.explain(ui, commentary);
        let writes = Side::ALL.into_iter().any(|s| self.table.hears(s));
        let input = if writes { 74.0 } else { 0.0 };
        ScrollArea::vertical()
            .id_salt("quad-said")
            .max_height((ui.available_height() - input).max(60.0))
            .auto_shrink([false; 2])
            .stick_to_bottom(true)
            .show(ui, |ui| self.entries(ui));
        if writes {
            self.composer(ui);
        }
    }

    /// Asks a player about the latest move, for when moves aren't commented.
    fn explain(&mut self, ui: &mut Ui, commentary: Commentary) {
        let Some(last) = self.table.game().played().last() else { return };
        if self.table.has_human() || commentary == Commentary::All {
            return;
        }
        let question = format!("Please explain {}'s move {} to me.", last.by.name(), last.shown);
        let label = format!("Explain move · {}", last.shown);
        ui.menu_button(label, |ui| {
            for side in Side::ALL {
                if self.table.hears(side) && ui.button(format!("Ask {} · {}", side.name(), self.table.seat(side).name())).clicked() {
                    self.table.send(vec![side], &question);
                    ui.close();
                }
            }
        });
    }

    fn entries(&self, ui: &mut Ui) {
        let shown = self.history.as_ref().map_or(usize::MAX, |h| h.ply);
        let mut any = false;
        let mut explained = [None; 4];
        for line in self.table.log().iter().filter(|l| l.after <= shown && !l.text.is_empty() && self.table.visible(l)) {
            any = true;
            let move_comment = line.kind == Kind::Comment
                && line.from.is_some_and(|from| {
                    let first = explained[from as usize] != Some(line.after);
                    if first {
                        explained[from as usize] = Some(line.after);
                    }
                    first
                });
            self.entry(ui, line, move_comment);
        }
        if !any {
            let hint = if self.table.has_human() {
                "Write to everyone, or pick players below for a private word. You see open messages and those to you. What \
                 others say in private is shown when the game is over."
            } else {
                "What the players say appears here, also what they tell each other in private."
            };
            ui.weak(hint);
        }
        if let Some((side, _)) = self.table.busy().filter(|_| self.table.showing_talk() && self.history.is_none()) {
            let seat = self.table.seat(side);
            bubble_of(ui, |ui| avatar(ui, seat, color(side), 28.0), side.name(), None, RichText::new("Writing…").weak());
        }
    }

    fn entry(&self, ui: &mut Ui, line: &Line, move_comment: bool) {
        let names = |to: &[Side]| to.iter().map(|s| s.name()).collect::<Vec<_>>().join(" and ");
        let human = |side: Side| *self.table.seat(side) == Seat::Human;
        match (&line.kind, line.from) {
            (Kind::Note, from) => {
                let text = format!("{}: {}", from.map_or("Table", Side::name), line.text);
                ui.label(RichText::new(text).small().color(ui.visuals().warn_fg_color));
            }
            (Kind::Told(to), from) if from.is_none_or(human) => {
                let to = if to.is_empty() { String::new() } else { format!("To {} · ", names(to)) };
                own(ui, RichText::new(format!("{to}{}", line.text)));
            }
            (kind, Some(from)) => {
                let about = match kind {
                    Kind::Told(to) if to.is_empty() => "to all".to_owned(),
                    Kind::Told(to) => format!("to {}, private", names(to)),
                    _ if move_comment => {
                        let played = line.after.checked_sub(1).and_then(|n| self.table.game().played().get(n));
                        played.filter(|p| p.by == from).map_or("comment".into(), |p| p.shown.clone())
                    }
                    _ => "comment".into(),
                };
                let seat = self.table.seat(from);
                bubble_of(ui, |ui| avatar(ui, seat, color(from), 28.0), from.name(), Some(&about), RichText::new(&line.text));
            }
            _ => {}
        }
    }

    fn composer(&mut self, ui: &mut Ui) {
        self.to.retain(|s| self.table.hears(*s));
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            let mut all = self.to.is_empty();
            if look::chip(ui, &mut all, "All").on_hover_text("Open to everyone. Agents may answer at once").clicked() {
                self.to.clear();
            }
            for side in Side::ALL.into_iter().filter(|s| self.table.hears(*s)) {
                let mut on = self.to.contains(&side);
                let chip = look::chip(ui, &mut on, side.name()).on_hover_text("In private: only those you pick learn of it. Agents may answer at once");
                if chip.changed() {
                    self.to.retain(|s| *s != side);
                    if on {
                        self.to.push(side);
                        self.to.sort_by_key(|s| *s as usize);
                    }
                }
            }
        });
        ui.allocate_ui_with_layout(vec2(ui.available_width(), 34.0), Layout::right_to_left(Align::Center), |ui| {
            let send = ui.add_sized([54.0, 32.0], Button::new(RichText::new("Send").color(BLACK)).fill(WHITE)).clicked();
            let hint = if self.to.is_empty() { "To everyone" } else { "In private" };
            let field = TextEdit::singleline(&mut self.draft).hint_text(hint).margin(Margin::symmetric(10, 7));
            let field = ui.add_sized([ui.available_width(), 32.0], field);
            let entered = field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            if (send || entered) && !self.draft.trim().is_empty() {
                self.table.send(self.to.clone(), &self.draft);
                self.draft.clear();
                field.request_focus();
                ui.ctx().request_repaint();
            }
        });
    }
}
