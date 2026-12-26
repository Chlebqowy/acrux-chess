//! The window: board on the left, players, moves and chat on the right.

use acrux::orbit::usage::UsageNotice;
use crate::game::Game;
use crate::player::{Seat, agent, engine};
use crate::review::Review;
use crate::save::{Keeper, Settings, state_dir};
use crate::table::Table;
use cozy_chess::Color;
use egui::containers::menu::MenuButton;
use egui::{Align, Button, CentralPanel, Context, Layout, Panel, RichText, Ui};
use std::path::PathBuf;
use std::sync::{Arc, mpsc};

mod art;
pub mod board;
mod chat;
mod effects;
mod end;
mod files;
mod install;
pub mod look;
mod motion;
mod note;
mod quad;
mod mafia;
mod replay;
mod review;
mod seats;
mod speech;
mod tabs;
pub use tabs::Games;
mod tiles;
mod usage;
pub mod workshop;

use board::BoardView;

/// Thinking time an engine starts with.
const MILLIS: u64 = 1000;

/// A side and the engine chosen for it.
type Picked = (Color, PathBuf);

pub struct ChessApp {
    pub table: Table,
    pub board: BoardView,
    engines: Vec<engine::Found>,
    /// Which agents' programs are installed, looked up once.
    agents: Vec<(acrux::orbit::backend::BackendKind, bool)>,
    draft: String,
    recipient: Option<Color>,
    chat_fullscreen: bool,
    note: note::Note,
    fen: String,
    message: Option<String>,
    pub review: Option<Review>,
    files: files::Files,
    /// Chosen in the "File" menu to start from; [`Games`] finds the tab for it.
    start: Option<Game>,
    /// The game for four, if this tab has one instead.
    mafia: Option<mafia::Table>,
    quad: Option<quad::Quad>,
    /// Asked for in the "File" menu; [`Games`] finds the tab for it too.
    start_quad: Option<quad::Start>,
    replayed: Option<crate::pgn::Record>,
    /// What is replayed is the game on the board.
    history: bool,
    /// It goes on by itself; since when nothing was read, in the window's time.
    playing: Option<f64>,
    /// The review fills the window; otherwise it only accompanies the game.
    reviewing: bool,
    /// Review the game while it is played.
    live: bool,
    /// Play illegal moves too, in games without a person.
    loose: bool,
    /// Show the players' ideas as arrows.
    arrows: bool,
    end: end::End,
    /// Where the unfinished game is kept. `None` in tests.
    keeper: Option<Keeper>,
    /// Where the settings are kept, likewise.
    settings: Option<(PathBuf, Settings)>,
    pub speech: speech::Speech,
    pub workshop: workshop::Workshop,
    /// Off in tests, which mustn't ask anyone's account.
    track_usage: bool,
    /// Usage warnings and how full the plan is.
    pub notices: Vec<(UsageNotice, f32)>,
    dismissed: Vec<String>,
    /// The playing styles as they are typed.
    styles: [String; 2],
    /// An engine picked in the file dialog, for this side.
    picked: (mpsc::Sender<Picked>, mpsc::Receiver<Picked>),
    install: install::Install,
}

impl ChessApp {
    /// A person against the first agent that is installed, else the first engine. Nothing runs
    /// before the first move.
    pub fn new(ctx: &Context) -> std::io::Result<Self> {
        let mut app = Self::initial(ctx)?;
        if let Some(folder) = state_dir() {
            app.keep_game(folder.join("game.json"));
            app.keep_settings(folder.join("settings.json"));
            app.keep_pieces(folder.join("fairy.json"));
        }
        Ok(app)
    }

    fn initial(ctx: &Context) -> std::io::Result<Self> {
        let engines = engine::discover();
        let agents: Vec<_> = agent::KINDS.into_iter().map(|k| (k, agent::installed(k))).collect();
        let opponent = agents
            .iter()
            .find(|(_, installed)| *installed)
            .map(|(kind, _)| Seat::agent(*kind))
            .or_else(|| engines.first().map(engine_seat))
            .unwrap_or(Seat::Human);
        let mut app = Self::with_players(ctx, Seat::Human, opponent, engines, agents)?;
        app.track_usage = true;
        app.table.load_models();
        Ok(app)
    }

    pub fn with_players(
        ctx: &Context,
        white: Seat,
        black: Seat,
        engines: Vec<engine::Found>,
        agents: Vec<(acrux::orbit::backend::BackendKind, bool)>,
    ) -> std::io::Result<Self> {
        look::install(ctx);
        let wake = ctx.clone();
        let mut table = Table::new(white, black, Arc::new(move || wake.request_repaint()))?;
        table.fallback = agents.iter().find(|(_, installed)| *installed).map(|(kind, _)| *kind);
        Ok(Self {
            table,
            board: BoardView::default(),
            engines,
            agents,
            draft: String::new(),
            recipient: None,
            chat_fullscreen: false,
            note: note::Note::default(),
            fen: String::new(),
            message: None,
            review: None,
            files: files::Files::default(),
            start: None,
            mafia: None,
            quad: None,
            start_quad: None,
            replayed: None,
            history: false,
            playing: None,
            reviewing: false,
            live: false,
            loose: false,
            arrows: true,
            end: end::End::default(),
            keeper: None,
            settings: None,
            speech: speech::Speech::default(),
            workshop: workshop::Workshop::default(),
            track_usage: false,
            notices: Vec::new(),
            dismissed: Vec::new(),
            styles: Default::default(),
            picked: mpsc::channel(),
            install: install::Install::default(),
        })
    }

    /// Uses the settings in this file, and saves changes there.
    pub fn keep_settings(&mut self, path: PathBuf) {
        let settings = Settings::load(&path);
        self.board.flipped = settings.flipped.unwrap_or(self.board.flipped);
        self.arrows = settings.arrows;
        self.live = settings.live;
        self.table.set_conversation(settings.commentary, settings.discussion);
        (self.board.knight, self.board.snap) = (settings.knight, settings.snap);
        (self.speech.speed, self.speech.volume) = (settings.speed, settings.volume);
        (self.speech.voices, self.speech.own) = (settings.voices, settings.own_voices);
        self.settings = Some((path, self.current_settings()));
    }

    fn default_flipped(&self) -> bool {
        *self.table.seat(Color::White) != Seat::Human && *self.table.seat(Color::Black) == Seat::Human
    }

    fn current_settings(&self) -> Settings {
        let (commentary, discussion) = self.table.conversation();
        Settings {
            commentary, discussion,
            knight: self.board.knight,
            snap: self.board.snap,
            flipped: (self.board.flipped != self.default_flipped()).then_some(self.board.flipped),
            arrows: self.arrows,
            live: self.live,
            voices: self.speech.voices.clone(),
            own_voices: self.speech.own.clone(),
            speed: self.speech.speed,
            volume: self.speech.volume,
        }
    }

    /// Saves them if they were changed, once a slider is let go.
    fn save_settings(&mut self, ctx: &Context) {
        let now = self.current_settings();
        let Some((path, saved)) = self.settings.as_mut().filter(|(_, saved)| *saved != now) else { return };
        if ctx.input(|i| i.pointer.any_down()) {
            return;
        }
        let result = now.save(path);
        *saved = now;
        if let Err(why) = result {
            self.message = Some(format!("The settings can't be saved: {why}"));
        }
    }

    fn arrow_menu(&mut self, ui: &mut Ui, size: egui::Vec2) {
        MenuButton::from_button(Button::new("Arrows").min_size(size)).ui(ui, |ui| {
            ui.label("A knight goes");
            for way in board::Knight::ALL {
                ui.radio_value(&mut self.board.knight, way, way.name());
            }
            ui.separator();
            if self.workshop.has_choices() && ui.button("Fairy pieces' ways…").on_hover_text("Choose which of several ways their arrows follow").clicked() {
                self.workshop.open_choices();
                ui.close();
            }
            ui.checkbox(&mut self.board.snap, "Snap to legal moves")
                .on_hover_text("An arrow you draw from a piece ends on the nearest square it can go to");
        });
    }

    /// Continues the game saved in this file, and saves the current one there from now on.
    pub fn keep_game(&mut self, path: PathBuf) {
        let mut keeper = Keeper::new(path);
        match keeper.restore(&mut self.table) {
            Ok(true) => {
                self.loose = self.table.unchecked();
                self.styles = Color::ALL.map(|c| self.table.style(c).to_owned());
                // One that was picked by hand.
                for side in Color::ALL {
                    if let Seat::Engine { name, path, .. } = self.table.seat(side)
                        && !self.engines.iter().any(|e| e.path == *path)
                    {
                        self.engines.push(engine::Found { name: name.clone(), path: path.clone() });
                    }
                }
                // A person who has Black sits at the bottom.
                self.board.flipped = self.default_flipped();
            }
            Ok(false) => {}
            Err(why) => self.message = Some(why),
        }
        self.keeper = Some(keeper);
    }

    fn status(&self, ui: &mut Ui) {
        let game = &self.table.game;
        if let Some(outcome) = game.outcome() {
            ui.label(RichText::new(format!("{}  {}", outcome.text(), outcome.score())).heading().strong());
            return;
        }
        let side = crate::game::color_name(game.turn());
        let check = if game.in_check() { ", in check" } else { "" };
        let paused = if self.table.paused && self.table.busy().is_none() { "  (paused)" } else { "" };
        ui.label(RichText::new(format!("{side} to move{check}{paused}")).heading());
    }

    fn controls(&mut self, ui: &mut Ui) {
        let gap = ui.spacing().item_spacing.x;
        let full = ui.available_width();
        let size = |columns: f32| egui::vec2((full - gap * (columns - 1.0)) / columns, 30.0);
        ui.horizontal(|ui| {
            let size = size(4.0);
            if ui.add_sized(size, Button::new("New game")).clicked() {
                self.restart(Game::default());
            }
            let moved = !self.table.game.moves().is_empty() || self.table.game.outcome().is_some();
            if ui.add_enabled(moved, Button::new("Take back").min_size(size)).clicked() {
                self.table.undo();
                self.speech.stop();
                self.board.clear();
            }
            let running = self.table.game.outcome().is_none();
            if self.table.has_human() {
                if ui.add_enabled(running && moved, Button::new("Resign").min_size(size)).clicked() {
                    self.table.resign_human();
                }
            } else {
                let on = running && !self.table.paused && !self.table.stepping;
                if ui.add_enabled(on, Button::new("Pause").min_size(size)).clicked() {
                    self.table.paused = true;
                }
            }
            self.review_button(ui, size);
        });
        ui.horizontal(|ui| {
            let size = size(5.0);
            if ui.add_sized(size, Button::new("Flip")).clicked() {
                self.board.flipped = !self.board.flipped;
            }
            self.arrow_menu(ui, size);
            self.speech_menu(ui, size);
            MenuButton::from_button(Button::new("Game").min_size(size)).ui(ui, |ui| {
                self.file_menu(ui);
                if ui.button("Copy PGN").clicked() {
                    ui.ctx().copy_text(self.table.pgn());
                    ui.close();
                }
                if ui.button("Copy FEN").clicked() {
                    ui.ctx().copy_text(self.table.game.fen());
                    ui.close();
                }
                self.setup_menu(ui);
                ui.separator();
                ui.label("Start from a FEN");
                ui.add(egui::TextEdit::singleline(&mut self.fen).desired_width(320.0));
                if ui.button("Start").clicked() {
                    match self.workshop.library.start(&self.fen) {
                        Ok(game) => {
                            self.restart(game);
                            self.fen.clear();
                        }
                        Err(why) => self.message = Some(why),
                    }
                    ui.close();
                }
            });
            if ui.add_sized(size, Button::new("Pieces")).on_hover_text("Draw your own pieces and set up positions").clicked() {
                self.workshop.open = true;
            }
        });
    }

    /// Nobody at the board can make the first move, so this has to be hard to miss.
    fn start_button(&mut self, ui: &mut Ui) {
        let busy = self.table.busy().is_some();
        if self.table.has_human()
            || self.table.game.outcome().is_some()
            || self.table.trouble().is_some()
            || !(self.table.stepping || self.table.waiting())
        {
            return;
        }
        let label = if busy {
            "Thinking…"
        } else if self.table.game.moves().is_empty() {
            "Start the game"
        } else if self.table.stepping {
            "Next move"
        } else {
            "Continue the game"
        };
        let size = egui::vec2(ui.available_width(), 38.0);
        let button = look::main_button(label);
        // It stays in place while a move is awaited, so that it can be clicked again and again.
        let clicked = ui.add_enabled_ui(self.table.waiting(), |ui| ui.add_sized(size, button)).inner.on_hover_text("Space or right arrow key. With Shift, its comments aren't read aloud").clicked();
        let key = !ui.ctx().egui_wants_keyboard_input() && ui.input(|i| i.key_pressed(egui::Key::ArrowRight) || i.key_pressed(egui::Key::Space));
        if clicked || (key && self.table.waiting()) {
            self.speech.stop();
            self.table.hold = false;
            let next = self.table.game.moves().len() + 1;
            if ui.input(|i| i.modifiers.shift) {
                self.speech.muted.insert(next);
            } else {
                self.speech.muted.remove(&next);
            }
            self.table.advance();
            ui.ctx().request_repaint();
        }
    }

    fn options(&mut self, ui: &mut Ui) {
        let alone = !self.table.has_human();
        ui.horizontal_wrapped(|ui| {
            if alone {
                look::chip(ui, &mut self.table.stepping, "Move by move").on_hover_text("Every move waits for you");
            }
            ui.add_enabled_ui(self.reviewer().is_some(), |ui| {
                look::chip(ui, &mut self.live, "Live review")
                    .on_hover_text(if alone {
                        "An engine judges each move as it is played"
                    } else {
                        "An engine judges each move as it is played. You also see who stands better, which is a help"
                    })
                    .on_disabled_hover_text("Needs a UCI engine");
            });
            if Color::ALL.into_iter().any(|side| matches!(self.table.seat(side), Seat::Agent { .. })) {
                let mut enabled = self.table.second_pass();
                if look::chip(ui, &mut enabled, "Second pass")
                    .on_hover_text("Agents check the resulting board before committing. Uses an extra request per move.")
                    .changed()
                {
                    self.table.set_second_pass(enabled);
                }
            }
            // The rest is for games without a person.
            if !alone {
                return;
            }
            look::chip(ui, &mut self.arrows, "Idea arrows").on_hover_text("Solid: what the players are aiming at. Dashed: what they expect from the opponent.");
            let loose = look::chip(ui, &mut self.loose, "Allow illegal moves").on_hover_text(
                "Moves aren't checked: a piece goes wherever the player says. Losing the king ends the game.",
            );
            if loose.changed() {
                self.table.set_unchecked(self.loose);
            }
        });
    }

    fn restart(&mut self, game: Game) {
        self.table.new_game(game);
        self.speech.stop();
        self.speech.muted.clear();
        self.board.clear();
        self.message = None;
        // Two machines wait for a go, since agents cost usage.
        self.table.paused = !self.table.has_human();
    }

    fn moves(&mut self, ui: &mut Ui) {
        let last = self.table.game.moves().len();
        if last > 0 {
            ui.horizontal(|ui| {
                ui.weak("Moves");
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.button("History").on_hover_text("Go back through the game with what was said up to each move").clicked() {
                        self.open_history(last);
                    }
                });
            });
        }
        let game = &self.table.game;
        let clicked = tiles::moves(ui, game, self.review.as_ref(), game.moves().len(), 118.0);
        match (clicked, &mut self.review) {
            (Some(ply), Some(review)) => {
                review.ply = ply;
                self.reviewing = true;
            }
            (Some(ply), None) => self.open_history(ply),
            _ => {}
        }
    }

    fn problems(&mut self, ui: &mut Ui) {
        if let Some(why) = self.table.trouble().map(str::to_owned) {
            ui.colored_label(ui.visuals().error_fg_color, why);
            if ui.button("Try again").clicked() {
                self.table.retry();
            }
        }
        if let Some(why) = self.speech.trouble() {
            ui.colored_label(ui.visuals().warn_fg_color, why);
        }
        if let Some(message) = &self.message {
            ui.colored_label(ui.visuals().warn_fg_color, message);
        }
    }
}

/// What surrounds the board.
fn backdrop() -> egui::Frame {
    egui::Frame::new().fill(look::PANEL).inner_margin(egui::Margin::same(8))
}

/// Its contents can't move it: a row that is too wide would otherwise push everything to the left.
fn side_panel(id: &'static str, ui: &mut Ui, contents: impl FnOnce(&mut Ui)) {
    let frame = egui::Frame::new().fill(look::PANEL).inner_margin(egui::Margin::same(14));
    Panel::right(id).exact_size(400.0).resizable(false).show_separator_line(false).frame(frame).show(ui, |ui| {
        let space = ui.max_rect();
        contents(&mut ui.new_child(egui::UiBuilder::new().max_rect(space)));
        ui.expand_to_include_rect(space);
    });
}

fn engine_seat(found: &engine::Found) -> Seat {
    Seat::Engine { name: found.name.clone(), path: found.path.clone(), millis: MILLIS, elo: None }
}

impl eframe::App for ChessApp {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        self.show(ui);
    }
}

impl ChessApp {
    pub fn show(&mut self, ui: &mut Ui) {
        let room = ui.available_rect_before_wrap();
        self.note.keys(ui);
        self.draw(ui);
        self.note.show(ui, room);
        if let Some(Err(why)) = self.keeper.as_mut().map(|k| k.keep(&self.table)) {
            self.message = Some(why);
        }
        self.workshop.keep(ui);
        self.save_settings(ui.ctx());
    }

    fn draw(&mut self, ui: &mut Ui) {
        while let Ok((side, path)) = self.picked.1.try_recv() {
            let found = engine::Found { name: engine::name_of(&path), path };
            self.seat_player(side, engine_seat(&found));
            self.add_engine(found);
        }
        self.follow_install();
        self.follow_files();
        if self.track_usage {
            self.watch_usage();
        }
        self.read_aloud();
        self.table.tick();
        self.table.game.restyle(&self.workshop.library.pieces);
        self.follow_end(ui.ctx());
        self.follow_review(ui.ctx());
        if self.replayed.is_some() {
            self.show_replay(ui);
            return;
        }
        if self.reviewing {
            self.show_review(ui);
            return;
        }

        if self.workshop.open {
            self.show_workshop(ui);
            return;
        }

        if let Some(mut quad) = self.quad.take() {
            quad.show(ui, self);
            self.quad = Some(quad);
            return;
        }

        if self.chat_fullscreen && self.has_chat() {
            CentralPanel::default().frame(backdrop()).show(ui, |ui| self.chat(ui));
            return;
        }
        self.chat_fullscreen = false;
        side_panel("side", ui, |ui| {
            self.status(ui);
            let near = if self.board.flipped { Color::Black } else { Color::White };
            self.seat_card(ui, !near);
            self.seat_card(ui, near);
            self.usage_warning(ui);
            self.controls(ui);
            self.options(ui);
            self.start_button(ui);
            self.problems(ui);
            ui.add_space(4.0);
            self.moves(ui);
            ui.add_space(4.0);
            ui.with_layout(Layout::top_down(Align::Min), |ui| self.chat(ui));
        });
        self.board.notes = board::Notes::default();
        self.show_live(ui);
        self.show_ideas(self.table.game.moves().len());
        CentralPanel::default().frame(backdrop()).show(ui, |ui| {
            if let Some(mv) = self.board.show(ui, &self.table.game, self.table.human_to_move()) {
                self.message = self.table.play_human(&mv).err();
                // The opponent is asked in the next frame.
                ui.ctx().request_repaint();
            }
            self.show_end(ui);
        });
    }
}
