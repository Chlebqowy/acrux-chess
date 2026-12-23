//! Reads the players' comments aloud with Kokoro, on this computer. Kokoro is a Python program, so a
//! small helper (`speech.py`) stays open and turns one sentence at a time into a sound file; the next
//! sentence is made while the last one plays. The files are kept for the next time it is read.

use crate::game::Kind;
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use tokio::sync::{Notify, mpsc};

const MODEL: &str = "kokoro-v1.0.onnx";
const VOICES: &str = "voices-v1.0.bin";
const PLAYERS: [(&str, &[&str]); 4] =
    [("pw-play", &[]), ("paplay", &[]), ("aplay", &["-q"]), ("ffplay", &["-nodisp", "-autoexit", "-loglevel", "quiet"])];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Kokoro {
    folder: PathBuf,
    python: PathBuf,
}

/// A folder with Kokoro's two model files and a Python environment that has `kokoro_onnx`.
pub fn discover() -> Option<Kokoro> {
    let home = PathBuf::from(std::env::var_os("HOME")?);
    let named = std::env::var_os("ACRUX_CHESS_KOKORO").map(PathBuf::from);
    let usual = ["voice", ".local/share/kokoro", ".local/share/acrux-chess/kokoro", "Important/voice"];
    named.into_iter().chain(usual.map(|p| home.join(p))).find_map(|folder| {
        let python = ["tts-venv", ".venv", "venv"].map(|v| folder.join(v).join("bin/python")).into_iter().find(|p| p.is_file())?;
        (folder.join(MODEL).is_file() && folder.join(VOICES).is_file()).then_some(Kokoro { folder, python })
    })
}

/// One or more of Kokoro's voices and their shares, which needn't add up to anything.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Blend(pub Vec<(String, f32)>);

impl Blend {
    pub const MOST: usize = 4;

    pub fn of(voice: &str) -> Self {
        Self(vec![(voice.to_owned(), 1.0)])
    }

    /// The parts that are heard. Never empty: if nothing has a share, all have the same.
    fn parts(&self) -> Vec<(String, f32)> {
        let heard: Vec<_> = self.0.iter().filter(|(_, share)| *share > 0.0).cloned().collect();
        if heard.is_empty() { self.0.iter().map(|(name, _)| (name.clone(), 1.0)).collect() } else { heard }
    }

    /// How much of the voice is part `n`, in percent.
    pub fn percent(&self, n: usize) -> u32 {
        let total: f32 = self.0.iter().map(|(_, share)| share).sum();
        let part = if total > 0.0 { self.0[n].1 / total } else { 1.0 / self.0.len() as f32 };
        (part * 100.0).round() as u32
    }

    /// Gives part `n` this many percent. The others share the rest as they did before.
    pub fn set_percent(&mut self, n: usize, percent: u32) {
        let percent = percent.min(100) as f32;
        let others: f32 = self.0.iter().enumerate().filter(|(i, _)| *i != n).map(|(_, (_, share))| share).sum();
        let count = self.0.len().saturating_sub(1).max(1) as f32;
        for (i, (_, share)) in self.0.iter_mut().enumerate() {
            let part = if others > 0.0 { *share / others } else { 1.0 / count };
            *share = if i == n { percent } else { part * (100.0 - percent) };
        }
    }

    /// Mixes in another voice, as strong as the others are on average.
    pub fn add(&mut self, voice: &str) {
        let total: f32 = self.0.iter().map(|(_, share)| share).sum();
        let share = if total > 0.0 { total / self.0.len() as f32 } else { 1.0 };
        self.0.push((voice.to_owned(), share));
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Style {
    pub voice: Blend,
    pub speed: f32,
    pub volume: f32,
}

/// Something to mark on the board at `frac` (`0.0..=1.0`) through a spoken sentence.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Cue {
    pub frac: f32,
    pub code: u32,
}

/// The sentence currently being played aloud, and when it started.
#[derive(Debug, Clone)]
pub struct Playing {
    pub seq: u64,
    pub tag: u64,
    pub started: Instant,
    pub duration: Duration,
    pub cues: Vec<Cue>,
}

struct Job {
    parts: Vec<(String, Vec<Cue>)>,
    style: Style,
    round: u64,
    tag: u64,
    /// Only make the sound, for later.
    prepare: bool,
}

#[derive(Default)]
struct Shared {
    /// Comments that aren't finished yet.
    open: AtomicUsize,
    /// Raised by `stop`: whatever belongs to an earlier round is dropped.
    round: AtomicU64,
    /// Raised every time a clip begins playing.
    seq: AtomicU64,
    hush: Notify,
    voices: Mutex<Vec<String>>,
    trouble: Mutex<Option<String>>,
    playing: Mutex<Option<Playing>>,
}

pub struct Speaker {
    jobs: mpsc::UnboundedSender<Job>,
    shared: Arc<Shared>,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for Speaker {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Speaker {
    /// The sounds are kept in the folder `cache`, or until the end if there is none.
    pub fn start(rt: &tokio::runtime::Handle, kokoro: Kokoro, cache: Option<PathBuf>, wake: Arc<dyn Fn() + Send + Sync>) -> Self {
        let (jobs, queue) = mpsc::unbounded_channel();
        let shared = Arc::new(Shared::default());
        let state = Arc::clone(&shared);
        let task = rt.spawn(async move {
            if let Err(error) = run(&kokoro, cache, queue, &state, &wake).await {
                *lock(&state.trouble) = Some(format!("Can't read aloud: {error:#}"));
                state.open.store(0, Ordering::Release);
                wake();
            }
        });
        Self { jobs, shared, task }
    }

    pub fn say(&self, text: &str, style: Style) {
        let text = speakable(text);
        if text.is_empty() || self.trouble().is_some() {
            return;
        }
        let parts = sentences(&text).into_iter().map(|s| (s, Vec::new())).collect();
        self.say_cued(parts, style, 0);
    }

    /// Reads pre-split spoken sentences with timing cues for each sentence.
    pub fn say_cued(&self, parts: Vec<(String, Vec<Cue>)>, style: Style, tag: u64) {
        let parts: Vec<_> = parts.into_iter().filter(|(s, _)| !s.trim().is_empty()).collect();
        if parts.is_empty() || self.trouble().is_some() {
            return;
        }
        self.shared.open.fetch_add(1, Ordering::AcqRel);
        let _ = self.jobs.send(Job { parts, style, round: self.shared.round.load(Ordering::Acquire), tag, prepare: false });
    }

    /// Makes the sound of something that will probably be said soon, in the same style.
    pub fn prepare(&self, text: &str, style: Style) {
        let text = speakable(text);
        if !text.is_empty() && self.trouble().is_none() {
            let parts = sentences(&text).into_iter().map(|s| (s, Vec::new())).collect();
            let _ = self.jobs.send(Job { parts, style, round: 0, tag: 0, prepare: true });
        }
    }

    /// Falls silent and forgets what was still to be said.
    pub fn stop(&self) {
        self.shared.round.fetch_add(1, Ordering::AcqRel);
        *lock(&self.shared.playing) = None;
        self.shared.hush.notify_waiters();
    }

    /// The sentence being played right now, if any.
    pub fn playing(&self) -> Option<Playing> {
        lock(&self.shared.playing).clone()
    }

    /// How many comments are waiting or being read.
    pub fn open(&self) -> usize {
        self.shared.open.load(Ordering::Acquire)
    }

    pub fn trouble(&self) -> Option<String> {
        lock(&self.shared.trouble).clone()
    }

    /// Empty until the model is loaded.
    pub fn voices(&self) -> Vec<String> {
        lock(&self.shared.voices).clone()
    }
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// One sentence's sound; the last one of a comment closes it.
struct Clip {
    file: Option<PathBuf>,
    duration: Duration,
    cues: Vec<Cue>,
    tag: u64,
    round: u64,
    last: bool,
}

async fn run(
    kokoro: &Kokoro,
    cache: Option<PathBuf>,
    mut queue: mpsc::UnboundedReceiver<Job>,
    shared: &Arc<Shared>,
    wake: &Arc<dyn Fn() + Send + Sync>,
) -> Result<()> {
    // Of these, only ffplay is sure to play MP3.
    let usable = |name: &str| if encoder().is_some() { name == "ffplay" } else { acrux::orbit::agents::find_on_path(name).is_some() };
    let (player, arguments) = PLAYERS
        .into_iter()
        .find(|(name, _)| usable(name))
        .context("No program to play sound (pw-play, paplay, aplay or ffplay)")?;
    let mut studio = Studio::open(kokoro, cache).await?;
    *lock(&shared.voices) = std::mem::take(&mut studio.helper.voices);
    wake();

    let (clips, mut ready) = mpsc::channel::<Clip>(64);
    let make = async {
        while let Some(job) = queue.recv().await {
            if job.prepare {
                for (sentence, _) in job.parts {
                    // Whatever is to be said now goes first.
                    if !queue.is_empty() {
                        break;
                    }
                    studio.clip(&sentence, &job.style).await?;
                }
                continue;
            }
            let count = job.parts.len();
            for (n, (sentence, cues)) in job.parts.into_iter().enumerate() {
                let current = shared.round.load(Ordering::Acquire) == job.round;
                let (file, duration) = if current {
                    let file = studio.clip(&sentence, &job.style).await?;
                    let duration = clip_duration(&file, &sentence, job.style.speed);
                    (Some(file), duration)
                } else {
                    (None, Duration::ZERO)
                };
                if clips.send(Clip { file, duration, cues, tag: job.tag, round: job.round, last: n + 1 == count }).await.is_err() {
                    return Ok(());
                }
            }
        }
        Ok::<_, anyhow::Error>(())
    };
    let play = async {
        while let Some(clip) = ready.recv().await {
            if let Some(file) = clip.file {
                // Asked for before the check, so that a stop in between isn't missed.
                let hush = shared.hush.notified();
                tokio::pin!(hush);
                hush.as_mut().enable();
                if shared.round.load(Ordering::Acquire) == clip.round {
                    let mut sound = Command::new(player)
                        .args(arguments)
                        .arg(&file)
                        .stdin(Stdio::null())
                        .stdout(Stdio::null())
                        .stderr(Stdio::null())
                        .kill_on_drop(true)
                        .spawn()
                        .with_context(|| format!("Can't start {player}"))?;
                    let seq = shared.seq.fetch_add(1, Ordering::AcqRel) + 1;
                    *lock(&shared.playing) = Some(Playing {
                        seq,
                        tag: clip.tag,
                        started: Instant::now(),
                        duration: clip.duration,
                        cues: clip.cues,
                    });
                    wake();
                    tokio::select! {
                        status = sound.wait() => {
                            let status = status?;
                            if !status.success() {
                                *lock(&shared.playing) = None;
                                bail!("{player} stopped with {status}");
                            }
                        }
                        () = &mut hush => { let _ = sound.kill().await; }
                    }
                    let mut playing = lock(&shared.playing);
                    if playing.as_ref().is_some_and(|p| p.seq == seq) {
                        *playing = None;
                    }
                }
            }
            if clip.last {
                shared.open.fetch_sub(1, Ordering::AcqRel);
                wake();
            }
        }
        Ok::<_, anyhow::Error>(())
    };
    tokio::try_join!(make, play)?;
    Ok(())
}

/// About 35 hours of MP3.
const MOST_KEPT: u64 = 1 << 30;

/// `ffmpeg`, if what it makes can be played too.
fn encoder() -> Option<PathBuf> {
    let find = acrux::orbit::agents::find_on_path;
    find("ffplay").and_then(|_| find("ffmpeg"))
}

/// Makes sounds and keeps them, so that nothing has to be made twice.
struct Studio {
    helper: Helper,
    /// Where the finished ones are.
    folder: PathBuf,
    encoder: Option<PathBuf>,
    /// Where Kokoro puts them first.
    _raw: tempfile::TempDir,
}

impl Studio {
    async fn open(kokoro: &Kokoro, cache: Option<PathBuf>) -> Result<Self> {
        let raw = tempfile::Builder::new().prefix("acrux-chess-").tempdir()?;
        let folder = cache.unwrap_or_else(|| raw.path().join("kept"));
        std::fs::create_dir_all(&folder).with_context(|| format!("Can't create {}", folder.display()))?;
        prune(&folder, MOST_KEPT);
        let helper = Helper::start(kokoro, raw.path()).await?;
        Ok(Self { helper, folder, encoder: encoder(), _raw: raw })
    }

    /// The file for one sentence, made now if it isn't there yet.
    async fn clip(&mut self, sentence: &str, style: &Style) -> Result<PathBuf> {
        let name = clip_name(sentence, style);
        let kept = |ending: &str| self.folder.join(format!("{name}.{ending}"));
        if let Some(file) = ["mp3", "wav"].map(kept).into_iter().find(|f| f.is_file()) {
            return Ok(file);
        }
        let raw = self.helper.speak(sentence, style).await?;
        // Only whole files get their final name, also if the app is closed meanwhile.
        let part = self.folder.join(format!("{name}.{}.part", std::process::id()));
        let mut file = kept("wav");
        if let Some(encoder) = &self.encoder {
            let status = Command::new(encoder)
                .args(["-loglevel", "error", "-nostdin", "-y", "-i"]).arg(&raw)
                .args(["-codec:a", "libmp3lame", "-b:a", "64k", "-f", "mp3"]).arg(&part)
                .stdout(Stdio::null()).stderr(Stdio::null()).kill_on_drop(true)
                .status().await;
            if status.is_ok_and(|s| s.success()) {
                file = kept("mp3");
            }
        }
        if file.extension().is_some_and(|e| e == "wav") {
            std::fs::copy(&raw, &part).context("Can't keep the sound")?;
        }
        std::fs::rename(&part, &file).context("Can't keep the sound")?;
        let _ = std::fs::remove_file(raw);
        Ok(file)
    }
}

/// How long a clip lasts: exact from a WAV header, or from the 64 kbps CBR MP3 size.
fn clip_duration(path: &Path, sentence: &str, speed: f32) -> Duration {
    if path.extension().is_some_and(|e| e == "wav")
        && let Some(secs) = wav_duration(path)
    {
        return Duration::from_secs_f64(secs);
    }
    if path.extension().is_some_and(|e| e == "mp3")
        && let Ok(meta) = std::fs::metadata(path)
    {
        let secs = (meta.len().saturating_sub(256) as f64 / 8000.0).max(0.2);
        return Duration::from_secs_f64(secs);
    }
    let fallback = (sentence.len() as f64 / (15.0 * f64::from(speed.max(0.5)))).max(0.4);
    Duration::from_secs_f64(fallback)
}

fn wav_duration(path: &Path) -> Option<f64> {
    let bytes = std::fs::read(path).ok()?;
    if bytes.len() < 44 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return None;
    }
    let (mut pos, mut byte_rate, mut data_len) = (12usize, None, None);
    while pos + 8 <= bytes.len() {
        let id = &bytes[pos..pos + 4];
        let size = u32::from_le_bytes(bytes[pos + 4..pos + 8].try_into().ok()?) as usize;
        let body = pos + 8;
        if id == b"fmt " && size >= 12 && body + 12 <= bytes.len() {
            byte_rate = Some(u32::from_le_bytes(bytes[body + 8..body + 12].try_into().ok()?));
        } else if id == b"data" {
            data_len = Some(size);
            break;
        }
        pos = body.saturating_add(size).saturating_add(size & 1);
    }
    let (rate, len) = (byte_rate?, data_len?);
    (rate > 0).then(|| len as f64 / f64::from(rate))
}

/// The same for the same sentence in the same voice, whatever game it is said in.
fn clip_name(sentence: &str, style: &Style) -> String {
    let what = serde_json::json!([sentence, style.voice.parts(), style.speed, style.volume]).to_string();
    Sha256::digest(what).iter().take(16).map(|b| format!("{b:02x}")).collect()
}

/// Deletes the oldest sounds beyond `most` bytes.
fn prune(folder: &Path, most: u64) {
    let sound = |p: &Path| p.extension().is_some_and(|e| e == "mp3" || e == "wav");
    let mut files: Vec<_> = std::fs::read_dir(folder).into_iter().flatten().flatten()
        .filter(|f| sound(&f.path()))
        .filter_map(|f| f.metadata().ok().and_then(|m| Some((m.modified().ok()?, m.len(), f.path()))))
        .collect();
    files.sort();
    let mut total: u64 = files.iter().map(|(_, size, _)| size).sum();
    for (_, size, path) in files {
        if total <= most {
            break;
        }
        if std::fs::remove_file(path).is_ok() {
            total -= size;
        }
    }
}

/// Makes and keeps the sounds of all these comments without playing them. `progress` hears how many are done.
pub async fn render(kokoro: &Kokoro, cache: PathBuf, comments: &[(String, Style)], progress: impl Fn(usize)) -> Result<()> {
    let mut studio = Studio::open(kokoro, Some(cache)).await?;
    for (n, (text, style)) in comments.iter().enumerate() {
        for sentence in sentences(&speakable(text)) {
            studio.clip(&sentence, style).await?;
        }
        progress(n + 1);
    }
    Ok(())
}

struct Helper {
    stdin: ChildStdin,
    lines: Lines<BufReader<ChildStdout>>,
    voices: Vec<String>,
    /// Held for `kill_on_drop`.
    _child: Child,
}

impl Helper {
    async fn start(kokoro: &Kokoro, target: &std::path::Path) -> Result<Self> {
        let threads = std::thread::available_parallelism().map_or(2, |n| n.get() / 2).clamp(1, 6);
        let mut child = Command::new(&kokoro.python)
            .args(["-I", "-c", include_str!("speech.py")])
            .arg(&kokoro.folder)
            .arg(target)
            .arg(threads.to_string())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .with_context(|| format!("Can't start {}", kokoro.python.display()))?;
        let stdin = child.stdin.take().context("No stdin")?;
        let lines = BufReader::new(child.stdout.take().context("No stdout")?).lines();
        let mut helper = Self { stdin, lines, voices: Vec::new(), _child: child };
        let hello = helper.answer().await?;
        helper.voices =
            hello["voices"].as_array().into_iter().flatten().filter_map(|v| v.as_str().map(str::to_owned)).collect();
        Ok(helper)
    }

    async fn answer(&mut self) -> Result<serde_json::Value> {
        let line = self.lines.next_line().await?.context("Kokoro stopped")?;
        serde_json::from_str(&line).context("Unexpected answer from Kokoro")
    }

    async fn speak(&mut self, text: &str, style: &Style) -> Result<PathBuf> {
        let job = serde_json::json!({
            "text": text, "voices": style.voice.parts(), "speed": style.speed, "volume": style.volume,
        });
        self.stdin.write_all(format!("{job}\n").as_bytes()).await.context("Kokoro stopped")?;
        self.stdin.flush().await?;
        let answer = self.answer().await?;
        if let Some(error) = answer["error"].as_str() {
            bail!("{error}");
        }
        answer["file"].as_str().map(PathBuf::from).context("Unexpected answer from Kokoro")
    }
}

pub fn sentences(text: &str) -> Vec<String> {
    let mut out = vec![String::new()];
    for word in text.split_whitespace() {
        let current = out.len() - 1;
        if !out[current].is_empty() {
            out[current].push(' ');
        }
        out[current].push_str(word);
        // Very short ones sound choppy on their own.
        if word.ends_with(['.', '!', '?', ':']) && out[current].len() > 25 {
            out.push(String::new());
        }
    }
    out.retain(|s| !s.is_empty());
    out
}

/// Puts the names of fairy pieces for their letters in moves: `Axe5` becomes `Knook xe5`.
pub fn with_names(text: &str, kinds: &[Kind]) -> String {
    let mut out = String::with_capacity(text.len());
    let mut before = ' ';
    for (n, c) in text.char_indices() {
        let kind = kinds.iter().find(|k| k.letter == c);
        let rest = &text[n + c.len_utf8()..];
        match kind {
            Some(kind) if before == '=' => {
                out.pop();
                out.push_str(&format!(" promotes to {}", kind.name));
            }
            Some(kind) if !before.is_alphanumeric() && is_target(rest) => {
                // The move's number isn't said.
                let bare = out.trim_end().trim_end_matches('.').trim_end_matches(|c: char| c.is_ascii_digit());
                if out.trim_end().ends_with('.') && bare.len() < out.trim_end().trim_end_matches('.').len() {
                    out.truncate(bare.len());
                }
                out.push_str(&format!("{} ", kind.name));
            }
            _ => out.push(c),
        }
        before = c;
    }
    out
}

/// `c3`, `xc3`, `ac3` or `a1xc3`, and then no more letters.
fn is_target(text: &str) -> bool {
    let core: String = text.chars().take_while(|c| c.is_ascii_alphanumeric()).collect();
    // A checker's jumps: `xe5xg7`.
    let landings: Vec<_> = core.split('x').skip(1).collect();
    if core.starts_with('x') && landings.len() > 1 {
        return landings.iter().all(|s| s.len() == 2 && s.parse::<cozy_chess::Square>().is_ok());
    }
    let Some((from, to)) = core.len().checked_sub(2).map(|n| core.split_at(n)) else { return false };
    let place = |s: &str| s.parse::<cozy_chess::Square>().is_ok();
    let from = from.strip_suffix('x').unwrap_or(from);
    place(to) && (place(from) || from.is_empty() || (from.len() == 1 && from.chars().all(|c| matches!(c, 'a'..='h' | '1'..='8'))))
}

/// The text as one would say it: no Markdown, and moves in words.
pub fn speakable(text: &str) -> String {
    let plain = text.replace(['*', '`', '#', '_'], " ").replace(['–', '—'], ", ").replace('…', "...");
    let raw: Vec<&str> = plain.split_whitespace().collect();
    let words = raw.iter().enumerate().filter_map(|(n, w)| {
        // The number in "12. Nf3", but not the one at the end of a sentence.
        let number = w.strip_suffix('.').is_some_and(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit()));
        let before_move = || {
            let next = raw.get(n + 1).map(|w| w.trim_end_matches([',', ';', ':', '.', '!', '?', ')']));
            next.and_then(spoken_move).is_some()
        };
        if number && before_move() { None } else { word(w) }
    });
    words.collect::<Vec<_>>().join(" ")
}

fn word(raw: &str) -> Option<String> {
    let open = raw.trim_start_matches(['(', '"', '“', '\'', '[']);
    let core = open.trim_end_matches([')', '"', '”', '\'', ']', ',', ';', ':', '.', '!', '?']);
    let tail: String = open[core.len()..].chars().filter(|c| matches!(c, ',' | ';' | ':' | '.' | '!' | '?')).collect();
    // `1.e4`, `3...a6` and `12.` carry a move number that nobody says.
    let digits = core.len() - core.trim_start_matches(|c: char| c.is_ascii_digit()).len();
    let after = &core[digits..];
    let unnumbered = after.trim_start_matches('.');
    let numbered = digits > 0 && (after.starts_with('.') || (after.is_empty() && open[core.len()..].starts_with("...")));
    if numbered && unnumbered.is_empty() {
        return None;
    }
    let candidate = if numbered || digits == 0 { unnumbered } else { core };
    // `f5/g4` and `e5-pawn` are taken apart; castling has dashes of its own.
    let said = spoken_move(candidate).unwrap_or_else(|| {
        if candidate.contains(['/', '-']) {
            let parts = candidate.split(['/', '-']).map(|p| spoken_move(p).unwrap_or_else(|| p.to_owned()));
            let joint = if candidate.contains('/') { " or " } else { " " };
            parts.collect::<Vec<_>>().join(joint)
        } else {
            candidate.to_owned()
        }
    });
    Some(format!("{said}{tail}"))
}

fn spoken_move(text: &str) -> Option<String> {
    let (text, end) = match text.strip_suffix('+') {
        Some(rest) => (rest, " check"),
        None => (text, ""),
    };
    match text {
        "O-O" | "0-0" => return Some(format!("castles kingside{end}")),
        "O-O-O" | "0-0-0" => return Some(format!("castles queenside{end}")),
        _ => {}
    }
    if !text.is_ascii() {
        return None;
    }
    let (text, promotion) = match text.split_once('=') {
        Some((rest, piece)) => (rest, Some(name(piece.chars().next()?)?)),
        None => (text, None),
    };
    let square = |s: &str| {
        matches!(s.as_bytes(), [b'a'..=b'h', b'1'..=b'8']).then(|| format!("{} {}", s[..1].to_uppercase(), &s[1..]))
    };
    // A checker that jumps several times: `Cxe5xg7`.
    if let Some((first, last)) = text.rsplit_once('x').filter(|(first, _)| first.contains('x')) {
        return Some(format!("{} takes {}{end}", spoken_move(first)?, square(last)?));
    }
    let split = text.len().checked_sub(2)?;
    let target = square(&text[split..])?;
    let head = &text[..split];
    let (piece, rest) = match head.chars().next() {
        Some(c) if c.is_ascii_uppercase() => (Some(name(c)?), &head[1..]),
        _ => (None, head),
    };
    let (from, takes) = match rest.strip_suffix('x') {
        Some(from) => (from, true),
        None => (rest, false),
    };
    if !matches!(from.as_bytes(), [] | [b'a'..=b'h' | b'1'..=b'8'] | [b'a'..=b'h', b'1'..=b'8']) {
        return None;
    }
    let mut out: Vec<String> = piece.map(str::to_owned).into_iter().collect();
    if !from.is_empty() {
        out.push(square(from).unwrap_or_else(|| from.to_uppercase()));
    }
    if takes {
        out.push("takes".into());
    }
    out.push(target);
    if let Some(piece) = promotion {
        out.push(format!("promotes to {piece}"));
    }
    Some(out.join(" ") + end)
}

fn name(letter: char) -> Option<&'static str> {
    Some(match letter {
        'K' => "king",
        'Q' => "queen",
        'R' => "rook",
        'B' => "bishop",
        'N' => "knight",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn says_moves_in_words() {
        for (text, said) in [
            ("I play 1...e5.", "I play E 5."),
            ("After 2.Nf3 Nc6, Bb5 follows.", "After knight F 3 knight C 6, bishop B 5 follows."),
            ("2... Nf6 hits e4", "knight F 6 hits E 4"),
            ("Nxe5+ and exd5!", "knight takes E 5 check and E takes D 5!"),
            ("Rad1, R1e2 (Qh4xe1)", "rook A D 1, rook 1 E 2 queen H 4 takes E 1"),
            ("O-O, then 0-0-0", "castles kingside, then castles queenside"),
            ("exd8=Q+ wins", "E takes D 8 promotes to queen check wins"),
            ("**Plan:** the e5-pawn, f5/g4", "Plan: the E 5 pawn, F 5 or G 4"),
            ("In 1972 I had 3 pawns, a half-open file.", "In 1972 I had 3 pawns, a half open file."),
            ("A bad idea. Be4 it's late — żółw", "A bad idea. bishop E 4 it's late , żółw"),
            ("Then 12. Nf3, by move 14.", "Then knight F 3, by move 14."),
            ("", ""),
        ] {
            assert_eq!(speakable(text), said, "{text}");
        }
    }

    #[test]
    fn shares_of_a_blend() {
        let mut blend = Blend(vec![("af_heart".into(), 0.9), ("bm_george".into(), 0.3)]);
        assert_eq!((blend.percent(0), blend.percent(1), blend.parts().len()), (75, 25, 2));
        blend.0[0].1 = 0.0;
        assert_eq!((blend.percent(1), blend.parts()), (100, vec![("bm_george".to_owned(), 0.3)]));
        blend.0[1].1 = 0.0;
        assert_eq!((blend.percent(0), blend.parts().len()), (50, 2));
    }

    #[test]
    fn exact_shares() {
        let mut blend = Blend::of("af_heart");
        blend.add("bm_george");
        blend.add("am_fenrir");
        let shown = |b: &Blend| (0..b.0.len()).map(|n| b.percent(n)).collect::<Vec<_>>();
        assert_eq!(shown(&blend), [33, 33, 33]);
        blend.set_percent(0, 50);
        assert_eq!(shown(&blend), [50, 25, 25]);
        blend.set_percent(1, 40);
        assert_eq!(shown(&blend), [40, 40, 20]);
        // From nothing, the others get the same.
        blend.set_percent(2, 100);
        assert_eq!(shown(&blend), [0, 0, 100]);
        blend.set_percent(2, 60);
        assert_eq!(shown(&blend), [20, 20, 60]);
    }

    #[test]
    fn says_the_names_of_fairy_pieces() {
        let mut kind = Kind { letter: 'A', name: "Knook".into(), look: 0, pictures: Default::default(), rule: Default::default(), value: None, moves: Vec::new(), captures: None };
        let kinds = [kind.clone(), { kind.letter = 'D'; kind.name = "Dragon".into(); kind }];
        for (text, said) in [
            ("After 12. Axe5+ comes Dac3.", "After Knook takes E 5 check comes Dragon A C 3."),
            ("A plan: e8=D, or (Aa1c3)", "A plan: E 8 promotes to Dragon, or Knook A 1 C 3"),
            ("Then Axe5xg7+!", "Then Knook takes E 5 takes G 7 check!"),
            ("Dear Add, Nf3", "Dear Add, knight F 3"),
        ] {
            assert_eq!(speakable(&with_names(text, &kinds)), said);
        }
    }

    #[test]
    fn splits_sentences() {
        assert_eq!(sentences("Yes. This is the first long sentence. Second one"), ["Yes. This is the first long sentence.", "Second one"]);
    }

    #[test]
    fn reads_wav_duration_from_header() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sample.wav");
        // Minimal 44-byte RIFF/WAVE header: 24 kHz mono 16-bit (48_000 bytes/sec), 96_000 data bytes = 2.0 s.
        let mut wav = Vec::with_capacity(44);
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36u32 + 96_000).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes()); // PCM
        wav.extend_from_slice(&1u16.to_le_bytes()); // mono
        wav.extend_from_slice(&24_000u32.to_le_bytes()); // sample rate
        wav.extend_from_slice(&48_000u32.to_le_bytes()); // byte rate
        wav.extend_from_slice(&2u16.to_le_bytes()); // block align
        wav.extend_from_slice(&16u16.to_le_bytes()); // bits per sample
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&96_000u32.to_le_bytes());
        std::fs::write(&path, wav).unwrap();
        assert_eq!(wav_duration(&path), Some(2.0));
        assert_eq!(clip_duration(&path, "Hello", 1.0), Duration::from_secs(2));
    }

    #[test]
    fn sounds_are_kept_by_what_is_heard() {
        let style = Style { voice: Blend::of("am_fenrir"), speed: 1.1, volume: 1.0 };
        let name = clip_name("Hello.", &style);
        assert_eq!(name, clip_name("Hello.", &style.clone()));
        for other in [Style { speed: 1.2, ..style.clone() }, Style { voice: Blend::of("bm_george"), ..style.clone() }] {
            assert_ne!(name, clip_name("Hello.", &other));
        }
        assert_ne!(name, clip_name("Hello!", &style));

        let dir = tempfile::tempdir().unwrap();
        for (n, file) in ["old.mp3", "new.mp3", "other.txt"].into_iter().enumerate() {
            let path = dir.path().join(file);
            std::fs::write(&path, [0; 10]).unwrap();
            let time = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(n as u64 * 100);
            std::fs::File::options().write(true).open(&path).unwrap().set_modified(time).unwrap();
        }
        prune(dir.path(), 15);
        let left = |file: &str| dir.path().join(file).exists();
        assert!(!left("old.mp3") && left("new.mp3") && left("other.txt"));
    }

    /// The real thing, silently. Skipped without Kokoro.
    #[test]
    fn reads_and_stops() {
        let Some(kokoro) = discover() else {
            eprintln!("skipped: Kokoro isn't installed");
            return;
        };
        let rt = tokio::runtime::Runtime::new().unwrap();
        let speaker = Speaker::start(rt.handle(), kokoro, None, Arc::new(|| {}));
        let style = Style { voice: Blend(vec![("am_fenrir".into(), 0.7), ("bf_emma".into(), 0.2)]), speed: 1.3, volume: 0.0 };
        let wait = |limit: u64, done: &dyn Fn() -> bool| {
            let started = std::time::Instant::now();
            while !done() {
                assert!(speaker.trouble().is_none(), "{:?}", speaker.trouble());
                assert!(started.elapsed().as_secs() < limit, "too slow");
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
        };
        speaker.say("Nf3.", style.clone());
        assert_eq!(speaker.open(), 1);
        wait(60, &|| speaker.open() == 0);
        assert!(speaker.voices().contains(&"bf_emma".to_owned()));
        // Long enough to take far more than the limit if stopping didn't work.
        for _ in 0..5 {
            speaker.say(&"The knight comes to f3 and looks at the pawn on e5. ".repeat(8), style.clone());
        }
        std::thread::sleep(std::time::Duration::from_secs(2));
        speaker.stop();
        wait(8, &|| speaker.open() == 0);
        speaker.say("Still here.", style.clone());
        wait(20, &|| speaker.open() == 0);
        // Prepared sound starts sooner than sound that has yet to be made, by the time that takes.
        let took = |text: &str| {
            let start = std::time::Instant::now();
            speaker.say(text, style.clone());
            wait(20, &|| speaker.open() == 0);
            start.elapsed()
        };
        let text = "The bishop goes to b5 and looks at the knight on c6.";
        speaker.prepare(text, style.clone());
        std::thread::sleep(std::time::Duration::from_secs(4));
        let (prepared, fresh) = (took(text), took("The bishop goes to c4 and looks at the pawn on f7."));
        println!("prepared {prepared:.1?}, fresh {fresh:.1?}");
        assert!(prepared < fresh);
    }
}
