//! A tab with a game for four: the players and controls on the right, what is said on the left. The game has a table
//! and rules of its own, see [`crate::quad`]; how things look and work is taken from the game for two.

mod board;
mod chat;
mod voice;

use super::art::{paint_engine, paint_player};
use super::board::Knight;
use super::files::Filed;
use super::look::{self, OUTLINE, WHITE};
use super::review::color as verdict_color;
use super::{ChessApp, backdrop};
use crate::player::agent::efforts;
use crate::quad::review::Review;
use crate::quad::table::{ENGINE, Seat, Table, farewell, rounds};
use crate::quad::{Game, Mode, Position, Side};
use crate::table::Voice;
use acrux::orbit::backend::BackendKind;
use board::Board;
use egui::containers::menu::MenuButton;
use egui::{
    Align, Align2, Area, Button, CentralPanel, Color32, ComboBox, Context, DragValue, Frame, Id, Key, Layout, Margin, Order, Panel,
    Rect, RichText, Role, ScrollArea, Sense, Spinner, Stroke, TextEdit, Ui, Vec2, WidgetInfo, vec2,
};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::Arc;
use voice::Reader;

/// Of someone who is out.
const OUT: Color32 = Color32::from_rgb(0x80, 0x83, 0x8a);
/// Between the turns of a history that goes on by itself, in seconds.
const PAUSE: f64 = 1.0;
/// The card at the end comes after a moment.
const DELAY: f64 = 0.9;
/// Default and minimum widths of the left chat sidebar.
const CHAT_WIDTH: f32 = 270.0;
const CHAT_MIN: f32 = 250.0;
/// Minimum space kept for the board when expanding the chat sidebar.
const BOARD_MIN: f32 = 260.0;

fn color(side: Side) -> Color32 {
    match side {
        Side::Red => Color32::from_rgb(0xe2, 0x54, 0x50),
        Side::Blue => Color32::from_rgb(0x58, 0x93, 0xec),
        Side::Yellow => Color32::from_rgb(0xec, 0xc0, 0x3c),
        Side::Green => Color32::from_rgb(0x55, 0xb8, 0x69),
    }
}

/// What a new tab begins with.
pub(super) enum Start {
    New,
    /// The text of a file made by "Save game…".
    Saved(String),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct View {
    /// Whose side is at the bottom.
    near: Side,
    knight: Knight,
    snap: bool,
    live: bool,
    ideas: bool,
    chat: bool,
    chat_width: f32,
    voices: voice::Voices,
}

impl Default for View {
    fn default() -> Self {
        Self {
            near: Side::Red,
            knight: Knight::default(),
            snap: false,
            live: false,
            ideas: true,
            chat: true,
            chat_width: CHAT_WIDTH,
            voices: voice::Voices::default(),
        }
    }
}

#[derive(Serialize, Deserialize)]
struct Filing {
    table: String,
    #[serde(default)]
    view: View,
}

/// Looking back: how many turns are shown, and since when if it goes on by itself.
struct History {
    ply: usize,
    playing: Option<f64>,
}

pub(super) struct Quad {
    pub table: Table,
    view: View,
    board: Board,
    review: Review,
    reader: Reader,
    history: Option<History>,
    fullscreen: bool,
    draft: String,
    /// Whom the draft is for; nobody in particular is everyone.
    to: Vec<Side>,
    styles: [String; 4],
    fen: String,
    message: Option<String>,
    /// Since when the game has been over, and whether the card about it was closed.
    ended: Option<(f64, bool)>,
    path: Option<PathBuf>,
    saved: (u64, View),
}

impl Quad {
    /// Goes on with the game in this file if there is one, and keeps it there.
    pub(super) fn new(ctx: &Context, path: Option<PathBuf>) -> std::io::Result<Self> {
        let wake = ctx.clone();
        let table = Table::new(Arc::new(move || wake.request_repaint()))?;
        let mut out = Self {
            table,
            view: View::default(),
            board: Board::default(),
            review: Review::default(),
            reader: Reader::default(),
            history: None,
            fullscreen: false,
            draft: String::new(),
            to: Vec::new(),
            styles: Default::default(),
            fen: String::new(),
            message: None,
            ended: None,
            path,
            saved: (0, View::default()),
        };
        if let Some(path) = out.path.clone().filter(|p| p.exists())
            && let Err(why) = std::fs::read_to_string(&path).map_err(|e| e.to_string()).and_then(|text| out.load(&text))
        {
            let aside = path.with_extension("unreadable.json");
            let _ = std::fs::rename(&path, &aside);
            out.message = Some(format!("The saved game can't be read ({why}). It is now {}", aside.display()));
        }
        Ok(out)
    }

    pub(super) fn start(&mut self, start: Start) {
        if let Start::Saved(text) = start {
            self.message = self.load(&text).err().map(|why| format!("The game can't be opened: {why}"));
        }
    }

    fn load(&mut self, text: &str) -> Result<(), String> {
        let filing: Filing = serde_json::from_str(text).map_err(|e| e.to_string())?;
        self.table.load(&filing.table)?;
        self.view = filing.view;
        if !self.view.chat_width.is_finite() || self.view.chat_width < CHAT_MIN {
            self.view.chat_width = CHAT_WIDTH;
        }
        self.view.voices.mend();
        self.styles = Side::ALL.map(|s| self.table.style(s).to_owned());
        self.board.jump(self.table.game().played().len());
        self.reader.skip_to(self.table.log().len());
        // It was over before, so there is no news in it.
        self.ended = self.table.game().end().map(|_| (0.0, true));
        Ok(())
    }

    fn text(&self) -> String {
        serde_json::to_string(&Filing { table: self.table.save(), view: self.view.clone() }).unwrap_or_default()
    }

    pub(super) fn leave_fullscreen(&mut self) {
        self.fullscreen = false;
    }

    pub(super) fn is_fullscreen(&self) -> bool {
        self.fullscreen
    }

    #[cfg(test)]
    pub(super) fn filed(&self) -> String {
        self.text()
    }

    #[cfg(test)]
    pub(super) fn marks(&self) -> &[(crate::quad::Square, crate::quad::Square)] {
        self.board.marks()
    }

    #[cfg(test)]
    pub(super) fn chat_width(&self) -> f32 {
        self.view.chat_width
    }

    pub(super) fn show(&mut self, ui: &mut Ui, app: &mut ChessApp) {
        self.follow(ui, app);
        if self.fullscreen {
            CentralPanel::default().frame(backdrop()).show(ui, |ui| self.chat(ui));
        } else {
            let frame = Frame::new().fill(look::PANEL).inner_margin(Margin::same(12));
            Panel::right("quad-side")
                .exact_size(350.0)
                .resizable(false)
                .show_separator_line(false)
                .frame(frame)
                .show(ui, |ui| inside(ui, |ui| self.side(ui, app)));
            if self.view.chat {
                let max = (ui.available_width() - BOARD_MIN).max(CHAT_MIN);
                let initial = self.view.chat_width.clamp(CHAT_MIN, max);
                let panel = Panel::left("quad-chat")
                    .default_size(initial)
                    .size_range(CHAT_MIN..=max)
                    .resizable(true)
                    .show_separator_line(true)
                    .frame(frame)
                    .show(ui, |ui| inside(ui, |ui| self.chat(ui)));
                self.view.chat_width = panel.response.rect.width().round();
            }
            CentralPanel::default().frame(backdrop()).show(ui, |ui| self.middle(ui));
        }
        self.keep(ui);
    }

    fn follow(&mut self, ui: &Ui, app: &mut ChessApp) {
        self.table.hold = self.history.is_some() || self.reader.follow(&self.table, &self.view.voices, &app.speech.own, self.history.is_some());
        self.table.tick();
        let over = self.table.game().end().is_some();
        if self.view.live || over {
            let wake = Arc::clone(self.table.wake());
            self.review.follow(self.table.game(), &wake);
        }
        let now = ui.input(|i| i.time);
        match self.ended {
            None if over => self.ended = Some((now, false)),
            Some(_) if !over => self.ended = None,
            _ => {}
        }
        if let Some(message) = app.message.take() {
            self.message = Some(message);
        }
    }

    fn keep(&mut self, ui: &Ui) {
        if (self.saved.0, &self.saved.1) == (self.table.changes(), &self.view) || ui.input(|i| i.pointer.any_down()) {
            return;
        }
        self.saved = (self.table.changes(), self.view.clone());
        if let Some(path) = &self.path
            && let Err(why) = crate::save::replace(path, &self.text())
        {
            self.message = Some(format!("The game can't be saved: {why}"));
        }
    }

    #[cfg(test)]
    pub(super) fn flash_square(&mut self, square: crate::quad::Square, side: Side) {
        self.reader.push_flash(square, side, std::time::Instant::now() - std::time::Duration::from_millis(160));
    }

    /// The board, and over it the result.
    fn middle(&mut self, ui: &mut Ui) {
        let ply = self.history.as_ref().map(|h| h.ply);
        let note = self.review.of(ply.unwrap_or(self.table.game().played().len())).filter(|_| self.view.live || self.table.game().end().is_some());
        let pronounced = self.reader.highlights(ui);
        if let Some(mv) = self.board.show(ui, &self.table, &self.view, ply, note, &pronounced) {
            self.message = self.table.play_human(&mv.to_string()).err();
            ui.ctx().request_repaint();
        }
        self.end(ui);
    }

    fn end(&mut self, ui: &mut Ui) {
        let Some((since, false)) = self.ended else { return };
        let left = since + DELAY - ui.input(|i| i.time);
        if left > 0.0 {
            ui.ctx().request_repaint_after(std::time::Duration::from_secs_f64(left));
            return;
        }
        if self.history.is_some() {
            return;
        }
        let game = self.table.game();
        let mode = game.mode();
        let winners = game.winners();
        let mut order = Side::ALL;
        order.sort_by_key(|s| game.place(*s));
        let (mut close, mut again) = (false, false);
        let frame = look::card().stroke(Stroke::new(1.0, look::LINE)).corner_radius(14).inner_margin(Margin::same(18));
        let area = Area::new(Id::unique("quad-end")).order(Order::Middle).pivot(Align2::CENTER_CENTER).fixed_pos(ui.max_rect().center());
        area.show(ui.ctx(), |ui| {
            frame.show(ui, |ui| {
                ui.set_width(320.0);
                ui.label(RichText::new(game.result().unwrap_or_default()).heading());
                ui.add_space(6.0);
                for side in order {
                    ui.horizontal(|ui| {
                        avatar(ui, self.table.seat(side), color(side), 30.0);
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 1.0;
                            ui.label(RichText::new(format!("{} · {}", side.name(), self.table.seat(side).name())).color(color(side)));
                            let fate = game.fall(side).map_or("Still playing at the end".into(), |why| farewell(side, why, mode));
                            ui.label(RichText::new(fate).small().weak());
                        });
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let badge = match mode {
                                Mode::Points => game.score(side).to_string(),
                                Mode::LastManStanding if winners.contains(&side) => {
                                    if winners.len() == 1 { "Winner".into() } else { "Draw".into() }
                                }
                                Mode::LastManStanding => ordinal(game.place(side)).into(),
                            };
                            let size = if mode == Mode::Points { 20.0 } else { 14.0 };
                            ui.label(RichText::new(badge).font(look::semibold(size)));
                        });
                    });
                }
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    let size = vec2((ui.available_width() - 6.0) / 2.0, 32.0);
                    again = ui.add_sized(size, Button::new("Play again")).clicked();
                    close = ui.add_sized(size, Button::new("Close")).clicked();
                });
            });
        });
        if again {
            let start = Game::from_fen4_with_mode(&game.positions()[0].fen4(), mode).unwrap_or_else(|_| Game::with_mode(mode));
            self.restart(start);
        } else if close {
            self.ended = Some((since, true));
        }
    }

    fn restart(&mut self, game: Game) {
        self.table.restart(game);
        self.clear();
        self.message = None;
        self.history = None;
    }

    fn clear(&mut self) {
        self.board.clear();
        self.reader.stop();
        self.reader.skip_to(self.table.log().len());
    }

    fn side(&mut self, ui: &mut Ui, app: &mut ChessApp) {
        let game = self.table.game();
        let status = game.result().unwrap_or_else(|| {
            let check = if game.position().in_check(game.turn()) { ", in check" } else { "" };
            let paused = if self.table.paused() { "  (paused)" } else { "" };
            format!("{} to move{check}{paused}", game.turn().name())
        });
        ui.add(egui::Label::new(RichText::new(status).heading()).wrap());
        for side in Side::ALL {
            self.card(ui, side, &app.agents);
        }
        app.usage_warning(ui);
        if self.history.is_some() {
            self.steps(ui);
        } else {
            self.controls(ui, app);
            self.options(ui);
            self.start_button(ui);
        }
        self.problems(ui);
        ui.add_space(2.0);
        ScrollArea::vertical().id_salt("quad-moves").auto_shrink([false; 2]).stick_to_bottom(self.history.is_none()).show(ui, |ui| self.moves(ui));
    }

    fn card(&mut self, ui: &mut Ui, side: Side, agents: &[(BackendKind, bool)]) {
        let game = self.table.game();
        let mode = game.mode();
        let (alive, turn) = (game.position().alive(side), game.turn() == side && game.end().is_none());
        let checked = game.position().in_check(side) && game.end().is_none();
        let winners = game.winners();
        let (points, first, fate) = (game.score(side), winners.contains(&side), game.fall(side));
        let old = self.table.seat(side).clone();
        let mut seat = old.clone();
        let busy = self
            .table
            .busy()
            .filter(|(s, _)| *s == side && (!self.table.talking() || self.table.showing_talk() || !self.table.human_to_move()))
            .map(|(_, live)| live.to_owned());
        let edge = if turn || first { color(side) } else { Color32::TRANSPARENT };
        look::card().inner_margin(Margin::symmetric(9, 7)).stroke(Stroke::new(1.5, edge)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                avatar(ui, &seat, if alive { color(side) } else { OUT }, 40.0);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 3.0;
                    ui.horizontal(|ui| {
                        let name = RichText::new(side.name()).color(if alive { color(side) } else { OUT });
                        ui.label(name.font(look::semibold(12.5)));
                        match mode {
                            Mode::Points => {
                                let unit = if points == 1 { "point" } else { "points" };
                                ui.label(RichText::new(format!("{points} {unit}")).font(look::semibold(12.5)));
                                if let Some(why) = fate {
                                    ui.label(RichText::new("out").small().weak()).on_hover_text(farewell(side, why, mode));
                                }
                            }
                            Mode::LastManStanding => {
                                if first {
                                    let label = if winners.len() == 1 { "winner" } else { "draw" };
                                    ui.label(RichText::new(label).small().color(color(side)));
                                } else if let Some(why) = fate {
                                    ui.label(RichText::new("out").small().weak()).on_hover_text(farewell(side, why, mode));
                                } else if checked {
                                    ui.label(RichText::new("in check").small().color(ui.visuals().warn_fg_color));
                                }
                            }
                        }
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let Some(live) = &busy else { return };
                            ui.add(Spinner::new().size(12.0).color(WHITE));
                            let state = match &seat {
                                _ if self.table.showing_talk() => "Writing…",
                                // A player isn't told what the engine thinks.
                                Seat::Engine { .. } if !self.table.has_human() && !self.table.talking() => live,
                                _ => "Thinking…",
                            };
                            ui.label(RichText::new(state).small().weak());
                        });
                    });
                    ui.horizontal(|ui| self.choose(ui, side, &mut seat, agents));
                });
            });
            self.manner(ui, side, &mut seat);
        });
        if seat != old {
            self.table.set_seat(side, seat);
        }
    }

    fn choose(&mut self, ui: &mut Ui, side: Side, seat: &mut Seat, agents: &[(BackendKind, bool)]) {
        let shown = match &*seat {
            Seat::Human => "You",
            Seat::Agent { kind, .. } => kind.label(),
            Seat::Engine { .. } => ENGINE,
        };
        let menu = ComboBox::from_id_salt(("quad-player", side as usize)).selected_text(shown).width(112.0).truncate();
        let menu = menu.show_ui(ui, |ui| {
            if ui.selectable_label(*seat == Seat::Human, "You").clicked() {
                *seat = Seat::Human;
            }
            ui.separator();
            ui.weak("Agents");
            for (kind, installed) in agents {
                let on = matches!(&*seat, Seat::Agent { kind: k, .. } if k == kind);
                let row = ui.add_enabled(*installed, Button::selectable(on, kind.label()));
                if row.on_disabled_hover_text("Not installed").clicked() && !on {
                    *seat = Seat::Agent { kind: *kind, model: None, effort: None };
                }
            }
            ui.separator();
            ui.weak("Engines");
            let on = matches!(&*seat, Seat::Engine { .. });
            let row = ui.selectable_label(on, ENGINE).on_hover_text("The app's engine for four. Those for two players can't play here");
            if row.clicked() && !on {
                *seat = Seat::engine();
            }
        });
        let name = format!("{}'s player", side.name());
        menu.response.widget_info(|| WidgetInfo::labeled(Role::ComboBox, true, &name));
        match seat {
            Seat::Human => {}
            Seat::Engine { .. } => self.voice(ui, side, agents),
            Seat::Agent { kind, model, .. } => {
                let models = self.table.models(*kind);
                let name = |id: &String| models.iter().find(|m| m.id == *id).map_or(id.clone(), |m| m.name.clone());
                let shown = model.as_ref().map_or("Default model".into(), name);
                let menu = ComboBox::from_id_salt(("quad-model", side as usize)).selected_text(shown);
                let menu = menu.width(ui.available_width()).truncate().show_ui(ui, |ui| {
                    ui.selectable_value(model, None, "Default model");
                    for m in models {
                        ui.selectable_value(model, Some(m.id.clone()), &m.name).on_hover_text(&m.description);
                    }
                });
                menu.response.on_hover_text("Model");
            }
        }
    }

    /// Which model speaks for the engines.
    fn voice(&mut self, ui: &mut Ui, side: Side, agents: &[(BackendKind, bool)]) {
        let name = |voice| match voice {
            Voice::Auto => "Automatic",
            Voice::Agent(kind) => kind.label(),
            Voice::Off => "Nobody",
        };
        let mut voice = self.table.voice();
        let menu = ComboBox::from_id_salt(("quad-voice", side as usize)).selected_text(format!("Voice: {}", name(voice)));
        let menu = menu.width(ui.available_width()).truncate().show_ui(ui, |ui| {
            ui.selectable_value(&mut voice, Voice::Auto, name(Voice::Auto)).on_hover_text("The first agent that is installed");
            for (kind, _) in agents.iter().filter(|(_, installed)| *installed) {
                ui.selectable_value(&mut voice, Voice::Agent(*kind), kind.label());
            }
            ui.selectable_value(&mut voice, Voice::Off, name(Voice::Off)).on_hover_text("The engines play alone and answer nobody");
        });
        menu.response.on_hover_text("The model that talks for the engines and decides, in secret, whom each one plays with. Each has a session of its own");
        self.table.set_voice(voice);
    }

    /// An agent's effort, and how it is to play or, for an engine, to deal with the others.
    fn manner(&mut self, ui: &mut Ui, side: Side, seat: &mut Seat) {
        if *seat == Seat::Human {
            return;
        }
        ui.horizontal(|ui| {
            if let Seat::Engine { seconds } = seat {
                ui.weak("Think");
                ui.add(DragValue::new(seconds).range(0.1..=600.0).speed(0.1).max_decimals(1).suffix(" s"));
                // Nobody is there to have a manner.
                if self.table.talker(side).is_none() {
                    return;
                }
            }
            if let Seat::Agent { kind, model, effort } = seat {
                let levels = efforts(*kind, model.as_deref(), self.table.models(*kind));
                if effort.as_ref().is_some_and(|e| !levels.contains(e)) {
                    *effort = None;
                }
                let name = |level: &str| if level == "xhigh" { "Extra high".to_owned() } else { level[..1].to_uppercase() + &level[1..] };
                let shown = effort.as_deref().map_or("Effort".to_owned(), |e| format!("Effort: {}", name(e)));
                ui.add_enabled_ui(!levels.is_empty(), |ui| {
                    let menu = ComboBox::from_id_salt(("quad-effort", side as usize)).selected_text(shown).width(120.0);
                    let menu = menu.show_ui(ui, |ui| {
                        ui.selectable_value(effort, None, "Default");
                        for level in &levels {
                            ui.selectable_value(effort, Some(level.clone()), name(level));
                        }
                    });
                    menu.response.on_hover_text("How hard it thinks. More takes longer and uses more of your plan");
                });
            }
            let hint = if matches!(seat, Seat::Engine { .. }) { "Its manner with others, e.g. loyal" } else { "Playstyle, e.g. bold gambits" };
            let draft = &mut self.styles[side as usize];
            let field = ui.add(TextEdit::singleline(draft).desired_width(f32::INFINITY).hint_text(hint));
            let about = format!("{}'s playstyle", side.name());
            field.widget_info(|| WidgetInfo::labeled(Role::TextInput, true, &about));
            if !field.has_focus() && self.table.style(side) != *draft {
                self.table.set_style(side, draft.clone());
            }
            field.on_hover_text("The other players don't see it");
        });
    }

    fn controls(&mut self, ui: &mut Ui, app: &mut ChessApp) {
        ui.spacing_mut().button_padding.x = 5.0;
        let gap = ui.spacing().item_spacing.x;
        let full = ui.available_width();
        let size = |columns: f32| vec2((full - gap * (columns - 1.0)) / columns, 30.0);
        let (running, moved) = (self.table.game().end().is_none(), !self.table.game().played().is_empty());
        ui.horizontal(|ui| {
            let size = size(4.0);
            if ui.add_sized(size, Button::new("New game")).clicked() {
                self.restart(Game::with_mode(self.table.mode()));
            }
            if ui.add_enabled(moved, Button::new("Take back").min_size(size)).clicked() {
                self.table.undo();
                self.clear();
            }
            if self.table.has_human() {
                let mine = self.table.human_to_move();
                let label = if mine && self.table.game().can_claim() { "Claim win" } else { "Resign" };
                let tip = match self.table.mode() {
                    Mode::Points => "The others play on. Your king stays worth 20 points",
                    Mode::LastManStanding => "Give up and leave the game. The others play on",
                };
                let button = ui.add_enabled(mine && moved, Button::new(label).min_size(size)).on_disabled_hover_text("On your turn");
                if button.on_hover_text(tip).clicked() {
                    self.message = self.table.play_human("resign").err();
                    self.board.clear();
                }
            } else if ui.add_enabled(running && !self.table.paused() && !self.table.stepping(), Button::new("Pause").min_size(size)).clicked() {
                self.table.pause();
            }
            if ui.add_enabled(moved, Button::new("History").min_size(size)).on_hover_text("Go back through the game with what was said").clicked() {
                self.open_history(self.table.game().played().len());
            }
        });
        ui.horizontal(|ui| {
            let size = size(4.0);
            if ui.add_sized(size, Button::new("Turn")).on_hover_text("Turns the board").clicked() {
                self.view.near = self.view.near.after(1);
            }
            MenuButton::from_button(Button::new("Arrows").min_size(size)).ui(ui, |ui| {
                ui.label("A knight goes");
                for way in Knight::ALL {
                    ui.radio_value(&mut self.view.knight, way, way.name());
                }
                ui.separator();
                ui.checkbox(&mut self.view.snap, "Snap to legal moves")
                    .on_hover_text("An arrow you draw from a piece ends on the nearest square it can go to");
            });
            self.reader.menu(ui, size, &self.table, &mut self.view.voices, &mut app.speech.own);
            MenuButton::from_button(Button::new("Game").min_size(size)).ui(ui, |ui| self.game_menu(ui, app));
        });
    }

    fn game_menu(&mut self, ui: &mut Ui, app: &mut ChessApp) {
        let dialog = || rfd::FileDialog::new().add_filter("Four-player games", &["quad"]);
        let moved = !self.table.game().played().is_empty();
        if ui.add_enabled(moved, Button::new("Save game…")).on_hover_text("With the players and everything they said, also in private").clicked() {
            let dialog = dialog().set_title("Save the game").set_file_name("Four players.quad");
            app.files.save(ui.ctx(), dialog, "The game", "quad", self.text());
            ui.close();
        }
        if ui.button("Open game…").on_hover_text("In a tab of its own").clicked() {
            app.files.open(ui.ctx(), dialog().set_title("Open a game"), "The game", |text| Ok(Filed::Quad(text.to_owned())));
            ui.close();
        }
        ui.separator();
        if ui.add_enabled(moved, Button::new("Copy PGN4")).on_hover_text("The moves as chess.com writes them, with what you can see of the talk").clicked() {
            ui.ctx().copy_text(self.table.pgn4());
            ui.close();
        }
        if ui.button("Copy FEN4").clicked() {
            ui.ctx().copy_text(self.table.game().position().fen4());
            ui.close();
        }
        ui.separator();
        ui.label("Start from a FEN4");
        ui.add(TextEdit::singleline(&mut self.fen).desired_width(320.0));
        if ui.button("Start").clicked() {
            let mode = self.table.mode();
            match Position::from_fen4(&self.fen).and_then(|p| Game::from_fen4_with_mode(&p.fen4(), mode)) {
                Ok(game) => {
                    self.restart(game);
                    self.fen.clear();
                }
                Err(why) => self.message = Some(why),
            }
            ui.close();
        }
    }

    fn options(&mut self, ui: &mut Ui) {
        let alone = !self.table.has_human();
        ui.horizontal_wrapped(|ui| {
            look::chip(ui, &mut self.view.chat, "Chat").on_hover_text("The sidebar with what the players say");
            look::chip(ui, &mut self.view.live, "Live review").on_hover_text("The engine judges each move as it is played. It knows of no deals");
            let mut lms = self.table.mode() == Mode::LastManStanding;
            let mode_chip = look::chip(ui, &mut lms, "Last man standing")
                .on_hover_text("Last king standing wins, instead of the most points");
            if mode_chip.changed() {
                self.table.set_mode(if lms { Mode::LastManStanding } else { Mode::Points });
            }
            if !alone {
                return;
            }
            let mut stepping = self.table.stepping();
            look::chip(ui, &mut stepping, "Move by move").on_hover_text("Every move waits for you");
            self.table.set_stepping(stepping);
            look::chip(ui, &mut self.view.ideas, "Idea arrows")
                .on_hover_text("Bold: mover's plan (dashed for expected moves). Slim with dot: responding players (dotted for others' moves)");
            let mut loose = !self.table.checked();
            look::chip(ui, &mut loose, "Allow illegal moves")
                .on_hover_text("Moves aren't checked: a piece goes wherever its player says. The agents aren't told");
            self.table.set_unchecked(loose);
        });
    }

    fn start_button(&mut self, ui: &mut Ui) {
        let steps = self.table.stepping() && !self.table.has_human() && self.table.game().end().is_none() && self.table.trouble().is_none();
        if !self.table.waiting() && !steps {
            return;
        }
        let label = match () {
            () if self.table.busy().is_some() => "Thinking…",
            () if self.table.game().played().is_empty() => "Start the game",
            () if steps => "Next move",
            () => "Continue the game",
        };
        let size = vec2(ui.available_width(), 38.0);
        let button = ui.add_enabled_ui(self.table.waiting(), |ui| ui.add_sized(size, look::main_button(label))).inner;
        let clicked = button.on_hover_text("Space or right arrow key. With Shift, what is said isn't read aloud").clicked();
        let key = !ui.ctx().egui_wants_keyboard_input() && ui.input(|i| i.key_pressed(Key::ArrowRight) || i.key_pressed(Key::Space));
        if clicked || key && self.table.waiting() {
            self.reader.stop();
            self.reader.mute(self.table.game().played().len() + 1, ui.input(|i| i.modifiers.shift));
            self.table.hold = false;
            self.table.advance();
            ui.ctx().request_repaint();
        }
    }

    fn problems(&mut self, ui: &mut Ui) {
        if let Some(why) = self.table.trouble().map(str::to_owned) {
            ui.colored_label(ui.visuals().error_fg_color, why);
            if ui.button("Try again").clicked() {
                self.table.retry();
            }
        }
        for why in self.reader.trouble().iter().chain(&self.message) {
            ui.colored_label(ui.visuals().warn_fg_color, why);
        }
    }

    fn open_history(&mut self, ply: usize) {
        self.reader.stop();
        self.board.clear();
        self.history = Some(History { ply, playing: None });
        self.go_to(ply, false);
    }

    /// Shows the game after this many turns. The game itself stays as it is.
    fn go_to(&mut self, ply: usize, read: bool) {
        let ply = ply.min(self.table.game().played().len());
        let Some(history) = &mut self.history else { return };
        history.ply = ply;
        self.reader.stop();
        if read {
            self.reader.read(&self.table, &self.view.voices, ply);
        }
    }

    /// The buttons and keys for going through the game.
    fn steps(&mut self, ui: &mut Ui) {
        let last = self.table.game().played().len();
        let Some(History { ply, playing }) = self.history else { return };
        let gap = ui.spacing().item_spacing.x;
        let size = vec2((ui.available_width() - 4.0 * gap) / 5.0, 30.0);
        let keys = !ui.ctx().egui_wants_keyboard_input();
        let pressed = |key| keys && ui.input(|i| i.key_pressed(key));
        let (left, right) = (pressed(Key::ArrowLeft), pressed(Key::ArrowRight) || pressed(Key::Space));
        let (home, end, escape) = (pressed(Key::Home), pressed(Key::End), pressed(Key::Escape));
        let mut to = None;
        let mut toggled = false;
        ui.horizontal(|ui| {
            let mut step = |label: &str, on: bool, key: bool, target: usize| {
                let clicked = ui.add_enabled(on, Button::new(label).min_size(size)).clicked();
                if on && (clicked || key) {
                    to = Some(target);
                }
            };
            step("First", ply > 0, home, 0);
            step("Back", ply > 0, left, ply.saturating_sub(1));
            step("Next", ply < last, right, ply + 1);
            step("Last", ply < last, end, last);
            let label = if playing.is_some() { "Stop" } else { "Play" };
            toggled = ui.add_enabled(ply < last || playing.is_some(), Button::new(label).min_size(size)).clicked();
        });
        let now = ui.input(|i| i.time);
        if let Some(to) = to {
            self.go_to(to, !ui.input(|i| i.modifiers.shift));
        }
        if let Some(history) = &mut self.history {
            if toggled {
                history.playing = playing.is_none().then_some(now);
            } else if to.is_some() {
                history.playing = playing.map(|_| now);
            } else if let Some(since) = playing {
                if self.reader.open() > 0 {
                    history.playing = Some(now);
                } else if ply >= last {
                    history.playing = None;
                } else if now - since >= PAUSE {
                    history.playing = Some(now);
                    self.go_to(ply + 1, true);
                }
                ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
            }
        }
        let size = vec2(ui.available_width(), 36.0);
        if ui.add_sized(size, look::main_button("Back to the game")).on_hover_text("Escape").clicked() || escape {
            self.history = None;
            self.reader.stop();
            self.board.jump(last);
        }
    }

    fn moves(&mut self, ui: &mut Ui) {
        let mut clicked = None;
        let shown = self.history.as_ref().map(|h| h.ply);
        let rated = self.view.live || self.table.game().end().is_some();
        ui.spacing_mut().item_spacing.y = 3.0;
        let mut ply = 0;
        for (n, round) in rounds(self.table.game()).into_iter().enumerate() {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 3.0;
                ui.add_sized([22.0, 18.0], egui::Label::new(RichText::new(format!("{}.", n + 1)).small().weak()));
                let width = (ui.available_width() - 9.0) / 4.0;
                for side in Side::ALL {
                    let Some(played) = round.iter().find(|p| p.by == side) else {
                        ui.allocate_exact_size(vec2(width, 18.0), Sense::hover());
                        continue;
                    };
                    ply += 1;
                    let text = RichText::new(&played.shown).small().color(color(side));
                    let button = Button::new(text).selected(false).small().truncate().fill(if shown == Some(ply) { look::LINE } else { Color32::TRANSPARENT });
                    let mut response = ui.add_sized([width, 18.0], button);
                    if let Some(judged) = self.review.of(ply).filter(|_| rated) {
                        ui.painter().circle_filled(response.rect.right_center() - vec2(5.0, 0.0), 3.0, verdict_color(judged.verdict));
                        response = response.on_hover_text(judged.verdict.name());
                    }
                    if response.clicked() {
                        clicked = Some(ply);
                    }
                }
            });
            for (side, why) in round.iter().flat_map(|p| &p.effects.fell) {
                ui.label(RichText::new(farewell(*side, *why, self.table.mode())).small().weak());
            }
        }
        if let Some(ply) = clicked {
            if self.history.is_none() {
                self.open_history(ply);
            }
            self.go_to(ply, true);
        }
    }
}

fn ordinal(place: usize) -> &'static str {
    match place {
        1 => "1st",
        2 => "2nd",
        3 => "3rd",
        _ => "4th",
    }
}

/// The contents of a panel can't move it.
fn inside(ui: &mut Ui, contents: impl FnOnce(&mut Ui)) {
    let space = ui.max_rect();
    contents(&mut ui.new_child(egui::UiBuilder::new().max_rect(space)));
    ui.expand_to_include_rect(space);
}

/// The player's icon, with a dot in the colour of its pieces.
fn avatar(ui: &mut Ui, seat: &Seat, color: Color32, size: f32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    paint_seat(ui.painter(), rect, seat);
    let radius = size * 0.15;
    ui.painter().circle(rect.right_bottom() - Vec2::splat(radius * 0.7), radius, color, Stroke::new(size * 0.05, OUTLINE));
}

fn paint_seat(painter: &egui::Painter, rect: Rect, seat: &Seat) {
    match seat.shared() {
        Some(seat) => paint_player(painter, rect, &seat),
        None => paint_engine(painter, rect),
    }
}
