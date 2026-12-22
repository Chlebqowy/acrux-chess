//! Setting up a position to start from.

use super::super::ChessApp;
use super::super::art::paint_piece;
use super::super::look;
use super::{Tab, Workshop, checkered, heading, piece_button};
use crate::game::position::Rights;
use crate::game::{Board, Game, Kinds, Piece, color_name, Skill};
use crate::library::Setup;
use cozy_chess::{Color, File, Rank, Square};
use egui::{Button, PointerButton, Rect, Role, Sense, TextEdit, Ui, Vec2, WidgetInfo, vec2};

/// The position that is being put together.
pub(super) struct Draft {
    board: Board,
    castling: bool,
    /// What a click puts down; `None` takes away.
    brush: Option<(Piece, Color)>,
    name: String,
}

impl Default for Draft {
    fn default() -> Self {
        Self { board: Board::default(), castling: true, brush: Some((Piece::Queen, Color::White)), name: String::new() }
    }
}

impl Draft {
    fn fen(&self) -> String {
        let mut board = self.board.clone();
        board.allow_castling(self.castling);
        board.to_string()
    }

    fn every_piece(&mut self, change: impl Fn(Piece, Color) -> Option<(Piece, Color)>) {
        for square in Square::ALL {
            let new = self.board.on(square).and_then(|(piece, color)| change(piece, color));
            self.board.set(square, new);
        }
        self.brush = self.brush.and_then(|(piece, color)| change(piece, color));
    }

    pub(super) fn rename(&mut self, old: char, new: char) {
        let old = Piece::Fairy(old as u8);
        self.every_piece(|piece, color| Some((if piece == old { Piece::Fairy(new as u8) } else { piece }, color)));
    }

    pub(super) fn remove(&mut self, gone: Piece) {
        self.every_piece(|piece, color| (piece != gone).then_some((piece, color)));
    }
}

impl Workshop {
    pub(super) fn setup_board(&mut self, ui: &mut Ui) {
        let (board, cell) = checkered(ui, 8);
        let place = |square: Square| {
            let (x, y) = (square.file() as usize as f32, 7.0 - square.rank() as usize as f32);
            Rect::from_min_size(board.min + vec2(x, y) * cell, Vec2::splat(cell))
        };
        let pointer = ui.input(|i| (i.pointer.interact_pos(), i.pointer.button_down(PointerButton::Primary), i.pointer.secondary_down()));
        for square in Square::ALL {
            let rect = place(square);
            let response = ui.interact(rect, ui.scope_id().with(("set", square as usize)), Sense::click_and_drag());
            let on = self.setup.board.on(square);
            let label = on.map_or(square.to_string(), |(piece, color)| format!("{square} {} {}", color_name(color), self.name_of(piece)));
            response.widget_info(|| WidgetInfo::labeled(Role::Button, true, &label));
            // Holding the button paints over several squares, if it began on the board.
            let held = ui.ctx().dragged_id().is_some() && pointer.0.is_some_and(|p| rect.contains(p));
            let again = response.clicked() && on == self.setup.brush;
            if again || response.secondary_clicked() || (held && pointer.2) {
                self.setup.board.set(square, None);
            } else if response.clicked() || (held && pointer.1) {
                self.setup.board.set(square, self.setup.brush);
            }
            if let Some((piece, color)) = self.setup.board.on(square) {
                paint_piece(ui.painter(), rect, piece, color, &self.library.pieces);
            }
        }
    }

    /// The position that is being set up, while it is what one sees.
    pub(in super::super) fn drafted(&self) -> Option<Result<Game, String>> {
        (self.open && self.tab == Tab::Setups).then(|| self.library.start(&self.setup.fen()))
    }

    fn name_of(&self, piece: Piece) -> String {
        self.library.pieces.iter().find(|k| k.piece() == piece).map_or_else(|| piece.name().to_owned(), |k| k.name.clone())
    }

    fn palette(&mut self, ui: &mut Ui) {
        let all: Vec<Piece> = Piece::ALL.into_iter().rev().chain(self.library.pieces.iter().map(|k| k.piece())).collect();
        ui.spacing_mut().item_spacing = Vec2::splat(4.0);
        for color in Color::ALL {
            ui.horizontal_wrapped(|ui| {
                for piece in &all {
                    let label = format!("{} {}", color_name(color), self.name_of(*piece));
                    let on = self.setup.brush == Some((*piece, color));
                    if piece_button(ui, 40.0, *piece, color, &self.library.pieces, on, &label).clicked() {
                        self.setup.brush = Some((*piece, color));
                    }
                }
            });
        }
        let mut erase = self.setup.brush.is_none();
        if look::chip(ui, &mut erase, "Eraser").on_hover_text("So does the right mouse button").clicked() {
            self.setup.brush = None;
        }
    }

    fn arrange(&mut self, ui: &mut Ui) {
        ui.horizontal_wrapped(|ui| {
            if ui.button("Usual position").clicked() {
                self.setup.board = Board::default();
            }
            if ui.button("Only kings").clicked() {
                self.setup.board = Board::empty(Kinds::default());
                self.setup.board.set(Square::E1, Some((Piece::King, Color::White)));
                self.setup.board.set(Square::E8, Some((Piece::King, Color::Black)));
            }
            if ui.button("Copy White to Black").on_hover_text("Black gets the same pieces on the opposite side").clicked() {
                let old = self.setup.board.clone();
                for (file, rank) in File::ALL.into_iter().flat_map(|f| Rank::ALL.map(|r| (f, r))) {
                    let square = Square::new(file, rank);
                    let white = |s: Square| old.on(s).filter(|(_, color)| *color == Color::White);
                    let mirrored = white(square.flip_rank()).map(|(piece, _)| (piece, Color::Black));
                    self.setup.board.set(square, white(square).or(mirrored));
                }
            }
        });
        ui.horizontal(|ui| {
            for side in Color::ALL {
                let mut on = self.setup.board.side_to_move() == side;
                if look::chip(ui, &mut on, &format!("{} begins", color_name(side))).clicked() {
                    self.setup.board.set_side_to_move(side);
                }
            }
            look::chip(ui, &mut self.setup.castling, "Castling").on_hover_text("Where a king and a rook stand at home");
        });
    }
}

impl ChessApp {
    pub(super) fn setup_panel(&mut self, ui: &mut Ui) {
        look::card().show(ui, |ui| {
            ui.set_width(ui.available_width());
            self.workshop.palette(ui);
        });
        look::card().show(ui, |ui| {
            ui.set_width(ui.available_width());
            self.workshop.arrange(ui);
        });
        let fen = self.workshop.setup.fen();
        let game = self.workshop.library.start(&fen);
        let size = vec2(ui.available_width(), 38.0);
        let start = ui.add_enabled_ui(game.is_ok(), |ui| ui.add_sized(size, look::main_button("Play this position"))).inner;
        match &game {
            Ok(game) => {
                if game.beyond(Skill::Chess).is_some() {
                    ui.weak(match game.beyond(Skill::Fairy) {
                        None => "Of the engines, Fairy-Stockfish and the built-in one can play this.",
                        Some(_) => "Of the engines, only the built-in one can play this.",
                    });
                    if game.beyond(Skill::Fairy).is_none() {
                        self.install_button(ui);
                    }
                }
            }
            Err(why) => drop(ui.colored_label(ui.visuals().warn_fg_color, why)),
        }
        look::card().show(ui, |ui| {
            ui.set_width(ui.available_width());
            self.saved_setups(ui, game.is_ok().then_some(fen));
        });
        if let Ok(game) = game
            && start.clicked()
        {
            self.play_setup(game);
        }
    }

    fn play_setup(&mut self, game: Game) {
        self.restart(game);
        self.workshop.open = false;
    }

    /// `fen` is the position on the board, if it can be played.
    fn saved_setups(&mut self, ui: &mut Ui, fen: Option<String>) {
        heading(ui, "Saved set-ups");
        let workshop = &mut self.workshop;
        ui.horizontal(|ui| {
            let field = ui.add(TextEdit::singleline(&mut workshop.setup.name).desired_width(200.0).char_limit(40).hint_text("Name"));
            field.widget_info(|| WidgetInfo::labeled(Role::TextInput, true, "Name of the set-up"));
            let name = workshop.setup.name.trim().to_owned();
            let known = workshop.library.setups.iter().position(|s| s.name == name);
            let button = Button::new(if known.is_some() { "Replace" } else { "Save" });
            if ui.add_enabled(!name.is_empty() && fen.is_some(), button).clicked()
                && let Some(fen) = fen
            {
                match known {
                    Some(n) => workshop.library.setups[n].fen = fen,
                    None => workshop.library.setups.push(Setup { name, fen }),
                }
            }
        });
        let mut gone = None;
        for (n, setup) in workshop.library.setups.iter().enumerate() {
            ui.horizontal(|ui| {
                if ui.button("Open").clicked() {
                    match Board::sketch(&setup.fen, &workshop.library.pieces) {
                        Ok(board) => {
                            workshop.setup.castling = Color::ALL.into_iter().any(|c| board.castle_rights(c) != Rights::default());
                            workshop.setup.board = board;
                            workshop.setup.name = setup.name.clone();
                        }
                        Err(why) => workshop.trouble = Some(why),
                    }
                }
                if ui.button("Delete").clicked() {
                    gone = Some(n);
                }
                ui.label(&setup.name);
            });
        }
        if let Some(n) = gone {
            workshop.library.setups.remove(n);
        }
    }

    /// The saved ones in the menu beside the game.
    pub(in super::super) fn setup_menu(&mut self, ui: &mut Ui) {
        if self.workshop.library.setups.is_empty() {
            return;
        }
        ui.separator();
        ui.label("Start from your set-up");
        let clicked = self.workshop.library.setups.iter().find(|s| ui.button(&s.name).clicked()).map(|s| s.fen.clone());
        if let Some(fen) = clicked {
            match self.workshop.library.start(&fen) {
                Ok(game) => self.play_setup(game),
                Err(why) => self.message = Some(why),
            }
            ui.close();
        }
    }
}
