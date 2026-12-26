//! The unfinished game on disk, so that closing the window doesn't lose it, and the settings.

use crate::speech::Blend;
use std::collections::BTreeMap;
use crate::game::{Game, Kind, Outcome};
use crate::player::Seat;
use crate::table::{Arrow, Entry, EntryKind, Table, Voice};
use crate::ui::board::Knight;
use cozy_chess::Color;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// The app's own folder for what it remembers.
pub fn state_dir() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_STATE_HOME").map(PathBuf::from).filter(|p| p.is_absolute()).or_else(|| {
        let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"))?;
        Some(PathBuf::from(home).join(".local/state"))
    })?;
    Some(base.join("acrux-chess"))
}

/// What the user prefers, whatever the game.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub knight: Knight,
    pub snap: bool,
    pub flipped: Option<bool>,
    pub arrows: bool,
    pub live: bool,
    pub commentary: crate::table::Commentary,
    pub discussion: bool,
    /// White's voice and Black's.
    pub voices: [Blend; 2],
    /// The voices that players keep on either side, by [`Seat::player`].
    pub own_voices: BTreeMap<String, Blend>,
    pub speed: f32,
    pub volume: f32,
}

impl Default for Settings {
    fn default() -> Self {
        let voices = ["am_fenrir", "bm_george"].map(Blend::of);
        Self { knight: Knight::default(), snap: false, flipped: None, arrows: true, live: false,
            commentary: Default::default(), discussion: true, voices, own_voices: BTreeMap::new(), speed: 1.1, volume: 1.0 }
    }
}

impl Settings {
    /// The usual ones if there are none, or they can't be read.
    pub fn load(path: &Path) -> Self {
        let read = std::fs::read_to_string(path).ok().and_then(|text| serde_json::from_str::<Self>(&text).ok());
        let mut settings = read.unwrap_or_default();
        settings.own_voices.retain(|_, blend| !blend.0.is_empty());
        for (blend, usual) in settings.voices.iter_mut().zip(Self::default().voices) {
            if blend.0.is_empty() {
                *blend = usual;
            }
        }
        settings
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        replace(path, &serde_json::to_string(self)?)
    }
}

/// Never leaves half a file, even if the computer stops in between.
pub(crate) fn replace(path: &Path, text: &str) -> std::io::Result<()> {
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder)?;
    }
    let new = path.with_extension("json.tmp");
    std::fs::write(&new, text)?;
    std::fs::rename(new, path)
}

#[derive(Serialize, Deserialize)]
struct Saved {
    #[serde(default)]
    resigned_white: Option<bool>,
    #[serde(default)]
    closing: [Option<u64>; 2],
    start: String,
    /// The fairy pieces in it.
    #[serde(default)]
    kinds: Vec<Kind>,
    /// In UCI, and whether the move was legal.
    moves: Vec<(String, bool)>,
    seats: [Seat; 2],
    styles: [String; 2],
    voice: Voice,
    unchecked: bool,
    #[serde(default)]
    second_pass: bool,
    stepping: bool,
    log: Vec<SavedEntry>,
}

#[derive(Serialize, Deserialize)]
struct SavedEntry {
    id: u64,
    white: bool,
    note: bool,
    text: String,
    about: Option<usize>,
    arrows: Vec<SavedArrow>,
    answered: bool,
    /// Whether the person watching said it to the players, and which of them have heard it.
    #[serde(default)]
    told: Option<(bool, [bool; 2])>,
    #[serde(default)]
    direct: Option<(bool, bool)>,
}

#[derive(Serialize, Deserialize)]
struct SavedArrow {
    white: bool,
    reply: bool,
    from: String,
    to: String,
}

fn color(white: bool) -> Color {
    if white { Color::White } else { Color::Black }
}

impl From<&Entry> for SavedEntry {
    fn from(e: &Entry) -> Self {
        let arrow = |a: &Arrow| SavedArrow {
            white: a.side == Color::White,
            reply: a.reply,
            from: a.from.to_string(),
            to: a.to.to_string(),
        };
        Self {
            id: e.id,
            white: e.from == Color::White,
            note: e.kind == EntryKind::Note,
            text: e.text.clone(),
            about: e.about,
            arrows: e.arrows.iter().map(arrow).collect(),
            answered: e.answered,
            direct: match e.kind {
                EntryKind::Direct { to, heard } => Some((to == Color::White, heard)),
                _ => None,
            },
            told: match e.kind {
                EntryKind::Told { host, heard } => Some((host, heard)),
                _ => None,
            },
        }
    }
}

impl From<SavedEntry> for Entry {
    fn from(e: SavedEntry) -> Self {
        let arrow = |a: SavedArrow| {
            Some(Arrow { side: color(a.white), reply: a.reply, from: a.from.parse().ok()?, to: a.to.parse().ok()? })
        };
        Self {
            id: e.id,
            from: color(e.white),
            kind: match (e.direct, e.told) {
                (Some((white, heard)), _) => EntryKind::Direct { to: color(white), heard },
                (_, Some((host, heard))) => EntryKind::Told { host, heard },
                _ if e.note => EntryKind::Note,
                _ => EntryKind::Said,
            },
            text: e.text,
            about: e.about,
            arrows: e.arrows.into_iter().filter_map(arrow).collect(),
            answered: e.answered,
        }
    }
}

/// What tells whether there is anything new to save.
#[derive(PartialEq)]
struct Mark {
    start: String,
    moves: usize,
    position: String,
    over: bool,
    closing: [Option<u64>; 2],
    seats: [Seat; 2],
    styles: [String; 2],
    rules: (Voice, bool, bool, bool),
    direct_heard: usize,
    said: (usize, Option<u64>, usize),
}

impl Mark {
    fn of(t: &Table) -> Self {
        let log = t.log();
        Self {
            start: t.game.start().to_string(),
            moves: t.game.moves().len(),
            position: t.game.fen(),
            over: t.game.outcome().is_some(),
            closing: t.closing,
            seats: Color::ALL.map(|c| t.seat(c).clone()),
            styles: Color::ALL.map(|c| t.style(c).to_owned()),
            rules: (t.voice(), t.unchecked(), t.stepping, t.second_pass()),
            direct_heard: log.iter().filter(|e| matches!(e.kind, EntryKind::Direct { heard: true, .. })).count(),
            said: (log.len(), log.iter().map(|e| e.id).max(), log.iter().filter(|e| e.answered).count()),
        }
    }
}

pub struct Keeper {
    path: PathBuf,
    kept: Option<Mark>,
    pub(crate) open_tab: bool,
}

impl Keeper {
    pub fn new(path: PathBuf) -> Self {
        Self { path, kept: None, open_tab: false }
    }

    /// Continues the saved game, if there is one. Its players start with the next move.
    pub fn restore(&mut self, table: &mut Table) -> Result<bool, String> {
        let Ok(text) = std::fs::read_to_string(&self.path) else { return Ok(false) };
        match load(&text) {
            Ok((game, saved)) => {
                let log = saved.log.into_iter().map(Entry::from).collect();
                table.resume(game, saved.seats, saved.styles, log);
                table.closing = saved.closing;
                table.set_voice(saved.voice);
                table.set_unchecked(saved.unchecked);
                table.set_second_pass(saved.second_pass);
                table.stepping = saved.stepping;
                table.paused = !table.has_human();
                Ok(true)
            }
            Err(why) => {
                // The next game takes its place, so keep it for a look.
                let _ = std::fs::rename(&self.path, self.path.with_extension("unreadable.json"));
                Err(format!("The last game couldn't be opened: {why}"))
            }
        }
    }

    /// Call it every frame. Open tabs also keep fresh and finished games.
    pub fn keep(&mut self, table: &Table) -> Result<(), String> {
        let mark = Mark::of(table);
        if self.kept.as_ref() == Some(&mark) {
            return Ok(());
        }
        let done = if !self.open_tab && (mark.over || mark.moves == 0) {
            match std::fs::remove_file(&self.path) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
                _ => Ok(()),
            }
        } else {
            write(&self.path, table)
        };
        done.map_err(|e| format!("The game can't be saved: {e}"))?;
        self.kept = Some(mark);
        Ok(())
    }
}

fn load(text: &str) -> Result<(Game, Saved), String> {
    let saved: Saved = serde_json::from_str(text).map_err(|e| e.to_string())?;
    let mut game = Game::with_kinds(&saved.start, &saved.kinds)?;
    for (mv, legal) in &saved.moves {
        if *legal {
            game.play(mv)?;
        } else {
            game.play_unchecked(mv)?;
        }
    }
    if let Some(white) = saved.resigned_white {
        game.resign(color(white));
    }
    Ok((game, saved))
}

fn write(path: &Path, table: &Table) -> std::io::Result<()> {
    let saved = Saved {
        closing: table.closing,
        resigned_white: match table.game.outcome() {
            Some(Outcome::Resignation { winner }) => Some(winner == Color::Black),
            _ => None,
        },
        start: table.game.start().to_string(),
        kinds: table.game.start().kinds().to_vec(),
        moves: table.game.moves().iter().map(|m| (m.uci.clone(), m.legal)).collect(),
        seats: Color::ALL.map(|c| table.seat(c).clone()),
        styles: Color::ALL.map(|c| table.style(c).to_owned()),
        voice: table.voice(),
        unchecked: table.unchecked(),
        second_pass: table.second_pass(),
        stepping: table.stepping,
        log: table.log().iter().map(SavedEntry::from).collect(),
    };
    replace(path, &serde_json::to_string(&saved)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use acrux::orbit::backend::BackendKind;
    use std::sync::Arc;

    fn table() -> Table {
        let haiku = Seat::Agent { kind: BackendKind::Claude, model: Some("haiku".into()), effort: Some("low".into()) };
        let engine = Seat::Engine { name: "E".into(), path: "/nonexistent".into(), millis: 50, elo: Some(1500) };
        Table::new(haiku, engine, Arc::new(|| {})).unwrap()
    }

    #[test]
    fn a_game_comes_back_as_it_was() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sub/game.json");
        let mut t = table();
        t.set_unchecked(true);
        t.set_second_pass(true);
        t.set_style(Color::White, "Gambits \"only\"".into());
        t.stepping = false;
        // Castling, en passant, a promotion and an illegal move, from a position with Black to move.
        let mut game = Game::from_fen("r3k2r/2p4p/8/1P6/8/8/6pP/R3K3 b Qkq - 3 20").unwrap();
        for mv in ["c7c5", "b5c6", "g2g1n", "e1c1", "e8g8"] {
            game.play(mv).unwrap();
        }
        assert!(game.play_unchecked("h2h5").unwrap().is_some());
        let entry = Entry {
            id: 41,
            from: Color::White,
            kind: EntryKind::Said,
            text: "Über alles!".into(),
            about: Some(4),
            arrows: vec![Arrow { side: Color::Black, reply: true, from: cozy_chess::Square::A1, to: cozy_chess::Square::H8 }],
            answered: true,
        };
        t.resume(game, [t.seat(Color::White).clone(), t.seat(Color::Black).clone()], ["a".into(), String::new()], vec![entry]);
        let mut keeper = Keeper::new(path.clone());
        keeper.keep(&t).unwrap();

        let mut back = Table::new(Seat::Human, Seat::Human, Arc::new(|| {})).unwrap();
        assert_eq!(Keeper::new(path.clone()).restore(&mut back), Ok(true));
        assert!(Mark::of(&back) == Mark::of(&t));
        assert_eq!((back.game.movetext(), back.log()), (t.game.movetext(), t.log()));
        assert_eq!(back.game.start(), t.game.start());
        // Nothing runs before the user says so, and the hidden move ahead isn't in the file.
        back.tick();
        assert!(back.paused && back.waiting() && back.busy().is_none());

        t.game.resign(Color::White);
        keeper.keep(&t).unwrap();
        assert!(!path.exists(), "a finished game isn't continued");
        t.undo();
        keeper.keep(&t).unwrap();
        assert!(path.exists());
        t.new_game(Game::default());
        keeper.keep(&t).unwrap();
        assert!(!path.exists());
    }

    #[test]
    fn a_game_with_fairy_pieces_comes_back() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("game.json");
        let (moves, captures) = crate::game::kind::model("Knook");
        let kind = Kind { letter: 'A', name: "Knook".into(), look: 8, pictures: Default::default(), rule: Default::default(), value: Some(8), moves, captures };
        let mut t = Table::new(Seat::Human, Seat::Human, Arc::new(|| {})).unwrap();
        t.new_game(Game::with_kinds("4k3/7P/8/8/8/8/8/A3K3 w - - 0 1", &[kind]).unwrap());
        for mv in ["Ab3", "Kd7", "h8=A"] {
            t.play_human(mv).unwrap();
        }
        Keeper::new(path.clone()).keep(&t).unwrap();
        let mut back = Table::new(Seat::Human, Seat::Human, Arc::new(|| {})).unwrap();
        assert_eq!(Keeper::new(path).restore(&mut back), Ok(true));
        assert_eq!((back.game.board(), back.game.movetext()), (t.game.board(), t.game.movetext()));
    }

    #[test]
    fn a_broken_file_is_set_aside() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("game.json");
        let mut t = table();
        assert_eq!(Keeper::new(path.clone()).restore(&mut t), Ok(false));
        std::fs::write(&path, "{").unwrap();
        assert!(Keeper::new(path.clone()).restore(&mut t).is_err());
        assert!(!path.exists() && path.with_extension("unreadable.json").exists());
        assert!(t.game.moves().is_empty());
    }
}
