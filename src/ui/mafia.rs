//! Shared-device Mafia. Only the unlocked seat can read its role or act.
mod agents;
use super::{art::paint_player, look};
use crate::player::Seat;
use Role::*;
use acrux::orbit::backend::BackendKind;
use egui::{RichText, Stroke, vec2};
use egui::{ScrollArea, TextEdit, Ui};

#[derive(Clone, Copy, PartialEq, Debug, Default)]
enum Role {
    #[default]
    Villager,
    Mafia,
    Doctor,
    Detective,
}

#[derive(Default)]
struct Player {
    name: String,
    agent: Option<BackendKind>,
    worker: Option<crate::player::Worker>,
    pin: String,
    role: Role,
    dead: bool,
    ready: bool,
    target: Option<usize>,
    reports: Vec<String>,
}

#[derive(Default, PartialEq, Debug)]
enum Phase {
    #[default]
    Lobby,
    Night,
    Day,
    Over,
}

struct Proposal {
    players: Vec<Player>,
    counts: [usize; 3],
}

pub(super) struct Table {
    proposal: Option<Proposal>,
    batch: Option<agents::Batch>,
    session: u64,
    players: Vec<Player>,
    counts: [usize; 3],
    phase: Phase,
    round: usize,
    messages: Vec<(Option<Role>, String)>,
    seat: Option<usize>,
    selected: usize,
    pin: String,
    error: String,
    private: bool,
    draft: String,
}

impl Default for Table {
    fn default() -> Self {
        let mut t = Self {
            proposal: None,
            batch: None,
            session: 0,
            players: vec![],
            counts: [1, 1, 1],
            phase: Phase::Lobby,
            round: 0,
            messages: vec![],
            seat: None,
            selected: 0,
            pin: String::new(),
            error: String::new(),
            private: false,
            draft: String::new(),
        };
        t.resize(7);
        t
    }
}

impl Table {
    fn resize(&mut self, n: usize) {
        self.players.resize_with(n, Player::default);
        for (i, p) in self.players.iter_mut().enumerate() {
            if p.name.is_empty() {
                p.name = format!("Player {}", i + 1)
            }
        }
    }
    fn valid(&self) -> bool {
        Self::valid_setup(&self.players, self.counts)
    }
    fn valid_setup(players: &[Player], counts: [usize; 3]) -> bool {
        counts[0] > 0
            && counts[0] * 2 < players.len()
            && counts.iter().sum::<usize>() <= players.len()
            && players.iter().enumerate().all(|(i, p)| {
                !p.name.trim().is_empty()
                    && players[..i]
                        .iter()
                        .all(|q| !q.name.trim().eq_ignore_ascii_case(p.name.trim()))
            })
    }
    fn edit_setup(&mut self) {
        self.lock();
        self.proposal = Some(Proposal {
            counts: self.counts,
            players: self
                .players
                .iter()
                .map(|p| Player {
                    name: p.name.clone(),
                    agent: p.agent,
                    ..Default::default()
                })
                .collect(),
        });
    }
    fn publish(&mut self, mut proposal: Proposal) {
        for (old, new) in self.players.iter_mut().zip(&mut proposal.players) {
            if old.name == new.name && old.agent == new.agent {
                new.pin = std::mem::take(&mut old.pin)
            }
        }
        self.selected = 0;
        self.players = proposal.players;
        self.counts = proposal.counts;
        self.messages
            .push((None, format!("Proposed setup · {}", self.summary())));
    }
    fn role_count(n: usize, role: &str) -> String {
        let suffix = if n == 1 { "" } else { "s" };
        format!("{n}\u{a0}{role}{suffix}")
    }
    fn summary(&self) -> String {
        let villagers = self.players.len().saturating_sub(self.counts.iter().sum());
        format!(
            "{} players · {} Mafia · {} · {} · {}",
            self.players.len(),
            self.counts[0],
            Self::role_count(self.counts[1], "doctor"),
            Self::role_count(self.counts[2], "detective"),
            Self::role_count(villagers, "villager")
        )
    }
    pub(super) fn lock(&mut self) {
        self.session += 1;
        self.seat = None;
        self.private = false;
        self.draft.clear();
        self.pin.clear();
        self.error.clear();
    }
    fn unlock(&mut self) {
        let p = &mut self.players[self.selected];
        if p.agent.is_some() || p.dead {
            return;
        }
        if self.phase == Phase::Lobby
            && p.pin.is_empty()
            && self.pin.len() >= 4
            && self.pin.bytes().all(|b| b.is_ascii_digit())
        {
            p.pin = self.pin.clone();
        }
        if !p.pin.is_empty() && self.pin == p.pin {
            self.lock();
            self.seat = Some(self.selected)
        } else {
            self.error = "Check your PIN (at least four digits).".into();
            self.pin.clear()
        }
    }
    fn start(&mut self) {
        if self.phase != Phase::Lobby
            || !self.valid()
            || self
                .players
                .iter()
                .any(|p| p.agent.is_none() && p.pin.is_empty())
        {
            return;
        }
        let mut order: Vec<_> = (0..self.players.len()).collect();
        for i in (1..order.len()).rev() {
            let limit = u32::MAX - u32::MAX % (i as u32 + 1);
            let j = loop {
                let Ok(r) = getrandom::u32() else {
                    self.error = "Couldn't shuffle. Try again.".into();
                    return;
                };
                if r < limit {
                    break r as usize % (i + 1);
                }
            };
            order.swap(i, j);
        }
        let mut seats = order.into_iter();
        for (role, n) in [Mafia, Doctor, Detective].into_iter().zip(self.counts) {
            for p in seats.by_ref().take(n) {
                self.players[p].role = role
            }
        }

        self.round = 1;
        self.phase = Phase::Night;
        self.lock();
    }
    fn channel(&self) -> Option<Role> {
        let role = self.players[self.seat?].role;
        (role != Villager).then_some(role)
    }
    fn send(&mut self) {
        let Some(i) = self.seat else { return };
        let p = &self.players[i];
        if p.dead || self.draft.trim().is_empty() {
            return;
        }
        let room = if self.private {
            let Some(r) = self.channel() else { return };
            Some(r)
        } else {
            if self.phase == Phase::Night {
                return;
            }
            None
        };
        self.messages
            .push((room, format!("{} · {}", p.name, self.draft.trim())));
        self.draft.clear();
    }
    fn legal(&self, i: usize, j: usize) -> bool {
        let p = &self.players[i];
        let q = &self.players[j];
        !p.dead
            && !p.ready
            && !q.dead
            && match self.phase {
                Phase::Day => i != j,
                Phase::Night => match p.role {
                    Mafia => q.role != Mafia,
                    Doctor => true,
                    Detective => i != j,
                    Villager => false,
                },
                _ => false,
            }
    }
    fn submit(&mut self, target: Option<usize>) {
        let Some(i) = self.seat else { return };
        if !matches!(self.phase, Phase::Night | Phase::Day)
            || self.players[i].dead
            || self.players[i].ready
            || target.is_some_and(|j| !self.legal(i, j))
        {
            return;
        }
        self.lock();
        self.commit_action(i, target);
    }
    fn commit_action(&mut self, i: usize, target: Option<usize>) {
        self.players[i].target = target;
        self.players[i].ready = true;
        if self.players.iter().all(|p| p.dead || p.ready) {
            self.resolve()
        }
    }
    fn resolve(&mut self) {
        let night = self.phase == Phase::Night;
        let mut votes = vec![0; self.players.len()];
        for i in 0..self.players.len() {
            let p = &self.players[i];
            let Some(j) = p.target else { continue };
            if !night || p.role == Mafia {
                votes[j] += 1
            } else if p.role == Detective {
                let q = &self.players[j];
                let report = format!(
                    "Night {} · {} is {}.",
                    self.round,
                    q.name,
                    if q.role == Mafia {
                        "Mafia"
                    } else {
                        "not Mafia"
                    }
                );
                self.players[i].reports.push(report);
            }
        }
        let max = *votes.iter().max().unwrap();
        let mut top = (0..votes.len()).filter(|&j| votes[j] == max);
        let victim = top.next().filter(|&j| {
            max > 0
                && top.next().is_none()
                && !(night
                    && self
                        .players
                        .iter()
                        .any(|p| p.role == Doctor && p.target == Some(j)))
        });
        let result = if let Some(j) = victim {
            self.players[j].dead = true;
            format!("{} was eliminated.", self.players[j].name)
        } else {
            "No elimination.".into()
        };
        self.messages
            .push((None, format!("{:?} {} · {result}", self.phase, self.round)));
        for p in &mut self.players {
            p.ready = false;
            p.target = None
        }
        let living = self.players.iter().filter(|p| !p.dead);
        let m = living.clone().filter(|p| p.role == Mafia).count();
        if m == 0 || m * 2 >= living.count() {
            self.phase = Phase::Over;
            self.messages.push((
                None,
                if m == 0 { "Town wins!" } else { "Mafia wins!" }.into(),
            ));
        } else if night {
            self.phase = Phase::Day
        } else {
            self.phase = Phase::Night;
            self.round += 1
        }
    }
    pub(super) fn show(&mut self, ui: &mut Ui, available: &[(BackendKind, bool)]) {
        super::side_panel("mafia-side", ui, |ui| {
            let title = match self.phase {
                Phase::Lobby if self.proposal.is_some() => "Game setup".into(),
                Phase::Lobby => "Lobby".into(),
                Phase::Over => "Game over".into(),
                _ => format!("{:?} {}", self.phase, self.round),
            };
            ui.heading(format!("Mafia  ·  {title}"));
            ScrollArea::vertical()
                .id_salt(("controls", self.session, self.proposal.is_some()))
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    self.body(ui, available);
                });
        });
        egui::CentralPanel::default()
            .frame(super::backdrop())
            .show(ui, |ui| {
                look::card().show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.heading(if self.phase == Phase::Lobby {
                        "Pre-game discussion"
                    } else {
                        "Table talk"
                    });
                    ui.weak(self.summary());
                    ui.separator();
                    self.chat(ui);
                });
            });
    }

    fn primary(ui: &mut Ui, label: &str, enabled: bool) -> bool {
        ui.add_enabled(
            enabled,
            look::main_button(label).min_size(vec2(ui.available_width(), 36.)),
        )
        .clicked()
    }

    fn portrait(ui: &mut Ui, player: &Player) {
        let seat = player.agent.map_or(Seat::Human, Seat::agent);
        let (rect, _) = ui.allocate_exact_size(vec2(34., 34.), egui::Sense::hover());
        paint_player(ui.painter(), rect, &seat);
    }

    fn player_cards(&mut self, ui: &mut Ui) {
        let lobby = self.phase == Phase::Lobby;
        for i in 0..self.players.len() {
            let p = &self.players[i];
            let selected = self
                .seat
                .map_or(self.selected == i && p.agent.is_none() && !p.dead, |seat| {
                    seat == i
                });
            let edge = if selected {
                look::WHITE
            } else {
                egui::Color32::TRANSPARENT
            };
            let selectable =
                self.seat.is_none() && !p.dead && p.agent.is_none() && self.phase != Phase::Over;
            let response = look::card()
                .inner_margin(egui::Margin::symmetric(9, 7))
                .stroke(Stroke::new(1.5, edge))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        Self::portrait(ui, p);
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 2.;
                            ui.add(
                                egui::Label::new(RichText::new(&p.name).font(look::semibold(13.5)))
                                    .truncate(),
                            );
                            let status = if self.phase == Phase::Over {
                                format!("{:?}", p.role)
                            } else if p.dead {
                                "Out".into()
                            } else if self.seat == Some(i) && !lobby {
                                format!("{:?}", p.role)
                            } else if lobby {
                                if p.agent.is_some() || !p.pin.is_empty() {
                                    "Joined"
                                } else {
                                    "Open"
                                }
                                .to_string()
                            } else if p.ready {
                                "Submitted".into()
                            } else {
                                "Waiting".into()
                            };
                            ui.weak(format!(
                                "{}  ·  {status}",
                                p.agent.map_or("Human", |k| k.label())
                            ));
                        });
                    });
                })
                .response;
            if selectable {
                let click = ui
                    .interact(
                        response.rect,
                        response.id.with(("pick", i)),
                        egui::Sense::click(),
                    )
                    .on_hover_cursor(egui::CursorIcon::PointingHand);
                click.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &p.name));
                if click.clicked() {
                    self.selected = i;
                    self.lock()
                }
            }
        }
    }

    fn body(&mut self, ui: &mut Ui, available: &[(BackendKind, bool)]) {
        if let Some(mut draft) = self.proposal.take() {
            let mut n = draft.players.len();
            if ui
                .add(egui::Slider::new(&mut n, 3..=30).text("Players"))
                .changed()
            {
                draft.players.truncate(n);
                while draft.players.len() < n {
                    draft.players.push(Player {
                        name: format!("Player {}", draft.players.len() + 1),
                        ..Default::default()
                    });
                }
            }
            for (count, label) in draft
                .counts
                .iter_mut()
                .zip(["Mafia", "Doctors", "Detectives"])
            {
                ui.add(egui::Slider::new(count, 0..=n).text(label));
            }
            ui.label(Self::role_count(
                n.saturating_sub(draft.counts.iter().sum()),
                "villager",
            ));
            let valid = Self::valid_setup(&draft.players, draft.counts);
            if !valid {
                ui.colored_label(ui.visuals().warn_fg_color,"Use unique names, fit all roles and keep Mafia between one and less than half the table.");
            }
            ui.weak("Renamed or reassigned seats will need to join again.");
            if Self::primary(ui, "Post setup to chat", valid) {
                self.publish(draft);
                return;
            }
            if ui.button("Cancel").clicked() {
                return;
            }
            Self::roster(&mut draft.players, ui, available);
            self.proposal = Some(draft);
            return;
        }
        if self.phase == Phase::Over {
            ui.heading(&self.messages.last().unwrap().1);
            if Self::primary(ui, "Play again", true) {
                for p in &mut self.players {
                    *p = Player {
                        name: p.name.clone(),
                        agent: p.agent,
                        ..Default::default()
                    }
                }
                self.phase = Phase::Lobby;
                self.round = 0;
                self.messages.clear();
                self.lock();
                return;
            }
            self.player_cards(ui);
            return;
        }
        if let Some(i) = self.seat {
            ui.horizontal_wrapped(|ui| {
                ui.heading(&self.players[i].name);
                if self.phase != Phase::Lobby {
                    ui.strong(format!("{:?}", self.players[i].role));
                }
                if ui.button("Lock & pass").clicked() {
                    self.lock()
                }
            });
            if self.seat.is_none() {
                return;
            }
            for report in &self.players[i].reports {
                ui.label(report);
            }
            if self.phase == Phase::Lobby {
                self.player_cards(ui);
                return;
            }
            ui.separator();
            if self.players[i].ready {
                ui.label("Action submitted.");
                self.player_cards(ui);
                return;
            }
            ui.strong(match (&self.phase, self.players[i].role) {
                (Phase::Day, _) => "Vote to eliminate. Highest vote wins. Ties spare everyone.",
                (_, Mafia) => "Vote for a victim. Tied votes cancel the attack.",
                (_, Doctor) => "Protect one player tonight.",
                (_, Detective) => "Investigate one player tonight.",
                _ => "You have no night action.",
            });
            ui.horizontal_wrapped(|ui| {
                for j in 0..self.players.len() {
                    if self.legal(i, j) && ui.button(&self.players[j].name).clicked() {
                        self.submit(Some(j));
                        return;
                    }
                }
                if ui.button("Skip & pass").clicked() {
                    self.submit(None)
                }
            });
            if self.seat.is_some() {
                self.player_cards(ui);
            }
        } else {
            let lobby = self.phase == Phase::Lobby;
            if lobby && self.batch.is_none() {
                if ui.button("Edit setup").clicked() {
                    self.edit_setup();
                    return;
                }
            }
            if self.players.iter().any(|p| p.agent.is_some()) {
                self.agent_controls(ui);
                if self.batch.is_some() {
                    return;
                }
            }
            if lobby {
                ui.weak("Choose a seat and set a disposable PIN to join.");
                let ready = self
                    .players
                    .iter()
                    .all(|p| p.agent.is_some() || !p.pin.is_empty());
                if Self::primary(ui, "Deal roles & start", ready) {
                    self.start();
                    return;
                }
            } else {
                ui.weak("Everyone takes a turn. Return to chat until the phase ends.");
            }
            let p = &self.players[self.selected];
            if !p.dead && p.agent.is_none() {
                let unlock = look::card()
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.strong(&p.name);
                        ui.horizontal(|ui| {
                            let edit = ui.add(
                                TextEdit::singleline(&mut self.pin)
                                    .desired_width(150.)
                                    .password(true)
                                    .hint_text("PIN")
                                    .char_limit(12)
                                    .id_salt(("pin", self.session)),
                            );
                            ui.button(if p.pin.is_empty() {
                                "Set PIN & join"
                            } else {
                                "Unlock"
                            })
                            .clicked()
                                || edit.lost_focus()
                                    && ui.input(|i| i.key_pressed(egui::Key::Enter))
                        })
                        .inner
                    })
                    .inner;
                if unlock {
                    self.unlock()
                }
            }
            if !self.error.is_empty() {
                ui.colored_label(ui.visuals().warn_fg_color, &self.error);
            }
            ui.weak("Quitting clears the table.");
            self.player_cards(ui);
        }
    }
    fn chat(&mut self, ui: &mut Ui) {
        let role = self.channel();
        ui.horizontal_wrapped(|ui| {
            if ui.selectable_label(!self.private, "Town chat").clicked() {
                self.private = false;
                self.draft.clear()
            }
            if let Some(r) = role
                && ui
                    .selectable_label(self.private, format!("{r:?} chat"))
                    .clicked()
            {
                self.private = true;
                self.draft.clear()
            }
        });
        let room = role.filter(|_| self.private);
        if let Some(r) = room {
            ui.label(
                self.players
                    .iter()
                    .filter(|p| p.role == r)
                    .map(|p| p.name.as_str())
                    .collect::<Vec<_>>()
                    .join(", "),
            );
        }
        let writable = self.seat.is_some() && (self.phase != Phase::Night || self.private);
        let height = (ui.available_height() - 44.).max(60.);
        ScrollArea::vertical()
            .id_salt(("log", self.session, self.private))
            .max_height(height)
            .auto_shrink([false, false])
            .stick_to_bottom(true)
            .show(ui, |ui| {
                if self.messages.iter().all(|(to, _)| *to != room) {
                    ui.weak(if self.phase == Phase::Lobby {
                        "Discuss the player list and roles here before the deal."
                    } else {
                        "No messages yet."
                    });
                }
                for (to, msg) in &self.messages {
                    if *to == room {
                        ui.label(msg);
                    }
                }
            });
        if !writable {
            ui.weak(if self.phase == Phase::Night {
                "Town chat opens at dawn."
            } else if self.phase == Phase::Over {
                "Game over"
            } else {
                "Join or unlock a seat to write."
            });
            return;
        }
        ui.horizontal(|ui| {
            let edit = ui.add(
                TextEdit::singleline(&mut self.draft)
                    .id_salt(("draft", self.session, self.private))
                    .desired_width((ui.available_width() - 75.).max(80.))
                    .hint_text("Message")
                    .char_limit(500),
            );
            if ui.button("Send").clicked()
                || edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))
            {
                self.send();
                edit.request_focus();
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sidebar_at_minimum_window_size() {
        use egui_kittest::{Harness, kittest::Queryable};
        let mut table = Table::default();
        let mut h = Harness::builder()
            .with_context_setup(look::install)
            .with_size([760., 520.])
            .build_ui(|ui| table.show(ui, &[]));
        h.run_steps(4);
        let chat = h.get_by_label("Pre-game discussion").rect();
        let join = h.get_by_label("Set PIN & join").rect();
        assert!(chat.right() < join.left() && join.right() <= 760.);
        if let Some(dir) = std::env::var_os("SHOTS") {
            h.render()
                .unwrap()
                .save(std::path::Path::new(&dir).join("mafia-lobby.png"))
                .unwrap();
        }
        let card = h
            .get_all_by_label("Player 2")
            .max_by(|a, b| a.rect().width().total_cmp(&b.rect().width()))
            .unwrap();
        card.click();
        h.run_steps(4);
        drop(h);
        assert_eq!(table.selected, 1);
    }

    #[test]
    fn lobby_and_deal() {
        let mut t = Table::default();
        t.counts = [4, 1, 1];
        assert!(!t.valid());
        t.counts = [2, 2, 2];
        t.phase = Phase::Lobby;
        t.start();
        assert_eq!(t.phase, Phase::Lobby);
        for i in 0..7 {
            t.selected = i;
            t.pin = format!("123{i}");
            t.unlock();
            assert_eq!(t.channel(), None);
            t.draft = "hello".into();
            t.send();
            t.lock();
        }
        t.start();
        assert_eq!(t.phase, Phase::Night);
        assert_eq!(t.messages.len(), 7);
        for r in [Mafia, Doctor, Detective] {
            assert_eq!(t.players.iter().filter(|p| p.role == r).count(), 2)
        }
        t.pin = "1230".into();
        t.unlock();
        assert_eq!(t.seat, None);
    }
    #[test]
    fn protection_investigation_and_vote() {
        let mut t = Table::default();
        t.resize(4);
        t.phase = Phase::Night;
        for (i, r) in [Mafia, Doctor, Detective, Villager].into_iter().enumerate() {
            t.players[i].role = r;
        }
        for (i, target) in [Some(3), Some(3), Some(0), None].into_iter().enumerate() {
            t.seat = Some(i);
            t.submit(target);
            assert_eq!(t.seat, None)
        }
        assert_eq!(t.phase, Phase::Day);
        assert!(!t.players[3].dead);
        assert!(t.players[2].reports[0].contains("is Mafia"));
        for i in 0..4 {
            t.seat = Some(i);
            t.submit(if i == 0 { None } else { Some(0) })
        }
        assert_eq!(t.phase, Phase::Over);
        assert_eq!(t.messages.last().unwrap().1, "Town wins!");
    }
    #[test]
    fn only_members_see_role_chat() {
        use egui_kittest::{Harness, kittest::Queryable};
        let mut t = Table::default();
        t.phase = Phase::Night;
        for (i, r) in [Mafia, Doctor, Detective, Villager].into_iter().enumerate() {
            t.players[i].role = r;
            t.seat = Some(i);
            t.private = true;
            t.draft = format!("secret{i}");
            t.send();
            t.lock();
        }
        assert_eq!(t.messages.len(), 3);
        for i in 0..4 {
            t.seat = Some(i);
            t.private = i != 3;
            let mut h = Harness::builder()
                .with_context_setup(look::install)
                .with_size([960., 700.])
                .build_ui(|ui| t.show(ui, &[]));
            h.run_steps(3);
            for (j, name) in ["Mafia chat", "Doctor chat", "Detective chat"]
                .iter()
                .enumerate()
            {
                assert_eq!(h.query_by_label(name).is_some(), i == j);
                assert_eq!(
                    h.query_by_label_contains(&format!("secret{j}")).is_some(),
                    i == j
                );
            }
        }
    }
}
