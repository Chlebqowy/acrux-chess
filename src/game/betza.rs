//! Drawn pieces in Betza's notation, as far as Fairy-Stockfish 14 understands it: leaps of up to three
//! squares, lines (also of knight's steps), and a few leaps that can be blocked.

use super::kind::{Kind, Route, Rule, Step};
use std::collections::BTreeMap;

/// `None` if the piece can do something that can't be written down.
pub fn betza(kind: &Kind) -> Option<String> {
    if kind.rule != Rule::Drawn || !is_even(&kind.moves) || !is_even(kind.captures()) {
        return None;
    }
    let mut terms = Terms::default();
    match &kind.captures {
        None => terms.add("", &kind.moves)?,
        Some(captures) => {
            terms.add("m", &kind.moves)?;
            terms.add("c", captures)?;
        }
    }
    let text = [terms.lines, terms.leaps, terms.short_lines, terms.lame].concat();
    (!text.is_empty()).then_some(text)
}

/// Whether left and right are the same. Black's pieces are mirrored here, but turned around there.
fn is_even(routes: &[Route]) -> bool {
    let like = |a: &Route, b: &Route| a.jumps == b.jumps && if a.jumps { a.end() == b.end() } else { a.steps == b.steps };
    routes.iter().map(|r| r.map(|(x, y)| (-x, y))).all(|mirrored| routes.iter().any(|r| like(r, &mirrored)))
}

/// In the order in which they have to be written: a line's length and the blocking stick to what follows.
#[derive(Default)]
struct Terms {
    lines: String,
    leaps: String,
    short_lines: String,
    lame: String,
}

impl Terms {
    fn add(&mut self, mode: &str, routes: &[Route]) -> Option<()> {
        // For each square the sets of squares that have to be empty, without needlessly strict ones.
        let mut ways: BTreeMap<Step, Vec<Vec<Step>>> = BTreeMap::new();
        for route in routes {
            let mut needs: Vec<Step> = match route.jumps {
                true => Vec::new(),
                false => route.steps[..route.steps.len() - 1].iter().copied().filter(|s| *s != (0, 0)).collect(),
            };
            needs.sort_unstable();
            needs.dedup();
            ways.entry(route.end()).or_default().push(needs);
        }
        let mut leaps = Vec::new();
        let mut lines: BTreeMap<Step, Vec<i8>> = BTreeMap::new();
        for (to, mut sets) in ways {
            sets.sort_by_key(Vec::len);
            let easiest = sets.swap_remove(0);
            if !sets.iter().all(|s| easiest.iter().all(|step| s.contains(step))) {
                return None;
            }
            let count = gcd(to.0.abs(), to.1.abs());
            let step = (to.0 / count, to.1 / count);
            let mut between: Vec<Step> = (1..count).map(|n| (step.0 * n, step.1 * n)).collect();
            between.sort_unstable();
            if easiest.is_empty() {
                leaps.push(to);
            } else if easiest == between {
                lines.entry(step).or_default().push(count);
            } else if atom(to) == Some('N') && easiest == [(to.0 / 2, to.1 / 2)] {
                self.lame += &format!("{mode}n{}N", direction(to));
            } else {
                return None;
            }
        }
        for (step, reached) in lines {
            let longest = *reached.iter().max()?;
            let reaches = |n: i8| reached.contains(&n) || leaps.contains(&(step.0 * n, step.1 * n));
            let atom = atom(step)?;
            // The same leap along a rank or file gets some captures wrong there.
            if reached == [2] && !reaches(1) && atom == 'F' {
                self.lame += &format!("{mode}n{}A", direction(step));
                continue;
            }
            if !"WFN".contains(atom) || !(1..longest).all(reaches) {
                return None;
            }
            leaps.retain(|to| *to != step);
            let furthest = 7 / step.0.abs().max(step.1.abs());
            if longest >= furthest {
                self.lines += &format!("{mode}{}{atom}{atom}", direction(step));
            } else {
                self.short_lines += &format!("{mode}{}{atom}{longest}", direction(step));
            }
        }
        for to in leaps {
            self.leaps += &format!("{mode}{}{}", direction(to), atom(to)?);
        }
        Some(())
    }
}

fn gcd(a: i8, b: i8) -> i8 {
    if b == 0 { a } else { gcd(b, a % b) }
}

fn atom((x, y): Step) -> Option<char> {
    Some(match (x.abs().max(y.abs()), x.abs().min(y.abs())) {
        (1, 0) => 'W',
        (1, 1) => 'F',
        (2, 0) => 'D',
        (2, 1) => 'N',
        (2, 2) => 'A',
        (3, 0) => 'H',
        (3, 1) => 'C',
        (3, 2) => 'Z',
        (3, 3) => 'G',
        _ => return None,
    })
}

/// The modifiers that leave just this one of an atom's directions. The longer part comes last.
fn direction((x, y): Step) -> String {
    let side = if x > 0 { "r" } else { "l" };
    let ahead = if y > 0 { "f" } else { "b" };
    match (x, y) {
        (0, _) => ahead.to_owned(),
        (_, 0) => side.to_owned(),
        _ if x.abs() > y.abs() => format!("{ahead}{side}"),
        _ => format!("{side}{ahead}"),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::game::kind::{MODELS, Mirror, model};

    pub(crate) fn made(letter: char, moves: Vec<Route>, captures: Option<Vec<Route>>) -> Kind {
        let name = format!("Piece {letter}");
        Kind { letter, name, look: 0, pictures: Default::default(), rule: Rule::Drawn, value: None, moves, captures }
    }

    fn all_ways(steps: &[Step], jumps: bool) -> Vec<Route> {
        Mirror::Eight.of(&Route { steps: steps.to_vec(), jumps })
    }

    /// Something for every kind of term.
    pub(crate) fn samples() -> Vec<Kind> {
        let modelled = |letter, name: &str| {
            let (moves, captures) = model(name);
            made(letter, moves, captures)
        };
        let mut general = all_ways(&[(0, 1)], false);
        general.extend(all_ways(&[(0, 1), (0, 2)], false));
        general.extend(all_ways(&[(3, 3)], true));
        let mut one_way = Mirror::Two.of(&Route::straight((2, 1)));
        one_way.extend([-1, -2, -3].map(|y| Route::straight((0, y))));
        let mut hops = Mirror::Two.of(&Route { steps: vec![(1, 1)], jumps: true });
        hops.extend(Mirror::Two.of(&Route { steps: vec![(3, 0)], jumps: true }));
        vec![
            modelled('A', "Knook"),
            modelled('C', "Nightrider"),
            modelled('D', "Camel"),
            made('E', all_ways(&[(0, 1), (1, 2)], false), None),
            made('F', all_ways(&[(1, 1), (2, 2)], false), Some(all_ways(&[(0, 1), (1, 2)], false))),
            made('G', general, Some(all_ways(&[(3, 2)], true))),
            made('H', one_way, Some(hops)),
            modelled('J', "Pawn"),
        ]
    }

    #[test]
    fn writes_what_can_be_written() {
        for name in MODELS {
            let (moves, captures) = model(name);
            assert!(betza(&made('A', moves, captures)).is_some(), "{name}");
        }
        let text = |steps: &[Step], jumps| betza(&made('A', Mirror::Two.of(&Route { steps: steps.to_vec(), jumps }), None));
        assert_eq!(text(&[(1, 2)], false).as_deref(), Some("lfNrfN"));
        assert_eq!(text(&[(2, 0), (2, -1)], true).as_deref(), Some("blNbrN"));
        assert_eq!(text(&[(0, 1), (1, 2)], false).as_deref(), Some("nlfNnrfN"));
        // Round a corner, blocked on the wrong square, and too far.
        for steps in [&[(0, 1), (1, 1)][..], &[(0, 1), (0, 2)], &[(1, 1), (1, 2)], &[(1, 0), (2, 0), (3, 0)], &[(0, 5)]] {
            assert_eq!(text(steps, false), None, "{steps:?}");
        }
        // To one side only.
        assert_eq!(betza(&made('A', vec![Route::straight((1, 2))], None)), None);
        assert!(samples().iter().all(|k| betza(k).is_some()));
        assert_eq!(betza(&crate::game::kind::checkers()[1]), None);
    }
}
