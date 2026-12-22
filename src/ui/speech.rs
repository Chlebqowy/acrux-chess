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
use std::collections::BTreeMap;
use std::sync::Arc;

pub struct Speech {
    on: bool,
    kokoro: Option<Kokoro>,
    speaker: Option<Speaker>,
    /// One for each side, so that listeners can tell them apart.
    pub voices: [Blend; 2],
    /// The voices that players keep on either side.
    pub own: BTreeMap<String, Blend>,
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
            own: usual.own_voices,
            speed: usual.speed,
            volume: usual.volume,
            next: 0,
            next_ahead: 0,
        }
    }
}

/// Whose voice a side speaks with.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Owner {
    Side(Color),
    Player(String),
}

impl Speech {
    fn owners(&self, players: &[Option<String>; 2]) -> [Owner; 2] {
        let own = |side: Color| players[side as usize].as_ref().filter(|p| self.own.contains_key(*p));
        Color::ALL.map(|side| match (own(side), own(!side)) {
            // Against itself a player can't have its voice twice.
            (Some(me), other) if side == Color::White || other != Some(me) => Owner::Player(me.clone()),
            // Nor may the other one happen to have the same.
            (_, Some(other)) if self.own[other] == self.voices[side as usize] => Owner::Side(!side),
            _ => Owner::Side(side),
        })
    }

    fn blend(&mut self, owner: &Owner) -> &mut Blend {
        match owner {
            Owner::Side(side) => &mut self.voices[*side as usize],
            Owner::Player(player) => self.own.entry(player.clone()).or_insert_with(|| Blend::of("af_heart")),
        }
    }

    /// What each side is heard with.
    pub fn heard(&mut self, players: &[Option<String>; 2]) -> [Blend; 2] {
        self.owners(players).map(|owner| self.blend(&owner).clone())
    }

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

    fn players(&self) -> [Option<String>; 2] {
        Color::ALL.map(|side| self.table.seat(side).player())
    }

    pub(super) fn read_aloud(&mut self) {
        let players = self.players();
        let speech = &mut self.speech;
        if !speech.on {
            return;
        }
        let voices = speech.heard(&players);
        let Some(speaker) = speech.speaker.as_ref() else { return };
        let (speed, volume) = (speech.speed, speech.volume);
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
                let players = self.players();
                let owner = self.speech.owners(&players)[side as usize].clone();
                blend_menu(ui, side, self.speech.blend(&owner), &known, on);
                if let Some(player) = &players[side as usize] {
                    self.keep_voice(ui, side, player, &owner);
                }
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

impl ChessApp {
    /// Whether a player has the voice above wherever it sits.
    fn keep_voice(&mut self, ui: &mut Ui, side: Color, player: &str, owner: &Owner) {
        let mut keeps = matches!(owner, Owner::Player(_));
        // White has it already.
        let taken = !keeps && self.speech.own.contains_key(player);
        let label = format!("Always {player}'s voice");
        let response = ui.push_id(side as usize, |ui| ui.add_enabled(!taken, Checkbox::new(&mut keeps, label))).inner;
        let response = response
            .on_hover_text(format!("{player} keeps it on both sides and in every game, also after others have played"))
            .on_disabled_hover_text(format!("{} speaks with it already", color_name(!side)));
        if response.changed() {
            if keeps {
                let blend = self.speech.blend(owner).clone();
                self.speech.own.insert(player.to_owned(), blend);
            } else {
                self.speech.own.remove(player);
            }
        }
    }
}

/// What the players say, also to each other.
fn is_spoken(kind: EntryKind) -> bool {
    matches!(kind, EntryKind::Said | EntryKind::Told { host: false, .. })
}

/// Reads something that isn't from the game on the board, if speech is on.
pub(super) fn say_with(speech: &Speech, text: &str, kinds: &[crate::game::Kind], voice: &Blend) {
    if let Some(speaker) = speech.speaker.as_ref().filter(|_| speech.on) {
        speaker.say(&with_names(text, kinds), Style { voice: voice.clone(), speed: speech.speed, volume: speech.volume });
    }
}

/// The voices of one side, each with its share if there are several.
fn blend_menu(ui: &mut Ui, side: Color, blend: &mut Blend, known: &[String], on: bool) {
    let (mut gone, mut set) = (None, None);
    let several = blend.0.len() > 1;
    for n in 0..blend.0.len() {
        let mut percent = blend.percent(n);
        let voice = &mut blend.0[n].0;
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
                let slider = ui.add(Slider::new(&mut percent, 0..=100).suffix("%"));
                if slider.on_hover_text("How much of this voice is heard. Click the number to type it").changed() {
                    set = Some((n, percent));
                }
                if ui.small_button("×").on_hover_text("Take this voice out").clicked() {
                    gone = Some(n);
                }
            }
        });
    }
    if let Some((n, percent)) = set {
        blend.set_percent(n, percent);
    }
    if let Some(n) = gone {
        blend.0.remove(n);
    }
    // Something other than what is in it already.
    let other = known.iter().find(|name| blend.0.iter().all(|(n, _)| n != *name));
    let more = ui.add_enabled(blend.0.len() < Blend::MOST && other.is_some(), Button::new(format!("+ Blend another voice into {}'s", color_name(side))));
    let why = if known.is_empty() { "Turn speech on first" } else { "Four voices are the most" };
    if more.on_hover_text("Up to four voices, each with its share in percent").on_disabled_hover_text(why).clicked()
        && let Some(name) = other
    {
        blend.add(name);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn players_keep_their_voices() {
        let [fenrir, george, nova] = ["am_fenrir", "bm_george", "af_nova"].map(Blend::of);
        let mut speech = Speech { voices: [fenrir.clone(), george.clone()], ..Speech::default() };
        let mut heard = |white: &str, black: &str| speech.heard(&[white, black].map(|p| (p != "You").then(|| p.to_owned())));
        assert_eq!(heard("Claude", "Codex"), [fenrir.clone(), george.clone()]);
        speech.own.insert("Claude".into(), fenrir.clone());
        speech.own.insert("Stockfish".into(), nova.clone());
        let mut heard = |white: &str, black: &str| speech.heard(&[white, black].map(|p| (p != "You").then(|| p.to_owned())));
        assert_eq!(heard("Claude", "Codex"), [fenrir.clone(), george.clone()]);
        // White's usual voice is Claude's, so Codex gets the other one.
        assert_eq!(heard("Codex", "Claude"), [george.clone(), fenrir.clone()]);
        assert_eq!(heard("Stockfish", "Claude"), [nova.clone(), fenrir.clone()]);
        assert_eq!(heard("Claude", "Claude"), [fenrir.clone(), george.clone()]);
        assert_eq!(heard("You", "Stockfish"), [fenrir, nova]);
    }

    #[test]
    fn players_are_known_by_name() {
        let engine = |name: &str| Seat::Engine { name: name.into(), path: "x".into(), millis: 1, elo: None }.player().unwrap();
        assert_eq!(engine("Stockfish 17.1 (x86-64-avx512)"), "Stockfish");
        assert_eq!(engine("Built-in engine"), "Built-in engine");
        assert_eq!(Seat::Human.player(), None);
    }
}
