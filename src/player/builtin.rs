//! The app's own engine. It searches on [`Board`], so it can play with any piece one can draw, checkers
//! included, but only a few moves deep: other engines are far stronger at chess.

use super::engine::{Line, Score};
use crate::game::{Board, Game, Move, Piece, Rule};
use cozy_chess::{Color, Rank, Square};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// Stands for the program's path.
pub const PATH: &str = "built-in";
pub const NAME: &str = "Built-in engine";

const MATE: i32 = 100_000;
/// Scores beyond this one are forced mates.
const MATES: i32 = MATE - 1000;
const DEEPEST: i32 = 60;
const TABLE: usize = 1 << 17;

/// The best `count` lines, best first, after about `time`. `told` hears of each depth that is done.
pub fn search(game: &Game, time: Duration, count: usize, stop: &AtomicBool, mut told: impl FnMut(i32, &Line)) -> Vec<Line> {
    let board = game.board();
    let white = board.side_to_move() == Color::White;
    let mut search = Search {
        end: Instant::now() + time,
        stop,
        stopped: false,
        hurry: false,
        nodes: 0,
        table: vec![None; TABLE],
        killers: [[None; 2]; 128],
        path: game.positions().iter().map(hash).collect(),
        values: values(board),
    };
    search.path.pop();
    let mut order = board.moves();
    let count = count.clamp(1, order.len().max(1));
    let started = Instant::now();
    let mut lines: Vec<(i32, Vec<Move>)> = Vec::new();
    for depth in 1..=DEEPEST {
        search.hurry = depth > 1;
        let mut found: Vec<(i32, Vec<Move>)> = Vec::new();
        for _ in 0..count {
            let first: Vec<_> = found.iter().map(|(_, line)| line[0]).collect();
            let rest: Vec<_> = order.iter().copied().filter(|m| !first.contains(m)).collect();
            let Some(best) = search.root(board, &rest, depth) else { break };
            found.push(best);
        }
        if search.stopped || found.is_empty() {
            break;
        }
        found.sort_by_key(|(score, _)| -score);
        // The best ones first, next time.
        for (_, line) in found.iter().rev() {
            order.retain(|m| *m != line[0]);
            order.insert(0, line[0]);
        }
        told(depth, &line_of(&found[0], white));
        // A mate that is found stays the shortest one, and another depth takes several times as long.
        let settled = found.iter().all(|(score, _)| score.abs() > MATES && MATE - score.abs() <= depth);
        lines = found;
        if settled || started.elapsed() > time / 2 || (order.len() == 1 && depth >= 6) {
            break;
        }
    }
    lines.iter().map(|line| line_of(line, white)).collect()
}

fn line_of((score, moves): &(i32, Vec<Move>), white: bool) -> Line {
    let sign = if white { 1 } else { -1 };
    let score = if score.abs() > MATES {
        Score::Mate(i64::from((MATE - score.abs() + 1) / 2 * score.signum() * sign))
    } else {
        Score::Centipawns(i64::from(score * sign))
    };
    Line { score, moves: moves.iter().map(Move::to_string).collect() }
}

#[derive(Clone, Copy, PartialEq)]
enum Bound {
    Exact,
    AtLeast,
    AtMost,
}

#[derive(Clone, Copy)]
struct Known {
    key: u64,
    depth: i32,
    score: i32,
    bound: Bound,
    best: Option<Move>,
}

struct Search<'a> {
    end: Instant,
    stop: &'a AtomicBool,
    stopped: bool,
    /// Whether the clock counts. The first depth is always finished, so there is a move.
    hurry: bool,
    nodes: u64,
    table: Vec<Option<Known>>,
    /// Quiet moves that refuted something at the same distance.
    killers: [[Option<Move>; 2]; 128],
    /// The positions before this one, for repetitions.
    path: Vec<u64>,
    values: [i32; 128],
}

impl Search<'_> {
    fn root(&mut self, board: &Board, moves: &[Move], depth: i32) -> Option<(i32, Vec<Move>)> {
        let mut best: Option<(i32, Vec<Move>)> = None;
        self.path.push(hash(board));
        for mv in moves {
            let alpha = best.as_ref().map_or(-MATE, |b| b.0);
            let mut next = board.clone();
            next.play(*mv);
            let mut line = Vec::new();
            let score = -self.look(&next, depth - 1, -MATE, -alpha, 1, &mut line);
            if self.stopped {
                break;
            }
            if best.is_none() || score > alpha {
                line.insert(0, *mv);
                best = Some((score, line));
            }
        }
        self.path.pop();
        best
    }

    fn out_of_time(&mut self) -> bool {
        self.nodes += 1;
        if self.nodes.is_multiple_of(128) {
            self.stopped |= self.stop.load(Ordering::Relaxed) || (self.hurry && Instant::now() >= self.end);
        }
        self.stopped
    }

    /// The score for the side to move, and the expected line.
    fn look(&mut self, board: &Board, depth: i32, mut alpha: i32, beta: i32, ply: i32, line: &mut Vec<Move>) -> i32 {
        line.clear();
        if self.out_of_time() {
            return 0;
        }
        let key = hash(board);
        if board.halfmove_clock() >= 100 || self.path.contains(&key) || board.pieces().count() == 2 {
            // A mate on the hundredth move counts.
            let mated = board.halfmove_clock() >= 100 && board.in_check() && board.moves().is_empty();
            return if mated { ply - MATE } else { 0 };
        }
        let check = board.in_check();
        let depth = if check && ply < 40 { depth + 1 } else { depth };
        if depth <= 0 || ply >= 100 {
            return self.settle(board, alpha, beta, ply, 0, line);
        }
        let slot = key as usize % TABLE;
        let known = self.table[slot].filter(|k| k.key == key);
        // Only for a null window: lines would be cut short otherwise.
        if let Some(k) = known.filter(|k| k.depth >= depth && beta - alpha == 1) {
            let score = if k.score > MATES { k.score - ply } else if k.score < -MATES { k.score + ply } else { k.score };
            if k.bound == Bound::Exact || (k.bound == Bound::AtLeast && score >= beta) || (k.bound == Bound::AtMost && score <= alpha) {
                return score;
            }
        }

        // If even passing is good enough, so is some move. Not when only pawns are left: there, having to
        // move can be what loses.
        let us = board.side_to_move();
        if depth >= 3
            && beta - alpha == 1
            && beta.abs() < MATES
            && board.pieces().any(|(_, p, c)| c == us && !matches!(p, Piece::Pawn | Piece::King))
            && let Some(passed) = board.null_move()
        {
            let score = -self.look(&passed, depth - 3, -beta, 1 - beta, ply + 1, &mut Vec::new());
            if !self.stopped && score >= beta && score < MATES {
                return score;
            }
        }

        let mut moves = board.moves();
        if moves.is_empty() {
            return if check { ply - MATE } else { 0 };
        }
        let first = known.and_then(|k| k.best);
        let killers = self.killers[ply as usize];
        moves.sort_by_cached_key(|m| {
            -(if Some(*m) == first {
                1_000_000
            } else if killers.contains(&Some(*m)) {
                50
            } else {
                self.gain(board, m) * 16
            })
        });

        let before = alpha;
        let (mut best, mut choice) = (-MATE, None);
        let mut below = Vec::new();
        self.path.push(key);
        for (n, mv) in moves.iter().enumerate() {
            let mut next = board.clone();
            next.play(*mv);
            let quiet = self.gain(board, mv) == 0;
            let score = if n == 0 {
                -self.look(&next, depth - 1, -beta, -alpha, ply + 1, &mut below)
            } else {
                // Moves this far down the list are rarely good, so a shallower look has to do at first.
                let less = i32::from(n >= 4 && depth >= 3 && quiet && !check);
                let mut score = -self.look(&next, depth - 1 - less, -alpha - 1, -alpha, ply + 1, &mut below);
                if score > alpha && (less > 0 || score < beta) {
                    score = -self.look(&next, depth - 1, -beta, -alpha, ply + 1, &mut below);
                }
                score
            };
            if self.stopped {
                break;
            }
            if score > best {
                (best, choice) = (score, Some(*mv));
            }
            if score > alpha {
                alpha = score;
                line.clear();
                line.push(*mv);
                line.append(&mut below);
            }
            if alpha >= beta {
                if quiet && killers[0] != Some(*mv) {
                    self.killers[ply as usize] = [Some(*mv), killers[0]];
                }
                break;
            }
        }
        self.path.pop();
        if !self.stopped {
            let bound = if best >= beta { Bound::AtLeast } else if best > before { Bound::Exact } else { Bound::AtMost };
            // Mates are counted from the position itself there.
            let score = if best > MATES { best + ply } else if best < -MATES { best - ply } else { best };
            self.table[slot] = Some(Known { key, depth, score, bound, best: choice });
        }
        best
    }

    /// Plays captures until the position is quiet, so that no exchange is judged half way.
    fn settle(&mut self, board: &Board, mut alpha: i32, beta: i32, ply: i32, deep: i32, line: &mut Vec<Move>) -> i32 {
        line.clear();
        if self.out_of_time() {
            return 0;
        }
        let check = board.in_check();
        let mut best = -MATE + ply;
        if !check || deep >= 6 {
            best = self.judge(board);
            if best >= beta || deep >= 6 {
                return best;
            }
            alpha = alpha.max(best);
        }
        let mut moves = board.moves();
        if moves.is_empty() {
            return if check { ply - MATE } else { 0 };
        }
        if !check {
            moves.retain(|m| self.gain(board, m) > 0);
        }
        moves.sort_by_cached_key(|m| -self.gain(board, m));
        let mut below = Vec::new();
        for mv in moves {
            let mut next = board.clone();
            next.play(mv);
            let score = -self.settle(&next, -beta, -alpha, ply + 1, deep + 1, &mut below);
            if self.stopped {
                break;
            }
            best = best.max(score);
            if score > alpha {
                alpha = score;
                line.clear();
                line.push(mv);
                line.append(&mut below);
            }
            if alpha >= beta {
                break;
            }
        }
        best
    }

    fn worth(&self, piece: Piece) -> i32 {
        self.values[piece.letter() as usize]
    }

    /// Roughly what a move wins at once: more for taking something dear with something cheap. Zero for
    /// quiet moves.
    fn gain(&self, board: &Board, mv: &Move) -> i32 {
        let mover = board.piece_on(mv.from).map_or(0, |p| self.worth(p));
        let jumped = mv.jumps.iter().flat_map(|j| j.over(mv.from)).filter_map(|s| board.piece_on(s));
        let taken: i32 = board.piece_on(mv.to).into_iter().chain(jumped).map(|p| self.worth(p)).sum();
        let passed = board.piece_on(mv.from) == Some(Piece::Pawn) && mv.from.file() != mv.to.file();
        let taken = if taken == 0 && passed { 100 } else { taken };
        let promoted = mv.promotion.map_or(0, |p| self.worth(p));
        if taken + promoted == 0 { 0 } else { (taken + promoted) * 8 + 100 - mover / 16 }
    }

    /// What the position is worth to the side to move, in hundredths of a pawn.
    fn judge(&self, board: &Board) -> i32 {
        let army: i32 = board.pieces().filter(|p| p.1 != Piece::Pawn).map(|p| self.worth(p.1)).sum();
        // The king belongs in a corner while there is much left, and in the middle later.
        let crowded = army > 2600;
        let mut sum = 0;
        for (square, piece, color) in board.pieces() {
            let rank = if color == Color::White { square.rank() as i32 } else { 7 - square.rank() as i32 };
            let file = square.file() as i32;
            let middle = file.min(7 - file).min(rank).min(7 - rank);
            let place = match piece {
                Piece::Pawn => [0, 0, 3, 8, 18, 40, 80, 0][rank as usize] + middle * 5,
                Piece::King if crowded => -middle * 25 - rank * 8 + if matches!(file, 2 | 6) && rank == 0 { 30 } else { 0 },
                Piece::King => middle * 12,
                _ => {
                    let checker = board.kind(piece).is_some_and(|k| matches!(k.rule, Rule::Checker { .. }));
                    let ahead = if checker { rank * rank * 3 } else { 0 };
                    let developed = if rank > 0 && !matches!(piece, Piece::Rook | Piece::Queen) { 12 } else { 0 };
                    let free = board.reach(square).len() as i32;
                    ahead + developed + middle * if piece == Piece::Knight { 8 } else { 2 } + free.min(16) * 3
                }
            };
            sum += if color == board.side_to_move() { 1 } else { -1 } * (self.worth(piece) + place);
        }
        sum + 10
    }
}

fn values(board: &Board) -> [i32; 128] {
    let mut out = [0; 128];
    for kind in board.kinds().iter() {
        out[kind.letter as usize] = kind.value() * 100;
    }
    for (piece, value) in [(Piece::Pawn, 100), (Piece::Knight, 310), (Piece::Bishop, 330), (Piece::Rook, 500), (Piece::Queen, 920)] {
        out[piece.letter() as usize] = value;
    }
    out
}

fn hash(board: &Board) -> u64 {
    let mut out: u64 = 0xcbf2_9ce4_8422_2325;
    let mut add = |n: u64| out = (out ^ n).wrapping_mul(0x9e37_79b9_7f4a_7c15).rotate_left(29);
    for square in Square::ALL {
        if let Some((piece, color)) = board.on(square) {
            add(square as u64 | u64::from(piece.letter() as u8) << 8 | (color as u64 + 1) << 16);
        }
    }
    let rights = Color::ALL.map(|c| board.castle_rights(c)).map(|r| u64::from(r.short) | u64::from(r.long) << 1);
    // Only where a pawn could take it, as for repetitions.
    let passed = board.en_passant().filter(|file| {
        let us = board.side_to_move();
        [-1, 1].into_iter().filter_map(|x| Square::new(*file, Rank::Fifth.relative_to(us)).try_offset(x, 0)).any(|s| board.on(s) == Some((Piece::Pawn, us)))
    });
    add(board.side_to_move() as u64 | rights[0] << 1 | rights[1] << 3 | passed.map_or(0, |f| f as u64 + 1) << 5);
    out ^ out >> 31
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::kind::{Kind, checkers, model};

    fn think(game: &Game, millis: u64, count: usize) -> Vec<Line> {
        search(game, Duration::from_millis(millis), count, &AtomicBool::new(false), |_, _| {})
    }

    fn knook() -> Kind {
        let (moves, captures) = model("Knook");
        Kind { letter: 'A', name: "Knook".into(), look: 8, pictures: Default::default(), rule: Rule::Drawn, value: None, moves, captures }
    }

    #[test]
    fn finds_mates_and_loose_pieces() {
        for (fen, score, best) in [
            ("6k1/5ppp/8/8/8/8/8/R6K w - - 0 1", Score::Mate(1), "a1a8"),
            ("r6k/8/8/8/8/8/5PPP/6K1 b - - 0 1", Score::Mate(-1), "a8a1"),
            // Two rooks, two moves.
            ("7k/8/8/8/8/8/R7/1R4K1 w - - 0 1", Score::Mate(2), ""),
        ] {
            let lines = think(&Game::from_fen(fen).unwrap(), 4000, 1);
            assert_eq!(lines[0].score, score, "{fen}");
            assert!(best.is_empty() || lines[0].moves[0] == best, "{fen}: {:?}", lines[0].moves);
        }
        let lines = think(&Game::from_fen("4k3/8/8/3q4/8/2N5/8/4K3 w - - 0 1").unwrap(), 300, 2);
        assert_eq!((lines.len(), lines[0].moves[0].as_str()), (2, "c3d5"));
        assert!(matches!((lines[0].score, lines[1].score), (Score::Centipawns(a), Score::Centipawns(b)) if a > 200 && b < -200));
    }

    #[test]
    fn plays_with_drawn_pieces_and_checkers() {
        let g = Game::with_kinds("k7/8/8/3q4/8/2A5/8/4K3 w - - 0 1", &[knook()]).unwrap();
        assert_eq!(think(&g, 300, 1)[0].moves[0], "c3d5");
        let [mut man, mut crown] = checkers();
        crown.letter = 'W';
        man.rule = Rule::Checker { crown: Some('W') };
        let g = Game::with_kinds("7k/8/3r1n2/8/3r4/2C5/8/K7 w - - 0 1", &[man, crown]).unwrap();
        assert_eq!(think(&g, 300, 1)[0].moves[0], "c3e5c7");
    }

    #[test]
    fn beats_random_moves_and_stays_legal() {
        let kinds = [knook()];
        let start = "annbkbna/pppppppp/8/8/8/8/PPPPPPPP/ANNBKBNA w - - 0 1";
        let mut seed = 7_u64;
        let mut g = Game::with_kinds(start, &kinds).unwrap();
        while g.outcome().is_none() && g.moves().len() < 160 {
            let mv = if g.turn() == Color::White {
                think(&g, 40, 1)[0].moves[0].clone()
            } else {
                seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
                g.legal()[(seed >> 33) as usize % g.legal().len()].uci.clone()
            };
            g.play(&mv).unwrap();
        }
        assert_eq!(g.outcome().and_then(|o| o.winner()), Some(Color::White), "{}", g.movetext());
    }

    #[test]
    fn avoids_repetitions_when_ahead() {
        // A queen up, going back and forth would give it away.
        let mut g = Game::from_fen("7k/8/8/8/8/8/8/KQ6 w - - 0 1").unwrap();
        for mv in ["b1b2", "h8g8", "b2b1", "g8h8"] {
            g.play(mv).unwrap();
        }
        let best = &think(&g, 300, 1)[0];
        assert!(best.moves[0] != "b1b2" && matches!(best.score, Score::Centipawns(500..) | Score::Mate(1..)), "{best:?}");
    }

    #[test]
    fn stops_when_told() {
        let started = Instant::now();
        search(&Game::default(), Duration::from_secs(30), 1, &AtomicBool::new(true), |_, _| {});
        assert!(started.elapsed() < Duration::from_secs(3));
    }
}
