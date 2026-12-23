//! The engine for four. It assumes the worst: that the three others play together against it ("paranoid" search,
//! after Korf and Sturtevant). Every position is judged for the one player it thinks for, who picks the best
//! move, while everyone else picks the worst one for that player. [`net`](super::net) does the judging.
//!
//! It can have an ally. The two then count as partners: the ally picks the best move for both, and a position is worth
//! what it is worth to them on average. Nobody has to tell the ally.
//!
//! Several threads search the same position and share what they find in one table.

use super::board::{self, Board, Changes, EMPTY, Step, kind_of, side_of};
use super::net::Sums;
use super::{DRAW, Game, KING, Mode, Move, Side};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

/// Being first for certain, less the way there.
const WON: i32 = 10_000;
const INFINITE: i32 = 20_000;
const DEEPEST: i32 = 64;
const PLIES: usize = 160;
/// How many captures in a row are looked at where the search ends.
const CAPTURES: usize = 6;
/// What a final standing is worth on the net's scale, by how many of the others one leaves behind; equal ones
/// count half. Tetrarch fitted these to its games. The first and last are certain.
const STANDINGS: [i32; 7] = [-WON, -880, -560, -320, -60, 590, WON];
/// For ordering captures. Kings are the best catch, and the last to capture with.
const WORTH: [i32; 7] = [1, 3, 5, 5, 9, 20, 9];

/// How it prunes, so that two ways can play each other (`examples/quad_match.rs`).
#[derive(Debug, Clone, Copy)]
pub struct Style {
    /// How many threads the match gives it. An engine has its own number.
    pub threads: usize,
    /// Whether two of this style play together in a match.
    pub allied: bool,
    /// Goes on with captures where the search ends.
    pub quiesce: bool,
    /// Late quiet moves are looked at less deeply, by this many hundredths.
    pub reduce: i32,
    /// How many quiet moves are looked at close to the end: this, and depth squared.
    pub quiets: i32,
    /// How many quiet moves the others are given at any depth.
    pub narrow: usize,
    /// How far, for each remaining turn, a position has to be beyond the window to be left alone.
    pub margin: i32,
}

impl Default for Style {
    fn default() -> Self {
        Self { threads: 1, allied: false, quiesce: true, reduce: 100, quiets: 4, narrow: usize::MAX, margin: 0 }
    }
}

#[derive(Debug, Clone)]
pub struct Thought {
    /// `None` to give up, which it does only to claim the win.
    pub mv: Option<Move>,
    /// For the one to move, in hundredths of a pawn.
    pub value: i32,
    pub depth: i32,
    pub nodes: u64,
}

struct Slot {
    check: AtomicU64,
    data: AtomicU64,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Bound {
    Exact,
    AtLeast,
    AtMost,
}

#[derive(Clone, Copy)]
struct Entry {
    mv: Step,
    value: i32,
    depth: i32,
    bound: Bound,
}

pub struct Engine {
    slots: Vec<Slot>,
    threads: usize,
    pub style: Style,
}

impl Engine {
    /// `megabytes` for the table is rounded down to a power of two.
    pub fn new(threads: usize, megabytes: usize) -> Self {
        let count = (megabytes.max(1) << 20) / size_of::<Slot>();
        let count = 1 << count.ilog2();
        let slots = (0..count).map(|_| Slot { check: AtomicU64::new(0), data: AtomicU64::new(0) }).collect();
        Self { slots, threads: threads.max(1), style: Style::default() }
    }

    /// Leaves two of the computer's threads to the rest of it.
    pub fn for_this_computer() -> Self {
        let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
        Self::new(threads.saturating_sub(2).clamp(1, 16), 256)
    }

    fn look(&self, key: u64) -> Option<Entry> {
        let slot = &self.slots[key as usize & (self.slots.len() - 1)];
        let data = slot.data.load(Ordering::Relaxed);
        // Two threads may have written one half each. Then this doesn't match.
        if slot.check.load(Ordering::Relaxed) ^ data != key || data == 0 {
            return None;
        }
        let bound = match data >> 40 & 3 {
            1 => Bound::Exact,
            2 => Bound::AtLeast,
            _ => Bound::AtMost,
        };
        let value = (data >> 16) as u16 as i16;
        Some(Entry { mv: Step::from_code(data as u16), value: value.into(), depth: (data >> 32 & 0xff) as i32, bound })
    }

    fn store(&self, key: u64, entry: Entry) {
        let slot = &self.slots[key as usize & (self.slots.len() - 1)];
        let bound = match entry.bound {
            Bound::Exact => 1,
            Bound::AtLeast => 2,
            Bound::AtMost => 3,
        };
        let value = u64::from(entry.value as i16 as u16);
        let data = u64::from(entry.mv.code()) | value << 16 | (entry.depth.clamp(0, 255) as u64) << 32 | bound << 40;
        slot.check.store(key ^ data, Ordering::Relaxed);
        slot.data.store(data, Ordering::Relaxed);
    }

    /// The best move after about `time`, for the sake of `ally` too while more than two play. `told` hears of every depth that is done. Setting `stop` ends it early.
    pub fn think(&self, game: &Game, ally: Option<Side>, time: Duration, stop: &AtomicBool, told: impl FnMut(&Thought)) -> Option<Thought> {
        self.search(game, None, ally, time, stop, told)
    }

    /// What this move is worth.
    pub fn weigh(&self, game: &Game, mv: Move, time: Duration, stop: &AtomicBool) -> Option<Thought> {
        self.search(game, Some(mv), None, time, stop, |_| {})
    }

    fn search(&self, game: &Game, only: Option<Move>, ally: Option<Side>, time: Duration, stop: &AtomicBool, mut told: impl FnMut(&Thought)) -> Option<Thought> {
        if game.end().is_some() {
            return None;
        }
        let position = game.position();
        let board = Board::from(position);
        let legal: Vec<Step> = position.legal().iter().filter(|m| only.is_none_or(|o| o == **m)).map(|m| Step { from: board::at(m.from), to: board::at(m.to) }).collect();
        let first = *legal.first()?;
        if only.is_none() && game.can_claim() {
            return Some(Thought { mv: None, value: WON, depth: 0, nodes: 0 });
        }
        if only.is_none() && legal.len() == 1 {
            return Some(Thought { mv: step_move(first), value: 0, depth: 0, nodes: 0 });
        }
        let ally = ally.filter(|s| *s != position.turn() && position.alive(*s) && board.living() > 2).map(|s| s as usize);
        let end = Instant::now() + time;
        let mut path: Vec<u64> = game.positions.iter().rev().skip(1).take(position.quiet.into()).map(|p| Board::from(p).key).collect();
        path.reverse();
        let done = AtomicBool::new(false);
        let mode = game.mode();
        let worker = |number| Worker {
            engine: self,
            root: board.turn,
            ally,
            mode,
            path: path.clone(),
            frames: vec![Frame::default(); PLIES + 1],
            killers: [[Step::NONE; 2]; PLIES + 1],
            history: vec![0; 4 * 8 * 256],
            nodes: 0,
            number,
            stop: [stop, &done],
            end,
            stopped: false,
        };
        std::thread::scope(|scope| {
            for number in 1..self.threads {
                let (mut worker, board, legal) = (worker(number), &board, legal.clone());
                scope.spawn(move || worker.deepen(board, legal, |_| {}));
            }
            let thought = worker(0).deepen(&board, legal, &mut told);
            done.store(true, Ordering::Relaxed);
            Some(thought)
        })
    }
}

fn step_move(step: Step) -> Option<Move> {
    Some(Move { from: board::square(step.from)?, to: board::square(step.to)? })
}

#[derive(Clone, Default)]
struct Frame {
    sums: Sums,
    /// The same as the ally sees it.
    allied: Sums,
    changes: Changes,
    ready: bool,
}

struct Worker<'a> {
    engine: &'a Engine,
    /// Whom it thinks for.
    root: usize,
    ally: Option<usize>,
    mode: Mode,
    /// The positions before this one that could come again.
    path: Vec<u64>,
    frames: Vec<Frame>,
    killers: [[Step; 2]; PLIES + 1],
    history: Vec<i32>,
    nodes: u64,
    number: usize,
    stop: [&'a AtomicBool; 2],
    end: Instant,
    stopped: bool,
}

impl Worker<'_> {
    fn deepen(&mut self, board: &Board, mut order: Vec<Step>, mut told: impl FnMut(&Thought)) -> Thought {
        self.frames[0] = Frame { sums: Sums::of(board, self.root), allied: self.ally.map_or_else(Sums::default, |a| Sums::of(board, a)), changes: Changes::default(), ready: true };
        order.sort_by_key(|mv| -self.rate(board, *mv, Step::NONE, 0));
        let mut best = Thought { mv: step_move(order[0]), value: 0, depth: 0, nodes: 0 };
        // The helpers start at different depths, so that they don't all do the same.
        for depth in 1 + self.number as i32 % 2..=DEEPEST {
            let mut alpha = -INFINITE;
            let mut found = 0;
            self.path.push(board.key);
            for (n, mv) in order.iter().enumerate() {
                let mut next = board.clone();
                let Some(changes) = next.make(*mv) else { continue };
                self.enter(1, changes);
                let mut value = alpha + 1;
                if n > 0 {
                    let less = if n > 3 && depth > 2 && board.victim(*mv) == EMPTY { 1 } else { 0 };
                    value = self.node(next.clone(), depth - 1 - less, alpha, alpha + 1, 1);
                }
                if value > alpha && !self.stopped {
                    value = self.node(next, depth - 1, alpha, INFINITE, 1);
                }
                if self.stopped {
                    break;
                }
                if value > alpha {
                    (alpha, found) = (value, n);
                    // Good enough to play even if time runs out before the rest is done.
                    best = Thought { mv: step_move(*mv), value, depth, nodes: self.nodes };
                }
            }
            self.path.pop();
            let mv = order.remove(found);
            order.insert(0, mv);
            if self.stopped {
                break;
            }
            best.nodes = self.nodes * self.engine.threads as u64;
            told(&best);
            if best.value.abs() >= WON - PLIES as i32 {
                break;
            }
        }
        best
    }

    fn enter(&mut self, ply: usize, changes: Changes) {
        let frame = &mut self.frames[ply];
        (frame.changes, frame.ready) = (changes, false);
    }

    fn judge(&mut self, board: &Board, ply: usize) -> i32 {
        let known = (0..=ply).rev().find(|p| self.frames[*p].ready).unwrap_or(0);
        for p in known + 1..=ply {
            let (before, after) = self.frames.split_at_mut(p);
            let frame = &mut after[0];
            frame.sums.follow(&before[p - 1].sums, &frame.changes, self.root);
            if let Some(ally) = self.ally {
                frame.allied.follow(&before[p - 1].allied, &frame.changes, ally);
            }
            frame.ready = true;
        }
        let use_points = self.mode == Mode::Points;
        let mine = self.frames[ply].sums.judge(board, self.root, use_points).clamp(-WON / 2, WON / 2);
        match self.ally {
            None => mine,
            // Nobody wants to be left alone with the others.
            Some(ally) if !board.lives(ally) => (mine + STANDINGS[1]) / 2,
            Some(ally) => (mine + self.frames[ply].allied.judge(board, ally, use_points).clamp(-WON / 2, WON / 2)) / 2,
        }
    }

    /// Whether `side` plays for the one it thinks for.
    fn ours(&self, side: usize) -> bool {
        side == self.root || self.ally == Some(side)
    }

    /// What the points are worth if the game ends like this, with `more` for everyone still playing.
    fn standing(&self, board: &Board, more: i32, ply: usize) -> i32 {
        let mine = Self::standing_of(self.root, board, more, ply);
        self.ally.map_or(mine, |ally| (mine + Self::standing_of(ally, board, more, ply)) / 2)
    }

    fn lms_outcome(&self, board: &Board, drawn: bool, ply: usize) -> i32 {
        let of = |side: usize| {
            if !board.lives(side) {
                ply as i32 - WON
            } else if drawn {
                0
            } else {
                WON - ply as i32
            }
        };
        let mine = of(self.root);
        self.ally.map_or(mine, |ally| (mine + of(ally)) / 2)
    }

    fn standing_of(side: usize, board: &Board, more: i32, ply: usize) -> i32 {
        let points = |side: usize| board.points[side] + if board.lives(side) { more } else { 0 };
        let mine = points(side);
        let halves: usize = (0..4).filter(|s| *s != side).map(|s| match mine.cmp(&points(s)) {
            std::cmp::Ordering::Greater => 2,
            std::cmp::Ordering::Equal => 1,
            std::cmp::Ordering::Less => 0,
        }).sum();
        match halves {
            6 => WON - ply as i32,
            0 => ply as i32 - WON,
            n => STANDINGS[n],
        }
    }

    /// The value if the game is over, or as good as over.
    fn ended(&self, board: &Board, ply: usize) -> Option<i32> {
        if self.mode == Mode::LastManStanding {
            if board.living() <= 1 {
                return Some(self.lms_outcome(board, false, ply));
            }
            if board.bare() {
                return Some(self.lms_outcome(board, true, ply));
            }
            if !board.lives(self.root) && self.ally.is_none_or(|a| !board.lives(a)) {
                return Some(ply as i32 - WON);
            }
            return None;
        }
        if board.living() <= 1 {
            return Some(self.standing(board, 0, ply));
        }
        if board.bare() {
            return Some(self.standing(board, DRAW, ply));
        }
        if board.living() == 2 {
            // Whoever is this far ahead can claim the win.
            let best = (0..4).max_by_key(|s| board.points[*s])?;
            let other = (0..4).find(|s| *s != best && board.lives(*s))?;
            let after = board.points[other] + KING;
            let clear = board.points[best] > after && (0..4).all(|s| s == best || board.points[s] < board.points[best]);
            if board.lives(best) && clear {
                let mut end = board.clone();
                end.points[other] = after;
                return Some(self.standing(&end, 0, ply + 1));
            }
        }
        None
    }

    fn rate(&self, board: &Board, mv: Step, known: Step, ply: usize) -> i32 {
        if mv == known {
            return 1 << 30;
        }
        let man = board.men[mv.from as usize];
        let victim = board.victim(mv);
        if victim != EMPTY {
            let (gain, risk) = (WORTH[kind_of(victim) as usize], WORTH[kind_of(man) as usize]);
            let hurts = i32::from(!self.ours(board.turn) && self.ours(side_of(victim)));
            let bad = risk > gain && board.attacked(mv.to, board.alive & !(1 << board.turn));
            return if bad { -(1 << 20) } else { 1 << 24 } + (gain * 32 - risk) + hurts * 160;
        }
        if self.killers[ply].contains(&mv) {
            return 1 << 22;
        }
        self.history[place(man, mv)]
    }

    /// Counts a position. `true` if it is time to stop.
    fn count(&mut self) -> bool {
        self.nodes += 1;
        if self.nodes.is_multiple_of(1024) {
            self.stopped |= self.stop.iter().any(|s| s.load(Ordering::Relaxed)) || Instant::now() >= self.end;
        }
        self.stopped
    }

    /// The value of a position for the one it thinks for, between `alpha` and `beta` if it is there.
    fn node(&mut self, mut board: Board, mut depth: i32, mut alpha: i32, mut beta: i32, ply: usize) -> i32 {
        if self.count() {
            return 0;
        }
        loop {
            if let Some(value) = self.ended(&board, ply) {
                return value;
            }
            // Whoever can repeat a position once can do it again.
            if self.path.iter().rev().take(64).any(|k| *k == board.key) {
                return match self.mode {
                    Mode::Points => self.standing(&board, DRAW, ply),
                    Mode::LastManStanding => self.lms_outcome(&board, true, ply),
                };
            }
            if ply >= PLIES - 1 {
                return self.judge(&board, ply);
            }
            let check = board.in_check(board.turn);
            if depth <= 0 {
                if !check {
                    return if self.engine.style.quiesce { self.captures(&board, alpha, beta, ply, CAPTURES) } else { self.judge(&board, ply) };
                }
                depth = 1;
            }
            let mine = self.ours(board.turn);
            let key = self.key(&board);
            let known = self.engine.look(key);
            if let Some(entry) = known.filter(|e| e.depth >= depth) {
                match entry.bound {
                    Bound::Exact => return entry.value,
                    Bound::AtLeast if entry.value >= beta => return entry.value,
                    Bound::AtMost if entry.value <= alpha => return entry.value,
                    _ => {}
                }
            }
            let style = self.engine.style;
            if style.margin > 0 && depth <= 4 && !check && beta - alpha == 1 {
                let value = self.judge(&board, ply);
                let margin = style.margin * depth;
                if mine && value - margin >= beta || !mine && value + margin <= alpha {
                    return value;
                }
            }

            let mut moves = Vec::with_capacity(96);
            board.moves(false, &mut moves);
            let first = known.map_or(Step::NONE, |e| e.mv);
            let mut rated: Vec<_> = moves.iter().map(|mv| (self.rate(&board, *mv, first, ply), *mv)).collect();
            let (low, high) = (alpha, beta);
            let mut best = if mine { -INFINITE } else { INFINITE };
            let mut chosen = Step::NONE;
            let (mut made, mut quiets) = (0, 0);
            self.path.push(board.key);
            for n in 0..rated.len() {
                // Often one of the first is enough, so they are sorted only as far as needed.
                let top = (n..rated.len()).max_by_key(|k| rated[*k].0).unwrap_or(n);
                rated.swap(n, top);
                let mv = rated[n].1;
                let quiet = board.victim(mv) == EMPTY;
                if quiet && made > 0 && !check {
                    let few = depth <= 3 && quiets >= style.quiets + depth * depth;
                    if few || !mine && quiets as usize >= style.narrow {
                        continue;
                    }
                }
                let mut next = board.clone();
                let Some(changes) = next.make(mv) else { continue };
                self.enter(ply + 1, changes);
                quiets += i32::from(quiet);
                made += 1;
                let (null, full) = if mine { ((alpha, alpha + 1), (alpha, beta)) } else { ((beta - 1, beta), (alpha, beta)) };
                let better = |value: i32, (alpha, beta): (i32, i32)| if mine { value > alpha } else { value < beta };
                let mut value = 0;
                let mut open = made == 1;
                if !open {
                    let mut less = 0;
                    if depth >= 3 && made > 3 && quiet && !check {
                        less = (style.reduce * (1 + i32::from(made > 12) + i32::from(depth > 6)) / 100).min(depth - 2);
                    }
                    value = self.node(next.clone(), depth - 1 - less, null.0, null.1, ply + 1);
                    if less > 0 && better(value, null) {
                        value = self.node(next.clone(), depth - 1, null.0, null.1, ply + 1);
                    }
                    open = better(value, null) && full != null;
                }
                if open {
                    value = self.node(next, depth - 1, full.0, full.1, ply + 1);
                }
                if self.stopped {
                    self.path.pop();
                    return 0;
                }
                if mine && value > best || !mine && value < best {
                    (best, chosen) = (value, mv);
                }
                if mine {
                    alpha = alpha.max(value);
                } else {
                    beta = beta.min(value);
                }
                if alpha >= beta {
                    if quiet {
                        self.praise(&board, mv, &rated[..n], depth, ply);
                    }
                    break;
                }
            }
            self.path.pop();
            if made == 0 {
                // It is out, and the next one goes on from here.
                board.strand();
                (alpha, beta) = (low, high);
                continue;
            }
            let bound = if best >= high {
                Bound::AtLeast
            } else if best <= low {
                Bound::AtMost
            } else {
                Bound::Exact
            };
            self.engine.store(key, Entry { mv: chosen, value: best, depth, bound });
            return best;
        }
    }

    /// Remembers a quiet move that settled a position, and that the ones before it didn't.
    fn praise(&mut self, board: &Board, mv: Step, before: &[(i32, Step)], depth: i32, ply: usize) {
        if self.killers[ply][0] != mv {
            self.killers[ply] = [mv, self.killers[ply][0]];
        }
        let bonus = (depth * depth * 16).min(1200);
        let mut change = |mv: Step, by: i32| {
            let old = &mut self.history[place(board.men[mv.from as usize], mv)];
            *old += by - *old * by.abs() / 16_384;
        };
        change(mv, bonus);
        for (_, other) in before.iter().filter(|(_, m)| board.victim(*m) == EMPTY) {
            change(*other, -bonus);
        }
    }

    /// The table is shared by games for all four players and both modes; in points mode what is ahead depends on points.
    fn key(&self, board: &Board) -> u64 {
        let base = ((self.mode as usize * 20 + self.ally.map_or(0, |a| a + 1) * 4 + self.root) as u64 + 1)
            .wrapping_mul(0x9e37_79b9_7f4a_7c15)
            .rotate_left(29);
        match self.mode {
            Mode::Points => {
                let points = board.points.iter().fold(base, |k, p| (k ^ *p as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15).rotate_left(29));
                board.key ^ points
            }
            Mode::LastManStanding => board.key ^ base,
        }
    }

    /// Only captures, until it is quiet. Any of the others may be the one who takes something from the one it
    /// thinks for, and everybody may also leave it at that.
    fn captures(&mut self, board: &Board, mut alpha: i32, mut beta: i32, ply: usize, left: usize) -> i32 {
        if self.count() {
            return 0;
        }
        if let Some(value) = self.ended(board, ply) {
            return value;
        }
        let mut best = self.judge(board, ply);
        let mine = self.ours(board.turn);
        // Once it is out, nobody can take anything from it.
        if left == 0 || !board.lives(self.root) || ply >= PLIES - 1 || mine && best >= beta || !mine && best <= alpha {
            return best;
        }
        if mine { alpha = alpha.max(best) } else { beta = beta.min(best) }
        let mut board = board.clone();
        let mut moves = Vec::with_capacity(16);
        loop {
            moves.clear();
            board.moves(true, &mut moves);
            let mut rated: Vec<_> = moves
                .iter()
                .filter(|mv| mine || self.ours(side_of(board.victim(**mv))))
                .map(|mv| (self.rate(&board, *mv, Step::NONE, PLIES), *mv))
                // Not a big piece for a small one that is guarded.
                .filter(|(rating, _)| *rating > 0)
                .collect();
            rated.sort_unstable_by_key(|(rating, _)| -rating);
            for (_, mv) in rated {
                let mut next = board.clone();
                let Some(changes) = next.make(mv) else { continue };
                self.enter(ply + 1, changes);
                let value = self.captures(&next, alpha, beta, ply + 1, left - 1);
                if mine {
                    best = best.max(value);
                    alpha = alpha.max(value);
                } else {
                    best = best.min(value);
                    beta = beta.min(value);
                }
                if alpha >= beta {
                    return best;
                }
            }
            if mine || !board.skip() || self.ours(board.turn) {
                return best;
            }
        }
    }
}

fn place(man: u8, mv: Step) -> usize {
    (side_of(man) * 8 + kind_of(man) as usize) * 256 + mv.to as usize
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::quad::tests::position;
    use crate::quad::Side;

    fn think(game: &Game, millis: u64) -> Thought {
        Engine::new(2, 16).think(game, None, Duration::from_millis(millis), &AtomicBool::new(false), |_| {}).unwrap()
    }

    #[test]
    fn takes_what_hangs_and_mates() {
        let game = Game::from_position(position(Side::Red, "RKh1 RRd5 RPd2 RPe2 BKa7 BPb7 BPb6 YKg14 YQd12 YPg13 GKn8 GPm8 GPm7"));
        assert_eq!(think(&game, 300).mv.unwrap().to_string(), "d5d12");
        let game = Game::from_position(position(Side::Red, "RKh1 RRn5 RRm6 BKa4 YKg14 YPf13 YPg13 YPh13"));
        let mut after = game.clone();
        after.play(&think(&game, 500).mv.unwrap().to_string()).unwrap();
        assert!(!after.position().alive(Side::Blue), "{}", after.played()[0].shown);
    }

    #[test]
    fn spares_its_ally() {
        // Blue's queen hangs.
        let game = Game::from_position(position(Side::Red, "RKh1 RRd5 RPd2 RPe2 BKa7 BQa5 BPb7 YKg14 YRd12 YPg13 GKn8 GPm8 GPm7"));
        let play = |ally| {
            let thought = Engine::new(1, 16).think(&game, ally, Duration::from_millis(300), &AtomicBool::new(false), |_| {});
            thought.unwrap().mv.unwrap().to_string()
        };
        assert_eq!(play(None), "d5a5");
        assert_ne!(play(Some(Side::Blue)), "d5a5");
    }

    #[test]
    fn claims_a_win_and_never_gives_up_otherwise() {
        let mut start = position(Side::Red, "RKh1 RPd2 BKa7 BPb5");
        start.points = [21, 0, 0, 0];
        assert!(think(&Game::from_position(start.clone()), 50).mv.is_none());
        // In last man standing, resigning never claims a win.
        assert!(think(&Game::from_position_with_mode(start.clone(), Mode::LastManStanding), 50).mv.is_some());
        start.points = [20, 0, 0, 0];
        assert!(think(&Game::from_position(start), 50).mv.is_some());
    }

    #[test]
    fn stops_when_told_to_and_plays_whole_games() {
        let started = Instant::now();
        let stop = AtomicBool::new(true);
        assert!(Engine::new(4, 16).think(&Game::default(), None, Duration::from_secs(60), &stop, |_| {}).unwrap().mv.is_some());
        assert!(started.elapsed() < Duration::from_secs(20));

        let engine = Engine::new(1, 16);
        let mut game = Game::default();
        while game.end().is_none() && game.played().len() < 300 {
            let thought = engine.think(&game, None, Duration::from_millis(5), &AtomicBool::new(false), |_| {}).unwrap();
            game.play(&thought.mv.map_or("resign".into(), |m| m.to_string())).unwrap();
        }
        let points: i32 = Side::ALL.into_iter().map(|s| game.score(s)).sum();
        assert!(points > 20, "{points}");
    }
}
