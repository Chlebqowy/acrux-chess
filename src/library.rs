//! The fairy pieces and set-ups someone made, on disk.

use crate::game::kind::{LETTERS, Rule, checkers};
use crate::game::{Game, Kind};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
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

/// What [`Library::merge`] added.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Added {
    /// The first new piece.
    pub piece: Option<usize>,
    pub setups: usize,
}

/// Paths to pictures mean nothing on another computer, and no file may point at another one.
fn without_pictures(kinds: &[Kind]) -> Vec<Kind> {
    kinds.iter().map(|k| Kind { pictures: Default::default(), ..k.clone() }).collect()
}

/// A FEN on the first line. If there are fairy pieces, what they can do follows on the second.
pub fn write_position(game: &Game) -> String {
    let kinds = without_pictures(game.board().kinds());
    let mut out = game.fen() + "\n";
    if !kinds.is_empty() {
        out += &serde_json::to_string(&kinds).expect("pieces are plain data");
        out.push('\n');
    }
    out
}

/// `own` are the pieces that letters stand for if the file doesn't say.
pub fn read_position(text: &str, own: &[Kind]) -> Result<Game, String> {
    let text = text.trim_start_matches('\u{feff}').trim();
    let (fen, kinds) = text.split_once('\n').unwrap_or((text, ""));
    // Other programs' files can go on with more positions.
    if !kinds.trim_start().starts_with('[') {
        return Game::with_kinds(fen, own);
    }
    let kinds: Vec<Kind> = serde_json::from_str(kinds).map_err(|e| format!("Its pieces can't be read: {e}"))?;
    Game::with_kinds(fen, &without_pictures(&kinds))
}

impl Library {
    /// For a file to pass on.
    pub fn write(&self) -> String {
        let library = Self { pieces: without_pictures(&self.pieces), setups: self.setups.clone() };
        serde_json::to_string(&library).expect("pieces are plain data")
    }

    /// What [`Library::write`] wrote.
    pub fn read(text: &str) -> Result<Self, String> {
        let library: Self = serde_json::from_str(text).map_err(|e| e.to_string())?;
        if library.pieces.is_empty() && library.setups.is_empty() {
            return Err("There are no pieces in it".into());
        }
        library.pieces.iter().try_for_each(Kind::check)?;
        Ok(Self { pieces: without_pictures(&library.pieces), setups: library.setups })
    }

    /// Adds another library, all of it or nothing. Pieces and set-ups that are here already aren't added again,
    /// and a piece whose letter is taken gets another.
    pub fn merge(&mut self, other: Self) -> Result<Added, String> {
        let mut all = self.clone();
        let mut letters = HashMap::new();
        // What a checker becomes has to have its letter first.
        let (men, rest): (Vec<_>, Vec<_>) = other.pieces.into_iter().partition(|k| matches!(k.rule, Rule::Checker { crown: Some(_) }));
        for mut kind in rest.into_iter().chain(men) {
            let old = kind.letter;
            if let Rule::Checker { crown: Some(crown) } = &mut kind.rule {
                *crown = *letters.get(crown).ok_or_else(|| format!("{} becomes a piece that isn't in the file", kind.name))?;
            }
            let same = |k: &&Kind| k.name == kind.name && k.value == kind.value && k.moves_like(&kind);
            let new = if let Some(known) = all.pieces.iter().find(same) {
                known.letter
            } else if all.free_letters().any(|c| c == old) {
                all.pieces.push(kind);
                old
            } else {
                let n = all.add(kind).ok_or_else(|| format!("There is only room for {} pieces", LETTERS.chars().count()))?;
                all.pieces[n].letter
            };
            letters.insert(old, new);
        }
        for Setup { name, fen } in other.setups {
            let (pieces, rest) = fen.split_once(' ').unwrap_or((&fen, ""));
            let letter = |c: char| match letters.get(&c.to_ascii_uppercase()) {
                Some(new) if c.is_ascii_lowercase() => new.to_ascii_lowercase(),
                Some(new) => *new,
                None => c,
            };
            let fen = format!("{} {rest}", pieces.chars().map(letter).collect::<String>()).trim_end().to_owned();
            let numbered = std::iter::once(name.clone()).chain((2..).map(|n| format!("{name} ({n})")));
            for name in numbered {
                match all.setups.iter().find(|s| s.name == name) {
                    Some(known) if known.fen == fen => break,
                    Some(_) => {}
                    None => {
                        all.setups.push(Setup { name, fen });
                        break;
                    }
                }
            }
        }
        let added = Added {
            piece: (all.pieces.len() > self.pieces.len()).then_some(self.pieces.len()),
            setups: all.setups.len() - self.setups.len(),
        };
        *self = all;
        Ok(added)
    }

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
    fn libraries_merge_under_free_letters() {
        let mut theirs = Library::default();
        theirs.add(piece("Dragon"));
        let man = theirs.add_checkers().unwrap();
        let (d, m) = (theirs.pieces[0].letter, theirs.pieces[man].letter);
        theirs.pieces[0].pictures[0] = Some("/etc/passwd".into());
        theirs.setups.push(Setup { name: "Duel".into(), fen: format!("{}3k3/8/8/8/8/8/8/{d}{m}2K3 w - - 0 1", d.to_ascii_lowercase()) });
        let file = Library::read(&theirs.write()).unwrap();
        assert_eq!(file.pieces[0].pictures, [None, None]);

        let mut mine = Library::default();
        mine.add(Kind { value: Some(9), ..piece("Drake") });
        mine.setups.push(Setup { name: "Duel".into(), fen: "4k3/8/8/8/8/8/8/D3K3 w - - 0 1".into() });
        assert_eq!(mine.pieces[0].letter, d);
        let added = mine.merge(file.clone()).unwrap();
        assert_eq!((added, mine.pieces.len(), mine.setups.len()), (Added { piece: Some(1), setups: 1 }, 4, 2));
        let setup = &mine.setups[1];
        assert_eq!(setup.name, "Duel (2)");
        let game = mine.start(&setup.fen).unwrap();
        let names: Vec<_> = game.board().kinds().iter().map(|k| k.name.as_str()).collect();
        assert!(names.contains(&"Dragon") && names.contains(&"Checker") && names.len() == 3 && !names.contains(&"Drake"), "{names:?}");
        // The same file again changes nothing.
        let before = mine.clone();
        assert_eq!(mine.merge(file), Ok(Added { piece: None, setups: 0 }));
        assert_eq!(mine, before);
        // Nor does one that doesn't fit.
        while mine.add(piece("x")).is_some() {}
        let full = mine.clone();
        assert!(mine.merge(Library { pieces: vec![piece("New")], setups: vec![] }).is_err() && mine == full);
        assert!(Library::read("{}").is_err() && Library::read("1. e4").is_err());
    }

    #[test]
    fn positions_carry_their_pieces() {
        let fen = "4k3/8/8/8/8/8/8/A3K3 b - - 3 7";
        let game = Game::with_kinds(fen, &[piece("Camel")]).unwrap();
        let text = write_position(&game);
        let back = read_position(&text, &[]).unwrap();
        assert_eq!((back.fen(), back.board().kinds()), (game.fen(), game.board().kinds()));
        assert_eq!(write_position(&Game::default()).lines().count(), 1);
        // A plain FEN means one's own pieces.
        assert!(read_position(fen, &[]).is_err() && read_position(fen, &[piece("Camel")]).is_ok());
        assert!(read_position("", &[]).is_err());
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
