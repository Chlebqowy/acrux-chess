//! The kinds of pieces: the six of chess, and fairy pieces, whose moves someone drew.

use cozy_chess::Color;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::Arc;

/// Files to the right and ranks forward, seen from White. Black's are mirrored: forward is down.
pub type Step = (i8, i8);

/// How far from its square a piece can go.
pub const REACH: i8 = 7;

/// Letters a fairy piece can have. The others mean something in a move's notation.
pub const LETTERS: &str = "ACDEFGHJLMSTUVWYZ";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Piece {
    Pawn,
    Knight,
    Bishop,
    Rook,
    Queen,
    King,
    /// By its letter, a capital. What it can do is in the board's [`Kinds`].
    Fairy(u8),
}

impl Piece {
    pub const ALL: [Self; 6] = [Self::Pawn, Self::Knight, Self::Bishop, Self::Rook, Self::Queen, Self::King];

    /// A capital.
    pub fn letter(self) -> char {
        match self {
            Self::Pawn => 'P',
            Self::Knight => 'N',
            Self::Bishop => 'B',
            Self::Rook => 'R',
            Self::Queen => 'Q',
            Self::King => 'K',
            Self::Fairy(letter) => letter.into(),
        }
    }

    /// Any letter that isn't a chess piece's is taken for a fairy piece's.
    pub fn from_letter(letter: char) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|p| p.letter() == letter)
            .or_else(|| LETTERS.contains(letter).then_some(Self::Fairy(letter as u8)))
    }

    /// `Fairy` has its name in its [`Kind`].
    pub fn name(self) -> &'static str {
        match self {
            Self::Pawn => "pawn",
            Self::Knight => "knight",
            Self::Bishop => "bishop",
            Self::Rook => "rook",
            Self::Queen => "queen",
            Self::King => "king",
            Self::Fairy(_) => "piece",
        }
    }
}

/// As in UCI and in a FEN's black pieces.
impl std::fmt::Display for Piece {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.letter().to_ascii_lowercase())
    }
}

/// One way to one square, step by step as it was drawn. Arrows follow it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Route {
    /// The squares passed, the target last.
    pub steps: Vec<Step>,
    /// Pieces on the squares passed don't matter.
    pub jumps: bool,
}

impl Route {
    pub fn end(&self) -> Step {
        self.steps.last().copied().unwrap_or_default()
    }

    /// Along a queen's line it passes the squares in between; elsewhere there are none.
    pub fn straight(to: Step) -> Self {
        Self { steps: between((0, 0), to), jumps: false }
    }

    fn is_valid(&self) -> bool {
        let inside = |(x, y): &Step| x.abs() <= REACH && y.abs() <= REACH && (*x, *y) != (0, 0);
        !self.steps.is_empty() && self.steps.len() <= 64 && self.steps.iter().all(inside)
    }

    pub fn map(&self, turn: impl Fn(Step) -> Step) -> Self {
        Self { steps: self.steps.iter().copied().map(turn).collect(), jumps: self.jumps }
    }

    /// Where it turns, and its end.
    pub fn corners(&self) -> Vec<Step> {
        let mut out: Vec<Step> = Vec::new();
        for step in &self.steps {
            let from = out.len().checked_sub(2).map_or((0, 0), |n| out[n]);
            if let Some(last) = out.last_mut() {
                let (a, b) = ((last.0 - from.0, last.1 - from.1), (step.0 - last.0, step.1 - last.1));
                if a.0 * b.1 == a.1 * b.0 && a.0 * b.0 + a.1 * b.1 > 0 {
                    *last = *step;
                    continue;
                }
            }
            out.push(*step);
        }
        out
    }
}

/// The squares after `from` on the way to `to`, which is the last one.
pub fn between(from: Step, to: Step) -> Vec<Step> {
    let (x, y) = (to.0 - from.0, to.1 - from.1);
    let count = x.abs().max(y.abs());
    if x != 0 && y != 0 && x.abs() != y.abs() {
        return vec![to];
    }
    (1..=count).map(|n| (from.0 + x.signum() * n, from.1 + y.signum() * n)).collect()
}

/// What decides where a piece can go.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Rule {
    /// Its routes.
    #[default]
    Drawn,
    /// A man from checkers: diagonally forward by one; it captures by jumping over a piece next to it, and
    /// goes on while it can. Its routes only show that. On the last row it becomes the piece with this letter.
    Checker { crown: Option<char> },
    /// The same, backward too.
    Crowned,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Kind {
    /// A capital among [`LETTERS`].
    pub letter: char,
    pub name: String,
    /// Which of the drawings it has.
    pub look: u8,
    /// Pictures to use instead, for White and Black.
    #[serde(default)]
    pub pictures: [Option<PathBuf>; 2],
    #[serde(default)]
    pub rule: Rule,
    /// `None` leaves it to [`Kind::estimate`].
    pub value: Option<i32>,
    /// If two lead to the same square, arrows follow the first.
    pub moves: Vec<Route>,
    /// `None`: it captures the way it moves.
    pub captures: Option<Vec<Route>>,
}

/// The fairy pieces that take part in a game.
pub type Kinds = Arc<[Kind]>;

impl Kind {
    pub fn piece(&self) -> Piece {
        Piece::Fairy(self.letter as u8)
    }

    pub fn captures(&self) -> &[Route] {
        self.captures.as_ref().unwrap_or(&self.moves)
    }

    pub fn value(&self) -> i32 {
        self.value.unwrap_or_else(|| self.estimate())
    }

    pub fn check(&self) -> Result<(), String> {
        if !LETTERS.contains(self.letter) {
            return Err(format!("A piece can't have the letter {}", self.letter));
        }
        if !self.moves.iter().chain(self.captures()).all(Route::is_valid) {
            return Err(format!("{} has a move that leads nowhere", self.name));
        }
        Ok(())
    }

    /// Points by how many squares it reaches on average, with some of them blocked. The formula is
    /// ours; it gives the chess pieces their usual 3, 3, 5 and 9.
    pub fn estimate(&self) -> i32 {
        let mobility = |routes: &[Route]| {
            let mut best = std::collections::HashMap::<Step, f64>::new();
            for route in routes {
                let (x, y) = route.end();
                let fits = f64::from(8 - x.abs()) * f64::from(8 - y.abs()) / 64.0;
                let open = if route.jumps { 1.0 } else { 0.7_f64.powi(route.steps.len() as i32 - 1) };
                let entry = best.entry((x, y)).or_default();
                *entry = entry.max(fits * open);
            }
            best.values().sum::<f64>()
        };
        let all = (mobility(&self.moves) + mobility(self.captures())) / 2.0;
        (0.38 * all.powf(1.2)).round().max(1.0) as i32
    }

    /// The same moves, whatever the piece is called and looks like.
    pub fn moves_like(&self, other: &Self) -> bool {
        let same = |a: &[Route], b: &[Route]| a.len() == b.len() && a.iter().all(|r| b.contains(r));
        self.rule == other.rule && same(&self.moves, &other.moves) && same(self.captures(), other.captures())
    }

    /// The squares its arrow turns at, and its end, from the piece's square and seen from White.
    pub fn arrow(&self, side: Color, to: Step, takes: bool) -> Option<Vec<Step>> {
        let to = seen(side, to);
        let (first, second) = if takes { (self.captures(), &self.moves[..]) } else { (&self.moves[..], self.captures()) };
        let route = first.iter().chain(second).find(|r| r.end() == to)?;
        Some(route.corners().into_iter().map(|s| seen(side, s)).collect())
    }
}

/// A man and its crown, as in English checkers.
pub fn checkers() -> [Kind; 2] {
    let kind = |name: &str, look, rule, value, ahead: &[i8]| {
        let steps = |n: i8| ahead.iter().flat_map(move |y| [-1, 1].map(|x| (x * n, y * n)));
        Kind {
            letter: 'C',
            name: name.into(),
            look,
            pictures: Default::default(),
            rule,
            value: Some(value),
            moves: steps(1).map(Route::straight).collect(),
            captures: Some(steps(2).map(|to| Route { steps: vec![to], jumps: true }).collect()),
        }
    };
    [
        kind("Checker", 9, Rule::Checker { crown: None }, 2, &[1]),
        kind("Crowned checker", 10, Rule::Crowned, 4, &[1, -1]),
    ]
}

/// Between a side's own view, which routes are drawn in, and White's.
pub fn seen(side: Color, (x, y): Step) -> Step {
    if side == Color::White { (x, y) } else { (x, -y) }
}

/// Ready-made ones to begin with.
pub const MODELS: [&str; 12] = [
    "Rook", "Bishop", "Queen", "Knight", "King", "Pawn", "Knook", "Archbishop", "Amazon", "Camel", "Zebra", "Nightrider",
];

/// The moves and captures of one of [`MODELS`].
pub fn model(name: &str) -> (Vec<Route>, Option<Vec<Route>>) {
    let line = |x: i8, y: i8| (1..=REACH).map(move |n| Route::straight((x * n, y * n)));
    let rook = || around((1, 0)).into_iter().flat_map(move |(x, y)| line(x, y));
    let bishop = || around((1, 1)).into_iter().flat_map(move |(x, y)| line(x, y));
    // The long way first, like a knight's arrow.
    let leap = |x: i8, y: i8| {
        let mut route = Route { steps: between((0, 0), (0, y)), jumps: true };
        route.steps.extend(between((0, y), (x, y)));
        Mirror::Eight.of(&route)
    };
    let moves = match name {
        "Rook" => rook().collect(),
        "Bishop" => bishop().collect(),
        "Queen" => rook().chain(bishop()).collect(),
        "Knight" => leap(1, 2),
        "King" => around((1, 0)).into_iter().chain(around((1, 1))).map(Route::straight).collect(),
        "Pawn" => return (vec![Route::straight((0, 1))], Some(vec![Route::straight((-1, 1)), Route::straight((1, 1))])),
        "Archbishop" => bishop().chain(leap(1, 2)).collect(),
        // Also known as the chancellor.
        "Knook" => rook().chain(leap(1, 2)).collect(),
        "Amazon" => rook().chain(bishop()).chain(leap(1, 2)).collect(),
        "Camel" => leap(1, 3),
        "Zebra" => leap(2, 3),
        "Nightrider" => around((1, 2))
            .into_iter()
            .flat_map(|(x, y)| {
                let all: Vec<_> = (1..).map(|n| (x * n, y * n)).take_while(|(x, y)| x.abs().max(y.abs()) <= REACH).collect();
                (1..=all.len()).map(|n| Route { steps: all[..n].to_vec(), jumps: false }).collect::<Vec<_>>()
            })
            .collect(),
        _ => Vec::new(),
    };
    (moves, None)
}

fn around(step: Step) -> Vec<Step> {
    Mirror::Eight.of(&Route { steps: vec![step], jumps: false }).into_iter().map(|r| r.end()).collect()
}

/// In how many directions a drawn move counts at once.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Mirror {
    One,
    /// Left and right.
    Two,
    /// Turned by quarters.
    Four,
    #[default]
    Eight,
}

impl Mirror {
    pub const ALL: [Self; 4] = [Self::One, Self::Two, Self::Four, Self::Eight];

    pub fn name(self) -> &'static str {
        match self {
            Self::One => "Only as drawn",
            Self::Two => "Left and right",
            Self::Four => "4 directions",
            Self::Eight => "8 directions",
        }
    }

    /// The route in each direction, itself first.
    pub fn of(self, route: &Route) -> Vec<Route> {
        type Turn = fn(Step) -> Step;
        const TURNS: [Turn; 8] = [
            |(x, y)| (x, y),
            |(x, y)| (-x, y),
            |(x, y)| (y, -x),
            |(x, y)| (-x, -y),
            |(x, y)| (-y, x),
            |(x, y)| (x, -y),
            |(x, y)| (y, x),
            |(x, y)| (-y, -x),
        ];
        let turns: &[usize] = match self {
            Self::One => &[0],
            Self::Two => &[0, 1],
            Self::Four => &[0, 2, 3, 4],
            Self::Eight => &[0, 1, 2, 3, 4, 5, 6, 7],
        };
        let mut out: Vec<Route> = Vec::new();
        for turn in turns {
            let turned = route.map(TURNS[*turn]);
            if !out.contains(&turned) {
                out.push(turned);
            }
        }
        out
    }
}
