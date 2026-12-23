//! Shared-device Mafia. Only the unlocked seat can read its role or act.
mod agents;
mod persistence;
use super::speech::Speech;
use super::{art::paint_player, look};
use crate::player::Seat;
use crate::speech::Blend;
use Role::*;
use acrux::orbit::backend::BackendKind;
use egui::{RichText, Stroke, vec2};
use egui::{ScrollArea, TextEdit, Ui};
pub(super) use persistence::Saved;

#[derive(Clone, Copy, PartialEq, Debug, Default, serde::Serialize, serde::Deserialize)]
enum Role {
    #[default]
    Villager,
    Mafia,
    Doctor,
    Detective,
}

#[derive(Default, serde::Serialize, serde::Deserialize)]
struct Player {
    name: String,
    #[serde(default)]
    model_name: bool,
    seat: Seat,
    style: String,
    #[serde(skip)]
    worker: Option<crate::player::Worker>,
    pin: String,
    role: Role,
    dead: bool,
    ready: bool,
    target: Option<usize>,
    reports: Vec<String>,
}

#[derive(Clone, Copy, Default, PartialEq, Debug, serde::Serialize, serde::Deserialize)]
enum Phase {
    #[default]
    Lobby,
    Night,
    Day,
    Over,
}

#[derive(serde::Serialize, serde::Deserialize)]
pub(super) struct Table {
    #[serde(skip)]
    setup_changed: bool,
    #[serde(skip)]
    checkpoint: persistence::Checkpoint,
    #[serde(skip)]
    batch: Option<agents::Batch>,
    #[serde(skip)]
    pace: agents::Pace,
    #[serde(skip)]
    session: u64,
    players: Vec<Player>,
    counts: [usize; 3],
    #[serde(default)]
    blind_roles: bool,
    phase: Phase,
    round: usize,
    messages: Vec<(Option<Role>, String)>,
    #[serde(default)]
    last_vote: Option<usize>,
    // Voice zero narrates announcements. Player i uses voice i + 1.
    voices: Vec<Blend>,
    #[serde(skip)]
    pending_speech: Vec<(usize, usize)>,
    #[serde(skip)]
    seat: Option<usize>,
    #[serde(skip)]
    selected: usize,
    #[serde(skip)]
    pin: String,
    #[serde(skip)]
    error: String,
    #[serde(skip)]
    private: bool,
    #[serde(skip)]
    draft: String,
    #[serde(skip)]
    vote_prefix: Option<usize>,
}

impl Default for Table {
    fn default() -> Self {
        let mut t = Self {
            setup_changed: false,
            checkpoint: Default::default(),
            batch: None,
            pace: Default::default(),
            session: 0,
            players: vec![],
            counts: [1, 1, 1],
            blind_roles: false,
            phase: Phase::Lobby,
            round: 0,
            messages: vec![],
            last_vote: None,
            voices: vec![Blend::of("af_bella")],
            pending_speech: vec![],
            seat: None,
            selected: 0,
            pin: String::new(),
            error: String::new(),
            private: false,
            draft: String::new(),
            vote_prefix: None,
        };
        t.resize(7);
        t
    }
}

/// Before the deal only host configuration belongs on disk. A restored lobby has no claimed seats.
#[derive(Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub(super) struct Setup {
    counts: [usize; 3],
    #[serde(default)]
    blind_roles: bool,
    players: Vec<SeatSetup>,
    voices: Vec<Blend>,
    pub(super) speech_on: bool,
    speed: f32,
    volume: f32,
}
#[derive(Clone, PartialEq, serde::Serialize, serde::Deserialize)]
struct SeatSetup {
    name: String,
    #[serde(default)]
    model_name: bool,
    seat: Seat,
    style: String,
}

impl Table {
    pub(super) fn setup(&self, speech: &Speech) -> Option<Setup> {
        (self.phase == Phase::Lobby).then(|| Setup {
            counts: self.counts,
            blind_roles: self.blind_roles,
            players: self
                .players
                .iter()
                .map(|p| SeatSetup {
                    name: p.name.clone(),
                    model_name: p.model_name,
                    seat: p.seat.clone(),
                    style: p.style.clone(),
                })
                .collect(),
            voices: self.voices[..=self.players.len()].to_vec(),
            speech_on: speech.enabled(),
            speed: speech.speed,
            volume: speech.volume,
        })
    }

    pub(super) fn restore_setup(&mut self, setup: &Setup, speech: &mut Speech) {
        if !(3..=30).contains(&setup.players.len())
            || setup
                .players
                .iter()
                .any(|p| matches!(p.seat, Seat::Engine { .. }))
        {
            return;
        }
        self.resize(setup.players.len());
        self.blind_roles = setup.blind_roles;
        self.counts = setup.counts.map(|count| count.min(self.players.len()));
        for (p, saved) in self.players.iter_mut().zip(&setup.players) {
            p.name = saved.name.clone();
            p.model_name = saved.model_name;
            p.seat = saved.seat.clone();
            p.style = saved.style.clone();
        }
        for (voice, saved) in self.voices.iter_mut().zip(&setup.voices) {
            if !saved.0.is_empty() {
                voice.clone_from(saved)
            }
        }
        speech.speed = setup.speed.clamp(0.7, 1.6);
        speech.volume = setup.volume.clamp(0., 1.);
    }
}

// As in four-player chess, only the first seat for a backend uses its saved voice.
// Slot zero is the narrator. Display names and model choices never identify an agent.
fn voice_owner(players: &[Player], slot: usize) -> Option<String> {
    let i = slot.checked_sub(1)?;
    let Seat::Agent { kind, .. } = &players.get(i)?.seat else {
        return None;
    };
    if players[..i]
        .iter()
        .any(|p| matches!(&p.seat, Seat::Agent { kind: other, .. } if other == kind))
    {
        return None;
    }
    players[i].seat.player()
}

impl Table {
    fn resize(&mut self, n: usize) {
        let defaults = [
            "am_fenrir",
            "bm_george",
            "af_heart",
            "bf_emma",
            "am_michael",
            "af_nicole",
            "bf_isabella",
            "am_adam",
        ];
        // Keep seat voices when the lobby shrinks, including any queued announcement.
        while self.voices.len() <= n {
            self.voices.push(Blend::of(
                defaults[(self.voices.len() - 1) % defaults.len()],
            ));
        }
        self.players.truncate(n);
        while self.players.len() < n {
            self.players.push(Player {
                name: format!("Player {}", self.players.len() + 1),
                ..Default::default()
            });
        }
        if self.selected >= n {
            self.selected = 0;
            self.lock();
        }
    }
    fn valid(&self) -> bool {
        let (players, counts) = (&self.players, self.counts);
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
    fn post(&mut self, room: Option<Role>, author: Option<usize>, text: String) {
        if room.is_none() {
            self.pending_speech
                .push((self.messages.len(), author.map_or(0, |i| i + 1)));
        }
        self.messages.push((room, text));
    }
    fn announce_setup(&mut self) {
        if self.setup_changed && self.valid() {
            self.post(None, None, format!("Proposed setup · {}", self.summary()));
            self.setup_changed = false;
        }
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
    fn can_join(&self, p: &Player) -> bool {
        p.seat == Seat::Human && (!p.dead || self.phase == Phase::Over)
    }

    // Count the original human seats, including anyone eliminated. A shared
    // device must never unlock automatically when only one human survives.
    fn sole_human(&self) -> Option<usize> {
        let mut humans = self
            .players
            .iter()
            .enumerate()
            .filter(|(_, p)| p.seat == Seat::Human);
        let (i, p) = humans.next()?;
        (humans.next().is_none() && self.can_join(p)).then_some(i)
    }

    fn sync_human(&mut self) {
        if let Some(i) = self.sole_human() {
            if self.seat != Some(i) {
                self.lock();
                self.selected = i;
                self.seat = Some(i);
            }
        } else if let Some(i) = self.seat
            && (!self.can_join(&self.players[i])
                || self.phase == Phase::Lobby && self.players[i].pin.is_empty())
        {
            self.lock();
        }
    }

    fn ready_to_deal(&self) -> bool {
        self.phase == Phase::Lobby
            && self.valid()
            && (self.sole_human().is_some()
                || self
                    .players
                    .iter()
                    .all(|p| p.seat != Seat::Human || !p.pin.is_empty()))
    }

    pub(super) fn lock(&mut self) {
        self.session += 1;
        self.vote_prefix = None;
        self.seat = None;
        self.private = false;
        self.draft.clear();
        self.pin.clear();
        self.error.clear();
    }
    fn unlock(&mut self) {
        if !self.can_join(&self.players[self.selected]) {
            return;
        }
        let p = &mut self.players[self.selected];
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
        if !self.ready_to_deal() {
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
        self.sync_human();
        self.request_agents(true);
    }
    fn channel(&self) -> Option<Role> {
        if self.phase == Phase::Over {
            return None;
        }
        let role = self.players[self.seat?].role;
        (role != Villager).then_some(role)
    }
    fn send(&mut self) {
        let Some(i) = self.seat else { return };
        let p = &self.players[i];
        if !self.can_join(p) || self.draft.trim().is_empty() {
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
        self.post(room, Some(i), format!("{} · {}", p.name, self.draft.trim()));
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
    fn action_key(&mut self, ui: &Ui) -> bool {
        use egui::{Event, Key};
        if ui.ctx().egui_wants_keyboard_input() || egui::Popup::is_any_open(ui.ctx()) {
            self.vote_prefix = None;
            return false;
        }
        let keys = ui.input(|input| {
            input
                .events
                .iter()
                .filter_map(|event| match event {
                    Event::Key {
                        key,
                        pressed: true,
                        repeat: false,
                        modifiers,
                        ..
                    } if modifiers.is_none() => Some(*key),
                    _ => None,
                })
                .collect::<Vec<_>>()
        });
        for key in keys {
            if key == Key::S {
                self.submit(None);
                return true;
            }
            let digits = [
                Key::Num0,
                Key::Num1,
                Key::Num2,
                Key::Num3,
                Key::Num4,
                Key::Num5,
                Key::Num6,
                Key::Num7,
                Key::Num8,
                Key::Num9,
            ];
            let Some(digit) = digits.iter().position(|k| *k == key) else {
                self.vote_prefix = None;
                continue;
            };
            let number = if self.players.len() < 10 {
                digit
            } else if let Some(first) = self.vote_prefix.take() {
                first * 10 + digit
            } else {
                self.vote_prefix = (digit <= self.players.len() / 10).then_some(digit);
                continue;
            };
            if (1..=self.players.len()).contains(&number)
                && self.seat.is_some_and(|i| self.legal(i, number - 1))
            {
                self.submit(Some(number - 1));
                return true;
            }
        }
        false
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
        let night = self.phase == Phase::Night;
        self.lock();
        self.commit_action(i, target);
        self.sync_human();
        // A final human vote may already have advanced the phase.
        if self.phase != Phase::Over && night == (self.phase == Phase::Night) {
            self.request_agents(true);
        }
    }
    fn commit_action(&mut self, i: usize, target: Option<usize>) {
        self.players[i].target = target;
        self.players[i].ready = true;
        if self.players.iter().all(|p| p.dead || p.ready) {
            self.resolve()
        }
    }
    fn ranked_votes(votes: &[usize]) -> Vec<(usize, usize)> {
        let mut totals: Vec<_> = votes
            .iter()
            .copied()
            .enumerate()
            .filter(|&(_, count)| count > 0)
            .collect();
        totals.sort_by_key(|&(_, count)| std::cmp::Reverse(count));
        totals
    }

    fn publish_votes(&mut self, votes: &[usize]) {
        let voters = |target| {
            self.players
                .iter()
                .filter(|p| !p.dead && p.target == target)
                .map(|p| p.name.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        };
        let mut lines = vec![format!("Day {} · Votes", self.round)];
        for (i, count) in Self::ranked_votes(votes) {
            lines.push(format!(
                "{} ({count}) ← {}",
                self.players[i].name,
                voters(Some(i))
            ));
        }
        let skipped = voters(None);
        if !skipped.is_empty() {
            lines.push(format!("Skipped · {skipped}"));
        }
        // Keep the full tally in town history without reading every name aloud.
        self.last_vote = Some(self.messages.len());
        self.messages.push((None, lines.join("\n")));
    }

    fn winner(&self) -> &'static str {
        if self.players.iter().any(|p| !p.dead && p.role == Mafia) {
            "Mafia wins!"
        } else {
            "Town wins!"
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
        // Include the eliminated player's ballot, but never disclose night actions.
        if !night {
            self.publish_votes(&votes);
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
            let victim = &self.players[j];
            let cause = if night { "killed" } else { "voted out" };
            if self.blind_roles {
                format!("{} was {cause}.", victim.name)
            } else {
                format!("{} was {cause}. Role · {:?}.", victim.name, victim.role)
            }
        } else {
            "No elimination.".into()
        };
        self.post(
            None,
            None,
            format!("{:?} {} · {result}", self.phase, self.round),
        );
        for p in &mut self.players {
            p.ready = false;
            p.target = None
        }
        let living = self.players.iter().filter(|p| !p.dead);
        let m = living.clone().filter(|p| p.role == Mafia).count();
        if m == 0 || m * 2 >= living.count() {
            self.phase = Phase::Over;
            self.lock();
            self.post(None, None, self.winner().into());
        } else if night {
            self.phase = Phase::Day
        } else {
            self.phase = Phase::Night;
            self.round += 1
        }
        self.sync_human();
        if self.phase != Phase::Over {
            self.request_agents(true);
        }
    }
    fn reveal_eliminated(&self) -> bool {
        !self.blind_roles || self.phase == Phase::Over
    }

    fn public_results(&self, ui: &mut Ui) {
        if self.phase == Phase::Lobby {
            return;
        }
        let last = self.last_vote.and_then(|i| self.messages.get(i));
        if self.phase != Phase::Day && last.is_none() && !self.players.iter().any(|p| p.dead) {
            return;
        }
        // Keep controls stationary while new targets receive votes.
        let height = (ui.available_height() * 0.26).min(180.);
        look::card().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ScrollArea::vertical()
                .id_salt("public-results")
                .max_height(height)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    if self.phase == Phase::Day {
                        ui.strong("Live votes");
                        let mut counts = vec![0; self.players.len()];
                        let mut skips = 0;
                        for p in self.players.iter().filter(|p| !p.dead && p.ready) {
                            if let Some(target) = p.target {
                                counts[target] += 1;
                            } else {
                                skips += 1;
                            }
                        }
                        let ranked = Self::ranked_votes(&counts);
                        if ranked.is_empty() && skips == 0 {
                            ui.weak("No votes yet");
                        }
                        for (i, count) in ranked {
                            ui.label(format!("{} · {count}", self.players[i].name));
                        }
                        if skips > 0 {
                            ui.weak(format!("Skipped · {skips}"));
                        }
                    }
                    if self.players.iter().any(|p| p.dead) {
                        ui.strong("Eliminated");
                        for p in self.players.iter().filter(|p| p.dead) {
                            if self.reveal_eliminated() {
                                ui.label(format!("{} · {:?}", p.name, p.role));
                            } else {
                                ui.label(&p.name);
                            }
                        }
                    }
                    if self.phase != Phase::Day
                        && let Some((None, summary)) = last
                    {
                        ui.label(summary);
                    }
                });
        });
    }

    pub(super) fn show(
        &mut self,
        ui: &mut Ui,
        available: &[(BackendKind, bool)],
        models: &crate::table::Table,
        speech: &mut Speech,
    ) {
        self.sync_human();
        if self.checkpoint.blocked {
            ui.label("Could not unlock this Mafia save. Restore the original mafia.key and restart, or close this tab to discard the game.");
            return;
        }
        let over = self.phase == Phase::Over;
        super::side_panel("mafia-side", ui, |ui| {
            let title = match self.phase {
                Phase::Lobby => "Lobby".into(),
                Phase::Over => "Game over".into(),
                _ => format!("{:?} {}", self.phase, self.round),
            };
            ui.horizontal(|ui| {
                ui.heading(format!("Mafia  ·  {title}"));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let names = std::iter::once("Narrator")
                        .chain(self.players.iter().map(|p| p.name.as_str()));
                    let voices =
                        names
                            .zip(&mut self.voices)
                            .enumerate()
                            .map(|(slot, (name, voice))| {
                                (name, voice, voice_owner(&self.players, slot))
                            });
                    speech.town_menu(ui, models.runtime(), voices);
                });
            });
            if let Some(error) = speech.trouble() {
                ui.colored_label(ui.visuals().warn_fg_color, error);
            }
            self.public_results(ui);
            ScrollArea::vertical()
                .id_salt(("controls", self.session))
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    self.body(ui, available, models);
                });
        });
        egui::CentralPanel::default()
            .frame(super::backdrop())
            .show(ui, |ui| {
                look::card().show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.heading(match self.phase {
                        Phase::Lobby => "Pre-game discussion",
                        Phase::Over => "Post-game discussion",
                        _ => "Table talk",
                    });
                    ui.weak(self.summary());
                    ui.separator();
                    self.chat(ui);
                });
            });
        if over && self.phase == Phase::Lobby {
            speech.stop();
            self.pace = Default::default();
        }
        // Drain even when muted so enabling speech never replays old chat.
        for (index, voice) in self.pending_speech.drain(..) {
            let owner = voice_owner(&self.players, voice);
            let blend = speech.town_voice(owner.as_deref(), &self.voices[voice]);
            speech.read_public(&self.messages[index].1, blend);
            // Even muted or very short lines get a gap before the next reply.
            self.pace = agents::Pace::Speaking;
        }
    }

    fn primary(ui: &mut Ui, label: &str, enabled: bool) -> bool {
        ui.add_enabled(
            enabled,
            look::main_button(label).min_size(vec2(ui.available_width(), 36.)),
        )
        .clicked()
    }

    fn portrait(ui: &mut Ui, player: &Player) {
        let (rect, _) = ui.allocate_exact_size(vec2(34., 34.), egui::Sense::hover());
        paint_player(ui.painter(), rect, &player.seat);
    }

    fn player_cards(&mut self, ui: &mut Ui) {
        for i in 0..self.players.len() {
            let p = &self.players[i];
            let selected = self
                .seat
                .map_or(self.selected == i && self.can_join(p), |seat| seat == i);
            let edge = if selected {
                look::WHITE
            } else {
                egui::Color32::TRANSPARENT
            };
            let selectable = self.seat.is_none() && self.can_join(p);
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
                            } else if p.dead && !self.reveal_eliminated() {
                                "Out".into()
                            } else if p.dead {
                                format!("Out · {:?}", p.role)
                            } else if self.seat == Some(i) {
                                format!("{:?}", p.role)
                            } else {
                                "Alive".into()
                            };
                            ui.weak(format!(
                                "{}  ·  {status}",
                                if p.seat == Seat::Human {
                                    "Human".into()
                                } else {
                                    p.seat.name()
                                }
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

    fn body(
        &mut self,
        ui: &mut Ui,
        available: &[(BackendKind, bool)],
        models: &crate::table::Table,
    ) {
        if self.phase == Phase::Lobby {
            self.lobby(ui, available, models);
            return;
        }
        if self.phase == Phase::Over {
            ui.heading(self.winner());
            if Self::primary(ui, "Play again", true) {
                for p in &mut self.players {
                    *p = Player {
                        name: p.name.clone(),
                        model_name: p.model_name,
                        seat: p.seat.clone(),
                        style: p.style.clone(),
                        ..Default::default()
                    }
                }
                self.batch = None;
                self.phase = Phase::Lobby;
                self.round = 0;
                self.messages.clear();
                self.last_vote = None;
                self.pending_speech.clear();
                self.lock();
                return;
            }
            self.writing_as(ui);
            if self.seat.is_none() {
                self.pin_entry(ui);
            }
            self.agent_controls(ui);
            if !self.error.is_empty() {
                ui.colored_label(ui.visuals().warn_fg_color, &self.error);
            }
            self.player_cards(ui);
            return;
        }
        if let Some(i) = self.seat {
            ui.horizontal_wrapped(|ui| {
                ui.heading(&self.players[i].name);
                ui.strong(format!("{:?}", self.players[i].role));
                if self.sole_human().is_none() && ui.button("Lock & pass").clicked() {
                    self.lock()
                }
            });
            if self.seat.is_none() {
                return;
            }
            if self.sole_human().is_some() {
                self.agent_controls(ui);
                if !self.error.is_empty() {
                    ui.colored_label(ui.visuals().warn_fg_color, &self.error);
                }
            }
            for report in &self.players[i].reports {
                ui.label(report);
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
            if self.batch.is_none() && self.agents_waiting() {
                ui.weak("Submitting also runs the remaining agent turns this phase.");
            }
            if self.action_key(ui) {
                ui.ctx().request_repaint();
                return;
            }
            let width = if self.players.len() >= 10 { 2 } else { 1 };
            if let Some(first) = self.vote_prefix {
                ui.weak(format!("Target {first}_ · Esc cancels"));
            } else {
                ui.weak("Type a target number or press S to skip.");
            }
            ui.horizontal_wrapped(|ui| {
                for j in 0..self.players.len() {
                    if self.legal(i, j)
                        && ui
                            .button(format!("{:0width$} · {}", j + 1, self.players[j].name))
                            .clicked()
                    {
                        self.submit(Some(j));
                        ui.ctx().request_repaint();
                        return;
                    }
                }
                let skip = if self.sole_human().is_some() {
                    "Skip"
                } else {
                    "Skip & pass"
                };
                if ui.button(skip).clicked() {
                    self.submit(None);
                    ui.ctx().request_repaint();
                }
            });
            if self.seat.is_some() {
                self.player_cards(ui);
            }
        } else {
            if self.players.iter().any(|p| p.seat != Seat::Human) {
                self.agent_controls(ui);
            }
            ui.weak("Everyone takes a turn. Return to chat until the phase ends.");
            self.pin_entry(ui);
            if !self.error.is_empty() {
                ui.colored_label(ui.visuals().warn_fg_color, &self.error);
            }
            ui.weak("Game autosaves. Close this tab to discard it.");
            self.player_cards(ui);
        }
    }
    fn pin_entry(&mut self, ui: &mut Ui) {
        let p = &self.players[self.selected];
        if self.can_join(p) {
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
                        edit.widget_info(|| {
                            egui::WidgetInfo::labeled(egui::Role::TextInput, true, "Seat PIN")
                        });
                        ui.button(if p.pin.is_empty() {
                            "Set PIN & join"
                        } else {
                            "Unlock"
                        })
                        .clicked()
                            || edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))
                    })
                    .inner
                })
                .inner;
            if unlock {
                self.unlock()
            }
        }
    }
    fn writing_as(&mut self, ui: &mut Ui) {
        if let Some(i) = self.seat {
            ui.horizontal_wrapped(|ui| {
                ui.strong(format!("Writing as {}", self.players[i].name));
                if self.sole_human().is_none() && ui.button("Lock & pass").clicked() {
                    self.lock()
                }
            });
        }
    }
    fn lobby(
        &mut self,
        ui: &mut Ui,
        available: &[(BackendKind, bool)],
        models: &crate::table::Table,
    ) {
        self.writing_as(ui);
        if self.batch.is_some() {
            self.agent_controls(ui);
            return;
        }
        let mut n = self.players.len();
        if ui
            .add(egui::Slider::new(&mut n, 3..=30).text("Players"))
            .changed()
        {
            self.resize(n);
            self.setup_changed = true;
        }
        for (count, label) in self
            .counts
            .iter_mut()
            .zip(["Mafia", "Doctors", "Detectives"])
        {
            self.setup_changed |= ui
                .add(egui::Slider::new(count, 0..=n).text(label))
                .changed();
        }
        ui.checkbox(
            &mut self.blind_roles,
            "Blind roles · Reveal eliminated roles at game over",
        );
        if !ui.input(|i| i.pointer.any_down()) {
            self.announce_setup();
        }
        if !self.valid() {
            ui.colored_label(
                ui.visuals().warn_fg_color,
                "Use unique names and fit all roles. Mafia must be a nonempty minority.",
            );
        }
        if self.players.iter().any(|p| p.seat != Seat::Human) {
            ui.add_enabled_ui(self.valid(), |ui| self.agent_controls(ui));
            if self.batch.is_some() {
                return;
            }
        }
        if self.agents_waiting() {
            ui.weak(
                "Dealing starts automatic agent discussions and votes using the selected accounts.",
            );
        }
        if Self::primary(ui, "Deal roles & start", self.ready_to_deal()) {
            self.start();
            ui.ctx().request_repaint();
            return;
        }
        if self.seat.is_none() {
            self.pin_entry(ui);
        }
        if !self.error.is_empty() {
            ui.colored_label(ui.visuals().warn_fg_color, &self.error);
        }
        ui.weak(if self.sole_human().is_some() {
            "Game autosaves locally. One human needs no PIN."
        } else {
            "Game autosaves locally. Use a disposable PIN."
        });
        self.roster(ui, available, models);
        self.sync_human();
    }
    fn chat(&mut self, ui: &mut Ui) {
        let role = self.channel();
        ui.horizontal_wrapped(|ui| {
            if let Some(batch) = &mut self.batch {
                let label = if batch.paused {
                    "Resume agents"
                } else {
                    "Pause agents"
                };
                if ui
                    .button(label)
                    .on_hover_text("Let the current line finish and hold replies while you write.")
                    .clicked()
                {
                    batch.paused = !batch.paused;
                    ui.ctx().request_repaint();
                }
            }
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
                "Select a human seat and unlock it to join the discussion."
            } else if self.players[self.selected].seat != Seat::Human
                || self.players[self.selected].dead
            {
                "Select a living human seat to write."
            } else if self.players[self.selected].pin.is_empty() {
                "Set a PIN to join town chat."
            } else {
                "Seat locked. Enter your PIN to resume writing."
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
    fn models() -> crate::table::Table {
        crate::table::Table::new(Seat::Human, Seat::Human, std::sync::Arc::new(|| {})).unwrap()
    }

    #[test]
    fn human_name_and_agent_model_share_the_same_slot() {
        use egui_kittest::{Harness, kittest::Queryable};
        let mut table = Table::default();
        let models = models();
        let mut speech = Speech::default();
        let agents = [(BackendKind::Claude, true)];
        let mut h = Harness::builder()
            .with_context_setup(look::install)
            .with_size([1100., 820.])
            .build_ui(|ui| table.show(ui, &agents, &models, &mut speech));
        h.run_steps(4);
        let x = h.get_by_label("Player 1 name").rect().left();
        h.get_by_label("Player 1 controller").click();
        h.run_steps(4);
        assert!(h.query_by_label("Engines").is_none());
        h.get_by_label(BackendKind::Claude.label()).click();
        h.run_steps(4);
        assert!(h.query_by_label("Player 1 name").is_none());
        h.get_by_label("Player 1 agent name").focus();
        h.run_steps(2);
        h.get_by_label("Player 1 agent name").type_text("Robin");
        h.run_steps(2);
        assert!(
            h.get_by_label("Player 1 agent name")
                .value()
                .unwrap()
                .contains("Robin")
        );
        assert!((h.get_by_label("Player 1 model").rect().left() - x).abs() < 2.);
        h.get_by_label("Player 1 effort");
        h.get_by_label("Player 1's playstyle");
        h.get_by_label("Player 1 controller").click();
        h.run_steps(4);
        h.get_by_label("Human").click();
        h.run_steps(4);
        h.get_by_label("Player 1 name");
        assert!(h.query_by_label("Player 1 model").is_none());
    }

    #[test]
    fn saved_voice_follows_first_agent_across_seat_and_model_changes() {
        let mut table = Table::default();
        let mut speech = Speech::default();
        let saved = Blend::of("af_nova");
        let kind = BackendKind::Claude;
        speech.own.insert(kind.label().to_owned(), saved.clone());
        table.players[0].name = kind.label().into();
        table.players[1].seat = Seat::Agent {
            kind,
            model: Some("custom".into()),
            effort: None,
        };
        table.players[2].seat = Seat::agent(kind);
        let heard = |table: &Table, slot| {
            speech
                .town_voice(
                    voice_owner(&table.players, slot).as_deref(),
                    &table.voices[slot],
                )
                .clone()
        };
        assert_eq!(heard(&table, 0), table.voices[0]);
        assert_eq!(heard(&table, 1), table.voices[1]);
        assert_eq!(heard(&table, 2), saved);
        assert_eq!(heard(&table, 3), table.voices[3]);
        table.players[1].seat = Seat::Human;
        assert_eq!(heard(&table, 2), table.voices[2]);
        assert_eq!(heard(&table, 3), saved);
    }

    #[test]
    fn lobby_save_excludes_secrets() {
        let mut table = Table::default();
        table.resize(9);
        table.counts = [2, 2, 1];
        table.blind_roles = true;
        table.players[0].name = "River".into();
        table.players[1].seat = Seat::Agent {
            kind: BackendKind::Claude,
            model: Some("custom".into()),
            effort: Some("high".into()),
        };
        table.players[1].style = "Question everyone".into();
        table.voices[1] = Blend::of("af_nova");
        let mut speech = Speech::default();
        speech.volume = 0.25;
        for player in &mut table.players {
            player.pin = "987654".into();
        }
        table.post(None, Some(0), "private history".into());
        table.draft = "secret draft".into();
        let data = serde_json::to_string(&table.setup(&speech).unwrap()).unwrap();
        for secret in ["987654", "private history", "secret draft"] {
            assert!(!data.contains(secret))
        }
        let mut restored = Table::default();
        let mut playback = Speech::default();
        restored.restore_setup(&serde_json::from_str(&data).unwrap(), &mut playback);
        assert!(table.setup(&speech) == restored.setup(&playback));
        assert!(restored.players.iter().all(|p| p.pin.is_empty()));
        assert!(restored.seat.is_none() && restored.messages.is_empty());
        table.start();
        assert!(table.setup(&speech).is_none());
    }

    #[test]
    fn solo_human_stays_joined_until_eliminated() {
        let mut t = Table::default();
        for p in &mut t.players {
            p.seat = Seat::agent(BackendKind::Claude);
        }
        t.players[3].seat = Seat::Human;
        t.sync_human();
        assert_eq!(t.seat, Some(3));
        t.start();
        assert_eq!(t.phase, Phase::Night);
        assert_eq!(t.seat, Some(3));
        t.submit(None);
        assert_eq!(t.seat, Some(3));
        assert!(t.batch.is_some());
        t.batch = None;
        for i in [0, 1, 2, 4, 5, 6] {
            t.commit_action(i, None);
        }
        assert_eq!(t.phase, Phase::Day);
        assert_eq!(t.seat, Some(3));
        t.submit(None);
        for i in [0, 1, 2, 4, 5, 6] {
            t.commit_action(i, Some(3));
        }
        assert!(t.players[3].dead);
        assert_eq!(t.seat, (t.phase == Phase::Over).then_some(3));
    }

    #[test]
    fn adding_another_human_requires_pins_even_after_elimination() {
        let mut t = Table::default();
        for p in &mut t.players[1..] {
            p.seat = Seat::agent(BackendKind::Claude);
        }
        t.sync_human();
        assert!(t.ready_to_deal());
        t.players[1].seat = Seat::Human;
        t.sync_human();
        assert_eq!(t.seat, None);
        assert!(!t.ready_to_deal());
        t.phase = Phase::Night;
        t.players[1].dead = true;
        t.sync_human();
        assert_eq!(t.seat, None);
    }

    #[test]
    fn joining_keeps_chat_available_during_agent_discussion() {
        use egui_kittest::{Harness, kittest::Queryable};
        let mut table = Table::default();
        table.players[1].seat = Seat::agent(BackendKind::Claude);
        let models = models();
        let mut speech = Speech::default();
        let mut h = Harness::builder()
            .with_context_setup(look::install)
            .with_size([1100., 820.])
            .build_ui(|ui| table.show(ui, &[], &models, &mut speech));
        h.run_steps(3);
        h.get_by_label("Seat PIN").focus();
        h.run_steps(2);
        h.get_by_label("Seat PIN").type_text("1234");
        h.run_steps(3);
        h.get_by_label("Set PIN & join").click();
        h.run_steps(3);
        h.get_by_label("Writing as Player 1");
        h.get_by_label("Ask agents to chat").click();
        h.run_steps(3);
        h.get_by_label("Send");
        h.get_by_label("Agents are thinking…");
        h.get_by_label("Pause agents").click();
        h.run_steps(3);
        h.get_by_label("Agents paused");
        h.get_by_label("Send");
        h.get_by_label("Resume agents").click();
        h.run_steps(3);
        h.get_by_label("Agents are thinking…");
        h.get_by_label("Stop agents").click();
        h.run_steps(3);
        h.get_by_label("Lock & pass").click();
        h.run_steps(3);
        assert!(h.query_by_label("Send").is_none());
        h.get_by_label("Seat PIN").focus();
        h.run_steps(2);
        h.get_by_label("Seat PIN").type_text("1234");
        h.run_steps(3);
        h.get_by_label("Unlock").click();
        h.run_steps(3);
        h.get_by_label("Send");
    }

    #[test]
    fn speech_menu_and_muted_lobby() {
        use egui_kittest::{Harness, kittest::Queryable};
        let mut table = Table::default();
        table.players[0].seat = Seat::agent(BackendKind::Claude);
        table.post(None, Some(0), "Hello".into());
        let models = models();
        let mut speech = Speech::default();
        speech
            .own
            .insert(BackendKind::Claude.label().into(), Blend::of("af_nova"));
        let mut h = Harness::builder()
            .with_context_setup(look::install)
            .with_size([760., 520.])
            .build_ui(|ui| table.show(ui, &[], &models, &mut speech));
        h.run_steps(3);
        h.get_by_label("Speech").click();
        h.run_steps(4);
        for label in ["Read town chat aloud", "Narrator", "Skip"] {
            h.get_by_label(label);
        }
        h.get_by_label_contains("Nova, American, female");
        h.get_by_label("Always Claude Code's voice").click();
        h.run_steps(4);
        h.get_by_label_contains("Fenrir, American, male");
        drop(h);
        assert!(!speech.own.contains_key(BackendKind::Claude.label()));
        assert!(table.pending_speech.is_empty());
        assert_eq!(speech.open(), 0);
    }

    #[test]
    fn sidebar_at_minimum_window_size() {
        use egui_kittest::{Harness, kittest::Queryable};
        let mut table = Table::default();
        let models = models();
        let mut speech = Speech::default();
        let mut h = Harness::builder()
            .with_context_setup(look::install)
            .with_size([760., 520.])
            .build_ui(|ui| table.show(ui, &[], &models, &mut speech));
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
    fn keyboard_votes_and_skips() {
        use egui_kittest::Harness;
        for (size, keys, target) in [
            (7, vec![egui::Key::Num2], Some(1)),
            (12, vec![egui::Key::Num1, egui::Key::Num2], Some(11)),
            (7, vec![egui::Key::S], None),
        ] {
            let mut t = Table::default();
            t.resize(size);
            t.phase = Phase::Day;
            t.seat = Some(0);
            let models = models();
            let mut speech = Speech::default();
            let mut h = Harness::builder()
                .with_context_setup(look::install)
                .build_ui(|ui| t.show(ui, &[], &models, &mut speech));
            for key in keys {
                h.key_press(key);
                h.run_steps(2);
            }
            drop(h);
            assert!(t.players[0].ready);
            assert_eq!(t.players[0].target, target);
        }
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
        assert_eq!(
            t.pending_speech,
            (0..7).map(|i| (i, i + 1)).collect::<Vec<_>>()
        );
        for r in [Mafia, Doctor, Detective] {
            assert_eq!(t.players.iter().filter(|p| p.role == r).count(), 2)
        }
        t.pin = "1230".into();
        t.unlock();
        assert_eq!(t.seat, None);
    }
    #[test]
    fn eliminated_humans_can_rejoin_the_post_game_chat() {
        let mut t = Table::default();
        t.phase = Phase::Day;
        t.players[0].role = Mafia;
        t.players[0].dead = true;
        t.players[0].pin = "1234".into();
        t.pin = "1234".into();
        t.unlock();
        assert!(t.seat.is_none());
        t.phase = Phase::Over;
        t.pin = "0000".into();
        t.unlock();
        assert!(t.seat.is_none());
        t.pin = "1234".into();
        t.unlock();
        t.sync_human();
        assert_eq!(t.seat, Some(0));
        assert_eq!(t.channel(), None);
        t.draft = "Well played!".into();
        t.send();
        assert_eq!(t.messages[0], (None, "Player 1 · Well played!".into()));
        assert_eq!(t.winner(), "Town wins!");
        t.lock();
        for p in &mut t.players[1..] {
            p.seat = Seat::agent(BackendKind::Claude);
        }
        t.sync_human();
        assert_eq!(t.seat, Some(0));
    }

    #[test]
    fn post_game_controls_keep_result_visible_and_reset_for_rematch() {
        use egui_kittest::{Harness, kittest::Queryable};
        let mut t = Table::default();
        for p in &mut t.players[1..] {
            p.seat = Seat::agent(BackendKind::Claude);
        }
        t.phase = Phase::Over;
        t.players[0].dead = true;
        t.players[0].role = Mafia;
        t.post(None, Some(0), "Good game".into());
        let models = models();
        let mut speech = Speech::default();
        let mut h = Harness::builder()
            .with_context_setup(look::install)
            .with_size([1100., 820.])
            .build_ui(|ui| t.show(ui, &[], &models, &mut speech));
        h.run_steps(3);
        h.get_by_label("Post-game discussion");
        h.get_by_label("Town wins!");
        h.get_by_label("Send");
        assert!(h.query_by_label("Run agent turns").is_none());
        h.get_by_label("Ask agents to chat").click();
        h.run_steps(2);
        h.get_by_label("Play again").click();
        h.run_steps(3);
        h.get_by_label("Pre-game discussion");
        drop(h);
        assert!(t.messages.is_empty() && t.batch.is_none());
    }

    #[test]
    fn blind_roles_hide_both_eliminations_until_game_over() {
        use egui_kittest::{Harness, kittest::Queryable};
        let mut t = Table::default();
        let models = models();
        let mut speech = Speech::default();
        {
            let mut h = Harness::builder()
                .with_context_setup(look::install)
                .with_size([1100., 820.])
                .build_ui(|ui| t.show(ui, &[], &models, &mut speech));
            h.run_steps(3);
            h.get_by_label_contains("Blind roles").click();
            h.run_steps(2);
        }
        assert!(t.blind_roles);
        t.players[0].role = Mafia;
        t.players[1].role = Doctor;
        t.players[2].role = Detective;
        t.phase = Phase::Night;
        t.round = 1;
        for i in 0..7 {
            t.commit_action(i, (i == 0).then_some(1));
        }
        for i in [0, 2, 3, 4, 5, 6] {
            t.commit_action(i, (i != 2).then_some(2));
        }
        assert_eq!(t.messages[0].1, "Night 1 · Player 2 was killed.");
        assert_eq!(t.messages[2].1, "Day 1 · Player 3 was voted out.");
        assert_eq!(t.phase, Phase::Night);
        {
            let mut h = Harness::builder()
                .with_context_setup(look::install)
                .with_size([760., 1200.])
                .build_ui(|ui| {
                    t.public_results(ui);
                    t.player_cards(ui);
                });
            h.run_steps(2);
            h.get_by_label("Eliminated");
            assert!(h.query_by_label_contains("Doctor").is_none());
            assert!(h.query_by_label_contains("Detective").is_none());
        }
        for i in [0, 3, 4, 5, 6] {
            t.commit_action(i, None);
        }
        for i in [0, 3, 4, 5, 6] {
            t.commit_action(i, (i != 0).then_some(0));
        }
        assert_eq!(t.phase, Phase::Over);
        let mut h = Harness::builder()
            .with_context_setup(look::install)
            .build_ui(|ui| t.public_results(ui));
        h.run_steps(2);
        h.get_by_label("Player 2 · Doctor");
        h.get_by_label("Player 3 · Detective");
        h.get_by_label("Player 1 · Mafia");
    }

    #[test]
    fn sidebar_shows_live_counts_and_reveals_only_eliminated_roles() {
        use egui_kittest::{Harness, kittest::Queryable};
        let mut t = Table::default();
        t.phase = Phase::Night;
        t.round = 1;
        t.players[0].role = Mafia;
        t.players[1].role = Doctor;
        t.players[2].role = Detective;
        t.commit_action(0, Some(1));
        {
            let h = Harness::builder()
                .with_context_setup(look::install)
                .build_ui(|ui| t.public_results(ui));
            assert!(h.query_by_label("Live votes").is_none());
            assert!(h.query_by_label_contains("Player 2").is_none());
        }
        for i in 1..7 {
            t.commit_action(i, None);
        }
        assert!(
            t.messages[0]
                .1
                .contains("Player 2 was killed. Role · Doctor")
        );
        t.commit_action(0, Some(2));
        t.commit_action(3, Some(2));
        {
            let mut h = Harness::builder()
                .with_context_setup(look::install)
                .build_ui(|ui| t.public_results(ui));
            h.run_steps(2);
            h.get_by_label("Live votes");
            h.get_by_label("Player 3 · 2");
            h.get_by_label("Player 2 · Doctor");
            for hidden in ["Player 1", "Player 4", "Detective", "Mafia"] {
                assert!(h.query_by_label_contains(hidden).is_none());
            }
        }
        for i in [2, 4, 5, 6] {
            t.commit_action(i, None);
        }
        assert!(
            t.messages
                .last()
                .unwrap()
                .1
                .contains("Player 3 was voted out. Role · Detective")
        );
        assert_eq!(t.phase, Phase::Night);
        let mut h = Harness::builder()
            .with_context_setup(look::install)
            .build_ui(|ui| t.public_results(ui));
        h.run_steps(2);
        h.get_by_label("Player 3 · Detective");
        h.get_by_label_contains("Player 3 (2) ← Player 1, Player 4");
    }

    #[test]
    fn town_sees_only_complete_daytime_ballots() {
        let mut t = Table::default();
        t.resize(6);
        t.players[0].role = Mafia;
        t.players[5].dead = true;
        t.round = 2;
        t.phase = Phase::Night;
        for i in 0..5 {
            t.commit_action(i, None);
        }
        assert_eq!(t.messages.len(), 1);
        assert_eq!(t.phase, Phase::Day);
        for (i, target) in [Some(1), Some(0), Some(1), Some(0)].into_iter().enumerate() {
            t.commit_action(i, target);
            assert_eq!(t.messages.len(), 1);
        }
        t.commit_action(4, None);
        assert_eq!(t.messages[1].0, None);
        assert_eq!(
            t.messages[1].1,
            "Day 2 · Votes\nPlayer 1 (2) ← Player 2, Player 4\nPlayer 2 (2) ← Player 1, Player 3\nSkipped · Player 5"
        );
        assert_eq!(t.messages[2].1, "Day 2 · No elimination.");
        assert_eq!(t.pending_speech, [(0, 0), (2, 0)]);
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
        assert!(t.pending_speech.is_empty());
        for i in 0..4 {
            t.seat = Some(i);
            t.private = i != 3;
            let models = models();
            let mut speech = Speech::default();
            let mut h = Harness::builder()
                .with_context_setup(look::install)
                .with_size([960., 700.])
                .build_ui(|ui| t.show(ui, &[], &models, &mut speech));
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
