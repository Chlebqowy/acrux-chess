//! Shared-device Mafia. Only the unlocked seat can read its role or act.
mod agents;
use Role::*;
use acrux::orbit::backend::BackendKind;
use egui::{Button, ScrollArea, TextEdit, Ui};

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
    fn summary(&self) -> String {
        format!(
            "{} players   ·   {} Mafia   ·   {} doctors   ·   {} detectives   ·   {} villagers",
            self.players.len(),
            self.counts[0],
            self.counts[1],
            self.counts[2],
            self.players.len().saturating_sub(self.counts.iter().sum())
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
        egui::CentralPanel::default().show(ui, |ui| {
            ui.heading(format!(
                "Mafia  ·  {:?} {}",
                self.phase,
                if self.round == 0 {
                    String::new()
                } else {
                    self.round.to_string()
                }
            ));
            ui.weak("Pass and play on this device. Closing the game or quitting clears the table.");
            ui.separator();
            ScrollArea::vertical().show(ui, |ui| self.body(ui, available));
        });
    }
    fn body(&mut self, ui: &mut Ui, available: &[(BackendKind, bool)]) {
        ui.label(self.summary());
        if let Some(mut draft) = self.proposal.take() {
            self.public_log(ui);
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
            ui.label(format!(
                "{} villagers",
                n.saturating_sub(draft.counts.iter().sum())
            ));
            let valid = Self::valid_setup(&draft.players, draft.counts);
            if !valid {
                ui.colored_label(ui.visuals().warn_fg_color,"Use unique names, fit all roles and keep Mafia between one and less than half the table.");
            }
            ui.weak("Renamed or reassigned seats will need to join again.");
            if ui
                .add_enabled(valid, Button::new("Post setup to chat"))
                .clicked()
            {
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
            self.public_log(ui);
            ui.heading(&self.messages.last().unwrap().1);
            for p in &self.players {
                ui.label(format!("{} · {:?}", p.name, p.role));
            }
            if ui.button("Play again").clicked() {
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
            }
            return;
        }
        if let Some(i) = self.seat {
            ui.horizontal(|ui| {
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
            self.chat(ui);
            if self.phase == Phase::Lobby {
                return;
            }
            ui.separator();
            if self.players[i].ready {
                ui.label("Action submitted.");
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
        } else {
            let lobby = self.phase == Phase::Lobby;
            if lobby && self.batch.is_none() {
                if ui.button("Edit setup").clicked() {
                    self.edit_setup();
                    return;
                }
                ui.label("Discuss the setup in town chat. Change the proposal here before dealing roles.");
            }
            self.public_log(ui);
            if self.players.iter().any(|p| p.agent.is_some()) {
                self.agent_controls(ui);
                if self.batch.is_some() {
                    return;
                }
            }
            if lobby {
                ui.label("Choose your name and set a new PIN to join pre-game chat. Use a disposable PIN.");
                if ui
                    .add_enabled(
                        self.players
                            .iter()
                            .all(|p| p.agent.is_some() || !p.pin.is_empty()),
                        Button::new("Deal roles & start"),
                    )
                    .clicked()
                {
                    self.start();
                    return;
                }
            } else {
                ui.label("Everyone takes a turn. A check marks a submitted action. You can return to chat until the phase ends.");
            }
            ui.horizontal_wrapped(|ui| {
                for i in 0..self.players.len() {
                    let p = &self.players[i];
                    let status = if p.dead {
                        " · out"
                    } else if p.ready || lobby && !p.pin.is_empty() {
                        " ✓"
                    } else {
                        ""
                    };
                    if ui
                        .add_enabled(
                            !p.dead && p.agent.is_none(),
                            Button::selectable(
                                self.selected == i,
                                format!(
                                    "{}{}{status}",
                                    p.name,
                                    p.agent
                                        .map_or(String::new(), |k| format!(" · {}", k.label()))
                                ),
                            ),
                        )
                        .clicked()
                    {
                        self.selected = i;
                        self.lock()
                    }
                }
            });
            if self.players[self.selected].dead || self.players[self.selected].agent.is_some() {
                return;
            }
            ui.horizontal(|ui| {
                let p = &self.players[self.selected];
                ui.label(&p.name);
                ui.add(
                    TextEdit::singleline(&mut self.pin)
                        .password(true)
                        .hint_text("PIN")
                        .char_limit(12)
                        .id_salt(("pin", self.session)),
                );
                if ui
                    .button(if p.pin.is_empty() {
                        "Set PIN & join"
                    } else {
                        "Unlock"
                    })
                    .clicked()
                {
                    self.unlock()
                }
            });
            ui.colored_label(ui.visuals().warn_fg_color, &self.error);
        }
    }
    fn chat(&mut self, ui: &mut Ui) {
        let role = self.channel();
        ui.horizontal(|ui| {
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
        ScrollArea::vertical()
            .id_salt(("log", self.session, self.private))
            .max_height(190.)
            .stick_to_bottom(true)
            .show(ui, |ui| {
                ui.set_min_height(70.);
                for (to, msg) in &self.messages {
                    if *to == room {
                        ui.label(msg);
                    }
                }
            });
        if self.phase == Phase::Night && !self.private {
            ui.weak("Town chat opens at dawn.");
            return;
        }
        ui.horizontal(|ui| {
            let edit = ui.add(
                TextEdit::singleline(&mut self.draft)
                    .id_salt(("draft", self.session, self.private))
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
            let mut h = Harness::builder().build_ui(|ui| t.show(ui, &[]));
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
