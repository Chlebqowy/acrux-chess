//! UCI engines (Stockfish, Leela, ...), as child processes.

use super::{Ask, Reporter, Say, builtin, install};
use crate::game::{Game, Skill, variant};
use anyhow::{Context, Result, bail};
use cozy_chess::Color;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use tokio::sync::mpsc::UnboundedReceiver;
use tokio::time::timeout;

/// Neural engines can take a while to load their network.
const START_LIMIT: Duration = Duration::from_secs(60);
/// How far past its thinking time an engine may go.
const OVERTIME: Duration = Duration::from_secs(20);

const ON_PATH: [&str; 6] = ["stockfish", "lc0", "berserk", "ethereal", "komodo", "fairy-stockfish"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub name: String,
    pub path: PathBuf,
}

/// Engines on PATH, the one that this app installed, the ones set up in En Croissant, and the built-in one.
pub fn discover() -> Vec<Found> {
    let mut out: Vec<Found> = ON_PATH
        .into_iter()
        .filter_map(|bin| Some(Found { name: name_of(Path::new(bin)), path: acrux::orbit::agents::find_on_path(bin)? }))
        .collect();
    // Its own name, whatever the one on PATH is.
    out.extend(install::installed().map(|path| Found { name: name_of(&path), path }));
    let list = std::env::var_os("HOME")
        .map(|home| PathBuf::from(home).join(".local/share/org.encroissant.app/engines/engines.json"))
        .and_then(|file| std::fs::read(file).ok())
        .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok());
    for entry in list.as_ref().and_then(|l| l.as_array()).into_iter().flatten() {
        let Some(path) = entry["path"].as_str().map(PathBuf::from).filter(|p| p.is_file()) else { continue };
        if out.iter().all(|e| e.path != path) {
            let name = entry["name"].as_str().map_or_else(|| name_of(&path), str::to_owned);
            out.push(Found { name, path });
        }
    }
    out.push(Found { name: builtin::NAME.into(), path: builtin::PATH.into() });
    out
}

/// What the engine at `path` can play with.
pub fn skill(path: &Path) -> Skill {
    let name = path.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
    match name {
        name if name == builtin::PATH => Skill::Any,
        name if name.contains("fairy") => Skill::Fairy,
        _ => Skill::Chess,
    }
}

pub fn name_of(path: &Path) -> String {
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    // `fairy-stockfish` as "Fairy-Stockfish".
    let parts = stem.split('-').map(|part| {
        let mut chars = part.chars();
        chars.next().map_or_else(String::new, |c| c.to_uppercase().chain(chars).collect())
    });
    let name = parts.collect::<Vec<_>>().join("-");
    if name.is_empty() { "Engine".into() } else { name }
}

pub(crate) enum Engine {
    Program(Box<Program>),
    /// With the number of lines wanted.
    BuiltIn(usize),
}

pub(crate) struct Program {
    skill: Skill,
    options: Vec<String>,
    /// The fairy pieces it was told about, as a variant file, and how many such files there were.
    variant: (String, usize),
    stdin: ChildStdin,
    lines: Lines<BufReader<ChildStdout>>,
    /// Held for `kill_on_drop`.
    _child: Child,
}

pub async fn run(path: PathBuf, millis: u64, elo: Option<u32>, mut asks: UnboundedReceiver<Ask>, reporter: Reporter) {
    let mut engine = None;
    while let Some(ask) = asks.recv().await {
        let say = match turn(&path, millis, elo, &mut engine, &ask, &reporter).await {
            Ok(best) => Say::Done(best),
            Err(error) => {
                engine = None;
                Say::Failed(format!("{error:#}"))
            }
        };
        reporter.say(ask.id, say);
    }
}

async fn turn(
    path: &Path,
    millis: u64,
    elo: Option<u32>,
    slot: &mut Option<Engine>,
    ask: &Ask,
    reporter: &Reporter,
) -> Result<String> {
    if slot.is_none() {
        let started = timeout(START_LIMIT, Engine::start(path, elo)).await;
        *slot = Some(started.context("The engine didn't start in time")??);
    }
    let engine = slot.as_mut().context("No engine")?;
    let mut told = |eval| reporter.say(ask.id, Say::Eval(eval));
    let (best, lines) = engine.think(&ask.game, millis, &mut told).await?;
    if let Some(plan) = lines.into_iter().next() {
        reporter.say(ask.id, Say::Plan(plan));
    }
    best.context("The engine named no move")
}

/// `depth 20, +0.35` or `depth 20, #-3`, from White's side.
fn eval_of(info: &str, black_to_move: bool) -> Option<String> {
    let depth = info.split_once(" depth ")?.1.split_whitespace().next()?;
    Some(format!("depth {depth}, {}", score_of(info, black_to_move)?))
}

/// An evaluation from White's side.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Score {
    Centipawns(i64),
    /// Moves until mate; negative when Black mates.
    Mate(i64),
}

/// As a PGN's `[%eval …]` has it: `0.35`, `#-3`.
impl std::str::FromStr for Score {
    type Err = ();

    fn from_str(text: &str) -> Result<Self, ()> {
        if let Some(moves) = text.strip_prefix('#') {
            return moves.parse().map(Self::Mate).map_err(|_| ());
        }
        let pawns: f64 = text.parse().map_err(|_| ())?;
        if pawns.is_finite() { Ok(Self::Centipawns((pawns * 100.0).round() as i64)) } else { Err(()) }
    }
}

impl std::fmt::Display for Score {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Centipawns(value) => write!(f, "{:+.2}", *value as f64 / 100.0),
            Self::Mate(value) => write!(f, "#{value}"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    pub score: Score,
    /// The moves the engine expects, in UCI.
    pub moves: Vec<String>,
}

fn score_of(info: &str, black_to_move: bool) -> Option<Score> {
    let mut words = info.split_once(" score ")?.1.split_whitespace();
    let kind = words.next()?;
    let value: i64 = words.next()?.parse().ok()?;
    let value = if black_to_move { -value } else { value };
    match kind {
        "mate" => Some(Score::Mate(value)),
        "cp" => Some(Score::Centipawns(value)),
        _ => None,
    }
}

/// A finished line and its rank (0 is the best). Bounds are skipped: they aren't evaluations yet.
fn line_of(info: &str, black_to_move: bool) -> Option<(usize, Line)> {
    if !info.starts_with("info ") || info.contains(" lowerbound") || info.contains(" upperbound") {
        return None;
    }
    let moves: Vec<_> = info.split_once(" pv ")?.1.split_whitespace().map(str::to_owned).collect();
    let rank = info
        .split_once(" multipv ")
        .and_then(|(_, rest)| rest.split_whitespace().next()?.parse::<usize>().ok())
        .unwrap_or(1);
    Some((rank.checked_sub(1)?, Line { score: score_of(info, black_to_move)?, moves }))
}

impl Engine {
    pub(crate) async fn start(path: &Path, elo: Option<u32>) -> Result<Self> {
        if skill(path) == Skill::Any {
            return Ok(Self::BuiltIn(1));
        }
        Ok(Self::Program(Box::new(Program::start(path, elo).await?)))
    }

    pub(crate) async fn set(&mut self, option: &str, value: usize) -> Result<()> {
        match self {
            Self::Program(program) => program.set(option, value).await?,
            Self::BuiltIn(lines) if option == "MultiPV" => *lines = value,
            Self::BuiltIn(_) => {}
        }
        Ok(())
    }

    /// Its move, and the best lines, best first. `told` hears of the evaluation on the way.
    pub(crate) async fn think(&mut self, game: &Game, millis: u64, told: Told<'_>) -> Result<(Option<String>, Vec<Line>)> {
        match self {
            Self::Program(program) => program.think(game, millis, told).await,
            Self::BuiltIn(count) => {
                let (count, game) = (*count, game.clone());
                let stop = Stop::default();
                let flag = Arc::clone(&stop.0);
                let (tx, mut news) = tokio::sync::mpsc::unbounded_channel();
                let search = tokio::task::spawn_blocking(move || {
                    let time = Duration::from_millis(millis);
                    builtin::search(&game, time, count, &flag, |depth, line| {
                        let _ = tx.send(format!("depth {depth}, {}", line.score));
                    })
                });
                while let Some(eval) = news.recv().await {
                    told(eval);
                }
                let lines = search.await.context("The built-in engine stopped")?;
                Ok((lines.first().and_then(|l| l.moves.first().cloned()), lines))
            }
        }
    }
}

type Told<'a> = &'a mut (dyn FnMut(String) + Send);

/// Ends the built-in engine's search when nobody waits for it any more.
#[derive(Default)]
struct Stop(Arc<AtomicBool>);

impl Drop for Stop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

impl Program {
    async fn start(path: &Path, elo: Option<u32>) -> Result<Self> {
        let mut command = Command::new(path);
        // Leela and others look for their files next to the program.
        if let Some(dir) = path.parent().filter(|d| d.is_dir()) {
            command.current_dir(dir);
        }
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .with_context(|| format!("Can't start {}", path.display()))?;
        let stdin = child.stdin.take().context("No engine stdin")?;
        let lines = BufReader::new(child.stdout.take().context("No engine stdout")?).lines();
        let mut engine = Self { skill: skill(path), options: Vec::new(), variant: Default::default(), stdin, lines, _child: child };

        engine.send("uci").await?;
        let mut elo_range = None;
        loop {
            let line = engine.line().await.context("Not a UCI engine")?;
            if line.trim() == "uciok" {
                break;
            }
            if let Some((name, _)) = line.strip_prefix("option name ").and_then(|l| l.split_once(" type ")) {
                engine.options.push(name.to_owned());
            }
            if line.starts_with("option name UCI_Elo ") {
                let number = |key: &str| line.split_once(key)?.1.split_whitespace().next()?.parse::<u32>().ok();
                elo_range = number(" min ").zip(number(" max "));
            }
        }
        if let Some(elo) = elo {
            let Some((min, max)) = elo_range else { bail!("This engine can't limit its strength") };
            let elo = elo.clamp(min, max);
            engine.send(&format!("setoption name UCI_LimitStrength value true\nsetoption name UCI_Elo value {elo}")).await?;
        }
        engine.send("ucinewgame").await?;
        engine.settle().await?;
        Ok(engine)
    }

    async fn set(&mut self, option: &str, value: usize) -> Result<()> {
        if self.options.iter().any(|o| o == option) {
            self.send(&format!("setoption name {option} value {value}")).await?;
        }
        Ok(())
    }

    /// Tells Fairy-Stockfish what the game's own pieces can do.
    async fn introduce(&mut self, game: &Game) -> Result<()> {
        let kinds = game.start().kinds();
        let wanted = if kinds.is_empty() { String::new() } else { variant("NAME", game.start()) };
        if self.skill != Skill::Fairy || self.variant.0 == wanted {
            return Ok(());
        }
        if wanted.is_empty() {
            self.send("setoption name UCI_Variant value chess").await?;
        } else {
            // A name can't be used twice.
            self.variant.1 += 1;
            let name = format!("acrux{}", self.variant.1);
            let file = tempfile::Builder::new().prefix("acrux-chess-").suffix(".ini").tempfile()?;
            std::fs::write(file.path(), wanted.replace("NAME", &name))?;
            // There is no network for such games.
            let path = file.path().display();
            self.send(&format!("setoption name Use NNUE value false\nsetoption name VariantPath value {path}\nsetoption name UCI_Variant value {name}")).await?;
            self.settle().await?;
        }
        self.variant.0 = wanted;
        self.send("ucinewgame").await?;
        self.settle().await
    }

    async fn settle(&mut self) -> Result<()> {
        self.send("isready").await?;
        while self.line().await?.trim() != "readyok" {}
        Ok(())
    }

    async fn think(&mut self, game: &Game, millis: u64, told: Told<'_>) -> Result<(Option<String>, Vec<Line>)> {
        self.introduce(game).await?;
        self.send(&format!("{}\ngo movetime {millis}", game.uci_position(self.skill))).await?;
        let black = game.turn() == Color::Black;
        let search = async {
            let mut lines = Vec::new();
            loop {
                let line = self.line().await?;
                let mut words = line.split_whitespace();
                if words.next() == Some("bestmove") {
                    return Ok((words.next().map(str::to_owned), lines));
                }
                let Some((rank, found)) = line_of(&line, black) else { continue };
                if let Some(eval) = eval_of(&line, black).filter(|_| rank == 0) {
                    told(eval);
                }
                if rank < lines.len() {
                    lines[rank] = found;
                } else if rank == lines.len() {
                    lines.push(found);
                }
            }
        };
        timeout(Duration::from_millis(millis) + OVERTIME, search).await.context("The engine didn't answer in time")?
    }

    async fn send(&mut self, text: &str) -> Result<()> {
        self.stdin.write_all(format!("{text}\n").as_bytes()).await.context("The engine stopped")?;
        self.stdin.flush().await.context("The engine stopped")
    }

    async fn line(&mut self) -> Result<String> {
        self.lines.next_line().await.context("Can't read from the engine")?.context("The engine stopped")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scores_are_from_whites_side() {
        let info = "info depth 12 seldepth 18 multipv 1 score cp 35 nodes 1 pv e2e4";
        assert_eq!(eval_of(info, false).as_deref(), Some("depth 12, +0.35"));
        assert_eq!(eval_of(info, true).as_deref(), Some("depth 12, -0.35"));
        assert_eq!(eval_of("info depth 9 score mate -2 pv a1a2", true).as_deref(), Some("depth 9, #2"));
        assert_eq!(eval_of("info depth 9 currmove e2e4", false), None);
    }

    fn fairy_stockfish() -> Option<PathBuf> {
        let named = std::env::var_os("FAIRY_STOCKFISH").map(PathBuf::from);
        named.or_else(|| discover().into_iter().map(|e| e.path).find(|p| skill(p) == Skill::Fairy))
    }

    /// Random games with pieces of every sort: in each position it has to see the moves that we see.
    #[test]
    fn fairy_stockfish_agrees_about_drawn_pieces() {
        let Some(path) = fairy_stockfish() else {
            eprintln!("skipped: no Fairy-Stockfish installed");
            return;
        };
        let kinds = crate::game::betza::tests::samples();
        let rt = tokio::runtime::Runtime::new().unwrap();
        rt.block_on(async {
            let mut engine = Program::start(&path, None).await.unwrap();
            let (mut seed, mut seen) = (11_u64, 0);
            let mut random = |below: usize| {
                seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
                (seed >> 33) as usize % below
            };
            let mut trials = Vec::new();
            for start in [
                "rcdakfgr/jpehpjpp/8/8/8/8/JPEHPJPP/RCDAKFGR w KQkq - 0 1",
                "4k3/1P4h1/3g4/2a2c2/3E1D2/2F5/6p1/4K3 w - - 0 1",
                "3hk3/8/2e5/4G3/2C3d1/8/3J4/4K2A b - - 0 1",
            ] {
                trials.extend((0..5).map(|_| (start, kinds.clone())));
            }
            // Pieces that nobody thought of, too.
            use crate::game::kind::{Mirror, Route};
            while trials.len() < 55 {
                let mut some = |most: usize| -> Vec<Route> {
                    let mut routes = Vec::new();
                    for _ in 0..=random(most) {
                        let (x, y) = (random(4) as i8, random(7) as i8 - 3);
                        if (x, y) == (0, 0) {
                            continue;
                        }
                        let line = random(2) == 0 && x.max(y.abs()) < 3;
                        let far = if line { 1 + random(7 / x.max(y.abs()) as usize) as i8 } else { 1 };
                        let mirror = [Mirror::Two, Mirror::Four, Mirror::Eight][random(3)];
                        let jumps = random(2) == 0 && !line;
                        for n in 1..=far {
                            let steps = (1..=n).map(|i| (x * i, y * i)).collect();
                            routes.extend(mirror.of(&Route { steps, jumps }));
                        }
                    }
                    routes
                };
                let made: Vec<_> = "ACDE".chars().map(|c| crate::game::betza::tests::made(c, some(3), (c > 'C').then(|| some(2)))).collect();
                let start = "acdekdca/pppppppp/8/8/8/8/PPPPPPPP/ACDEKDCA w - - 0 1";
                if made.iter().all(|k| k.check().is_ok() && crate::game::betza::betza(k).is_some()) && Game::with_kinds(start, &made).is_ok() {
                    trials.push((start, made));
                }
            }
            for (start, kinds) in trials {
                {
                    let mut g = Game::with_kinds(start, &kinds).unwrap();
                    while g.outcome().is_none() && g.moves().len() < 50 {
                        engine.introduce(&g).await.unwrap();
                        engine.send(&format!("{}\ngo perft 1", g.uci_position(Skill::Fairy))).await.unwrap();
                        let mut theirs = Vec::new();
                        loop {
                            let line = engine.line().await.unwrap();
                            if line.starts_with("Nodes searched") {
                                break;
                            }
                            theirs.extend(line.strip_suffix(": 1").map(str::to_owned));
                        }
                        let mut ours: Vec<_> = g.legal().iter().map(|l| l.uci.clone()).collect();
                        ours.sort();
                        theirs.sort();
                        assert_eq!(ours, theirs, "{} {}", g.fen(), variant("", g.start()));
                        seen += 1;
                        let mv = g.legal()[random(g.legal().len())].uci.clone();
                        g.play(&mv).unwrap();
                    }
                }
            }
            assert!(seen > 1000, "{seen}");
            // Back to chess, and to other pieces.
            let (best, _) = engine.think(&Game::default(), 50, &mut |_| {}).await.unwrap();
            assert!(Game::default().find(&best.unwrap()).is_ok());
            let g = Game::with_kinds("3qk3/8/8/8/8/8/8/3AK3 w - - 0 1", &kinds[..1]).unwrap();
            assert_eq!(engine.think(&g, 50, &mut |_| {}).await.unwrap().0.as_deref(), Some("d1d8"));
        });
    }
}
