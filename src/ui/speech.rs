//! The speech menu, and handing new comments to the voice.

use super::ChessApp;
use super::look;
use crate::game::color_name;
use crate::player::Seat;
use crate::save::Settings;
use crate::speech::{Blend, Kokoro, Speaker, Style, discover, with_names};
use crate::table::{Entry, EntryKind};
use cozy_chess::Color;
use egui::containers::menu::{MenuButton, MenuConfig, SubMenuButton};
use egui::scroll_area::ScrollBarVisibility;
use egui::{Button, Checkbox, PopupCloseBehavior, ScrollArea, Slider, Ui};
use std::collections::{BTreeMap, BTreeSet};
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
    /// The moves someone went to quietly: what is said about them isn't read.
    pub(super) muted: BTreeSet<usize>,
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
            muted: BTreeSet::new(),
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
    pub(super) fn enabled(&self) -> bool {
        self.on
    }

    fn enable(&mut self, ctx: &egui::Context, rt: &tokio::runtime::Handle, on: bool, cache: Option<std::path::PathBuf>) {
        self.stop();
        self.speaker = self.kokoro.clone().filter(|_| on).map(|kokoro| {
            let wake = ctx.clone();
            Speaker::start(rt, kokoro, cache, Arc::new(move || wake.request_repaint()))
        });
        self.on = self.speaker.is_some();
    }

    fn playback_controls(&mut self, ui: &mut Ui) {
        ui.add(Slider::new(&mut self.speed, 0.7..=1.6).text("Speed"));
        ui.add(Slider::new(&mut self.volume, 0.0..=1.0).text("Volume"));
        if ui.add_enabled(self.open() > 0, Button::new("Skip")).clicked() {
            self.stop();
        }
    }

    pub(super) fn town_menu<'a>(&mut self, ui: &mut Ui, rt: &tokio::runtime::Handle,
        voices: impl Iterator<Item = (&'a str, &'a mut Blend, Option<String>)>) {
        let config = MenuConfig::new().close_behavior(PopupCloseBehavior::CloseOnClickOutside);
        MenuButton::from_button(Button::new("Speech").selected(self.on)).config(config).ui(ui, |ui| {
            let mut on = self.on;
            ui.add_enabled(self.kokoro.is_some(), Checkbox::new(&mut on, "Read town chat aloud"));
            if self.kokoro.is_none() {
                ui.weak("Requires a local Kokoro installation.");
            }
            if self.on != on {
                // Keep the shared-device conversation out of the disk cache.
                self.enable(ui.ctx(), rt, on, None);
            }
            ui.weak("Public messages and announcements only.");
            self.playback_controls(ui);
            ui.separator();
            let known = self.speaker.as_ref().map(Speaker::voices).unwrap_or_default();
            ScrollArea::vertical().max_height(240.0).show(ui, |ui| {
                for (i, (name, voice, owner)) in voices.enumerate() {
                    ui.push_id(i, |ui| {
                        ui.strong(name);
                        let saved = owner.as_ref().and_then(|key| self.own.get_mut(key));
                        let mut keep = saved.is_some();
                        blend_menu(ui, "Voice", saved.unwrap_or(voice), &known, on);
                        if let Some(key) = owner
                            && ui.checkbox(&mut keep, format!("Always {key}'s voice")).changed()
                        {
                            if keep {
                                self.own.insert(key, voice.clone());
                            } else {
                                self.own.remove(&key);
                            }
                        }
                    });
                }
            });
        });
    }

    pub(super) fn town_voice<'a>(&'a self, owner: Option<&str>, fallback: &'a Blend) -> &'a Blend {
        owner.and_then(|key| self.own.get(key)).unwrap_or(fallback)
    }

    pub(super) fn read_public(&self, text: &str, voice: &Blend) {
        if let Some(speaker) = &self.speaker {
            speaker.say(text, Style { voice: voice.clone(), speed: self.speed, volume: self.volume });
        }
    }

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
        let cache = self.settings.as_ref().and_then(|(path, _)| Some(path.parent()?.join("speech")));
        self.speech.enable(ctx, self.table.runtime(), on, cache);
        self.table.speaking = self.speech.on;
        if !self.speech.on {
            self.table.hold = false;
            return;
        }
        // Only what is said from now on.
        self.speech.next = self.table.log().iter().map(|e| e.id + 1).max().unwrap_or(0);
    }

    fn players(&self) -> [Option<String>; 2] {
        Color::ALL.map(|side| self.table.seat(side).player())
    }

    pub(super) fn read_aloud(&mut self) {
        // In the history nobody hears what comes later. It is read on the way back.
        if !self.speech.on || self.replayed.is_some() {
            return;
        }
        let players = self.players();
        let mut new: Vec<_> = self.table.log().iter().filter(|e| e.id >= self.speech.next).map(|e| (e.id, self.wants_reading(e))).collect();
        new.sort_by_key(|(id, _)| *id);
        let speech = &mut self.speech;
        let voices = speech.heard(&players);
        let Some(speaker) = speech.speaker.as_ref() else { return };
        let (speed, volume) = (speech.speed, speech.volume);
        let style = |side: Color| Style { voice: voices[side as usize].clone(), speed, volume };
        for (id, wanted) in new {
            speech.next = id + 1;
            if let Some(entry) = self.table.log().iter().find(|e| e.id == id && wanted) {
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

    /// Whether to read an entry.
    fn wants_reading(&self, entry: &Entry) -> bool {
        let muted = entry.about.is_some_and(|ply| self.speech.muted.contains(&ply));
        is_spoken(entry.kind) && *self.table.seat(entry.from) != Seat::Human && !muted
    }

    /// Everything the players said in this game, and how it is read.
    pub fn comments(&mut self) -> Vec<(String, Style)> {
        let voices = self.speech.heard(&self.players());
        let kinds = self.table.game.start().kinds();
        let spoken = self.table.log().iter().filter(|e| is_spoken(e.kind) && *self.table.seat(e.from) != Seat::Human);
        spoken.map(|e| {
            let style = Style { voice: voices[e.from as usize].clone(), speed: self.speech.speed, volume: self.speech.volume };
            (with_names(&e.text, kinds), style)
        }).collect()
    }

    /// A switch for where the menu isn't.
    pub(super) fn speech_chip(&mut self, ui: &mut Ui) {
        let mut on = self.speech.on;
        ui.add_enabled_ui(self.speech.kokoro.is_some(), |ui| look::chip(ui, &mut on, "Speech").on_hover_text("Read comments aloud"));
        if on != self.speech.on {
            self.set_speech(ui.ctx(), on);
        }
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
                blend_menu(ui, color_name(side), self.speech.blend(&owner), &known, on);
                if let Some(player) = &players[side as usize] {
                    self.keep_voice(ui, side, player, &owner);
                }
            }
            ui.separator();
            self.speech.playback_controls(ui);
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
pub(super) fn blend_menu(ui: &mut Ui, owner: &str, blend: &mut Blend, known: &[String], on: bool) {
    let (mut gone, mut set) = (None, None);
    let several = blend.0.len() > 1;
    for n in 0..blend.0.len() {
        let mut percent = blend.percent(n);
        let voice = &mut blend.0[n].0;
        ui.horizontal(|ui| {
            let title = if n == 0 { owner } else { "with" };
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
    let more = ui.add_enabled(blend.0.len() < Blend::MOST && other.is_some(), Button::new(format!("+ Blend another voice into {owner}'s")));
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
    use crate::game::Game;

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
    fn a_quiet_move_is_not_read() {
        let agent = || Seat::agent(acrux::orbit::backend::BackendKind::Claude);
        let mut app = ChessApp::with_players(&egui::Context::default(), agent(), agent(), Vec::new(), Vec::new()).unwrap();
        app.speech.muted.insert(2);
        let entry = |kind, about| Entry { id: 0, from: Color::White, kind, text: "Hm.".into(), about, arrows: Vec::new(), answered: true };
        let told = EntryKind::Told { host: false, heard: [true; 2] };
        let read = [(EntryKind::Said, Some(1)), (EntryKind::Said, Some(2)), (told, Some(2)), (told, None), (EntryKind::Note, Some(1))]
            .map(|(kind, about)| app.wants_reading(&entry(kind, about)));
        assert_eq!(read, [true, false, false, true, false]);
        app.restart(Game::default());
        assert!(app.speech.muted.is_empty());
    }

    #[test]
    fn players_are_known_by_name() {
        let engine = |name: &str| Seat::Engine { name: name.into(), path: "x".into(), millis: 1, elo: None }.player().unwrap();
        assert_eq!(engine("Stockfish 17.1 (x86-64-avx512)"), "Stockfish");
        assert_eq!(engine("Built-in engine"), "Built-in engine");
        assert_eq!(Seat::Human.player(), None);
    }
}
