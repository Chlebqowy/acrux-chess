//! Reads aloud what is said, each side with a voice of its own.

use crate::quad::Side;
use crate::quad::table::{ENGINE, Kind, Line, Table};
use crate::speech::{Blend, Kokoro, Speaker, Style, discover};
use crate::ui::speech::blend_menu;
use crate::ui::state_dir;
use egui::containers::menu::{MenuButton, MenuConfig};
use egui::{Button, Checkbox, PopupCloseBehavior, Slider, Ui, Vec2};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

type Own = BTreeMap<String, Blend>;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct Voices {
    sides: [Blend; 4],
    speed: f32,
    volume: f32,
}

impl Default for Voices {
    fn default() -> Self {
        Self { sides: ["am_fenrir", "bm_george", "af_heart", "bf_emma"].map(Blend::of), speed: 1.1, volume: 1.0 }
    }
}

impl Voices {
    /// Someone may have emptied one in the file.
    pub(super) fn mend(&mut self) {
        for (blend, usual) in self.sides.iter_mut().zip(Self::default().sides) {
            if blend.0.is_empty() {
                *blend = usual;
            }
        }
    }
}

#[derive(Default)]
pub(super) struct Reader {
    kokoro: Option<Option<Kokoro>>,
    speaker: Option<Speaker>,
    /// Lines of the log before this one were read or skipped.
    next: usize,
    /// Turns that someone went to quietly.
    muted: BTreeSet<usize>,
    /// Who had which voice when it was last looked at, for the history.
    heard: Option<[Blend; 4]>,
}

fn player(table: &Table, side: Side) -> Option<String> {
    table.seat(side).shared().map_or_else(|| Some(ENGINE.to_owned()), |s| s.player())
}

/// Whether this side speaks with the voice that belongs to its player. Two can't have it at once.
fn owns(table: &Table, own: &Own, side: Side) -> Option<String> {
    let name = player(table, side).filter(|p| own.contains_key(p))?;
    let first = Side::ALL.into_iter().find(|s| player(table, *s).as_ref() == Some(&name));
    (first == Some(side)).then_some(name)
}

impl Reader {
    /// Reads what is new. Returns whether machines should wait for it.
    pub(super) fn follow(&mut self, table: &Table, voices: &Voices, own: &Own, looking_back: bool) -> bool {
        self.next = self.next.min(table.log().len());
        self.heard = Some(Side::ALL.map(|s| owns(table, own, s).map_or_else(|| voices.sides[s as usize].clone(), |p| own[&p].clone())));
        // What comes in meanwhile is read on the way back.
        if self.speaker.is_none() || looking_back {
            return false;
        }
        for n in std::mem::replace(&mut self.next, table.log().len())..table.log().len() {
            let line = &table.log()[n];
            if !self.muted.contains(&line.after) {
                self.say(table, voices, line);
            }
        }
        self.open() > 0
    }

    fn say(&self, table: &Table, voices: &Voices, line: &Line) {
        let spoken = line.kind != Kind::Note && !line.text.is_empty() && table.visible(line);
        // A person knows what they wrote.
        let Some(from) = line.from.filter(|s| spoken && player(table, *s).is_some()) else { return };
        if let (Some(speaker), Some(heard)) = (&self.speaker, &self.heard) {
            speaker.say(&line.text, Style { voice: heard[from as usize].clone(), speed: voices.speed, volume: voices.volume });
        }
    }

    /// What was said about one turn.
    pub(super) fn read(&self, table: &Table, voices: &Voices, ply: usize) {
        for line in table.log().iter().filter(|l| l.after == ply) {
            self.say(table, voices, line);
        }
    }

    pub(super) fn skip_to(&mut self, line: usize) {
        self.next = line;
        self.muted.clear();
    }

    pub(super) fn mute(&mut self, ply: usize, quiet: bool) {
        if quiet {
            self.muted.insert(ply);
        } else {
            self.muted.remove(&ply);
        }
    }

    pub(super) fn stop(&self) {
        if let Some(speaker) = &self.speaker {
            speaker.stop();
        }
    }

    pub(super) fn open(&self) -> usize {
        self.speaker.as_ref().map_or(0, Speaker::open)
    }

    pub(super) fn trouble(&self) -> Option<String> {
        self.speaker.as_ref()?.trouble()
    }

    fn switch(&mut self, ui: &Ui, table: &Table, on: bool) {
        self.speaker = None;
        if let (true, Some(Some(kokoro))) = (on, &self.kokoro) {
            let ctx = ui.ctx().clone();
            let cache = state_dir().map(|dir| dir.join("speech"));
            self.speaker = Some(Speaker::start(table.runtime(), kokoro.clone(), cache, Arc::new(move || ctx.request_repaint())));
            // Only what is said from now on.
            self.next = table.log().len();
        }
    }

    pub(super) fn menu(&mut self, ui: &mut Ui, size: Vec2, table: &Table, voices: &mut Voices, own: &mut Own) {
        let config = MenuConfig::new().close_behavior(PopupCloseBehavior::CloseOnClickOutside);
        let on = self.speaker.is_some();
        MenuButton::from_button(Button::new("Speech").selected(on).min_size(size)).config(config).ui(ui, |ui| {
            let found = self.kokoro.get_or_insert_with(discover).is_some();
            let mut wanted = on;
            ui.add_enabled(found, Checkbox::new(&mut wanted, "Read aloud what is said"))
                .on_hover_text("With Kokoro, on this computer")
                .on_disabled_hover_text(
                    "Needs a folder with kokoro-v1.0.onnx, voices-v1.0.bin and a Python environment with kokoro-onnx, such as ~/voice",
                );
            if wanted != on {
                self.switch(ui, table, wanted);
            }
            let known = self.speaker.as_ref().map(Speaker::voices).unwrap_or_default();
            for side in Side::ALL {
                let Some(name) = player(table, side) else { continue };
                ui.push_id(side as usize, |ui| {
                    let owner = owns(table, own, side);
                    let blend = match &owner {
                        Some(player) => own.get_mut(player),
                        None => None,
                    };
                    blend_menu(ui, side.name(), blend.unwrap_or(&mut voices.sides[side as usize]), &known, on);
                    let mut keeps = owner.is_some();
                    let free = keeps || !own.contains_key(&name);
                    let check = ui.add_enabled(free, Checkbox::new(&mut keeps, format!("Always {name}'s voice")));
                    let check = check.on_hover_text(format!("{name} keeps it in every game")).on_disabled_hover_text("Another side speaks with it already");
                    if check.changed() {
                        if keeps {
                            own.insert(name, voices.sides[side as usize].clone());
                        } else {
                            own.remove(&name);
                        }
                    }
                });
            }
            ui.separator();
            ui.add(Slider::new(&mut voices.speed, 0.7..=1.6).text("Speed"));
            ui.add(Slider::new(&mut voices.volume, 0.0..=1.0).text("Volume"));
            if ui.add_enabled(self.open() > 0, Button::new("Skip")).clicked() {
                self.stop();
            }
        });
    }
}
