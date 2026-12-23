//! Chess for four, everyone against everyone, on a 14 by 14 board without its corners. It shares the
//! pieces with the ordinary game, but neither the board nor the rules, so [`Game::play`] here is the only
//! way for a move to be made.
//!
//! Points decide: for what one takes, and for every king that is mated or taken. Whoever is out leaves
//! grey pieces behind, which stand in the way and are worth nothing.

use crate::game::Piece;
use std::fmt;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::str::FromStr;

mod board;
mod net;
pub mod prompt;
pub mod review;
pub mod search;
pub mod table;
#[cfg(test)]
mod tests;

pub const SIZE: i8 = 14;
/// How far the missing corners reach.
const CORNER: i8 = 3;
/// For a king, by mate or by taking it, and for being stalemated.
pub const KING: i32 = 20;
/// For everyone still in the game when it is drawn.
pub const DRAW: i32 = 10;
/// The row, counted from its owner's side, on which a pawn becomes a queen.
const CROWN: i8 = 7;
/// Each player's own columns of the king and the rooks, from its left.
const KING_FILE: i8 = 7;
const ROOK_FILES: [i8; 2] = [10, 3];

const STRAIGHT: [(i8, i8); 4] = [(1, 0), (0, 1), (-1, 0), (0, -1)];
const SLANTED: [(i8, i8); 4] = [(1, 1), (-1, 1), (-1, -1), (1, -1)];
const LEAPS: [(i8, i8); 8] = [(1, 2), (2, 1), (2, -1), (1, -2), (-1, -2), (-2, -1), (-2, 1), (-1, 2)];

/// In the order of their turns, clockwise from the bottom.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum Side {
    Red,
    Blue,
    Yellow,
    Green,
}

impl Side {
    pub const ALL: [Self; 4] = [Self::Red, Self::Blue, Self::Yellow, Self::Green];

    pub fn name(self) -> &'static str {
        ["Red", "Blue", "Yellow", "Green"][self as usize]
    }

    /// The one whose turn comes `turns` later.
    pub fn after(self, turns: usize) -> Self {
        Self::ALL[(self as usize + turns) % 4]
    }

    /// Where its pawns go.
    fn ahead(self) -> (i8, i8) {
        [(0, 1), (1, 0), (0, -1), (-1, 0)][self as usize]
    }

    /// Its own column and row of a square, both from 0, as it sees the board.
    pub fn sees(self, square: Square) -> (i8, i8) {
        let (x, y) = (square.x(), square.y());
        let end = SIZE - 1;
        [(x, y), (end - y, x), (end - x, end - y), (y, end - x)][self as usize]
    }

    /// The square that it sees there.
    pub fn at(self, file: i8, rank: i8) -> Option<Square> {
        let end = SIZE - 1;
        let (x, y) = [(file, rank), (rank, end - file), (end - file, end - rank), (end - rank, file)][self as usize];
        Square::new(x, y)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Square(u8);

impl Square {
    /// `None` beside the board, also in its corners.
    pub fn new(x: i8, y: i8) -> Option<Self> {
        let edge = |n: i8| !(CORNER..SIZE - CORNER).contains(&n);
        let inside = (0..SIZE).contains(&x) && (0..SIZE).contains(&y) && !(edge(x) && edge(y));
        inside.then(|| Self(y as u8 * SIZE as u8 + x as u8))
    }

    pub fn all() -> impl Iterator<Item = Self> {
        (0..SIZE).flat_map(|y| (0..SIZE).filter_map(move |x| Self::new(x, y)))
    }

    pub fn x(self) -> i8 {
        (self.0 % SIZE as u8) as i8
    }

    pub fn y(self) -> i8 {
        (self.0 / SIZE as u8) as i8
    }

    fn step(self, (x, y): (i8, i8)) -> Option<Self> {
        Self::new(self.x() + x, self.y() + y)
    }
}

impl fmt::Display for Square {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}{}", (b'a' + self.x() as u8) as char, self.y() + 1)
    }
}

impl FromStr for Square {
    type Err = ();

    fn from_str(text: &str) -> Result<Self, ()> {
        let file = text.bytes().next().filter(|b| (b'a'..b'a' + SIZE as u8).contains(b)).ok_or(())?;
        let rank = text.get(1..).ok_or(())?.parse::<i8>().ok().filter(|r| (1..=SIZE).contains(r)).ok_or(())?;
        Self::new((file - b'a') as i8, rank - 1).ok_or(())
    }
}

impl serde::Serialize for Square {
    fn serialize<S: serde::Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
        to.collect_str(self)
    }
}

impl<'de> serde::Deserialize<'de> for Square {
    fn deserialize<D: serde::Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        let text = <String as serde::Deserialize>::deserialize(from)?;
        text.parse().map_err(|()| serde::de::Error::custom("not a square"))
    }
}

/// Pawns always become queens, so there is nothing to choose.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Move {
    pub from: Square,
    pub to: Square,
}

impl fmt::Display for Move {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}{}", self.from, self.to)
    }
}

impl FromStr for Move {
    type Err = ();

    /// `d2d4`, also written `Nd1-e3` or `d2xe3`.
    fn from_str(text: &str) -> Result<Self, ()> {
        let text = text.trim_start_matches(|c: char| c.is_ascii_uppercase()).to_ascii_lowercase().replace(['-', 'x'], "");
        let second = text.char_indices().skip(1).find(|(_, c)| c.is_ascii_alphabetic()).ok_or(())?.0;
        Ok(Self { from: text[..second].parse()?, to: text[second..].parse()? })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Man {
    pub side: Side,
    pub piece: Piece,
    /// A queen that was a pawn, and is only worth as much.
    pub crowned: bool,
}

impl Man {
    /// Bishops reach further on this board than on the usual one.
    pub fn points(self) -> i32 {
        match self.piece {
            Piece::Queen if self.crowned => 1,
            Piece::Pawn => 1,
            Piece::Knight => 3,
            Piece::Bishop | Piece::Rook => 5,
            Piece::Queen => 9,
            Piece::King => KING,
            Piece::Fairy(_) => 0,
        }
    }
}

/// Why someone is out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fall {
    Mated { by: Side },
    /// Somebody else's move opened the way to the king, and the next one took it.
    Taken { by: Side },
    Stalemated,
    Resigned,
}

/// What a turn led to.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Effects {
    pub captured: Option<Man>,
    pub crowned: bool,
    /// Points for checking several kings at once.
    pub fork: i32,
    pub fell: Vec<(Side, Fall)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Position {
    men: [Option<Man>; (SIZE as usize) * (SIZE as usize)],
    turn: Side,
    alive: [bool; 4],
    points: [i32; 4],
    /// Whoever gave up leaves a king that is still worth its points.
    bounty: [bool; 4],
    /// Whether each may still castle with the rook on its right and on its left.
    castling: [[bool; 2]; 4],
    /// The square that a pawn of each side has just skipped, and where it is now. It stays until that side's
    /// next turn, so that all the others can take it.
    skipped: [Option<(Square, Square)>; 4],
    /// Turns since a pawn went on, something was taken or someone left.
    quiet: u16,
}

impl Default for Position {
    fn default() -> Self {
        use Piece::{Bishop, King, Knight, Pawn, Queen, Rook};
        let mut position = Self::empty(Side::Red);
        position.castling = [[true; 2]; 4];
        for side in Side::ALL {
            for (n, piece) in [Rook, Knight, Bishop, Queen, King, Bishop, Knight, Rook].into_iter().enumerate() {
                for (rank, piece) in [(0, piece), (1, Pawn)] {
                    if let Some(square) = side.at(CORNER + n as i8, rank) {
                        position.put(square, side, piece);
                    }
                }
            }
        }
        position
    }
}

impl Position {
    fn empty(turn: Side) -> Self {
        Self {
            men: [None; (SIZE as usize) * (SIZE as usize)],
            turn,
            alive: [true; 4],
            points: [0; 4],
            bounty: [false; 4],
            castling: [[false; 2]; 4],
            skipped: [None; 4],
            quiet: 0,
        }
    }

    fn put(&mut self, square: Square, side: Side, piece: Piece) {
        self.men[square.0 as usize] = Some(Man { side, piece, crowned: false });
    }

    pub fn on(&self, square: Square) -> Option<Man> {
        self.men[square.0 as usize]
    }

    pub fn turn(&self) -> Side {
        self.turn
    }

    /// Gives the turn to whoever has the piece on this square, to see where it could go.
    pub fn look_as(&mut self, from: Square) {
        if let Some(man) = self.on(from) {
            self.turn = man.side;
        }
    }

    pub fn alive(&self, side: Side) -> bool {
        self.alive[side as usize]
    }

    pub fn points(&self, side: Side) -> i32 {
        self.points[side as usize]
    }

    pub fn men(&self) -> impl Iterator<Item = (Square, Man)> {
        Square::all().filter_map(|s| Some((s, self.on(s)?)))
    }

    fn living(&self) -> usize {
        self.alive.iter().filter(|a| **a).count()
    }

    pub fn king(&self, side: Side) -> Option<Square> {
        let king = |m: &Option<Man>| m.is_some_and(|m| m.side == side && m.piece == Piece::King);
        self.men.iter().position(king).map(|n| Square(n as u8))
    }

    /// The sides, other than `side` and those who are out, that could take on this square. Stops at the
    /// first one that `is` agrees with.
    fn attacker(&self, square: Square, side: Side, is: impl Fn(Side) -> bool) -> Option<Side> {
        let enemy = |man: Man| man.side != side && self.alive(man.side) && is(man.side);
        for leap in LEAPS {
            if let Some(man) = square.step(leap).and_then(|s| self.on(s))
                && man.piece == Piece::Knight
                && enemy(man)
            {
                return Some(man.side);
            }
        }
        for (ways, slider) in [(STRAIGHT, Piece::Rook), (SLANTED, Piece::Bishop)] {
            for way in ways {
                let mut at = square.step(way);
                let mut near = true;
                while let Some(s) = at {
                    if let Some(man) = self.on(s) {
                        let ahead = man.side.ahead();
                        // Its step here goes one ahead and one aside.
                        let pawn = slider == Piece::Bishop && ahead.0 * -way.0 + ahead.1 * -way.1 == 1;
                        let reaches = man.piece == slider
                            || man.piece == Piece::Queen
                            || near && (man.piece == Piece::King || man.piece == Piece::Pawn && pawn);
                        if reaches && enemy(man) {
                            return Some(man.side);
                        }
                        break;
                    }
                    near = false;
                    at = s.step(way);
                }
            }
        }
        None
    }

    /// Whether the king of `side` could be taken.
    pub fn in_check(&self, side: Side) -> bool {
        self.alive(side) && self.king(side).is_some_and(|k| self.attacker(k, side, |_| true).is_some())
    }

    /// Who gives check to `side`: of several, the one who moved last.
    fn checker(&self, side: Side) -> Option<Side> {
        let king = self.king(side)?;
        (1..4).rev().find_map(|n| self.attacker(king, side, |s| s == side.after(n)))
    }

    /// Where the piece on `from` could go if its own king didn't matter.
    fn reach(&self, from: Square, mut to: impl FnMut(Square)) {
        let Some(man) = self.on(from) else { return };
        let free = |s: Square| self.on(s).is_none_or(|m| m.side != man.side);
        let (ways, far): (&[&[(i8, i8)]], bool) = match man.piece {
            Piece::Knight => (&[&LEAPS], false),
            Piece::Bishop => (&[&SLANTED], true),
            Piece::Rook => (&[&STRAIGHT], true),
            Piece::Queen => (&[&STRAIGHT, &SLANTED], true),
            Piece::King => (&[&STRAIGHT, &SLANTED], false),
            Piece::Pawn => {
                let ahead = man.side.ahead();
                if let Some(one) = from.step(ahead).filter(|s| self.on(*s).is_none()) {
                    to(one);
                    if man.side.sees(from).1 == 1
                        && let Some(two) = one.step(ahead).filter(|s| self.on(*s).is_none())
                    {
                        to(two);
                    }
                }
                for aside in [-1, 1] {
                    let way = (ahead.0 + ahead.1 * aside, ahead.1 + ahead.0 * aside);
                    if let Some(s) = from.step(way)
                        && free(s)
                        && (self.on(s).is_some() || self.passed(s, man.side).is_some())
                    {
                        to(s);
                    }
                }
                return;
            }
            Piece::Fairy(_) => return,
        };
        for way in ways.iter().flat_map(|w| w.iter()) {
            let mut at = from.step(*way);
            while let Some(s) = at {
                if free(s) {
                    to(s);
                }
                if !far || self.on(s).is_some() {
                    break;
                }
                at = s.step(*way);
            }
        }
    }

    /// The pawn that `side` takes by going to this empty square.
    fn passed(&self, square: Square, side: Side) -> Option<Square> {
        let skipped = self.skipped.iter().zip(Side::ALL).filter(|(_, by)| *by != side);
        skipped.filter_map(|(s, _)| *s).find(|(over, _)| *over == square).map(|(_, pawn)| pawn)
    }

    fn castles(&self, mut to: impl FnMut(Square)) {
        let side = self.turn;
        let rights = self.castling[side as usize];
        if rights == [false; 2] || self.in_check(side) {
            return;
        }
        for (right, rook) in rights.into_iter().zip(ROOK_FILES) {
            let way = (rook - KING_FILE).signum();
            let square = |file| side.at(file, 0);
            let between = (KING_FILE.min(rook) + 1..KING_FILE.max(rook)).filter_map(square);
            if right
                && between.into_iter().all(|s| self.on(s).is_none())
                && square(KING_FILE + way).is_some_and(|s| self.attacker(s, side, |_| true).is_none())
                && let Some(end) = square(KING_FILE + 2 * way)
            {
                to(end);
            }
        }
    }

    /// Stops as soon as `each` returns `false`.
    fn each_move(&self, mut each: impl FnMut(Move) -> bool) {
        let mut found = Vec::with_capacity(64);
        for n in 0..self.men.len() {
            if self.men[n].is_some_and(|m| m.side == self.turn) {
                let from = Square(n as u8);
                self.reach(from, |to| found.push(Move { from, to }));
            }
        }
        if let Some(from) = self.king(self.turn) {
            self.castles(|to| found.push(Move { from, to }));
        }
        for mv in found {
            let mut next = self.clone();
            next.shift(mv);
            if !next.in_check(self.turn) && !each(mv) {
                return;
            }
        }
    }

    /// The moves that don't leave one's own king where it can be taken.
    pub fn legal(&self) -> Vec<Move> {
        let mut out = Vec::new();
        self.each_move(|m| {
            out.push(m);
            true
        });
        out
    }

    fn can_move(&self) -> bool {
        let mut any = false;
        self.each_move(|_| {
            any = true;
            false
        });
        any
    }

    /// Moves the pieces, and nothing else. Returns what was taken and whether a pawn became a queen.
    fn shift(&mut self, mv: Move) -> (Option<Man>, bool) {
        let Some(mut man) = self.men[mv.from.0 as usize].take() else { return (None, false) };
        let side = man.side;
        let mut captured = self.men[mv.to.0 as usize].take();
        self.skipped[side as usize] = None;
        let ((start, _), (file, rank)) = (side.sees(mv.from), side.sees(mv.to));
        let mut crowned = false;
        match man.piece {
            Piece::Pawn => {
                let over = mv.from.step(side.ahead());
                if start != file && captured.is_none() {
                    captured = self.passed(mv.to, side).and_then(|pawn| self.men[pawn.0 as usize].take());
                } else if start == file && over.and_then(|o| o.step(side.ahead())) == Some(mv.to) {
                    self.skipped[side as usize] = over.map(|over| (over, mv.to));
                }
                if rank == CROWN {
                    (man.piece, man.crowned, crowned) = (Piece::Queen, true, true);
                }
            }
            Piece::King => {
                // Without the right to castle it is no castling, wherever that king goes.
                if (file - start).abs() == 2 && self.castling[side as usize][usize::from(file < start)] {
                    let rook = ROOK_FILES[usize::from(file < start)];
                    if let (Some(from), Some(to)) = (side.at(rook, 0), side.at((file + start) / 2, 0)) {
                        self.men[to.0 as usize] = self.men[from.0 as usize].take();
                    }
                }
                self.castling[side as usize] = [false; 2];
            }
            _ => {}
        }
        self.men[mv.to.0 as usize] = Some(man);
        // A rook that left or was taken, whoever stands there now.
        for owner in Side::ALL {
            for (right, file) in self.castling[owner as usize].iter_mut().zip(ROOK_FILES) {
                let corner = owner.at(file, 0);
                *right &= corner != Some(mv.from) && corner != Some(mv.to);
            }
        }
        // Nobody can take a pawn in passing that isn't there any more.
        for (skipped, owner) in self.skipped.iter_mut().zip(Side::ALL) {
            *skipped = skipped.filter(|(_, pawn)| self.men[pawn.0 as usize].is_some_and(|m| m.side == owner));
        }
        (captured, crowned)
    }

    /// Makes a move that is known to be legal, and passes the turn on.
    fn advance(&mut self, mv: Move) -> Effects {
        let mover = self.turn;
        let pawn = self.on(mv.from).is_some_and(|m| m.piece == Piece::Pawn);
        let (captured, crowned) = self.shift(mv);
        let mut effects = Effects { captured, crowned, ..Effects::default() };
        self.quiet = if pawn || captured.is_some() { 0 } else { self.quiet + 1 };
        if let Some(man) = captured.filter(|m| m.side != mover) {
            let king = man.piece == Piece::King;
            if self.alive(man.side) {
                self.points[mover as usize] += man.points();
                if king {
                    self.fall(man.side, Fall::Taken { by: mover }, &mut effects);
                }
            } else if king && std::mem::take(&mut self.bounty[man.side as usize]) {
                self.points[mover as usize] += KING;
            }
        }
        effects.fork = self.fork(mv.to);
        self.points[mover as usize] += effects.fork;
        self.pass(&mut effects);
        effects
    }

    /// What it is worth that the piece on `at` checks several kings. For a queen that is less of a feat.
    fn fork(&self, at: Square) -> i32 {
        let mut kings = 0;
        self.reach(at, |to| kings += i32::from(self.on(to).is_some_and(|m| m.piece == Piece::King && self.alive(m.side))));
        let queen = self.on(at).is_some_and(|m| m.piece == Piece::Queen);
        match (kings, queen) {
            (2, true) => 1,
            (2, false) | (3, true) => 5,
            (3, false) => 20,
            _ => 0,
        }
    }

    fn give_up(&mut self) -> Effects {
        let mut effects = Effects::default();
        self.bounty[self.turn as usize] = true;
        self.fall(self.turn, Fall::Resigned, &mut effects);
        self.pass(&mut effects);
        effects
    }

    fn fall(&mut self, side: Side, why: Fall, effects: &mut Effects) {
        self.alive[side as usize] = false;
        self.castling[side as usize] = [false; 2];
        self.skipped[side as usize] = None;
        self.quiet = 0;
        effects.fell.push((side, why));
    }

    /// Gives the turn to the next one who can move. Those who can't are out.
    fn pass(&mut self, effects: &mut Effects) {
        while self.living() > 1 {
            self.turn = self.turn.after(1);
            if !self.alive(self.turn) {
                continue;
            }
            if self.can_move() {
                return;
            }
            let side = self.turn;
            let why = match self.checker(side) {
                Some(by) => Fall::Mated { by },
                None => Fall::Stalemated,
            };
            let gains = if let Fall::Mated { by } = why { by } else { side };
            self.points[gains as usize] += KING;
            self.fall(side, why, effects);
        }
        // The last one gets the kings of those who gave up. So giving up is worth it only to someone who is
        // more than a king ahead, which is how a win is claimed.
        if let Some(last) = Side::ALL.into_iter().find(|s| self.alive(*s)) {
            let left = std::mem::take(&mut self.bounty).into_iter().filter(|b| *b).count();
            self.points[last as usize] += KING * left as i32;
        }
    }

    /// Whether the one to move would win by giving up.
    pub fn can_claim(&self) -> bool {
        let mut after = self.clone();
        after.give_up();
        let mine = after.points(self.turn);
        after.living() == 1 && Side::ALL.into_iter().all(|s| s == self.turn || after.points(s) < mine)
    }

    /// Chess.com's way to write a position. What a pawn has just skipped isn't in it.
    pub fn fen4(&self) -> String {
        let list = |of: &dyn Fn(Side) -> i32| Side::ALL.map(|s| of(s).to_string()).join(",");
        let castling = |way: usize| list(&|s| i32::from(self.castling[s as usize][way]));
        let rows = (0..SIZE).rev().map(|y| {
            let (mut row, mut empty) = (Vec::new(), 0);
            for x in 0..SIZE {
                match Square::new(x, y).and_then(|s| self.on(s)) {
                    Some(man) => {
                        if empty > 0 {
                            row.push(std::mem::take(&mut empty).to_string());
                        }
                        let dead = if self.alive(man.side) { "" } else { "d" };
                        row.push(format!("{dead}{}{}", man.side.name()[..1].to_lowercase(), man.piece.letter()));
                    }
                    None => empty += 1,
                }
            }
            if empty > 0 {
                row.push(empty.to_string());
            }
            row.join(",")
        });
        let rows: Vec<_> = rows.collect();
        let dead = list(&|s| i32::from(!self.alive(s)));
        let points = list(&|s| self.points(s));
        format!("{}-{dead}-{}-{}-{points}-{}-{}", &self.turn.name()[..1], castling(0), castling(1), self.quiet, rows.join("/"))
    }

    pub fn from_fen4(text: &str) -> Result<Self, String> {
        let wrong = |what: &str| format!("This isn't a FEN4 position: {what}");
        // Chess.com may add settings in braces before the board.
        let text: String = match (text.find('{'), text.rfind('}')) {
            (Some(a), Some(b)) if a < b => format!("{}{}", &text[..a], text[b + 1..].trim_start_matches('-')),
            _ => text.to_owned(),
        };
        let parts: Vec<&str> = text.trim().splitn(7, '-').map(str::trim).collect();
        let [turn, dead, short, long, points, quiet, board] = parts[..] else { return Err(wrong("it needs seven parts")) };
        let side = |c: Option<char>| Side::ALL.into_iter().find(|s| c.is_some_and(|c| s.name().starts_with(c.to_ascii_uppercase())));
        let four = |text: &str| -> Result<[i32; 4], String> {
            let numbers: Vec<i32> = text.split(',').filter_map(|n| n.trim().parse().ok().filter(|n| (0..10_000).contains(n))).collect();
            numbers.try_into().map_err(|_| wrong("four numbers belong here, one for each side"))
        };
        let mut out = Self::empty(side(turn.chars().next()).ok_or_else(|| wrong("whose turn is it?"))?);
        let (dead, short, long) = (four(dead)?, four(short)?, four(long)?);
        out.points = four(points)?;
        out.alive = dead.map(|d| d == 0);
        out.quiet = quiet.parse().map_err(|_| wrong("the move counter isn't a number"))?;
        let rows: Vec<&str> = board.split('/').collect();
        if rows.len() != SIZE as usize {
            return Err(wrong("the board needs 14 rows"));
        }
        for (row, y) in rows.iter().zip((0..SIZE).rev()) {
            let mut x: usize = 0;
            for cell in row.split(',').map(str::trim) {
                if let Ok(empty) = cell.parse::<usize>() {
                    x = x.saturating_add(empty);
                    continue;
                }
                if cell != "x" {
                    let mut letters = cell.strip_prefix('d').unwrap_or(cell).chars();
                    let owner = side(letters.next());
                    let piece = letters.next().and_then(|c| {
                        use Piece::{Bishop, King, Knight, Pawn, Queen, Rook};
                        [Pawn, Knight, Bishop, Rook, Queen, King].into_iter().find(|p| p.letter().to_string() == c.to_string())
                    });
                    let square = i8::try_from(x).ok().and_then(|x| Square::new(x, y));
                    let (Some(owner), Some(piece), Some(square), None) = (owner, piece, square, letters.next()) else {
                        return Err(wrong(&format!("what is {cell}?")));
                    };
                    if piece == Piece::King && out.king(owner).is_some() {
                        return Err(wrong(&format!("{} has two kings", owner.name())));
                    }
                    if out.men().filter(|(_, m)| m.side == owner).count() == 16 {
                        return Err(wrong(&format!("{} has more than sixteen pieces", owner.name())));
                    }
                    out.put(square, owner, piece);
                }
                x = x.saturating_add(1);
            }
            if x != SIZE as usize {
                return Err(wrong(&format!("row {} doesn't have 14 squares", y + 1)));
            }
        }
        for side in Side::ALL {
            if out.alive(side) && out.king(side).is_none() {
                return Err(wrong(&format!("{} has no king", side.name())));
            }
            let home = |file: i8, piece| side.at(file, 0).and_then(|s| out.on(s)).is_some_and(|m| m.side == side && m.piece == piece);
            let king = home(KING_FILE, Piece::King);
            let rights = [(short, ROOK_FILES[0]), (long, ROOK_FILES[1])].map(|(right, rook)| right[side as usize] != 0 && king && home(rook, Piece::Rook));
            out.castling[side as usize] = rights;
        }
        if out.living() < 2 || !out.alive(out.turn) || !out.can_move() {
            return Err("Nobody can play from this position".into());
        }
        Ok(out)
    }

    fn only_kings(&self) -> bool {
        self.men.iter().flatten().all(|m| m.piece == Piece::King || !self.alive(m.side))
    }

    /// The same for positions that count as repeated.
    fn key(&self) -> u64 {
        let mut hasher = DefaultHasher::new();
        (&self.men[..], self.turn, self.alive, self.bounty, self.castling, self.skipped).hash(&mut hasher);
        hasher.finish()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum End {
    /// Only one is left.
    Last,
    Threefold,
    /// Fifty turns of everyone still playing.
    FiftyMoves,
    OnlyKings,
}

impl End {
    pub fn text(self) -> &'static str {
        match self {
            Self::Last => "Only one player is left",
            Self::Threefold => "Threefold repetition",
            Self::FiftyMoves => "Fifty moves without progress",
            Self::OnlyKings => "Only kings are left",
        }
    }
}

#[derive(Debug, Clone)]
pub struct Played {
    pub by: Side,
    /// `None` if it was a resignation.
    pub mv: Option<Move>,
    /// `Nd1-e3`, `d2xe3`, `O-O`; with `+` if it left anyone in check and `#` if it put someone out.
    pub shown: String,
    pub effects: Effects,
    /// `false` only in games whose moves aren't checked.
    pub legal: bool,
}

/// How a four-player game is won.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum Mode {
    /// Free-for-all by points (chess.com FFA).
    #[default]
    Points,
    /// Last player standing wins.
    LastManStanding,
}

#[derive(Debug, Clone)]
pub struct Game {
    /// The start and the position after every turn.
    positions: Vec<Position>,
    played: Vec<Played>,
    end: Option<End>,
    mode: Mode,
}

impl Default for Game {
    fn default() -> Self {
        Self::from_position(Position::default())
    }
}

impl Game {
    pub fn with_mode(mode: Mode) -> Self {
        Self::from_position_with_mode(Position::default(), mode)
    }

    fn from_position(position: Position) -> Self {
        Self::from_position_with_mode(position, Mode::Points)
    }

    pub(crate) fn from_position_with_mode(position: Position, mode: Mode) -> Self {
        Self { positions: vec![position], played: Vec::new(), end: None, mode }
    }

    pub fn from_fen4(text: &str) -> Result<Self, String> {
        Position::from_fen4(text).map(Self::from_position)
    }

    pub fn from_fen4_with_mode(text: &str, mode: Mode) -> Result<Self, String> {
        Position::from_fen4(text).map(|p| Self::from_position_with_mode(p, mode))
    }

    pub fn mode(&self) -> Mode {
        self.mode
    }

    pub fn set_mode(&mut self, mode: Mode) {
        self.mode = mode;
    }

    /// Whether the player to move can claim a win by resigning (only in points mode).
    pub fn can_claim(&self) -> bool {
        self.mode == Mode::Points && self.position().can_claim()
    }

    pub fn position(&self) -> &Position {
        &self.positions[self.positions.len() - 1]
    }

    /// The start and the position after every turn.
    pub fn positions(&self) -> &[Position] {
        &self.positions
    }

    pub fn turn(&self) -> Side {
        self.position().turn
    }

    pub fn played(&self) -> &[Played] {
        &self.played
    }

    pub fn end(&self) -> Option<End> {
        self.end
    }

    /// Plays a legal move.
    pub fn play(&mut self, text: &str) -> Result<(), String> {
        self.take(text, true)
    }

    /// Plays any move of one's own piece, wherever it goes. Together with [`Game::play`] the only way for a move to
    /// reach the board.
    pub fn play_unchecked(&mut self, text: &str) -> Result<(), String> {
        self.take(text, false)
    }

    fn take(&mut self, text: &str, checked: bool) -> Result<(), String> {
        if self.end.is_some() {
            return Err("The game is over".into());
        }
        let position = self.position();
        if text.eq_ignore_ascii_case("resign") {
            let shown = if self.can_claim() { "claims the win" } else { "resigns" };
            let mut next = position.clone();
            let effects = next.give_up();
            self.push(None, shown.into(), next, effects, true);
            return Ok(());
        }
        let castle = text.to_ascii_uppercase().replace('0', "O");
        let aside = match castle.as_str() {
            "O-O" => Some(2),
            "O-O-O" => Some(-2),
            _ => None,
        };
        let mv = match aside {
            Some(aside) => position.king(self.turn()).and_then(|from| {
                let (file, rank) = self.turn().sees(from);
                Some(Move { from, to: self.turn().at(file + aside, rank)? })
            }),
            None => text.parse::<Move>().ok(),
        };
        let mv = mv.ok_or_else(|| format!("{text} isn't a move. Write the two squares, like d2d4"))?;
        let legal = position.legal().contains(&mv);
        let mine = |at| position.on(at).filter(|m| m.side == self.turn());
        let possible = mine(mv.from).is_some() && mv.from != mv.to && mine(mv.to).is_none_or(|m| m.piece != Piece::King);
        if !legal && (checked || !possible) {
            return Err(self.refusal(mv));
        }
        let mut next = position.clone();
        let effects = next.advance(mv);
        let shown = shown(position, mv, &effects, &next, legal);
        self.push(Some(mv), shown, next, effects, legal);
        Ok(())
    }

    fn refusal(&self, mv: Move) -> String {
        let position = self.position();
        let why = match position.on(mv.from) {
            None => format!("there is no piece on {}", mv.from),
            Some(m) if m.side != self.turn() => format!("the {} on {} is {}'s", m.piece.name(), mv.from, m.side.name()),
            Some(m) => {
                let mut reaches = false;
                position.reach(mv.from, |to| reaches |= to == mv.to);
                if reaches {
                    "it leaves your king where it can be taken".into()
                } else {
                    format!("the {} on {} can't go to {}", m.piece.name(), mv.from, mv.to)
                }
            }
        };
        format!("{mv} is illegal: {why}")
    }

    fn push(&mut self, mv: Option<Move>, shown: String, next: Position, effects: Effects, legal: bool) {
        let by = self.turn();
        let living = next.living();
        let key = next.key();
        let end = if living <= 1 {
            Some(End::Last)
        } else if next.only_kings() {
            Some(End::OnlyKings)
        } else if usize::from(next.quiet) >= 50 * living {
            Some(End::FiftyMoves)
        } else if self.positions.iter().rev().take(next.quiet.into()).filter(|p| p.key() == key).count() >= 2 {
            Some(End::Threefold)
        } else {
            None
        };
        self.positions.push(next);
        self.played.push(Played { by, mv, shown, effects, legal });
        self.end = end;
    }

    /// Takes back the last turn, whoever made it.
    pub fn undo(&mut self) -> bool {
        if self.played.pop().is_none() {
            return false;
        }
        self.positions.pop();
        self.end = None;
        true
    }

    /// Why someone is out, if it is.
    pub fn fall(&self, side: Side) -> Option<Fall> {
        self.played.iter().flat_map(|p| &p.effects.fell).find(|(s, _)| *s == side).map(|(_, why)| *why)
    }

    /// The 1-indexed ply on which `side` was eliminated, or `None` if still alive (or out before the start).
    pub fn fell_on(&self, side: Side) -> Option<usize> {
        self.played.iter().enumerate().find(|(_, p)| p.effects.fell.iter().any(|(s, _)| *s == side)).map(|(n, _)| n + 1)
    }

    /// With what a draw is worth to those who were still playing.
    pub fn score(&self, side: Side) -> i32 {
        let position = self.position();
        let drawn = self.end.is_some_and(|e| e != End::Last) && position.alive(side);
        position.points(side) + if drawn { DRAW } else { 0 }
    }

    /// Standing rank (1 = best) under the current mode.
    pub fn place(&self, side: Side) -> usize {
        match self.mode {
            Mode::Points => {
                let mine = self.score(side);
                1 + Side::ALL.into_iter().filter(|s| self.score(*s) > mine).count()
            }
            Mode::LastManStanding => {
                let key = |s: Side| {
                    if self.position().alive(s) {
                        (2u8, usize::MAX)
                    } else if let Some(ply) = self.fell_on(s) {
                        (1u8, ply)
                    } else {
                        (0u8, 0)
                    }
                };
                let mine = key(side);
                1 + Side::ALL.into_iter().filter(|s| key(*s) > mine).count()
            }
        }
    }

    /// Those who won once the game is over (most points, or last standing / all survivors in a draw).
    pub fn winners(&self) -> Vec<Side> {
        if self.end.is_none() {
            return Vec::new();
        }
        match self.mode {
            Mode::Points => {
                let best = Side::ALL.map(|s| self.score(s)).into_iter().max();
                Side::ALL.into_iter().filter(|s| Some(self.score(*s)) == best).collect()
            }
            Mode::LastManStanding => Side::ALL.into_iter().filter(|s| self.position().alive(*s)).collect(),
        }
    }

    /// "Red wins with 45 points. Only one player is left" or "Red wins. Only one player is left".
    pub fn result(&self) -> Option<String> {
        let end = self.end?;
        let winners = self.winners();
        let names: Vec<_> = winners.iter().map(|s| s.name()).collect();
        match self.mode {
            Mode::Points => {
                let points = winners.first().map_or(0, |s| self.score(*s));
                let verb = if winners.len() == 1 { "wins" } else { "share the win" };
                Some(format!("{} {verb} with {points} points. {}", names.join(" and "), end.text()))
            }
            Mode::LastManStanding => {
                let head = match &names[..] {
                    [one] => format!("{one} wins"),
                    [a, b] => format!("Draw between {a} and {b}"),
                    many if !many.is_empty() => format!("Draw between {} and {}", many[..many.len() - 1].join(", "), many[many.len() - 1]),
                    _ => "Draw".to_owned(),
                };
                Some(format!("{head}. {}", end.text()))
            }
        }
    }
}

fn shown(before: &Position, mv: Move, effects: &Effects, after: &Position, legal: bool) -> String {
    let Some(man) = before.on(mv.from) else { return mv.to_string() };
    let ((start, _), (file, _)) = (man.side.sees(mv.from), man.side.sees(mv.to));
    let mut out = if legal && man.piece == Piece::King && (file - start).abs() == 2 {
        if file > start { "O-O".to_owned() } else { "O-O-O".to_owned() }
    } else {
        let letter = if man.piece == Piece::Pawn { String::new() } else { man.piece.letter().to_string() };
        let by = if effects.captured.is_some() { "x" } else { "-" };
        let mark = if legal { "" } else { "i" };
        format!("{letter}{mark}{}{by}{}{}", mv.from, mv.to, if effects.crowned { "=Q" } else { "" })
    };
    if !effects.fell.is_empty() {
        out.push('#');
    } else if Side::ALL.into_iter().any(|s| s != man.side && after.in_check(s) && !before.in_check(s)) {
        out.push('+');
    }
    out
}
