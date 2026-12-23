//! Two styles of the four-player engine against each other, to see whether a change makes it stronger:
//!
//! ```sh
//! cargo run --release --example quad_match -- 25 60 8 quiesce=0
//! ```
//!
//! That is 25 ms a move, for 60 s, on 8 threads, and the usual style against one that differs as told (`-` before a
//! setting changes the first one instead). `speed` in place of all that shows how deep it gets in 5 s.
//!
//! `tetrarch=<path of its uci.py>` as the setting seats [Tetrarch](https://github.com/IchNukeDichWeg/Tetrarch) instead
//! of the second style. Both then get the same time and one thread, and both claim a win as soon as they can.
//!
//! `allied=1` makes the two of a style play together.
//!
//! `threads=5` gives one of them that many for each game; then fewer games should run at once.
//!
//! Every opening is played six times, once for each way to give two seats to each style. A game counts four
//! times: each player of one style against each of the other, by points.

use acrux_games::quad::search::{Engine, Style};
use acrux_games::quad::{Fall, Game, Side};
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

const SEATS: [[bool; 4]; 6] = [
    [true, true, false, false],
    [false, false, true, true],
    [true, false, true, false],
    [false, true, false, true],
    [true, false, false, true],
    [false, true, true, false],
];

/// How long the moves of each took, and how many there were.
static SPENT: [[AtomicU64; 2]; 2] = [const { [const { AtomicU64::new(0) }; 2] }; 2];

struct Tetrarch {
    child: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
}

impl Tetrarch {
    fn start(path: &str) -> Self {
        let mut child = Command::new("python3").arg(path).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().expect("python3");
        let (mut input, output) = (child.stdin.take().expect("piped"), BufReader::new(child.stdout.take().expect("piped")));
        for (name, value) in [("Mode", "ffa"), ("Setup", "modern"), ("Hash", "16")] {
            writeln!(input, "setoption name {name} value {value}").expect("it runs");
        }
        Self { child, input, output }
    }

    fn think(&mut self, game: &Game, time: Duration) -> String {
        // It lets a side whose king was taken play on, so from there on it is told the position instead.
        let taken = |p: &acrux_games::quad::Played| p.effects.fell.iter().any(|(_, why)| matches!(why, Fall::Taken { .. }));
        let from = game.played().iter().rposition(taken).map_or(0, |n| n + 1);
        let start = if from == 0 { "startpos modern".to_owned() } else { format!("fen4 {}", game.positions()[from].fen4()) };
        let moves: Vec<_> = game.played()[from..]
            .iter()
            .filter_map(|p| Some(format!("{}{}", p.mv?, if p.effects.crowned { "q" } else { "" })))
            .collect();
        writeln!(self.input, "position {start} moves {}\ngo movetime {}", moves.join(" "), time.as_millis()).expect("it runs");
        let mut line = String::new();
        loop {
            line.clear();
            assert!(self.output.read_line(&mut line).expect("it runs") > 0, "Tetrarch stopped");
            if let Some(mv) = line.strip_prefix("bestmove ") {
                return mv.trim().trim_end_matches('q').to_owned();
            }
            let fine = line.starts_with("info depth") || line.contains("->");
            assert!(fine, "{line}position {start} moves {}", moves.join(" "));
        }
    }
}

impl Drop for Tetrarch {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn opening(mut seed: u64) -> Game {
    let mut game = Game::default();
    while game.played().len() < 8 {
        let legal = game.position().legal();
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        let mv = legal[(seed >> 33) as usize % legal.len()];
        game.play(&mv.to_string()).expect("a legal move");
    }
    game
}

fn change(style: &mut Style, setting: &str) {
    let (name, value) = setting.split_once('=').expect("name=value");
    let value: i32 = value.parse().expect("a number");
    match name {
        "threads" => style.threads = value as usize,
        "allied" => style.allied = value != 0,
        "quiesce" => style.quiesce = value != 0,
        "reduce" => style.reduce = value,
        "quiets" => style.quiets = value,
        "narrow" => style.narrow = value as usize,
        "margin" => style.margin = value,
        _ => panic!("no setting {name}"),
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().is_some_and(|a| a == "speed") {
        for threads in [1, 4, 10] {
            let engine = Engine::new(threads, 256);
            let game = opening(3);
            let started = Instant::now();
            engine.think(&game, None, Duration::from_secs(5), &AtomicBool::new(false), |t| {
                println!("{threads} threads: depth {} after {:?}, {} nodes, {} for {:?}", t.depth, started.elapsed(), t.nodes, t.value, t.mv.map(|m| m.to_string()));
            });
        }
        return;
    }
    let number = |n: usize| args[n].parse::<u64>().expect("a number");
    let (time, seconds, threads) = (Duration::from_millis(number(0)), number(1), number(2));
    let mut styles = [Style::default(); 2];
    let mut other = None;
    for setting in &args[3..] {
        if let Some(path) = setting.strip_prefix("tetrarch=") {
            other = Some(path);
            continue;
        }
        match setting.strip_prefix('-') {
            Some(setting) => change(&mut styles[0], setting),
            None => change(&mut styles[1], setting),
        }
    }
    let end = Instant::now() + Duration::from_secs(seconds);
    let (next, scores) = (AtomicU64::new(1), Mutex::new(Vec::new()));
    let turns = AtomicU64::new(0);
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| {
                while Instant::now() < end {
                    let start = opening(next.fetch_add(1, Ordering::Relaxed) * 7919);
                    let mut score = 0.0;
                    for seats in SEATS {
                        let engines = styles.map(|style| {
                            let mut engine = Engine::new(style.threads, 16);
                            engine.style = style;
                            engine
                        });
                        let mut tetrarch = other.map(Tetrarch::start);
                        let mut game = start.clone();
                        while game.end().is_none() && game.played().len() < 400 {
                            let which = usize::from(!seats[game.turn() as usize]);
                            let started = Instant::now();
                            let mv = match &mut tetrarch {
                                Some(_) if game.position().can_claim() => "resign".into(),
                                Some(tetrarch) if which == 1 => tetrarch.think(&game, time),
                                _ => {
                                    let me = game.turn();
                                    let mate = Side::ALL.into_iter().find(|s| *s != me && seats[*s as usize] == seats[me as usize]);
                                    let ally = mate.filter(|_| styles[which].allied);
                                    let thought = engines[which].think(&game, ally, time, &AtomicBool::new(false), |_| {}).expect("a move");
                                    thought.mv.map_or("resign".into(), |m| m.to_string())
                                }
                            };
                            SPENT[which][0].fetch_add(started.elapsed().as_micros() as u64, Ordering::Relaxed);
                            SPENT[which][1].fetch_add(1, Ordering::Relaxed);
                            game.play(&mv).unwrap_or_else(|why| panic!("{why}"));
                        }
                        turns.fetch_add(game.played().len() as u64, Ordering::Relaxed);
                        for a in Side::ALL.into_iter().filter(|s| seats[*s as usize]) {
                            for b in Side::ALL.into_iter().filter(|s| !seats[*s as usize]) {
                                score += match game.score(a).cmp(&game.score(b)) {
                                    std::cmp::Ordering::Greater => 1.0,
                                    std::cmp::Ordering::Equal => 0.5,
                                    std::cmp::Ordering::Less => 0.0,
                                } / 24.0;
                            }
                        }
                    }
                    // One that was only begun in time still counts, or long games would be left out.
                    scores.lock().expect("no panic").push(score);
                }
            });
        }
    });
    let spent = SPENT.each_ref().map(|[time, count]| time.load(Ordering::Relaxed) / 1000 / count.load(Ordering::Relaxed).max(1));
    println!("a move took {} ms and {} ms", spent[0], spent[1]);
    let scores = scores.into_inner().expect("no panic");
    let count = scores.len() as f64;
    let mean = scores.iter().sum::<f64>() / count;
    let spread = (scores.iter().map(|s| (s - mean).powi(2)).sum::<f64>() / (count - 1.0) / count).sqrt();
    println!(
        "{} openings, {} turns a game: the first style scores {:.1} % ± {:.1} (two standard errors)",
        scores.len(),
        turns.into_inner() / (6 * scores.len() as u64).max(1),
        mean * 100.0,
        spread * 200.0
    );
}
