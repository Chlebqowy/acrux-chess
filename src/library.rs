//! The fairy pieces and set-ups someone made, on disk.

use crate::game::kind::{LETTERS, Rule, checkers};
use crate::game::{Game, Kind};
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Library {
    pub pieces: Vec<Kind>,
    pub setups: Vec<Setup>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Setup {
    pub name: String,
    /// Fairy pieces by their letters.
    pub fen: String,
}

impl Library {
    /// Empty if there is no file. One that can't be read is set aside and not overwritten.
    pub fn load(path: &Path) -> Result<Self, String> {
        let Ok(text) = std::fs::read_to_string(path) else { return Ok(Self::default()) };
        let read = serde_json::from_str::<Self>(&text).map_err(|e| e.to_string());
        read.and_then(|library| library.pieces.iter().try_for_each(Kind::check).map(|()| library)).map_err(|why| {
            let _ = std::fs::rename(path, path.with_extension("unreadable.json"));
            format!("Your pieces couldn't be opened: {why}")
        })
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        let text = serde_json::to_string(self).map_err(|e| e.to_string());
        text.and_then(|text| crate::save::replace(path, &text).map_err(|e| e.to_string()))
            .map_err(|e| format!("Your pieces can't be saved: {e}"))
    }

    /// The letters no piece has yet.
    pub fn free_letters(&self) -> impl Iterator<Item = char> {
        LETTERS.chars().filter(|c| self.pieces.iter().all(|p| p.letter != *c))
    }

    /// Adds a piece under the first letter of its name that is free, or any other. `None` when all are taken.
    pub fn add(&mut self, mut kind: Kind) -> Option<usize> {
        let free: Vec<char> = self.free_letters().collect();
        let wished = kind.name.to_uppercase().chars().find(|c| free.contains(c));
        kind.letter = wished.or(free.first().copied())?;
        self.pieces.push(kind);
        Some(self.pieces.len() - 1)
    }

    /// Adds a man from checkers and what it is crowned to.
    pub fn add_checkers(&mut self) -> Option<usize> {
        if self.free_letters().count() < 2 {
            return None;
        }
        let [man, crowned] = checkers();
        let (man, crowned) = (self.add(man)?, self.add(crowned)?);
        self.pieces[man].rule = Rule::Checker { crown: Some(self.pieces[crowned].letter) };
        Some(man)
    }

    /// The checker that becomes this piece.
    pub fn crowns(&self, letter: char) -> Option<&Kind> {
        self.pieces.iter().find(|k| k.rule == Rule::Checker { crown: Some(letter) })
    }

    /// The first set-up a piece stands in.
    pub fn used_in(&self, letter: char) -> Option<&str> {
        let uses = |s: &&Setup| pieces_of(&s.fen).to_ascii_uppercase().contains(letter);
        self.setups.iter().find(uses).map(|s| s.name.as_str())
    }

    /// Gives a piece another letter, in the set-ups too.
    pub fn rename(&mut self, piece: usize, letter: char) {
        let old = std::mem::replace(&mut self.pieces[piece].letter, letter);
        for kind in &mut self.pieces {
            if kind.rule == (Rule::Checker { crown: Some(old) }) {
                kind.rule = Rule::Checker { crown: Some(letter) };
            }
        }
        for setup in &mut self.setups {
            setup.fen = with_letter(&setup.fen, old, letter);
        }
    }

    pub fn start(&self, fen: &str) -> Result<Game, String> {
        Game::with_kinds(fen, &self.pieces)
    }
}

fn pieces_of(fen: &str) -> &str {
    fen.split_whitespace().next().unwrap_or_default()
}

/// The FEN with one piece's letter exchanged.
pub fn with_letter(fen: &str, old: char, new: char) -> String {
    let (pieces, rest) = fen.split_once(' ').unwrap_or((fen, ""));
    let pieces = pieces.replace(old, &new.to_string());
    let pieces = pieces.replace(old.to_ascii_lowercase(), &new.to_ascii_lowercase().to_string());
    format!("{pieces} {rest}").trim_end().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::kind::model;

    fn piece(name: &str) -> Kind {
        let (moves, captures) = model("Camel");
        Kind { letter: 'A', name: name.into(), look: 1, pictures: Default::default(), rule: Default::default(), value: Some(4), moves, captures }
    }

    #[test]
    fn letters_come_from_the_name_and_can_change() {
        let mut l = Library::default();
        for (name, letter) in [("Dragon", 'D'), ("Drake", 'A'), ("Bishop II", 'S'), ("żółw", 'W'), ("12", 'C')] {
            let n = l.add(piece(name)).unwrap();
            assert_eq!(l.pieces[n].letter, letter, "{name}");
        }
        l.setups.push(Setup { name: "Two".into(), fen: "d3k3/8/8/8/8/8/8/D3K3 w - - 0 1".into() });
        assert_eq!((l.used_in('D'), l.used_in('A'), l.used_in('W')), (Some("Two"), None, None));
        l.rename(0, 'Z');
        assert_eq!(l.setups[0].fen, "z3k3/8/8/8/8/8/8/Z3K3 w - - 0 1", "the side to move isn't a piece");
        while l.add(piece("x")).is_some() {}
        assert_eq!(l.pieces.len(), LETTERS.len());
    }

    #[test]
    fn checkers_come_in_pairs() {
        let mut l = Library::default();
        l.add(piece("Camel"));
        let man = l.add_checkers().unwrap();
        let crown = l.pieces[man + 1].letter;
        assert_eq!(l.crowns(crown).map(|k| k.name.as_str()), Some("Checker"));
        l.rename(man + 1, 'Z');
        assert!(l.crowns('Z').is_some() && l.crowns(crown).is_none());
        // The crowned one comes along although it isn't on the board yet.
        let fen = format!("4k3/8/8/8/8/8/8/{}3K3 w - - 0 1", l.pieces[man].letter);
        assert_eq!(l.start(&fen).unwrap().board().kinds().len(), 2);
    }

    #[test]
    fn pieces_and_setups_come_back() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("fairy.json");
        assert_eq!(Library::load(&path), Ok(Library::default()));
        let mut l = Library::default();
        l.add(piece("Dragon"));
        l.setups.push(Setup { name: "S".into(), fen: "4k3/8/8/8/8/8/8/D3K3 w - - 0 1".into() });
        l.save(&path).unwrap();
        assert_eq!(Library::load(&path).as_ref(), Ok(&l));
        assert!(l.start(&l.setups[0].fen).unwrap().board().has_fairies());
        // A piece that goes nowhere would only cause trouble later.
        std::fs::write(&path, std::fs::read_to_string(&path).unwrap().replace("[[0,1]", "[[0,99]")).unwrap();
        assert!(Library::load(&path).is_err());
        assert!(!path.exists() && path.with_extension("unreadable.json").exists());
    }
}
