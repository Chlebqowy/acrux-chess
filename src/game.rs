//! The board and its rules. [`Game::play`] is the only way a move reaches the board, whoever made
//! it, so nothing illegal can be played.

use cozy_chess::{Color, Rank, Square};

mod explain;
mod illegal;
pub mod kind;
pub mod position;
pub mod betza;
mod skill;
#[cfg(test)]
mod fairy_tests;
#[cfg(test)]
mod tests;

pub use kind::{Kind, Kinds, Piece, Rule};
pub use position::{Board, Move};
pub use skill::{Skill, variant};


/// A legal move with its two spellings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Legal {
    pub mv: Move,
    pub uci: String,
    pub san: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Special {
    None,
    CastleShort,
    CastleLong,
    /// The square of the pawn that was taken.
    EnPassant(Square),
    Promotion(Piece),
}

#[derive(Debug, Clone)]
pub struct Played {
    pub by: Color,
    pub from: Square,
    pub to: Square,
    pub uci: String,
    /// What agents read. Looks like any other move.
    pub san: String,
    /// What people read. Illegal moves have a notation of their own: `Kia1a3` for a piece that went
    /// somewhere, `Qi--a1` for one that appeared (`Qix--a1` if it took something), `Ria1--` for one that vanished.
    pub shown: String,
    /// The piece came from nowhere; `from` is then the same as `to`.
    pub new: bool,
    pub piece: Piece,
    pub captured: Option<Piece>,
    /// What a checker took besides.
    pub more: Vec<Piece>,
    pub special: Special,
    /// `false` for a move that was played although the rules forbid it.
    pub legal: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Checkmate { winner: Color },
    Resignation { winner: Color },
    /// Only without move checking: the king was taken, or left where it can be.
    KingLost { winner: Color },
    Stalemate,
    Threefold,
    FiftyMoves,
    DeadPosition,
}

impl Outcome {
    pub fn winner(self) -> Option<Color> {
        match self {
            Self::Checkmate { winner } | Self::Resignation { winner } | Self::KingLost { winner } => Some(winner),
            _ => None,
        }
    }

    /// Goes with "White wins" or "Draw".
    pub fn reason(self) -> &'static str {
        match self {
            Self::Checkmate { .. } => "by checkmate",
            Self::Resignation { .. } => "by resignation",
            Self::KingLost { .. } => "by taking the king",
            Self::Stalemate => "by stalemate",
            Self::Threefold => "by threefold repetition",
            Self::FiftyMoves => "by the fifty-move rule",
            Self::DeadPosition => "neither side can checkmate",
        }
    }

    pub fn score(self) -> &'static str {
        match self {
            Self::Checkmate { winner } | Self::Resignation { winner } | Self::KingLost { winner } => match winner {
                Color::White => "1-0",
                Color::Black => "0-1",
            },
            _ => "1/2-1/2",
        }
    }

    pub fn text(self) -> String {
        match self {
            Self::Checkmate { winner } => format!("Checkmate, {} wins", color_name(winner)),
            Self::Resignation { winner } => {
                format!("{} resigned, {} wins", color_name(!winner), color_name(winner))
            }
            Self::KingLost { winner } => {
                format!("{} lost the king, {} wins", color_name(!winner), color_name(winner))
            }
            Self::Stalemate => "Draw by stalemate".into(),
            Self::Threefold => "Draw by threefold repetition".into(),
            Self::FiftyMoves => "Draw by the fifty-move rule".into(),
            Self::DeadPosition => "Draw, neither side can checkmate".into(),
        }
    }
}

pub fn color_name(color: Color) -> &'static str {
    match color {
        Color::White => "White",
        Color::Black => "Black",
    }
}

#[derive(Debug, Clone)]
pub struct Game {
    /// Every position so far; the first is the start, the last the current one.
    positions: Vec<Board>,
    moves: Vec<Played>,
    legal: Vec<Legal>,
    /// An end that doesn't show on the board.
    ended: Option<Outcome>,
}

impl Default for Game {
    fn default() -> Self {
        Self::from_board(Board::default())
    }
}

impl Game {
    fn from_board(board: Board) -> Self {
        let legal = legal_moves(&board);
        Self { positions: vec![board], moves: Vec::new(), legal, ended: None }
    }

    pub fn from_fen(fen: &str) -> Result<Self, String> {
        Self::with_kinds(fen, &[])
    }

    /// `kinds` say what the fairy pieces in the FEN can do.
    pub fn with_kinds(fen: &str, kinds: &[Kind]) -> Result<Self, String> {
        Board::from_fen(fen, kinds).map(Self::from_board).map_err(|e| format!("Not a valid position: {e}"))
    }

    /// The game after each of its moves, the starting position first. Without a resignation.
    pub fn replay(&self) -> Vec<Self> {
        (0..=self.moves.len()).map(|n| self.after(n)).collect()
    }

    /// The game as it was after its first `n` moves.
    pub fn after(&self, n: usize) -> Self {
        let ended = self.ended.filter(|e| n == self.moves.len() && matches!(e, Outcome::KingLost { .. }));
        let positions = self.positions[..=n].to_vec();
        let legal = legal_moves(&positions[n]);
        Self { positions, moves: self.moves[..n].to_vec(), legal, ended }
    }

    pub fn board(&self) -> &Board {
        &self.positions[self.positions.len() - 1]
    }

    pub fn start(&self) -> &Board {
        &self.positions[0]
    }

    pub fn moves(&self) -> &[Played] {
        &self.moves
    }

    pub fn legal(&self) -> &[Legal] {
        &self.legal
    }

    /// Where the piece on a square can legally go. For the side that isn't to move: if it were. Empty
    /// if that can't be said, as while the other side is in check.
    pub fn targets(&self, from: Square) -> Vec<Square> {
        let to = |legal: &[Legal]| {
            let mut all: Vec<_> = legal.iter().filter(|l| l.mv.from == from).map(|l| l.mv.to).collect();
            all.sort();
            all
        };
        if self.board().color_on(from) == Some(!self.turn()) {
            self.board().null_move().map(|board| to(&legal_moves(&board))).unwrap_or_default()
        } else {
            to(&self.legal)
        }
    }

    pub fn turn(&self) -> Color {
        self.board().side_to_move()
    }

    pub fn in_check(&self) -> bool {
        self.board().in_check()
    }

    /// Finds the legal move `text` names, in UCI (`e1g1`, `e7e8q`) or SAN (`O-O`, `exd6`, `e8=Q`),
    /// or says why there is none.
    pub fn find(&self, text: &str) -> Result<Legal, String> {
        let raw = text.trim().trim_end_matches(['.', ',', ';', '!', '?']);
        let lower = raw.to_ascii_lowercase();
        let bare = |s: &str| s.replace(['+', '#', 'x', '='], "");
        let san = if lower.starts_with("0-0") || lower.starts_with("o-o") {
            raw.replace(['0', 'o'], "O")
        } else {
            raw.replace('-', "")
        };
        // First as SAN: `A1c3` is the piece A of the first rank, `a1c3` whatever stands on a1.
        let spelled = self.legal.iter().find(|l| bare(&l.san) == bare(&san));
        if let Some(found) = spelled.or_else(|| self.legal.iter().find(|l| l.uci == lower && !self.names_rank(raw))) {
            return Ok(found.clone());
        }
        // A checker's jumps by their two ends, if that is clear.
        let mut ends = self.legal.iter().filter(|l| l.mv.jumps.is_some() && format!("{}{}", l.mv.from, l.mv.to) == lower);
        if let (Some(found), None) = (ends.next(), ends.next()) {
            return Ok(found.clone());
        }
        // Over-specified SAN, such as `Ng1f3` where `Nf3` is enough.
        if let Some(found) = self.specified(&san) {
            return Ok(found.clone());
        }
        Err(explain::why_illegal(self, raw, &san))
    }

    /// Whether `text` begins with a fairy piece's letter and its rank, as in `A1c3` or `A1xc3`, rather than
    /// with a square in capitals.
    fn names_rank(&self, text: &str) -> bool {
        let mut chars = text.chars();
        let piece = chars.next().and_then(|c| self.board().named(c));
        matches!(piece, Some(Piece::Fairy(_)))
            && chars.next().is_some_and(|c| c.is_ascii_digit())
            && chars.next().is_some_and(|c| c.is_ascii_lowercase())
    }

    /// The one legal move that fits a SAN's piece, its square as far as it is given, target and promotion.
    fn specified(&self, san: &str) -> Option<&Legal> {
        let plain = san.replace(['x', '=', '+', '#'], "");
        let piece = plain.chars().next().and_then(Piece::from_letter);
        let rest = if piece.is_some() { plain.get(1..)? } else { &plain };
        let promotion = rest.chars().next_back().and_then(Piece::from_letter);
        let rest = if promotion.is_some() { rest.get(..rest.len() - 1)? } else { rest };
        let (from, to) = rest.split_at_checked(rest.len().checked_sub(2)?)?;
        let to: Square = to.parse().ok()?;
        let mut fitting = self.legal.iter().filter(|l| {
            l.mv.to == to
                && l.mv.promotion == promotion
                && self.board().piece_on(l.mv.from) == Some(piece.unwrap_or(Piece::Pawn))
                && from.chars().all(|c| l.mv.from.to_string().contains(c))
        });
        fitting.next().filter(|_| fitting.next().is_none())
    }

    /// Plays the move `text` names if it is legal; otherwise changes nothing and says why not.
    pub fn play(&mut self, text: &str) -> Result<&Played, String> {
        if let Some(outcome) = self.outcome() {
            return Err(format!("The game is over: {}", outcome.text()));
        }
        self.play_on(text)
    }

    /// The same for a game that went on after a draw could have been claimed.
    pub fn play_on(&mut self, text: &str) -> Result<&Played, String> {
        let legal = self.find(text)?;
        let before = self.board().clone();
        let mut after = before.clone();
        after.play(legal.mv);

        let by = before.side_to_move();
        let piece = before.piece_on(legal.mv.from).unwrap_or(Piece::Pawn);
        let files = legal.mv.to.file() as i8 - legal.mv.from.file() as i8;
        let mut captured = before.piece_on(legal.mv.to);
        let mut more: Vec<Piece> = legal.mv.jumps.iter().flat_map(|j| j.over(legal.mv.from)).filter_map(|s| before.piece_on(s)).collect();
        if !more.is_empty() {
            captured = Some(more.remove(0));
        }
        let crowned = before.crowned(piece, by, legal.mv.to);
        let special = if piece == Piece::King && files.abs() == 2 {
            if files > 0 { Special::CastleShort } else { Special::CastleLong }
        } else if let Some(promotion) = legal.mv.promotion {
            Special::Promotion(promotion)
        } else if crowned != piece {
            Special::Promotion(crowned)
        } else if piece == Piece::Pawn && captured.is_none() && files != 0 {
            captured = Some(Piece::Pawn);
            Special::EnPassant(Square::new(legal.mv.to.file(), legal.mv.from.rank()))
        } else {
            Special::None
        };

        self.legal = legal_moves(&after);
        self.positions.push(after);
        self.moves.push(Played { by, from: legal.mv.from, to: legal.mv.to, uci: legal.uci, shown: legal.san.clone(), san: legal.san, new: false, piece, captured, more, special, legal: true });
        Ok(&self.moves[self.moves.len() - 1])
    }

    /// Like [`Game::play`], but plays an illegal move too if it says which piece goes where. A legal
    /// move is still played by the rules. Returns why the move was illegal, if it was.
    pub fn play_unchecked(&mut self, text: &str) -> Result<Option<String>, String> {
        let why = match self.play(text) {
            Ok(_) => return Ok(None),
            Err(why) => why,
        };
        if self.outcome().is_some() {
            return Err(why);
        }
        let by = self.turn();
        let forced = illegal::force(self, text)?;
        // There is no board without a king, so the last one stays.
        let board = forced.result.clone().unwrap_or_else(|_| self.board().clone());
        self.ended = forced.result.err().map(|loser| Outcome::KingLost { winner: !loser });
        self.legal = legal_moves(&board);
        self.positions.push(board);
        self.moves.push(Played {
            by,
            from: forced.from,
            to: forced.to,
            uci: forced.uci,
            san: forced.san,
            shown: forced.shown,
            new: forced.new,
            piece: forced.piece,
            captured: forced.captured,
            more: forced.more,
            special: forced.promotion.map_or(Special::None, Special::Promotion),
            legal: false,
        });
        Ok(Some(if forced.new {
            format!("{text} is illegal: there was no such {}, so a new one appeared", self.board().name(forced.piece))
        } else {
            why
        }))
    }

    /// Takes back one move (or a resignation). `false` at the start.
    pub fn undo(&mut self) -> bool {
        if matches!(self.ended.take(), Some(Outcome::Resignation { .. })) {
            return true;
        }
        if self.moves.pop().is_none() {
            return false;
        }
        self.positions.pop();
        self.legal = legal_moves(self.board());
        true
    }

    pub fn resign(&mut self, who: Color) {
        if self.outcome().is_none() {
            self.ended = Some(Outcome::Resignation { winner: !who });
        }
    }

    /// Whether a piece of `side` could go from one square to the other on an emptier board. `before`
    /// are steps taken first, so that a plan can continue where another arrow ended.
    pub fn reaches(&self, side: Color, before: &[(Square, Square)], from: Square, to: Square) -> bool {
        let Some((piece, _)) = self.board().on(origin(before, from)).filter(|(_, color)| *color == side && from != to) else {
            return false;
        };
        let (files, ranks) = step(from, to);
        let (f, r) = (files.abs(), ranks.abs());
        match piece {
            Piece::Knight => (f, r) == (1, 2) || (f, r) == (2, 1),
            Piece::Bishop => f == r,
            Piece::Rook => f == 0 || r == 0,
            Piece::Queen => f == r || f == 0 || r == 0,
            Piece::King => f.max(r) == 1 || (r == 0 && f == 2),
            Piece::Pawn => {
                let ahead = if side == Color::White { ranks } else { -ranks };
                let home = if side == Color::White { Rank::Second } else { Rank::Seventh };
                (ahead == 1 && f <= 1) || (ahead == 2 && f == 0 && from.rank() == home)
            }
            Piece::Fairy(_) => self.board().kind(piece).is_some_and(|kind| match kind.rule {
                Rule::Drawn => kind.arrow(side, (files, ranks), false).is_some(),
                // One step, or any number of jumps.
                rule => {
                    let forward = if side == Color::White { ranks } else { -ranks };
                    let jumps = f % 2 == 0 && r % 2 == 0 && (f + r) % 4 == 0;
                    ((f, r) == (1, 1) || jumps) && (rule == Rule::Crowned || (forward > 0 && f <= r))
                }
            }),
        }
    }

    /// How the arrow of a fairy piece runs, as it was drawn: the squares it turns at and its end, counted
    /// from `from` in files and ranks. `None` for a chess piece, or where the piece can't go.
    pub fn arrow(&self, before: &[(Square, Square)], from: Square, to: Square) -> Option<Vec<kind::Step>> {
        let (piece, side) = self.board().on(origin(before, from))?;
        let kind = self.board().kind(piece)?;
        if kind.rule != Rule::Drawn {
            let jumps = self.legal.iter().find(|l| (l.mv.from, l.mv.to) == (from, to)).and_then(|l| l.mv.jumps)?;
            return Some(jumps.landings().iter().map(|s| step(from, *s)).collect());
        }
        kind.arrow(side, step(from, to), self.board().color_on(to) == Some(!side))
    }

    /// Fairy pieces in this game that look or draw their arrows differently now. What they can do stays.
    pub fn restyle(&mut self, kinds: &[Kind]) {
        let now: Kinds = (self.start().kinds().iter())
            .map(|old| kinds.iter().find(|k| k.letter == old.letter && k.moves_like(old)).unwrap_or(old).clone())
            .collect();
        if now != *self.start().kinds() {
            self.positions.iter_mut().for_each(|p| p.set_kinds(now.clone()));
        }
    }

    /// Why an engine with this skill can't play or judge the position.
    pub fn beyond(&self, skill: Skill) -> Option<String> {
        self.positions[self.followed_from(skill)..].iter().find_map(|p| skill.misses(p))
    }

    /// Why it can't judge the whole game.
    pub fn unreviewable(&self, skill: Skill) -> Option<String> {
        skill.misses_any(self.start().kinds()).or_else(|| self.positions.iter().find_map(|p| skill.misses_crowd(p)))
    }

    /// From which position on an engine can follow every move.
    fn followed_from(&self, skill: Skill) -> usize {
        let illegal = self.moves.iter().rposition(|m| !m.legal).map_or(0, |i| i + 1);
        let beyond = self.positions.iter().rposition(|p| skill.misses(p).is_some());
        illegal.max(beyond.map_or(0, |i| (i + 1).min(self.moves.len())))
    }

    /// Every position so far, the start first.
    pub fn positions(&self) -> &[Board] {
        &self.positions
    }

    /// What `by` has taken in this game, most valuable first.
    pub fn taken(&self, by: Color) -> Vec<Piece> {
        let mut out: Vec<_> = self.moves.iter().filter(|m| m.by == by).flat_map(|m| m.captured.iter().chain(&m.more)).copied().collect();
        out.sort_by_key(|p| std::cmp::Reverse((self.board().value(*p), *p)));
        out
    }

    /// How many points of material `side` is ahead (negative: behind). Counted on the board, so
    /// promotions and unequal starting positions are included.
    pub fn lead(&self, side: Color) -> i32 {
        let points = |color| -> i32 { self.board().pieces().filter(|p| p.2 == color).map(|p| self.board().value(p.1)).sum() };
        points(side) - points(!side)
    }

    /// How often the current position has been on the board, this time included.
    pub fn repetitions(&self) -> usize {
        self.positions.iter().filter(|p| p.same_position(self.board())).count()
    }

    /// Threefold repetition and the fifty-move rule end the game at once, without a claim, so two
    /// machines can't play on forever.
    pub fn outcome(&self) -> Option<Outcome> {
        if self.ended.is_some() {
            return self.ended;
        }
        if self.legal.is_empty() {
            return Some(if self.in_check() {
                Outcome::Checkmate { winner: !self.turn() }
            } else {
                Outcome::Stalemate
            });
        }
        if is_dead(self.board()) {
            Some(Outcome::DeadPosition)
        } else if self.repetitions() >= 3 {
            Some(Outcome::Threefold)
        } else if self.board().halfmove_clock() >= 100 {
            Some(Outcome::FiftyMoves)
        } else {
            None
        }
    }

    pub fn fen(&self) -> String {
        self.board().to_string()
    }

    pub fn is_standard_start(&self) -> bool {
        *self.start() == Board::default()
    }

    /// The UCI `position` command. It carries the moves, so engines see repetitions too.
    pub fn uci_position(&self, skill: Skill) -> String {
        // No engine follows an illegal move, so it gets the position after the last one.
        let from = self.followed_from(skill);
        let mut out = if from == 0 && self.is_standard_start() {
            "position startpos".to_owned()
        } else {
            format!("position fen {}", self.positions[from])
        };
        if from < self.moves.len() {
            out.push_str(" moves");
            for m in &self.moves[from..] {
                out.push(' ');
                out.push_str(&m.uci);
            }
        }
        out
    }

    /// `1. e4 e5 2. Nf3`, or `12... Kd8 13. Qe2` from a position with Black to move. For agents: it
    /// doesn't tell which moves were illegal.
    pub fn movetext(&self) -> String {
        Self::movetext_of(&self.moves, self.start().fullmove_number())
    }

    pub fn movetext_of(moves: &[Played], number: u16) -> String {
        Self::numbered(moves, number, |_, m| m.san.clone())
    }

    /// The first `max` moves of a line an engine expects from here, with their numbered text.
    pub fn line(&self, moves: &[String], max: usize) -> (Vec<Played>, String) {
        let mut game = self.clone();
        for mv in moves.iter().take(max) {
            if game.play(mv).is_err() {
                break;
            }
        }
        let new = game.moves.split_off(self.moves.len());
        let text = Self::movetext_of(&new, self.board().fullmove_number());
        (new, text)
    }

    fn numbered(moves: &[Played], mut number: u16, name: impl Fn(usize, &Played) -> String) -> String {
        let mut out = Vec::new();
        for (i, m) in moves.iter().enumerate() {
            match m.by {
                Color::White => out.push(format!("{number}.")),
                Color::Black if i == 0 => out.push(format!("{number}...")),
                Color::Black => {}
            }
            out.push(name(i, m));
            if m.by == Color::Black {
                number += 1;
            }
        }
        out.join(" ")
    }

    /// A PGN's tags: the seven every file has, `more`, and the start if it isn't the usual one.
    pub(crate) fn tags(&self, white: &str, black: &str, more: &[(&str, String)]) -> String {
        let result = self.outcome().map_or("*", Outcome::score);
        let tag = |name: &str, value: &str| {
            format!("[{name} \"{}\"]\n", value.replace(['\n', '\r'], " ").replace('\\', "\\\\").replace('"', "\\\""))
        };
        let roster = [("Event", "Acrux Games"), ("Site", "?"), ("Date", "????.??.??"), ("Round", "?"), ("White", white), ("Black", black), ("Result", result)];
        let mut out: String = roster.iter().map(|(name, value)| tag(name, value)).collect();
        out.extend(more.iter().map(|(name, value)| tag(name, value)));
        if !self.is_standard_start() {
            out += &(tag("SetUp", "1") + &tag("FEN", &self.start().to_string()));
        }
        out
    }

    pub fn pgn(&self, white: &str, black: &str) -> String {
        let result = self.outcome().map_or("*", Outcome::score);
        let out = self.tags(white, black, &[]);
        let text = Self::numbered(&self.moves, self.start().fullmove_number(), |_, m| {
            // As a PGN comment, with the move in UCI.
            if m.legal { m.shown.clone() } else { format!("{} {{illegal: {}}}", m.shown, m.uci) }
        });
        format!("{out}\n{text}{}{result}\n", if text.is_empty() { "" } else { " " })
    }
}

/// Where the piece stands now that is to go on from `from` after the steps in `before`.
fn origin(before: &[(Square, Square)], from: Square) -> Square {
    before.iter().rev().fold(from, |at, (a, b)| if *b == at { *a } else { at })
}

fn step(from: Square, to: Square) -> kind::Step {
    (to.file() as i8 - from.file() as i8, to.rank() as i8 - from.rank() as i8)
}

fn legal_moves(board: &Board) -> Vec<Legal> {
    let moves = board.moves();
    moves.iter().map(|mv| Legal { mv: *mv, uci: mv.to_string(), san: board.san(*mv, &moves) }).collect()
}

/// No sequence of legal moves can mate: bare kings, one minor piece, or only bishops that all
/// stand on one colour.
fn is_dead(board: &Board) -> bool {
    let rest: Vec<_> = board.pieces().filter(|(_, piece, _)| *piece != Piece::King).collect();
    if rest.iter().any(|(_, piece, _)| !matches!(piece, Piece::Knight | Piece::Bishop)) {
        return false;
    }
    let dark = |square: Square| (square.file() as usize + square.rank() as usize).is_multiple_of(2);
    rest.len() <= 1
        || rest.iter().all(|(square, piece, _)| *piece == Piece::Bishop && dark(*square) == dark(rest[0].0))
}

/// The square a pawn may be taken on en passant right now, if such a capture is legal.
pub fn en_passant_square(game: &Game) -> Option<Square> {
    let square = Square::new(game.board().en_passant()?, Rank::Sixth.relative_to(game.turn()));
    en_passant_captures(game, square).next().map(|_| square)
}

pub fn en_passant_captures(game: &Game, square: Square) -> impl Iterator<Item = &Legal> {
    game.legal.iter().filter(move |l| {
        l.mv.to == square
            && l.mv.from.file() != square.file()
            && game.board().piece_on(l.mv.from) == Some(Piece::Pawn)
    })
}
