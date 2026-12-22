//! What the different engines can play with.

use super::betza::betza;
use super::kind::Kind;
use super::{Board, Piece};
use cozy_chess::Color;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Skill {
    /// The pieces of chess, at most sixteen a side: some engines crash with more.
    Chess,
    /// Fairy-Stockfish: also the pieces that can be written in Betza's notation.
    Fairy,
    /// The built-in engine plays whatever the board can hold.
    Any,
}

impl Skill {
    /// Why such an engine can't make sense of the position.
    pub fn misses(self, board: &Board) -> Option<String> {
        let kinds = board.kinds().iter().filter(|k| board.pieces().any(|(_, p, _)| p == k.piece()));
        self.misses_kinds(kinds).or_else(|| self.misses_crowd(board))
    }

    /// Why it can't do with these pieces, which may come up by promotion.
    pub(super) fn misses_any(self, kinds: &[Kind]) -> Option<String> {
        self.misses_kinds(kinds.iter())
    }

    fn misses_kinds<'a>(self, mut kinds: impl Iterator<Item = &'a Kind>) -> Option<String> {
        match self {
            Self::Any => None,
            Self::Chess => kinds.next().map(|_| "It only knows the pieces of chess".into()),
            Self::Fairy => kinds.find(|k| betza(k).is_none()).map(|k| format!("It can't play a piece like the {}", k.name)),
        }
    }

    pub(super) fn misses_crowd(self, board: &Board) -> Option<String> {
        let crowd = |side| board.pieces().filter(|p| p.2 == side).count() > 16;
        (self != Self::Any && Color::ALL.into_iter().any(crowd)).then(|| "It can't play with more than 16 pieces a side".into())
    }
}

/// Everything but the king that isn't a piece of chess, as Fairy-Stockfish wants it in a variant file.
pub fn variant(name: &str, board: &Board) -> String {
    let mut out = format!("[{name}:chess]\n");
    let mut promotions = String::from("nbrq");
    for (n, (kind, moves)) in board.kinds().iter().filter_map(|k| Some((k, betza(k)?))).enumerate() {
        let letter = kind.letter.to_ascii_lowercase();
        out += &format!("customPiece{} = {letter}:{moves}\n", n + 1);
        if board.promotions().any(|p| p == Piece::Fairy(kind.letter as u8)) {
            promotions.push(letter);
        }
    }
    out + &format!("promotionPieceTypes = {promotions}\n")
}
