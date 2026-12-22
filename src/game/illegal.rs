//! Playing without the rules: the piece goes where it was told to. Engines and the rest of the app
//! still need a position with one king each, so a move that costs a king ends the game instead.

use super::explain::attacked_on;
use super::Game;
use cozy_chess::{BitBoard, Board, BoardBuilder, Color, File, Piece, Rank, Square};

pub struct Forced {
    pub from: Square,
    pub to: Square,
    pub uci: String,
    pub san: String,
    pub piece: Piece,
    /// Only what was taken from the opponent.
    pub captured: Option<Piece>,
    pub promotion: Option<Piece>,
    /// The new position, or who lost their king.
    pub result: Result<Board, Color>,
}

pub fn force(game: &Game, text: &str) -> Result<Forced, String> {
    let board = game.board();
    let us = game.turn();
    let raw = text.trim().trim_end_matches(['.', ',', ';', '!', '?', '+', '#']);
    let (from, to, wish) = squares(board, us, raw)
        .ok_or_else(|| format!("\"{raw}\" doesn't say which piece goes where. Use UCI, for example e2e4"))?;
    if from == to {
        return Err(format!("{raw} doesn't move anything"));
    }
    let (piece, owner) = board
        .piece_on(from)
        .zip(board.color_on(from))
        .ok_or_else(|| format!("There is no piece on {from}"))?;

    let mut next = BoardBuilder::from_board(board);
    let end = matches!(to.rank(), Rank::First | Rank::Eighth);
    if piece == Piece::Pawn && end && to.rank() != Rank::Eighth.relative_to(owner) {
        return Err(format!("A pawn can't stand on {to}"));
    }
    let promotion = (piece == Piece::Pawn && end).then(|| wish.unwrap_or(Piece::Queen));
    let victim = board.piece_on(to).zip(board.color_on(to));
    *next.square_mut(from) = None;
    *next.square_mut(to) = Some((promotion.unwrap_or(piece), owner));

    // A castling step takes the rook along even when the rules forbid it.
    let home = Rank::First.relative_to(owner);
    let mut castled = None;
    if piece == Piece::King && from == Square::new(File::E, home) && to.rank() == home {
        let rook = match to.file() {
            File::G => Some((File::H, File::F, "O-O")),
            File::C => Some((File::A, File::D, "O-O-O")),
            _ => None,
        };
        if let Some((rook, beside, san)) = rook
            && next.square(Square::new(rook, home)) == Some((Piece::Rook, owner))
        {
            *next.square_mut(Square::new(rook, home)) = None;
            *next.square_mut(Square::new(beside, home)) = Some((Piece::Rook, owner));
            castled = Some(san);
        }
    }

    let letter = |p: Piece| char::from(p).to_ascii_uppercase();
    let san = castled.map_or_else(
        || {
            let mut san = if piece == Piece::Pawn { String::new() } else { letter(piece).to_string() };
            san += &format!("{from}{}{to}", if victim.is_some() { "x" } else { "-" });
            promotion.map_or(san.clone(), |p| format!("{san}={}", letter(p)))
        },
        str::to_owned,
    );
    let uci = format!("{from}{to}{}", promotion.map(|p| p.to_string()).unwrap_or_default());
    Ok(Forced {
        from,
        to,
        uci,
        san,
        piece,
        captured: victim.filter(|(_, color)| *color != us).map(|(p, _)| p),
        promotion,
        result: settle(board, next, us, piece == Piece::Pawn || victim.is_some())?,
    })
}

/// Which squares `raw` means. SAN is matched by piece and target alone, since no such move is legal.
fn squares(board: &Board, us: Color, raw: &str) -> Option<(Square, Square, Option<Piece>)> {
    let home = Rank::First.relative_to(us);
    match raw.to_ascii_uppercase().replace('0', "O").as_str() {
        "O-O" => return Some((board.king(us), Square::new(File::G, home), None)),
        "O-O-O" => return Some((board.king(us), Square::new(File::C, home), None)),
        _ => {}
    }
    if !raw.is_ascii() {
        return None;
    }
    let plain = raw.replace(['x', '-', '='], "");
    let promotion = |rest: &str| match rest.to_ascii_lowercase().as_str() {
        "" => Some(None),
        "q" => Some(Some(Piece::Queen)),
        "r" => Some(Some(Piece::Rook)),
        "b" => Some(Some(Piece::Bishop)),
        "n" => Some(Some(Piece::Knight)),
        _ => None,
    };
    let lower = plain.to_ascii_lowercase();
    // `d1f7`, and `Qd1f7`, whose letter says nothing new.
    for text in [lower.as_str(), lower.get(1..).unwrap_or_default()] {
        if let (Some(Ok(from)), Some(Ok(to))) =
            (text.get(..2).map(str::parse::<Square>), text.get(2..4).map(str::parse::<Square>))
        {
            return Some((from, to, promotion(&text[4..])?));
        }
    }
    let (piece, rest) = match plain.chars().next()? {
        'K' => (Piece::King, &plain[1..]),
        'Q' => (Piece::Queen, &plain[1..]),
        'R' => (Piece::Rook, &plain[1..]),
        'B' => (Piece::Bishop, &plain[1..]),
        'N' => (Piece::Knight, &plain[1..]),
        _ => (Piece::Pawn, plain.as_str()),
    };
    // What is left is an optional file or rank, the target, and perhaps a promotion.
    let at = rest.find(|c: char| c.is_ascii_digit() && c != '9' && c != '0').filter(|i| *i > 0)?;
    let at = if rest.get(at - 1..=at)?.parse::<Square>().is_ok() { at - 1 } else { return None };
    let to = rest.get(at..at + 2)?.parse().ok()?;
    let mut candidates = board.colored_pieces(us, piece);
    for c in rest[..at].chars() {
        if let Ok(file) = File::try_from(c) {
            candidates &= file.bitboard();
        } else if let Ok(rank) = Rank::try_from(c) {
            candidates &= rank.bitboard();
        }
    }
    let mut candidates = candidates.into_iter();
    let from = candidates.next()?;
    candidates.next().is_none().then_some((from, to, promotion(&rest[at + 2..])?))
}

fn settle(old: &Board, mut next: BoardBuilder, us: Color, resets: bool) -> Result<Result<Board, Color>, String> {
    let of = |color: Color, piece: Piece| {
        Square::ALL
            .into_iter()
            .filter(|s| next.square(*s) == Some((piece, color)))
            .fold(BitBoard::EMPTY, |all, s| all | s.bitboard())
    };
    let all = Color::ALL.into_iter().flat_map(|c| Piece::ALL.map(|p| of(c, p))).fold(BitBoard::EMPTY, |a, b| a | b);
    for color in [!us, us] {
        if of(color, Piece::King).is_empty() {
            return Ok(Err(color));
        }
    }
    let king = of(us, Piece::King).into_iter().next();
    if king.is_some_and(|king| attacked_on(&of, all, king, !us)) {
        return Ok(Err(us));
    }

    for color in Color::ALL {
        let home = Rank::First.relative_to(color);
        let at_home = |file, piece| next.square(Square::new(file, home)) == Some((piece, color));
        let king = at_home(File::E, Piece::King);
        let (short, long) = (king && at_home(File::H, Piece::Rook), king && at_home(File::A, Piece::Rook));
        let rights = next.castle_rights_mut(color);
        rights.short = rights.short.filter(|_| short);
        rights.long = rights.long.filter(|_| long);
    }
    next.en_passant = None;
    next.halfmove_clock = if resets { 0 } else { (old.halfmove_clock() + 1).min(100) };
    next.fullmove_number = old.fullmove_number() + u16::from(us == Color::Black);
    next.side_to_move = !us;
    next.build().map(Ok).map_err(|_| "No game can go on from that position".into())
}
