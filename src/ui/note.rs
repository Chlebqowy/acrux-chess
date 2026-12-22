//! A line of text over the window, for whoever records or shows a game. "/" opens it, Enter hides it.

use super::look::{BLACK, LINE, WHITE, semibold};
use egui::{Align2, Area, Event, Frame, Id, Key, Margin, Order, Pos2, Rect, Role, Stroke, TextEdit, Ui, WidgetInfo};

const NARROW: f32 = 160.0;

#[derive(Default)]
pub(super) struct Note {
    /// `None` while it is hidden.
    text: Option<String>,
    /// Until it has the keyboard: egui takes that away again while it measures a new area.
    opening: bool,
    /// Where the mouse was when it was opened.
    at: Option<Pos2>,
}

impl Note {
    /// Takes its keys before anything else in the window sees them.
    pub(super) fn keys(&mut self, ui: &Ui) {
        let id = Id::unique("note");
        let ours = ui.memory(|m| m.has_focus(id));
        // Someone may be writing to the players.
        if ui.ctx().text_edit_focused() && !ours {
            return;
        }
        if self.text.is_some() {
            let hide = |e: &Event| matches!(e, Event::Key { key: Key::Enter | Key::Escape, pressed: true, .. });
            let hidden = ui.input_mut(|i| {
                let before = i.events.len();
                i.events.retain(|e| !hide(e));
                i.events.len() < before
            });
            if hidden {
                self.text = None;
                ui.memory_mut(|m| m.surrender_focus(id));
                return;
            }
        }
        if ours {
            self.opening = false;
            return;
        }
        // The character rather than the key, which is another one on many keyboards.
        let slash = |e: &Event| matches!(e, Event::Text(t) if t == "/");
        let asked = ui.input_mut(|i| {
            let before = i.events.len();
            i.events.retain(|e| !slash(e));
            i.events.len() < before
        });
        if asked {
            if self.text.is_none() {
                self.text = Some(String::new());
                self.at = ui.input(|i| i.pointer.latest_pos());
            }
            self.opening = true;
        }
    }

    /// `room` is the window without the tabs.
    pub(super) fn show(&mut self, ui: &Ui, room: Rect) {
        let Some(text) = &mut self.text else { return };
        let font = semibold(22.0);
        let written = ui.painter().layout_no_wrap(text.clone(), font.clone(), WHITE).size().x;
        let width = (written + 8.0).clamp(NARROW, (room.width() / 2.0).max(NARROW));
        let mut area = Area::new(Id::unique("note-area")).order(Order::Foreground).default_pos(room.center());
        // It can be dragged by its edge from there.
        if let Some(at) = self.at {
            area = area.current_pos(at);
        }
        if !self.opening {
            self.at = None;
        }
        area.constrain_to(room).show(ui.ctx(), |ui| {
            let frame = Frame::new().fill(BLACK.gamma_multiply(0.94)).stroke(Stroke::new(1.0, LINE)).corner_radius(12);
            frame.inner_margin(Margin::symmetric(18, 12)).show(ui, |ui| {
                // The area would hold on to the width it had when it was empty.
                ui.set_width(width);
                let field = TextEdit::multiline(text).id(Id::unique("note")).font(font).text_color(WHITE).frame(Frame::NONE);
                let field = ui.add(field.desired_rows(1).desired_width(width).align(Align2::CENTER_TOP));
                if self.opening {
                    field.request_focus();
                }
                field.widget_info(|| WidgetInfo::labeled(Role::TextInput, true, "Note"));
            });
        });
    }
}
