//! What the different engines can play with.

use super::kind::Kind;
use super::{Board, Piece};
use cozy_chess::Color;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Skill {
    /// The pieces of chess, at most sixteen a side: some engines crash with more.
    Chess,
    /// The built-in engine plays whatever the board can hold.
    Any,
}

impl Skill {
    /// Why such an engine can't make sense of the position.
    pub fn misses(self, board: &Board) -> Option<String> {
        match self {
            Self::Any => None,
            Self::Chess if board.pieces().any(|(_, piece, _)| matches!(piece, Piece::Fairy(_))) => {
                Some("It only knows the pieces of chess".into())
            }
            Self::Chess => crowded(board).then(|| "It can't play with more than 16 pieces a side".into()),
        }
    }

    /// Why it can't do with these pieces, which may come up by promotion.
    pub(super) fn misses_any(self, kinds: &[Kind]) -> Option<String> {
        (self == Self::Chess && !kinds.is_empty()).then(|| "It only knows the pieces of chess".into())
    }
}

fn crowded(board: &Board) -> bool {
    Color::ALL.into_iter().any(|side| board.pieces().filter(|p| p.2 == side).count() > 16)
}
