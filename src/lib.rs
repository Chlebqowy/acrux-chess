//! Acrux Games: people, coding agents and UCI engines at one chess board.
//!
//! * [`game`]: the rules. Every move goes through `Game::play`.
//! * [`pgn`]: games as files, with comments and ratings.
//! * [`prompt`]: what agents are told, and how their answers are read.
//! * [`library`]: the fairy pieces and set-ups someone made.
//! * [`player`]: the workers behind agents (Acrux's backends) and engines (UCI).
//! * [`quad`]: chess for four, with rules, players and an engine of its own.
//! * [`review`]: an engine's judgement of a game's moves.
//! * [`save`]: keeps the unfinished game on disk.
//! * [`speech`]: reads comments aloud, with Kokoro.
//! * [`table`]: the referee between them.
//! * [`ui`]: the window.
//! * [`usage`]: how much of their plans the agents have used.

pub mod game;
pub mod library;
pub mod pgn;
pub mod player;
pub mod prompt;
pub mod quad;
pub mod review;
pub mod save;
pub mod speech;
pub mod table;
pub mod ui;
pub mod usage;
