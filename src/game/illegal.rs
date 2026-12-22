//! Playing without the rules: the piece goes where it was told to, and one that isn't there appears. Engines and the rest of the app
//! still need a position with one king each, so a move that costs a king ends the game instead.

use super::position::middle;
use super::{Board, Game, Piece, Rule};
use cozy_chess::{Color, File, Rank, Square};

/// How many pieces a side can have when new ones appear. Some engines crash with more.
const MOST: usize = 16;

/// Where the moved piece comes from.
enum Source {
    Square(Square),
    /// It was named, but isn't there.
    Nowhere(Piece),
}

pub struct Forced {
    /// The same as `to` for a new piece.
    pub from: Square,
    pub to: Square,
    pub uci: String,
    pub san: String,
    /// See [`super::Played::shown`].
    pub shown: String,
    /// The piece came from nowhere.
    pub new: bool,
    pub piece: Piece,
    /// Only what was taken from the opponent.
    pub captured: Option<Piece>,
    /// What a checker jumped over besides.
    pub more: Vec<Piece>,
    pub promotion: Option<Piece>,
    /// The new position, or who lost their king.
    pub result: Result<Board, Color>,
}

pub fn force(game: &Game, text: &str) -> Result<Forced, String> {
    let board = game.board();
    let us = game.turn();
    let raw = text.trim().trim_end_matches(['.', ',', ';', '!', '?', '+', '#']);
    let hops = hops(board, us, raw);
    let found = match &hops[..] {
        [from, .., to] => Some((Source::Square(*from), *to, None)),
        _ => squares(board, us, raw, game.names_rank(raw)),
    };
    let (source, to, wish) = found.ok_or_else(|| format!("\"{raw}\" doesn't say which piece goes where. Use UCI, for example e2e4"))?;
    let (from, piece, owner, new) = match source {
        Source::Nowhere(piece) => (to, piece, us, true),
        Source::Square(from) if from == to => return Err(format!("{raw} doesn't move anything")),
        Source::Square(from) => {
            let (piece, owner) = board.on(from).ok_or_else(|| format!("There is no piece on {from}"))?;
            (from, piece, owner, false)
        }
    };

    let mut next = board.clone();
    let end = matches!(to.rank(), Rank::First | Rank::Eighth);
    if piece == Piece::Pawn && end && (new || to.rank() != Rank::Eighth.relative_to(owner)) {
        return Err(format!("A pawn can't stand on {to}"));
    }
    let promotion = (piece == Piece::Pawn && end).then(|| wish.unwrap_or(Piece::Queen));
    let victim = board.on(to);
    next.set(from, None);
    next.set(to, Some((promotion.unwrap_or(piece), owner)));

    // A checker takes what it jumps over, wherever it jumps, and may be crowned.
    let hops = if hops.is_empty() { vec![from, to] } else { hops };
    let mut jumped = Vec::new();
    if is_checker(board, piece) && !new {
        next.set(to, Some((board.crowned(piece, owner, to), owner)));
        for over in hops.windows(2).filter_map(|w| middle(w[0], w[1])).filter(|s| board.color_on(*s) == Some(!owner)) {
            jumped.extend(next.piece_on(over));
            next.set(over, None);
        }
    }

    // A castling step takes the rook along even when the rules forbid it.
    let home = Rank::First.relative_to(owner);
    let mut castled = None;
    if !new && piece == Piece::King && from == Square::new(File::E, home) && to.rank() == home {
        let rook = match to.file() {
            File::G => Some((File::H, File::F, "O-O")),
            File::C => Some((File::A, File::D, "O-O-O")),
            _ => None,
        };
        if let Some((rook, beside, san)) = rook
            && next.on(Square::new(rook, home)) == Some((Piece::Rook, owner))
        {
            next.set(Square::new(rook, home), None);
            next.set(Square::new(beside, home), Some((Piece::Rook, owner)));
            castled = Some((san, Square::new(rook, home), Square::new(beside, home)));
        }
    }

    let letter = |p: Piece| if p == Piece::Pawn { String::new() } else { p.letter().to_string() };
    let takes = !jumped.is_empty() || victim.is_some_and(|(_, color)| color != owner);
    let become_ = promotion.map(|p| format!("={}", letter(p))).unwrap_or_default();
    let way = if new { format!("--{to}") } else { hops.iter().map(Square::to_string).collect() };
    let mut shown = format!("{}i{}{way}{become_}", letter(piece), if takes { "x" } else { "" });
    // Whatever else changed on the board gets its own part.
    if let Some((_, rook, beside)) = castled {
        shown += &format!(" Ri{rook}{beside}");
        if let Some(lost) = board.piece_on(beside).filter(|_| beside != from) {
            shown += &format!(" {}i{beside}--", letter(lost));
        }
    }
    if let Some((lost, _)) = victim.filter(|(_, color)| *color == owner) {
        shown += &format!(" {}i{to}--", letter(lost));
    }

    let san = castled.map_or_else(
        || {
            let from = if new { String::new() } else { origin(board, us, (piece, owner), from, to, takes || victim.is_some()) };
            let landings: Vec<_> = hops[1..].iter().map(Square::to_string).collect();
            let landings = landings.join(if jumped.is_empty() { "" } else { "x" });
            format!("{}{from}{}{landings}{become_}", letter(piece), if takes || victim.is_some() { "x" } else { "" })
        },
        |(san, ..)| san.to_owned(),
    );
    let uci = if new {
        format!("{}@{to}", piece.letter())
    } else {
        format!("{}{}", hops.iter().map(Square::to_string).collect::<String>(), promotion.map(|p| p.to_string()).unwrap_or_default())
    };
    let mut taken: Vec<Piece> = if owner == us { jumped.clone() } else { Vec::new() };
    taken.extend(victim.filter(|(_, color)| *color != us).map(|(p, _)| p));
    Ok(Forced {
        from,
        to,
        uci,
        san,
        shown,
        new,
        piece,
        captured: taken.pop(),
        more: taken,
        promotion,
        result: settle(next, us, new || piece == Piece::Pawn || takes || victim.is_some())?,
    })
}

fn is_checker(board: &Board, piece: Piece) -> bool {
    board.kind(piece).is_some_and(|k| k.rule != Rule::Drawn)
}

/// The squares of a checker's move with several jumps, its own first: `c3e5g7` or `Cxe5xg7`. Empty for
/// anything else.
fn hops(board: &Board, us: Color, raw: &str) -> Vec<Square> {
    let plain = raw.replace(['x', '-'], "");
    let letter = plain.chars().next().and_then(|c| board.named(c)).filter(|p| is_checker(board, *p));
    let text = if letter.is_some() { &plain[1..] } else { &plain };
    if !text.is_ascii() || !text.len().is_multiple_of(2) || text.len() < 4 {
        return Vec::new();
    }
    let squares: Option<Vec<Square>> = (0..text.len()).step_by(2).map(|n| text[n..n + 2].parse().ok()).collect();
    let Some(mut squares) = squares else { return Vec::new() };
    if !board.piece_on(squares[0]).is_some_and(|p| is_checker(board, p)) {
        let Some(piece) = letter else { return Vec::new() };
        let [only] = board.squares_of(us, piece)[..] else { return Vec::new() };
        squares.insert(0, only);
    }
    if squares.len() > 2 { squares } else { Vec::new() }
}

/// As much of the starting square as an ordinary move would need, so that it is clear which piece moved.
fn origin(board: &Board, us: Color, (piece, owner): (Piece, Color), from: Square, to: Square, takes: bool) -> String {
    let others: Vec<_> = board.squares_of(owner, piece).into_iter().filter(|s| *s != from).collect();
    let (file, rank) = (others.iter().all(|s| s.file() != from.file()), others.iter().all(|s| s.rank() != from.rank()));
    if owner != us {
        // Without it, this would read as one's own piece.
        from.to_string()
    } else if piece == Piece::Pawn {
        match (from.file() == to.file(), takes) {
            (true, false) if file => String::new(),
            (false, true) if file => from.file().to_string(),
            _ => from.to_string(),
        }
    } else if others.is_empty() {
        String::new()
    } else if file {
        from.file().to_string()
    } else if rank {
        from.rank().to_string()
    } else {
        from.to_string()
    }
}

/// Which squares `raw` means. SAN is matched by piece and target alone, since no such move is
/// legal. `Q@a1` always means a new piece.
fn squares(board: &Board, us: Color, raw: &str, names_rank: bool) -> Option<(Source, Square, Option<Piece>)> {
    let home = Rank::First.relative_to(us);
    match raw.to_ascii_uppercase().replace('0', "O").as_str() {
        "O-O" => return Some((Source::Square(board.king(us)?), Square::new(File::G, home), None)),
        "O-O-O" => return Some((Source::Square(board.king(us)?), Square::new(File::C, home), None)),
        _ => {}
    }
    if !raw.is_ascii() {
        return None;
    }
    if let Some((piece, to)) = raw.split_once('@') {
        return Some((Source::Nowhere(board.named(piece.chars().next()?)?), to.to_ascii_lowercase().parse().ok()?, None));
    }
    let plain = raw.replace(['x', '-', '='], "");
    let promotion = |rest: &str| {
        if rest.is_empty() { Some(None) } else { board.promotions().find(|p| rest.eq_ignore_ascii_case(&p.to_string())).map(Some) }
    };
    let lower = plain.to_ascii_lowercase();
    // `d1f7`, and `Qd1f7`, whose letter says nothing new.
    let spellings = [lower.as_str(), lower.get(1..).unwrap_or_default()];
    for text in spellings.into_iter().skip(usize::from(names_rank)) {
        if let (Some(Ok(from)), Some(Ok(to))) =
            (text.get(..2).map(str::parse::<Square>), text.get(2..4).map(str::parse::<Square>))
        {
            let wish = promotion(&text[4..])?;
            // With an empty square there, only the letter says which piece was meant.
            let missing = plain.chars().next().and_then(|c| board.named(c)).filter(|_| text.len() < lower.len() && board.piece_on(from).is_none());
            return Some((missing.map_or(Source::Square(from), Source::Nowhere), to, wish));
        }
    }
    let (piece, rest) = board.named(plain.chars().next()?).map_or((Piece::Pawn, plain.as_str()), |p| (p, &plain[1..]));
    if piece == Piece::Pawn && rest.starts_with(|c: char| c.is_ascii_uppercase()) {
        // The letter of a piece that isn't in this game.
        return None;
    }
    // What is left is an optional file or rank, the target, and perhaps a promotion.
    let at = (0..rest.len().saturating_sub(1)).rev().find(|n| rest[*n..n + 2].parse::<Square>().is_ok())?;
    let to = rest[at..at + 2].parse().ok()?;
    let mut candidates = board.squares_of(us, piece);
    for c in rest[..at].chars() {
        if let Ok(file) = File::try_from(c) {
            candidates.retain(|s| s.file() == file);
        } else if let Ok(rank) = Rank::try_from(c) {
            candidates.retain(|s| s.rank() == rank);
        }
    }
    let mut candidates = candidates.into_iter();
    let wish = promotion(&rest[at + 2..])?;
    let Some(from) = candidates.next() else { return Some((Source::Nowhere(piece), to, wish)) };
    candidates.next().is_none().then_some((Source::Square(from), to, wish))
}

/// The position after a forced move, or who lost their king.
fn settle(mut next: Board, us: Color, resets: bool) -> Result<Result<Board, Color>, String> {
    for color in [!us, us] {
        if next.king(color).is_none() {
            return Ok(Err(color));
        }
    }
    if next.king(us).is_some_and(|king| next.attacked(king, !us)) {
        return Ok(Err(us));
    }
    let kings = Color::ALL.into_iter().map(|c| next.count(c, Piece::King)).max();
    let most = Color::ALL.into_iter().map(|c| next.pieces().filter(|p| p.2 == c).count()).max();
    if kings > Some(1) || most > Some(MOST) {
        return Err("No game can go on from that position".into());
    }
    next.drop_lost_rights();
    next.forget_en_passant();
    next.pass(resets);
    Ok(Ok(next))
}
