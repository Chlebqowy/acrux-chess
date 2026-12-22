//! Saving games to files, and going through a game from a file move by move, with what was said and how the
//! moves were rated. The game on the board stays as it is.

use super::board::Notes;
use super::look;
use super::review::{bar, graph, keys, notes, steps};
use super::seats::avatar;
use super::speech::say_with;
use super::{ChessApp, backdrop, chat, side_panel, tiles};
use crate::game::color_name;
use crate::pgn::{self, By, Record};
use cozy_chess::Color;
use egui::{Align, Button, CentralPanel, Label, Layout, OpenUrl, Panel, RichText, ScrollArea, Ui};
use std::path::{Path, PathBuf};
use std::sync::mpsc;

/// Far more than a game with comments takes; collections of games can be huge.
const BIGGEST: u64 = 8 << 20;
const CHESS_COM: &str = "https://www.chess.com/analysis";

pub(super) enum Filed {
    Opened(Box<Record>),
    Failed(String),
}

pub(super) struct Files(mpsc::Sender<Filed>, mpsc::Receiver<Filed>);

impl Default for Files {
    fn default() -> Self {
        let (tx, rx) = mpsc::channel();
        Self(tx, rx)
    }
}

fn open(path: &Path) -> Result<Record, String> {
    let size = std::fs::metadata(path).map_err(|e| e.to_string())?.len();
    if size > BIGGEST {
        return Err("It is too big for a game".into());
    }
    // Old files aren't always UTF-8.
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    pgn::read(&String::from_utf8_lossy(&bytes))
}

/// With the usual ending, unless that would overwrite a file nobody was asked about.
fn with_ending(path: PathBuf) -> PathBuf {
    let full = path.with_extension("pgn");
    if path.extension().is_none() && !full.exists() { full } else { path }
}

impl ChessApp {
    /// The game as a file has it, with comments and as many ratings as there are.
    pub fn file(&self) -> String {
        pgn::write(&self.table, self.review.as_ref())
    }

    pub(super) fn file_menu(&mut self, ui: &mut Ui) {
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
            let (text, tx, ctx) = (self.file(), self.files.0.clone(), ui.ctx().clone());
            let plain = |name: &String| name.chars().filter(|c| c.is_alphanumeric() || " -.".contains(*c)).collect::<String>();
            let [white, black] = self.table.names().map(|n| plain(&n));
            std::thread::spawn(move || {
                let dialog = rfd::FileDialog::new().set_title("Save the game").add_filter("Chess games", &["pgn"]);
                let Some(path) = dialog.set_file_name(format!("{white} vs {black}.pgn")).save_file() else { return };
                if let Err(e) = crate::save::replace(&with_ending(path), &text) {
                    let _ = tx.send(Filed::Failed(format!("The game can't be saved: {e}")));
                    ctx.request_repaint();
                }
            });
            ui.close();
        }
        if ui.button("Open game…").on_hover_text("Go through a game from a PGN file, move by move").clicked() {
            let (tx, ctx) = (self.files.0.clone(), ui.ctx().clone());
            std::thread::spawn(move || {
                let dialog = rfd::FileDialog::new().set_title("Open a game").add_filter("Chess games", &["pgn"]);
                let Some(path) = dialog.pick_file() else { return };
                let _ = tx.send(match open(&path) {
                    Ok(record) => Filed::Opened(Box::new(record)),
                    Err(why) => Filed::Failed(format!("The game can't be opened: {why}")),
                });
                ctx.request_repaint();
            });
            ui.close();
        }
        ui.separator();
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

    pub(super) fn follow_files(&mut self) {
        while let Ok(filed) = self.files.1.try_recv() {
            match filed {
                Filed::Opened(record) => self.replay(*record),
                Filed::Failed(why) => self.message = Some(why),
            }
        }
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
        self.replayed = Some(record);
    }

    /// The game from a file that is shown.
    pub fn replayed(&self) -> Option<&Record> {
        self.replayed.as_ref()
    }

    pub(super) fn show_replay(&mut self, ui: &mut Ui) {
        let Some(mut record) = self.replayed.take() else { return };
        if self.chat_fullscreen && !record.remarks.is_empty() {
            CentralPanel::default().frame(backdrop()).show(ui, |ui| {
                conversation(ui, &record, &mut self.chat_fullscreen);
            });
            self.replayed = Some(record);
            return;
        }
        self.chat_fullscreen = false;
        keys(ui, &mut record.review);
        let shown = record.review.ply;
        let rated = record.is_rated();
        let known = record.review.evals.iter().any(Option::is_some);
        let mut open = true;

        side_panel("replay", ui, |ui| {
            ui.horizontal(|ui| {
                ui.heading("Saved game");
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
        if now != shown {
            self.read_remarks(&record, shown, now);
            ui.ctx().request_repaint();
        }
        if open {
            self.replayed = Some(record);
        } else {
            self.speech.stop();
            self.board.notes = Notes::default();
        }
    }

    /// Reads what belongs to a move aloud when someone steps to it, but not everything that is skipped.
    fn read_remarks(&mut self, record: &Record, before: usize, now: usize) {
        self.speech.stop();
        if now != before + 1 {
            return;
        }
        let voices = self.speech.heard(&[0, 1].map(|n| record.seats[n].player()));
        // What was said before the first move goes with it.
        for remark in record.remarks.iter().filter(|r| r.ply == now || (now == 1 && r.ply == 0)) {
            if let By::Player(side) | By::ToOpponent(side) = remark.by {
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
    for remark in record.remarks.iter().filter(|r| r.ply <= ply) {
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
