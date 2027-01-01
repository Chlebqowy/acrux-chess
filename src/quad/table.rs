//! The referee of a game for four: asks whoever is to move, checks the answer, and carries messages.
//!
//! An engine can't talk, so an agent does that for it, in a session of its own for each engine. Before the engine
//! moves, that agent reads what came in, answers, and may choose an ally for the engine. That choice is a secret:
//! nobody who plays gets to see it.

use super::prompt::{self, Idea, Scene, To, read_answer};
use super::search::{Engine, Thought};
use super::{Fall, Game, Mode, Played, Position, Side};
use crate::player::{Ask, Report, Reporter, Say, Worker, agent};
use crate::table::{Commentary, Voice};
use crate::usage::Usage;
use acrux::orbit::acp::ModelOption;
use acrux::orbit::backend::BackendKind;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock, mpsc};
use std::time::Duration;

/// How many answers an agent gets to find a legal move before the game stops for the user.
const TRIES: u32 = 5;
/// How many times one player may speak out of turn in a single burst (between moves or after a user message).
const MAX_REPLIES_PER_SIDE: u8 = 2;
/// How many out-of-turn replies in total may follow one move or user message.
const MAX_REPLIES_PER_BURST: u8 = 6;
/// The engine's name: a chariot drawn by four horses side by side.
pub const ENGINE: &str = "Quadriga";
/// How long the engine thinks unless told otherwise.
pub const SECONDS: f32 = 15.0;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Seat {
    Human,
    Agent { kind: BackendKind, model: Option<String>, effort: Option<String> },
    Engine { seconds: f32 },
}

impl Seat {
    pub fn engine() -> Self {
        Self::Engine { seconds: SECONDS }
    }

    pub fn name(&self) -> String {
        match self.shared() {
            Some(seat) => seat.name(),
            None => ENGINE.into(),
        }
    }

    /// The same player at a board for two.
    pub fn shared(&self) -> Option<crate::player::Seat> {
        match self {
            Self::Human => Some(crate::player::Seat::Human),
            Self::Agent { kind, model, effort } => {
                Some(crate::player::Seat::Agent { kind: *kind, model: model.clone(), effort: effort.clone() })
            }
            Self::Engine { .. } => None,
        }
    }

    fn described(&self) -> String {
        self.shared().map_or_else(|| format!("the engine {ENGINE}"), |s| s.described())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Kind {
    /// A comment for the spectators.
    Comment,
    /// A message to these players, or to everyone if there are none.
    Told(To),
    /// Noticed by the referee.
    Note,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Line {
    /// `None` is the user, who runs a game without playing in it.
    pub from: Option<Side>,
    /// How many turns had been played.
    pub after: usize,
    pub kind: Kind,
    pub text: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ideas: Vec<Idea>,
}

impl Line {
    /// Whether it was said to, or by, this player.
    fn reaches(&self, side: Side) -> bool {
        match &self.kind {
            Kind::Told(to) => to.is_empty() || to.contains(&side) || self.from == Some(side),
            _ => false,
        }
    }

    /// What this player remembers: also its own comments, since a session can be a new one.
    fn known_to(&self, side: Side) -> bool {
        self.reaches(side) || self.kind == Kind::Comment && self.from == Some(side) && !self.text.is_empty()
    }

    /// "Red, to you alone: hello", as this player sees it.
    fn heard_by(&self, side: Side) -> String {
        let from = match self.from {
            Some(from) if from == side => "You",
            Some(from) => from.name(),
            None => "The host",
        };
        let to = match &self.kind {
            Kind::Comment => return format!("Your own comment, which no player saw: {}", self.text),
            Kind::Told(to) if to.is_empty() => "all".to_owned(),
            Kind::Told(to) if *to == [side] => "you alone".to_owned(),
            Kind::Told(to) => to.iter().map(|s| if *s == side { "you" } else { s.name() }).collect::<Vec<_>>().join(" and "),
            _ => String::new(),
        };
        format!("{from}, to {to}: {}", self.text)
    }
}

#[derive(Debug, Clone, PartialEq)]
enum Job {
    Move {
        tries: u32,
        /// The first comment, kept if that try's move was illegal.
        said: String,
        /// Recipients of messages sent on earlier illegal tries of this move, to notify once the move succeeds.
        told: Vec<To>,
    },
    /// Whoever speaks for the engine gets a word in before its move.
    Consult { visible: bool },
    /// An answer to a message, out of turn.
    Reply { visible: bool },
}

impl Job {
    fn is_move(&self) -> bool {
        matches!(self, Self::Move { .. })
    }

    fn visible(&self) -> bool {
        match *self {
            Self::Consult { visible } | Self::Reply { visible } => visible,
            Self::Move { .. } => false,
        }
    }
}

struct Reply {
    side: Side,
    /// Whether the user may know this player is replying (false for AI-to-AI private talk in a human's game).
    visible: bool,
}

struct Pending {
    id: u64,
    side: Side,
    job: Job,
    /// Ends the engine's thinking.
    stop: Option<Arc<AtomicBool>>,
}

impl Drop for Pending {
    fn drop(&mut self) {
        if let Some(stop) = &self.stop {
            stop.store(true, Ordering::Relaxed);
        }
    }
}

#[derive(Serialize, Deserialize)]
struct Saved {
    /// Where it began, if not from the usual position.
    #[serde(default)]
    start: Option<String>,
    #[serde(default)]
    mode: Mode,
    seats: [Seat; 4],
    moves: Vec<String>,
    stepping: bool,
    log: Vec<Line>,
    #[serde(default)]
    talk: Talk,
}

/// What the players may say and know. The allies are never shown.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
struct Talk {
    commentary: Commentary,
    /// Players may not talk to each other.
    silent: bool,
    /// Illegal moves are played too, in games without a person.
    #[serde(default)]
    unchecked: bool,
    voice: Voice,
    styles: [String; 4],
    allies: [Option<Side>; 4],
    /// How much of the log each has read.
    read: [usize; 4],
}

pub struct Table {
    game: Game,
    seats: [Seat; 4],
    workers: [Option<Worker>; 4],
    /// Made when an engine first plays, since its table takes memory.
    engine: Arc<OnceLock<Engine>>,
    pending: Option<Pending>,
    next_id: u64,
    paused: bool,
    /// Without a person, every move waits for [`Table::advance`].
    stepping: bool,
    /// The next move was asked for.
    step: bool,
    trouble: Option<String>,
    log: Vec<Line>,
    talk: Talk,
    /// Who may still speak out of turn in response to recent messages.
    replies: VecDeque<Reply>,
    /// How many out-of-turn replies each side has taken in the current burst.
    reply_counts: [u8; 4],
    /// Total out-of-turn replies taken in the current burst.
    burst_replies: u8,
    /// The turn before which the engine's speaker had its say.
    consulted: Option<usize>,
    /// The engines' last judgements, for their speakers.
    judged: [Option<String>; 4],
    /// Speaks for engines unless told otherwise.
    pub fallback: Option<BackendKind>,
    /// Comments are being read aloud: machines wait.
    pub hold: bool,
    usage: Option<Usage>,
    /// What the one who thinks has written so far, or how deep the engine is.
    live: String,
    models: HashMap<BackendKind, Vec<ModelOption>>,
    /// Rises with every change that is worth saving.
    changes: u64,
    reporter: Reporter,
    reports: mpsc::Receiver<Report>,
    rt: tokio::runtime::Runtime,
}

impl Table {
    /// A person against three engines.
    pub fn new(wake: Arc<dyn Fn() + Send + Sync>) -> std::io::Result<Self> {
        let (tx, reports) = mpsc::channel();
        Ok(Self {
            game: Game::default(),
            seats: [Seat::Human, Seat::engine(), Seat::engine(), Seat::engine()],
            workers: [const { None }; 4],
            engine: Arc::default(),
            pending: None,
            next_id: 1,
            paused: false,
            stepping: false,
            step: false,
            trouble: None,
            log: Vec::new(),
            talk: Talk::default(),
            replies: VecDeque::new(),
            reply_counts: [0; 4],
            burst_replies: 0,
            consulted: None,
            judged: [const { None }; 4],
            fallback: None,
            hold: false,
            usage: None,
            live: String::new(),
            models: agent::KINDS.into_iter().map(|kind| (kind, agent::known_models(kind))).collect(),
            changes: 1,
            reporter: Reporter { tx, wake },
            reports,
            rt: tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build()?,
        })
    }

    pub fn load_models(&self) {
        agent::load_models(self.rt.handle(), &self.reporter);
    }

    pub fn wake(&self) -> &Arc<dyn Fn() + Send + Sync> {
        &self.reporter.wake
    }

    pub fn runtime(&self) -> &tokio::runtime::Handle {
        self.rt.handle()
    }

    /// Looks after the usage of the agents from now on.
    pub fn watch_usage(&mut self) {
        if self.usage.is_none() {
            self.usage = Some(Usage::start(self.rt.handle(), Arc::clone(&self.reporter.wake)));
        }
    }

    pub fn usage(&self) -> Option<&Usage> {
        self.usage.as_ref()
    }

    /// The agents in this game, also those who speak for engines.
    pub fn agents(&self) -> Vec<BackendKind> {
        let mut out = Vec::new();
        for side in Side::ALL {
            if let Some(crate::player::Seat::Agent { kind, .. }) = self.talker(side)
                && !out.contains(&kind)
            {
                out.push(kind);
            }
        }
        out
    }

    /// The agent that answers for `side`: the player itself, or whoever speaks for the engine.
    pub fn talker(&self, side: Side) -> Option<crate::player::Seat> {
        match (self.seat(side), self.talk.voice) {
            (Seat::Human, _) | (_, Voice::Off) if !matches!(self.seat(side), Seat::Agent { .. }) => None,
            (Seat::Engine { .. }, Voice::Agent(kind)) => Some(crate::player::Seat::agent(kind)),
            (Seat::Engine { .. }, _) => self.fallback.map(crate::player::Seat::agent),
            (seat, _) => seat.shared(),
        }
    }

    pub fn voice(&self) -> Voice {
        self.talk.voice
    }

    pub fn set_voice(&mut self, voice: Voice) {
        if self.talk.voice == voice {
            return;
        }
        self.talk.voice = voice;
        self.changes += 1;
        let engine = |side: Side| matches!(self.seats[side as usize], Seat::Engine { .. });
        if self.pending.as_ref().is_some_and(|p| engine(p.side) && !p.job.is_move()) {
            self.pending = None;
        }
        for side in Side::ALL.into_iter().filter(|s| engine(*s)) {
            self.workers[side as usize] = None;
            // Nobody is left to break with it.
            if voice == Voice::Off {
                self.talk.allies[side as usize] = None;
            }
        }
    }

    /// How much is said about moves, and whether players may talk to each other.
    pub fn conversation(&self) -> (Commentary, bool) {
        (self.talk.commentary, !self.talk.silent)
    }

    pub fn set_conversation(&mut self, commentary: Commentary, discussion: bool) {
        if self.conversation() != (commentary, discussion) {
            (self.talk.commentary, self.talk.silent) = (commentary, !discussion);
            self.changes += 1;
        }
    }

    /// Whether moves have to be legal. A person's game is always checked.
    pub fn checked(&self) -> bool {
        !self.talk.unchecked || self.has_human()
    }

    pub fn set_unchecked(&mut self, unchecked: bool) {
        if self.talk.unchecked != unchecked {
            self.talk.unchecked = unchecked;
            // They were told otherwise.
            self.stop();
            self.workers = [const { None }; 4];
            self.changes += 1;
        }
    }

    /// The arrows of the latest comments on the position after `ply` turns, and whose they are. Nobody who plays
    /// sees them before the end.
    pub fn ideas(&self, ply: usize) -> Vec<(Side, Idea)> {
        let about = self.log.iter().filter(|l| l.after == ply && l.kind != Kind::Note && (!self.has_human() || self.game.end().is_some()));
        about.filter_map(|l| Some((l.from?, &l.ideas))).flat_map(|(side, ideas)| ideas.iter().map(move |i| (side, *i))).collect()
    }

    pub fn style(&self, side: Side) -> &str {
        &self.talk.styles[side as usize]
    }

    pub fn set_style(&mut self, side: Side, style: String) {
        self.talk.styles[side as usize] = style;
        self.changes += 1;
    }

    /// Who the user is when writing: the person to move, else the first one. `None` runs the game from outside.
    pub fn writer(&self) -> Option<Side> {
        let turn = self.game.turn();
        let mut people = Side::ALL.into_iter().filter(|s| *self.seat(*s) == Seat::Human);
        if *self.seat(turn) == Seat::Human { Some(turn) } else { people.next() }
    }

    /// Whether a message can get there.
    pub fn hears(&self, side: Side) -> bool {
        self.writer() != Some(side) && (*self.seat(side) == Seat::Human || self.talker(side).is_some())
    }

    /// The user writes to some players, or to everyone. Addressed players (and living agents on open messages) get a
    /// chance to reply right away, or as soon as whoever is thinking is done; whoever is immediately to move reads an
    /// open message on their turn.
    pub fn send(&mut self, to: To, text: &str) {
        let text = text.trim();
        if text.is_empty() {
            return;
        }
        let from = self.writer();
        let open = to.is_empty();
        self.log.push(Line { from, after: self.game.played().len(), kind: Kind::Told(to.clone()), text: text.into(), ideas: Vec::new() });
        self.reset_replies();
        let over = self.game.end().is_some();
        let targets: Vec<Side> = if open {
            let start = from.map_or(self.game.turn(), |s| s.after(1));
            (0..4).map(|n| start.after(n)).filter(|s| Some(*s) != from && (over || self.game.position().alive(*s))).collect()
        } else {
            to
        };
        let immediate_turn = !over
            && !self.paused
            && !self.human_to_move()
            && self.pending.is_none()
            && !(self.stepping && !self.person_plays() && !self.step);
        for side in targets {
            if self.hears(side) && !(open && immediate_turn && side == self.game.turn()) {
                self.queue_reply(side, true);
            }
        }
        self.changes += 1;
    }

    /// Whether the user may see this. A spectator sees everything. Someone who plays learns the plans of the others, and
    /// what they write to each other in private, only when the game is over.
    pub fn visible(&self, line: &Line) -> bool {
        if !self.has_human() || self.game.end().is_some() {
            return true;
        }
        match &line.kind {
            Kind::Comment => false,
            Kind::Told(_) => Side::ALL.into_iter().any(|s| *self.seat(s) == Seat::Human && line.reaches(s)),
            Kind::Note => true,
        }
    }

    pub fn game(&self) -> &Game {
        &self.game
    }

    pub fn mode(&self) -> Mode {
        self.game.mode()
    }

    pub fn set_mode(&mut self, mode: Mode) {
        if self.game.mode() == mode {
            return;
        }
        self.stop();
        // The agents were briefed on the other mode's rules.
        self.workers = [const { None }; 4];
        self.game.set_mode(mode);
        self.changes += 1;
    }

    pub fn seat(&self, side: Side) -> &Seat {
        &self.seats[side as usize]
    }

    pub fn models(&self, kind: BackendKind) -> &[ModelOption] {
        self.models.get(&kind).map_or(&[], Vec::as_slice)
    }

    pub fn log(&self) -> &[Line] {
        &self.log
    }

    pub fn trouble(&self) -> Option<&str> {
        self.trouble.as_deref()
    }

    pub fn paused(&self) -> bool {
        self.paused
    }

    pub fn stepping(&self) -> bool {
        self.stepping
    }

    pub fn changes(&self) -> u64 {
        self.changes
    }

    /// Whose answer is awaited, and what can be shown of it.
    pub fn busy(&self) -> Option<(Side, &str)> {
        self.pending.as_ref().map(|p| (p.side, self.live.as_str()))
    }

    /// Whether the awaited answer is a message rather than a move.
    pub fn talking(&self) -> bool {
        self.pending.as_ref().is_some_and(|p| !p.job.is_move())
    }

    /// Whether the user may see a "Writing…" bubble for the awaited talk.
    pub fn showing_talk(&self) -> bool {
        self.pending.as_ref().is_some_and(|p| p.job.visible())
    }

    pub fn has_human(&self) -> bool {
        self.seats.contains(&Seat::Human)
    }

    /// Whether a person is still playing, rather than watching the others finish.
    fn person_plays(&self) -> bool {
        Side::ALL.into_iter().any(|s| *self.seat(s) == Seat::Human && self.game.position().alive(s))
    }

    pub fn human_to_move(&self) -> bool {
        *self.seat(self.game.turn()) == Seat::Human && self.game.end().is_none()
    }

    /// Waits for [`Table::advance`].
    pub fn waiting(&self) -> bool {
        self.game.end().is_none()
            && self.pending.is_none()
            && self.replies.is_empty()
            && self.trouble.is_none()
            && !self.human_to_move()
            && (self.paused || self.stepping && !self.person_plays() && !self.step)
    }

    pub fn advance(&mut self) {
        self.paused = false;
        self.step = true;
    }

    pub fn pause(&mut self) {
        self.paused = true;
        self.stop();
    }

    pub fn set_stepping(&mut self, stepping: bool) {
        self.changes += u64::from(self.stepping != stepping);
        self.stepping = stepping;
    }

    pub fn retry(&mut self) {
        if self.trouble.take().is_some() {
            self.advance();
        }
    }

    /// Puts another player on `side`, who takes over as it stands. Machines among themselves wait for a go,
    /// since agents cost usage.
    pub fn set_seat(&mut self, side: Side, seat: Seat) {
        if *self.seat(side) == seat {
            return;
        }
        let had_human = self.has_human();
        // Another thinking time counts from the next move on.
        let same = matches!((self.seat(side), &seat), (Seat::Engine { .. }, Seat::Engine { .. }));
        self.seats[side as usize] = seat;
        self.changes += 1;
        if !same {
            self.stop();
            // The others were told who they play against.
            self.workers = [const { None }; 4];
            self.talk.allies[side as usize] = None;
            self.judged[side as usize] = None;
        }
        if !self.has_human() {
            self.paused |= had_human;
        } else if !had_human {
            self.paused = false;
        }
    }

    pub fn restart(&mut self, game: Game) {
        self.stop();
        self.workers = [const { None }; 4];
        self.game = game;
        self.log.clear();
        self.talk.allies = [None; 4];
        self.talk.read = [0; 4];
        self.judged = [const { None }; 4];
        self.paused = !self.has_human();
        self.changes += 1;
    }

    /// Drops the awaited answer, and an agent that was working on it.
    fn stop(&mut self) {
        if let Some(pending) = self.pending.take() {
            self.workers[pending.side as usize] = None;
        }
        self.live.clear();
        self.trouble = None;
        self.step = false;
        self.replies.clear();
        self.reset_replies();
        self.consulted = None;
    }

    fn reset_replies(&mut self) {
        self.reply_counts = [0; 4];
        self.burst_replies = 0;
    }

    fn has_news(&self, side: Side) -> bool {
        self.log[self.talk.read[side as usize]..].iter().any(|l| l.reaches(side) && l.from != Some(side))
    }

    /// Queues a player to speak out of turn, within the burst budget.
    fn queue_reply(&mut self, side: Side, visible: bool) {
        if self.talker(side).is_none() {
            return;
        }
        if let Some(existing) = self.replies.iter_mut().find(|r| r.side == side) {
            existing.visible |= visible;
            return;
        }
        let queued = self.replies.len() as u8;
        if self.reply_counts[side as usize] >= MAX_REPLIES_PER_SIDE
            || self.burst_replies.saturating_add(queued) >= MAX_REPLIES_PER_BURST
        {
            return;
        }
        self.replies.push_back(Reply { side, visible });
    }

    /// Gives players whom `from` just messaged a chance to talk without a turn.
    fn notify_recipients(&mut self, from: Side, to: &[Side]) {
        if self.talk.silent {
            return;
        }
        let over = self.game.end().is_some();
        let visible = !self.has_human() || over || to.is_empty() || to.iter().any(|s| *self.seat(*s) == Seat::Human);
        let skip_turn = !over && !self.paused && !self.human_to_move();
        let targets: Vec<Side> = if to.is_empty() { (1..4).map(|n| from.after(n)).collect() } else { to.to_vec() };
        for side in targets {
            if side == from || (!over && !self.game.position().alive(side)) {
                continue;
            }
            // Whoever is next to move reads the message on their turn right away.
            if skip_turn && side == self.game.turn() {
                continue;
            }
            self.queue_reply(side, visible);
        }
    }

    pub fn play_human(&mut self, mv: &str) -> Result<(), String> {
        if !self.human_to_move() {
            return Err("It isn't your move".into());
        }
        self.game.play(mv)?;
        self.reset_replies();
        let turn = self.game.turn();
        if self.game.end().is_none() && !self.paused {
            self.replies.retain(|r| r.side != turn);
        }
        self.changes += 1;
        Ok(())
    }

    /// Back to a person's turn, or by one turn if there is nobody.
    pub fn undo(&mut self) {
        self.stop();
        // Nobody may remember what is taken back.
        self.workers = [const { None }; 4];
        while self.game.undo() && self.has_human() && !self.human_to_move() {}
        self.paused |= !self.human_to_move();
        let left = self.game.played().len();
        self.log.retain(|l| l.after <= left);
        for read in &mut self.talk.read {
            *read = (*read).min(self.log.len());
        }
        self.changes += 1;
    }

    /// Takes in what the players reported and asks the next one. Call it every frame.
    pub fn tick(&mut self) {
        while let Ok(report) = self.reports.try_recv() {
            match report {
                Report::Models(kind, models) => {
                    self.models.insert(kind, models);
                }
                Report::Say { id, say } if self.pending.as_ref().is_some_and(|p| p.id == id) => self.hear(say),
                Report::Usage(command) => {
                    if let Some(usage) = &self.usage {
                        let _ = usage.commands.send(command);
                    }
                }
                // From a player that was stopped.
                Report::Say { .. } => {}
            }
        }
        if self.pending.is_some() || self.trouble.is_some() {
            return;
        }
        while let Some(reply) = self.replies.pop_front() {
            if self.has_news(reply.side) {
                self.reply_counts[reply.side as usize] = self.reply_counts[reply.side as usize].saturating_add(1);
                self.burst_replies = self.burst_replies.saturating_add(1);
                self.ask(reply.side, Job::Reply { visible: reply.visible }, None);
                return;
            }
        }
        if self.game.end().is_none() && !self.human_to_move() && !self.waiting() && !self.hold {
            let side = self.game.turn();
            if self.consulted != Some(self.game.played().len()) && self.wants_a_word(side) {
                self.consulted = Some(self.game.played().len());
                self.ask(side, Job::Consult { visible: !self.has_human() }, None);
            } else {
                self.step = false;
                self.ask(side, Job::Move { tries: 1, said: String::new(), told: Vec::new() }, None);
            }
        }
    }

    /// Whether someone should speak for this engine now. Each time costs usage, so with nothing new only now and then.
    fn wants_a_word(&self, side: Side) -> bool {
        if !matches!(self.seat(side), Seat::Engine { .. }) || self.talker(side).is_none() {
            return false;
        }
        let round = rounds(&self.game).len();
        let (commentary, discussion) = self.conversation();
        self.has_news(side) || discussion && round % 4 == 1 || commentary == Commentary::All && !self.has_human()
    }

    fn ask(&mut self, side: Side, job: Job, refused: Option<&str>) {
        let id = self.next_id;
        self.next_id += 1;
        self.live.clear();
        let is_move = job.is_move();
        let mut pending = Pending { id, side, job, stop: None };
        if is_move && matches!(self.seat(side), Seat::Engine { .. }) {
            let stop = Arc::new(AtomicBool::new(false));
            pending.stop = Some(Arc::clone(&stop));
            self.pending = Some(pending);
            self.think(id, side, stop);
            return;
        }
        let Some(talker) = self.talker(side) else { return };
        let engine = matches!(self.seat(side), Seat::Engine { .. });
        let read = self.talk.read[side as usize];
        let from_host = self.log[read..].iter().any(|l| l.reaches(side) && l.from.is_none());
        let known = self.log.iter().enumerate().filter(|(_, l)| l.known_to(side));
        // What it said itself since is nothing new to it.
        let (new, mut heard): (Vec<_>, Vec<_>) = known.partition(|(n, l)| *n >= read && l.from != Some(side));
        let count = new.len();
        heard.extend(new);
        let heard = heard.into_iter().map(|(_, l)| l.heard_by(side)).collect();
        let scene = Scene {
            game: &self.game,
            me: side,
            players: Side::ALL.map(|s| self.seat(s).described()),
            person: self.has_human(),
            commentary: self.talk.commentary,
            discussion: !self.talk.silent,
            checked: self.checked(),
            style: self.style(side),
            heard,
            new: count,
        };
        let ally = self.ally(side);
        let ask = Ask { origin: "game.quad",
            id,
            briefing: prompt::briefing(&scene, engine),
            prompt: match (&pending.job, refused) {
                (Job::Reply { .. }, _) => prompt::reply_request(&scene, engine.then_some(ally), from_host),
                (Job::Consult { .. }, _) => prompt::consult(&scene, ally, self.judged[side as usize].as_deref()),
                (Job::Move { .. }, Some(why)) => prompt::rejection(&scene, why),
                (Job::Move { .. }, None) => prompt::move_request(&scene),
            },
            // Only engines for two players look at it.
            game: crate::game::Game::default(),
        };
        let worker = &mut self.workers[side as usize];
        if worker.is_none() {
            *worker = Worker::spawn(&self.rt, &talker, self.reporter.clone());
        }
        if worker.as_ref().is_some_and(|w| w.ask(ask)) {
            self.pending = Some(pending);
            self.talk.read[side as usize] = self.log.len();
        } else {
            *worker = None;
            // An engine can do without its speaker.
            if is_move {
                self.trouble = Some(format!("{} stopped", side.name()));
            } else {
                self.note(side, "Its agent stopped".into());
            }
        }
    }

    /// Whom an engine secretly plays with.
    fn ally(&self, side: Side) -> Option<Side> {
        self.talk.allies[side as usize].filter(|s| self.game.position().alive(*s))
    }

    fn think(&self, id: u64, side: Side, stop: Arc<AtomicBool>) {
        let Seat::Engine { seconds } = *self.seat(side) else { return };
        let ally = self.ally(side);
        let (engine, game, reporter) = (Arc::clone(&self.engine), self.game.clone(), self.reporter.clone());
        std::thread::spawn(move || {
            let time = Duration::from_secs_f32(seconds.clamp(0.05, 600.0));
            let told = |t: &Thought| reporter.say(id, Say::Eval(format!("depth {} · {}", t.depth, evaluation(t.value))));
            let thought = engine.get_or_init(Engine::for_this_computer).think(&game, ally, time, &stop, told);
            reporter.say(id, match thought {
                Some(Thought { mv: Some(mv), .. }) => Say::Done(mv.to_string()),
                Some(_) => Say::Done("resign".into()),
                None => Say::Failed("found no move".into()),
            });
        });
    }

    fn hear(&mut self, say: Say) {
        let Some((side, is_move)) = self.pending.as_ref().map(|p| (p.side, p.job.is_move())) else { return };
        match say {
            Say::Text(chunk) => self.live.push_str(&chunk),
            Say::Eval(eval) => {
                self.judged[side as usize] = Some(eval.clone());
                self.live = eval;
            }
            Say::Thought(_) | Say::Plan(_) => {}
            Say::Tool(what) => self.note(side, format!("Tool call: {}", what.chars().take(200).collect::<String>())),
            Say::Failed(why) => {
                self.pending = None;
                self.live.clear();
                if is_move {
                    self.trouble = Some(format!("{}: {why}", self.seat(side).name()));
                } else {
                    // The game goes on without its words.
                    self.note(side, format!("No answer: {why}"));
                }
            }
            Say::Done(text) => self.answer(&text),
        }
    }

    fn answer(&mut self, text: &str) {
        let Some(mut pending) = self.pending.take() else { return };
        let side = pending.side;
        self.live.clear();
        let is_reply = matches!(pending.job, Job::Reply { .. });
        let (tries, mut said, mut pending_told) = match &mut pending.job {
            Job::Move { tries, said, told } => (Some(*tries), std::mem::take(said), std::mem::take(told)),
            Job::Consult { .. } | Job::Reply { .. } => (None, String::new(), Vec::new()),
        };
        let engine = matches!(self.seat(side), Seat::Engine { .. });
        let mut ideas = Vec::new();
        let mv = if engine && tries.is_some() {
            Some(text.to_owned())
        } else {
            let answer = read_answer(text, side);
            if !self.talk.silent || is_reply {
                for (to, text) in answer.told {
                    pending_told.push(to.clone());
                    self.say(side, Kind::Told(to), text);
                }
            }
            if let (true, Some(ally)) = (engine, answer.ally) {
                self.talk.allies[side as usize] = ally;
                self.changes += 1;
            }
            if said.is_empty() {
                said = answer.said;
            }
            ideas = answer.ideas;
            answer.mv
        };
        let Some(tries) = tries else {
            ideas.retain(|i| self.game.position().on(i.from).is_some_and(|m| (m.side == side) != i.reply));
            for idea in &mut ideas {
                idea.aside = true;
            }
            if is_reply && self.game.end().is_some() && !self.has_human() {
                // Post-game open remark to the host and everyone.
                self.say_with_ideas(side, Kind::Told(Vec::new()), said, ideas);
            } else {
                self.say_with_ideas(side, Kind::Comment, said, ideas);
            }
            for to in pending_told {
                self.notify_recipients(side, &to);
            }
            return;
        };
        let result = match mv {
            Some(mv) if self.checked() => self.game.play(&mv),
            Some(mv) => self.game.play_unchecked(&mv),
            None => Err("Your answer had no line of the form MOVE: <move>".into()),
        };
        match result {
            Ok(()) => {
                // Arrows whose piece isn't there are of no use.
                ideas.retain(|i| self.game.position().on(i.from).is_some_and(|m| (m.side == side) != i.reply));
                if !said.is_empty() || !ideas.is_empty() {
                    self.log.push(Line { from: Some(side), after: self.game.played().len(), kind: Kind::Comment, text: said, ideas });
                }
                self.reset_replies();
                let turn = self.game.turn();
                if self.game.end().is_none() && !self.paused {
                    self.replies.retain(|r| r.side != turn);
                }
                for to in pending_told {
                    self.notify_recipients(side, &to);
                }
                self.changes += 1;
            }
            Err(why) => {
                self.note(side, format!("Not played: {why}"));
                if tries >= TRIES {
                    self.trouble = Some(format!("{} didn't give a legal move in {tries} tries", self.seat(side).name()));
                } else {
                    self.ask(side, Job::Move { tries: tries + 1, said, told: pending_told }, Some(&why));
                }
            }
        }
    }

    fn say(&mut self, from: Side, kind: Kind, text: String) {
        self.say_with_ideas(from, kind, text, Vec::new());
    }

    fn say_with_ideas(&mut self, from: Side, kind: Kind, text: String, ideas: Vec<Idea>) {
        if !text.is_empty() || !ideas.is_empty() {
            self.log.push(Line { from: Some(from), after: self.game.played().len(), kind, text, ideas });
            self.changes += 1;
        }
    }

    fn note(&mut self, from: Side, text: String) {
        self.say(from, Kind::Note, text);
    }

    /// Everything that a later [`Table::load`] needs.
    pub fn save(&self) -> String {
        // One that was against the rules is marked.
        let mark = |p: &Played| if p.legal { "" } else { "!" };
        let moves = self.game.played().iter().map(|p| p.mv.map_or("resign".into(), |m| format!("{}{m}", mark(p)))).collect();
        let start = Some(&self.game.positions()[0]).filter(|p| **p != Position::default()).map(Position::fen4);
        let saved = Saved {
            start,
            mode: self.game.mode(),
            seats: self.seats.clone(),
            moves,
            stepping: self.stepping,
            log: self.log.clone(),
            talk: self.talk.clone(),
        };
        serde_json::to_string(&saved).unwrap_or_default()
    }

    /// Takes over a saved game. Machines wait for a go.
    pub fn load(&mut self, text: &str) -> Result<(), String> {
        let saved: Saved = serde_json::from_str(text).map_err(|e| e.to_string())?;
        let mut game = saved
            .start
            .as_deref()
            .map_or_else(|| Ok(Game::with_mode(saved.mode)), |fen| Game::from_fen4_with_mode(fen, saved.mode))?;
        for mv in &saved.moves {
            match mv.strip_prefix('!') {
                Some(mv) => game.play_unchecked(mv)?,
                None => game.play(mv)?,
            }
        }
        self.stop();
        self.workers = [const { None }; 4];
        (self.game, self.seats, self.stepping, self.log) = (game, saved.seats, saved.stepping, saved.log);
        self.talk = saved.talk;
        for read in &mut self.talk.read {
            *read = (*read).min(self.log.len());
        }
        self.paused = !self.human_to_move();
        Ok(())
    }
}

impl Table {
    /// The moves as chess.com writes them for four, with all that was said.
    pub fn pgn4(&self) -> String {
        let variant = match self.game.mode() {
            Mode::Points => "FFA",
            Mode::LastManStanding => "Last Man Standing",
        };
        let mut out = format!("[Site \"Acrux Games\"]\n[Variant \"{variant}\"]\n");
        for side in Side::ALL {
            out += &format!("[{} \"{}\"]\n", side.name(), self.seat(side).name().replace('"', "'"));
        }
        if self.game.positions()[0] != Position::default() {
            out += &format!("[StartFen4 \"{}\"]\n", self.game.positions()[0].fen4());
        }
        if self.game.end().is_some() {
            let result = match self.game.mode() {
                Mode::Points => Side::ALL.map(|s| format!("{}: {}", s.name(), self.game.score(s))).join(" - "),
                Mode::LastManStanding => self.game.result().unwrap_or_default(),
            };
            out += &format!("[Result \"{result}\"]\n");
        }
        let mut n = 0;
        for (number, round) in rounds(&self.game).into_iter().enumerate() {
            out += &format!("\n{}. ", number + 1);
            for (k, played) in round.iter().enumerate() {
                n += 1;
                out += if k > 0 { " .. " } else { "" };
                out += if played.mv.is_some() { &played.shown } else { "R" };
                for line in self.log.iter().filter(|l| l.after == n && l.kind != Kind::Note && self.visible(l) && !l.text.is_empty()) {
                    let to = match &line.kind {
                        Kind::Told(to) if to.is_empty() => " to all".to_owned(),
                        Kind::Told(to) => format!(" to {}", to.iter().map(|s| s.name()).collect::<Vec<_>>().join(" and ")),
                        _ => String::new(),
                    };
                    let text = line.text.replace(['{', '}'], "|").replace('\n', " ");
                    out += &format!(" {{ {}{to}: {text} }}", line.from.map_or("Host", Side::name));
                }
            }
        }
        out + "\n"
    }
}

/// In pawns, or "wins" and "loses" when that is certain.
fn evaluation(value: i32) -> String {
    match value {
        5001.. => "wins".into(),
        ..=-5001 => "comes last".into(),
        _ => format!("{:+.1}", value as f32 / 100.0),
    }
}

/// The turns by rounds, each beginning with the first one still playing.
pub fn rounds(game: &Game) -> Vec<&[Played]> {
    game.played().chunk_by(|a, b| (a.by as usize) < b.by as usize).collect()
}

/// "Blue is out: checkmate by Red".
pub fn farewell(side: Side, why: Fall, mode: Mode) -> String {
    let how = match why {
        Fall::Mated { by } => format!("checkmate by {}", by.name()),
        Fall::Taken { by } => format!("{} took the king", by.name()),
        Fall::Stalemated if mode == Mode::Points => "stalemate, for 20 points".into(),
        Fall::Stalemated => "stalemate".into(),
        Fall::Resigned => "gave up".into(),
    };
    format!("{} is out: {how}", side.name())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    fn table() -> Table {
        Table::new(Arc::new(|| {})).unwrap()
    }

    fn wait(table: &mut Table, until: impl Fn(&Table) -> bool) {
        let started = Instant::now();
        while !until(table) {
            assert!(started.elapsed() < Duration::from_secs(20), "{:?}", table.trouble);
            table.tick();
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    fn fast(table: &mut Table) {
        for side in Side::ALL {
            if matches!(table.seat(side), Seat::Engine { .. }) {
                table.set_seat(side, Seat::Engine { seconds: 0.05 });
            }
        }
    }

    #[test]
    fn a_person_plays_three_engines_takes_back_and_continues_later() {
        let mut t = table();
        assert_eq!(*t.seat(Side::Blue), Seat::Engine { seconds: 15.0 });
        fast(&mut t);
        assert!(t.play_human("h2h5").is_err());
        t.play_human("h2h3").unwrap();
        assert!(t.play_human("b7b8").is_err());
        wait(&mut t, Table::human_to_move);
        assert_eq!(t.game().played().len(), 4);
        t.play_human("g1f2").unwrap_err();
        t.play_human("d2d3").unwrap();
        t.undo();
        assert_eq!(t.game().played().len(), 4);
        t.undo();
        assert!(t.game().played().is_empty() && t.human_to_move() && !t.paused());

        t.play_human("h2h3").unwrap();
        wait(&mut t, Table::human_to_move);
        let mut back = table();
        back.load(&t.save()).unwrap();
        assert_eq!((back.save(), back.game().position()), (t.save(), t.game().position()));
        assert!(back.pgn4().contains("\n1. h2-h3 .. "));
        assert!(back.load("{").is_err());
        assert_eq!(back.game().played().len(), 4);
    }

    #[test]
    fn machines_alone_wait_for_a_go() {
        let mut t = table();
        t.set_seat(Side::Red, Seat::engine());
        fast(&mut t);
        t.tick();
        assert!(t.waiting() && t.busy().is_none());
        t.set_stepping(true);
        t.advance();
        wait(&mut t, Table::waiting);
        assert_eq!(t.game().played().len(), 1);
        t.set_stepping(false);
        wait(&mut t, |t| t.game().played().len() >= 5);
        t.pause();
        let count = t.game().played().len();
        for _ in 0..20 {
            t.tick();
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(t.game().played().len(), count);
    }

    fn claude() -> Seat {
        Seat::Agent { kind: BackendKind::Claude, model: None, effort: None }
    }

    /// Answers for whoever is asked.
    fn answer(t: &mut Table, text: &str) {
        let id = t.pending.as_ref().expect("someone is asked").id;
        t.reporter.say(id, Say::Done(text.into()));
        t.tick();
    }

    fn told(from: Side, to: &[Side], after: usize, text: &str) -> Line {
        Line { from: Some(from), after, kind: Kind::Told(to.to_vec()), text: text.into(), ideas: Vec::new() }
    }

    #[test]
    fn an_agent_is_asked_again_and_its_comment_is_kept() {
        let mut t = table();
        t.seats = [claude(), Seat::Human, Seat::Human, Seat::Human];
        t.workers[0] = Some(Worker::mute(&t.rt));
        t.tick();
        answer(&mut t, "I open the file.\nTO BLUE: Peace?\nMOVE: d2d5");
        assert_eq!(t.log()[0], told(Side::Red, &[Side::Blue], 0, "Peace?"));
        assert!(t.log()[1].kind == Kind::Note && t.log()[1].text.contains("can't go to d5") && t.busy().is_some());
        answer(&mut t, "Sorry.\nMOVE: d2d4");
        assert_eq!((t.game().played()[0].shown.as_str(), t.game().turn()), ("d2-d4", Side::Blue));
        assert!(t.log()[2].known_to(Side::Red) && !t.log()[2].known_to(Side::Blue));
        let comment = Line { from: Some(Side::Red), after: 1, kind: Kind::Comment, text: "I open the file.".into(), ideas: Vec::new() };
        assert_eq!(t.log()[2], comment);
        // A person who plays reads the message, but not the comment.
        assert!(t.visible(&t.log()[0]) && !t.visible(&comment));
        t.undo();
        assert!(t.game().played().is_empty() && !t.log().contains(&comment));
    }

    /// `cargo test --lib real_agents -- --ignored --nocapture`
    #[test]
    #[ignore = "asks Kimi Code, which uses the plan"]
    fn real_kimi_moves() {
        let mut t = table();
        t.set_seat(Side::Blue, Seat::Agent {
            kind: BackendKind::Kimi,
            model: Some("kimi-code/k3.2-flash".into()),
            effort: Some("low".into()),
        });
        t.play_human("h2h3").unwrap();
        let started = Instant::now();
        while t.game().played().len() < 2 {
            t.tick();
            assert!(started.elapsed() < Duration::from_secs(400) && t.trouble().is_none(), "{:?} {:?}", t.trouble(), t.log());
            std::thread::sleep(Duration::from_millis(20));
        }
        println!("{:?} {:?}", started.elapsed(), t.log());
    }

    #[test]
    #[ignore = "asks Claude Code, which uses the plan"]
    fn real_agents_negotiate() {
        let mut t = table();
        fast(&mut t);
        t.fallback = Some(BackendKind::Claude);
        t.send(vec![Side::Blue], "Let's team up against Green: I leave your pieces alone if you leave mine. Deal?");
        let started = Instant::now();
        while t.log().len() < 2 || t.busy().is_some() {
            t.tick();
            assert!(started.elapsed() < Duration::from_secs(120), "{:?}", t.log());
            std::thread::sleep(Duration::from_millis(20));
        }
        t.play_human("h2h3").unwrap();
        while !t.human_to_move() {
            t.tick();
            assert!(started.elapsed() < Duration::from_secs(400) && t.trouble().is_none(), "{:?} {:?}", t.trouble(), t.log());
            std::thread::sleep(Duration::from_millis(20));
        }
        for line in t.log() {
            println!("{line:?}");
        }
        println!("allies: {:?}", t.talk.allies);
        assert!(t.log().iter().any(|l| l.from == Some(Side::Blue) && matches!(l.kind, Kind::Told(_))));
        assert!(t.log().iter().all(|l| l.kind != Kind::Note), "a tool or a failure");
    }

    #[test]
    fn alliances_can_conflict_and_stay_unknown() {
        let mut t = table();
        fast(&mut t);
        t.fallback = Some(BackendKind::Claude);
        t.workers = std::array::from_fn(|_| Some(Worker::mute(&t.rt)));
        // Blue promises Red and Yellow the same, and sides with Yellow, who sides with Green.
        t.send(vec![Side::Blue], "With me?");
        t.tick();
        answer(&mut t, "TO RED: I am with you\nTO YELLOW: I am with you\nALLY: yellow");
        t.send(vec![Side::Yellow], "And you?");
        t.tick();
        answer(&mut t, "TO BLUE: Of course\nALLY: green");
        assert_eq!((t.ally(Side::Blue), t.ally(Side::Yellow), t.ally(Side::Green)), (Some(Side::Yellow), Some(Side::Green), None));
        let seen: Vec<_> = t.log().iter().filter(|l| t.visible(l)).map(|l| l.text.as_str()).collect();
        assert_eq!(seen, ["With me?", "I am with you", "And you?"]);
        assert!(!t.pgn4().contains("Of course"));
    }

    #[test]
    fn without_a_person_moves_can_go_unchecked_and_have_arrows() {
        let mut t = table();
        t.seats = std::array::from_fn(|_| claude());
        t.workers = std::array::from_fn(|_| Some(Worker::mute(&t.rt)));
        t.talk.unchecked = true;
        t.set_stepping(true);
        t.advance();
        t.tick();
        answer(&mut t, "ARROWS: g5g9 a1a2 b7b8\nREPLY: b7c7\nMOVE: g1g5");
        assert!(!t.game().played()[0].legal);
        let ideas: Vec<_> = t.ideas(1).iter().map(|(s, i)| (*s, i.from.to_string(), i.reply)).collect();
        assert_eq!(ideas, [(Side::Red, "g5".into(), false), (Side::Red, "b7".into(), true)]);
        let mut back = table();
        back.load(&t.save()).unwrap();
        assert_eq!((back.game().position(), back.log()), (t.game().position(), t.log()));
        t.set_seat(Side::Blue, Seat::Human);
        assert!(t.checked() && t.ideas(1).is_empty());
    }

    #[test]
    fn private_messages_stay_private_and_are_answered_at_once() {
        let mut t = table();
        t.seats = [Seat::Human, claude(), claude(), claude()];
        t.workers = std::array::from_fn(|_| Some(Worker::mute(&t.rt)));
        assert_eq!((t.writer(), t.hears(Side::Red), t.hears(Side::Blue)), (Some(Side::Red), false, true));
        t.send(vec![Side::Yellow], " Together against Blue? ");
        t.tick();
        assert!(t.talking() && t.showing_talk() && t.busy().unwrap().0 == Side::Yellow && t.human_to_move());
        answer(&mut t, "Red is naive.\nTO RED: Deal.\nTO GREEN: Red wants to team up, stay ready");
        // Green gets a chance to react out of turn to Yellow's private message, without leaking it to Red.
        assert_eq!((t.busy().map(|(s, _)| s), t.talking(), t.showing_talk()), (Some(Side::Green), true, false));
        let before_pass = t.log().len();
        answer(&mut t, "PASS");
        assert!(t.busy().is_none() && t.log().len() == before_pass);
        let seen: Vec<_> = t.log().iter().filter(|l| t.visible(l)).map(|l| l.text.as_str()).collect();
        assert_eq!(seen, ["Together against Blue?", "Deal."]);
        // Each hears only what is meant for it.
        let heard = |side| t.log().iter().filter(|l| l.reaches(side)).map(|l| l.heard_by(side)).collect::<Vec<_>>();
        assert!(heard(Side::Blue).is_empty());
        assert_eq!(heard(Side::Green), ["Yellow, to you alone: Red wants to team up, stay ready"]);
        assert_eq!(heard(Side::Yellow)[..2], ["Red, to you alone: Together against Blue?", "You, to Red: Deal."]);
        // An open message gives every living agent a chance to respond, or stay quiet.
        t.send(Vec::new(), "Good luck");
        t.tick();
        assert!(heard_all(&t, "Good luck"));
        for side in [Side::Blue, Side::Yellow, Side::Green] {
            assert_eq!((t.busy().map(|(s, _)| s), t.showing_talk()), (Some(side), true));
            answer(&mut t, "PASS");
        }
        assert!(t.busy().is_none());
    }

    fn heard_all(t: &Table, text: &str) -> bool {
        Side::ALL.into_iter().all(|s| t.log().iter().any(|l| l.reaches(s) && l.text == text))
    }

    #[test]
    fn agents_talk_without_a_turn_can_pass_or_contact_others_and_keep_explaining_moves() {
        let mut t = table();
        t.seats = std::array::from_fn(|_| claude());
        t.workers = std::array::from_fn(|_| Some(Worker::mute(&t.rt)));
        t.set_stepping(true);
        t.advance();
        t.tick();
        // Red moves, explains its move, and writes privately to Yellow (not Blue, who moves next).
        assert_eq!((t.busy().map(|(s, _)| s), t.talking()), (Some(Side::Red), false));
        answer(&mut t, "I claim the center with d4.\nTO YELLOW: Let's pressure Green.\nMOVE: d2d4");
        assert_eq!(t.game().turn(), Side::Blue);
        // Yellow wakes up out of turn before Blue moves, and contacts Green as well as replying to Red.
        assert_eq!((t.busy().map(|(s, _)| s), t.talking(), t.showing_talk()), (Some(Side::Yellow), true, true));
        answer(&mut t, "Red may be bluffing.\nTO RED: Deal.\nTO GREEN: Red is targeting you.");
        // Yellow's spectator aside stays a Comment (never broadcast to all players).
        assert!(t.log().iter().any(|l| l.from == Some(Side::Yellow) && l.kind == Kind::Comment && l.text == "Red may be bluffing."));
        assert!(!t.log().iter().any(|l| l.text == "Red may be bluffing." && matches!(l.kind, Kind::Told(_))));
        // Red chooses not to respond (PASS logs nothing).
        assert_eq!(t.busy().map(|(s, _)| s), Some(Side::Red));
        let count = t.log().len();
        answer(&mut t, "PASS");
        assert_eq!(t.log().len(), count);
        // Green gets a chance to react to Yellow, warns Blue (next to move) and replies to Yellow.
        assert_eq!(t.busy().map(|(s, _)| s), Some(Side::Green));
        answer(&mut t, "TO BLUE: Red and Yellow are plotting!\nTO YELLOW: Thanks for the warning.");
        // Blue is next to move, so Blue is NOT asked out of turn; Yellow gets its second reply and passes.
        assert_eq!(t.busy().map(|(s, _)| s), Some(Side::Yellow));
        answer(&mut t, "PASS");
        // Now the table waits for the user to step to Blue's move, which reads Green's warning and explains its own move.
        assert!(t.waiting());
        t.advance();
        t.tick();
        assert_eq!((t.busy().map(|(s, _)| s), t.talking()), (Some(Side::Blue), false));
        answer(&mut t, "I push c7 to contest the center while watching Red.\nMOVE: b7c7");
        assert!(t.log().iter().any(|l| l.from == Some(Side::Red) && l.kind == Kind::Comment && l.text == "I claim the center with d4."));
        assert!(t.log().iter().any(|l| l.from == Some(Side::Blue) && l.kind == Kind::Comment && l.text.contains("contest the center")));
    }

    #[test]
    fn responding_agents_keep_their_arrows_marked_as_aside() {
        let mut t = table();
        t.seats = std::array::from_fn(|_| claude());
        t.workers = std::array::from_fn(|_| Some(Worker::mute(&t.rt)));
        t.set_stepping(true);
        t.advance();
        t.tick();
        // Main agent moves and shows both an own-piece arrow and an expected reply.
        answer(&mut t, "Claiming d4.\nTO YELLOW: Ready?\nARROWS: d4d6\nREPLY: b7c7\nMOVE: d2d4");
        // Yellow responds out of turn with arrows and no spectator text.
        assert_eq!((t.busy().map(|(s, _)| s), t.talking()), (Some(Side::Yellow), true));
        answer(&mut t, "TO RED: Coming to help.\nARROWS: g13g11\nREPLY: d4d5");
        assert_eq!(t.busy().map(|(s, _)| s), Some(Side::Red));
        answer(&mut t, "PASS");
        let ideas: Vec<_> = t.ideas(1).into_iter().map(|(by, i)| (by, i.from.to_string(), i.to.to_string(), i.reply, i.aside)).collect();
        assert_eq!(ideas, [
            (Side::Red, "d4".into(), "d6".into(), false, false),
            (Side::Red, "b7".into(), "c7".into(), true, false),
            (Side::Yellow, "g13".into(), "g11".into(), false, true),
            (Side::Yellow, "d4".into(), "d5".into(), true, true),
        ]);
        // Saving and loading keeps the distinction, and legacy saves without `aside` default to false.
        let mut back = table();
        back.load(&t.save()).unwrap();
        assert_eq!(back.ideas(1), t.ideas(1));
        let legacy = t.save().replace(r#","aside":true"#, "");
        back.load(&legacy).unwrap();
        assert!(back.ideas(1).iter().all(|(_, i)| !i.aside));
    }

    #[test]
    fn out_of_turn_chatter_is_bounded_and_respects_discussion_setting() {
        let mut t = table();
        t.seats = std::array::from_fn(|_| claude());
        t.workers = std::array::from_fn(|_| Some(Worker::mute(&t.rt)));
        t.set_stepping(true);
        t.advance();
        t.tick();
        answer(&mut t, "Opening.\nTO YELLOW: Ping.\nMOVE: d2d4");
        // Yellow and Red bounce messages back and forth; each is capped at MAX_REPLIES_PER_SIDE.
        let mut replies = 0;
        while let Some((side, _)) = t.busy() {
            assert!(t.talking());
            let target = if side == Side::Yellow { "RED" } else { "YELLOW" };
            answer(&mut t, &format!("TO {target}: Pong {replies}"));
            replies += 1;
            assert!(replies <= MAX_REPLIES_PER_BURST as usize);
        }
        assert_eq!(replies, (MAX_REPLIES_PER_SIDE * 2) as usize);
        assert!(t.waiting());
        // With player discussion off, agent TO lines are ignored and never trigger out-of-turn replies.
        t.set_conversation(Commentary::All, false);
        t.advance();
        t.tick();
        answer(&mut t, "Quiet move.\nTO GREEN: Secret?\nMOVE: b7c7");
        assert!(t.busy().is_none() && t.waiting());
        assert!(!t.log().iter().any(|l| l.text == "Secret?"));
    }

    #[test]
    fn retry_repeats_only_the_failed_step() {
        let mut t = table();
        t.seats = std::array::from_fn(|_| claude());
        t.workers = std::array::from_fn(|_| Some(Worker::mute(&t.rt)));
        t.game.play("h2h3").unwrap();
        t.set_stepping(true);
        t.advance();
        t.tick();
        let id = t.pending.as_ref().unwrap().id;
        t.reporter.say(id, Say::Failed("no connection".into()));
        t.tick();
        assert!(t.trouble().is_some());
        t.retry();
        t.tick();
        assert_eq!(t.busy().unwrap().0, Side::Blue);
        assert_ne!(t.pending.as_ref().unwrap().id, id);
        answer(&mut t, "MOVE: b7c7");
        assert!(t.waiting());
        assert_eq!(t.game.turn(), Side::Yellow);
    }

    #[test]
    fn illegal_move_retry_notifies_recipients_after_legal_move_and_skips_eliminated_sides() {
        let mut t = table();
        t.seats = std::array::from_fn(|_| claude());
        t.workers = std::array::from_fn(|_| Some(Worker::mute(&t.rt)));
        // Eliminate Green first so TO ALL won't wake an eliminated player.
        for mv in ["h2h3", "b7c7", "g13g12", "resign"] {
            t.game.play(mv).unwrap();
        }
        t.set_stepping(true);
        t.advance();
        t.tick();
        // Red tries an illegal move while addressing ALL; no reply runs until Red's move succeeds.
        answer(&mut t, "Opening the center.\nTO ALL: Watch Blue!\nMOVE: d2d5");
        assert_eq!((t.busy().map(|(s, _)| s), t.talking()), (Some(Side::Red), false));
        answer(&mut t, "Sorry.\nMOVE: d2d4");
        // Yellow wakes up (Blue is next to move, Green is out), and Red's explanation was kept.
        assert_eq!((t.busy().map(|(s, _)| s), t.talking()), (Some(Side::Yellow), true));
        answer(&mut t, "PASS");
        assert!(t.waiting());
        assert!(t.log().iter().any(|l| l.from == Some(Side::Red) && l.kind == Kind::Comment && l.text == "Opening the center."));
    }

    #[test]
    fn an_agent_speaks_for_the_engine_and_chooses_its_ally_in_secret() {
        let mut t = table();
        fast(&mut t);
        t.fallback = Some(BackendKind::Claude);
        t.workers = std::array::from_fn(|_| Some(Worker::mute(&t.rt)));
        t.send(vec![Side::Blue], "Shall we team up?");
        t.tick();
        answer(&mut t, "TO RED: Gladly.\nALLY: red");
        assert_eq!(t.ally(Side::Blue), Some(Side::Red));
        assert!(t.log().iter().all(|l| !l.text.to_lowercase().contains("ally:")));
        assert!(!t.wants_a_word(Side::Blue), "it has read everything");
        t.play_human("h2h3").unwrap();
        // Red's open claim lets Yellow and Green react out of turn before Blue's consultation.
        t.send(Vec::new(), "Blue is with me!");
        t.tick();
        for side in [Side::Yellow, Side::Green] {
            assert_eq!((t.busy().unwrap().0, t.talking()), (side, true));
            answer(&mut t, "PASS");
        }
        // Blue breaks its word on its turn, and remains the ally's only secret.
        assert_eq!((t.busy().unwrap().0, t.talking()), (Side::Blue, true));
        answer(&mut t, "ALLY: none");
        assert_eq!(t.ally(Side::Blue), None);
        // Then the engine moves, and its speaker isn't asked twice.
        t.tick();
        assert!(!t.talking());
        wait(&mut t, |t| t.game().played().len() == 2);
        let id = t.pending.as_ref().map(|p| p.id);
        // Without an answer the engine plays on.
        if let Some(id) = id {
            t.reporter.say(id, Say::Failed("no connection".into()));
        }
        wait(&mut t, |t| t.game().played().len() >= 3 || t.talking());
        assert!(t.trouble().is_none());

        let mut back = table();
        back.load(&t.save()).unwrap();
        assert_eq!(back.talk, t.talk);
    }

    #[test]
    fn last_man_standing_mode_saves_loads_and_writes_pgn4() {
        let mut t = table();
        assert_eq!(t.mode(), Mode::Points);
        t.set_mode(Mode::LastManStanding);
        assert_eq!(t.mode(), Mode::LastManStanding);
        assert!(t.pgn4().contains("[Variant \"Last Man Standing\"]"));
        let mut back = table();
        back.load(&t.save()).unwrap();
        assert_eq!(back.mode(), Mode::LastManStanding);
        // Saves from before Mode existed still load as Points.
        let legacy = t.save().replace(r#","mode":"LastManStanding""#, "");
        back.load(&legacy).unwrap();
        assert_eq!(back.mode(), Mode::Points);
    }
}
