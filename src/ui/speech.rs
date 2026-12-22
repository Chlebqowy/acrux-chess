//! The speech menu, and handing new comments to the voice.

use super::ChessApp;
use crate::game::color_name;
use crate::player::Seat;
use crate::speech::{with_names, Kokoro, Speaker, Style, discover};
use crate::table::EntryKind;
use cozy_chess::Color;
use egui::containers::menu::MenuButton;
use egui::{Button, Checkbox, ComboBox, Slider, Ui};
use std::sync::Arc;

pub struct Speech {
    on: bool,
    kokoro: Option<Kokoro>,
    speaker: Option<Speaker>,
    /// One for each side, so that listeners can tell them apart.
    voices: [String; 2],
    speed: f32,
    pub volume: f32,
    /// Entries below this id were read or skipped.
    next: u64,
    /// The same for what is prepared before it is shown.
    next_ahead: u64,
}

impl Default for Speech {
    fn default() -> Self {
        Self {
            on: false,
            kokoro: discover(),
            speaker: None,
            voices: ["am_fenrir", "bm_george"].map(str::to_owned),
            speed: 1.1,
            volume: 1.0,
            next: 0,
            next_ahead: 0,
        }
    }
}

impl Speech {
    pub fn stop(&self) {
        if let Some(speaker) = &self.speaker {
            speaker.stop();
        }
    }

    pub fn trouble(&self) -> Option<String> {
        self.speaker.as_ref()?.trouble()
    }

    /// Comments being read or waiting for it.
    pub fn open(&self) -> usize {
        self.speaker.as_ref().map_or(0, Speaker::open)
    }
}

impl ChessApp {
    pub fn set_speech(&mut self, ctx: &egui::Context, on: bool) {
        let Some(kokoro) = self.speech.kokoro.clone().filter(|_| on) else {
            self.speech.on = false;
            self.speech.speaker = None;
            self.table.hold = false;
            self.table.speaking = false;
            return;
        };
        let wake = ctx.clone();
        self.speech.on = true;
        self.table.speaking = true;
        self.speech.speaker =
            Some(Speaker::start(self.table.runtime(), kokoro, Arc::new(move || wake.request_repaint())));
        // Only what is said from now on.
        self.speech.next = self.table.log().iter().map(|e| e.id + 1).max().unwrap_or(0);
    }

    pub(super) fn read_aloud(&mut self) {
        let speech = &mut self.speech;
        let Some(speaker) = speech.speaker.as_ref().filter(|_| speech.on) else { return };
        let (voices, speed, volume) = (speech.voices.clone(), speech.speed, speech.volume);
        let style = |side: Color| Style { voice: voices[side as usize].clone(), speed, volume };
        let mut new: Vec<_> = self.table.log().iter().filter(|e| e.id >= speech.next).collect();
        new.sort_by_key(|e| e.id);
        for entry in new {
            speech.next = entry.id + 1;
            if entry.kind == EntryKind::Said && *self.table.seat(entry.from) != Seat::Human {
                speaker.say(&with_names(&entry.text, self.table.game.start().kinds()), style(entry.from));
            }
        }
        for entry in self.table.upcoming() {
            if entry.id >= speech.next_ahead.max(speech.next) && entry.kind == EntryKind::Said {
                speech.next_ahead = entry.id + 1;
                speaker.prepare(&with_names(&entry.text, self.table.game.start().kinds()), style(entry.from));
            }
        }
        // Machines wait for the voice, or it would fall behind the board.
        self.table.hold = speaker.open() > 0;
    }

    pub(super) fn speech_menu(&mut self, ui: &mut Ui, size: egui::Vec2) {
        let title = if self.speech.on { "Speech: on" } else { "Speech" };
        MenuButton::from_button(Button::new(title).min_size(size)).ui(ui, |ui| {
            let mut on = self.speech.on;
            ui.add_enabled(self.speech.kokoro.is_some(), Checkbox::new(&mut on, "Read comments aloud"))
                .on_hover_text("With Kokoro, on this computer")
                .on_disabled_hover_text(
                    "Needs a folder with kokoro-v1.0.onnx, voices-v1.0.bin and a Python environment with \
                     kokoro-onnx, such as ~/voice",
                );
            if on != self.speech.on {
                self.set_speech(ui.ctx(), on);
            }
            let known = self.speech.speaker.as_ref().map(Speaker::voices).unwrap_or_default();
            for side in Color::ALL {
                let voice = &mut self.speech.voices[side as usize];
                ui.horizontal(|ui| {
                    let label = ui.label(color_name(side));
                    let menu = ComboBox::from_id_salt(("speech", side as usize)).selected_text(title_of(voice)).width(200.0);
                    let menu = menu.show_ui(ui, |ui| {
                        if known.is_empty() {
                            ui.weak(if on { "Loading…" } else { "Turn speech on to see the voices" });
                        }
                        for name in &known {
                            ui.selectable_value(voice, name.clone(), title_of(name));
                        }
                    });
                    menu.response.labelled_by(label.id);
                });
            }
            ui.add(Slider::new(&mut self.speech.speed, 0.7..=1.6).text("Speed"));
            ui.add(Slider::new(&mut self.speech.volume, 0.0..=1.0).text("Volume"));
            if ui.add_enabled(self.speech.open() > 0, Button::new("Skip")).clicked() {
                self.speech.stop();
            }
        });
    }
}

/// `bf_emma` as "Emma, British, female".
fn title_of(voice: &str) -> String {
    let (kind, name) = voice.split_once('_').unwrap_or(("", voice));
    let mut name = name.to_owned();
    if let Some(first) = name.get_mut(..1) {
        first.make_ascii_uppercase();
    }
    let accent = if kind.starts_with('b') { "British" } else { "American" };
    let gender = if kind.ends_with('f') { "female" } else { "male" };
    format!("{name}, {accent}, {gender}")
}
