//! Who can sit at the board, and the background worker behind each agent and engine. A worker only
//! proposes: `Table` checks every answer against the rules.

use acrux::orbit::acp::ModelOption;
use acrux::orbit::backend::BackendKind;
use acrux::orbit::usage::UsageCommand;
use crate::game::Game;
use std::path::PathBuf;
use std::sync::{Arc, mpsc};
use tokio::runtime::Runtime;

pub mod agent;
pub mod builtin;
pub mod engine;
pub mod install;

#[derive(Debug, Default, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum Seat {
    #[default]
    Human,
    /// `None` leaves the choice of model or effort to the agent's own settings.
    Agent { kind: BackendKind, model: Option<String>, effort: Option<String> },
    Engine { name: String, path: PathBuf, millis: u64, elo: Option<u32> },
}

impl Seat {
    pub fn agent(kind: BackendKind) -> Self {
        Self::Agent { kind, model: None, effort: None }
    }

    pub fn name(&self) -> String {
        match self {
            Self::Human => "You".into(),
            Self::Agent { kind, model: Some(model), .. } => format!("{} ({model})", kind.label()),
            Self::Agent { kind, model: None, .. } => kind.label().into(),
            Self::Engine { name, elo: Some(elo), .. } => format!("{name} ({elo} Elo)"),
            Self::Engine { name, .. } => name.clone(),
        }
    }

    /// Who it is whatever its model, strength or version: "Claude Code", "Stockfish". Nobody for a person.
    pub fn player(&self) -> Option<String> {
        match self {
            Self::Human => None,
            Self::Agent { kind, .. } => Some(kind.label().into()),
            Self::Engine { name, .. } => {
                let words: Vec<_> = name.split_whitespace().take_while(|w| !w.contains(|c: char| c.is_ascii_digit())).collect();
                Some(if words.is_empty() { name.clone() } else { words.join(" ") })
            }
        }
    }

    /// How an agent is told about its opponent.
    pub fn described(&self) -> String {
        match self {
            Self::Human => "a person".into(),
            Self::Agent { .. } => format!("another AI agent, {}", self.name()),
            Self::Engine { path, .. } if path.as_os_str() == builtin::PATH => "a simple chess engine".into(),
            Self::Engine { .. } => format!("the chess engine {}", self.name()),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Ask {
    pub origin: &'static str,
    pub id: u64,
    /// Sent ahead of `prompt` when the agent's session is new.
    pub briefing: String,
    pub prompt: String,
    /// For engines.
    pub game: Game,
}

#[derive(Debug, Clone)]
pub enum Say {
    /// Part of the answer or of the reasoning, while it is written.
    Text(String),
    Thought(String),
    /// The agent used, or asked to use, a tool.
    Tool(String),
    /// The engine's evaluation.
    Eval(String),
    /// The line behind the engine's move, right before `Done`.
    Plan(engine::Line),
    Done(String),
    Failed(String),
}

pub enum Report {
    Say { id: u64, say: Say },
    Models(BackendKind, Vec<ModelOption>),
    Usage(UsageCommand),
}

/// Sends reports to the table and wakes the window.
#[derive(Clone)]
pub struct Reporter {
    pub tx: mpsc::Sender<Report>,
    pub wake: Arc<dyn Fn() + Send + Sync>,
}

impl Reporter {
    pub fn send(&self, report: Report) {
        let _ = self.tx.send(report);
        (self.wake)();
    }

    pub fn say(&self, id: u64, say: Say) {
        self.send(Report::Say { id, say });
    }
}

/// Dropping it stops the player at once, along with its process.
pub struct Worker {
    asks: tokio::sync::mpsc::UnboundedSender<Ask>,
    task: tokio::task::JoinHandle<()>,
}

impl Worker {
    pub fn spawn(rt: &Runtime, seat: &Seat, reporter: Reporter) -> Option<Self> {
        Self::spawn_on(rt.handle(), seat, reporter)
    }

    pub(crate) fn spawn_on(rt: &tokio::runtime::Handle, seat: &Seat, reporter: Reporter) -> Option<Self> {
        let (asks, rx) = tokio::sync::mpsc::unbounded_channel();
        let task = match seat.clone() {
            Seat::Human => return None,
            Seat::Agent { kind, model, effort } => rt.spawn(agent::run(kind, model, effort, rx, reporter)),
            Seat::Engine { path, millis, elo, .. } => rt.spawn(engine::run(path, millis, elo, rx, reporter)),
        };
        Some(Self { asks, task })
    }

    /// Takes questions and never answers.
    #[cfg(test)]
    pub fn mute(rt: &Runtime) -> Self {
        let (asks, mut rx) = tokio::sync::mpsc::unbounded_channel();
        Self { asks, task: rt.spawn(async move { while rx.recv().await.is_some() {} }) }
    }

    pub fn ask(&self, ask: Ask) -> bool {
        self.asks.send(ask).is_ok()
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.task.abort();
    }
}
