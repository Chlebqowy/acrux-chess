//! A position and the moves in it, for chess pieces and fairy pieces alike. `tests.rs` compares it with
//! cozy-chess and with published counts.

use super::kind::{Kind, Kinds, Piece, Route, Rule, seen};
use cozy_chess::{Color, File, Rank, Square};
use std::fmt::Write;

const KNIGHT: [(i8, i8); 8] = [(1, 2), (2, 1), (2, -1), (1, -2), (-1, -2), (-2, -1), (-2, 1), (-1, 2)];
/// A rook's directions, then a bishop's.
const LINES: [(i8, i8); 8] = [(1, 0), (0, 1), (-1, 0), (0, -1), (1, 1), (-1, 1), (-1, -1), (1, -1)];

/// Castling is the king's two-square step.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Move {
    pub from: Square,
    pub to: Square,
    pub promotion: Option<Piece>,
    /// A checker's capture.
    pub jumps: Option<Jumps>,
}

/// The squares a checker lands on, one after the other.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Jumps {
    squares: [Square; Self::MOST],
    count: usize,
}

impl Jumps {
    const MOST: usize = 12;

    fn none() -> Self {
        Self { squares: [Square::A1; Self::MOST], count: 0 }
    }

    fn and(mut self, square: Square) -> Option<Self> {
        *self.squares.get_mut(self.count)? = square;
        self.count += 1;
        Some(self)
    }

    pub fn landings(&self) -> &[Square] {
        &self.squares[..self.count]
    }

    /// The squares jumped over.
    pub fn over(&self, from: Square) -> impl Iterator<Item = Square> {
        let starts = std::iter::once(from).chain(self.landings().iter().copied());
        starts.zip(self.landings()).filter_map(|(a, b)| middle(a, *b))
    }
}

/// The square between two that are a checker's jump apart.
pub(super) fn middle(a: Square, b: Square) -> Option<Square> {
    let (x, y) = super::step(a, b);
    (x.abs() == 2 && y.abs() == 2).then(|| a.try_offset(x / 2, y / 2)).flatten()
}

/// In UCI. A checker's jumps are listed to the last: `c3e5g7`.
impl std::fmt::Display for Move {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.from)?;
        match &self.jumps {
            Some(jumps) => jumps.landings().iter().try_for_each(|s| write!(f, "{s}"))?,
            None => write!(f, "{}", self.to)?,
        }
        self.promotion.map_or(Ok(()), |p| write!(f, "{p}"))
    }
}

/// Which castlings are still possible later on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Rights {
    pub short: bool,
    pub long: bool,
}

/// One king each, always.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Board {
    squares: [Option<(Piece, Color)>; 64],
    turn: Color,
    rights: [Rights; 2],
    /// Where a pawn just made its two-square step.
    en_passant: Option<File>,
    halfmoves: u16,
    number: u16,
    kinds: Kinds,
}

impl Default for Board {
    fn default() -> Self {
        let mut board = Self::empty(Kinds::default());
        use Piece::{Bishop, King, Knight, Pawn, Queen, Rook};
        for color in Color::ALL {
            for (file, piece) in File::ALL.into_iter().zip([Rook, Knight, Bishop, Queen, King, Bishop, Knight, Rook]) {
                board.set(Square::new(file, Rank::First.relative_to(color)), Some((piece, color)));
                board.set(Square::new(file, Rank::Second.relative_to(color)), Some((Pawn, color)));
            }
        }
        board.rights = [Rights { short: true, long: true }; 2];
        board
    }
}

impl Board {
    /// Without a single piece, so no game can start from it yet.
    pub fn empty(kinds: Kinds) -> Self {
        Self { squares: [None; 64], turn: Color::White, rights: Default::default(), en_passant: None, halfmoves: 0, number: 1, kinds }
    }

    /// `kinds` are the fairy pieces there are; the board keeps those that stand on it. The clocks may
    /// be left out.
    pub fn from_fen(fen: &str, kinds: &[Kind]) -> Result<Self, String> {
        let board = Self::sketch(fen, kinds)?;
        board.check()?;
        Ok(board)
    }

    /// The same for a position that no game could be played from.
    pub fn sketch(fen: &str, kinds: &[Kind]) -> Result<Self, String> {
        let mut fields = fen.split_whitespace();
        let mut board = Self::empty(kinds.iter().cloned().collect());
        board.place(fields.next().unwrap_or_default())?;
        let on_board = |k: &Kind| board.pieces().any(|(_, p, _)| p == k.piece());
        let crowns = |k: &Kind| kinds.iter().any(|man| matches!(man.rule, Rule::Checker { crown } if crown == Some(k.letter)) && on_board(man));
        board.kinds = kinds.iter().filter(|k| on_board(k) || crowns(k)).cloned().collect();
        for kind in board.kinds.iter() {
            kind.check()?;
        }
        board.turn = match fields.next() {
            Some("w") | None => Color::White,
            Some("b") => Color::Black,
            Some(other) => return Err(format!("\"{other}\" doesn't say who is to move: w or b")),
        };
        for c in fields.next().unwrap_or("-").chars().filter(|c| *c != '-') {
            let color = if c.is_ascii_uppercase() { Color::White } else { Color::Black };
            let rights = &mut board.rights[color as usize];
            match c.to_ascii_uppercase() {
                'K' => rights.short = true,
                'Q' => rights.long = true,
                _ => return Err("Castling is given as KQkq; Chess960 castling isn't supported".into()),
            }
        }
        let given = board.rights;
        board.drop_lost_rights();
        if given != board.rights {
            return Err("Castling needs the king on its e-square and the rook in its corner".into());
        }
        if let Some(text) = fields.next().filter(|t| *t != "-") {
            let square = text.parse::<Square>().map_err(|_| format!("\"{text}\" isn't a square"))?;
            let them = !board.turn;
            let there = |rank: Rank| board.on(Square::new(square.file(), rank.relative_to(them)));
            let right = square.rank() == Rank::Third.relative_to(them)
                && there(Rank::Fourth) == Some((Piece::Pawn, them))
                && there(Rank::Third).is_none()
                && there(Rank::Second).is_none();
            if !right {
                return Err(format!("No pawn can have just passed {text}"));
            }
            board.en_passant = Some(square.file());
        }
        let mut number = |usual: u16| {
            fields.next().map_or(Ok(usual), |t| t.parse().map_err(|_| format!("\"{t}\" isn't a number of moves")))
        };
        (board.halfmoves, board.number) = (number(0)?, number(1)?.max(1));
        Ok(board)
    }

    /// Reads a FEN's first field.
    fn place(&mut self, text: &str) -> Result<(), String> {
        let rows: Vec<_> = text.split('/').collect();
        if rows.len() != 8 {
            return Err("A FEN has eight rows, separated by /".into());
        }
        for (row, rank) in rows.into_iter().zip(Rank::ALL.into_iter().rev()) {
            let mut file = 0;
            for c in row.chars() {
                if let Some(empty) = c.to_digit(10) {
                    file += empty as usize;
                    continue;
                }
                let piece = self.named(c.to_ascii_uppercase()).ok_or_else(|| format!("No piece has the letter {c}"))?;
                let color = if c.is_ascii_uppercase() { Color::White } else { Color::Black };
                let at = File::try_index(file).ok_or_else(|| format!("Row {rank} is too long"))?;
                self.set(Square::new(at, rank), Some((piece, color)));
                file += 1;
            }
            if file != 8 {
                return Err(format!("Row {rank} doesn't have eight squares"));
            }
        }
        Ok(())
    }

    /// Whether a game can go on from here.
    pub fn check(&self) -> Result<(), String> {
        for color in Color::ALL {
            if self.count(color, Piece::King) != 1 {
                return Err(format!("{} needs exactly one king", super::color_name(color)));
            }
        }
        if self.pieces().any(|(s, p, _)| p == Piece::Pawn && matches!(s.rank(), Rank::First | Rank::Eighth)) {
            return Err("A pawn can't stand on the first or last row".into());
        }
        if self.king(!self.turn).is_some_and(|king| self.attacked(king, self.turn)) {
            let (us, them) = (super::color_name(self.turn), super::color_name(!self.turn));
            return Err(format!("{them} is in check although {us} is to move"));
        }
        Ok(())
    }

    pub fn on(&self, square: Square) -> Option<(Piece, Color)> {
        self.squares[square as usize]
    }

    pub fn piece_on(&self, square: Square) -> Option<Piece> {
        self.on(square).map(|(piece, _)| piece)
    }

    pub fn color_on(&self, square: Square) -> Option<Color> {
        self.on(square).map(|(_, color)| color)
    }

    pub fn set(&mut self, square: Square, to: Option<(Piece, Color)>) {
        self.squares[square as usize] = to;
    }

    pub fn pieces(&self) -> impl Iterator<Item = (Square, Piece, Color)> {
        Square::ALL.into_iter().filter_map(|s| self.on(s).map(|(piece, color)| (s, piece, color)))
    }

    /// Where `color`'s pieces of a kind stand.
    pub fn squares_of(&self, color: Color, piece: Piece) -> Vec<Square> {
        self.pieces().filter(|(_, p, c)| (*p, *c) == (piece, color)).map(|(s, ..)| s).collect()
    }

    pub fn count(&self, color: Color, piece: Piece) -> usize {
        self.pieces().filter(|(_, p, c)| (*p, *c) == (piece, color)).count()
    }

    /// `None` only on a board that is being put together.
    pub fn king(&self, color: Color) -> Option<Square> {
        self.squares.iter().position(|s| *s == Some((Piece::King, color))).map(Square::index)
    }

    pub fn side_to_move(&self) -> Color {
        self.turn
    }

    pub fn set_side_to_move(&mut self, side: Color) {
        self.turn = side;
        self.en_passant = None;
    }

    /// Gives every castling right that a king and a rook at home can have, or none.
    pub fn allow_castling(&mut self, on: bool) {
        self.rights = [Rights { short: on, long: on }; 2];
        self.drop_lost_rights();
    }

    pub fn castle_rights(&self, color: Color) -> Rights {
        self.rights[color as usize]
    }

    pub fn en_passant(&self) -> Option<File> {
        self.en_passant
    }

    pub fn halfmove_clock(&self) -> u16 {
        self.halfmoves
    }

    pub fn fullmove_number(&self) -> u16 {
        self.number
    }

    pub fn kinds(&self) -> &Kinds {
        &self.kinds
    }

    pub(super) fn set_kinds(&mut self, kinds: Kinds) {
        self.kinds = kinds;
    }

    pub fn kind(&self, piece: Piece) -> Option<&Kind> {
        self.kinds.iter().find(|k| k.piece() == piece)
    }

    /// In small letters, like the names of the chess pieces.
    pub fn name(&self, piece: Piece) -> String {
        self.kind(piece).map_or_else(|| piece.name().to_owned(), |k| k.name.to_lowercase())
    }

    pub fn value(&self, piece: Piece) -> i32 {
        match piece {
            Piece::Pawn => 1,
            Piece::Knight | Piece::Bishop => 3,
            Piece::Rook => 5,
            Piece::Queen => 9,
            Piece::King => 0,
            Piece::Fairy(_) => self.kind(piece).map_or(0, Kind::value),
        }
    }

    /// The piece with this capital letter, if it is in the game.
    pub fn named(&self, letter: char) -> Option<Piece> {
        Piece::from_letter(letter).filter(|p| !matches!(p, Piece::Fairy(_)) || self.kind(*p).is_some())
    }

    /// Fairy pieces are standing on it.
    pub fn has_fairies(&self) -> bool {
        !self.kinds.is_empty() && self.pieces().any(|(_, p, _)| matches!(p, Piece::Fairy(_)))
    }

    /// What a pawn can become: also any fairy piece that the game started with, except a checker that would
    /// be stuck there.
    pub fn promotions(&self) -> impl Iterator<Item = Piece> {
        [Piece::Queen, Piece::Knight, Piece::Rook, Piece::Bishop].into_iter().chain(self.kinds.iter().filter(|k| !matches!(k.rule, Rule::Checker { .. })).map(Kind::piece))
    }

    pub fn in_check(&self) -> bool {
        self.king(self.turn).is_some_and(|king| self.attacked(king, !self.turn))
    }

    fn rule(&self, piece: Piece) -> Rule {
        self.kind(piece).map_or(Rule::Drawn, |k| k.rule)
    }

    /// What a piece is once it stands on `to`: a checker may be crowned.
    pub fn crowned(&self, piece: Piece, side: Color, to: Square) -> Piece {
        match self.rule(piece) {
            Rule::Checker { crown: Some(crown) } if to.rank() == Rank::Eighth.relative_to(side) => {
                self.named(crown).unwrap_or(piece)
            }
            _ => piece,
        }
    }

    /// The diagonals a checker may use. None for any other piece.
    fn checker_ways(&self, piece: Piece, side: Color) -> &'static [(i8, i8)] {
        match (self.rule(piece), side) {
            (Rule::Drawn, _) => &[],
            (Rule::Crowned, _) => &[(1, 1), (-1, 1), (1, -1), (-1, -1)],
            (Rule::Checker { .. }, Color::White) => &[(1, 1), (-1, 1)],
            (Rule::Checker { .. }, Color::Black) => &[(1, -1), (-1, -1)],
        }
    }

    /// Every capture of the checker on `from`, each played to its end. `prey` is taken for an enemy piece
    /// whatever stands there.
    fn jumps(&self, from: Square, prey: Option<Square>) -> Vec<Jumps> {
        let mut out = Vec::new();
        if let Some((piece, us)) = self.on(from)
            && !self.checker_ways(piece, us).is_empty()
        {
            self.jump_on(from, from, (piece, us), prey, Jumps::none(), &mut out);
        }
        out
    }

    fn jump_on(&self, from: Square, at: Square, who: (Piece, Color), prey: Option<Square>, so_far: Jumps, out: &mut Vec<Jumps>) {
        let (piece, us) = who;
        let mut ended = true;
        // Being crowned ends the move.
        let stops = so_far.count > 0 && self.crowned(piece, us, at) != piece;
        for (x, y) in self.checker_ways(piece, us).iter().filter(|_| !stops) {
            let (Some(over), Some(to)) = (at.try_offset(*x, *y), at.try_offset(2 * x, 2 * y)) else { continue };
            let enemy = self.color_on(over) == Some(!us) || prey == Some(over);
            // What was jumped over stays in the way until the end, and can't be jumped over twice.
            let free = (to == from || self.on(to).is_none()) && prey != Some(to);
            if !enemy || !free || so_far.over(from).any(|s| s == over) {
                continue;
            }
            if let Some(next) = so_far.and(to) {
                ended = false;
                self.jump_on(from, to, who, prey, next, out);
            }
        }
        if ended && so_far.count > 0 {
            out.push(so_far);
        }
    }

    /// No piece in the way.
    fn is_open(&self, from: Square, route: &Route, side: Color) -> bool {
        route.jumps
            || route.steps[..route.steps.len() - 1].iter().all(|step| {
                let (x, y) = seen(side, *step);
                from.try_offset(x, y).is_some_and(|s| s == from || self.on(s).is_none())
            })
    }

    /// Whether `by` could take on `square`, en passant aside.
    pub fn attacked(&self, square: Square, by: Color) -> bool {
        let at = |x, y| square.try_offset(x, y).and_then(|s| self.on(s));
        let near = |(x, y): (i8, i8), piece| at(x, y) == Some((piece, by));
        let back = if by == Color::White { -1 } else { 1 };
        if near((-1, back), Piece::Pawn)
            || near((1, back), Piece::Pawn)
            || KNIGHT.into_iter().any(|step| near(step, Piece::Knight))
            || LINES.into_iter().any(|step| near(step, Piece::King))
        {
            return true;
        }
        for (n, (x, y)) in LINES.into_iter().enumerate() {
            let slider = if n < 4 { Piece::Rook } else { Piece::Bishop };
            let first = (1..8).map_while(|n| square.try_offset(x * n, y * n)).find_map(|s| self.on(s));
            if first.is_some_and(|(piece, color)| color == by && (piece == slider || piece == Piece::Queen)) {
                return true;
            }
        }
        !self.kinds.is_empty()
            && self.pieces().filter(|(_, _, color)| *color == by).any(|(from, piece, _)| {
                if self.rule(piece) != Rule::Drawn {
                    return self.jumps(from, Some(square)).iter().any(|j| j.over(from).any(|s| s == square));
                }
                let to = super::step(from, square);
                self.kind(piece).is_some_and(|kind| {
                    kind.captures().iter().any(|r| r.end() == seen(by, to) && self.is_open(from, r, by))
                })
            })
    }

    /// Where the piece on `from` could go if its own king's safety didn't matter, castling aside.
    pub fn reach(&self, from: Square) -> Vec<Square> {
        let Some((piece, us)) = self.on(from) else { return Vec::new() };
        let mut out = Vec::new();
        let free = |s: Square| self.color_on(s) != Some(us);
        match piece {
            Piece::Pawn => {
                let ahead = if us == Color::White { 1 } else { -1 };
                let steps = if from.rank() == Rank::Second.relative_to(us) { 2 } else { 1 };
                out.extend((1..=steps).map_while(|n| from.try_offset(0, n * ahead).filter(|s| self.on(*s).is_none())));
                let passed = self
                    .en_passant
                    .filter(|_| us == self.turn)
                    .map(|file| Square::new(file, Rank::Sixth.relative_to(us)));
                let takes = |s: &Square| self.color_on(*s) == Some(!us) || Some(*s) == passed;
                out.extend([-1, 1].into_iter().filter_map(|x| from.try_offset(x, ahead)).filter(takes));
            }
            Piece::Knight => out.extend(KNIGHT.into_iter().filter_map(|(x, y)| from.try_offset(x, y)).filter(|s| free(*s))),
            Piece::King => out.extend(LINES.into_iter().filter_map(|(x, y)| from.try_offset(x, y)).filter(|s| free(*s))),
            Piece::Bishop | Piece::Rook | Piece::Queen => {
                let lines = match piece {
                    Piece::Rook => &LINES[..4],
                    Piece::Bishop => &LINES[4..],
                    _ => &LINES[..],
                };
                for (x, y) in lines {
                    for square in (1..8).map_while(|n| from.try_offset(x * n, y * n)) {
                        if free(square) {
                            out.push(square);
                        }
                        if self.on(square).is_some() {
                            break;
                        }
                    }
                }
            }
            Piece::Fairy(_) => {
                let Some(kind) = self.kind(piece) else { return out };
                if kind.rule != Rule::Drawn {
                    let ways = self.checker_ways(piece, us).iter();
                    out.extend(ways.filter_map(|(x, y)| from.try_offset(*x, *y)).filter(|s| self.on(*s).is_none()));
                    out.extend(self.jumps(from, None).iter().filter_map(|j| j.landings().last()));
                    return out;
                }
                for (routes, takes) in [(&kind.moves[..], false), (kind.captures(), true)] {
                    for route in routes {
                        let (x, y) = seen(us, route.end());
                        let Some(to) = from.try_offset(x, y) else { continue };
                        let fits = if takes { self.color_on(to) == Some(!us) } else { self.on(to).is_none() };
                        if fits && !out.contains(&to) && self.is_open(from, route, us) {
                            out.push(to);
                        }
                    }
                }
            }
        }
        out
    }

    /// Every legal move.
    pub fn moves(&self) -> Vec<Move> {
        let us = self.turn;
        let mut out = Vec::new();
        for (from, piece, _) in self.pieces().filter(|(_, _, color)| *color == us) {
            let mut to = self.reach(from);
            if self.rule(piece) != Rule::Drawn {
                let jumps = self.jumps(from, None);
                out.extend(jumps.into_iter().filter_map(|j| {
                    let mv = Move { from, to: *j.landings().last()?, promotion: None, jumps: Some(j) };
                    let king = j.over(from).any(|s| self.piece_on(s) == Some(Piece::King));
                    (!king && !self.exposes_king(mv)).then_some(mv)
                }));
                to.retain(|s| super::step(from, *s).1.abs() == 1);
            }
            for to in to {
                let mv = Move { from, to, promotion: None, jumps: None };
                if self.on(to).is_some_and(|(piece, _)| piece == Piece::King) || self.exposes_king(mv) {
                    continue;
                }
                if piece == Piece::Pawn && to.rank() == Rank::Eighth.relative_to(us) {
                    out.extend(self.promotions().map(|p| Move { promotion: Some(p), ..mv }));
                } else {
                    out.push(mv);
                }
            }
        }
        for short in [true, false] {
            if self.why_no_castling(us, short).is_none() {
                let home = Rank::First.relative_to(us);
                let to = Square::new(if short { File::G } else { File::C }, home);
                out.push(Move { from: Square::new(File::E, home), to, promotion: None, jumps: None });
            }
        }
        out
    }

    fn exposes_king(&self, mv: Move) -> bool {
        let mut next = self.clone();
        next.play(mv);
        next.king(self.turn).is_none_or(|king| next.attacked(king, !self.turn))
    }

    /// `None` if `us`, who is to move, can castle on that side.
    pub fn why_no_castling(&self, us: Color, short: bool) -> Option<Obstacle> {
        let rights = self.castle_rights(us);
        if !(if short { rights.short } else { rights.long }) {
            return Some(Obstacle::Lost);
        }
        let home = Rank::First.relative_to(us);
        let files: &[File] = if short { &[File::F, File::G] } else { &[File::B, File::C, File::D] };
        let blockers: Vec<_> = files.iter().map(|f| Square::new(*f, home)).filter(|s| self.on(*s).is_some()).collect();
        if !blockers.is_empty() {
            return Some(Obstacle::Pieces(blockers));
        }
        if self.in_check() {
            return Some(Obstacle::Check);
        }
        let path = if short { [File::F, File::G] } else { [File::D, File::C] };
        path.into_iter().map(|f| Square::new(f, home)).find(|s| self.attacked(*s, !us)).map(Obstacle::Attacked)
    }

    /// Plays a move that is known to be legal, or at least to have a piece.
    pub fn play(&mut self, mv: Move) {
        let Some((piece, us)) = self.squares[mv.from as usize].take() else { return };
        let mut taken = self.on(mv.to).is_some();
        for square in mv.jumps.iter().flat_map(|j| j.over(mv.from)) {
            self.set(square, None);
            taken = true;
        }
        self.set(mv.to, Some((mv.promotion.unwrap_or_else(|| self.crowned(piece, us, mv.to)), us)));
        let files = mv.to.file() as i8 - mv.from.file() as i8;
        if piece == Piece::King && files.abs() == 2 {
            let (corner, beside) = if files > 0 { (File::H, File::F) } else { (File::A, File::D) };
            let rook = self.squares[Square::new(corner, mv.from.rank()) as usize].take();
            self.set(Square::new(beside, mv.from.rank()), rook);
        }
        if piece == Piece::Pawn && files != 0 && !taken {
            self.set(Square::new(mv.to.file(), mv.from.rank()), None);
        }
        let ranks = mv.to.rank() as i8 - mv.from.rank() as i8;
        self.en_passant = (piece == Piece::Pawn && ranks.abs() == 2).then(|| mv.to.file());
        self.drop_lost_rights();
        self.pass(piece == Piece::Pawn || taken);
    }

    /// The other side is to move. `resets`: something happened that can't be undone.
    pub(super) fn pass(&mut self, resets: bool) {
        self.halfmoves = if resets { 0 } else { self.halfmoves.saturating_add(1) };
        self.number = self.number.saturating_add(u16::from(self.turn == Color::Black));
        self.turn = !self.turn;
    }

    pub(super) fn forget_en_passant(&mut self) {
        self.en_passant = None;
    }

    /// Castling is over once the king or the rook isn't at home. A piece that comes back finds the
    /// right gone, since this is called after every move.
    pub(super) fn drop_lost_rights(&mut self) {
        for color in Color::ALL {
            let home = |file| self.on(Square::new(file, Rank::First.relative_to(color)));
            let king = home(File::E) == Some((Piece::King, color));
            let rook = |file| king && home(file) == Some((Piece::Rook, color));
            let (short, long) = (rook(File::H), rook(File::A));
            let rights = &mut self.rights[color as usize];
            rights.short &= short;
            rights.long &= long;
        }
    }

    /// The same position with the other side to move. `None` while in check.
    pub fn null_move(&self) -> Option<Self> {
        (!self.in_check()).then(|| Self { turn: !self.turn, en_passant: None, ..self.clone() })
    }

    /// For repetitions: the clocks don't count, and en passant only if it can be played.
    pub fn same_position(&self, other: &Self) -> bool {
        let passing = |b: &Self| b.en_passant.filter(|_| b.can_take_en_passant());
        self.squares == other.squares
            && self.turn == other.turn
            && self.rights == other.rights
            && (self.en_passant == other.en_passant || passing(self) == passing(other))
    }

    fn can_take_en_passant(&self) -> bool {
        self.moves().iter().any(|mv| {
            self.piece_on(mv.from) == Some(Piece::Pawn) && mv.from.file() != mv.to.file() && self.on(mv.to).is_none()
        })
    }

    /// The pieces, who is to move and the castling rights.
    pub fn key(&self) -> String {
        let mut out = String::new();
        for rank in Rank::ALL.into_iter().rev() {
            let mut empty = 0;
            for file in File::ALL {
                let Some((piece, color)) = self.on(Square::new(file, rank)) else {
                    empty += 1;
                    continue;
                };
                if empty > 0 {
                    let _ = write!(out, "{empty}");
                    empty = 0;
                }
                let letter = piece.letter();
                out.push(if color == Color::White { letter } else { letter.to_ascii_lowercase() });
            }
            if empty > 0 {
                let _ = write!(out, "{empty}");
            }
            if rank != Rank::First {
                out.push('/');
            }
        }
        out += if self.turn == Color::White { " w " } else { " b " };
        let [white, black] = self.rights;
        let rights = [(white.short, 'K'), (white.long, 'Q'), (black.short, 'k'), (black.long, 'q')];
        let before = out.len();
        out.extend(rights.into_iter().filter(|r| r.0).map(|r| r.1));
        if out.len() == before {
            out.push('-');
        }
        out
    }

    /// The move in SAN. `legal` are all legal moves here.
    pub fn san(&self, mv: Move, legal: &[Move]) -> String {
        let piece = self.piece_on(mv.from).unwrap_or(Piece::Pawn);
        let files = mv.to.file() as i8 - mv.from.file() as i8;
        let mut out = String::new();
        if piece == Piece::King && files.abs() == 2 {
            out += if files > 0 { "O-O" } else { "O-O-O" };
        } else {
            let takes = mv.jumps.is_some() || self.on(mv.to).is_some() || (piece == Piece::Pawn && files != 0);
            if piece == Piece::Pawn {
                if takes {
                    let _ = write!(out, "{}", mv.from.file());
                }
            } else {
                out.push(piece.letter());
                let others: Vec<_> = legal
                    .iter()
                    .filter(|l| l.to == mv.to && l.from != mv.from && self.piece_on(l.from) == Some(piece))
                    .map(|l| l.from)
                    .collect();
                if !others.is_empty() {
                    let file = others.iter().any(|s| s.file() == mv.from.file());
                    let rank = others.iter().any(|s| s.rank() == mv.from.rank());
                    if !file || rank {
                        let _ = write!(out, "{}", mv.from.file());
                    }
                    if file {
                        let _ = write!(out, "{}", mv.from.rank());
                    }
                }
            }
            if takes {
                out.push('x');
            }
            match &mv.jumps {
                Some(jumps) => {
                    let all: Vec<_> = jumps.landings().iter().map(Square::to_string).collect();
                    out += &all.join("x");
                }
                None => {
                    let _ = write!(out, "{}", mv.to);
                }
            }
            if let Some(promotion) = mv.promotion {
                let _ = write!(out, "={}", promotion.letter());
            }
        }
        let mut next = self.clone();
        next.play(mv);
        if next.in_check() {
            out.push(if next.moves().is_empty() { '#' } else { '+' });
        }
        out
    }
}

/// Why a side can't castle.
pub enum Obstacle {
    /// The king or the rook has moved, or the rook was taken.
    Lost,
    Pieces(Vec<Square>),
    Check,
    /// The king would cross or land on it.
    Attacked(Square),
}

/// As a FEN.
impl std::fmt::Display for Board {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} ", self.key())?;
        match self.en_passant {
            Some(file) => write!(f, "{}", Square::new(file, Rank::Sixth.relative_to(self.turn)))?,
            None => f.write_str("-")?,
        }
        write!(f, " {} {}", self.halfmoves, self.number)
    }
}
