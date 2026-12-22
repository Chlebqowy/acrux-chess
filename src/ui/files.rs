//! The "File" menu beside the tabs: positions to start from, fairy pieces and games, from files and into them.

use super::ChessApp;
use super::board::Notes;
use crate::game::Game;
use crate::library::{Library, read_position, write_position};
use crate::pgn::Record;
use egui::{Button, Context, Ui};
use std::path::{Path, PathBuf};
use std::sync::mpsc;

/// Far more than a game with comments takes; collections of games can be huge.
const BIGGEST: u64 = 8 << 20;

pub(super) enum Filed {
    Opened(Box<Record>),
    Position(String),
    Pieces(Library),
    Failed(String),
}

/// What the file dialogs came to. They run beside the window, which goes on meanwhile.
pub(super) struct Files(mpsc::Sender<Filed>, mpsc::Receiver<Filed>);

impl Default for Files {
    fn default() -> Self {
        let (tx, rx) = mpsc::channel();
        Self(tx, rx)
    }
}

impl Files {
    pub(super) fn next(&self) -> Option<Filed> {
        self.1.try_recv().ok()
    }

    /// `what` is for the sentence that says it didn't work.
    pub(super) fn open(
        &self,
        ctx: &Context,
        dialog: rfd::FileDialog,
        what: &'static str,
        read: impl FnOnce(&str) -> Result<Filed, String> + Send + 'static,
    ) {
        let (tx, ctx) = (self.0.clone(), ctx.clone());
        std::thread::spawn(move || {
            let Some(path) = dialog.pick_file() else { return };
            let filed = text_of(&path).and_then(|text| read(&text));
            let _ = tx.send(filed.unwrap_or_else(|why| Filed::Failed(format!("{what} can't be opened: {why}"))));
            ctx.request_repaint();
        });
    }

    pub(super) fn save(&self, ctx: &Context, dialog: rfd::FileDialog, what: &'static str, ending: &'static str, text: String) {
        let (tx, ctx) = (self.0.clone(), ctx.clone());
        std::thread::spawn(move || {
            let Some(path) = dialog.save_file() else { return };
            if let Err(e) = crate::save::replace(&with_ending(path, ending), &text) {
                let _ = tx.send(Filed::Failed(format!("{what} can't be saved: {e}")));
                ctx.request_repaint();
            }
        });
    }
}

fn text_of(path: &Path) -> Result<String, String> {
    let size = std::fs::metadata(path).map_err(|e| e.to_string())?.len();
    if size > BIGGEST {
        return Err("It is too big".into());
    }
    // Old files aren't always UTF-8.
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

/// With the usual ending, unless that would overwrite a file nobody was asked about.
fn with_ending(path: PathBuf, ending: &str) -> PathBuf {
    let full = path.with_extension(ending);
    if path.extension().is_none() && !full.exists() { full } else { path }
}

impl ChessApp {
    pub(super) fn file_items(&mut self, ui: &mut Ui) {
        if ui.button("Load position…").on_hover_text("Start a game from a FEN file").clicked() {
            let dialog = rfd::FileDialog::new().set_title("Load a position").add_filter("Positions", &["fen", "txt"]);
            self.files.open(ui.ctx(), dialog, "The position", |text| Ok(Filed::Position(text.to_owned())));
            ui.close();
        }
        let some = !self.workshop.library.setups.is_empty();
        ui.add_enabled_ui(some, |ui| {
            ui.menu_button("Start from set-up", |ui| {
                let clicked = self.workshop.library.setups.iter().find(|s| ui.button(&s.name).clicked()).map(|s| s.fen.clone());
                if let Some(fen) = clicked {
                    self.request_start(self.workshop.library.start(&fen));
                    ui.close();
                }
            });
        });
        if ui.button("Load fairy pieces…").on_hover_text("Adds the pieces and set-ups in a file to yours").clicked() {
            let dialog = rfd::FileDialog::new().set_title("Load fairy pieces").add_filter("Fairy pieces", &["json"]);
            self.files.open(ui.ctx(), dialog, "The pieces", |text| Library::read(text).map(Filed::Pieces));
            ui.close();
        }
        self.open_game_button(ui);
        ui.separator();
        let position = self.shown_position();
        let save = ui.add_enabled(position.is_ok(), Button::new("Save position…"));
        let save = save.on_hover_text("The position on the board, as a FEN file");
        let save = save.on_disabled_hover_text(position.as_ref().err().cloned().unwrap_or_default());
        if let Ok(game) = position
            && save.clicked()
        {
            let dialog = rfd::FileDialog::new().set_title("Save the position").add_filter("Positions", &["fen"]);
            self.files.save(ui.ctx(), dialog.set_file_name("position.fen"), "The position", "fen", write_position(&game));
            ui.close();
        }
        let library = &self.workshop.library;
        let save = ui.add_enabled(!library.pieces.is_empty(), Button::new("Save fairy pieces…"));
        let save = save.on_hover_text("All your pieces and set-ups in one file, without pictures of your own");
        if save.on_disabled_hover_text("You have no pieces yet").clicked() {
            let dialog = rfd::FileDialog::new().set_title("Save fairy pieces").add_filter("Fairy pieces", &["json"]);
            self.files.save(ui.ctx(), dialog.set_file_name("fairy pieces.json"), "The pieces", "json", library.write());
            ui.close();
        }
        ui.add_enabled_ui(self.replayed.is_none() || self.history, |ui| self.save_game_button(ui));
    }

    /// The one that can be seen: of the game, of a review or a saved game, or the one being set up.
    fn shown_position(&self) -> Result<Game, String> {
        if let Some(record) = &self.replayed {
            return Ok(record.review.positions[record.review.ply].clone());
        }
        if let Some(review) = self.review.as_ref().filter(|_| self.reviewing) {
            return Ok(review.positions[review.ply].clone());
        }
        self.workshop.drafted().unwrap_or_else(|| Ok(self.table.game.clone()))
    }

    fn request_start(&mut self, game: Result<Game, String>) {
        match game {
            Ok(game) => self.start = Some(game),
            Err(why) => self.message = Some(why),
        }
    }

    pub(super) fn follow_files(&mut self) {
        while let Some(filed) = self.files.next() {
            match filed {
                Filed::Opened(record) => self.replay(*record),
                Filed::Position(text) => self.request_start(read_position(&text, &self.workshop.library.pieces)),
                Filed::Pieces(library) => self.take_pieces(library),
                Filed::Failed(why) => self.message = Some(why),
            }
        }
    }

    /// Adds them to one's own and shows them.
    fn take_pieces(&mut self, library: Library) {
        match self.workshop.library.merge(library) {
            Ok(added) => {
                self.uncover();
                self.message = None;
                self.workshop.show_added(added);
            }
            Err(why) => self.message = Some(format!("The pieces can't be added: {why}")),
        }
    }

    /// Whether something else is shown in place of the game and its messages.
    pub(super) fn is_covered(&self) -> bool {
        self.replayed.is_some() || self.reviewing || self.workshop.open
    }

    fn uncover(&mut self) {
        self.replayed = None;
        self.history = false;
        self.playing = None;
        self.reviewing = false;
        self.workshop.open = false;
        self.chat_fullscreen = false;
        self.speech.stop();
        self.board.notes = Notes::default();
    }

    /// Whether another start would lose nothing.
    pub(super) fn is_fresh(&self) -> bool {
        self.table.game.moves().is_empty() && self.table.game.outcome().is_none() && self.table.log().is_empty()
    }

    pub(super) fn start_from(&mut self, game: Game) {
        self.uncover();
        self.restart(game);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_ending_is_added_but_overwrites_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let bare = dir.path().join("a");
        assert_eq!(with_ending(bare.clone(), "fen"), dir.path().join("a.fen"));
        std::fs::write(dir.path().join("a.fen"), "x").unwrap();
        assert_eq!(with_ending(bare.clone(), "fen"), bare);
        assert_eq!(with_ending(dir.path().join("b.txt"), "fen"), dir.path().join("b.txt"));
    }
}
