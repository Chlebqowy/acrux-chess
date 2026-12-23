//! Each open game owns its board, players and conversation. Only the selected table takes turns.
use super::{ChessApp, Seat, quad::{Quad, Start}, state_dir};
use crate::game::Game;
use crate::speech::Blend;
use cozy_chess::Color;
use egui::{Button, Context, Key, Modifiers, Panel, Popup, ScrollArea, Ui};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};

#[derive(Serialize, Deserialize, Clone, PartialEq)]
struct Index {
    #[serde(default)]
    mafia: Vec<u64>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    mafia_setups: BTreeMap<u64, super::mafia::Setup>,
    ids: Vec<u64>,
    active: usize,
    next: u64,
}

impl Default for Index {
    fn default() -> Self {
        Self { mafia: vec![], mafia_setups: BTreeMap::new(), ids: vec![0], active: 0, next: 1 }
    }
}

enum Command {
    New,
    Mafia,
    /// In this tab if nothing was played there, else in a new one.
    Start(Box<Game>),
    /// A game for four, always in a tab of its own.
    StartQuad(Start),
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
    /// The row of the new-tab list that Enter takes.
    lit: usize,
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
        let mut games = Self { folder, index, saved: None, tabs: vec![first], closing: false, scroll: true, lit: 0, voices: None };
        for _ in 1..games.index.ids.len() {
            let tab = games.blank(ctx)?;
            games.tabs.push(tab);
        }
        for i in 0..games.tabs.len() {
            games.restore(i, ctx);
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

    fn restore(&mut self, i: usize, ctx: &Context) {
        let Some(dir) = &self.folder else { return };
        let id = self.index.ids[i];
        let tab = &mut self.tabs[i];
        if self.index.mafia.contains(&id) {
            let mut table = super::mafia::Table::default();
            if let Some(setup) = self.index.mafia_setups.get(&id) {
                table.restore_setup(setup, &mut tab.speech);
                if setup.speech_on {
                    tab.set_speech(ctx, true);
                }
            }
            tab.mafia = Some(table);
            return;
        }
        tab.keep_game(path(dir, "game", id));
        if let Some(keeper) = &mut tab.keeper {
            keeper.open_tab = true;
        }
        tab.keep_settings(path(dir, "settings", id));
        tab.keep_pieces(dir.join("fairy.json"));
        let quad = path(dir, "quad", id);
        if quad.exists() {
            self.seat_four(i, Start::New, ctx);
        }
    }

    /// Makes this a tab for four players.
    fn seat_four(&mut self, i: usize, start: Start, ctx: &Context) {
        let file = self.folder.as_ref().map(|dir| path(dir, "quad", self.index.ids[i]));
        let tab = &mut self.tabs[i];
        match Quad::new(ctx, file) {
            Ok(mut quad) => {
                quad.start(start);
                quad.table.fallback = tab.table.fallback;
                if tab.track_usage {
                    quad.table.load_models();
                }
                tab.quad = Some(quad);
            }
            Err(e) => tab.message = Some(e.to_string()),
        }
    }

    /// Puts a fresh game behind the current one.
    fn insert(&mut self, ctx: &Context) -> io::Result<usize> {
        let at = self.index.active + 1;
        let tab = self.blank(ctx)?;
        self.tabs.insert(at, tab);
        self.index.ids.insert(at, self.index.next);
        self.index.next += 1;
        self.restore(at, ctx);
        let [from, to] = self.tabs.get_disjoint_mut([at - 1, at]).expect("two tabs");
        (to.speech.voices, to.speech.speed, to.speech.volume) = (from.speech.voices.clone(), from.speech.speed, from.speech.volume);
        Ok(at)
    }

    fn run(&mut self, ctx: &Context, command: Command) -> io::Result<()> {
        let current = self.index.active;
        if let Some(table) = &mut self.tabs[current].mafia {
            table.lock();
        }
        self.tabs[current].speech.stop();
        let own = self.tabs[current].speech.own.clone();
        let next = match command {
            Command::Mafia => {
                let at = self.insert(ctx)?;
                self.index.mafia.push(self.index.ids[at]);
                self.tabs[at].mafia = Some(Default::default());
                at
            }
            Command::New => self.insert(ctx)?,
            Command::Start(game) => {
                let at = if self.tabs[current].is_fresh() { current } else { self.insert(ctx)? };
                self.tabs[at].start_from(*game);
                at
            }
            Command::StartQuad(start) => {
                // Never in a tab for two, whose players would be gone.
                let at = self.insert(ctx)?;
                self.seat_four(at, start, ctx);
                at
            }
            Command::Select(i) => i,
            Command::Close if self.tabs.len() > 1 => {
                self.tabs.remove(current);
                let id = self.index.ids.remove(current);
                self.index.mafia.retain(|other| *other != id);
                self.index.mafia_setups.remove(&id);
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
        let active = self.index.active;
        let tab = &self.tabs[active];
        if let Some(table) = &tab.mafia {
            let id = self.index.ids[active];
            if let Some(setup) = table.setup(&tab.speech) {
                self.index.mafia_setups.insert(id, setup);
            } else {
                self.index.mafia_setups.remove(&id);
            }
        }
        if self.saved.as_ref() != Some(&self.index) {
            crate::save::replace(&dir.join("tabs.json"), &serde_json::to_string(&self.index)?)?;
            if let Some(old) = self.saved.replace(self.index.clone()) {
                for id in old.ids.into_iter().filter(|id| !self.index.ids.contains(id)) {
                    for name in ["game", "settings", "quad"] {
                        let _ = std::fs::remove_file(path(dir, name, id));
                    }
                }
            }
        }
        Ok(())
    }

    /// The button for a new tab and the list of what it can hold, which works like Acrux's.
    fn picker(&mut self, ui: &mut Ui, open: bool) -> Option<Command> {
        let button = ui.button("+ New tab");
        let id = Popup::default_response_id(&button);
        let was_open = Popup::is_id_open(ui.ctx(), id);
        if open {
            Popup::open_id(ui.ctx(), id);
        }
        if open || !was_open {
            self.lit = 0;
        }
        let modes = [("Two players", "1", Key::Num1), ("Four players", "2", Key::Num2), ("Mafia", "3", Key::Num3)];
        let mut chosen = None;
        if was_open {
            let take = |key| ui.input_mut(|i| i.consume_key(Modifiers::NONE, key));
            if take(Key::ArrowDown) {
                self.lit = (self.lit + 1).min(modes.len() - 1);
            }
            if take(Key::ArrowUp) {
                self.lit = self.lit.saturating_sub(1);
            }
            chosen = modes.iter().position(|(_, _, key)| take(*key));
            if take(Key::Enter) {
                chosen = Some(self.lit);
            }
        }
        Popup::menu(&button).show(|ui| {
            ui.set_min_width(180.0);
            ui.weak("New tab");
            for (n, (name, shortcut, _)) in modes.iter().enumerate() {
                let row = Button::selectable(self.lit == n, *name).right_text(*shortcut).min_size(egui::vec2(180.0, 0.0));
                let row = ui.add(row);
                row.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, *name));
                if row.hovered() && ui.input(|i| i.pointer.delta() != egui::Vec2::ZERO) {
                    self.lit = n;
                }
                if row.clicked() {
                    chosen = Some(n);
                }
            }
        });
        let command = match chosen? { 0 => Command::New, 1 => Command::StartQuad(Start::New), _ => Command::Mafia };
        Popup::close_id(ui.ctx(), id);
        Some(command)
    }

    pub fn show(&mut self, ui: &mut Ui) {
        let active = self.index.active;
        let mut pick = false;
        let mut command = ui.input_mut(|input| {
            if input.consume_key(Modifiers::COMMAND, Key::T) {
                pick = true;
                None
            } else if input.consume_key(Modifiers::CTRL | Modifiers::SHIFT, Key::Tab) {
                Some(Command::Select((active + self.tabs.len() - 1) % self.tabs.len()))
            } else if input.consume_key(Modifiers::CTRL, Key::Tab) {
                Some(Command::Select((active + 1) % self.tabs.len()))
            } else {
                None
            }
        });
        if pick {
            // The list hangs from the tabs, which aren't there beside a chat that fills the window.
            self.tabs[active].chat_fullscreen = false;
            if let Some(quad) = &mut self.tabs[active].quad {
                quad.leave_fullscreen();
            }
        }
        if !self.tabs[active].chat_fullscreen && !self.tabs[active].quad.as_ref().is_some_and(Quad::is_fullscreen) {
            Panel::top("game-tabs").resizable(false).show(ui, |ui| {
                ui.horizontal(|ui| {
                    if self.tabs[active].mafia.is_none() {
                        ui.menu_button("File", |ui| self.tabs[active].file_items(ui));
                    }
                    if let Some(new) = self.picker(ui, pick) {
                        command = Some(new);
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
                                let title = match tab.quad {
                                    Some(_) => format!("{} · Four players", i + 1),
                                    None if tab.mafia.is_some() => format!("{} · Mafia", i + 1),
                                    None => format!("{} · {white} vs {black}", i + 1),
                                };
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
        ui.push_id(("game", self.index.ids[i]), |ui| {
            let app = &mut self.tabs[i];
            if let Some(table) = &mut app.mafia {
                app.table.receive_reports();
                table.tick(ui.ctx(), app.table.runtime());
                table.show(ui, &app.agents, &app.table, &mut app.speech);
            } else {
                app.show(ui);
            }
        });
        if let Some(game) = self.tabs[i].start.take() && let Err(e) = self.run(ui.ctx(), Command::Start(Box::new(game))) {
            self.tabs[i].message = Some(e.to_string());
        }
        if let Some(start) = self.tabs[i].start_quad.take() && let Err(e) = self.run(ui.ctx(), Command::StartQuad(start)) {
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
    fn mafia_opens_without_chess_controls_and_reopens_in_lobby() {
        let dir = tempfile::tempdir().unwrap();
        let mut h = window(dir.path().into());
        for label in ["+ New tab", "Mafia"] {
            h.get_by_label(label).click();
            h.run_steps(4);
        }
        h.get_by_label("Set PIN & join");
        h.get_by_label("Player 1 name").focus();
        h.run_steps(2);
        h.get_by_label("Player 1 name").type_text("River");
        h.run_steps(3);
        assert!(h.query_by_label("File").is_none());
        drop(h);
        let h = window(dir.path().into());
        assert!(h.get_by_label("Player 1 name").value().unwrap().contains("River"));
        assert!(h.query_by_label("Edit setup").is_none());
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
    fn a_game_for_four_has_its_own_tab_and_comes_back() {
        use crate::quad::{Side, table};
        use egui_kittest::kittest::NodeT;
        let dir = tempfile::tempdir().unwrap();
        let mut h = window(dir.path().into());
        for label in ["e2 White pawn", "e4", "+ New tab", "Four players"] {
            h.get_by_label(label).click();
            h.run_steps(4);
        }
        fn quad<'a>(h: &'a mut Harness<'static, Option<Games>>) -> &'a mut table::Table {
            &mut h.state_mut().as_mut().unwrap().tabs[1].quad.as_mut().unwrap().table
        }
        assert_eq!(*quad(&mut h).seat(Side::Green), table::Seat::Engine { seconds: 15.0 });
        for side in [Side::Blue, Side::Yellow, Side::Green] {
            quad(&mut h).set_seat(side, table::Seat::Human);
        }
        h.run_steps(3);
        let shot = |h: &mut Harness<'static, Option<Games>>, name: &str| {
            if let Some(folder) = std::env::var_os("SHOTS") {
                h.render().unwrap().save(Path::new(&folder).join(name)).unwrap();
            }
        };
        // A square out of reach changes nothing.
        for label in ["h2 Red pawn", "h5", "h2 Red pawn", "h3", "b7 Blue pawn", "c7", "g13 Yellow pawn", "g12", "m8 Green pawn", "l8"] {
            h.get_by_label(label).click();
            h.run_steps(4);
        }
        h.get_by_label("g1 Red queen").click();
        h.run_steps(3);
        shot(&mut h, "quad.png");
        // Circles and squares are marked as on the other board.
        h.get_by_label("e5").click_secondary();
        h.run_steps(2);
        assert_eq!(h.state().as_ref().unwrap().tabs[1].quad.as_ref().unwrap().marks().len(), 1);
        assert_eq!(quad(&mut h).game().played().len(), 4);
        // Going back shows an earlier board and changes nothing.
        h.get_by_label("History").click();
        h.run_steps(3);
        h.key_press(Key::ArrowLeft);
        h.run_steps(3);
        h.get_by_label("m8 Green pawn");
        h.get_by_label("Back to the game").click();
        h.run_steps(3);
        h.get_by_label("l8 Green pawn");
        assert_eq!(quad(&mut h).game().played().len(), 4);
        // No fairy pieces here.
        h.get_by_label("File").click();
        h.run_steps(3);
        shot(&mut h, "quad-menu.png");
        for label in ["Load fairy pieces…", "Save fairy pieces…", "Save position…", "Open game…"] {
            assert!(h.get_by_label(label).accesskit_node().is_disabled(), "{label}");
        }
        h.key_press(Key::Escape);
        h.run_steps(3);
        quad(&mut h).set_seat(Side::Blue, table::Seat::engine());
        h.run_steps(2);
        drop(h);

        let mut h = window(dir.path().into());
        assert_eq!((quad(&mut h).game().played().len(), quad(&mut h).seat(Side::Blue)), (4, &table::Seat::engine()));
        assert!(h.state().as_ref().unwrap().tabs[0].quad.is_none());
        shot(&mut h, "quad-again.png");
        assert!(dir.path().join("quad-1.json").exists());
        for label in ["Close tab", "Close game"] {
            h.get_by_label(label).click();
            h.run_steps(3);
        }
        assert!(!dir.path().join("quad-1.json").exists());
    }

    #[test]
    fn a_saved_game_for_four_opens_and_private_words_show_at_the_end() {
        let dir = tempfile::tempdir().unwrap();
        let mut h = window(dir.path().into());
        let run = |h: &mut Harness<'static, Option<Games>>, start| {
            h.state_mut().as_mut().unwrap().tabs.last_mut().unwrap().start_quad = Some(start);
            h.run_steps(4);
        };
        run(&mut h, Start::New);
        let text = |h: &Harness<'static, Option<Games>>| h.state().as_ref().unwrap().tabs.last().unwrap().quad.as_ref().unwrap().filed();
        let mut file: serde_json::Value = serde_json::from_str(&text(&h)).unwrap();
        let mut table: serde_json::Value = serde_json::from_str(file["table"].as_str().unwrap()).unwrap();
        table["seats"] = serde_json::json!(["Human", {"Agent": {"kind": "claude", "model": null, "effort": null}}, {"Engine": {"seconds": 15.0}}, {"Engine": {"seconds": 15.0}}]);
        table["moves"] = serde_json::json!(["h2h3", "b7c7", "g13g12", "m8l8"]);
        let line = |from: &str, kind: serde_json::Value, text: &str| serde_json::json!({"from": from, "after": 2, "kind": kind, "text": text});
        table["log"] = serde_json::json!([
            line("Red", serde_json::json!({"Told": ["Blue"]}), "Truce until Green is out?"),
            line("Blue", serde_json::json!({"Told": ["Red"]}), "Deal. I leave your d- and e-pawns alone, you keep your queen off a7."),
            line("Blue", serde_json::json!({"Told": ["Yellow"]}), "Red trusts me. Let us take the queen."),
            line("Yellow", serde_json::json!({"Told": []}), "Good luck, everyone."),
            line("Blue", serde_json::json!("Comment"), "I say one thing and plan another."),
        ]);
        file["table"] = table.to_string().into();
        run(&mut h, Start::Saved(file.to_string()));
        let tabs = &h.state().as_ref().unwrap().tabs;
        assert!(tabs.len() == 3 && tabs[0].quad.is_none());
        let shot = |h: &mut Harness<'static, Option<Games>>, name: &str| {
            if let Some(folder) = std::env::var_os("SHOTS") {
                h.render().unwrap().save(Path::new(&folder).join(name)).unwrap();
            }
        };
        shot(&mut h, "quad-talk.png");
        h.get_by_label("Good luck, everyone.");
        assert!(h.query_by_label("Red trusts me. Let us take the queen.").is_none());
        // Once nobody can use it any more, all is told.
        table["moves"] = serde_json::json!(["h2h3", "resign", "resign", "resign"]);
        file["table"] = table.to_string().into();
        run(&mut h, Start::Saved(file.to_string()));
        h.get_by_label("Red trusts me. Let us take the queen.");
        h.get_by_label("I say one thing and plan another.");
        // Someone who only watches sees it all, also before.
        table["moves"] = serde_json::json!(["h2h3", "b7c7"]);
        table["seats"][0] = table["seats"][1].clone();
        file["table"] = table.to_string().into();
        run(&mut h, Start::Saved(file.to_string()));
        h.get_by_label("Red trusts me. Let us take the queen.");
        h.get_by_label("I say one thing and plan another.");
        shot(&mut h, "quad-end.png");
        run(&mut h, Start::Saved("{".into()));
        assert_eq!(h.state().as_ref().unwrap().tabs.len(), 6);
    }

    #[test]
    fn responding_agents_arrows_render_differently_from_the_movers() {
        let dir = tempfile::tempdir().unwrap();
        let mut h = window(dir.path().into());
        let run = |h: &mut Harness<'static, Option<Games>>, start| {
            h.state_mut().as_mut().unwrap().tabs.last_mut().unwrap().start_quad = Some(start);
            h.run_steps(4);
        };
        run(&mut h, Start::New);
        let text = h.state().as_ref().unwrap().tabs.last().unwrap().quad.as_ref().unwrap().filed();
        let mut file: serde_json::Value = serde_json::from_str(&text).unwrap();
        let mut table: serde_json::Value = serde_json::from_str(file["table"].as_str().unwrap()).unwrap();
        let agent = serde_json::json!({"Agent": {"kind": "claude", "model": null, "effort": null}});
        table["seats"] = serde_json::json!([agent, agent, agent, agent]);
        table["moves"] = serde_json::json!(["d2d4"]);
        table["log"] = serde_json::json!([
            {
                "from": "Red", "after": 1, "kind": "Comment",
                "text": "I push d4 and develop.",
                "ideas": [
                    {"from": "d4", "to": "d6", "reply": false},
                    {"from": "e1", "to": "f3", "reply": false},
                    {"from": "b7", "to": "d7", "reply": true}
                ]
            },
            {
                "from": "Yellow", "after": 1, "kind": {"Told": ["Red"]},
                "text": "I'll counter on the g-file and watch your d4 pawn."
            },
            {
                "from": "Yellow", "after": 1, "kind": "Comment",
                "text": "",
                "ideas": [
                    {"from": "g13", "to": "g10", "reply": false, "aside": true},
                    {"from": "j14", "to": "i12", "reply": false, "aside": true},
                    {"from": "d4", "to": "f6", "reply": true, "aside": true}
                ]
            },
            {
                "from": "Green", "after": 1, "kind": {"Told": ["Yellow"]},
                "text": "Watch Blue's knight too."
            },
            {
                "from": "Green", "after": 1, "kind": "Comment",
                "text": "",
                "ideas": [
                    {"from": "n10", "to": "l9", "reply": false, "aside": true},
                    {"from": "a5", "to": "c6", "reply": true, "aside": true}
                ]
            }
        ]);
        file["table"] = table.to_string().into();
        run(&mut h, Start::Saved(file.to_string()));
        h.run_steps(4);
        if let Some(folder) = std::env::var_os("SHOTS") {
            h.render().unwrap().save(Path::new(&folder).join("quad-aside-arrows.png")).unwrap();
        }
        let ideas = h.state().as_ref().unwrap().tabs.last().unwrap().quad.as_ref().unwrap().table.ideas(1);
        assert_eq!(ideas.iter().filter(|(_, i)| !i.aside).count(), 3);
        assert_eq!(ideas.iter().filter(|(_, i)| i.aside).count(), 5);
    }

    #[test]
    fn left_sidebar_in_four_player_mode_can_be_expanded_and_is_kept() {
        let dir = tempfile::tempdir().unwrap();
        let mut h = window(dir.path().into());
        for label in ["+ New tab", "Four players"] {
            h.get_by_label(label).click();
            h.run_steps(4);
        }
        let width = |h: &Harness<'static, Option<Games>>| h.state().as_ref().unwrap().tabs[1].quad.as_ref().unwrap().chat_width();
        assert_eq!(width(&h), 270.0);
        // Drag the right edge of the left chat panel wider.
        let button = egui::PointerButton::Primary;
        let press = |pos, pressed| egui::Event::PointerButton { pos, button, pressed, modifiers: Default::default() };
        let start = egui::pos2(270.0, 300.0);
        let end = egui::pos2(420.0, 300.0);
        for event in [
            egui::Event::PointerMoved(start),
            press(start, true),
            egui::Event::PointerMoved(start.lerp(end, 0.5)),
            egui::Event::PointerMoved(end),
            press(end, false),
        ] {
            h.event(event);
            h.run_steps(2);
        }
        h.run_steps(3);
        let expanded = width(&h);
        assert!((expanded - 420.0).abs() <= 16.0, "expected ~420px, got {expanded}");
        if let Some(folder) = std::env::var_os("SHOTS") {
            h.render().unwrap().save(Path::new(&folder).join("quad-expanded-chat.png")).unwrap();
        }
        drop(h);
        let h = window(dir.path().into());
        assert_eq!(width(&h), expanded);
    }

    #[test]
    fn pronounced_squares_highlight_on_the_four_player_board() {
        use crate::quad::{Side, Square};
        let dir = tempfile::tempdir().unwrap();
        let mut h = window(dir.path().into());
        for label in ["+ New tab", "Four players"] {
            h.get_by_label(label).click();
            h.run_steps(4);
        }
        {
            let quad = h.state_mut().as_mut().unwrap().tabs[1].quad.as_mut().unwrap();
            for (sq, side) in [("g13", Side::Red), ("m10", Side::Blue), ("f7", Side::Yellow), ("d4", Side::Green)] {
                quad.flash_square(sq.parse::<Square>().unwrap(), side);
            }
        }
        let before = h.output().shapes.len();
        h.run_steps(2);
        assert!(h.output().shapes.len() > before);
        if let Some(folder) = std::env::var_os("SHOTS") {
            h.render().unwrap().save(Path::new(&folder).join("quad-pronounced.png")).unwrap();
        }
    }

    #[test]
    fn four_player_mode_switches_to_last_man_standing_and_persists() {
        use crate::quad::Mode;
        let dir = tempfile::tempdir().unwrap();
        let mut h = window(dir.path().into());
        for label in ["+ New tab", "Four players"] {
            h.get_by_label(label).click();
            h.run_steps(4);
        }
        assert_eq!(h.state().as_ref().unwrap().tabs[1].quad.as_ref().unwrap().table.mode(), Mode::Points);
        h.get_by_label("Last man standing").click();
        h.run_steps(4);
        assert_eq!(h.state().as_ref().unwrap().tabs[1].quad.as_ref().unwrap().table.mode(), Mode::LastManStanding);
        if let Some(folder) = std::env::var_os("SHOTS") {
            h.render().unwrap().save(Path::new(&folder).join("quad-lms.png")).unwrap();
        }
        drop(h);
        let h = window(dir.path().into());
        assert_eq!(h.state().as_ref().unwrap().tabs[1].quad.as_ref().unwrap().table.mode(), Mode::LastManStanding);
    }

    #[test]
    fn a_new_tab_can_be_chosen_with_keys() {
        let dir = tempfile::tempdir().unwrap();
        let mut h = window(dir.path().into());
        let mut press = |keys: &[Key]| {
            h.key_press_modifiers(Modifiers::COMMAND, Key::T);
            h.run_steps(3);
            if let Some(folder) = std::env::var_os("SHOTS") {
                h.render().unwrap().save(Path::new(&folder).join("new-tab.png")).unwrap();
            }
            for key in keys {
                h.key_press(*key);
                h.run_steps(3);
            }
            h.state().as_ref().unwrap().tabs.iter().map(|t| t.quad.is_some()).collect::<Vec<_>>()
        };
        assert_eq!(press(&[Key::Escape]), [false]);
        assert_eq!(press(&[Key::Num2]), [false, true]);
        assert_eq!(press(&[Key::Enter]), [false, true, false]);
        assert_eq!(press(&[Key::ArrowDown, Key::Enter]), [false, true, false, true]);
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
        for label in ["+ New tab", "Two players"] {
            h.get_by_label(label).click();
            h.run_steps(3);
        }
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
        for label in ["+ New tab", "Two players"] {
            h.get_by_label(label).click();
            h.run_steps(3);
        }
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
