//! Games as PGN files with everything that was said and judged, so that other programs can read them and this
//! one can show them again. What PGN has no word for is in comments (`Rating: Best.`, `White: …`) and in one
//! tag for the fairy pieces. Files may come from anywhere, so nothing in them is taken on trust.

use crate::game::{Game, Kind};
use crate::player::engine::Score;
use crate::player::{Seat, builtin};
use crate::review::{Noted, Review, Verdict};
use crate::table::{Arrow, Entry, EntryKind, Table};
use acrux::orbit::backend::BackendKind;
use cozy_chess::{Color, Square};
use std::fmt::Write as _;

const PIECES: &str = "AcruxPieces";
/// More half-moves than any real game has.
const LONGEST: usize = 1000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum By {
    /// A player, to whoever watches.
    Player(Color),
    /// A player to the other one.
    ToOpponent(Color),
    /// Who watches, to both players.
    Host,
    HostTo(Color),
    /// The referee about a player.
    Referee(Color),
    /// A comment in a file from elsewhere.
    Nobody,
}

impl By {
    const NAMED: [(Self, &'static str); 9] = [
        (Self::Player(Color::White), "White: "),
        (Self::Player(Color::Black), "Black: "),
        (Self::ToOpponent(Color::White), "White to Black: "),
        (Self::ToOpponent(Color::Black), "Black to White: "),
        (Self::Host, "Host: "),
        (Self::HostTo(Color::White), "Host to White: "),
        (Self::HostTo(Color::Black), "Host to Black: "),
        (Self::Referee(Color::White), "Note on White: "),
        (Self::Referee(Color::Black), "Note on Black: "),
    ];

    fn prefix(self) -> &'static str {
        Self::NAMED.iter().find(|(by, _)| *by == self).map_or("", |(_, name)| name)
    }
}

/// Something that was said, and after which move (0: before the first).
#[derive(Debug, Clone, PartialEq)]
pub struct Remark {
    pub ply: usize,
    pub by: By,
    pub text: String,
    pub arrows: Vec<Arrow>,
}

/// A game from a file.
pub struct Record {
    pub names: [String; 2],
    /// As far as the names tell; only for icons and voices.
    pub seats: [Seat; 2],
    pub game: Game,
    /// How it ended, in words. Empty if it didn't.
    pub ending: String,
    pub remarks: Vec<Remark>,
    pub review: Review,
}

impl Record {
    pub fn is_rated(&self) -> bool {
        self.review.judged.iter().any(Option::is_some)
    }

    /// The arrows to draw after `ply` moves. See [`Table::ideas`].
    pub fn ideas(&self, ply: usize) -> Vec<(Arrow, bool)> {
        let about = |ply| self.remarks.iter().rev().find(|r| r.ply == ply && !r.arrows.is_empty());
        crate::table::ideas(&self.game, ply, |ply| about(ply).map(|r| r.arrows.as_slice()))
    }
}

fn remarks(log: &[Entry]) -> Vec<Remark> {
    let mut ply = 0;
    log.iter()
        .map(|e| {
            // What isn't about a move was said around the one before it in the log.
            // A comment can come after the next move's; only a take-back goes further back.
            ply = match e.about {
                Some(about) if about + 1 < ply => about,
                Some(about) => ply.max(about),
                None => ply,
            };
            let by = match e.kind {
                EntryKind::Direct { to, .. } => By::HostTo(to),
                EntryKind::Said => By::Player(e.from),
                EntryKind::Told { host: true, .. } => By::Host,
                EntryKind::Told { host: false, .. } => By::ToOpponent(e.from),
                EntryKind::Note => By::Referee(e.from),
            };
            Remark { ply: e.about.unwrap_or(ply), by, text: e.text.clone(), arrows: e.arrows.clone() }
        })
        .collect()
}

/// The game on the board as if it came from a file, to go through what has happened so far.
pub fn record(table: &Table, review: Option<&Review>) -> Result<Record, String> {
    let mut record = read(&write(table, review))?;
    record.names = table.names();
    record.seats = Color::ALL.map(|side| table.seat(side).clone());
    // Word for word, which a file can't promise.
    let last = record.game.moves().len();
    record.remarks = remarks(table.log()).into_iter().map(|r| Remark { ply: r.ply.min(last), ..r }).collect();
    Ok(record)
}

/// `review` may be one of another game or not be finished; what fits is used.
pub fn write(table: &Table, review: Option<&Review>) -> String {
    let game = &table.game;
    let review = review.filter(|r| r.is_of(game));
    let (names, programs) = (table.names(), Color::ALL.map(|c| *table.seat(c) != Seat::Human));
    let mut more = Vec::new();
    for (side, program) in ["WhiteType", "BlackType"].into_iter().zip(programs) {
        more.push((side, if program { "program" } else { "human" }.to_owned()));
    }
    if let Some(outcome) = game.outcome() {
        more.push(("Termination", outcome.text()));
    }
    if let Some(review) = review {
        more.push(("Annotator", review.engine.clone()));
    }
    let kinds = game.start().kinds();
    if !kinds.is_empty() {
        // The pictures' paths are this computer's business.
        let bare: Vec<_> = kinds.iter().map(|k| Kind { pictures: Default::default(), ..k.clone() }).collect();
        if let Ok(text) = serde_json::to_string(&bare) {
            more.push((PIECES, text));
        }
    }
    let mut out = game.tags(&names[0], &names[1], &more) + "\n";
    let remarks = remarks(table.log());
    let mut number = true;
    for ply in 0..=game.moves().len() {
        let mut comments = Vec::new();
        if let Some(m) = ply.checked_sub(1).map(|n| &game.moves()[n]) {
            let count = game.positions()[ply - 1].fullmove_number();
            match m.by {
                Color::White => _ = write!(out, "{count}. "),
                // Needed again after a comment.
                Color::Black if number => _ = write!(out, "{count}... "),
                Color::Black => {}
            }
            out += &m.shown;
            if !m.legal {
                comments.push(format!("illegal: {}", m.uci));
            }
        }
        let judged = ply.checked_sub(1).and_then(|n| review?.judged.get(n)?.as_ref());
        if let Some(nag) = judged.and_then(|j| nag(j.verdict)) {
            let _ = write!(out, " ${nag}");
        }
        let score = review.and_then(|r| r.evals[ply].as_ref()).and_then(|e| e.text.parse::<Score>().ok());
        let eval = score.map(|s| format!("[%eval {}]", s.to_string().trim_start_matches('+')));
        let rating = judged.map(|j| {
            let better = j.better.as_ref().map(|b| format!(" Better: {} ({})", b.san, clean(&b.line)));
            format!("Rating: {}.{}", j.verdict.name(), better.unwrap_or_default())
        });
        let about: Vec<_> = eval.into_iter().chain(rating).collect();
        if !about.is_empty() {
            comments.push(about.join(" "));
        }
        for remark in remarks.iter().filter(|r| r.ply == ply || (ply == game.moves().len() && r.ply > ply)) {
            let arrow = |a: &Arrow| format!("{}{}{}", if a.reply { 'Y' } else { 'G' }, a.from, a.to);
            let arrows: Vec<_> = remark.arrows.iter().map(arrow).collect();
            let arrows = if arrows.is_empty() { String::new() } else { format!("[%cal {}] ", arrows.join(",")) };
            comments.push(format!("{arrows}{}{}", remark.by.prefix(), clean(&remark.text)));
        }
        number = !comments.is_empty() || ply == 0;
        for comment in &comments {
            let _ = write!(out, " {{{comment}}}");
        }
        if ply > 0 || !comments.is_empty() {
            out.push(if comments.is_empty() { ' ' } else { '\n' });
        }
    }
    out + game.outcome().map_or("*", |o| o.score()) + "\n"
}

/// A comment ends at the first closing brace, whatever comes before it.
fn clean(text: &str) -> String {
    text.trim().replace('{', "(").replace('}', ")").replace("[%", "[ %")
}

fn nag(verdict: Verdict) -> Option<u8> {
    Some(match verdict {
        Verdict::Great => 1,
        Verdict::Mistake => 2,
        Verdict::Brilliant => 3,
        Verdict::Blunder => 4,
        Verdict::Inaccuracy => 6,
        Verdict::Forced => 7,
        _ => return None,
    })
}

#[derive(Debug, PartialEq)]
enum Token {
    Move(String),
    Comment(String),
    Nag(u8),
}

/// The first game's tags, its moves with what is written about them, and its result.
type Parts = (Vec<(String, String)>, Vec<Token>, String);

fn split(text: &str) -> Result<Parts, String> {
    let (mut tags, mut tokens, mut result) = (Vec::new(), Vec::new(), "*".to_owned());
    let mut chars = text.trim_start_matches('\u{feff}').chars().peekable();
    // How many variations it is inside of; they are left out.
    let mut depth = 0_usize;
    let mut fresh = true;
    while let Some(c) = chars.next() {
        let line_start = std::mem::replace(&mut fresh, c == '\n');
        match c {
            '%' if line_start => while chars.next_if(|c| *c != '\n').is_some() {},
            c if c.is_whitespace() => {}
            '{' => {
                let mut comment = String::new();
                loop {
                    match chars.next() {
                        Some('}') => break,
                        Some(c) => comment.push(c),
                        None => return Err("A comment has no end".into()),
                    }
                }
                if depth == 0 {
                    tokens.push(Token::Comment(comment.trim().to_owned()));
                }
            }
            ';' => {
                let mut comment = String::new();
                while let Some(c) = chars.next_if(|c| *c != '\n') {
                    comment.push(c);
                }
                if depth == 0 {
                    tokens.push(Token::Comment(comment.trim().to_owned()));
                }
            }
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            // The next game.
            '[' if tokens.iter().any(|t| matches!(t, Token::Move(_))) => break,
            '[' => {
                let mut name = String::new();
                while let Some(c) = chars.next_if(|c| *c != '"' && *c != ']') {
                    name.push(c);
                }
                let mut value = String::new();
                if chars.next() == Some('"') {
                    loop {
                        match chars.next() {
                            Some('"') => break,
                            Some('\\') => value.extend(chars.next()),
                            Some(c) => value.push(c),
                            None => return Err("A tag has no end".into()),
                        }
                    }
                    chars.next_if(|c| *c == ']');
                }
                tags.push((name.trim().to_owned(), value));
            }
            c => {
                let mut word = c.to_string();
                while let Some(c) = chars.next_if(|c| !c.is_whitespace() && !"{}();".contains(*c)) {
                    word.push(c);
                }
                if depth > 0 {
                    continue;
                }
                if ["1-0", "0-1", "1/2-1/2", "½-½", "*"].contains(&word.as_str()) {
                    result = word;
                    break;
                }
                // `12.`, `12...` and `12.e4`, but not `0-0`.
                let rest = word.trim_start_matches(|c: char| c.is_ascii_digit());
                let word = if rest.len() < word.len() && (rest.is_empty() || rest.starts_with('.')) { rest } else { &word };
                let word = word.trim_start_matches('.');
                if let Some(number) = word.strip_prefix('$') {
                    tokens.extend(number.parse().ok().map(Token::Nag));
                } else if !word.is_empty() && word != "e.p." {
                    let bare = word.trim_end_matches(['!', '?']);
                    if !bare.is_empty() {
                        tokens.push(Token::Move(bare.to_owned()));
                    }
                    let sign = ["!", "?", "!!", "??", "!?", "?!"].iter().position(|s| *s == &word[bare.len()..]);
                    tokens.extend(sign.map(|n| Token::Nag(n as u8 + 1)));
                }
            }
        }
    }
    Ok((tags, tokens, result))
}

/// Takes the commands such as `[%eval 0.3]` out of a comment.
fn commands(comment: &str) -> (Vec<(String, String)>, String) {
    let (mut found, mut text, mut rest) = (Vec::new(), String::new(), comment);
    while let Some((before, after)) = rest.split_once("[%") {
        let Some((command, behind)) = after.split_once(']') else { break };
        let (name, value) = command.split_once(' ').unwrap_or((command, ""));
        found.push((name.to_owned(), value.trim().to_owned()));
        text += before;
        rest = behind;
    }
    (found, (text + rest).trim().to_owned())
}

/// `Rating: Miss. Better: Nf3 (12. Nf3 d5)`
fn rating(text: &str) -> Option<(Verdict, Option<(String, String)>)> {
    let (name, rest) = text.strip_prefix("Rating: ")?.split_once('.')?;
    let verdict = Verdict::ALL.into_iter().find(|v| v.name() == name)?;
    let better = rest.trim().strip_prefix("Better: ").and_then(|b| b.split_once(" ("));
    Some((verdict, better.map(|(san, line)| (san.to_owned(), line.trim_end_matches(')').to_owned()))))
}

/// Reads the first game in `text`, or says what is wrong with it. Takes a moment for a long one.
pub fn read(text: &str) -> Result<Record, String> {
    let (tags, tokens, result) = split(text)?;
    let tag = |name: &str| tags.iter().find(|(n, _)| n == name).map(|(_, v)| v.trim()).filter(|v| !v.is_empty());
    if tags.is_empty() && !tokens.iter().any(|t| matches!(t, Token::Move(_))) {
        return Err("There is no game in it".into());
    }
    let kinds: Vec<Kind> = match tag(PIECES) {
        Some(text) => serde_json::from_str(text).map_err(|e| format!("Its pieces can't be read: {e}"))?,
        None => Vec::new(),
    };
    // No file may point at another one.
    let kinds: Vec<_> = kinds.into_iter().map(|k| Kind { pictures: Default::default(), ..k }).collect();
    let mut game = match tag("FEN") {
        Some(fen) => Game::with_kinds(fen, &kinds)?,
        None => Game::default(),
    };
    let (mut remarks, mut noted) = (Vec::<Remark>::new(), vec![Noted::default()]);
    let mut tokens = tokens.into_iter().peekable();
    while let Some(token) = tokens.next() {
        let ply = game.moves().len();
        match token {
            Token::Move(text) => {
                if ply == LONGEST {
                    return Err(format!("It has more than {LONGEST} moves"));
                }
                let illegal = match tokens.peek() {
                    Some(Token::Comment(c)) => c.strip_prefix("illegal: ").map(str::to_owned),
                    _ => None,
                };
                let played = match &illegal {
                    Some(mv) => game.play_unchecked(mv).map(|_| ()),
                    None => game.play_on(&text).map(|_| ()),
                };
                played.map_err(|why| format!("Move {} ({text}) can't be played: {why}", game.board().fullmove_number()))?;
                if illegal.is_some() {
                    tokens.next();
                }
                noted.push(Noted::default());
            }
            Token::Nag(n) => {
                let verdict = Verdict::ALL.into_iter().find(|v| nag(*v) == Some(n));
                if ply > 0 && noted[ply].verdict.is_none() {
                    noted[ply].verdict = verdict;
                }
            }
            Token::Comment(comment) => {
                let (commands, text) = commands(&comment);
                let mut arrows = Vec::new();
                for (name, value) in commands {
                    match name.as_str() {
                        // Some add the depth after a comma.
                        "eval" => noted[ply].score = value.split(',').next().and_then(|v| v.parse().ok()),
                        "cal" => arrows.extend(value.split(',').filter_map(|a| {
                            let (from, to) = (a.get(1..3)?.parse::<Square>().ok()?, a.get(3..5)?.parse::<Square>().ok()?);
                            Some((a.starts_with('Y'), from, to))
                        })),
                        _ => {}
                    }
                }
                if let Some((verdict, better)) = rating(&text).filter(|_| ply > 0) {
                    (noted[ply].verdict, noted[ply].better) = (Some(verdict), better);
                    continue;
                }
                let named = By::NAMED.into_iter().find_map(|(by, name)| Some((by, text.strip_prefix(name)?)));
                let (by, text) = named.unwrap_or((By::Nobody, &text));
                let arrows = match by {
                    By::Player(side) => {
                        let arrow = |(reply, from, to)| Arrow { side: if reply { !side } else { side }, reply, from, to };
                        arrows.into_iter().take(8).map(arrow).collect()
                    }
                    _ => Vec::new(),
                };
                if !text.is_empty() {
                    remarks.push(Remark { ply, by, text: text.to_owned(), arrows });
                }
            }
        }
    }
    let result = if result == "*" { tag("Result").unwrap_or("*").to_owned() } else { result };
    let ending = match game.outcome() {
        Some(outcome) => outcome.text(),
        None if result == "*" => String::new(),
        None => tag("Termination").map_or(result.clone(), str::to_owned),
    };
    let names = ["White", "Black"].map(|side| tag(side).filter(|n| *n != "?").unwrap_or(side).to_owned());
    let seats = [(&names[0], "WhiteType"), (&names[1], "BlackType")].map(|(name, kind)| seat(name, tag(kind) == Some("program")));
    let review = Review::recorded(&game, tag("Annotator").unwrap_or_default(), noted, &result);
    Ok(Record { names, seats, game, ending, remarks, review })
}

/// Who that may have been. Never plays, so an engine needs no program.
fn seat(name: &str, program: bool) -> Seat {
    use BackendKind::{Agy, Claude, Codex, Kimi, Local};
    for kind in [Agy, Claude, Codex, Kimi, Local] {
        if let Some(rest) = name.strip_prefix(kind.label()).filter(|r| r.is_empty() || r.starts_with(" (")) {
            let model = rest.trim().trim_start_matches('(').trim_end_matches(')');
            return Seat::Agent { kind, model: (!model.is_empty()).then(|| model.to_owned()), effort: None };
        }
    }
    if program || name.to_lowercase().contains("stockfish") {
        let path = if name.starts_with(builtin::NAME) { builtin::PATH } else { "" };
        return Seat::Engine { name: name.to_owned(), path: path.into(), millis: 0, elo: None };
    }
    Seat::Human
}

/// What other sites can make sense of: the game from the first position after which everything is chess, and
/// how many moves that leaves out.
pub fn plain(game: &Game) -> Option<(usize, Game)> {
    let count = game.moves().len();
    (0..=count).find_map(|n| {
        if game.positions()[n..].iter().any(|p| p.has_fairies()) || game.moves()[n..].iter().any(|m| !m.legal) {
            return None;
        }
        let mut plain = if n == 0 && game.is_standard_start() {
            Game::default()
        } else {
            Game::from_fen(&game.positions()[n].to_string()).ok()?
        };
        for m in &game.moves()[n..] {
            plain.play(&m.uci).ok()?;
        }
        Some((n, plain))
    })
}

#[cfg(test)]
mod tests;
