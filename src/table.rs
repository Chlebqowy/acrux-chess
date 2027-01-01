//! The referee: owns the game, asks whoever is to move, checks the answer and carries the chat.

use crate::usage::Usage;
use crate::game::{Game, Outcome, color_name};
use crate::player::engine::{self, Line};
use crate::player::{Ask, Report, Reporter, Say, Seat, Worker, agent};
use crate::prompt::{self, ChatLine, Who};
use acrux::orbit::acp::ModelOption;
use acrux::orbit::backend::BackendKind;
use cozy_chess::{Color, Square};
use std::collections::HashMap;
use std::sync::{Arc, mpsc};

/// How many answers an agent gets to find a legal move before the game stops for the user.
const TRIES: u32 = 5;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryKind {
    /// A chat message, or an agent's comment on its move.
    Said,
    /// Something the referee noticed: an illegal move, a tool call.
    Note,
    /// In a game without a person, what the person watching says to both players, or one player (`from`) to
    /// the other; and which side has heard it.
    Told { host: bool, heard: [bool; 2] },
    /// A spectator message addressed to one player only.
    Direct { to: Color, heard: bool },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// Rises with every entry, also with those filed further up.
    pub id: u64,
    pub from: Color,
    pub kind: EntryKind,
    pub text: String,
    /// The move it is about: its number in half-moves, from 1.
    pub about: Option<usize>,
    /// Its ideas on the board, checked against the position after that move.
    pub arrows: Vec<Arrow>,
    /// `false` for a person's message until the agent has reacted to it.
    pub(crate) answered: bool,
}

/// An idea to draw on the board.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Arrow {
    /// Whose piece it is.
    pub side: Color,
    /// What a player expects from its opponent, not its own plan.
    pub reply: bool,
    pub from: Square,
    pub to: Square,
}

/// Which model speaks for the engines in a game without a person.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum Voice {
    /// The model it plays against, in a session of its own; without one, the first that is installed.
    #[default]
    Auto,
    Agent(BackendKind),
    Off,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum Commentary {
    #[default]
    All,
    Interesting,
    Off,
}

struct Explanation {
    id: u64,
    side: Color,
    ply: usize,
}

/// A comment on an engine's move that is being written.
struct Comment {
    id: u64,
    side: Color,
    /// `None` for an answer in the chat between moves.
    ply: Option<usize>,
    /// How many of the person's messages it answers.
    messages: usize,
    text: String,
}

/// What a player shows while it thinks.
#[derive(Debug, Clone, Default)]
pub struct Live {
    pub text: String,
    pub thought: String,
    pub eval: String,
}

/// What an agent wrote besides its move.
#[derive(Debug, Clone, Default)]
struct Words {
    said: String,
    /// For its opponent.
    told: String,
}

struct Pending {
    id: u64,
    side: Color,
    /// `None` for a chat answer, else how many tries at a move this is.
    tries: Option<u32>,
    /// Original request held until the private proposal has been simulated.
    review: Option<String>,
    /// How many of the person's messages the agent was shown.
    messages: usize,
    /// The first comment, kept if that try's move was illegal.
    said: Words,
}

/// A game without a person is played one move ahead of what is shown, so that the next move, its
/// comment and its sound are there when they are asked for. While that goes on, this holds the hidden
/// state; `Table::tick` swaps it in for as long as it works on it.
struct Ahead {
    game: Game,
    log: Vec<Entry>,
    live: [Live; 2],
    /// How many moves were shown when it began.
    base: usize,
}

pub struct Table {
    /// The game as shown.
    pub game: Game,
    /// Latest post-game reply from each player.
    pub(crate) closing: [Option<u64>; 2],
    seats: [Seat; 2],
    workers: [Option<Worker>; 2],
    pending: Option<Pending>,
    next_id: u64,
    pub paused: bool,
    /// Illegal moves are played too. See [`Table::checked`].
    unchecked: bool,
    second_pass: bool,
    /// Without a person, every move waits for [`Table::advance`].
    pub stepping: bool,
    /// The next move was asked for.
    step: bool,
    /// How each player was told to play.
    styles: [String; 2],
    /// Set from outside while a comment is being read aloud: the next move isn't shown before its end.
    pub hold: bool,
    /// Set from outside if comments are read aloud at all.
    pub speaking: bool,
    /// Cleared from outside to spend nothing on moves that may never be shown.
    pub may_look_ahead: bool,
    ahead: Option<Box<Ahead>>,
    /// The hidden state is swapped in.
    inside: bool,
    /// A move was made since the players were last changed or stopped.
    going: bool,
    usage: Option<Usage>,
    /// The model that speaks for engines if there is no agent at the board.
    pub fallback: Option<BackendKind>,
    voice: Voice,
    voices: [Option<Worker>; 2],
    comment: Option<Comment>,
    commentary: Commentary,
    discussion: bool,
    explanation: Option<Explanation>,
    /// The line behind the engine's latest move.
    plan: Option<Line>,
    /// Why play stopped; [`Table::retry`] goes on.
    trouble: Option<String>,
    log: Vec<Entry>,
    /// Each side was last shown the messages below this id.
    shown: [u64; 2],
    live: [Live; 2],
    models: HashMap<BackendKind, Vec<ModelOption>>,
    reporter: Reporter,
    reports: mpsc::Receiver<Report>,
    rt: tokio::runtime::Runtime,
}

impl Table {
    pub fn new(white: Seat, black: Seat, wake: Arc<dyn Fn() + Send + Sync>) -> std::io::Result<Self> {
        let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build()?;
        let (tx, reports) = mpsc::channel();
        Ok(Self {
            game: Game::default(),
            seats: [white, black],
            closing: [None; 2],
            workers: [None, None],
            pending: None,
            next_id: 1,
            paused: false,
            unchecked: false,
            second_pass: false,
            stepping: true,
            step: false,
            hold: false,
            speaking: false,
            styles: Default::default(),
            may_look_ahead: true,
            ahead: None,
            inside: false,
            going: false,
            usage: None,
            fallback: None,
            voice: Voice::default(),
            voices: [None, None],
            comment: None,
            commentary: Commentary::All,
            discussion: true,
            explanation: None,
            plan: None,
            trouble: None,
            log: Vec::new(),
            shown: [0; 2],
            live: Default::default(),
            models: agent::KINDS.into_iter().map(|kind| (kind, agent::known_models(kind))).collect(),
            reporter: Reporter { tx, wake },
            reports,
            rt,
        })
    }

    pub fn load_models(&self) {
        agent::load_models(self.rt.handle(), &self.reporter);
    }

    pub fn runtime(&self) -> &tokio::runtime::Handle {
        self.rt.handle()
    }

    pub fn seat(&self, side: Color) -> &Seat {
        &self.seats[side as usize]
    }

    pub fn live(&self, side: Color) -> &Live {
        &self.live[side as usize]
    }

    pub fn log(&self) -> &[Entry] {
        &self.log
    }

    pub fn trouble(&self) -> Option<&str> {
        self.trouble.as_deref().filter(|_| self.visible())
    }

    pub fn models(&self, kind: BackendKind) -> &[ModelOption] {
        self.models.get(&kind).map_or(&[], Vec::as_slice)
    }

    /// Whose answer is awaited.
    pub fn busy(&self) -> Option<Color> {
        self.pending.as_ref().filter(|_| self.visible()).map(|p| p.side)
    }

    /// Whether what goes on now belongs to the state that is swapped in, or shown.
    fn visible(&self) -> bool {
        self.ahead.is_none() || self.inside
    }

    /// Entries of the log that aren't shown yet are among these.
    pub fn upcoming(&self) -> &[Entry] {
        self.ahead.as_ref().map_or(&[], |a| &a.log)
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

    /// The agents that this game uses: players and those who speak for engines.
    pub fn agents(&self) -> Vec<BackendKind> {
        let mut out = Vec::new();
        for seat in Color::ALL.into_iter().flat_map(|c| [Some(self.seat(c).clone()), self.speaker(c)]).flatten() {
            if let Seat::Agent { kind, .. } = seat
                && !out.contains(&kind)
            {
                out.push(kind);
            }
        }
        out
    }

    /// The agent, or engine with a voice, that a person at the table can chat with.
    pub fn chat_partner(&self) -> Option<Color> {
        Color::ALL.into_iter().find(|side| {
            *self.seat(!*side) == Seat::Human
                && (matches!(self.seat(*side), Seat::Agent { .. }) || self.speaker(*side).is_some())
        })
    }

    pub fn human_to_move(&self) -> bool {
        *self.seat(self.game.turn()) == Seat::Human && self.game.outcome().is_none()
    }

    pub fn has_human(&self) -> bool {
        self.seats.contains(&Seat::Human)
    }

    /// A game without a person is waiting for [`Table::advance`].
    pub fn waiting(&self) -> bool {
        !self.has_human()
            && self.game.outcome().is_none()
            && (self.ahead.is_some() || (self.pending.is_none() && self.trouble.is_none() && !self.step) || self.paused)
            && self.trouble().is_none()
            && self.busy().is_none()
            && self.explanation.is_none()
            && (self.paused || self.stepping)
    }

    /// Lets the machines play: one move when stepping, else on and on.
    pub fn advance(&mut self) {
        self.paused = false;
        if self.ahead.is_some() {
            self.reveal();
        } else {
            self.step = true;
        }
    }

    pub fn conversation(&self) -> (Commentary, bool) {
        (self.commentary, self.discussion)
    }

    pub fn set_conversation(&mut self, commentary: Commentary, discussion: bool) {
        if self.conversation() != (commentary, discussion) {
            self.forget_ahead();
            self.commentary = commentary;
            self.discussion = discussion;
        }
    }

    fn talks_to_opponent(&self, side: Color) -> bool {
        self.discussion && !self.has_human() && self.hears(!side)
    }

    fn host_waiting(&self, side: Color, before: u64) -> bool {
        self.log.iter().any(|e| e.id < before && match e.kind {
            EntryKind::Told { host: true, heard } => !heard[side as usize],
            EntryKind::Direct { to, heard } => to == side && !heard,
            _ => false,
        })
    }

    fn move_comment(&self, side: Color, text: String) -> String {
        if self.has_human() {
            return text;
        }
        let marked = text.strip_prefix("INTERESTING:");
        if self.commentary == Commentary::All || self.host_waiting(side, self.shown[side as usize])
            || (self.commentary == Commentary::Interesting && marked.is_some())
        {
            if let Some(comment) = marked { comment.trim().to_owned() } else { text }
        } else {
            String::new()
        }
    }

    pub fn explaining(&self) -> Option<Color> {
        self.explanation.as_ref().map(|e| e.side)
    }

    /// Use the selected player's session, but never handle this answer as a move.
    pub fn explain_move(&mut self, side: Color) {
        let ply = self.game.moves().len();
        if self.has_human() || !self.hears(side) || ply == 0 || self.explanation.is_some() {
            return;
        }
        self.forget_ahead();
        let mv = &self.game.moves()[ply - 1];
        let request = format!(
            "A spectator asks you as {} to explain {}'s move {}. Give a brief, concrete explanation of its purpose \
             and consequences from your perspective. Only answer the spectator. Do not play a move, use tools, \
             or send protocol lines.\n{}", color_name(side), color_name(mv.by), mv.shown, prompt::describe(&self.game)
        );
        let id = self.new_id();
        let agent = matches!(self.seat(side), Seat::Agent { .. });
        let (seat, briefing) = if agent {
            (self.seat(side).clone(), prompt::briefing(side, &self.seat(!side).described(), false, self.checked(), &self.chat_for(side)))
        } else {
            let Some(voice) = self.speaker(side) else { return };
            (voice, prompt::voice_briefing(&self.seat(side).name(), side, &self.seat(!side).described()))
        };
        let ask = Ask { origin: "game.chess", id, briefing, prompt: request, game: self.game.clone() };
        let slot = if agent { &mut self.workers } else { &mut self.voices };
        let worker = &mut slot[side as usize];
        if worker.is_none() {
            *worker = Worker::spawn(&self.rt, &seat, self.reporter.clone());
        }
        if worker.as_ref().is_some_and(|w| w.ask(ask)) {
            self.explanation = Some(Explanation { id, side, ply });
        } else {
            self.note(side, EntryKind::Note, "Could not request an explanation.".into());
        }
    }

    fn hear_explanation(&mut self, say: Say) {
        let (kind, text) = match say {
            Say::Done(text) => {
                let answer = prompt::read_answer(&text);
                if answer.said.is_empty() {
                    (EntryKind::Note, "No explanation received.".into())
                } else {
                    (EntryKind::Said, answer.said)
                }
            }
            Say::Failed(why) => (EntryKind::Note, why),
            _ => return,
        };
        if let Some(Explanation { side, ply, .. }) = self.explanation.take() {
            let id = self.new_id();
            self.log.push(Entry { id, from: side, kind, text, about: Some(ply), arrows: Vec::new(), answered: true });
        }
    }

    pub fn voice(&self) -> Voice {
        self.voice
    }

    pub fn set_voice(&mut self, voice: Voice) {
        if self.voice != voice {
            self.forget_ahead();
            if self.explaining().is_some_and(|side| matches!(self.seat(side), Seat::Engine { .. })) {
                self.explanation = None;
            }
            self.voice = voice;
            self.voices = [None, None];
            self.comment = None;
        }
    }

    /// Who speaks for `side`, if it is an engine.
    pub fn speaker(&self, side: Color) -> Option<Seat> {
        if !matches!(self.seat(side), Seat::Engine { .. }) {
            return None;
        }
        match self.voice {
            Voice::Off => None,
            Voice::Agent(kind) => Some(Seat::agent(kind)),
            Voice::Auto => match self.seat(!side) {
                Seat::Agent { kind, model, .. } => Some(Seat::Agent { kind: *kind, model: model.clone(), effort: None }),
                _ => self.fallback.map(Seat::agent),
            },
        }
    }

    /// The comment being written on an engine's move: whose, and its text so far.
    pub fn commenting(&self) -> Option<(Color, &str)> {
        self.comment.as_ref().filter(|_| self.visible()).map(|c| (c.side, c.text.as_str()))
    }

    /// Whether moves have to be legal. A person's game is always checked.
    pub fn checked(&self) -> bool {
        !self.unchecked || self.has_human()
    }

    pub fn second_pass(&self) -> bool {
        self.second_pass
    }

    pub fn set_second_pass(&mut self, enabled: bool) {
        if self.second_pass != enabled {
            self.forget_ahead();
            self.second_pass = enabled;
        }
    }

    pub fn set_unchecked(&mut self, unchecked: bool) {
        if self.unchecked != unchecked {
            self.unchecked = unchecked;
            // The players were told the other rule.
            self.stop();
            self.workers = [None, None];
        }
    }

    /// Puts another player on `side`, who takes over the game as it stands.
    pub fn set_seat(&mut self, side: Color, seat: Seat) {
        if *self.seat(side) == seat {
            return;
        }
        // The chat belongs to the two who were in it, and may hold plans that the next one shouldn't
        // read. An engine or model with other settings is still the same one.
        let same = matches!((self.seat(side), &seat), (Seat::Engine { path: a, .. }, Seat::Engine { path: b, .. }) if a == b)
            || matches!((self.seat(side), &seat), (Seat::Agent { kind: a, model: m, .. }, Seat::Agent { kind: b, model: n, .. }) if a == b && m == n);
        if !same {
            // What the person watching said goes for the new player too.
            self.log.retain_mut(|e| match &mut e.kind {
                EntryKind::Told { host: true, heard } => {
                    *heard = [false; 2];
                    true
                }
                EntryKind::Direct { to, .. } => *to != side && seat != Seat::Human,
                _ => false,
            });
        }
        self.stop();
        self.workers = [None, None];
        self.voices = [None, None];
        self.live = Default::default();
        self.seats[side as usize] = seat;
        if !same && self.has_human() {
            self.log.clear();
        }
    }

    pub fn style(&self, side: Color) -> &str {
        &self.styles[side as usize]
    }

    /// Counts from the player's next answer. A move prepared in the old style is made again.
    pub fn set_style(&mut self, side: Color, style: String) {
        if self.style(side) != style {
            self.styles[side as usize] = style;
            if self.game.turn() == side {
                self.forget_ahead();
            }
        }
    }

    pub fn new_game(&mut self, game: Game) {
        self.stop();
        // Fresh sessions: agents shouldn't remember the last game.
        self.workers = [None, None];
        self.voices = [None, None];
        self.live = Default::default();
        self.log.clear();
        self.paused = false;
        self.closing = [None; 2];
        self.game = game;
    }

    /// Takes over a game that was saved, with its players and what was said.
    pub fn resume(&mut self, game: Game, seats: [Seat; 2], styles: [String; 2], log: Vec<Entry>) {
        self.new_game(game);
        (self.seats, self.styles) = (seats, styles);
        self.next_id = self.next_id.max(log.iter().map(|e| e.id + 1).max().unwrap_or(1));
        self.log = log;
    }

    /// Whether illegal moves were allowed, which only counts without a person.
    pub fn unchecked(&self) -> bool {
        self.unchecked
    }

    /// Drops the awaited answer, and with it the player that was working on it.
    fn stop(&mut self) {
        self.forget_ahead();
        if let Some(explanation) = self.explanation.take() {
            let i = explanation.side as usize;
            if matches!(self.seats[i], Seat::Agent { .. }) {
                self.workers[i] = None;
            } else {
                self.voices[i] = None;
            }
        }
        self.going = false;
        self.trouble = None;
        self.step = false;
        self.plan = None;
        if let Some(comment) = self.comment.take() {
            self.voices[comment.side as usize] = None;
        }
        if let Some(pending) = self.pending.take() {
            self.workers[pending.side as usize] = None;
            self.live[pending.side as usize] = Live::default();
        }
    }

    pub fn play_human(&mut self, mv: &str) -> Result<(), String> {
        if !self.human_to_move() {
            return Err("It isn't your move".into());
        }
        self.game.play(mv).map(|_| ())
    }

    pub fn resign_human(&mut self) {
        let side = if *self.seat(self.game.turn()) == Seat::Human { self.game.turn() } else { !self.game.turn() };
        if *self.seat(side) == Seat::Human {
            self.stop();
            self.game.resign(side);
        }
    }

    /// Takes back the last move; against a machine, back to the person's own turn.
    pub fn undo(&mut self) {
        self.closing = [None; 2];
        self.stop();
        // What was said about moves taken back stays readable, but isn't about the next ones.
        let left = self.game.moves().len().saturating_sub(1);
        self.log.iter_mut().filter(|e| e.about.is_some_and(|n| n > left)).for_each(|e| e.arrows.clear());
        let resigned = matches!(self.game.outcome(), Some(Outcome::Resignation { .. }));
        if !self.game.undo() || resigned {
            self.paused |= resigned && !self.has_human();
            return;
        }
        if !self.has_human() {
            self.paused = true;
        } else if !self.human_to_move() {
            self.game.undo();
        }
    }

    pub fn retry(&mut self) {
        self.trouble = None;
    }

    pub fn send_chat(&mut self, text: &str) {
        let text = text.trim();
        if let Some(agent) = self.chat_partner()
            && !text.is_empty()
        {
            let id = self.new_id();
            let entry = Entry { id, from: !agent, kind: EntryKind::Said, text: text.into(), about: None, arrows: Vec::new(), answered: false };
            self.log.push(entry);
        } else if self.can_tell() && !text.is_empty() {
            // A move that was prepared without knowing of it is made again.
            self.forget_ahead();
            self.tell(None, text.into());
        }
    }

    /// Whether anything said to `side` reaches someone who can answer: an agent, or the voice of an engine.
    pub fn hears(&self, side: Color) -> bool {
        matches!(self.seat(side), Seat::Agent { .. }) || self.speaker(side).is_some()
    }

    pub fn can_address(&self, side: Color) -> bool {
        !self.has_human() && (matches!(self.seat(side), Seat::Agent { .. })
            || (self.game.outcome().is_none() && self.speaker(side).is_some()))
    }

    pub fn can_tell(&self) -> bool {
        Color::ALL.into_iter().any(|side| self.can_address(side))
    }

    pub fn send_to(&mut self, to: Color, text: &str) {
        if self.can_address(to) && !text.trim().is_empty() {
            self.forget_ahead();
            self.note(to, EntryKind::Direct { to, heard: false }, text.trim().into());
        }
    }

    /// One closing line each, then one response per player when the spectator writes again.
    /// Only a host message can start another round.
    fn post_game(&self) -> Option<Color> {
        let outcome = self.game.outcome()?;
        let first = outcome.winner().map_or(self.game.turn(), |winner| !winner);
        [first, !first].into_iter().find(|&side| {
            matches!(self.seat(side), Seat::Agent { .. })
                && (((self.has_human() || self.discussion) && self.closing[side as usize].is_none())
                    || self.host_waiting(side, self.next_id))
        })
    }

    fn discuss(&mut self, side: Color) {
        let messages = self.unanswered();
        let mut request = self.news(side);
        let other = self.closing[(!side) as usize];
        // Share the opening exchange only. Never forward a reply to a directed question.
        if self.discussion && self.closing[side as usize].is_none()
            && let Some(line) = self.log.iter().find(|e| Some(e.id) == other)
            && !self.log.iter().any(|e| e.id < line.id && matches!(e.kind, EntryKind::Direct { to, .. } if to == !side))
        {
            request += &prompt::news(&[], std::slice::from_ref(&line.text));
        }
        request += &prompt::post_game(&self.game, side, (self.discussion || self.has_human()) && self.closing[side as usize].is_none(), &messages);
        self.ask(side, None, messages.len(), Words::default(), request);
    }

    /// `by` is `None` for the person watching.
    fn tell(&mut self, by: Option<Color>, text: String) {
        let kind = EntryKind::Told { host: by.is_none(), heard: Color::ALL.map(|c| Some(c) == by) };
        self.note(by.unwrap_or(Color::White), kind, text);
    }

    /// What `side` hasn't heard yet, to go ahead of its next request.
    fn news(&mut self, side: Color) -> String {
        self.shown[side as usize] = self.next_id;
        let (mut host, mut opponent, mut direct) = (Vec::new(), Vec::new(), Vec::new());
        for entry in &self.log {
            if matches!(entry.kind, EntryKind::Direct { to, heard: false } if to == side) {
                direct.push(entry.text.clone());
            }
            if let EntryKind::Told { host: by_host, heard } = entry.kind
                && (by_host || self.discussion)
                && !heard[side as usize]
            {
                if by_host { &mut host } else { &mut opponent }.push(entry.text.clone());
            }
        }
        prompt::news(&host, &opponent) + &prompt::direct(&direct)
    }

    /// `side` has reacted to what it was shown last.
    fn has_heard(&mut self, side: Color) {
        let shown = self.shown[side as usize];
        for entry in self.log.iter_mut().filter(|e| e.id < shown) {
            match &mut entry.kind {
                EntryKind::Told { heard, .. } => heard[side as usize] = true,
                EntryKind::Direct { to, heard } if *to == side => *heard = true,
                _ => {}
            }
        }
    }

    fn unanswered(&self) -> Vec<String> {
        self.log.iter().filter(|e| !e.answered).map(|e| e.text.clone()).collect()
    }

    fn note(&mut self, from: Color, kind: EntryKind, text: String) {
        let id = self.new_id();
        self.log.push(Entry { id, from, kind, text, about: None, arrows: Vec::new(), answered: true });
    }

    fn new_id(&mut self) -> u64 {
        self.next_id += 1;
        self.next_id - 1
    }

    /// Takes in what the players reported and asks the next one. Call it every frame.
    pub fn tick(&mut self) {
        if self.ahead.as_ref().is_some_and(|a| a.base != self.game.moves().len()) {
            self.forget_ahead();
        }
        if !self.stepping && !self.hold && !self.paused && self.ahead.is_some() {
            self.reveal();
        }
        self.work();
        if self.look_ahead() {
            self.work();
        }
    }

    /// Whether each move is prepared unseen before it is shown.
    fn in_layers(&self) -> bool {
        self.stepping || (self.speaking && self.going && self.may_look_ahead)
    }

    /// Starts on the next move unseen, once all of the last one is there.
    fn look_ahead(&mut self) -> bool {
        let idle = self.explanation.is_none() && self.pending.is_none() && self.comment.is_none() && self.trouble.is_none() && !self.step;
        let wanted = self.may_look_ahead && self.going && self.in_layers() && !self.paused && !self.has_human();
        if !idle || !wanted || self.ahead.is_some() || self.game.outcome().is_some() {
            return false;
        }
        self.ahead = Some(Box::new(Ahead {
            game: self.game.clone(),
            log: self.log.clone(),
            live: self.live.clone(),
            base: self.game.moves().len(),
        }));
        self.step = true;
        true
    }

    /// Shows what was prepared. If it isn't finished, the rest is seen as it happens.
    fn reveal(&mut self) {
        if let Some(ahead) = self.ahead.take() {
            let Ahead { game, log, live, .. } = *ahead;
            (self.game, self.log, self.live) = (game, log, live);
        }
    }

    fn forget_ahead(&mut self) {
        if self.ahead.take().is_none() {
            return;
        }
        // These sessions know of a move that never happened.
        self.workers[self.game.turn() as usize] = None;
        self.voices[self.game.turn() as usize] = None;
        self.pending = None;
        self.comment = None;
        self.plan = None;
        self.trouble = None;
        self.step = false;
    }

    fn swap_ahead(&mut self) {
        if let Some(ahead) = &mut self.ahead {
            std::mem::swap(&mut self.game, &mut ahead.game);
            std::mem::swap(&mut self.log, &mut ahead.log);
            std::mem::swap(&mut self.live, &mut ahead.live);
            self.inside = !self.inside;
        }
    }

    /// One round of the referee's work, on the hidden state if there is one.
    fn work(&mut self) {
        self.swap_ahead();
        self.referee();
        self.swap_ahead();
    }

    pub(crate) fn receive_reports(&mut self) {
        while let Ok(report) = self.reports.try_recv() {
            match report {
                Report::Models(kind, models) => {
                    self.models.insert(kind, models);
                }
                Report::Usage(command) => {
                    if let Some(usage) = &self.usage {
                        let _ = usage.commands.send(command);
                    }
                }
                // Anything else is from a player that was stopped.
                Report::Say { id, say } if self.explanation.as_ref().is_some_and(|e| e.id == id) => self.hear_explanation(say),
                Report::Say { id, say } if self.comment.as_ref().is_some_and(|c| c.id == id) => self.hear_comment(say),
                Report::Say { id, say } if self.pending.as_ref().is_some_and(|p| p.id == id) => self.hear(say),
                Report::Say { .. } => {}
            }
        }
    }

    fn referee(&mut self) {
        self.receive_reports();
        if self.pending.is_some() || self.explanation.is_some() || self.trouble.is_some() {
            return;
        }
        let side = self.game.turn();
        if self.game.outcome().is_some() && !self.inside && self.comment.is_none()
            && let Some(speaker) = self.post_game()
        {
            self.discuss(speaker);
            return;
        }
        // An engine's next move waits for the comment on its last one, or they would pile up.
        let behind = self.comment.as_ref().is_some_and(|c| c.side == side);
        let moves = self.game.outcome().is_none()
            && !self.paused
            && *self.seat(side) != Seat::Human
            && (self.has_human() || ((!self.in_layers() || self.step) && !behind && (self.inside || !self.hold)));
        if let Some(engine) = self.chat_partner().filter(|c| matches!(self.seat(*c), Seat::Engine { .. }))
            && !moves
            && self.comment.is_none()
            && !self.unanswered().is_empty()
        {
            self.request_comment(engine, false);
        }
        // Messages go along with a move request if one is due anyway.
        if let Some(agent) = self.chat_partner().filter(|c| matches!(self.seat(*c), Seat::Agent { .. }))
            && !(moves && side == agent)
        {
            let messages = self.unanswered();
            if !messages.is_empty() {
                let prompt = prompt::chat_request(&self.game, agent, &messages);
                self.ask(agent, None, messages.len(), Words::default(), prompt);
            }
        } else if moves {
            // An engine can't answer them; its voice does.
            let agent = matches!(self.seat(side), Seat::Agent { .. });
            let messages = if agent { self.unanswered() } else { Vec::new() };
            let news = if agent { self.news(side) } else { String::new() };
            let mut prompt = news;
            if agent && !self.has_human() {
                prompt += &prompt::conversation(self.commentary, self.talks_to_opponent(side));
            }
            prompt += &prompt::move_request(&self.game, side, self.checked(), !self.has_human() && self.commentary == Commentary::All, self.style(side), &messages);
            if agent && self.second_pass {
                let draft = format!("{prompt}\nFor this private proposal only, omit all commentary, messages and arrows. Return only MOVE: <move>.");
                self.propose(side, 1, messages.len(), draft, prompt);
            } else {
                self.ask(side, Some(1), messages.len(), Words::default(), prompt);
            }
        }
    }

    /// What `side` may know of the log. An agent playing a machine only ever sees its own comments,
    /// never the other one's plans.
    fn chat_for(&self, side: Color) -> Vec<ChatLine> {
        let line = |e: &Entry| {
            let who = match e.kind {
                EntryKind::Said if e.text.is_empty() => return None,
                EntryKind::Told { host: false, .. } if !self.discussion => return None,
                EntryKind::Said if e.answered && e.from == side => Who::You,
                EntryKind::Said if e.answered && *self.seat(e.from) == Seat::Human => Who::Opponent,
                EntryKind::Direct { to, heard: true } if to == side => Who::HostToYou,
                EntryKind::Told { heard, .. } if !heard[side as usize] => return None,
                EntryKind::Told { host: true, .. } => Who::Host,
                EntryKind::Told { .. } if e.from == side => Who::YouToOpponent,
                EntryKind::Told { .. } => Who::Opponent,
                _ => return None,
            };
            Some(ChatLine { who, text: e.text.clone() })
        };
        self.log.iter().filter_map(line).collect()
    }

    fn ask(&mut self, side: Color, tries: Option<u32>, messages: usize, said: Words, prompt: String) {
        let id = self.next_id;
        self.next_id += 1;
        let chat = self.chat_for(side);
        let briefing = prompt::briefing(side, &self.seat(!side).described(), self.chat_partner().is_some(), self.checked(), &chat);
        let ask = Ask { origin: "game.chess", id, briefing, prompt, game: self.game.clone() };

        if let Seat::Engine { path, .. } = self.seat(side)
            && let Some(why) = self.game.beyond(engine::skill(path))
        {
            self.trouble = Some(format!("{} can't play here: {why}", self.seat(side).name()));
            return;
        }
        self.live[side as usize] = Live::default();
        if self.workers[side as usize].is_none() {
            self.workers[side as usize] = Worker::spawn(&self.rt, &self.seats[side as usize], self.reporter.clone());
        }
        if self.workers[side as usize].as_ref().is_some_and(|w| w.ask(ask)) {
            self.pending = Some(Pending { id, side, tries, messages, said, review: None });
        } else {
            self.workers[side as usize] = None;
            self.trouble = Some(format!("{} stopped", color_name(side)));
        }
    }

    fn propose(&mut self, side: Color, tries: u32, messages: usize, prompt: String, review: String) {
        self.ask(side, Some(tries), messages, Words::default(), prompt);
        if let Some(pending) = &mut self.pending {
            pending.review = Some(review);
        }
    }

    fn hear(&mut self, say: Say) {
        if self.pending.as_ref().is_some_and(|p| p.review.is_some()) && !matches!(say, Say::Done(_) | Say::Failed(_)) {
            return;
        }
        let Some(side) = self.busy() else { return };
        let live = &mut self.live[side as usize];
        match say {
            Say::Text(chunk) => live.text.push_str(&chunk),
            Say::Thought(chunk) => live.thought.push_str(&chunk),
            Say::Eval(eval) => live.eval = eval,
            Say::Plan(plan) => self.plan = Some(plan),
            Say::Tool(what) => {
                let what: String = what.chars().take(200).collect();
                self.note(side, EntryKind::Note, format!("Tool call: {what}"));
            }
            Say::Failed(why) => {
                self.pending = None;
                self.trouble = Some(format!("{}: {why}", self.seat(side).name()));
            }
            Say::Done(text) => self.answer(&text),
        }
    }

    fn answer(&mut self, text: &str) {
        let Some(Pending { side, tries, messages, mut said, review, .. }) = self.pending.take() else { return };
        self.live[side as usize].text.clear();
        self.live[side as usize].thought.clear();

        let (mut arrows, mut replies) = (Vec::new(), Vec::new());
        let mv = if matches!(self.seat(side), Seat::Agent { .. }) {
            let answer = prompt::read_answer(text);
            (arrows, replies) = (answer.arrows, answer.replies);
            if said.said.is_empty() {
                said.said = answer.said;
            }
            if said.told.is_empty() {
                said.told = answer.told;
            }
            answer.mv
        } else {
            Some(text.to_owned())
        };
        let Some(tries) = tries else {
            if self.game.outcome().is_some() {
                let line = if said.said.is_empty() { said.told } else { said.said };
                if line.is_empty() {
                    self.trouble = Some(format!("{} sent no post-game message", self.seat(side).name()));
                    return;
                }
                self.mark_answered(messages);
                self.has_heard(side);
                self.note(side, EntryKind::Said, line);
                self.closing[side as usize] = Some(self.next_id - 1);
                return;
            }
            self.settle(side, messages, said, Vec::new());
            return;
        };
        if let Some(request) = review {
            match prompt::review_proposal(&self.game, mv.as_deref(), self.checked()) {
                Ok(preview) => self.ask(side, Some(1), messages, Words::default(), preview + &request),
                Err(why) if tries < TRIES => {
                    let retry = prompt::rejection(&self.game, self.checked(), &why)
                        + "\nThis is still a private proposal. Return only MOVE: <move>.";
                    self.propose(side, tries + 1, messages, retry, request);
                }
                Err(_) => self.trouble = Some(format!("{} could not propose a move in {tries} tries", color_name(side))),
            }
            return;
        }
        let refusal = match mv {
            Some(mv) if mv.eq_ignore_ascii_case("resign") => {
                self.game.resign(side);
                None
            }
            Some(mv) if self.checked() => self.game.play(&mv).err(),
            Some(mv) => match self.game.play_unchecked(&mv) {
                Ok(None) => None,
                Ok(Some(why)) => {
                    self.note(side, EntryKind::Note, format!("Played anyway: {why}"));
                    self.date();
                    None
                }
                Err(why) => Some(why),
            },
            None => Some("Your answer had no line of the form MOVE: <move>".into()),
        };
        let Some(why) = refusal else {
            self.step = false;
            self.going = true;
            let arrows = self.sensible(side, self.game.moves().len(), &arrows, &replies);
            self.settle(side, messages, said, arrows);
            if matches!(self.seat(side), Seat::Engine { .. }) {
                self.request_comment(side, true);
            }
            return;
        };
        self.note(side, EntryKind::Note, format!("Not played: {why}"));
        if !matches!(self.seat(side), Seat::Agent { .. }) || tries >= TRIES {
            let count = if tries == 1 { "a legal move".into() } else { format!("a legal move in {tries} tries") };
            self.trouble = Some(format!("{} didn't give {count}", self.seat(side).name()));
            return;
        }
        let prompt = prompt::rejection(&self.game, self.checked(), &why);
        self.ask(side, Some(tries + 1), messages, said, prompt);
    }

    /// The agent has dealt with the messages it was shown.
    fn settle(&mut self, side: Color, messages: usize, words: Words, arrows: Vec<Arrow>) {
        let said = self.move_comment(side, words.said);
        let told = words.told;
        self.mark_answered(messages);
        self.has_heard(side);
        if !said.is_empty() || !arrows.is_empty() {
            self.note(side, EntryKind::Said, said);
            let ply = self.game.moves().len();
            if let Some(entry) = self.log.last_mut()
                && self.game.moves().last().is_some_and(|m| m.by == side)
            {
                entry.about = Some(ply);
                entry.arrows = arrows;
            }
        }
        if !told.is_empty() && self.talks_to_opponent(side) {
            self.tell(Some(side), told);
            if self.game.moves().last().is_some_and(|m| m.by == side) {
                self.date();
            }
        }
    }

    /// Ties the last entry to the last move, so that the history doesn't show it any earlier.
    fn date(&mut self) {
        let ply = self.game.moves().len();
        if let Some(entry) = self.log.last_mut() {
            entry.about = Some(ply);
        }
    }

    /// Has a model speak for `side`'s engine: about the move it just made, or (`moved` is `false`)
    /// only to answer the person. The game doesn't wait for it.
    fn request_comment(&mut self, side: Color, moved: bool) {
        let plan = self.plan.take();
        let Some(speaker) = self.speaker(side) else { return };
        let person = self.has_human();
        // A person may move faster than the voice writes. Then it skips a move.
        if self.comment.is_some() {
            return;
        }
        let ply = self.game.moves().len();
        let name = self.seat(side).name();
        let chat = self.chat_for(side);
        let messages = self.unanswered();
        let (briefing, prompt) = if !person {
            let line = plan.as_ref().map(|p| self.game.after(ply - 1).line(&p.moves, 5).1).unwrap_or_default();
            let score = plan.map(|p| p.score.to_string());
            let discussion = self.talks_to_opponent(side);
            if self.commentary == Commentary::Off && !discussion && !self.host_waiting(side, self.next_id) {
                return;
            }
            let instructions = prompt::conversation(self.commentary, discussion);
            (
                prompt::voice_briefing(&name, side, &self.seat(!side).described()),
                self.news(side) + &prompt::voice_request(&self.game, score.as_deref(), &line) + &instructions,
            )
        } else if moved {
            (prompt::voice_chat_briefing(&name, side, &chat), prompt::voice_chat_request(&self.game, &messages))
        } else {
            (prompt::voice_chat_briefing(&name, side, &chat), prompt::chat_request(&self.game, side, &messages))
        };
        let id = self.new_id();
        let ask = Ask { origin: "game.chess", id, briefing, prompt, game: self.game.clone() };
        // Never the player's own session: it would learn the plan.
        let slot = &mut self.voices[side as usize];
        if slot.is_none() {
            *slot = Worker::spawn(&self.rt, &speaker, self.reporter.clone());
        }
        if slot.as_ref().is_some_and(|w| w.ask(ask)) {
            let ply = moved.then_some(ply);
            self.comment = Some(Comment { id, side, ply, messages: messages.len(), text: String::new() });
        }
    }

    fn hear_comment(&mut self, say: Say) {
        match say {
            Say::Text(chunk) => {
                if let Some(comment) = &mut self.comment {
                    comment.text.push_str(&chunk);
                }
            }
            Say::Done(text) => {
                let Some(Comment { side, ply, messages, .. }) = self.comment.take() else { return };
                self.mark_answered(messages);
                let answer = prompt::read_answer(&text);
                let arrows = ply.map_or(Vec::new(), |ply| self.sensible(side, ply, &answer.arrows, &answer.replies));
                let text = self.move_comment(side, answer.said);
                self.has_heard(side);
                // In a game between machines the answer to the move may be there already.
                let later = |e: &Entry| e.about.is_some_and(|n| ply.is_some_and(|ply| n > ply));
                let at = self.log.iter().position(later).unwrap_or(self.log.len());
                let mut next = at;
                if !text.is_empty() || !arrows.is_empty() {
                    let id = self.new_id();
                    self.log.insert(at, Entry { id, from: side, kind: EntryKind::Said, text, about: ply, arrows, answered: true });
                    next += 1;
                }
                if !answer.told.is_empty() && self.talks_to_opponent(side) {
                    self.tell(Some(side), answer.told);
                    // It belongs to the comment, which may be further up.
                    if let Some(entry) = self.log.pop() {
                        self.log.insert(next, entry);
                    }
                }
            }
            Say::Failed(why) => {
                let Some(side) = self.comment.as_ref().map(|c| c.side) else { return };
                // The game is fine without it.
                self.set_voice(Voice::Off);
                self.log.iter_mut().for_each(|e| e.answered = true);
                self.note(side, EntryKind::Note, format!("Comments are off: {why}"));
            }
            Say::Thought(_) | Say::Tool(_) | Say::Eval(_) | Say::Plan(_) => {}
        }
    }

    /// Without a person to be helped by them: at most two arrows for `side`'s plans and two for the
    /// replies it expects, as far as the pieces could follow them.
    fn sensible(&self, side: Color, ply: usize, own: &[(Square, Square)], replies: &[(Square, Square)]) -> Vec<Arrow> {
        let mut out = Vec::new();
        if self.has_human() || ply > self.game.moves().len() {
            return out;
        }
        let game = self.game.after(ply);
        for (mover, reply, wanted) in [(side, false, own), (!side, true, replies)] {
            let mut kept: Vec<(Square, Square)> = Vec::new();
            for (from, to) in wanted {
                if kept.len() < 2 && !kept.contains(&(*from, *to)) && game.reaches(mover, &kept, *from, *to) {
                    kept.push((*from, *to));
                }
            }
            out.extend(kept.into_iter().map(|(from, to)| Arrow { side: mover, reply, from, to }));
        }
        out
    }

    /// The arrows to draw at a point of the game. See [`ideas`].
    pub fn ideas(&self, ply: usize) -> Vec<(Arrow, bool)> {
        let about = |ply| self.log.iter().rev().find(|e| e.about == Some(ply) && !e.arrows.is_empty());
        ideas(&self.game, ply, |ply| about(ply).map(|e| e.arrows.as_slice()))
    }

    fn mark_answered(&mut self, messages: usize) {
        self.log.iter_mut().filter(|e| !e.answered).take(messages).for_each(|e| e.answered = true);
    }

    /// The players as they are called in a PGN.
    pub fn names(&self) -> [String; 2] {
        Color::ALL.map(|side| match self.seat(side) {
            Seat::Human => "Human".to_owned(),
            seat => seat.name(),
        })
    }

    pub fn pgn(&self) -> String {
        let [white, black] = self.names();
        self.game.pgn(&white, &black)
    }
}

/// The arrows to draw at a point of a game, and whether they are fresh: those `about` the last move,
/// and before them the plans of the move it answered, as far as the piece is still there.
pub fn ideas<'a>(game: &Game, ply: usize, about: impl Fn(usize) -> Option<&'a [Arrow]>) -> Vec<(Arrow, bool)> {
    let mut out = Vec::new();
    for (about, fresh) in [(ply.checked_sub(1).and_then(&about), false), (about(ply), true)] {
        let Some(arrows) = about else { continue };
        let now = game.after(ply);
        let mut before = Vec::new();
        for arrow in arrows {
            // The reply has been played by now, this one or another.
            if fresh || (!arrow.reply && now.reaches(arrow.side, &before, arrow.from, arrow.to)) {
                out.push((*arrow, fresh));
            }
            before.push((arrow.from, arrow.to));
        }
    }
    out
}

#[cfg(test)]
mod tests;
