//! The speech menu, and handing new comments to the voice.

use super::ChessApp;
use crate::game::color_name;
use crate::player::Seat;
use crate::save::Settings;
use crate::speech::{Blend, Kokoro, Speaker, Style, discover, with_names};
use crate::table::EntryKind;
use cozy_chess::Color;
use egui::containers::menu::{MenuButton, MenuConfig, SubMenuButton};
use egui::scroll_area::ScrollBarVisibility;
use egui::{Button, Checkbox, PopupCloseBehavior, ScrollArea, Slider, Ui};
use std::sync::Arc;

pub struct Speech {
    on: bool,
    kokoro: Option<Kokoro>,
    speaker: Option<Speaker>,
    /// One for each side, so that listeners can tell them apart.
    pub voices: [Blend; 2],
    pub speed: f32,
    pub volume: f32,
    /// Entries below this id were read or skipped.
    next: u64,
    /// The same for what is prepared before it is shown.
    next_ahead: u64,
}

impl Default for Speech {
    fn default() -> Self {
        let usual = Settings::default();
        Self {
            on: false,
            kokoro: discover(),
            speaker: None,
            voices: usual.voices,
            speed: usual.speed,
            volume: usual.volume,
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
            if is_spoken(entry.kind) && *self.table.seat(entry.from) != Seat::Human {
                speaker.say(&with_names(&entry.text, self.table.game.start().kinds()), style(entry.from));
            }
        }
        for entry in self.table.upcoming() {
            if entry.id >= speech.next_ahead.max(speech.next) && is_spoken(entry.kind) {
                speech.next_ahead = entry.id + 1;
                speaker.prepare(&with_names(&entry.text, self.table.game.start().kinds()), style(entry.from));
            }
        }
        // Machines wait for the voice, or it would fall behind the board.
        self.table.hold = speaker.open() > 0;
    }

    pub(super) fn speech_menu(&mut self, ui: &mut Ui, size: egui::Vec2) {
        // It stays open while voices are picked and sliders moved.
        let config = MenuConfig::new().close_behavior(PopupCloseBehavior::CloseOnClickOutside);
        MenuButton::from_button(Button::new("Speech").selected(self.speech.on).min_size(size)).config(config).ui(ui, |ui| {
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
                blend_menu(ui, side, &mut self.speech.voices[side as usize], &known, on);
            }
            ui.separator();
            ui.add(Slider::new(&mut self.speech.speed, 0.7..=1.6).text("Speed"));
            ui.add(Slider::new(&mut self.speech.volume, 0.0..=1.0).text("Volume"));
            if ui.add_enabled(self.speech.open() > 0, Button::new("Skip")).clicked() {
                self.speech.stop();
            }
        });
    }
}

/// What the players say, also to each other.
fn is_spoken(kind: EntryKind) -> bool {
    matches!(kind, EntryKind::Said | EntryKind::Told { host: false, .. })
}

/// The voices of one side, each with its share if there are several.
fn blend_menu(ui: &mut Ui, side: Color, blend: &mut Blend, known: &[String], on: bool) {
    let mut gone = None;
    let several = blend.0.len() > 1;
    for n in 0..blend.0.len() {
        let percent = blend.percent(n);
        let (voice, share) = &mut blend.0[n];
        ui.horizontal(|ui| {
            let title = if n == 0 { color_name(side) } else { "with" };
            ui.add_sized([38.0, 20.0], egui::Label::new(title));
            // Not a ComboBox: only one popup can be open, so its list would close this menu.
            let button = Button::new(title_of(voice)).right_text(SubMenuButton::arrow_atom(None)).min_size(egui::vec2(190.0, 0.0));
            SubMenuButton::from_button(button).ui(ui, |ui| {
                // It may have opened small, while the voices were loading.
                ui.set_min_width(200.0);
                if known.is_empty() {
                    ui.weak(if on { "Loading…" } else { "Turn speech on to see the voices" });
                }
                // Shows that there are more than fit.
                ui.spacing_mut().scroll = egui::style::ScrollStyle::solid();
                ScrollArea::vertical().scroll_bar_visibility(ScrollBarVisibility::AlwaysVisible).min_scrolled_height(320.0).max_height(320.0).show(ui, |ui| {
                    for name in known {
                        ui.selectable_value(voice, name.clone(), title_of(name));
                    }
                });
            });
            if several {
                ui.spacing_mut().slider_width = 80.0;
                ui.add(Slider::new(share, 0.0..=1.0).show_value(false)).on_hover_text("How much of this voice is heard");
                ui.add_sized([34.0, 20.0], egui::Label::new(format!("{percent}%")));
                if ui.small_button("×").on_hover_text("Take this voice out").clicked() {
                    gone = Some(n);
                }
            }
        });
    }
    if let Some(n) = gone {
        blend.0.remove(n);
    }
    // Something other than what is in it already.
    let other = known.iter().find(|name| blend.0.iter().all(|(n, _)| n != *name));
    let more = ui.add_enabled(blend.0.len() < Blend::MOST && other.is_some(), Button::new(format!("Blend {}'s voice", color_name(side))));
    let why = if known.is_empty() { "Turn speech on first" } else { "Four voices are the most" };
    if more.on_hover_text("Mixes another voice into it").on_disabled_hover_text(why).clicked()
        && let Some(name) = other
    {
        blend.0.push((name.clone(), 1.0));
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
