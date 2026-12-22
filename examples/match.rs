//! Plays a few plies without a window, through the same table as the app.
//!
//!     cargo run --example match -- <white> <black> [plies] [--fen <fen>] [--say <text>]
//!
//! `--loose` plays illegal moves too, `--voice` has a model speak for the engine.
//!
//! A player is `claude`, `codex`, `agy`, `kimi`, `local` (each with an optional `:model`),
//! `engine` (the first one found) or `me=e2e4,g1f3` (scripted moves for a person).

use acrux::orbit::backend::BackendKind;
use acrux_chess::game::Game;
use acrux_chess::player::{Seat, engine};
use acrux_chess::table::{Table, Voice};
use std::collections::HashSet;
use std::sync::Arc;
use std::time::{Duration, Instant};

fn seat(text: &str, script: &mut Vec<String>) -> Seat {
    if let Some(moves) = text.strip_prefix("me=") {
        script.extend(moves.split(',').rev().map(str::to_owned));
        return Seat::Human;
    }
    if text == "engine" {
        let found = engine::discover().into_iter().next().expect("no engine found");
        return Seat::Engine { name: found.name, path: found.path, millis: 100, elo: None };
    }
    let (kind, model) = text.split_once(':').map_or((text, None), |(k, m)| (k, Some(m.to_owned())));
    Seat::Agent { kind: BackendKind::parse(kind).expect("unknown player"), model }
}

fn main() {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let mut flag = |name: &str| {
        let at = args.iter().position(|a| a == name);
        at.map(|at| args.remove(at)).is_some()
    };
    let (loose, voice) = (flag("--loose"), flag("--voice"));
    let mut option = |name: &str| {
        let at = args.iter().position(|a| a == name)?;
        args.remove(at);
        Some(args.remove(at))
    };
    let (fen, say) = (option("--fen"), option("--say"));
    let mut script = Vec::new();
    let (white, black) = (seat(&args[0], &mut script), seat(&args[1], &mut script));
    let plies: usize = args.get(2).map_or(6, |n| n.parse().unwrap());

    let mut table = Table::new(white, black, Arc::new(|| {})).unwrap();
    table.stepping = false;
    table.fallback = Some(BackendKind::Claude);
    table.set_unchecked(loose);
    table.set_voice(if voice { Voice::Auto } else { Voice::Off });
    if let Some(fen) = fen {
        table.new_game(Game::from_fen(&fen).unwrap());
    }
    if let Some(say) = say {
        table.send_chat(&say);
    }
    let started = Instant::now();
    // Comments on engine moves are filed under their move, so the log doesn't only grow at its end.
    let (mut logged, mut played) = (HashSet::new(), 0);
    loop {
        if table.human_to_move() && table.busy().is_none() && table.commenting().is_none() && table.game.moves().len() < plies {
            match script.pop() {
                Some(mv) => table.play_human(&mv).unwrap(),
                None => break,
            }
        }
        table.paused = table.game.moves().len() >= plies;
        table.tick();
        for entry in table.log() {
            if !logged.insert((entry.about, entry.text.clone())) {
                continue;
            }
            println!("[{:.1?}] {:?} {:?}: {}", started.elapsed(), entry.from, entry.kind, entry.text);
        }
        if table.game.moves().len() > played {
            played = table.game.moves().len();
            println!("[{:.1?}] {}", started.elapsed(), table.game.movetext());
        }
        let over = table.game.outcome().is_some() || table.paused;
        if table.trouble().is_some() || (over && table.busy().is_none() && table.commenting().is_none()) {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    if let Some(why) = table.trouble() {
        eprintln!("stopped: {why}");
        std::process::exit(1);
    }
    println!("{}", table.pgn());
}
