//! Why a move was refused. Agents get this back, so it has to name the actual rule.

use super::kind::{Route, seen};
use super::position::Obstacle;
use super::{Board, Game, Piece, Rule, color_name};
use cozy_chess::{Color, File, Rank, Square};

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
        return format!("{raw} is illegal: the {} on {from} belongs to {}", board.name(piece), color_name(!us));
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
    if !board.reach(from).contains(&to) {
        let ahead = if us == Color::White { 1 } else { -1 };
        let (files, ranks) = super::step(from, to);
        if piece == Piece::Pawn && files.abs() == 1 && ranks == ahead {
            return format!(
                "{raw} is illegal: a pawn moves diagonally only to capture and {to} is empty. En passant is \
                 possible only on the move right after the enemy pawn's two-square advance"
            );
        }
        let who = format!("{raw} is illegal: the {} on {from}", board.name(piece));
        return format!("{who} {}", why_out_of_reach(board, piece, us, from, to));
    }
    if piece == Piece::Pawn && to.rank() == Rank::Eighth.relative_to(us) {
        if game.legal().iter().any(|l| l.mv.from == from && l.mv.to == to) {
            let letters: Vec<_> = board.promotions().map(|p| p.to_string()).collect();
            return format!("{raw} needs a promotion piece: add {}, for example {from}{to}q", letters.join(", "));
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

/// Goes on from "the rook on a1". Fairy pieces need more of an explanation: nobody knows them by heart.
fn why_out_of_reach(board: &Board, piece: Piece, us: Color, from: Square, to: Square) -> String {
    let Some(kind) = board.kind(piece) else { return format!("can't reach {to}") };
    if kind.rule != Rule::Drawn {
        return format!("can't reach {to}. It {}", crate::prompt::abilities(kind));
    }
    let step = seen(us, super::step(from, to));
    let takes = board.on(to).is_some();
    let ways = |routes: &[Route]| routes.iter().filter(|r| r.end() == step).cloned().collect::<Vec<_>>();
    let (right, other) = (ways(if takes { kind.captures() } else { &kind.moves }), ways(if takes { &kind.moves } else { kind.captures() }));
    if let Some(route) = right.first() {
        let blockers = route.steps[..route.steps.len() - 1].iter().filter_map(|s| {
            let (x, y) = seen(us, *s);
            from.try_offset(x, y).filter(|s| *s != from && board.on(*s).is_some())
        });
        let list: Vec<_> = blockers.map(|s| s.to_string()).collect();
        return if list.is_empty() {
            format!("can't reach {to}: the way there leaves the board")
        } else {
            format!("can't reach {to}: there is a piece in the way on {}", list.join(", "))
        };
    }
    match (other.is_empty(), takes) {
        (false, true) => format!("can move to {to}, but not capture there"),
        (false, false) => format!("can go to {to} only to capture, and it is empty"),
        (true, _) => format!("can't reach {to}. It {}", crate::prompt::abilities(kind)),
    }
}

fn why_no_castling(board: &Board, us: Color, short: bool) -> String {
    let side = if short { "kingside" } else { "queenside" };
    let who = color_name(us);
    match board.why_no_castling(us, short) {
        Some(Obstacle::Lost) => format!(
            "{who} can't castle {side}: that right is gone (the king or that rook has moved, or the rook was taken)"
        ),
        Some(Obstacle::Pieces(squares)) => {
            let list: Vec<_> = squares.iter().map(Square::to_string).collect();
            format!("{who} can't castle {side}: there is a piece in the way on {}", list.join(", "))
        }
        Some(Obstacle::Check) => format!("{who} can't castle {side} while in check"),
        Some(Obstacle::Attacked(square)) => {
            format!("{who} can't castle {side}: the king would cross or land on {square}, which is attacked")
        }
        None => format!("{who} can't castle {side} now"),
    }
}
