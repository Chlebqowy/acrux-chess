//! Finds sacrifices by playing the captures through on the board.

use crate::game::{Board, Game, Move, Piece, Played};
use cozy_chess::{Color, Square};

/// From how many points on a loss is a sacrifice: a rook for a knight, or any piece for a pawn.
const STAKE: i32 = 2;

/// Whether the move lets the opponent win material that a different move would have kept.
pub fn is_sacrifice(before: &Game, after: &Game, played: &Played) -> bool {
    if !played.legal || before.legal().len() < 2 {
        return false;
    }
    let us = played.by;
    let gained = played.captured.map_or(0, |p| before.board().value(p));
    if offered(after.board(), us) - gained < STAKE {
        return false;
    }
    // A piece that was lost whatever one did isn't sacrificed.
    before.legal().iter().any(|l| {
        let mut board = before.board().clone();
        let gained = if board.color_on(l.mv.to) == Some(!us) { value_on(&board, l.mv.to) } else { 0 };
        board.play(l.mv);
        offered(&board, us) - gained < STAKE
    })
}

/// Whether the move simply took a piece that wasn't, or was badly, protected.
pub fn is_free_capture(after: &Game, played: &Played) -> bool {
    played.captured.is_some_and(|taken| after.board().value(taken) - exchange(after.board(), played.to) >= STAKE)
}

/// The most that the side to move can win by captures on one square where a piece of `us` stands.
/// Pawns don't count: giving one is a gambit, not a sacrifice worth two exclamation marks.
fn offered(board: &Board, us: Color) -> i32 {
    let pieces = board.pieces().filter(|(_, piece, color)| *color == us && !matches!(piece, Piece::Pawn | Piece::King));
    pieces.map(|(square, ..)| exchange(board, square)).max().unwrap_or(0)
}

/// What the side to move wins on `square` if both sides keep taking there with their cheapest piece
/// and stop when it no longer pays. Only legal captures count, so pins and checks are respected.
fn exchange(board: &Board, square: Square) -> i32 {
    if board.color_on(square) != Some(!board.side_to_move()) {
        return 0;
    }
    let cost = |mv: &Move| match board.piece_on(mv.from) {
        Some(Piece::King) => 100,
        Some(piece) => board.value(piece),
        None => 0,
    };
    let takes = |mv: &Move| mv.to == square && mv.promotion.is_none_or(|p| p == Piece::Queen);
    let Some(mv) = board.moves().into_iter().filter(takes).min_by_key(cost) else { return 0 };
    let won = value_on(board, square);
    let mut next = board.clone();
    next.play(mv);
    (won - exchange(&next, square)).max(0)
}

fn value_on(board: &Board, square: Square) -> i32 {
    board.piece_on(square).map_or(0, |p| board.value(p))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sacrifice(fen: &str, mv: &str) -> bool {
        let before = Game::from_fen(fen).unwrap();
        let mut after = before.clone();
        let played = after.play(mv).unwrap().clone();
        is_sacrifice(&before, &after, &played)
    }

    #[test]
    fn tells_sacrifices_from_trades() {
        let opera = "4kb1r/p2n1ppp/4q3/4p1B1/4P3/1Q6/PPP2PPP/2KR4 w k - 1 16";
        assert!(sacrifice(opera, "Qb8+"));
        // Offering a trade of queens, and taking a protected one.
        assert!(!sacrifice(opera, "Qxe6+"));
        assert!(!sacrifice("3qk3/8/8/8/8/8/3Q4/3RK3 w - - 0 1", "Qxd8+"));
        // A knight for a knight, a knight for a protected pawn, a rook for a knight.
        assert!(!sacrifice("4k3/3p4/2n5/8/3N4/8/8/4K3 w - - 0 1", "Nxc6"));
        assert!(sacrifice("4k3/2pp4/2p5/8/3N4/8/8/4K3 w - - 0 1", "Nxc6"));
        assert!(sacrifice("4k3/1p6/2n5/8/8/2R5/8/4K3 w - - 0 1", "Rxc6"));
        // Left hanging on purpose, with a safe square available; and trapped anyway.
        assert!(sacrifice("4k3/8/8/2p5/3N4/8/P7/4K3 w - - 0 1", "a3"));
        assert!(!sacrifice("6k1/1pp5/1p6/B7/1P6/8/5PPP/6K1 w - - 0 1", "h3"));
        // The only piece that could take is pinned.
        assert!(!sacrifice("4k3/4r3/8/3N4/8/8/8/4RK2 w - - 0 1", "Nf6+") && !sacrifice("k7/8/1p6/8/2N5/8/8/K7 w - - 0 1", "Ne5"));
    }
}
