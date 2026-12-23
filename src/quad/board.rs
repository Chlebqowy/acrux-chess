//! The board as the engine searches it: the rules of [`Position`] once more, but built for speed. The tests
//! play both side by side.

use super::{CROWN, KING, KING_FILE, LEAPS, Position, ROOK_FILES, SIZE, SLANTED, STRAIGHT, Side, Square};
use crate::game::Piece;
use std::sync::LazyLock;

/// Squares are `16 * row + column`, so that a step over the edge always lands on [`WALL`].
pub type At = u8;
pub const EMPTY: u8 = 0;
const WALL: u8 = 0x80;
const MAN: u8 = 0x40;

pub const PAWN: u8 = 0;
pub const KNIGHT: u8 = 1;
pub const BISHOP: u8 = 2;
pub const ROOK: u8 = 3;
pub const QUEEN: u8 = 4;
pub const KING_: u8 = 5;
pub const CROWNED: u8 = 6;

/// What taking each of them is worth.
pub const POINTS: [i32; 7] = [1, 3, 5, 5, 9, KING, 1];

const NOWHERE: At = 0xff;

const fn way((x, y): (i8, i8)) -> i8 {
    y * 16 + x
}

const fn ways<const N: usize>(from: [(i8, i8); N]) -> [i8; N] {
    let mut out = [0; N];
    let mut n = 0;
    while n < N {
        out[n] = way(from[n]);
        n += 1;
    }
    out
}

const LEAP: [i8; 8] = ways(LEAPS);
const LINES: [i8; 4] = ways(STRAIGHT);
const DIAGONALS: [i8; 4] = ways(SLANTED);
const AROUND: [i8; 8] = [LINES[0], LINES[1], LINES[2], LINES[3], DIAGONALS[0], DIAGONALS[1], DIAGONALS[2], DIAGONALS[3]];
/// Ahead and the two ways to take, for each side.
const AHEAD: [i8; 4] = [16, 1, -16, -1];
const TAKES: [[i8; 2]; 4] = [[15, 17], [-15, 17], [-17, -15], [-17, 15]];

pub fn at(square: Square) -> At {
    square.y() as u8 * 16 + square.x() as u8
}

pub fn square(at: At) -> Option<Square> {
    Square::new((at % 16) as i8, (at / 16) as i8)
}

fn step(from: At, way: i8) -> At {
    from.wrapping_add_signed(way)
}

pub fn side_of(man: u8) -> usize {
    (man >> 3 & 3) as usize
}

pub fn kind_of(man: u8) -> u8 {
    man & 7
}

fn man(side: usize, kind: u8) -> u8 {
    MAN | (side as u8) << 3 | kind
}

struct Tables {
    walls: [u8; 256],
    /// The row of a square as each side counts it.
    rows: [[u8; 256]; 4],
    /// Home squares of each side by its own columns.
    home: [[At; SIZE as usize]; 4],
    men: [[u64; 256]; 64],
    turn: [u64; 4],
    alive: [u64; 16],
    bounty: [u64; 16],
    castling: [u64; 256],
    skipped: [[u64; 256]; 4],
}

fn random(seed: &mut u64) -> u64 {
    *seed = seed.wrapping_add(0x9e37_79b9_7f4a_7c15);
    let mut z = *seed;
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

static TABLES: LazyLock<Box<Tables>> = LazyLock::new(|| {
    let mut seed = 14;
    let mut next = || random(&mut seed);
    let mut tables = Box::new(Tables {
        walls: [WALL; 256],
        rows: [[0xff; 256]; 4],
        home: [[NOWHERE; SIZE as usize]; 4],
        men: std::array::from_fn(|_| std::array::from_fn(|_| next())),
        turn: std::array::from_fn(|_| next()),
        alive: std::array::from_fn(|_| next()),
        bounty: std::array::from_fn(|_| next()),
        castling: std::array::from_fn(|_| next()),
        skipped: std::array::from_fn(|_| std::array::from_fn(|_| next())),
    });
    for s in Square::all() {
        tables.walls[at(s) as usize] = EMPTY;
        for side in Side::ALL {
            let (file, rank) = side.sees(s);
            tables.rows[side as usize][at(s) as usize] = rank as u8;
            if rank == 0 {
                tables.home[side as usize][file as usize] = at(s);
            }
        }
    }
    tables
});

/// A move, from and to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Step {
    pub from: At,
    pub to: At,
}

impl Step {
    pub const NONE: Self = Self { from: 0, to: 0 };

    pub fn code(self) -> u16 {
        u16::from(self.from) << 8 | u16::from(self.to)
    }

    pub fn from_code(code: u16) -> Self {
        Self { from: (code >> 8) as u8, to: code as u8 }
    }
}

/// A piece that came to or left a square, for the net.
#[derive(Debug, Clone, Copy, Default)]
pub struct Change {
    pub man: u8,
    pub at: At,
    pub came: bool,
}

/// All changes of one move: at most a king and a rook, or a pawn, a queen and what was taken.
#[derive(Debug, Clone, Copy, Default)]
pub struct Changes {
    list: [Change; 4],
    count: u8,
}

impl Changes {
    fn push(&mut self, man: u8, at: At, came: bool) {
        self.list[self.count as usize] = Change { man, at, came };
        self.count += 1;
    }

    pub fn iter(&self) -> impl Iterator<Item = Change> + '_ {
        self.list[..self.count as usize].iter().copied()
    }
}

/// Where the men of one side are, one bit for each square.
#[derive(Clone, Copy, Default)]
struct Places([u64; 4]);

impl Places {
    fn flip(&mut self, at: At) {
        self.0[at as usize / 64] ^= 1 << (at % 64);
    }

    fn iter(self) -> impl Iterator<Item = At> {
        self.0.into_iter().enumerate().flat_map(|(n, mut word)| {
            std::iter::from_fn(move || {
                let bit = (word != 0).then(|| word.trailing_zeros() as u8)?;
                word &= word - 1;
                Some(n as u8 * 64 + bit)
            })
        })
    }
}

#[derive(Clone)]
pub struct Board {
    pub men: [u8; 256],
    places: [Places; 4],
    kings: [At; 4],
    pub turn: usize,
    pub alive: u8,
    bounty: u8,
    /// Two bits for each side, right and left.
    castling: u8,
    skipped: [(At, At); 4],
    pub points: [i32; 4],
    /// Everything but the points.
    pub key: u64,
}

impl From<&Position> for Board {
    fn from(position: &Position) -> Self {
        let mut board = Self {
            men: TABLES.walls,
            places: Default::default(),
            kings: [NOWHERE; 4],
            turn: position.turn as usize,
            alive: 0,
            bounty: 0,
            castling: 0,
            skipped: [(NOWHERE, NOWHERE); 4],
            points: position.points,
            key: 0,
        };
        let mut none = Changes::default();
        for (s, m) in position.men() {
            let kind = match m.piece {
                Piece::Pawn => PAWN,
                Piece::Knight => KNIGHT,
                Piece::Bishop => BISHOP,
                Piece::Rook => ROOK,
                Piece::Queen if m.crowned => CROWNED,
                Piece::Queen => QUEEN,
                Piece::King => KING_,
                Piece::Fairy(_) => continue,
            };
            none.count = 0;
            board.place(man(m.side as usize, kind), at(s), &mut none);
        }
        for side in 0..4 {
            board.alive |= u8::from(position.alive[side]) << side;
            board.bounty |= u8::from(position.bounty[side]) << side;
            for (n, right) in position.castling[side].iter().enumerate() {
                board.castling |= u8::from(*right) << (2 * side + n);
            }
            if let Some((over, pawn)) = position.skipped[side] {
                board.skipped[side] = (at(over), at(pawn));
                board.key ^= TABLES.skipped[side][at(over) as usize];
            }
        }
        board.key ^= TABLES.turn[board.turn]
            ^ TABLES.alive[board.alive as usize]
            ^ TABLES.bounty[board.bounty as usize]
            ^ TABLES.castling[board.castling as usize];
        board
    }
}

impl Board {
    fn place(&mut self, man: u8, at: At, changes: &mut Changes) {
        self.men[at as usize] = man;
        self.places[side_of(man)].flip(at);
        self.key ^= TABLES.men[(man & 63) as usize][at as usize];
        if kind_of(man) == KING_ {
            self.kings[side_of(man)] = at;
        }
        changes.push(man, at, true);
    }

    fn lift(&mut self, at: At, changes: &mut Changes) -> u8 {
        let man = std::mem::replace(&mut self.men[at as usize], EMPTY);
        self.places[side_of(man)].flip(at);
        self.key ^= TABLES.men[(man & 63) as usize][at as usize];
        if kind_of(man) == KING_ {
            self.kings[side_of(man)] = NOWHERE;
        }
        changes.push(man, at, false);
        man
    }

    pub fn lives(&self, side: usize) -> bool {
        self.alive >> side & 1 == 1
    }

    pub fn living(&self) -> u32 {
        self.alive.count_ones()
    }

    /// Whether anyone of `by`, a bit for each side, could take on this square.
    pub fn attacked(&self, square: At, by: u8) -> bool {
        let enemy = |man: u8| man & MAN != 0 && by >> side_of(man) & 1 == 1;
        for leap in LEAP {
            let man = self.men[step(square, leap) as usize];
            if kind_of(man) == KNIGHT && enemy(man) {
                return true;
            }
        }
        for (n, way) in AROUND.into_iter().enumerate() {
            let mut from = step(square, way);
            let first = self.men[from as usize];
            if first & MAN != 0 {
                let kind = kind_of(first);
                let hits = match kind {
                    QUEEN | CROWNED | KING_ => true,
                    ROOK => n < 4,
                    BISHOP => n >= 4,
                    PAWN => n >= 4 && TAKES[side_of(first)].contains(&-way),
                    _ => false,
                };
                if hits && enemy(first) {
                    return true;
                }
                continue;
            }
            while self.men[from as usize] == EMPTY {
                from = step(from, way);
            }
            let man = self.men[from as usize];
            let slider = if n < 4 { ROOK } else { BISHOP };
            if matches!(kind_of(man), QUEEN | CROWNED) | (kind_of(man) == slider) && enemy(man) {
                return true;
            }
        }
        false
    }

    pub fn in_check(&self, side: usize) -> bool {
        self.kings[side] != NOWHERE && self.attacked(self.kings[side], self.alive & !(1 << side))
    }

    /// The moves of the side to move, without a look at whether they leave its king in check.
    pub fn moves(&self, only_captures: bool, out: &mut Vec<Step>) {
        let side = self.turn;
        let mut add = |from: At, to: At| out.push(Step { from, to });
        for from in self.places[side].iter() {
            let kind = kind_of(self.men[from as usize]);
            // Free, or somebody else's. Only what is alive counts as a capture.
            let goes = |to: At| {
                let man = self.men[to as usize];
                if man == EMPTY { !only_captures } else { self.takes(man, only_captures) }
            };
            let (ways, far): (&[i8], bool) = match kind {
                PAWN => {
                    let one = step(from, AHEAD[side]);
                    if !only_captures && self.men[one as usize] == EMPTY {
                        add(from, one);
                        let two = step(one, AHEAD[side]);
                        if TABLES.rows[side][from as usize] == 1 && self.men[two as usize] == EMPTY {
                            add(from, two);
                        }
                    }
                    for way in TAKES[side] {
                        let to = step(from, way);
                        let man = self.men[to as usize];
                        if self.takes(man, only_captures) || man == EMPTY && self.passed(to).is_some() {
                            add(from, to);
                        }
                    }
                    continue;
                }
                KNIGHT => (&LEAP, false),
                BISHOP => (&DIAGONALS, true),
                ROOK => (&LINES, true),
                KING_ => (&AROUND, false),
                _ => (&AROUND, true),
            };
            for way in ways {
                let mut to = step(from, *way);
                loop {
                    if goes(to) {
                        add(from, to);
                    }
                    if !far || self.men[to as usize] != EMPTY {
                        break;
                    }
                    to = step(to, *way);
                }
            }
        }
        if !only_captures && self.castling >> (2 * side) & 3 != 0 && !self.in_check(side) {
            for (n, rook) in ROOK_FILES.into_iter().enumerate() {
                let home = &TABLES.home[side];
                let way = (rook - KING_FILE).signum();
                let between = KING_FILE.min(rook) + 1..KING_FILE.max(rook);
                if self.castling >> (2 * side + n) & 1 == 1
                    && between.into_iter().all(|f| self.men[home[f as usize] as usize] == EMPTY)
                    && !self.attacked(home[(KING_FILE + way) as usize], self.alive & !(1 << side))
                {
                    out.push(Step { from: home[KING_FILE as usize], to: home[(KING_FILE + 2 * way) as usize] });
                }
            }
        }
    }

    fn takes(&self, man: u8, living: bool) -> bool {
        man & MAN != 0 && side_of(man) != self.turn && (!living || self.lives(side_of(man)))
    }

    fn passed(&self, over: At) -> Option<At> {
        self.skipped.iter().enumerate().find(|(by, (o, _))| *o == over && *by != self.turn).map(|(_, (_, pawn))| *pawn)
    }

    /// What a move takes, if it is worth anything: the man, else [`EMPTY`].
    pub fn victim(&self, mv: Step) -> u8 {
        let man = self.men[mv.to as usize];
        if man != EMPTY {
            let worth = self.lives(side_of(man)) || kind_of(man) == KING_ && self.bounty >> side_of(man) & 1 == 1;
            return if worth { man } else { EMPTY };
        }
        let pawn = kind_of(self.men[mv.from as usize]) == PAWN;
        let aside = mv.to != step(mv.from, AHEAD[self.turn]);
        self.passed(mv.to).filter(|_| pawn && aside).map_or(EMPTY, |p| self.men[p as usize])
    }

    fn drop_skipped(&mut self, side: usize) {
        if self.skipped[side].0 != NOWHERE {
            self.key ^= TABLES.skipped[side][self.skipped[side].0 as usize];
            self.skipped[side] = (NOWHERE, NOWHERE);
        }
    }

    fn set_castling(&mut self, castling: u8) {
        self.key ^= TABLES.castling[self.castling as usize] ^ TABLES.castling[castling as usize];
        self.castling = castling;
    }

    /// Makes a move and passes the turn on, but takes nobody out who can't move: see [`Board::strand`].
    /// `None` if it leaves one's own king in check.
    pub fn make(&mut self, mv: Step) -> Option<Changes> {
        let side = self.turn;
        let mut changes = Changes::default();
        self.drop_skipped(side);
        let target = self.men[mv.to as usize];
        let mut taken = (target != EMPTY).then(|| self.lift(mv.to, &mut changes));
        let moved = self.lift(mv.from, &mut changes);
        let mut kind = kind_of(moved);
        let way = mv.to as i16 - mv.from as i16;
        if kind == PAWN {
            let ahead = i16::from(AHEAD[side]);
            if way == 2 * ahead {
                let over = step(mv.from, AHEAD[side]);
                self.skipped[side] = (over, mv.to);
                self.key ^= TABLES.skipped[side][over as usize];
            } else if way != ahead && taken.is_none()
                && let Some(pawn) = self.passed(mv.to)
            {
                taken = Some(self.lift(pawn, &mut changes));
            }
            if TABLES.rows[side][mv.to as usize] == CROWN as u8 {
                kind = CROWNED;
            }
        }
        self.place(man(side, kind), mv.to, &mut changes);
        if self.castling != 0 {
            let mut left = self.castling;
            if kind == KING_ {
                let home = &TABLES.home[side];
                for (n, rook) in ROOK_FILES.into_iter().enumerate() {
                    let way = (rook - KING_FILE).signum();
                    let castles = mv.from == home[KING_FILE as usize] && mv.to == home[(KING_FILE + 2 * way) as usize];
                    if castles && self.castling >> (2 * side + n) & 1 == 1 {
                        let rook = self.lift(home[rook as usize], &mut changes);
                        self.place(rook, home[(KING_FILE + way) as usize], &mut changes);
                    }
                }
                left &= !(3 << (2 * side));
            }
            for (owner, home) in TABLES.home.iter().enumerate() {
                for (n, rook) in ROOK_FILES.into_iter().enumerate() {
                    let corner = home[rook as usize];
                    if corner == mv.from || corner == mv.to {
                        left &= !(1 << (2 * owner + n));
                    }
                }
            }
            if left != self.castling {
                self.set_castling(left);
            }
        }
        if self.in_check(side) {
            return None;
        }
        if let Some(man) = taken {
            let owner = side_of(man);
            if self.lives(owner) {
                self.points[side] += POINTS[kind_of(man) as usize];
                if kind_of(man) == KING_ {
                    self.fall(owner);
                }
                if self.skipped[owner].1 == mv.to || self.skipped[owner].0 != NOWHERE && self.men[self.skipped[owner].1 as usize] == EMPTY {
                    self.drop_skipped(owner);
                }
            } else if kind_of(man) == KING_ && self.bounty >> owner & 1 == 1 {
                self.points[side] += KING;
                self.set_bounty(self.bounty & !(1 << owner));
            }
        }
        self.points[side] += self.fork(mv.to, kind, side);
        self.pass();
        Some(changes)
    }

    fn set_bounty(&mut self, bounty: u8) {
        self.key ^= TABLES.bounty[self.bounty as usize] ^ TABLES.bounty[bounty as usize];
        self.bounty = bounty;
    }

    fn fork(&self, from: At, kind: u8, side: usize) -> i32 {
        let hit = (0..4).filter(|s| *s != side && self.lives(*s) && self.kings[*s] != NOWHERE);
        let kings = hit.filter(|s| self.reaches(from, kind, side, self.kings[*s])).count();
        match (kings, matches!(kind, QUEEN | CROWNED)) {
            (2, true) => 1,
            (2, false) | (3, true) => 5,
            (3, false) => 20,
            _ => 0,
        }
    }

    /// Whether a piece on `from` attacks the square `to`.
    fn reaches(&self, from: At, kind: u8, side: usize, to: At) -> bool {
        let (x, y) = (to as i16 % 16 - from as i16 % 16, to as i16 / 16 - from as i16 / 16);
        let (straight, slanted) = (x == 0 || y == 0, x.abs() == y.abs());
        match kind {
            PAWN => TAKES[side].iter().any(|w| step(from, *w) == to),
            KNIGHT => x.abs() + y.abs() == 3 && x != 0 && y != 0,
            BISHOP if !slanted => false,
            ROOK if !straight => false,
            QUEEN | CROWNED if !straight && !slanted => false,
            // Two kings never stand side by side.
            KING_ => false,
            _ => {
                let way = way((x.signum() as i8, y.signum() as i8));
                let mut on = step(from, way);
                while on != to && self.men[on as usize] == EMPTY {
                    on = step(on, way);
                }
                on == to
            }
        }
    }

    /// `side` is out.
    fn fall(&mut self, side: usize) {
        self.key ^= TABLES.alive[self.alive as usize];
        self.alive &= !(1 << side);
        self.key ^= TABLES.alive[self.alive as usize];
        self.set_castling(self.castling & !(3 << (2 * side)));
        self.drop_skipped(side);
    }

    /// The one to move has no legal move: it is out, and somebody gets the points.
    pub fn strand(&mut self) {
        let side = self.turn;
        let king = self.kings[side];
        let checker = (1..4).rev().map(|n| (side + n) % 4).find(|s| king != NOWHERE && self.lives(*s) && self.attacked(king, 1 << s));
        self.points[checker.unwrap_or(side)] += KING;
        self.fall(side);
        self.pass();
    }

    fn pass(&mut self) {
        if self.living() <= 1 {
            // The last one gets what is left on the board.
            if self.bounty != 0 && self.living() == 1 {
                self.points[self.alive.trailing_zeros() as usize] += KING * self.bounty.count_ones() as i32;
                self.set_bounty(0);
            }
            if self.living() == 0 {
                return;
            }
        }
        self.key ^= TABLES.turn[self.turn];
        loop {
            self.turn = (self.turn + 1) % 4;
            if self.lives(self.turn) {
                break;
            }
        }
        self.key ^= TABLES.turn[self.turn];
    }

    /// Passes the turn on without a move, for a look at what the next one could take.
    pub fn skip(&mut self) -> bool {
        self.pass();
        self.living() > 1
    }

    /// Whether only kings are left to those still playing.
    pub fn bare(&self) -> bool {
        (0..4).filter(|s| self.lives(*s)).all(|s| self.places[s].0.iter().map(|w| w.count_ones()).sum::<u32>() <= 1)
    }

    pub fn all(&self) -> impl Iterator<Item = (u8, At)> + '_ {
        self.places.iter().flat_map(|p| p.iter()).map(|at| (self.men[at as usize], at))
    }
}

/// Whether both have come to the same.
#[cfg(test)]
pub fn same(board: &Board, position: &Position) -> bool {
    let other = Board::from(position);
    // After the end nobody's turn is left to compare.
    let turn = board.turn == other.turn || board.living() <= 1;
    turn && (board.living() <= 1 || board.key == other.key) && board.men == other.men && board.points == other.points && board.alive == other.alive
}
