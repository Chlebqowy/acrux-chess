//! How good each move was, by the engine for four. Only a rough guide: it searches briefly and expects the worst of
//! everyone else, so a move that relies on a deal with someone may look like a mistake.

use super::search::Engine;
use super::{Game, Mode, Move};
use crate::review::Verdict;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::time::Duration;

/// For each of the two looks at a move.
const TIME: Duration = Duration::from_millis(350);

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Judged {
    mv: Move,
    pub verdict: Verdict,
    /// What the engine would have played, if the move was a mistake.
    pub better: Option<Move>,
}

struct Running {
    ply: usize,
    mv: Move,
    result: mpsc::Receiver<Option<Judged>>,
    stop: Arc<AtomicBool>,
}

impl Drop for Running {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

#[derive(Default)]
pub struct Review {
    mode: Mode,
    judged: Vec<Option<Judged>>,
    running: Option<Running>,
    engine: Option<Arc<Engine>>,
}

impl Review {
    /// About the turn that led to the position after `ply` turns.
    pub fn of(&self, ply: usize) -> Option<Judged> {
        *self.judged.get(ply.checked_sub(1)?)?
    }

    /// Judges what is new, one move after the other. Call it every frame.
    pub fn follow(&mut self, game: &Game, wake: &Arc<dyn Fn() + Send + Sync>) {
        if self.mode != game.mode() {
            self.mode = game.mode();
            self.judged.clear();
            self.running = None;
        }
        let same = |ply: usize, mv: Move| game.played().get(ply).is_some_and(|p| p.mv == Some(mv));
        if let Some(running) = self.running.take() {
            match running.result.try_recv() {
                _ if !same(running.ply, running.mv) => {}
                Ok(judged) => {
                    self.judged.resize(self.judged.len().max(running.ply + 1), None);
                    self.judged[running.ply] = judged;
                }
                Err(mpsc::TryRecvError::Empty) => self.running = Some(running),
                Err(mpsc::TryRecvError::Disconnected) => {}
            }
        }
        // After a move was taken back, the rest is about another game.
        let good = self.judged.iter().enumerate().take_while(|(n, j)| match j {
            Some(j) => same(*n, j.mv),
            None => *n < game.played().len(),
        });
        self.judged.truncate(good.count());
        if self.running.is_some() {
            return;
        }
        let todo = game.played().iter().enumerate().find(|(n, p)| p.mv.is_some() && self.judged.get(*n).is_none_or(Option::is_none));
        let Some((ply, mv)) = todo.and_then(|(n, p)| Some((n, p.mv?))) else { return };
        let engine = Arc::clone(self.engine.get_or_insert_with(|| Arc::new(Engine::new(1, 32))));
        let before = Game::from_position_with_mode(game.positions()[ply].clone(), game.mode());
        let legal = game.played()[ply].legal;
        let (tx, result) = mpsc::channel();
        let (stop, wake) = (Arc::new(AtomicBool::new(false)), Arc::clone(wake));
        self.running = Some(Running { ply, mv, result, stop: Arc::clone(&stop) });
        std::thread::spawn(move || {
            let _ = tx.send(Some(judge(&engine, &before, mv, legal, &stop)));
            wake();
        });
    }
}

fn judge(engine: &Engine, before: &Game, mv: Move, legal: bool, stop: &AtomicBool) -> Judged {
    let plain = |verdict| Judged { mv, verdict, better: None };
    if !legal {
        return plain(Verdict::Illegal);
    }
    if before.position().legal().len() == 1 {
        return plain(Verdict::Forced);
    }
    let Some(best) = engine.think(before, None, TIME, stop, |_| {}) else { return plain(Verdict::Good) };
    // One who could claim the win may as well play on.
    let Some(top) = best.mv else { return plain(Verdict::Good) };
    if top == mv {
        return plain(Verdict::Best);
    }
    let Some(played) = engine.weigh(before, mv, TIME, stop) else { return plain(Verdict::Good) };
    let verdict = verdict(best.value - played.value);
    let better = matches!(verdict, Verdict::Inaccuracy | Verdict::Mistake | Verdict::Blunder).then_some(top);
    Judged { mv, verdict, better }
}

/// By what was given away. A pawn is worth about 30 at the start.
fn verdict(loss: i32) -> Verdict {
    match loss {
        ..=0 => Verdict::Best,
        1..=30 => Verdict::Excellent,
        31..=70 => Verdict::Good,
        71..=140 => Verdict::Inaccuracy,
        141..=280 => Verdict::Mistake,
        _ => Verdict::Blunder,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::quad::Side;
    use crate::quad::tests::position;

    #[test]
    fn a_queen_given_away_is_a_blunder_and_follows_take_backs() {
        let start = position(Side::Red, "RKh1 RQd5 RPd2 RPe2 RPh2 BKa7 BRa5 BPb7 BPb6 YKg14 YRd12 YPg13 GKn8 GPm8 GPm7");
        let mut game = Game::from_position(start);
        game.play("d5c5").unwrap();
        let mut review = Review::default();
        let wake: Arc<dyn Fn() + Send + Sync> = Arc::new(|| {});
        let mut finish = |game: &Game| {
            for _ in 0..1000 {
                review.follow(game, &wake);
                if let Some(judged) = review.of(1) {
                    return judged;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            panic!("it never ends");
        };
        let judged = finish(&game);
        assert!(judged.verdict == Verdict::Blunder && judged.better.is_some(), "{judged:?}");
        let better = judged.better.unwrap();
        game.undo();
        game.play(&better.to_string()).unwrap();
        assert!(matches!(finish(&game).verdict, Verdict::Best | Verdict::Excellent));
    }
}
