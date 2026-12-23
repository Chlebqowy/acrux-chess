//! Each open game owns its board, players and conversation. Only the selected table takes turns.
use super::{ChessApp, Seat, state_dir};
use crate::game::Game;
use crate::speech::Blend;
use cozy_chess::Color;
use egui::{Context, Key, Modifiers, Panel, ScrollArea, Ui};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};

#[derive(Serialize, Deserialize, Clone, PartialEq)]
struct Index {
    ids: Vec<u64>,
    active: usize,
    next: u64,
}

impl Default for Index {
    fn default() -> Self {
        Self { ids: vec![0], active: 0, next: 1 }
    }
}

enum Command {
    New,
    /// In this tab if nothing was played there, else in a new one.
    Start(Box<Game>),
    Select(usize),
    Close,
}

pub struct Games {
    folder: Option<PathBuf>,
    index: Index,
    saved: Option<Index>,
    tabs: Vec<ChessApp>,
    closing: bool,
    scroll: bool,
    /// The voices that players keep in every game, as they are on disk.
    voices: Option<BTreeMap<String, Blend>>,
}

fn path(folder: &Path, name: &str, id: u64) -> PathBuf {
    // Tab zero inherits the original single-game files.
    folder.join(if id == 0 { format!("{name}.json") } else { format!("{name}-{id}.json") })
}

impl Games {
    pub fn new(ctx: &Context) -> io::Result<Self> {
        Self::open(ctx, state_dir(), ChessApp::initial(ctx)?)
    }

    fn open(ctx: &Context, folder: Option<PathBuf>, first: ChessApp) -> io::Result<Self> {
        let mut index = Index::default();
        if let Some(dir) = &folder {
            match std::fs::read(dir.join("tabs.json")) {
                Ok(data) => index = serde_json::from_slice(&data)?,
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Err(e) => return Err(e),
            }
        }
        let mut ids = index.ids.clone();
        ids.sort_unstable();
        ids.dedup();
        if index.active >= ids.len() || ids.len() != index.ids.len() || ids.iter().any(|id| *id >= index.next) {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "Invalid game tab index"));
        }
        let mut games = Self { folder, index, saved: None, tabs: vec![first], closing: false, scroll: true, voices: None };
        for _ in 1..games.index.ids.len() {
            let tab = games.blank(ctx)?;
            games.tabs.push(tab);
        }
        for i in 0..games.tabs.len() {
            games.restore(i);
        }
        games.share_voices();
        Ok(games)
    }

    /// Gives every tab the voices that players keep.
    fn share_voices(&mut self) {
        let file = self.folder.as_ref().and_then(|dir| std::fs::read(dir.join("voices.json")).ok());
        self.voices = file.and_then(|data| serde_json::from_slice(&data).ok());
        let voices = self.voices.clone().unwrap_or_else(|| {
            // Each tab once had its own. Where they differ, the one in use counts.
            let mut all = self.tabs[self.index.active].speech.own.clone();
            for (player, voice) in self.tabs.iter().flat_map(|t| &t.speech.own) {
                all.entry(player.clone()).or_insert_with(|| voice.clone());
            }
            all
        });
        self.tabs.iter_mut().for_each(|t| t.speech.own = voices.clone());
    }

    /// Not while a slider is held.
    fn save_voices(&mut self, ui: &Ui) -> io::Result<()> {
        let now = &self.tabs[self.index.active].speech.own;
        if self.voices.as_ref() == Some(now) || ui.input(|i| i.pointer.any_down()) {
            return Ok(());
        }
        if let Some(dir) = &self.folder {
            crate::save::replace(&dir.join("voices.json"), &serde_json::to_string(now)?)?;
        }
        self.voices = Some(now.clone());
        Ok(())
    }

    fn blank(&self, ctx: &Context) -> io::Result<ChessApp> {
        let source = &self.tabs[0];
        let mut tab = ChessApp::with_players(ctx, Seat::Human, Seat::Human, source.engines.clone(), source.agents.clone())?;
        tab.track_usage = source.track_usage;
        if tab.track_usage {
            tab.table.load_models();
        }
        Ok(tab)
    }

    fn restore(&mut self, i: usize) {
        let Some(dir) = &self.folder else { return };
        let id = self.index.ids[i];
        let tab = &mut self.tabs[i];
        tab.keep_game(path(dir, "game", id));
        if let Some(keeper) = &mut tab.keeper {
            keeper.open_tab = true;
        }
        tab.keep_settings(path(dir, "settings", id));
        tab.keep_pieces(dir.join("fairy.json"));
    }

    /// Puts a fresh game behind the current one.
    fn insert(&mut self, ctx: &Context) -> io::Result<usize> {
        let at = self.index.active + 1;
        let tab = self.blank(ctx)?;
        self.tabs.insert(at, tab);
        self.index.ids.insert(at, self.index.next);
        self.index.next += 1;
        self.restore(at);
        let [from, to] = self.tabs.get_disjoint_mut([at - 1, at]).expect("two tabs");
        (to.speech.voices, to.speech.speed, to.speech.volume) = (from.speech.voices.clone(), from.speech.speed, from.speech.volume);
        Ok(at)
    }

    fn run(&mut self, ctx: &Context, command: Command) -> io::Result<()> {
        let current = self.index.active;
        self.tabs[current].speech.stop();
        let own = self.tabs[current].speech.own.clone();
        let next = match command {
            Command::New => self.insert(ctx)?,
            Command::Start(game) => {
                let at = if self.tabs[current].is_fresh() { current } else { self.insert(ctx)? };
                self.tabs[at].start_from(*game);
                at
            }
            Command::Select(i) => i,
            Command::Close if self.tabs.len() > 1 => {
                self.tabs.remove(current);
                self.index.ids.remove(current);
                current.min(self.tabs.len() - 1)
            }
            Command::Close => return Ok(()),
        };
        self.index.active = next;
        self.tabs[next].speech.own = own;
        if let Some(dir) = &self.folder {
            self.tabs[next].keep_pieces(dir.join("fairy.json"));
        }
        self.closing = false;
        self.scroll = true;
        ctx.request_repaint();
        Ok(())
    }

    fn save(&mut self) -> io::Result<()> {
        let Some(dir) = &self.folder else { return Ok(()) };
        if self.saved.as_ref() != Some(&self.index) {
            crate::save::replace(&dir.join("tabs.json"), &serde_json::to_string(&self.index)?)?;
            if let Some(old) = self.saved.replace(self.index.clone()) {
                for id in old.ids.into_iter().filter(|id| !self.index.ids.contains(id)) {
                    for name in ["game", "settings"] {
                        let _ = std::fs::remove_file(path(dir, name, id));
                    }
                }
            }
        }
        Ok(())
    }

    pub fn show(&mut self, ui: &mut Ui) {
        let active = self.index.active;
        let mut command = ui.input_mut(|input| {
            if input.consume_key(Modifiers::COMMAND, Key::T) {
                Some(Command::New)
            } else if input.consume_key(Modifiers::CTRL | Modifiers::SHIFT, Key::Tab) {
                Some(Command::Select((active + self.tabs.len() - 1) % self.tabs.len()))
            } else if input.consume_key(Modifiers::CTRL, Key::Tab) {
                Some(Command::Select((active + 1) % self.tabs.len()))
            } else {
                None
            }
        });
        if !self.tabs[active].chat_fullscreen {
            Panel::top("game-tabs").resizable(false).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.menu_button("File", |ui| self.tabs[active].file_items(ui));
                    if ui.button("+ New tab").clicked() {
                        command = Some(Command::New);
                    }
                    if self.closing {
                        ui.label("Close this game and remove its save?");
                        if ui.button("Close game").clicked() {
                            command = Some(Command::Close);
                        }
                        if ui.button("Cancel").clicked() {
                            self.closing = false;
                        }
                        return;
                    }
                    if self.tabs.len() > 1 && ui.button("Close tab").clicked() {
                        self.closing = true;
                    }
                    ScrollArea::horizontal().show(ui, |ui| {
                        ui.horizontal(|ui| {
                            for (i, tab) in self.tabs.iter().enumerate() {
                                let [white, black] = Color::ALL.map(|side| tab.table.seat(side).name());
                                let title = format!("{} · {white} vs {black}", i + 1);
                                let response = ui.selectable_label(active == i, title);
                                if response.clicked() {
                                    command = Some(Command::Select(i));
                                }
                                if self.scroll && active == i {
                                    response.scroll_to_me(None);
                                }
                            }
                        });
                    });
                    self.scroll = false;
                });
                // The game shows its messages itself, unless something is in front of it.
                let tab = &mut self.tabs[active];
                if tab.is_covered() && let Some(message) = tab.message.clone() {
                    ui.horizontal(|ui| {
                        if ui.button("Dismiss").clicked() {
                            tab.message = None;
                        }
                        ui.colored_label(ui.visuals().warn_fg_color, message);
                    });
                }
            });
        }
        if let Some(cmd) = command && let Err(e) = self.run(ui.ctx(), cmd) {
            self.tabs[active].message = Some(e.to_string());
        }
        let i = self.index.active;
        ui.push_id(("game", self.index.ids[i]), |ui| self.tabs[i].show(ui));
        if let Some(game) = self.tabs[i].start.take() && let Err(e) = self.run(ui.ctx(), Command::Start(Box::new(game))) {
            self.tabs[i].message = Some(e.to_string());
        }
        if let Err(e) = self.save_voices(ui) {
            self.tabs[i].message = Some(format!("Couldn't save the voices: {e}"));
        }
        if let Err(e) = self.save() {
            self.tabs[i].message = Some(format!("Couldn't save open tabs: {e}"));
        }
    }
}

impl eframe::App for Games {
    fn ui(&mut self, ui: &mut Ui, _: &mut eframe::Frame) {
        self.show(ui);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::{Harness, kittest::Queryable};

    fn window(folder: PathBuf) -> Harness<'static, Option<Games>> {
        let mut h = Harness::builder().with_size([1100.0, 800.0]).build_ui_state(
            move |ui, state: &mut Option<Games>| {
                let games = state.get_or_insert_with(|| {
                    let first = ChessApp::with_players(ui.ctx(), Seat::Human, Seat::Human, vec![], vec![]).unwrap();
                    Games::open(ui.ctx(), Some(folder.clone()), first).unwrap()
                });
                games.show(ui);
            },
            None,
        );
        h.run_steps(3);
        h
    }

    #[test]
    fn the_file_menu_starts_games_without_losing_one() {
        let dir = tempfile::tempdir().unwrap();
        let mut h = window(dir.path().into());
        let fen = "4k3/8/8/8/8/8/4P3/4K3 w - - 0 1";
        let setup = crate::library::Setup { name: "Pawn ending".into(), fen: fen.into() };
        h.state_mut().as_mut().unwrap().tabs[0].workshop.library.setups.push(setup);
        h.run_steps(3);
        let (file, new) = (h.get_by_label("File").rect(), h.get_by_label("+ New tab").rect());
        assert!(file.right() <= new.left());
        let start = |h: &mut Harness<'static, Option<Games>>| {
            h.get_by_label("File").click();
            h.run_steps(3);
            for label in ["Load position…", "Load fairy pieces…", "Open game…", "Save position…", "Save fairy pieces…", "Save game…"] {
                h.get_by_label(label);
            }
            h.get_by_label_contains("Start from set-up").click();
            h.run_steps(3);
            if let Some(folder) = std::env::var_os("SHOTS") {
                h.render().unwrap().save(Path::new(&folder).join("file-menu.png")).unwrap();
            }
            h.get_by_label("Pawn ending").click();
            h.run_steps(4);
        };
        // Nothing was played yet, so it takes this tab.
        start(&mut h);
        let games = h.state().as_ref().unwrap();
        assert_eq!((games.tabs.len(), games.tabs[0].table.game.fen().as_str()), (1, fen));
        for label in ["e2 White pawn", "e4"] {
            h.get_by_label(label).click();
            h.run_steps(4);
        }
        start(&mut h);
        let games = h.state().as_ref().unwrap();
        assert_eq!((games.tabs.len(), games.index.active), (2, 1));
        assert_eq!((games.tabs[0].table.game.movetext().as_str(), games.tabs[1].table.game.fen().as_str()), ("1. e4", fen));
        drop(h);
        let h = window(dir.path().into());
        assert_eq!(h.state().as_ref().unwrap().tabs[1].table.game.fen(), fen);
    }

    #[test]
    fn voices_go_along_to_other_tabs() {
        let dir = tempfile::tempdir().unwrap();
        let [heart, nova, emma] = ["af_heart", "af_nova", "bf_emma"].map(Blend::of);
        // As it was when each tab had its own.
        std::fs::write(dir.path().join("tabs.json"), r#"{"ids":[0,1],"active":0,"next":2}"#).unwrap();
        for (file, player, voice) in [("settings.json", "Claude Code", &heart), ("settings-1.json", "Codex", &nova)] {
            let own = [(player.to_owned(), voice.clone())].into();
            crate::save::Settings { own_voices: own, ..Default::default() }.save(&dir.path().join(file)).unwrap();
        }
        let mut h = window(dir.path().into());
        let games = h.state_mut().as_mut().unwrap();
        assert!(games.tabs.iter().all(|t| t.speech.own.len() == 2));
        let speech = &mut games.tabs[0].speech;
        (speech.voices[0], speech.speed) = (emma.clone(), 1.4);
        speech.own.remove("Codex");
        h.run_steps(2);
        h.get_by_label("+ New tab").click();
        h.run_steps(3);
        let own: BTreeMap<_, _> = [("Claude Code".to_owned(), heart)].into();
        let check = |h: &Harness<'static, Option<Games>>| {
            let games = h.state().as_ref().unwrap();
            let speech = &games.tabs[1].speech;
            assert_eq!((games.index.active, &speech.voices[0], speech.speed, &speech.own), (1, &emma, 1.4, &own));
        };
        check(&h);
        drop(h);
        // A voice that was given up stays away, although an old file still has it.
        let h = window(dir.path().into());
        check(&h);
        assert!(h.state().as_ref().unwrap().tabs.iter().all(|t| t.speech.own == own));
    }

    #[test]
    fn tabs_restore_players_settings_and_active_game() {
        let dir = tempfile::tempdir().unwrap();
        let mut h = window(dir.path().into());
        h.get_by_label("e2 White pawn").click();
        h.run_steps(3);
        h.get_by_label("e4").click();
        h.run_steps(4);
        h.get_by_label("+ New tab").click();
        h.run_steps(3);
        let games = h.state_mut().as_mut().unwrap();
        assert_eq!(games.index.active, 1);
        let tab = &mut games.tabs[1];
        tab.board.flipped = true;
        tab.arrows = false;
        tab.table.set_conversation(crate::table::Commentary::Interesting, false);
        tab.table.set_seat(Color::Black, Seat::agent(acrux::orbit::backend::BackendKind::Local));
        h.run_steps(3);
        if let Some(folder) = std::env::var_os("SHOTS") {
            h.render().unwrap().save(Path::new(&folder).join("tabs.png")).unwrap();
        }
        drop(h);
        let mut h = window(dir.path().into());
        let games = h.state().as_ref().unwrap();
        assert_eq!((games.tabs.len(), games.index.active), (2, 1));
        assert_eq!(games.tabs[0].table.game.movetext(), "1. e4");
        assert!(!games.tabs[0].board.flipped && games.tabs[0].arrows);
        assert!(games.tabs[1].board.flipped && !games.tabs[1].arrows);
        assert_eq!(games.tabs[0].table.conversation(), (crate::table::Commentary::All, true));
        assert_eq!(games.tabs[1].table.conversation(), (crate::table::Commentary::Interesting, false));
        assert!(matches!(games.tabs[1].table.seat(Color::Black), Seat::Agent { .. }));
        h.key_press_modifiers(Modifiers::CTRL, Key::Tab);
        h.run_steps(3);
        h.get_by_label("e4 White pawn");
        h.get_by_label("Close tab").click();
        h.run_steps(3);
        h.get_by_label("Close game").click();
        h.run_steps(3);
        drop(h);
        let h = window(dir.path().into());
        assert_eq!(h.state().as_ref().unwrap().index.ids, vec![1]);
    }
}
