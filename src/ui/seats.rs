//! Who plays each side, and their settings.

use super::board::{DARK, LIGHT};
use super::look::{self, OUTLINE, WHITE};
use super::art::{paint_icon, paint_player};
use super::{ChessApp, engine_seat};
use crate::player::engine::skill;
use crate::game::Skill;
use crate::game::{Game, Piece, color_name};
use crate::player::Seat;
use crate::player::agent::efforts;
use acrux::orbit::backend::BackendKind;
use crate::table::Voice;
use cozy_chess::Color;
use egui::{
    Align, Align2, Color32, ComboBox, DragValue, Layout, Rect, RichText, Role, Sense, Spinner, Stroke, TextEdit, TextStyle, Ui,
    UiBuilder, Vec2, WidgetInfo, vec2,
};

/// What an engine starts at when its strength is limited.
const ELO: u32 = 1600;

impl ChessApp {
    pub(super) fn seat_card(&mut self, ui: &mut Ui, side: Color) {
        let old = self.table.seat(side).clone();
        let mut seat = old.clone();
        let turn = self.table.game.turn() == side && self.table.game.outcome().is_none();
        let edge = if turn { WHITE } else { Color32::TRANSPARENT };
        look::card().stroke(Stroke::new(1.5, edge)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                avatar(ui, &seat, side, 44.0);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 3.0;
                    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 16.0), Sense::hover());
                    let mut head = ui.new_child(UiBuilder::new().max_rect(row).layout(Layout::left_to_right(Align::Center)));
                    let label = head.label(RichText::new(color_name(side)).small().weak());
                    material(&mut head, &self.table.game, side);
                    head.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if self.table.busy() == Some(side) {
                            ui.add(Spinner::new().size(12.0).color(WHITE));
                        }
                        let eval = &self.table.live(side).eval;
                        if matches!(seat, Seat::Engine { .. }) && !eval.is_empty() {
                            ui.label(RichText::new(eval).small().weak());
                        }
                    });
                    ui.horizontal(|ui| {
                        let menu = ui.scope(|ui| {
                            ui.set_max_width(138.0);
                            self.player_menu(ui, side, &mut seat)
                        });
                        menu.inner.labelled_by(label.id);
                        if let Seat::Agent { kind, model, .. } = &mut seat {
                            model_menu(ui, &self.table, side as usize, *kind, model);
                        } else if matches!(seat, Seat::Engine { .. }) {
                            self.voice_menu(ui, side);
                        }
                    });
                });
            });
            self.agent_settings(ui, side, &mut seat);
            if let Seat::Engine { path, millis, elo, .. } = &mut seat {
                ui.horizontal(|ui| {
                    let mut seconds = *millis as f64 / 1000.0;
                    ui.weak("Think");
                    let drag = DragValue::new(&mut seconds).range(0.05..=60.0).speed(0.05).max_decimals(2).suffix(" s");
                    if ui.add(drag).changed() {
                        *millis = (seconds * 1000.0).round() as u64;
                    }
                    // Less time is the only way to weaken it.
                    if skill(path) == Skill::Any {
                        return;
                    }
                    let mut limited = elo.is_some();
                    if ui.checkbox(&mut limited, "Limit strength").changed() {
                        *elo = limited.then_some(ELO);
                    }
                    if let Some(elo) = elo {
                        ui.add(DragValue::new(elo).range(500..=3500).speed(5).suffix(" Elo"));
                    }
                });
            }
        });
        if seat != old {
            self.seat_player(side, seat);
        }
    }

    /// How hard an agent thinks and how it is to play.
    fn agent_settings(&mut self, ui: &mut Ui, side: Color, seat: &mut Seat) {
        let draft = &mut self.styles[side as usize];
        let focused = agent_options(ui, &self.table, side as usize, seat, draft, color_name(side), "Playstyle, e.g. bold gambits");
        // Not at every letter: a prepared move is made again for a new style.
        if matches!(seat, Seat::Agent { .. }) && !focused && self.table.style(side) != *draft {
            self.table.set_style(side, draft.clone());
        }
    }

    /// Which model speaks for the engine.
    fn voice_menu(&mut self, ui: &mut Ui, side: Color) {
        let name = |voice| match voice {
            Voice::Auto => "Automatic",
            Voice::Agent(kind) => kind.label(),
            Voice::Off => "Nobody",
        };
        let mut voice = self.table.voice();
        let shown = format!("Voice: {}", name(voice));
        let menu = ComboBox::from_id_salt(("voice", side as usize)).selected_text(shown).width(ui.available_width()).truncate();
        let menu = menu.width(ui.available_width()).truncate().show_ui(ui, |ui| {
                ui.selectable_value(&mut voice, Voice::Auto, name(Voice::Auto)).on_hover_text(
                    "The opponent's model, or else the first agent installed. In a session of its own, so the \
                     opponent doesn't learn the engine's plan",
                );
                for (kind, installed) in &self.agents {
                    if *installed {
                        ui.selectable_value(&mut voice, Voice::Agent(*kind), kind.label());
                    }
                }
                ui.selectable_value(&mut voice, Voice::Off, name(Voice::Off));
            });
        menu.response.on_hover_text("The model that speaks for the engine");
        self.table.set_voice(voice);
    }

    /// Two machines start only when told to, since agents cost usage. Once they play, another model
    /// or thinking time doesn't stop them.
    pub(super) fn seat_player(&mut self, side: Color, seat: Seat) {
        let had_human = self.table.has_human();
        self.table.set_seat(side, seat);
        if self.table.has_human() {
            self.table.paused = false;
        } else if had_human {
            self.table.paused = true;
        }
    }

    fn player_menu(&mut self, ui: &mut Ui, side: Color, seat: &mut Seat) -> egui::Response {
        let shown = match &*seat {
            Seat::Human => "You".to_owned(),
            Seat::Agent { kind, .. } => kind.label().to_owned(),
            Seat::Engine { name, .. } => name.clone(),
        };
        let menu = ComboBox::from_id_salt(("player", side as usize)).selected_text(shown).width(130.0).truncate();
        let menu = menu.show_ui(ui, |ui| {
            human_and_agents(ui, seat, &self.agents, "You");
            ui.separator();
            ui.weak("Engines");
            for found in &self.engines {
                let on = matches!(&*seat, Seat::Engine { path, .. } if *path == found.path);
                if ui.selectable_label(on, &found.name).clicked() && !on {
                    *seat = engine_seat(found);
                }
            }
            self.install_button(ui);
            if ui.button("Add a UCI engine…").clicked() {
                let (tx, ctx) = (self.picked.0.clone(), ui.ctx().clone());
                std::thread::spawn(move || {
                    if let Some(path) = rfd::FileDialog::new().set_title("Choose a UCI engine").pick_file() {
                        let _ = tx.send((side, path));
                        ctx.request_repaint();
                    }
                });
                ui.close();
            }
        });
        menu.response
    }
}

/// The player's icon, with a dot in the colour of its pieces.
pub(super) fn avatar(ui: &mut Ui, seat: &Seat, side: Color, size: f32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    paint_player(ui.painter(), rect, seat);
    let radius = size * 0.15;
    let dot = rect.right_bottom() - Vec2::splat(radius * 0.7);
    let fill = if side == Color::White { WHITE } else { OUTLINE };
    ui.painter().circle(dot, radius, fill, Stroke::new(size * 0.05, if side == Color::White { OUTLINE } else { WHITE }));
}

/// The pieces `side` has taken, and by how many points it leads or is behind.
fn material(ui: &mut Ui, game: &Game, side: Color) {
    const SIZE: f32 = 16.0;
    let (taken, lead) = (game.taken(side), game.lead(side));
    let (row, response) = ui.allocate_exact_size(vec2(190.0, SIZE), Sense::hover());
    let text = describe(game, side, &taken, lead);
    response.widget_info(|| WidgetInfo::labeled(Role::Label, true, &text));

    // Equal pieces overlap, so that all fifteen fit.
    let mut x = 3.0;
    let mut spots = Vec::new();
    for (i, piece) in taken.iter().enumerate() {
        if i > 0 {
            x += match (taken[i - 1] == *piece, piece) {
                (true, Piece::Pawn) => 9.0,
                (true, _) => 12.0,
                _ => 15.0,
            };
        }
        spots.push((x, *piece));
    }
    let mut end = row.left();
    if !taken.is_empty() {
        // The square's colour on which these pieces show up best.
        let square = if side == Color::White { LIGHT } else { DARK };
        let back = Rect::from_min_size(row.min, vec2(x + SIZE + 3.0, SIZE));
        ui.painter().rect_filled(back, 4.0, square);
        end = back.right() + 6.0;
        for (x, piece) in spots {
            paint_icon(ui.painter(), row.min + vec2(x, 0.0), SIZE, piece, !side, game.start().kinds());
        }
    }
    if lead != 0 {
        let font = TextStyle::Small.resolve(ui.style());
        let color = if lead > 0 { ui.visuals().strong_text_color() } else { ui.visuals().weak_text_color() };
        ui.painter().text(egui::pos2(end, row.center().y), Align2::LEFT_CENTER, format!("{lead:+}"), font, color);
    }
}

fn describe(game: &Game, side: Color, taken: &[Piece], lead: i32) -> String {
    let list: Vec<_> = taken.iter().map(|p| game.board().name(*p)).collect();
    let list = if list.is_empty() { "nothing".to_owned() } else { list.join(", ") };
    let ahead = match lead {
        0 => String::new(),
        1.. => format!("; ahead by {lead}"),
        _ => format!("; behind by {}", -lead),
    };
    format!("{} has taken: {list}{ahead}", color_name(side))
}

pub(super) fn human_and_agents(ui: &mut Ui, seat: &mut Seat, agents: &[(BackendKind, bool)], human: &str) {
    if ui.selectable_label(*seat == Seat::Human, human).clicked() {
        *seat = Seat::Human;
    }
    ui.separator();
    ui.weak("Agents");
    for (kind, installed) in agents {
        let on = matches!(&*seat, Seat::Agent { kind: k, .. } if k == kind);
        let row = ui.add_enabled(*installed, egui::Button::selectable(on, kind.label()));
        if row.on_disabled_hover_text("Not installed").clicked() && !on {
            *seat = Seat::agent(*kind);
        }
    }
}

pub(super) fn model_menu(ui: &mut Ui, table: &crate::table::Table, index: usize, kind: BackendKind, model: &mut Option<String>) -> egui::Response {
    let models = table.models(kind);
    let shown = model.as_ref().map_or("Default model", |id| {
        models.iter().find(|m| m.id == *id).map_or(id.as_str(), |m| m.name.as_str())
    });
    let menu = ComboBox::from_id_salt(("model", index)).selected_text(shown);
    let menu = menu.width(ui.available_width()).truncate().show_ui(ui, |ui| {
        ui.selectable_value(model, None, "Default model");
        for m in models {
            ui.selectable_value(model, Some(m.id.clone()), &m.name).on_hover_text(&m.description);
        }
    });
    menu.response.on_hover_text("Model")
}

/// Returns whether the playstyle is still being edited.
pub(super) fn agent_options(ui: &mut Ui, table: &crate::table::Table, index: usize, seat: &mut Seat,
    draft: &mut String, name_label: &str, hint: &str) -> bool {
    let Seat::Agent { kind, model, effort } = seat else { return false };
    let levels = efforts(*kind, model.as_deref(), table.models(*kind));
    if effort.as_ref().is_some_and(|e| !levels.contains(e)) {
        *effort = None;
    }
    ui.horizontal(|ui| {
        let name = |level: &str| match level {
            "xhigh" => "Extra high".to_owned(),
            _ => level[..1].to_uppercase() + &level[1..],
        };
        let shown = effort.as_deref().map_or("Effort".to_owned(), |e| format!("Effort: {}", name(e)));
        ui.add_enabled_ui(!levels.is_empty(), |ui| {
            let menu = ComboBox::from_id_salt(("effort", index)).selected_text(shown).width(130.0);
            let menu = menu.show_ui(ui, |ui| {
                ui.selectable_value(effort, None, "Default");
                for level in &levels {
                    ui.selectable_value(effort, Some(level.clone()), name(level));
                }
            });
            let why = if *kind == BackendKind::Agy && model.is_none() { "Choose a model first" } else { "This model has no effort setting" };
            menu.response.widget_info(|| WidgetInfo::labeled(Role::ComboBox, !levels.is_empty(), format!("{name_label} effort")));
            menu.response.on_hover_text("How hard it thinks. More takes longer and uses more of your plan").on_disabled_hover_text(why);
        });
        let field = ui.add(TextEdit::multiline(draft).desired_rows(1).desired_width(f32::INFINITY).hint_text(hint));
        let about = format!("{name_label}'s playstyle");
        field.widget_info(|| WidgetInfo::labeled(Role::MultilineTextInput, true, &about));
        field.on_hover_text("Tells this player how to play. Its opponent doesn't see it").has_focus()
    }).inner
}
