//! Why a move was refused. Agents get this back, so it has to name the actual rule.

use super::{Game, color_name, piece_name};
use cozy_chess::{
    BitBoard, Board, Color, File, Piece, Rank, Square, get_between_rays, get_bishop_moves, get_king_moves,
    get_knight_moves, get_pawn_attacks, get_pawn_quiets, get_rook_moves,
};

pub fn why_illegal(game: &Game, raw: &str, san: &str) -> String {
    let board = game.board();
    let us = game.turn();
    let castle = san.trim_end_matches(['+', '#']);
    if castle == "O-O" || castle == "O-O-O" {
        return why_no_castling(board, us, castle == "O-O");
    }
    let lower = raw.to_ascii_lowercase();
    let squares = (lower.is_ascii() && matches!(lower.len(), 4 | 5))
        .then(|| Some((lower[..2].parse::<Square>().ok()?, lower[2..4].parse::<Square>().ok()?)))
        .flatten();
    let Some((from, to)) = squares else {
        return format!(
            "\"{raw}\" doesn't name exactly one legal move. Use UCI, for example e2e4, e1g1 to castle or e7e8q to promote"
        );
    };
    let Some(piece) = board.piece_on(from) else {
        return format!("{raw} is illegal: there is no piece on {from}");
    };
    if board.color_on(from) != Some(us) {
        return format!("{raw} is illegal: the {} on {from} belongs to {}", piece_name(piece), color_name(!us));
    }
    let home = Rank::First.relative_to(us);
    if piece == Piece::King && from == Square::new(File::E, home) && to.rank() == home {
        match to.file() {
            File::G => return why_no_castling(board, us, true),
            File::C => return why_no_castling(board, us, false),
            _ => {}
        }
    }
    if board.color_on(to) == Some(us) {
        return format!("{raw} is illegal: {to} is occupied by {}'s own piece", color_name(us));
    }
    if !reach(board, piece, us, from).has(to) {
        if piece == Piece::Pawn && get_pawn_attacks(from, us).has(to) {
            return format!(
                "{raw} is illegal: a pawn moves diagonally only to capture and {to} is empty. En passant is \
                 possible only on the move right after the enemy pawn's two-square advance"
            );
        }
        return format!("{raw} is illegal: the {} on {from} can't reach {to}", piece_name(piece));
    }
    if piece == Piece::Pawn && to.rank() == Rank::Eighth.relative_to(us) {
        if game.legal().iter().any(|l| l.mv.from == from && l.mv.to == to) {
            return format!("{raw} needs a promotion piece: add q, r, b or n, for example {from}{to}q");
        }
    } else if lower.len() == 5 {
        return format!("{raw} is illegal: that move isn't a promotion, so it takes no piece letter");
    }
    if piece == Piece::King {
        format!("{raw} is illegal: {to} is attacked, so the king can't go there")
    } else if game.in_check() {
        format!("{raw} is illegal: {}'s king is in check and this move doesn't stop it", color_name(us))
    } else {
        format!("{raw} is illegal: it would leave {}'s king in check", color_name(us))
    }
}

fn why_no_castling(board: &Board, us: Color, short: bool) -> String {
    let side = if short { "kingside" } else { "queenside" };
    let rights = board.castle_rights(us);
    let rook = if short { rights.short } else { rights.long };
    let Some(rook) = rook else {
        return format!(
            "{} can't castle {side}: that right is gone (the king or that rook has moved, or the rook was taken)",
            color_name(us)
        );
    };
    let home = Rank::First.relative_to(us);
    let king = board.king(us);
    let blockers = get_between_rays(king, Square::new(rook, home)) & board.occupied();
    if !blockers.is_empty() {
        let list: Vec<_> = blockers.into_iter().map(|s| s.to_string()).collect();
        return format!("{} can't castle {side}: there is a piece in the way on {}", color_name(us), list.join(", "));
    }
    if !board.checkers().is_empty() {
        return format!("{} can't castle {side} while in check", color_name(us));
    }
    let path = if short { [File::F, File::G] } else { [File::D, File::C] };
    for file in path {
        let square = Square::new(file, home);
        if attacked(board, square, !us) {
            return format!(
                "{} can't castle {side}: the king would cross or land on {square}, which is attacked",
                color_name(us)
            );
        }
    }
    format!("{} can't castle {side} now", color_name(us))
}

/// Squares the piece could go to if its own king's safety didn't matter (castling aside).
fn reach(board: &Board, piece: Piece, us: Color, from: Square) -> BitBoard {
    let all = board.occupied();
    let squares = match piece {
        Piece::Pawn => get_pawn_quiets(from, us, all) | (get_pawn_attacks(from, us) & pawn_targets(board, us)),
        Piece::Knight => get_knight_moves(from),
        Piece::Bishop => get_bishop_moves(from, all),
        Piece::Rook => get_rook_moves(from, all),
        Piece::Queen => get_bishop_moves(from, all) | get_rook_moves(from, all),
        Piece::King => get_king_moves(from),
    };
    squares & !board.colors(us)
}

fn pawn_targets(board: &Board, us: Color) -> BitBoard {
    let ep = board.en_passant().map_or(BitBoard::EMPTY, |file| {
        Square::new(file, Rank::Sixth.relative_to(us)).bitboard()
    });
    board.colors(!us) | ep
}

fn attacked(board: &Board, square: Square, by: Color) -> bool {
    attacked_on(&|color, piece| board.colored_pieces(color, piece), board.occupied(), square, by)
}

/// `of` gives the squares of one side's pieces of a kind, `all` every occupied square.
pub fn attacked_on(of: &impl Fn(Color, Piece) -> BitBoard, all: BitBoard, square: Square, by: Color) -> bool {
    let theirs = |piece| of(by, piece);
    let queens = theirs(Piece::Queen);
    !((get_pawn_attacks(square, !by) & theirs(Piece::Pawn))
        | (get_knight_moves(square) & theirs(Piece::Knight))
        | (get_king_moves(square) & theirs(Piece::King))
        | (get_bishop_moves(square, all) & (theirs(Piece::Bishop) | queens))
        | (get_rook_moves(square, all) & (theirs(Piece::Rook) | queens)))
    .is_empty()
}
