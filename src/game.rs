//! The board and its rules. [`Game::play`] is the only way a move reaches the board, whoever made
//! it, so nothing illegal can be played.

use cozy_chess::util::{display_san_move, display_uci_move, parse_san_move};
use cozy_chess::{BitBoard, Board, Color, File, Move, Piece, Rank, Square};

mod explain;
mod illegal;
#[cfg(test)]
mod tests;

/// Marks an illegal move in a PGN, as a PGN comment.
const ILLEGAL: &str = " {illegal}";

/// A legal move with its two spellings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Legal {
    /// cozy-chess's own form: castling is the king taking its rook.
    pub mv: Move,
    /// Standard UCI: castling is the king's two-square step (`e1g1`).
    pub uci: String,
    pub san: String,
}

impl Legal {
    /// Where the piece visibly lands (the king's square when castling).
    pub fn to(&self) -> Square {
        self.uci[2..4].parse().unwrap_or(self.mv.to)
    }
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

pub fn piece_name(piece: Piece) -> &'static str {
    match piece {
        Piece::Pawn => "pawn",
        Piece::Knight => "knight",
        Piece::Bishop => "bishop",
        Piece::Rook => "rook",
        Piece::Queen => "queen",
        Piece::King => "king",
    }
}

pub fn piece_value(piece: Piece) -> i32 {
    match piece {
        Piece::Pawn => 1,
        Piece::Knight | Piece::Bishop => 3,
        Piece::Rook => 5,
        Piece::Queen => 9,
        Piece::King => 0,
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
        let fen = fen.trim();
        let board = Board::from_fen(fen, false).map_err(|e| format!("Not a valid position: {e}"))?;
        // Chess960 set-ups need a different castling notation than the one used here.
        for color in Color::ALL {
            let rights = board.castle_rights(color);
            if (rights.short.is_some() || rights.long.is_some())
                && (board.king(color).file() != File::E
                    || rights.short.is_some_and(|f| f != File::H)
                    || rights.long.is_some_and(|f| f != File::A))
            {
                return Err("Chess960 castling isn't supported".into());
            }
        }
        Ok(Self::from_board(board))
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
        let to = |legal: &[Legal]| legal.iter().filter(|l| l.mv.from == from).map(Legal::to).collect();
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
        !self.board().checkers().is_empty()
    }

    /// Finds the legal move `text` names, in UCI (`e1g1`, `e7e8q`) or SAN (`O-O`, `exd6`, `e8=Q`),
    /// or says why there is none.
    pub fn find(&self, text: &str) -> Result<Legal, String> {
        let raw = text.trim().trim_end_matches(['.', ',', ';', '!', '?']);
        let lower = raw.to_ascii_lowercase();
        if let Some(found) = self.legal.iter().find(|l| l.uci == lower) {
            return Ok(found.clone());
        }
        let bare = |s: &str| s.replace(['+', '#', 'x', '='], "");
        let san = if lower.starts_with("0-0") || lower.starts_with("o-o") {
            raw.replace(['0', 'o'], "O")
        } else {
            raw.replace('-', "")
        };
        if let Some(found) = self.legal.iter().find(|l| bare(&l.san) == bare(&san)) {
            return Ok(found.clone());
        }
        // Over-specified SAN, such as `Ng1f3` where `Nf3` is enough.
        if let Ok(mv) = parse_san_move(self.board(), &san)
            && let Some(found) = self.legal.iter().find(|l| l.mv == mv)
        {
            return Ok(found.clone());
        }
        Err(explain::why_illegal(self, raw, &san))
    }

    /// Plays the move `text` names if it is legal; otherwise changes nothing and says why not.
    pub fn play(&mut self, text: &str) -> Result<&Played, String> {
        if let Some(outcome) = self.outcome() {
            return Err(format!("The game is over: {}", outcome.text()));
        }
        let legal = self.find(text)?;
        let before = self.board().clone();
        let mut after = before.clone();
        after.try_play(legal.mv).map_err(|_| format!("{} is illegal", legal.san))?;

        let by = before.side_to_move();
        let piece = before.piece_on(legal.mv.from).unwrap_or(Piece::Pawn);
        let castles = before.color_on(legal.mv.to) == Some(by);
        let mut captured = if castles { None } else { before.piece_on(legal.mv.to) };
        let special = if castles {
            if legal.mv.to.file() > legal.mv.from.file() { Special::CastleShort } else { Special::CastleLong }
        } else if let Some(promotion) = legal.mv.promotion {
            Special::Promotion(promotion)
        } else if piece == Piece::Pawn && captured.is_none() && legal.mv.from.file() != legal.mv.to.file() {
            captured = Some(Piece::Pawn);
            Special::EnPassant(Square::new(legal.mv.to.file(), legal.mv.from.rank()))
        } else {
            Special::None
        };

        let to = legal.to();
        self.legal = legal_moves(&after);
        self.positions.push(after);
        self.moves.push(Played { by, from: legal.mv.from, to, uci: legal.uci, shown: legal.san.clone(), san: legal.san, new: false, piece, captured, special, legal: true });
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
            special: forced.promotion.map_or(Special::None, Special::Promotion),
            legal: false,
        });
        Ok(Some(if forced.new {
            format!("{text} is illegal: there was no such {}, so a new one appeared", piece_name(forced.piece))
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
        let start = before.iter().rev().fold(from, |at, (a, b)| if *b == at { *a } else { at });
        let board = self.board();
        if from == to || board.color_on(start) != Some(side) {
            return false;
        }
        let Some(piece) = board.piece_on(start) else { return false };
        let files = to.file() as i8 - from.file() as i8;
        let ranks = to.rank() as i8 - from.rank() as i8;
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
        }
    }

    /// What `by` has taken in this game, most valuable first.
    pub fn taken(&self, by: Color) -> Vec<Piece> {
        let mut out: Vec<_> = self.moves.iter().filter(|m| m.by == by).filter_map(|m| m.captured).collect();
        out.sort_by_key(|p| std::cmp::Reverse((piece_value(*p), *p as usize)));
        out
    }

    /// How many points of material `side` is ahead (negative: behind). Counted on the board, so
    /// promotions and unequal starting positions are included.
    pub fn lead(&self, side: Color) -> i32 {
        let points = |color| -> i32 {
            Piece::ALL.into_iter().map(|p| piece_value(p) * self.board().colored_pieces(color, p).len() as i32).sum()
        };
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
    pub fn uci_position(&self) -> String {
        // No engine follows an illegal move, so it gets the position after the last one.
        let from = self.moves.iter().rposition(|m| !m.legal).map_or(0, |i| i + 1);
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

    pub fn pgn(&self, white: &str, black: &str) -> String {
        let result = self.outcome().map_or("*", Outcome::score);
        let tag = |name: &str, value: &str| {
            format!("[{name} \"{}\"]\n", value.replace('\\', "\\\\").replace('"', "\\\""))
        };
        let mut out = tag("Event", "Acrux Chess") + &tag("White", white) + &tag("Black", black) + &tag("Result", result);
        if !self.is_standard_start() {
            out += &(tag("SetUp", "1") + &tag("FEN", &self.start().to_string()));
        }
        let text = Self::numbered(&self.moves, self.start().fullmove_number(), |_, m| {
            format!("{}{}", m.shown, if m.legal { "" } else { ILLEGAL })
        });
        format!("{out}\n{text}{}{result}\n", if text.is_empty() { "" } else { " " })
    }
}

fn legal_moves(board: &Board) -> Vec<Legal> {
    let mut out = Vec::new();
    board.generate_moves(|moves| {
        out.extend(moves.into_iter().map(|mv| Legal {
            mv,
            uci: display_uci_move(board, mv).to_string(),
            san: display_san_move(board, mv).to_string(),
        }));
        false
    });
    out
}

/// No sequence of legal moves can mate: bare kings, one minor piece, or only bishops that all
/// stand on one colour.
fn is_dead(board: &Board) -> bool {
    if !(board.pieces(Piece::Pawn) | board.pieces(Piece::Rook) | board.pieces(Piece::Queen)).is_empty() {
        return false;
    }
    let (knights, bishops) = (board.pieces(Piece::Knight), board.pieces(Piece::Bishop));
    if knights.len() + bishops.len() <= 1 {
        return true;
    }
    knights.is_empty()
        && ((bishops & BitBoard::DARK_SQUARES).is_empty() || (bishops & BitBoard::LIGHT_SQUARES).is_empty())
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
