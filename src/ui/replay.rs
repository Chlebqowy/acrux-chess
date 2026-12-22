//! Games as files, and going through a game from a file move by move, with what was said and how the
//! moves were rated. The game on the board stays as it is.

use super::board::Notes;
use super::files::Filed;
use super::look;
use super::review::{bar, graph, keys, notes, steps};
use super::seats::avatar;
use super::speech::{is_interesting, say_with};
use super::{ChessApp, backdrop, chat, side_panel, tiles};
use crate::game::color_name;
use crate::pgn::{self, By, Record};
use crate::player::Seat;
use crate::table::Commentary;
use cozy_chess::Color;
use egui::{Align, Button, CentralPanel, Label, Layout, OpenUrl, Panel, RichText, ScrollArea, Ui};

/// Between moves that go on by themselves, in seconds.
const PAUSE: f64 = 1.0;
const CHESS_COM: &str = "https://www.chess.com/analysis";

impl ChessApp {
    /// The game as a file has it, with comments and as many ratings as there are.
    pub fn file(&self) -> String {
        pgn::write(&self.table, self.review.as_ref())
    }

    pub(super) fn save_game_button(&mut self, ui: &mut Ui) {
        let moved = !self.table.game.moves().is_empty();
        let count = self.table.game.moves().len();
        let rated = self.review.as_ref().filter(|r| r.is_of(&self.table.game)).map_or(0, |r| r.judged.iter().flatten().count());
        let ratings = match rated {
            0 => "It has no ratings yet: review the game first, or switch on the live review".to_owned(),
            n if n < count => format!("{n} of {count} moves are rated so far"),
            _ => "With all ratings".to_owned(),
        };
        let save = ui.add_enabled(moved, Button::new("Save game…"));
        if save.on_hover_text(format!("As a PGN file with everything the players said. {ratings}")).clicked() {
            let plain = |name: &String| name.chars().filter(|c| c.is_alphanumeric() || " -.".contains(*c)).collect::<String>();
            let [white, black] = self.table.names().map(|n| plain(&n));
            let dialog = rfd::FileDialog::new().set_title("Save the game").add_filter("Chess games", &["pgn"]);
            self.files.save(ui.ctx(), dialog.set_file_name(format!("{white} vs {black}.pgn")), "The game", "pgn", self.file());
            ui.close();
        }
    }

    pub(super) fn open_game_button(&mut self, ui: &mut Ui) {
        if ui.button("Open game…").on_hover_text("Go through a game from a PGN file, move by move").clicked() {
            let dialog = rfd::FileDialog::new().set_title("Open a game").add_filter("Chess games", &["pgn"]);
            self.files.open(ui.ctx(), dialog, "The game", |text| pgn::read(text).map(|record| Filed::Opened(Box::new(record))));
            ui.close();
        }
    }

    pub(super) fn file_menu(&mut self, ui: &mut Ui) {
        self.save_game_button(ui);
        self.open_game_button(ui);
        ui.separator();
        let moved = !self.table.game.moves().is_empty();
        let button = ui.add_enabled(moved, Button::new("Analyse on chess.com"));
        if button.on_hover_text("Copies the moves and opens chess.com's analysis board. Load the PGN there by pasting").clicked() {
            self.analyse_elsewhere(ui);
            ui.close();
        }
    }

    fn analyse_elsewhere(&mut self, ui: &Ui) {
        let Some((left_out, game)) = pgn::plain(&self.table.game) else {
            self.message = Some("chess.com can't analyse this position: it isn't one of ordinary chess".into());
            return;
        };
        let [white, black] = self.table.names();
        ui.ctx().copy_text(game.pgn(&white, &black));
        ui.ctx().open_url(OpenUrl::new_tab(CHESS_COM));
        let from = match left_out {
            0 => "The game is copied".to_owned(),
            n => format!(
                "Copied from after {} on: chess.com knows no illegal moves or fairy pieces",
                super::review::numbered_in(&self.table.game, n)
            ),
        };
        self.message = Some(format!("{from}. Paste it under \"Load PGN\" on chess.com."));
    }

    /// Shows a game from its start.
    pub fn replay(&mut self, mut record: Record) {
        self.chat_fullscreen = false;
        // Pieces that are one's own look like it.
        record.game.restyle(&self.workshop.library.pieces);
        for position in &mut record.review.positions {
            position.restyle(&self.workshop.library.pieces);
        }
        // Machines don't play on behind it.
        if !self.table.has_human() {
            self.table.paused = true;
        }
        self.speech.stop();
        self.board.clear();
        self.message = None;
        self.history = false;
        self.playing = None;
        self.replayed = Some(record);
    }

    /// Goes through the game on the board, beginning after `ply` moves. It stays as it is.
    pub(super) fn open_history(&mut self, ply: usize) {
        let last = self.table.game.moves().len();
        match pgn::record(&self.table, self.review.as_ref()) {
            Ok(mut record) => {
                record.review.ply = ply.min(last);
                // The end was read when it was played.
                let read = ply < last;
                self.replay(record);
                self.history = true;
                if let Some(record) = self.replayed.take() {
                    if read {
                        self.read_remarks(&record);
                    }
                    self.replayed = Some(record);
                }
            }
            Err(why) => self.message = Some(format!("The history can't be shown: {why}")),
        }
    }

    /// Ratings can still be coming in while one looks back.
    fn follow_ratings(&self, record: &mut Record) {
        let Some(review) = self.review.as_ref().filter(|r| self.history && r.positions.len() == record.review.positions.len()) else { return };
        let count = |r: &crate::review::Review| (r.judged.iter().flatten().count(), r.evals.iter().flatten().count());
        if count(review) != count(&record.review) && review.is_of(&record.game) {
            (record.review.judged, record.review.evals) = (review.judged.clone(), review.evals.clone());
        }
    }

    /// Goes on to the next move once everything about this one has been read.
    fn play_on(&mut self, ui: &Ui, record: &mut Record) {
        let Some(since) = self.playing else { return };
        let now = ui.input(|i| i.time);
        if self.speech.open() > 0 {
            self.playing = Some(now);
        } else if record.review.ply + 1 >= record.review.positions.len() {
            self.playing = None;
        } else if now - since >= PAUSE {
            record.review.ply += 1;
            self.playing = Some(now);
        }
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
    }

    /// The game from a file that is shown.
    pub fn replayed(&self) -> Option<&Record> {
        self.replayed.as_ref()
    }

    pub(super) fn show_replay(&mut self, ui: &mut Ui) {
        let Some(mut record) = self.replayed.take() else { return };
        self.follow_ratings(&mut record);
        let before = record.review.ply;
        keys(ui, &mut record.review);
        self.play_on(ui, &mut record);
        if self.chat_fullscreen && !record.remarks.is_empty() {
            CentralPanel::default().frame(backdrop()).show(ui, |ui| {
                conversation(ui, &record, &mut self.chat_fullscreen);
            });
            if record.review.ply != before {
                self.read_remarks(&record);
            }
            self.replayed = Some(record);
            return;
        }
        self.chat_fullscreen = false;
        let shown = record.review.ply;
        let rated = record.is_rated();
        let known = record.review.evals.iter().any(Option::is_some);
        let (mut open, mut play) = (true, false);

        side_panel("replay", ui, |ui| {
            ui.horizontal(|ui| {
                ui.heading(if self.history { "History" } else { "Saved game" });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    open = !ui.button("Close").clicked();
                    if ui.button("Flip").clicked() {
                        self.board.flipped = !self.board.flipped;
                    }
                });
            });
            let near = if self.board.flipped { Color::Black } else { Color::White };
            look::card().show(ui, |ui| {
                for side in [!near, near] {
                    ui.horizontal(|ui| {
                        avatar(ui, &record.seats[side as usize], side, 26.0);
                        ui.add(Label::new(RichText::new(&record.names[side as usize]).font(look::semibold(13.5))).truncate());
                    });
                }
            });
            if !record.ending.is_empty() {
                ui.add(Label::new(&record.ending).truncate());
            }
            if rated || known {
                tiles::banner(ui, &record.review, shown, 58.0);
            }
            if known {
                graph(ui, &mut record.review, 64.0);
            }
            steps(ui, &mut record.review);
            ui.horizontal(|ui| {
                let label = if self.playing.is_some() { "Pause" } else { "Play" };
                if ui.button(label).on_hover_text("Goes on by itself and waits for what is read aloud").clicked() {
                    if self.playing.take().is_some() {
                        self.speech.stop();
                    } else {
                        if record.review.ply + 1 >= record.review.positions.len() {
                            record.review.ply = 0;
                        }
                        self.playing = Some(ui.input(|i| i.time));
                        play = true;
                    }
                }
                self.speech_chip(ui);
            });
            let said = !record.remarks.is_empty();
            let height = if said { 118.0 } else { ui.available_height() };
            if let Some(ply) = tiles::moves(ui, &record.game, Some(&record.review), shown, height).filter(|_| record.review.ply == shown) {
                record.review.ply = ply;
            }
            if said {
                ui.add_space(4.0);
                conversation(ui, &record, &mut self.chat_fullscreen);
            }
        });

        if known {
            let eval = record.review.evals[shown].as_ref().map(|e| (e.chance, e.text.clone()));
            Panel::left("replay-eval").exact_size(56.0).resizable(false).show_separator_line(false).frame(backdrop()).show(ui, |ui| {
                bar(ui, eval, self.board.flipped);
            });
        }
        CentralPanel::default().frame(backdrop()).show(ui, |ui| {
            self.board.notes = notes(&record.review, shown);
            if self.arrows && self.board.notes.better.is_none() {
                self.board.notes.ideas = record.ideas(shown);
            }
            self.board.show(ui, &record.review.positions[shown], false);
        });
        let now = record.review.ply;
        if now != before || play {
            self.read_remarks(&record);
            ui.ctx().request_repaint();
        }
        if open {
            self.replayed = Some(record);
        } else {
            self.speech.stop();
            self.history = false;
            self.playing = None;
            self.board.notes = Notes::default();
        }
    }

    /// Reads what belongs to the move that is shown, but not what was skipped on the way there.
    fn read_remarks(&mut self, record: &Record) {
        self.speech.stop();
        let now = record.review.ply;
        // With a person it is a chat; and where the players choose what to comment on, they have chosen.
        let choose = self.speech.interesting && !record.seats.contains(&Seat::Human)
            && !(self.history && self.table.conversation().0 != Commentary::All);
        let quiet = choose && !is_interesting(&record.game, now, Some(&record.review));
        let voices = self.speech.heard(&[0, 1].map(|n| record.seats[n].player()));
        // What was said before the first move goes with it.
        for remark in record.remarks.iter().filter(|r| now > 0 && (r.ply == now || (now == 1 && r.ply == 0))) {
            if quiet && matches!(remark.by, By::Player(_)) {
                continue;
            }
            if let By::Player(side) | By::ToOpponent(side) = remark.by
                && record.seats[side as usize] != Seat::Human
            {
                say_with(&self.speech, &remark.text, record.game.start().kinds(), &voices[side as usize]);
            }
        }
    }
}

fn conversation(ui: &mut Ui, record: &Record, fullscreen: &mut bool) {
    chat::heading(ui, "What was said", fullscreen);
    ScrollArea::vertical().id_salt("remarks").auto_shrink([false, false]).stick_to_bottom(true)
        .show(ui, |ui| remarks(ui, record, record.review.ply));
}

/// Everything up to this move.
fn remarks(ui: &mut Ui, record: &Record, ply: usize) {
    for remark in record.remarks.iter().filter(|r| r.ply <= ply && !r.text.is_empty()) {
        let mv = remark.ply.checked_sub(1).map(|n| record.game.moves()[n].shown.as_str());
        let bubble = |ui: &mut Ui, side: Color, about: Option<&str>| {
            chat::bubble(ui, &record.seats[side as usize], &record.names[side as usize], side, about, RichText::new(&remark.text));
        };
        match remark.by {
            By::Player(side) => bubble(ui, side, mv),
            By::ToOpponent(side) => bubble(ui, side, Some(&format!("to {}", color_name(!side)))),
            By::HostTo(to) => chat::direct(ui, to, &remark.text),
            By::Host => chat::own(ui, RichText::new(&remark.text)),
            By::Referee(side) => {
                let text = format!("{}: {}", record.names[side as usize], remark.text);
                ui.label(RichText::new(text).small().color(ui.visuals().warn_fg_color));
            }
            By::Nobody => {
                let about = mv.map_or(String::new(), |m| format!("{m}: "));
                ui.label(format!("{about}{}", remark.text));
            }
        }
    }
}
