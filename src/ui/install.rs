//! The button that installs Fairy-Stockfish. Nothing is downloaded before it is clicked.

use super::ChessApp;
use crate::game::Skill;
use crate::player::{engine, install};
use egui::{Button, Ui};
use std::path::PathBuf;
use std::sync::mpsc;

#[derive(Default)]
pub enum Install {
    #[default]
    Idle,
    Running(mpsc::Receiver<Result<PathBuf, String>>),
    Failed(String),
}

impl ChessApp {
    /// Nothing if there is one already.
    pub(super) fn install_button(&mut self, ui: &mut Ui) {
        if self.engines.iter().any(|e| engine::skill(&e.path) == Skill::Fairy) {
            return;
        }
        if matches!(self.install, Install::Running(_)) {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.weak("Installing Fairy-Stockfish");
            });
            return;
        }
        let button = ui.add_enabled(install::build().is_some(), Button::new("Install Fairy-Stockfish"));
        let button = button
            .on_hover_text(
                "A strong engine that can play with fairy pieces and rate their moves. Downloads 2.3 MB from the \
                 project's releases on GitHub (free software, GPL-3.0)",
            )
            .on_disabled_hover_text("The project has no build for this computer. You can add one of your own as a UCI engine");
        if button.clicked() {
            let (tx, rx) = mpsc::channel();
            let ctx = ui.ctx().clone();
            std::thread::spawn(move || {
                let _ = tx.send(install::install().map_err(|e| format!("{e:#}")));
                ctx.request_repaint();
            });
            self.install = Install::Running(rx);
        }
        if let Install::Failed(why) = &self.install {
            ui.colored_label(ui.visuals().warn_fg_color, why);
        }
    }

    pub(super) fn follow_install(&mut self) {
        let Install::Running(rx) = &self.install else { return };
        match rx.try_recv() {
            Ok(Ok(path)) => {
                self.install = Install::Idle;
                self.add_engine(engine::Found { name: engine::name_of(&path), path });
                // A review by a weaker engine starts again, unless someone is reading it.
                if !self.reviewing {
                    self.review = None;
                }
            }
            Ok(Err(why)) => self.install = Install::Failed(why),
            Err(mpsc::TryRecvError::Empty) => {}
            Err(mpsc::TryRecvError::Disconnected) => self.install = Install::Failed("The installation stopped".into()),
        }
    }

    /// Before the built-in one, which stays last.
    pub(super) fn add_engine(&mut self, found: engine::Found) {
        if !self.engines.contains(&found) {
            let end = self.engines.iter().position(|e| engine::skill(&e.path) == Skill::Any).unwrap_or(self.engines.len());
            self.engines.insert(end, found);
        }
    }
}
