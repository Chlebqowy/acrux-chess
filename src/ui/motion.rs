//! Pieces that slide to their squares. The board only ever gets a position, so what moved is worked out from
//! the one shown before; that way moves, take-backs and steps through a review are all animated alike.

use super::art::paint_piece;
use crate::game::{Board, Game, Piece, Played};
use cozy_chess::{Color, Square};
use egui::{Painter, Pos2, Rect, Ui, emath::easing};

/// One stretch of a move.
const SECONDS: f64 = 0.22;

#[derive(Debug, Clone, PartialEq)]
struct Slide {
    /// Where it starts, any squares a checker lands on in between, and where it ends.
    way: Vec<Square>,
    piece: Piece,
    color: Color,
}

#[derive(Debug, Clone, PartialEq, Default)]
struct Change {
    slides: Vec<Slide>,
    /// Pieces that were taken, and ones that appear without having come from anywhere.
    gone: Vec<(Square, Piece, Color)>,
    come: Vec<(Square, Piece, Color)>,
}

#[derive(Default)]
pub(super) struct Motion {
    shown: Option<Board>,
    last: Option<Played>,
    count: usize,
    change: Change,
    began: f64,
    /// How far it is, from 0 to 1; `None` when everything stands still.
    at: Option<f32>,
}

impl Motion {
    /// Notices what changed. `dropped` is the move just made by dragging: that piece is there already.
    pub fn follow(&mut self, ui: &Ui, game: &Game, dropped: Option<(Square, Square)>) {
        let (now, board) = (ui.input(|i| i.time), game.board());
        let moved = self.shown.as_ref().is_some_and(|b| Square::ALL.into_iter().any(|s| b.on(s) != board.on(s)));
        if moved && let Some(before) = &self.shown {
            // Letters mean other pieces in a game with other fairy pieces.
            self.change = if before.kinds() == board.kinds() {
                let step = if game.moves().len() == self.count + 1 {
                    game.moves().last().map(|m| (m, true))
                } else if game.moves().len() + 1 == self.count {
                    self.last.as_ref().map(|m| (m, false))
                } else {
                    None
                };
                change(before, board, step)
            } else {
                Change::default()
            };
            if let Some((from, to)) = dropped {
                let there = |s: &Slide| s.way.first() == Some(&from) && s.way.last() == Some(&to);
                if self.change.slides.iter().any(there) {
                    self.change.slides.retain(|s| !there(s));
                    self.change.gone.clear();
                }
            }
            self.began = now;
        }
        if moved || self.shown.as_ref() != Some(board) {
            self.shown = Some(board.clone());
        }
        if moved || self.count != game.moves().len() {
            (self.count, self.last) = (game.moves().len(), game.moves().last().cloned());
        }
        if self.change == Change::default() {
            self.at = None;
            return;
        }
        let legs = self.change.slides.iter().map(|s| s.way.len() - 1).max().unwrap_or(1);
        let t = (now - self.began) / (SECONDS * (1.0 + 0.6 * (legs - 1) as f64));
        if t < 1.0 {
            self.at = Some(t.max(0.0) as f32);
            ui.ctx().request_repaint();
        } else {
            self.at = None;
            self.change = Change::default();
        }
    }

    pub fn moving(&self) -> bool {
        self.at.is_some()
    }

    /// Whether the piece on this square is still on its way there.
    pub fn hides(&self, square: Square) -> bool {
        self.moving()
            && (self.change.slides.iter().any(|s| s.way.last() == Some(&square))
                || self.change.come.iter().any(|(s, ..)| *s == square))
    }

    pub fn paint(&self, painter: &Painter, board: &Board, rect_of: &impl Fn(Square) -> Rect) {
        let Some(t) = self.at else { return };
        let fades = [(&self.change.gone, ((1.0 - t) / 0.35).min(1.0)), (&self.change.come, t)];
        for (pieces, opacity) in fades {
            let mut painter = painter.clone();
            painter.multiply_opacity(opacity);
            for (square, piece, color) in pieces {
                paint_piece(&painter, rect_of(*square), *piece, *color, board.kinds());
            }
        }
        for slide in &self.change.slides {
            let points: Vec<_> = slide.way.iter().map(|s| rect_of(*s).center()).collect();
            let rect = Rect::from_center_size(along(&points, t), rect_of(slide.way[0]).size());
            paint_piece(painter, rect, slide.piece, slide.color, board.kinds());
        }
    }
}

/// Every stretch takes equally long, and starts and ends softly.
fn along(points: &[Pos2], t: f32) -> Pos2 {
    let legs = (points.len() - 1) as f32;
    let leg = ((t * legs) as usize).min(points.len() - 2);
    points[leg].lerp(points[leg + 1], easing::cubic_in_out((t * legs - leg as f32).clamp(0.0, 1.0)))
}

/// What happens between two positions. `step` is the move between them, if it's only one, and whether it
/// was made or taken back.
fn change(before: &Board, after: &Board, step: Option<(&Played, bool)>) -> Change {
    let differs = |s: &Square| before.on(*s) != after.on(*s);
    let list = |b: &Board| b.pieces().filter(|(s, ..)| differs(s)).collect::<Vec<_>>();
    let (mut gone, mut come) = (list(before), list(after));
    let mut slides = Vec::new();
    // The move itself, since a promoted pawn isn't the same piece at the end.
    if let Some((m, made)) = step {
        let mut way = squares(&m.uci).filter(|w| w.last() == Some(&m.to)).unwrap_or_else(|| vec![m.from, m.to]);
        if !made {
            way.reverse();
        }
        let start = gone.iter().position(|(s, _, c)| (*s, *c) == (way[0], m.by));
        let end = come.iter().position(|(s, _, c)| (*s, *c) == (way[way.len() - 1], m.by));
        if let (Some(start), Some(end)) = (start, end) {
            // It is a pawn until it arrives, and again as soon as it goes back.
            let (old, new) = (gone.remove(start), come.remove(end));
            slides.push(Slide { way, piece: if made { old.1 } else { new.1 }, color: m.by });
        }
    }
    // The rest goes the shortest way: a castling rook, or everything if the position is another one.
    let far = |a: Square, b: Square| {
        let (x, y) = (a.file() as i32 - b.file() as i32, a.rank() as i32 - b.rank() as i32);
        x * x + y * y
    };
    let mut pairs: Vec<_> = gone
        .iter()
        .flat_map(|a| come.iter().filter(|b| (a.1, a.2) == (b.1, b.2)).map(|b| (a.0, b.0, a.1, a.2)))
        .collect();
    pairs.sort_by_key(|(a, b, ..)| far(*a, *b));
    for (from, to, piece, color) in pairs {
        if gone.iter().any(|g| g.0 == from) && come.iter().any(|c| c.0 == to) {
            gone.retain(|g| g.0 != from);
            come.retain(|c| c.0 != to);
            slides.push(Slide { way: vec![from, to], piece, color });
        }
    }
    Change { slides, gone, come }
}

/// The squares a move in UCI goes through. A last letter is a promotion.
fn squares(uci: &str) -> Option<Vec<Square>> {
    let text = &uci[..uci.len() / 2 * 2];
    let way: Option<Vec<_>> = (0..text.len()).step_by(2).map(|n| text.get(n..n + 2)?.parse().ok()).collect();
    way.filter(|w| w.len() > 1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use Square::*;

    type Seen = (Vec<(Vec<Square>, Piece)>, usize, usize);

    /// The slides of the last move, made and taken back, and how many pieces vanish and appear.
    fn last(game: &Game) -> [Seen; 2] {
        let before = game.after(game.moves().len() - 1);
        let m = game.moves().last().unwrap();
        [change(before.board(), game.board(), Some((m, true))), change(game.board(), before.board(), Some((m, false)))]
            .map(|c| (c.slides.into_iter().map(|s| (s.way, s.piece)).collect(), c.gone.len(), c.come.len()))
    }

    fn played(fen: &str, mv: &str) -> Game {
        let mut game = Game::from_fen(fen).unwrap();
        game.play(mv).unwrap();
        game
    }

    #[test]
    fn special_moves() {
        let castled = played("4k3/8/8/8/8/8/8/R3K2R w KQ - 0 1", "e1g1");
        let [there, back] = last(&castled);
        assert_eq!(there, (vec![(vec![E1, G1], Piece::King), (vec![H1, F1], Piece::Rook)], 0, 0));
        assert_eq!(back, (vec![(vec![G1, E1], Piece::King), (vec![F1, H1], Piece::Rook)], 0, 0));

        let [there, back] = last(&played("4k3/8/8/3pP3/8/8/8/4K3 w - d6 0 1", "e5d6"));
        assert_eq!(there, (vec![(vec![E5, D6], Piece::Pawn)], 1, 0));
        assert_eq!(back, (vec![(vec![D6, E5], Piece::Pawn)], 0, 1));

        // Taking a rook and promoting at once.
        let [there, back] = last(&played("3r2k1/4P3/8/8/8/8/8/4K3 w - - 0 1", "e7d8q"));
        assert_eq!(there, (vec![(vec![E7, D8], Piece::Pawn)], 1, 0));
        assert_eq!(back, (vec![(vec![D8, E7], Piece::Pawn)], 0, 1));
    }

    #[test]
    fn illegal_moves() {
        let mut game = Game::default();
        game.play_unchecked("d1f7").unwrap();
        assert_eq!(last(&game)[0], (vec![(vec![D1, F7], Piece::Queen)], 1, 0));
    }

    #[test]
    fn several_moves_at_once() {
        let mut game = Game::default();
        for mv in ["e2e4", "d7d5", "e4d5"] {
            game.play(mv).unwrap();
        }
        let all = change(game.board(), Game::default().board(), None);
        assert_eq!((all.slides.len(), all.gone.len(), all.come.len()), (1, 0, 1), "{all:?}");
        assert_eq!(change(game.board(), game.board(), None), Change::default());
    }

    #[test]
    fn checkers_go_by_way_of_their_landings() {
        assert_eq!(squares("c3e5g7"), Some(vec![C3, E5, G7]));
        assert_eq!(squares("e7e8q"), Some(vec![E7, E8]));
        assert_eq!(squares("resign"), None);
        let points = [egui::pos2(0.0, 0.0), egui::pos2(10.0, 0.0), egui::pos2(10.0, 10.0)];
        assert_eq!([0.0, 0.5, 1.0].map(|t| along(&points, t)), points);
    }
}
