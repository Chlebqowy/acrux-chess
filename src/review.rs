//! Game review: an engine looks at every position, and each move is judged by how much of the
//! mover's winning chances it gave away. Chances and accuracy follow lichess's published formulas
//! (https://lichess.org/page/accuracy); the verdicts and their limits follow chess.com's
//! (https://support.chess.com/en/articles/8572705).

use crate::game::{Game, Outcome};
use crate::player::engine::{Engine, Found, Line, Score};
use cozy_chess::util::parse_san_move;
use cozy_chess::{Board, Color, Square};
use std::collections::HashMap;
use std::sync::{Arc, OnceLock, mpsc};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

mod brilliant;

/// How much longer the engine looks before a move is called brilliant.
const CARE: u64 = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Verdict {
    /// Offers a piece, and it works.
    Brilliant,
    /// The only good move, found.
    Great,
    Best,
    Excellent,
    Good,
    /// A known opening.
    Book,
    Inaccuracy,
    Mistake,
    /// The opponent's error went unpunished.
    Miss,
    Blunder,
    /// Against the rules, in a game without move checking. Not part of the accuracy.
    Illegal,
    /// There was no other legal move.
    Forced,
}

impl Verdict {
    pub const ALL: [Self; 12] = [
        Self::Brilliant,
        Self::Great,
        Self::Best,
        Self::Excellent,
        Self::Good,
        Self::Book,
        Self::Inaccuracy,
        Self::Mistake,
        Self::Miss,
        Self::Blunder,
        Self::Illegal,
        Self::Forced,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Brilliant => "Brilliant",
            Self::Great => "Great",
            Self::Best => "Best",
            Self::Excellent => "Excellent",
            Self::Good => "Good",
            Self::Book => "Book",
            Self::Inaccuracy => "Inaccuracy",
            Self::Mistake => "Mistake",
            Self::Miss => "Miss",
            Self::Blunder => "Blunder",
            Self::Illegal => "Illegal",
            Self::Forced => "Forced",
        }
    }

    /// To follow a move: "Nf6 is a blunder".
    pub fn phrase(self) -> &'static str {
        match self {
            Self::Brilliant => "is brilliant",
            Self::Great => "is a great move",
            Self::Best => "is best",
            Self::Excellent => "is excellent",
            Self::Good => "is good",
            Self::Book => "is a book move",
            Self::Inaccuracy => "is an inaccuracy",
            Self::Mistake => "is a mistake",
            Self::Miss => "is a miss",
            Self::Blunder => "is a blunder",
            Self::Illegal => "is against the rules",
            Self::Forced => "is forced",
        }
    }

    pub fn symbol(self) -> &'static str {
        match self {
            Self::Brilliant => "!!",
            Self::Great => "!",
            Self::Inaccuracy => "?!",
            Self::Mistake => "?",
            Self::Blunder => "??",
            Self::Illegal => "⊘",
            Self::Best => "★",
            Self::Excellent => "👍",
            Self::Good => "✔",
            Self::Book => "📖",
            Self::Miss => "✖",
            Self::Forced => "➡",
        }
    }

    pub fn is_error(self) -> bool {
        matches!(self, Self::Inaccuracy | Self::Mistake | Self::Miss | Self::Blunder | Self::Illegal)
    }
}

#[derive(Debug, Clone)]
pub struct Eval {
    /// White's winning chances, 0 to 100.
    pub chance: f64,
    pub text: String,
    /// The opening's name (possibly empty) while the game is in a known one.
    pub opening: Option<&'static str>,
    /// The move before this position was a sacrifice, and a long second look approved of it.
    brilliant: bool,
    lines: Vec<Line>,
}

#[derive(Debug, Clone)]
pub struct Judged {
    pub verdict: Verdict,
    pub accuracy: f64,
    /// The engine's choice, unless it was played.
    pub better: Option<Better>,
}

#[derive(Debug, Clone)]
pub struct Better {
    pub from: Square,
    pub to: Square,
    pub san: String,
    /// The line it starts, numbered.
    pub line: String,
}

pub struct Review {
    /// The position after each move, the start first.
    pub positions: Vec<Game>,
    pub evals: Vec<Option<Eval>>,
    /// One per move.
    pub judged: Vec<Option<Judged>>,
    /// The position shown.
    pub ply: usize,
    pub engine: String,
    pub trouble: Option<String>,
    /// How the reviewed game ended, resignation included.
    pub outcome: Option<Outcome>,
    todo: UnboundedSender<(usize, Game)>,
    results: mpsc::Receiver<Result<(usize, Eval), String>>,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for Review {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Review {
    pub fn start(
        rt: &tokio::runtime::Handle,
        game: &Game,
        engine: &Found,
        millis: u64,
        wake: Arc<dyn Fn() + Send + Sync>,
    ) -> Self {
        let positions = game.replay();
        let (tx, results) = mpsc::channel();
        let (todo, queue) = unbounded_channel();
        for job in positions.iter().cloned().enumerate() {
            let _ = todo.send(job);
        }
        let path = engine.path.clone();
        let task = rt.spawn(async move {
            if let Err(error) = analyse(&path, queue, millis, &tx, &wake).await {
                let _ = tx.send(Err(format!("{error:#}")));
                wake();
            }
        });
        Self {
            evals: vec![None; positions.len()],
            judged: vec![None; positions.len() - 1],
            ply: positions.len() - 1,
            positions,
            engine: engine.name.clone(),
            trouble: None,
            outcome: game.outcome(),
            todo,
            results,
            task,
        }
    }

    /// Takes in the moves `game` has gained. `false` if it is no longer the same game, after a
    /// takeback for example.
    pub fn follow(&mut self, game: &Game) -> bool {
        let last = self.positions.len() - 1;
        let known = &self.positions[last];
        let same = game.start() == known.start()
            && game.moves().len() >= last
            && game.moves().iter().zip(known.moves()).all(|(a, b)| a.uci == b.uci && a.legal == b.legal);
        if !same {
            return false;
        }
        for n in last + 1..=game.moves().len() {
            let position = game.after(n);
            let _ = self.todo.send((n, position.clone()));
            self.positions.push(position);
            self.evals.push(None);
            self.judged.push(None);
        }
        // Someone looking at the newest move keeps seeing the newest one.
        if self.ply == last {
            self.ply = self.positions.len() - 1;
        }
        self.outcome = game.outcome();
        true
    }

    /// The name of the opening, as far as `ply`.
    pub fn opening(&self, ply: usize) -> Option<&'static str> {
        self.evals.iter().take(ply + 1).flatten().filter_map(|e| e.opening).rfind(|name| !name.is_empty())
    }

    /// The latest evaluation there is.
    pub fn newest_eval(&self) -> Option<&Eval> {
        self.evals.iter().flatten().last()
    }

    pub fn tick(&mut self) {
        while let Ok(result) = self.results.try_recv() {
            match result {
                Ok((n, eval)) => {
                    self.evals[n] = Some(eval);
                    // A second look can also change an evaluation that was there already.
                    for n in [n, n + 1] {
                        let (Some(Some(before)), Some(Some(after))) =
                            (n.checked_sub(1).and_then(|b| self.evals.get(b)), self.evals.get(n))
                        else {
                            continue;
                        };
                        let previous = n.checked_sub(2).and_then(|n| self.judged[n].as_ref()).map(|j| j.verdict);
                        self.judged[n - 1] = Some(judge(&self.positions[n - 1], &self.positions[n], before, after, previous));
                    }
                }
                Err(why) => self.trouble = Some(why),
            }
        }
    }

    pub fn analysed(&self) -> usize {
        self.evals.iter().flatten().count()
    }

    pub fn done(&self) -> bool {
        self.analysed() == self.evals.len()
    }

    pub fn count(&self, side: Color, verdict: Verdict) -> usize {
        let moves = self.positions[self.positions.len() - 1].moves();
        moves.iter().zip(&self.judged).filter(|(m, j)| m.by == side && j.as_ref().is_some_and(|j| j.verdict == verdict)).count()
    }

    /// Over the moves analysed so far. `None` if `side` has none.
    pub fn accuracy(&self, side: Color) -> Option<f64> {
        let chances: Vec<_> = self.evals.iter().map_while(|e| e.as_ref().map(|e| e.chance)).collect();
        let moves = self.positions[self.positions.len() - 1].moves();
        let mine: Vec<_> = moves.iter().take(chances.len().saturating_sub(1)).map(|m| m.by == side && m.legal).collect();
        game_accuracy(&chances, &mine, side)
    }
}

async fn analyse(
    path: &std::path::Path,
    mut queue: UnboundedReceiver<(usize, Game)>,
    millis: u64,
    tx: &mpsc::Sender<Result<(usize, Eval), String>>,
    wake: &Arc<dyn Fn() + Send + Sync>,
) -> anyhow::Result<()> {
    let mut engine = Engine::start(path, None).await?;
    // Half the processor at most: a game may be going on beside this.
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get() / 2).clamp(1, 4);
    engine.set("Threads", threads).await?;
    engine.set("Hash", 128).await?;
    engine.set("MultiPV", 2).await?;
    let openings = tokio::task::spawn_blocking(openings).await?;
    let mut in_book = true;
    let mut previous: Option<(Game, Eval)> = None;
    while let Some((n, game)) = queue.recv().await {
        in_book &= game.is_standard_start() && game.moves().last().is_none_or(|m| m.legal);
        let opening = openings.get(&game.board().hash_without_ep()).copied().filter(|_| in_book);
        in_book &= n == 0 || opening.is_some();
        let mut eval = evaluate(&mut engine, &game, millis).await?;
        eval.opening = opening;
        // Both positions again, for longer, before two exclamation marks are given away.
        if let Some((before, was)) = &mut previous
            && opening.is_none()
            && may_be_brilliant(before, &game, was, &eval)
        {
            let name = was.opening;
            *was = Eval { opening: name, brilliant: was.brilliant, ..evaluate(&mut engine, before, millis * CARE).await? };
            eval = evaluate(&mut engine, &game, millis * CARE).await?;
            eval.brilliant = may_be_brilliant(before, &game, was, &eval);
            let _ = tx.send(Ok((n - 1, was.clone())));
        }
        previous = Some((game, eval.clone()));
        let _ = tx.send(Ok((n, eval)));
        wake();
    }
    Ok(())
}

async fn evaluate(engine: &mut Engine, game: &Game, millis: u64) -> anyhow::Result<Eval> {
    if let Some(outcome) = game.outcome() {
        return Ok(finished(outcome));
    }
    let lines = engine.analyse(game, millis).await?;
    let best = lines.first().ok_or_else(|| anyhow::anyhow!("The engine gave no evaluation"))?;
    Ok(Eval { chance: chance(best.score), text: best.score.to_string(), opening: None, brilliant: false, lines })
}

/// chess.com's conditions: a sacrifice that is (nearly) the best move, doesn't leave its player worse
/// off, and wasn't a luxury in a game that anything else would have won as well.
fn may_be_brilliant(before: &Game, after: &Game, was: &Eval, is: &Eval) -> bool {
    let side = before.turn();
    let (from, to) = (for_side(was.chance, side), for_side(is.chance, side));
    let Some(played) = after.moves().last() else { return false };
    let best = was.lines.first().and_then(|l| l.moves.first()) == Some(&played.uci);
    // A line that comes to the same sacrifice a few moves later isn't another way to win.
    let mut others = was.lines.iter().filter(|l| l.moves.first() != Some(&played.uci)).peekable();
    let has_others = others.peek().is_some();
    let instead = others.find(|l| !l.moves.contains(&played.uci));
    (best || from - to < 2.0)
        && to >= 50.0
        && has_others
        && instead.is_none_or(|other| for_side(chance(other.score), side) < 90.0)
        && brilliant::is_sacrifice(before, after, played)
}

fn finished(outcome: Outcome) -> Eval {
    let chance = match outcome.score() {
        "1-0" => 100.0,
        "0-1" => 0.0,
        _ => 50.0,
    };
    Eval { chance, text: outcome.score().into(), opening: None, brilliant: false, lines: Vec::new() }
}

fn chance(score: Score) -> f64 {
    match score {
        Score::Mate(n) if n > 0 => 100.0,
        Score::Mate(_) => 0.0,
        Score::Centipawns(cp) => {
            let cp = cp.clamp(-1000, 1000) as f64;
            50.0 + 50.0 * (2.0 / (1.0 + (-0.003_682_08 * cp).exp()) - 1.0)
        }
    }
}

fn for_side(chance: f64, side: Color) -> f64 {
    if side == Color::White { chance } else { 100.0 - chance }
}

fn move_accuracy(before: f64, after: f64) -> f64 {
    if after >= before {
        return 100.0;
    }
    (103.166_8 * (-0.043_54 * (before - after)).exp() - 3.166_9 + 1.0).clamp(0.0, 100.0)
}

/// The limits are the ones chess.com publishes for its expected points, in percent.
fn judge(before: &Game, after: &Game, was: &Eval, is: &Eval, previous: Option<Verdict>) -> Judged {
    let side = before.turn();
    let (from, to) = (for_side(was.chance, side), for_side(is.chance, side));
    let accuracy = move_accuracy(from, to);
    let Some(played) = after.moves().last() else {
        return Judged { verdict: Verdict::Good, accuracy, better: None };
    };
    if !played.legal {
        return Judged { verdict: Verdict::Illegal, accuracy, better: better(before, was) };
    }
    if before.legal().len() == 1 {
        return Judged { verdict: Verdict::Forced, accuracy: 100.0, better: None };
    }
    if is.opening.is_some() && from - to < 10.0 {
        return Judged { verdict: Verdict::Book, accuracy, better: None };
    }
    let is_best = was.lines.first().and_then(|l| l.moves.first()) == Some(&played.uci);
    if is.brilliant {
        return Judged { verdict: Verdict::Brilliant, accuracy: 100.0, better: None };
    }
    if is_best {
        // Taking back what was just taken is nothing to praise.
        let recapture = played.captured.is_some()
            && before.moves().last().is_some_and(|m| m.captured.is_some() && m.to == played.to);
        let only = was.lines.get(1).is_some_and(|second| from - for_side(chance(second.score), side) >= 15.0);
        let verdict = if only && !recapture { Verdict::Great } else { Verdict::Best };
        return Judged { verdict, accuracy: 100.0, better: None };
    }
    let verdict = match from - to {
        // Still not worse off, but the opponent got away with it.
        loss if loss >= 10.0 && to >= 40.0 && previous.is_some_and(is_gift) => Verdict::Miss,
        loss if loss >= 20.0 => Verdict::Blunder,
        loss if loss >= 10.0 => Verdict::Mistake,
        loss if loss >= 5.0 => Verdict::Inaccuracy,
        loss if loss >= 2.0 => Verdict::Good,
        _ => Verdict::Excellent,
    };
    Judged { verdict, accuracy, better: better(before, was) }
}

fn is_gift(verdict: Verdict) -> bool {
    matches!(verdict, Verdict::Mistake | Verdict::Miss | Verdict::Blunder | Verdict::Illegal)
}

/// Every position of the openings lichess lists (CC0), by hash, with the name where a line ends.
fn openings() -> &'static HashMap<u64, &'static str> {
    static ALL: OnceLock<HashMap<u64, &'static str>> = OnceLock::new();
    ALL.get_or_init(|| {
        let mut all = HashMap::new();
        for file in [
            include_str!("../assets/openings/a.tsv"),
            include_str!("../assets/openings/b.tsv"),
            include_str!("../assets/openings/c.tsv"),
            include_str!("../assets/openings/d.tsv"),
            include_str!("../assets/openings/e.tsv"),
        ] {
            for line in file.lines().skip(1) {
                let mut columns = line.split('\t').skip(1);
                let (Some(name), Some(moves)) = (columns.next(), columns.next()) else { continue };
                let mut board = Board::default();
                for san in moves.split_whitespace().filter(|w| !w.ends_with('.')) {
                    let Ok(mv) = parse_san_move(&board, san) else { break };
                    board.play_unchecked(mv);
                    all.entry(board.hash_without_ep()).or_insert("");
                }
                all.insert(board.hash_without_ep(), name);
            }
        }
        all
    })
}

fn better(before: &Game, was: &Eval) -> Option<Better> {
    let line = &was.lines.first()?.moves;
    let (moves, text) = before.line(line, 6);
    let first = moves.first()?;
    Some(Better { from: first.from, to: first.to, san: first.san.clone(), line: text })
}

/// Mean of the volatility-weighted and the harmonic mean, so that errors in sharp positions and
/// single disasters both count.
fn game_accuracy(chances: &[f64], mine: &[bool], side: Color) -> Option<f64> {
    let size = (mine.len() / 10).clamp(2, 8);
    let (mut sum, mut weights, mut inverse, mut count) = (0.0, 0.0, 0.0, 0.0);
    for (i, _) in mine.iter().enumerate().filter(|(_, m)| **m) {
        // The window ends at this move's result; the first ones share the opening window.
        let end = (i + 2).max(size).min(chances.len());
        let window = &chances[end.saturating_sub(size)..end];
        let mean = window.iter().sum::<f64>() / window.len() as f64;
        let spread = (window.iter().map(|c| (c - mean).powi(2)).sum::<f64>() / window.len() as f64).sqrt();
        let weight = spread.clamp(0.5, 12.0);
        let accuracy = move_accuracy(for_side(chances[i], side), for_side(chances[i + 1], side));
        sum += accuracy * weight;
        weights += weight;
        inverse += 1.0 / accuracy.max(1.0);
        count += 1.0;
    }
    (count > 0.0).then(|| (sum / weights + count / inverse) / 2.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn eval(score: Score, lines: &[(Score, &str)]) -> Eval {
        let lines = lines.iter().map(|(s, m)| Line { score: *s, moves: m.split(' ').map(str::to_owned).collect() });
        Eval { chance: chance(score), text: score.to_string(), opening: None, brilliant: false, lines: lines.collect() }
    }

    fn verdict(moves: &str, was: Eval, is: Score) -> Judged {
        let mut g = Game::default();
        for m in moves.split(' ') {
            g.play(m).unwrap();
        }
        let all = g.replay();
        judge(&all[all.len() - 2], &all[all.len() - 1], &was, &eval(is, &[]), None)
    }

    #[test]
    fn formulas() {
        use Score::{Centipawns as Cp, Mate};
        assert!((chance(Cp(0)) - 50.0).abs() < 1e-9);
        assert!((chance(Cp(100)) - 59.1).abs() < 0.1);
        assert!((chance(Cp(300)) + chance(Cp(-300)) - 100.0).abs() < 1e-9);
        assert_eq!((chance(Mate(3)), chance(Mate(-1))), (100.0, 0.0));
        assert_eq!(move_accuracy(50.0, 60.0), 100.0);
        assert!((move_accuracy(60.0, 50.0) - 64.6).abs() < 0.2);
        assert_eq!(move_accuracy(100.0, 0.0), 0.0);
        let flat = [50.0; 5];
        let mine = [true, false, true, false];
        assert!((game_accuracy(&flat, &mine, Color::White).unwrap() - 100.0).abs() < 1e-9);
        assert_eq!(game_accuracy(&flat[..1], &[], Color::White), None);
        // White throws the game away; Black did nothing wrong.
        let lost = [50.0, 50.0, 50.0, 2.0, 2.0];
        assert!(game_accuracy(&lost, &mine, Color::White).unwrap() < 60.0);
        assert!((game_accuracy(&lost, &[false, true, false, true], Color::Black).unwrap() - 100.0).abs() < 1e-9);
    }

    #[test]
    fn verdicts_for_both_sides() {
        use Score::Centipawns as Cp;
        let start = || eval(Cp(30), &[(Cp(30), "e2e4 e7e5 g1f3"), (Cp(25), "d2d4")]);
        assert_eq!(verdict("e2e4", start(), Cp(30)).verdict, Verdict::Best);
        let bad = verdict("g2g4", start(), Cp(-300));
        assert_eq!(bad.verdict, Verdict::Blunder);
        let better = bad.better.unwrap();
        assert_eq!((better.san.as_str(), better.line.as_str()), ("e4", "1. e4 e5 2. Nf3"));
        assert_eq!(verdict("a2a3", start(), Cp(0)).verdict, Verdict::Good);
        // A rising score is bad for Black, a falling one isn't.
        let reply = || eval(Cp(30), &[(Cp(30), "e7e5")]);
        let black = verdict("e2e4 f7f6", reply(), Cp(100));
        assert_eq!(black.verdict, Verdict::Inaccuracy);
        assert_eq!(black.better.unwrap().line, "1... e5");
        assert_eq!(verdict("e2e4 c7c5", reply(), Cp(-200)).verdict, Verdict::Excellent);
        // The one move that holds is great, unless it just takes back.
        let only = eval(Cp(0), &[(Cp(0), "e7e5"), (Cp(400), "a7a6")]);
        assert_eq!(verdict("e2e4 e7e5", only, Cp(0)).verdict, Verdict::Great);
        let recapture = eval(Cp(20), &[(Cp(20), "d8d5"), (Cp(400), "a7a6")]);
        assert_eq!(verdict("e2e4 d7d5 e4d5 d8d5", recapture, Cp(20)).verdict, Verdict::Best);
    }

    #[test]
    fn knows_openings() {
        let book = openings();
        let mut g = Game::default();
        for m in ["e4", "e5", "Nf3", "Nc6", "Bb5"] {
            g.play(m).unwrap();
        }
        assert_eq!(book.get(&g.board().hash_without_ep()), Some(&"Ruy Lopez"));
        g.play("h5").unwrap();
        g.play("Ke2").unwrap();
        assert!(!book.contains_key(&g.board().hash_without_ep()));
    }

    #[test]
    fn misses_need_a_gift() {
        use Score::{Centipawns as Cp, Mate};
        let judged = |previous| {
            let mut g = Game::default();
            g.play("h3").unwrap();
            let was = eval(Mate(2), &[(Mate(2), "e2e4")]);
            judge(&g.replay()[0], &g, &was, &eval(Cp(20), &[]), previous).verdict
        };
        assert_eq!(judged(Some(Verdict::Blunder)), Verdict::Miss);
        assert_eq!(judged(Some(Verdict::Best)), Verdict::Blunder);
    }

    /// Famous sacrifices and moves that only look like one, judged by the real engine.
    #[test]
    fn brilliant_moves_with_a_real_engine() {
        let engines = crate::player::engine::discover();
        let Some(engine) = engines.iter().find(|e| e.name.contains("Stockfish")) else {
            eprintln!("skipped: Stockfish isn't installed");
            return;
        };
        let rt = tokio::runtime::Runtime::new().unwrap();
        let cases = [
            ("Morphy's opera game", "4kb1r/p2n1ppp/4q3/4p1B1/4P3/1Q6/PPP2PPP/2KR4 w k - 1 16", "Qb8+", true),
            ("Fischer, game of the century", "r3r1k1/pp3pbp/1qp3p1/2B5/2BP2b1/Q1n2N2/P4PPP/3R1K1R b - - 3 17", "Be6", true),
            ("Legal's mate", "rn1qkbnr/ppp2p1p/3p2p1/4p3/2B1P1b1/2N2N2/PPPP1PPP/R1BQK2R w KQkq - 0 5", "Nxe5", true),
            ("smothered mate", "5r1k/6pp/7N/3Q4/8/8/1q4PP/7K w - - 0 1", "Qg8+", true),
            ("a queen thrown away", "rnbqkbnr/pppp1ppp/8/4p3/4P3/8/PPPP1PPP/RNBQKBNR w KQkq - 0 2", "Qg4", false),
            ("a trade of queens", "3qk3/ppp2ppp/8/8/8/8/PPPQ1PPP/3RK3 w - - 0 1", "Qxd8+", false),
            ("a luxury when winning anyway", "6k1/5ppp/8/8/8/8/1Q3PPP/QR4K1 w - - 0 1", "Qb8#", false),
        ];
        // Side by side, but few enough not to starve each other.
        for some in cases.chunks(2) {
            let mut running: Vec<_> = some
                .iter()
                .map(|(name, fen, mv, expected)| {
                    let mut g = Game::from_fen(fen).unwrap();
                    g.play(mv).unwrap();
                    (name, expected, Review::start(rt.handle(), &g, engine, 300, Arc::new(|| {})))
                })
                .collect();
            for (name, expected, review) in &mut running {
                let started = std::time::Instant::now();
                while !review.done() {
                    review.tick();
                    assert!(review.trouble.is_none() && started.elapsed().as_secs() < 30, "{name}: {:?}", review.trouble);
                    std::thread::sleep(std::time::Duration::from_millis(20));
                }
                let verdict = review.judged[0].as_ref().unwrap().verdict;
                assert_eq!(verdict == Verdict::Brilliant, **expected, "{name}: {verdict:?}");
            }
        }
    }
}
