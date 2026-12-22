//! Where fairy pieces are drawn and positions set up. It takes the place of the game, which goes on
//! underneath.

use super::art::{KNOOK, LOOKS, paint_piece, read_picture};
use super::board::{DARK, LIGHT};
use super::look::{self, WHITE};
use super::{ChessApp, backdrop, side_panel};
use crate::game::kind::{MODELS, Mirror, Route, Rule, Step, model};
use crate::game::{Kind, Piece, color_name};
use crate::library::{Added, Library};
use cozy_chess::Color;
use egui::containers::menu::MenuButton;
use egui::{
    Align, Button, CentralPanel, ComboBox, DragValue, Key, Layout, Modifiers, Rect, Response, RichText, Role, Sense, Stroke,
    TextEdit, Ui, Vec2, WidgetInfo, vec2,
};
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::mpsc;

mod grid;
mod setup;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Tab {
    #[default]
    Pieces,
    Setups,
}

pub struct Workshop {
    pub open: bool,
    pub library: Library,
    tab: Tab,
    /// Where the library is kept. `None` in tests.
    path: Option<PathBuf>,
    /// As it is on disk.
    kept: Library,
    trouble: Option<String>,
    /// The piece that is being drawn.
    picked: usize,
    /// Its captures rather than its moves.
    captures: bool,
    mirror: Mirror,
    /// A line drawn counts for every square on it.
    stops: bool,
    jumps: bool,
    /// Clicks choose which way arrows go.
    choosing: bool,
    /// The way being drawn, and where the pointer was last.
    trail: Option<(Vec<Step>, egui::Pos2)>,
    /// The drawn piece before each change.
    history: Vec<Kind>,
    setup: setup::Draft,
    /// Picked in the file dialog, for the piece with this letter.
    pictures: (mpsc::Sender<Picture>, mpsc::Receiver<Picture>),
}

type Picture = (char, Color, PathBuf);

impl Default for Workshop {
    fn default() -> Self {
        Self {
            open: false,
            library: Library::default(),
            tab: Tab::Pieces,
            path: None,
            kept: Library::default(),
            trouble: None,
            picked: 0,
            captures: false,
            mirror: Mirror::default(),
            stops: false,
            jumps: false,
            choosing: false,
            trail: None,
            history: Vec::new(),
            setup: setup::Draft::default(),
            pictures: mpsc::channel(),
        }
    }
}

/// The squares that more than one way leads to.
fn choices(routes: &[Route]) -> Vec<Step> {
    let mut out: Vec<Step> = Vec::new();
    for (n, route) in routes.iter().enumerate() {
        if routes[..n].iter().any(|r| r.end() == route.end()) && !out.contains(&route.end()) {
            out.push(route.end());
        }
    }
    out
}

impl Workshop {
    pub(super) fn has_choices(&self) -> bool {
        self.library.pieces.iter().any(|k| !choices(&k.moves).is_empty() || !choices(k.captures()).is_empty())
    }

    /// Goes to the first piece whose arrows can go several ways.
    pub(super) fn open_choices(&mut self) {
        let several = |k: &Kind, captures: bool| !choices(if captures { k.captures() } else { &k.moves }).is_empty();
        if let Some(n) = self.library.pieces.iter().position(|k| several(k, false) || several(k, true)) {
            self.pick(n);
            self.captures = self.library.pieces[n].captures.is_some() && !several(&self.library.pieces[n], false);
            self.choosing = true;
            self.tab = Tab::Pieces;
            self.open = true;
        }
    }

    /// Opens on what a file brought: its first new piece, or the set-ups if those are all there is.
    pub(super) fn show_added(&mut self, added: Added) {
        if let Some(n) = added.piece {
            self.pick(n);
        }
        self.tab = if added.piece.is_none() && added.setups > 0 { Tab::Setups } else { Tab::Pieces };
        self.trouble = None;
        self.open = true;
    }

    fn pick(&mut self, piece: usize) {
        self.picked = piece;
        self.captures = false;
        self.choosing = false;
        self.trail = None;
        self.history.clear();
    }

    /// The routes that are being drawn.
    fn routes(&self) -> &[Route] {
        self.library.pieces.get(self.picked).map_or(&[], |k| if self.captures { k.captures() } else { &k.moves })
    }

    fn change(&mut self, change: impl FnOnce(&mut Vec<Route>)) {
        let captures = self.captures;
        if let Some(kind) = self.library.pieces.get_mut(self.picked) {
            let before = kind.clone();
            let routes = if captures { kind.captures.get_or_insert_with(|| before.moves.clone()) } else { &mut kind.moves };
            change(routes);
            if *kind != before {
                self.history.push(before);
            }
        }
    }

    fn undo(&mut self) {
        if let (Some(before), Some(kind)) = (self.history.pop(), self.library.pieces.get_mut(self.picked)) {
            // Only what was drawn: the name and the rest aren't part of it.
            (kind.moves, kind.captures) = (before.moves, before.captures);
            self.captures &= kind.captures.is_some();
        }
    }

    /// Gives a piece a picture. It is copied beside the library, so that the original may move.
    pub fn take_picture(&mut self, letter: char, side: Color, from: &Path) -> Result<(), String> {
        let taken = || -> Result<PathBuf, String> {
            read_picture(from, 16)?;
            let Some(folder) = self.path.as_ref().and_then(|p| p.parent()) else { return Ok(from.to_owned()) };
            let bytes = std::fs::read(from).map_err(|e| e.to_string())?;
            let mut hash = std::hash::DefaultHasher::new();
            bytes.hash(&mut hash);
            let end = from.extension().unwrap_or_default().to_string_lossy().to_lowercase();
            let to = folder.join("pictures").join(format!("{:016x}.{end}", hash.finish()));
            std::fs::create_dir_all(folder.join("pictures")).and_then(|()| std::fs::write(&to, bytes)).map_err(|e| e.to_string())?;
            Ok(to)
        };
        let path = taken().map_err(|why| format!("That picture can't be used: {why}"))?;
        if let Some(kind) = self.library.pieces.iter_mut().find(|k| k.letter == letter) {
            kind.pictures[side as usize] = Some(path);
        }
        Ok(())
    }

    /// Not while something is still being dragged.
    pub(super) fn keep(&mut self, ui: &Ui) {
        if ui.input(|i| i.pointer.any_down()) || self.library == self.kept {
            return;
        }
        if let Some(why) = self.path.as_ref().and_then(|path| self.library.save(path).err()) {
            self.trouble = Some(why);
        }
        self.kept = self.library.clone();
    }
}

impl ChessApp {
    /// Uses the pieces and set-ups in this file, and saves changes there.
    pub fn keep_pieces(&mut self, path: PathBuf) {
        match Library::load(&path) {
            Ok(library) => self.workshop.library = library,
            Err(why) => self.message = Some(why),
        }
        self.workshop.kept = self.workshop.library.clone();
        self.workshop.path = Some(path);
    }

    pub(super) fn show_workshop(&mut self, ui: &mut Ui) {
        while let Ok((letter, side, path)) = self.workshop.pictures.1.try_recv() {
            self.workshop.trouble = self.workshop.take_picture(letter, side, &path).err();
        }
        side_panel("workshop", ui, |ui| {
            ui.horizontal(|ui| {
                for (tab, name) in [(Tab::Pieces, "Your pieces"), (Tab::Setups, "Set-ups")] {
                    let mut on = self.workshop.tab == tab;
                    if look::chip(ui, &mut on, name).clicked() {
                        self.workshop.tab = tab;
                    }
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.button("Close").clicked() {
                        self.workshop.open = false;
                    }
                });
            });
            if let Some(why) = &self.workshop.trouble {
                ui.colored_label(ui.visuals().error_fg_color, why);
            }
            ui.add_space(4.0);
            egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| match self.workshop.tab {
                Tab::Pieces => self.workshop.piece_panel(ui),
                Tab::Setups => self.setup_panel(ui),
            });
        });
        CentralPanel::default().frame(backdrop()).show(ui, |ui| match self.workshop.tab {
            Tab::Pieces => self.workshop.grid(ui),
            Tab::Setups => self.workshop.setup_board(ui),
        });
    }
}

impl Workshop {
    fn piece_panel(&mut self, ui: &mut Ui) {
        look::card().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                for n in 0..self.library.pieces.len() {
                    let kind = &self.library.pieces[n];
                    let label = format!("{} ({})", kind.name, kind.letter);
                    if piece_button(ui, 44.0, kind.piece(), Color::White, &self.library.pieces, n == self.picked, &label).clicked() {
                        self.pick(n);
                    }
                }
            });
            let room = self.library.free_letters().next().is_some();
            ui.add_enabled_ui(room, |ui| {
                MenuButton::from_button(Button::new("New piece")).ui(ui, |ui| {
                    ui.weak("Begin with the moves of");
                    if ui.button("Checker").on_hover_text("Jumps over pieces to take them, as in checkers. It comes with its crowned form").clicked() {
                        if let Some(n) = self.library.add_checkers() {
                            self.pick(n);
                        }
                        ui.close();
                    }
                    for name in std::iter::once("Nothing yet").chain(MODELS) {
                        if ui.button(name).clicked() {
                            self.add(name);
                            ui.close();
                        }
                    }
                });
            });
        });
        if self.library.pieces.is_empty() {
            ui.add_space(6.0);
            ui.label("Make a piece, then draw on the big board where it can go.");
            return;
        }
        self.about(ui);
        let Some(kind) = self.library.pieces.get(self.picked) else { return };
        if kind.rule != Rule::Drawn {
            ui.label(
                "This one plays by the rules of checkers, so there is nothing to draw. It steps diagonally (forward only, \
                 until it is crowned on the last row) and takes a piece by jumping over it, on and on while it can. \
                 Unlike in checkers, nobody has to capture. A king that could be jumped over is in check.",
            );
            return;
        }
        self.tools(ui);
    }

    fn add(&mut self, from: &str) {
        let (moves, captures) = model(from);
        let count = self.library.pieces.len();
        let name = match from {
            _ if moves.is_empty() => format!("Piece {}", count + 1),
            "Rook" | "Bishop" | "Queen" | "Knight" | "King" | "Pawn" => format!("My {}", from.to_lowercase()),
            _ => from.to_owned(),
        };
        let look = if from == "Knook" { KNOOK } else { count % KNOOK };
        let kind = Kind { letter: 'A', name, look: look as u8, pictures: Default::default(), rule: Default::default(), value: None, moves, captures };
        if let Some(n) = self.library.add(kind) {
            self.pick(n);
        }
    }

    /// Everything about the piece except its moves.
    fn about(&mut self, ui: &mut Ui) {
        let free: Vec<char> = self.library.free_letters().collect();
        let letter_now = self.library.pieces[self.picked].letter;
        let used = self.library.used_in(letter_now).map(|setup| format!("It stands in the set-up \"{setup}\""));
        let used = used.or_else(|| self.library.crowns(letter_now).map(|man| format!("{} becomes this piece on the last row", man.name)));
        let (mut letter, mut delete) = (None, false);
        look::card().show(ui, |ui| {
            ui.set_width(ui.available_width());
            let kind = &mut self.library.pieces[self.picked];
            ui.horizontal(|ui| {
                let field = ui.add(TextEdit::singleline(&mut kind.name).desired_width(170.0).char_limit(24).hint_text("Name"));
                field.widget_info(|| WidgetInfo::labeled(Role::TextInput, true, "Name"));
                let menu = ComboBox::from_id_salt("letter").selected_text(format!("Letter {}", kind.letter)).width(90.0);
                let menu = menu.show_ui(ui, |ui| {
                    for c in free {
                        if ui.selectable_label(false, c.to_string()).clicked() {
                            letter = Some(c);
                        }
                    }
                });
                menu.response.on_hover_text("Stands for the piece in the notation of moves");
                let button = ui.add_enabled(used.is_none(), Button::new("Delete"));
                delete = button.on_disabled_hover_text(used.unwrap_or_default()).clicked();
            });
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 3.0;
                for (n, (name, _)) in LOOKS.into_iter().enumerate() {
                    let look = Kind { look: n as u8, pictures: Default::default(), ..kind.clone() };
                    if piece_button(ui, 28.0, look.piece(), Color::White, std::slice::from_ref(&look), kind.look as usize == n && kind.pictures == [None, None], name).clicked() {
                        kind.look = n as u8;
                        kind.pictures = Default::default();
                    }
                }
            });
            ui.horizontal(|ui| {
                ui.label("Own picture");
                for side in Color::ALL {
                    let name = color_name(side);
                    let set = kind.pictures[side as usize].is_some();
                    let button = ui.button(format!("{name}{}", if set { " ✔" } else { "…" }));
                    let button = button.on_hover_text("An SVG, PNG, JPEG or WebP. Black uses a darker version of White's if it has none");
                    if button.clicked() {
                        let (tx, ctx, letter) = (self.pictures.0.clone(), ui.ctx().clone(), kind.letter);
                        std::thread::spawn(move || {
                            let dialog = rfd::FileDialog::new().set_title(format!("A picture for {name}"));
                            if let Some(path) = dialog.add_filter("Pictures", &["svg", "png", "jpg", "jpeg", "webp"]).pick_file() {
                                let _ = tx.send((letter, side, path));
                                ctx.request_repaint();
                            }
                        });
                    }
                }
                if kind.pictures != [None, None] && ui.button("Remove").clicked() {
                    kind.pictures = Default::default();
                }
            });
            ui.horizontal(|ui| {
                let mut own = kind.value.is_some();
                if ui.checkbox(&mut own, "Worth").on_hover_text("Otherwise it is estimated from how far the piece can go").changed() {
                    kind.value = own.then(|| kind.estimate());
                }
                match &mut kind.value {
                    Some(value) => drop(ui.add(DragValue::new(value).range(0..=99).speed(0.1).suffix(" points"))),
                    None => drop(ui.weak(format!("about {} points", kind.estimate()))),
                }
            });
        });
        if let Some(letter) = letter {
            let old = self.library.pieces[self.picked].letter;
            self.library.rename(self.picked, letter);
            self.setup.rename(old, letter);
        }
        if delete {
            let kind = self.library.pieces.remove(self.picked);
            self.setup.remove(kind.piece());
            self.pick(self.picked.min(self.library.pieces.len().saturating_sub(1)));
        }
    }

    fn tools(&mut self, ui: &mut Ui) {
        if self.library.pieces.is_empty() {
            return;
        }
        look::card().show(ui, |ui| {
            ui.set_width(ui.available_width());
            let mut same = self.library.pieces[self.picked].captures.is_none();
            if ui.checkbox(&mut same, "Captures the way it moves").changed() {
                let kind = &mut self.library.pieces[self.picked];
                self.history.push(kind.clone());
                kind.captures = (!same).then(|| kind.moves.clone());
                self.captures = !same;
            }
            if !same {
                ui.horizontal(|ui| {
                    ui.label("Draw its");
                    for (captures, name) in [(false, "Moves"), (true, "Captures")] {
                        let mut on = self.captures == captures;
                        if look::chip(ui, &mut on, name).clicked() {
                            self.captures = captures;
                        }
                    }
                });
            }
            ui.separator();
            ui.horizontal(|ui| {
                ui.label("Repeat");
                ComboBox::from_id_salt("mirror").selected_text(self.mirror.name()).width(150.0).show_ui(ui, |ui| {
                    for mirror in Mirror::ALL {
                        ui.selectable_value(&mut self.mirror, mirror, mirror.name());
                    }
                });
            });
            ui.horizontal(|ui| {
                look::chip(ui, &mut self.stops, "Stops anywhere on the way")
                    .on_hover_text("What you draw also counts for every square before its end, as for a rook");
                look::chip(ui, &mut self.jumps, "Jumps over pieces")
                    .on_hover_text("What you draw now can't be blocked, like a knight's move. Draw a way again to change it");
            });
            let several = choices(self.routes());
            self.choosing &= !several.is_empty();
            if !several.is_empty() {
                ui.horizontal(|ui| {
                    look::chip(ui, &mut self.choosing, "Choose arrows")
                        .on_hover_text("Click a numbered square to change which way arrows to it go");
                    ui.weak(format!("{} squares have several ways", several.len()));
                });
            }
            ui.horizontal(|ui| {
                let undo = ui.add_enabled(!self.history.is_empty(), Button::new("Undo")).clicked();
                let key = !ui.ctx().egui_wants_keyboard_input() && ui.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::Z));
                if undo || key {
                    self.undo();
                }
                if ui.add_enabled(!self.routes().is_empty(), Button::new("Clear the board")).clicked() {
                    self.change(Vec::clear);
                }
            });
        });
        ui.weak(
            "Drag from the piece along the way it goes; arrows will follow that way. A click on a square goes there \
             straight, and a click on a marked one removes it. Up is forward: Black's pieces go the other way round.",
        );
        ui.weak("A game that is going on keeps the moves it began with.");
    }
}

/// A button with a piece on it.
fn piece_button(ui: &mut Ui, size: f32, piece: Piece, color: Color, kinds: &[Kind], on: bool, label: &str) -> Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(size), Sense::click());
    response.widget_info(|| WidgetInfo::selected(Role::Button, true, on, label));
    let back = if color == Color::White { DARK } else { LIGHT };
    let back = if response.hovered() { back.lerp_to_gamma(WHITE, 0.2) } else { back };
    ui.painter().rect_filled(rect, 6.0, back);
    paint_piece(ui.painter(), rect, piece, color, kinds);
    if on {
        ui.painter().rect_stroke(rect, 6.0, Stroke::new(2.5, WHITE), egui::StrokeKind::Inside);
    }
    response.on_hover_text(label)
}

/// A checkered board in the middle of the room there is, and its squares' side.
fn checkered(ui: &Ui, count: i32) -> (Rect, f32) {
    let area = ui.available_rect_before_wrap();
    let cell = ((area.width().min(area.height()) - 16.0) / count as f32).floor().max(16.0);
    let board = Rect::from_center_size(area.center().round(), Vec2::splat(cell * count as f32));
    for y in 0..count {
        for x in 0..count {
            let rect = Rect::from_min_size(board.min + vec2(x as f32, y as f32) * cell, Vec2::splat(cell));
            let round = |a: i32, b: i32| if (x, y) == (a * (count - 1), b * (count - 1)) { 8 } else { 0 };
            let corners = egui::CornerRadius { nw: round(0, 0), ne: round(1, 0), sw: round(0, 1), se: round(1, 1) };
            ui.painter().rect_filled(rect, corners, if (x + y) % 2 == 0 { LIGHT } else { DARK });
        }
    }
    (board, cell)
}

fn heading(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).font(look::semibold(14.0)));
}
