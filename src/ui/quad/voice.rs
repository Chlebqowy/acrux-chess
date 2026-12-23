//! Reads aloud what is said, each side with a voice of its own.

use crate::quad::table::{ENGINE, Kind, Line, Table};
use crate::quad::{Side, Square};
use crate::speech::{Blend, Cue, Kokoro, Speaker, Style, discover, sentences};
use crate::ui::speech::blend_menu;
use crate::ui::state_dir;
use egui::containers::menu::{MenuButton, MenuConfig};
use egui::{Button, Checkbox, PopupCloseBehavior, Slider, Ui, Vec2};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

type Own = BTreeMap<String, Blend>;

/// Fade-in, hold, and fade-out durations (in seconds) for a pronounced square.
const FADE_IN: f32 = 0.14;
const HOLD: f32 = 0.55;
const FADE_OUT: f32 = 0.65;
const FLASH_TOTAL: f32 = FADE_IN + HOLD + FADE_OUT;

/// A square glowing on the board because an agent just pronounced it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Pronounced {
    pub square: Square,
    pub side: Side,
    pub alpha: f32,
}

#[derive(Debug, Clone, Copy)]
struct Flash {
    square: Square,
    side: Side,
    at: Instant,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct Voices {
    sides: [Blend; 4],
    speed: f32,
    volume: f32,
}

impl Default for Voices {
    fn default() -> Self {
        Self { sides: ["am_fenrir", "bm_george", "af_heart", "bf_emma"].map(Blend::of), speed: 1.1, volume: 1.0 }
    }
}

impl Voices {
    /// Someone may have emptied one in the file.
    pub(super) fn mend(&mut self) {
        for (blend, usual) in self.sides.iter_mut().zip(Self::default().sides) {
            if blend.0.is_empty() {
                *blend = usual;
            }
        }
    }
}

#[derive(Default)]
pub(super) struct Reader {
    kokoro: Option<Option<Kokoro>>,
    speaker: Option<Speaker>,
    /// Lines of the log before this one were read or skipped.
    next: usize,
    /// Turns that someone went to quietly.
    muted: BTreeSet<usize>,
    /// Who had which voice when it was last looked at, for the history.
    heard: Option<[Blend; 4]>,
    /// Sequence number of the last playing clip whose cues were scheduled.
    last_seq: u64,
    /// Scheduled and active square flashes.
    flashes: Vec<Flash>,
}

fn player(table: &Table, side: Side) -> Option<String> {
    table.seat(side).shared().map_or_else(|| Some(ENGINE.to_owned()), |s| s.player())
}

/// Whether this side speaks with the voice that belongs to its player. Two can't have it at once.
fn owns(table: &Table, own: &Own, side: Side) -> Option<String> {
    let name = player(table, side).filter(|p| own.contains_key(p))?;
    let first = Side::ALL.into_iter().find(|s| player(table, *s).as_ref() == Some(&name));
    (first == Some(side)).then_some(name)
}

impl Reader {
    /// Reads what is new. Returns whether machines should wait for it.
    pub(super) fn follow(&mut self, table: &Table, voices: &Voices, own: &Own, looking_back: bool) -> bool {
        self.next = self.next.min(table.log().len());
        self.heard = Some(Side::ALL.map(|s| owns(table, own, s).map_or_else(|| voices.sides[s as usize].clone(), |p| own[&p].clone())));
        // What comes in meanwhile is read on the way back.
        if self.speaker.is_none() || looking_back {
            return false;
        }
        for n in std::mem::replace(&mut self.next, table.log().len())..table.log().len() {
            let line = &table.log()[n];
            if !self.muted.contains(&line.after) {
                self.say(table, voices, line);
            }
        }
        self.open() > 0
    }

    fn say(&self, table: &Table, voices: &Voices, line: &Line) {
        let spoken = line.kind != Kind::Note && !line.text.is_empty() && table.visible(line);
        // A person knows what they wrote.
        let Some(from) = line.from.filter(|s| spoken && player(table, *s).is_some()) else { return };
        if let (Some(speaker), Some(heard)) = (&self.speaker, &self.heard) {
            let parts = prepare_quad_speech(&addressed_text(line));
            speaker.say_cued(parts, Style { voice: heard[from as usize].clone(), speed: voices.speed, volume: voices.volume }, from as u64);
        }
    }

    /// What was said about one turn.
    pub(super) fn read(&self, table: &Table, voices: &Voices, ply: usize) {
        for line in table.log().iter().filter(|l| l.after == ply) {
            self.say(table, voices, line);
        }
    }

    pub(super) fn skip_to(&mut self, line: usize) {
        self.next = line;
        self.muted.clear();
    }

    pub(super) fn mute(&mut self, ply: usize, quiet: bool) {
        if quiet {
            self.muted.insert(ply);
        } else {
            self.muted.remove(&ply);
        }
    }

    pub(super) fn stop(&mut self) {
        if let Some(speaker) = &self.speaker {
            speaker.stop();
        }
        let now = Instant::now();
        self.flashes.retain(|f| f.at <= now);
    }

    /// Squares currently highlighted as they are pronounced; schedules repaints while animating.
    pub(super) fn highlights(&mut self, ui: &Ui) -> Vec<Pronounced> {
        let now = Instant::now();
        match self.speaker.as_ref().and_then(Speaker::playing) {
            Some(playing) if playing.seq != self.last_seq => {
                self.last_seq = playing.seq;
                // Drop unstarted cues from any previous sentence that finished early.
                self.flashes.retain(|f| f.at <= now);
                let side = Side::ALL[(playing.tag as usize) % 4];
                for cue in playing.cues {
                    if let Some(square) = unpack_square(cue.code) {
                        let at = playing.started + playing.duration.mul_f32(cue.frac.clamp(0.0, 0.98));
                        self.flashes.push(Flash { square, side, at });
                    }
                }
            }
            None => self.flashes.retain(|f| f.at <= now),
            _ => {}
        }
        let (active, next_at) = self.active_at(now);
        if !active.is_empty() {
            ui.ctx().request_repaint();
        } else if let Some(wait) = next_at.and_then(|at| at.checked_duration_since(now)) {
            ui.ctx().request_repaint_after(wait);
        }
        active
    }

    fn active_at(&mut self, now: Instant) -> (Vec<Pronounced>, Option<Instant>) {
        let total = Duration::from_secs_f32(FLASH_TOTAL);
        self.flashes.retain(|f| now < f.at + total);
        let mut out: Vec<Pronounced> = Vec::new();
        let mut next_at: Option<Instant> = None;
        for flash in &self.flashes {
            if now < flash.at {
                next_at = Some(next_at.map_or(flash.at, |cur| cur.min(flash.at)));
                continue;
            }
            let alpha = flash_alpha((now - flash.at).as_secs_f32());
            if alpha <= 0.0 {
                continue;
            }
            if let Some(existing) = out.iter_mut().find(|p| p.square == flash.square) {
                if alpha >= existing.alpha {
                    *existing = Pronounced { square: flash.square, side: flash.side, alpha };
                }
            } else {
                out.push(Pronounced { square: flash.square, side: flash.side, alpha });
            }
        }
        (out, next_at)
    }

    #[cfg(test)]
    pub(super) fn push_flash(&mut self, square: Square, side: Side, at: Instant) {
        self.flashes.push(Flash { square, side, at });
    }

    pub(super) fn open(&self) -> usize {
        self.speaker.as_ref().map_or(0, Speaker::open)
    }

    pub(super) fn trouble(&self) -> Option<String> {
        self.speaker.as_ref()?.trouble()
    }

    fn switch(&mut self, ui: &Ui, table: &Table, on: bool) {
        self.speaker = None;
        if let (true, Some(Some(kokoro))) = (on, &self.kokoro) {
            let ctx = ui.ctx().clone();
            let cache = state_dir().map(|dir| dir.join("speech"));
            self.speaker = Some(Speaker::start(table.runtime(), kokoro.clone(), cache, Arc::new(move || ctx.request_repaint())));
            // Only what is said from now on.
            self.next = table.log().len();
        }
    }

    pub(super) fn menu(&mut self, ui: &mut Ui, size: Vec2, table: &Table, voices: &mut Voices, own: &mut Own) {
        let config = MenuConfig::new().close_behavior(PopupCloseBehavior::CloseOnClickOutside);
        let on = self.speaker.is_some();
        MenuButton::from_button(Button::new("Speech").selected(on).min_size(size)).config(config).ui(ui, |ui| {
            let found = self.kokoro.get_or_insert_with(discover).is_some();
            let mut wanted = on;
            ui.add_enabled(found, Checkbox::new(&mut wanted, "Read aloud what is said"))
                .on_hover_text("With Kokoro, on this computer")
                .on_disabled_hover_text(
                    "Needs a folder with kokoro-v1.0.onnx, voices-v1.0.bin and a Python environment with kokoro-onnx, such as ~/voice",
                );
            if wanted != on {
                self.switch(ui, table, wanted);
            }
            let known = self.speaker.as_ref().map(Speaker::voices).unwrap_or_default();
            for side in Side::ALL {
                let Some(name) = player(table, side) else { continue };
                ui.push_id(side as usize, |ui| {
                    let owner = owns(table, own, side);
                    let blend = match &owner {
                        Some(player) => own.get_mut(player),
                        None => None,
                    };
                    blend_menu(ui, side.name(), blend.unwrap_or(&mut voices.sides[side as usize]), &known, on);
                    let mut keeps = owner.is_some();
                    let free = keeps || !own.contains_key(&name);
                    let check = ui.add_enabled(free, Checkbox::new(&mut keeps, format!("Always {name}'s voice")));
                    let check = check.on_hover_text(format!("{name} keeps it in every game")).on_disabled_hover_text("Another side speaks with it already");
                    if check.changed() {
                        if keeps {
                            own.insert(name, voices.sides[side as usize].clone());
                        } else {
                            own.remove(&name);
                        }
                    }
                });
            }
            ui.separator();
            ui.add(Slider::new(&mut voices.speed, 0.7..=1.6).text("Speed"));
            ui.add(Slider::new(&mut voices.volume, 0.0..=1.0).text("Volume"));
            if ui.add_enabled(self.open() > 0, Button::new("Skip")).clicked() {
                self.stop();
            }
        });
    }
}

fn flash_alpha(elapsed: f32) -> f32 {
    if elapsed < 0.0 || elapsed >= FLASH_TOTAL {
        return 0.0;
    }
    if elapsed < FADE_IN {
        let u = elapsed / FADE_IN;
        1.0 - (1.0 - u).powi(3)
    } else if elapsed < FADE_IN + HOLD {
        1.0
    } else {
        let u = ((elapsed - FADE_IN - HOLD) / FADE_OUT).clamp(0.0, 1.0);
        (1.0 - u).powi(2)
    }
}

fn pack_square(square: Square) -> u32 {
    (square.x() as u32) | ((square.y() as u32) << 8)
}

fn unpack_square(code: u32) -> Option<Square> {
    Square::new((code & 0xff) as i8, ((code >> 8) & 0xff) as i8)
}

fn addressed_text(line: &Line) -> String {
    let Kind::Told(to) = &line.kind else {
        return line.text.clone();
    };
    let who = match to.as_slice() {
        [] => "everyone".to_owned(),
        [one] => one.name().to_owned(),
        [a, b] => format!("{} and {}", a.name(), b.name()),
        many => {
            let names: Vec<_> = many.iter().map(|s| s.name()).collect();
            format!("{}, and {}", names[..names.len() - 1].join(", "), names[names.len() - 1])
        }
    };
    format!("To {who}: {}", line.text)
}

/// Converts four-player text into spoken sentences with normalized timing cues for every mentioned square.
fn prepare_quad_speech(text: &str) -> Vec<(String, Vec<Cue>)> {
    let plain = text.replace(['*', '`', '#', '_'], " ").replace(['–', '—'], ", ").replace('…', "...");
    sentences(&plain)
        .into_iter()
        .filter_map(|sentence| {
            let (spoken, cues) = quad_sentence(&sentence);
            (!spoken.is_empty()).then_some((spoken, cues))
        })
        .collect()
}

fn quad_sentence(sentence: &str) -> (String, Vec<Cue>) {
    let raw: Vec<&str> = sentence.split_whitespace().collect();
    let mut spoken = String::new();
    let mut weight = 0.0f32;
    let mut raw_cues: Vec<(Square, f32)> = Vec::new();

    for (n, w) in raw.iter().enumerate() {
        let number = w.strip_suffix('.').is_some_and(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit()));
        let before_move = || {
            let next = raw.get(n + 1).map(|w| w.trim_end_matches([',', ';', ':', '.', '!', '?', ')']));
            next.is_some_and(|m| quad_spoken_token(m).is_some())
        };
        if number && before_move() {
            continue;
        }
        let open = w.trim_start_matches(['(', '"', '“', '\'', '[']);
        let core = open.trim_end_matches([')', '"', '”', '\'', ']', ',', ';', ':', '.', '!', '?']);
        let tail: String = open[core.len()..].chars().filter(|c| matches!(c, ',' | ';' | ':' | '.' | '!' | '?')).collect();
        let digits = core.len() - core.trim_start_matches(|c: char| c.is_ascii_digit()).len();
        let after = &core[digits..];
        let unnumbered = after.trim_start_matches('.');
        let numbered = digits > 0 && (after.starts_with('.') || (after.is_empty() && open[core.len()..].starts_with("...")));
        if numbered && unnumbered.is_empty() {
            continue;
        }
        let candidate = if numbered || digits == 0 { unnumbered } else { core };
        let (base, possessive) = candidate
            .strip_suffix("'s")
            .or_else(|| candidate.strip_suffix("’s"))
            .map_or((candidate, ""), |b| (b, "'s"));

        if !spoken.is_empty() {
            spoken.push(' ');
            weight += 0.35;
        }
        if let Some((part, squares)) = quad_spoken_compound(base) {
            for (sq, rel) in squares {
                raw_cues.push((sq, weight + rel));
            }
            weight += speech_weight(&part);
            spoken.push_str(&part);
        } else {
            weight += speech_weight(base);
            spoken.push_str(base);
        }
        if !possessive.is_empty() {
            weight += speech_weight(possessive);
            spoken.push_str(possessive);
        }
        if !tail.is_empty() {
            weight += speech_weight(&tail);
            spoken.push_str(&tail);
        }
    }

    let total = weight.max(1.0);
    let cues = raw_cues.into_iter().map(|(sq, at)| Cue { frac: (at / total).clamp(0.0, 0.98), code: pack_square(sq) }).collect();
    (spoken, cues)
}

fn quad_spoken_compound(text: &str) -> Option<(String, Vec<(Square, f32)>)> {
    if let Some(res) = quad_spoken_token(text) {
        return Some(res);
    }
    if !text.contains(['/', '-']) {
        return None;
    }
    let joint = if text.contains('/') { " or " } else { " " };
    let mut out = String::new();
    let mut weight = 0.0f32;
    let mut cues = Vec::new();
    let mut any_move = false;
    for part in text.split(['/', '-']) {
        if !out.is_empty() {
            weight += speech_weight(joint);
            out.push_str(joint);
        }
        if let Some((said, squares)) = quad_spoken_token(part) {
            any_move = true;
            for (sq, rel) in squares {
                cues.push((sq, weight + rel));
            }
            weight += speech_weight(&said);
            out.push_str(&said);
        } else {
            weight += speech_weight(part);
            out.push_str(part);
        }
    }
    any_move.then_some((out, cues))
}

/// Parses a single four-player square or move token into spoken words and relative speech-weight offsets for each square.
fn quad_spoken_token(text: &str) -> Option<(String, Vec<(Square, f32)>)> {
    let (text, end) = match text.strip_suffix('#') {
        Some(rest) => (rest, " checkmate"),
        None => match text.strip_suffix('+') {
            Some(rest) => (rest, " check"),
            None => (text, ""),
        },
    };
    match text {
        "O-O" | "0-0" => return Some((format!("castles kingside{end}"), Vec::new())),
        "O-O-O" | "0-0-0" => return Some((format!("castles queenside{end}"), Vec::new())),
        _ => {}
    }
    if !text.is_ascii() || text.is_empty() {
        return None;
    }
    let (text, promotion) = match text.split_once('=') {
        Some((rest, piece)) => (rest, Some(piece_name(piece.chars().next()?)?)),
        None => (text, None),
    };
    let speak_sq = |sq: Square| format!("{} {}", (b'A' + sq.x() as u8) as char, sq.y() + 1);
    let parse_sq = |s: &str| -> Option<Square> {
        let lower = s.to_ascii_lowercase();
        let bytes = lower.as_bytes();
        if !matches!(bytes.len(), 2 | 3) || !bytes[0].is_ascii_lowercase() || !bytes[1..].iter().all(u8::is_ascii_digit) {
            return None;
        }
        lower.parse::<Square>().ok()
    };

    // Pure square: e.g. `d4`, `g13`, `m10`.
    if let Some(sq) = parse_sq(text) {
        let mut said = speak_sq(sq);
        if let Some(piece) = promotion {
            said.push_str(&format!(" promotes to {piece}"));
        }
        said.push_str(end);
        return Some((said, vec![(sq, 0.0)]));
    }

    // Two concatenated squares (UCI): e.g. `d2d4`, `m10k10`, `g13g12`.
    if text.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        && let Some((split, _)) = text.char_indices().skip(1).find(|(_, c)| c.is_ascii_alphabetic())
        && let (Some(from), Some(to)) = (parse_sq(&text[..split]), parse_sq(&text[split..]))
    {
        let first = speak_sq(from);
        let second = speak_sq(to);
        let mid = " ";
        let second_at = speech_weight(&first) + speech_weight(mid);
        let mut said = format!("{first}{mid}{second}");
        if let Some(piece) = promotion {
            said.push_str(&format!(" promotes to {piece}"));
        }
        said.push_str(end);
        return Some((said, vec![(from, 0.0), (to, second_at)]));
    }

    // Optional leading piece letter (and optional `i` for illegal notation like `Qig1xa7`).
    let (piece, rest) = match text.chars().next() {
        Some(c) if c.is_ascii_uppercase() => (Some(piece_name(c)?), &text[1..]),
        _ => (None, text),
    };
    let rest = if piece.is_some() { rest.strip_prefix('i').unwrap_or(rest) } else { rest };

    let mut out = String::new();
    let mut cues = Vec::new();
    let push_word = |out: &mut String, word: &str| {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(word);
    };
    if let Some(piece) = piece {
        push_word(&mut out, piece);
    }

    if let Some((from_str, to_str)) = rest.split_once('x') {
        let to = parse_sq(to_str)?;
        if let Some(from) = parse_sq(from_str) {
            let at = if out.is_empty() { 0.0 } else { speech_weight(&out) + 0.35 };
            cues.push((from, at));
            push_word(&mut out, &speak_sq(from));
        } else if !from_str.is_empty() {
            let valid_disambig = (from_str.len() == 1 && matches!(from_str.as_bytes()[0], b'a'..=b'n'))
                || (matches!(from_str.len(), 1 | 2) && from_str.bytes().all(|b| b.is_ascii_digit()));
            if !valid_disambig {
                return None;
            }
            push_word(&mut out, &from_str.to_ascii_uppercase());
        }
        push_word(&mut out, "takes");
        let at = speech_weight(&out) + 0.35;
        cues.push((to, at));
        push_word(&mut out, &speak_sq(to));
    } else if let Some(to) = parse_sq(rest) {
        let at = if out.is_empty() { 0.0 } else { speech_weight(&out) + 0.35 };
        cues.push((to, at));
        push_word(&mut out, &speak_sq(to));
    } else if piece.is_some() {
        // Disambiguated piece move like `Nbd2`, `R1e2`, `R10e10`, `Nd1e3`.
        let split = rest.char_indices().skip(1).find(|(_, c)| c.is_ascii_alphabetic())?.0;
        let (from_str, to_str) = rest.split_at(split);
        let to = parse_sq(to_str)?;
        if let Some(from) = parse_sq(from_str) {
            let at = speech_weight(&out) + 0.35;
            cues.push((from, at));
            push_word(&mut out, &speak_sq(from));
        } else {
            let valid_disambig = (from_str.len() == 1 && matches!(from_str.as_bytes()[0], b'a'..=b'n'))
                || (matches!(from_str.len(), 1 | 2) && from_str.bytes().all(|b| b.is_ascii_digit()));
            if !valid_disambig {
                return None;
            }
            push_word(&mut out, &from_str.to_ascii_uppercase());
        }
        let at = speech_weight(&out) + 0.35;
        cues.push((to, at));
        push_word(&mut out, &speak_sq(to));
    } else {
        return None;
    }

    if let Some(piece) = promotion {
        push_word(&mut out, &format!("promotes to {piece}"));
    }
    out.push_str(end);
    Some((out, cues))
}

fn piece_name(letter: char) -> Option<&'static str> {
    Some(match letter {
        'K' => "king",
        'Q' => "queen",
        'R' => "rook",
        'B' => "bishop",
        'N' => "knight",
        _ => return None,
    })
}

/// Estimates relative speaking time of a spoken fragment so square cues align with audio playback.
fn speech_weight(text: &str) -> f32 {
    let mut total = 0.0f32;
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if b.is_ascii_digit() {
            let start = i;
            while i < bytes.len() && bytes[i].is_ascii_digit() {
                i += 1;
            }
            total += if i - start >= 2 { 5.5 } else { 3.5 };
            continue;
        }
        if b.is_ascii_uppercase()
            && (i == 0 || bytes[i - 1] == b' ')
            && (i + 1 == bytes.len() || !bytes[i + 1].is_ascii_alphabetic())
        {
            // Spoken single letter like "D" or "M".
            total += 2.5;
        } else if b.is_ascii_alphanumeric() {
            total += 1.0;
        } else if b == b' ' {
            total += 0.35;
        } else if matches!(b, b',' | b';' | b':') {
            total += 4.0;
        } else if matches!(b, b'.' | b'!' | b'?') {
            total += 6.0;
        }
        i += 1;
    }
    total
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_four_player_squares_and_timing_cues() {
        let parts = prepare_quad_speech("I push d2-d4 to eye g13, watching m10k10 and Nd1-e3 (not a1 or 4-player).");
        assert_eq!(parts.len(), 1);
        let (spoken, cues) = &parts[0];
        assert!(spoken.contains("D 2 D 4") && spoken.contains("G 13") && spoken.contains("M 10 K 10") && spoken.contains("knight D 1 E 3"), "{spoken}");
        let squares: Vec<String> = cues.iter().filter_map(|c| unpack_square(c.code).map(|s| s.to_string())).collect();
        assert_eq!(squares, ["d2", "d4", "g13", "m10", "k10", "d1", "e3"]);
        for pair in cues.windows(2) {
            assert!(pair[0].frac < pair[1].frac, "{cues:?}");
        }
        assert!(cues[0].frac > 0.0 && cues.last().unwrap().frac < 0.95);
    }

    #[test]
    fn flash_fades_in_quickly_holds_and_fades_out() {
        assert_eq!(flash_alpha(-0.1), 0.0);
        let early = flash_alpha(FADE_IN * 0.5);
        assert!(early > 0.7 && early < 1.0, "{early}");
        assert_eq!(flash_alpha(FADE_IN + 0.1), 1.0);
        let late = flash_alpha(FADE_IN + HOLD + FADE_OUT * 0.5);
        assert!(late > 0.1 && late < 0.4, "{late}");
        assert_eq!(flash_alpha(FLASH_TOTAL + 0.01), 0.0);

        let mut reader = Reader::default();
        let now = Instant::now();
        let sq: Square = "g13".parse().unwrap();
        reader.push_flash(sq, Side::Yellow, now - Duration::from_secs_f32(FADE_IN + 0.05));
        let (active, _) = reader.active_at(now);
        assert_eq!(active, [Pronounced { square: sq, side: Side::Yellow, alpha: 1.0 }]);
    }

    #[test]
    fn spoken_messages_name_who_they_address() {
        let line = |kind, text: &str| Line { from: Some(Side::Red), after: 1, kind, text: text.into(), ideas: Vec::new() };
        assert_eq!(addressed_text(&line(Kind::Comment, "I push d4.")), "I push d4.");
        assert_eq!(addressed_text(&line(Kind::Told(Vec::new()), "Watch g13!")), "To everyone: Watch g13!");
        assert_eq!(addressed_text(&line(Kind::Told(vec![Side::Blue]), "Truce?")), "To Blue: Truce?");
        assert_eq!(addressed_text(&line(Kind::Told(vec![Side::Blue, Side::Green]), "Stop Yellow.")), "To Blue and Green: Stop Yellow.");
        assert_eq!(
            addressed_text(&line(Kind::Told(vec![Side::Blue, Side::Yellow, Side::Green]), "Hi.")),
            "To Blue, Yellow, and Green: Hi."
        );
        // Square cues are still extracted cleanly after the recipient prefix.
        let parts = prepare_quad_speech(&addressed_text(&line(Kind::Told(vec![Side::Blue]), "Attack g13!")));
        assert_eq!(parts[0].0, "To Blue: Attack G 13!");
        assert_eq!(unpack_square(parts[0].1[0].code).unwrap().to_string(), "g13");
        assert!(parts[0].1[0].frac > 0.4);
    }
}
