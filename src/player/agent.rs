//! Coding agents, through Acrux's own backends (`acrux::orbit`): the same clients, protocols and
//! sign-ins as an Acrux tab.

use super::{Ask, Report, Reporter, Say};
use acrux::orbit::acp::{AcpClient, AcpEvent, ModelOption};
use acrux::orbit::backend::{
    self, AgentClient, BackendKind, ClaudeClient, CodexClient, LocalClient, LocalRuntimeManager, ResumeMode,
    agy_default_models, claude_default_models,
};
use anyhow::{Context, Result, bail};
use std::path::PathBuf;
use std::time::Duration;
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};
use tokio::time::timeout;

pub const KINDS: [BackendKind; 5] =
    [BackendKind::Claude, BackendKind::Codex, BackendKind::Agy, BackendKind::Kimi, BackendKind::Local];

const START_LIMIT: Duration = Duration::from_secs(90);
const TURN_LIMIT: Duration = Duration::from_secs(15 * 60);
/// How long after an error the end of the turn may still arrive.
const ERROR_GRACE: Duration = Duration::from_secs(5);

pub fn binary(kind: BackendKind) -> &'static str {
    match kind {
        BackendKind::Agy => "agy",
        BackendKind::Claude => "claude",
        BackendKind::Codex => "codex",
        BackendKind::Kimi => "kimi",
        BackendKind::Local => "ollama",
    }
}

fn ollama_url() -> String {
    acrux::orbit::config::AppConfig::load().ollama_url
}

pub fn installed(kind: BackendKind) -> bool {
    acrux::orbit::agents::find_on_path(binary(kind)).is_some()
}

/// The mode that asks before it touches anything: no request is ever granted here.
fn careful_mode(kind: BackendKind) -> &'static str {
    match kind {
        BackendKind::Codex => "suggest",
        BackendKind::Local => "chat",
        _ => "manual",
    }
}

/// Models known without starting the agent. Kimi's arrive with its first session.
pub fn known_models(kind: BackendKind) -> Vec<ModelOption> {
    match kind {
        BackendKind::Claude => claude_default_models(),
        BackendKind::Agy => agy_default_models(),
        BackendKind::Local => backend::local_default_models(),
        BackendKind::Codex | BackendKind::Kimi => Vec::new(),
    }
}

pub async fn report_codex_models(reporter: Reporter) {
    if let Ok(cwd) = table_dir()
        && let Ok(models) = backend::codex_models(binary(BackendKind::Codex), &cwd).await
    {
        reporter.send(Report::Models(BackendKind::Codex, models));
    }
}

/// A folder of their own to run in, so no project's files or instructions reach the player.
fn table_dir() -> Result<PathBuf> {
    let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).context("No home folder")?;
    let base = std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| PathBuf::from(home).join(".local/state"));
    let dir = base.join("acrux-chess/table");
    std::fs::create_dir_all(&dir).with_context(|| format!("Can't create {}", dir.display()))?;
    Ok(dir)
}

/// Claude Code runs some commands without asking, and the user's own settings may allow more. A deny
/// rule in the folder it runs in beats both.
fn deny_claude_tools(dir: &std::path::Path) -> Result<()> {
    let tools = [
        "Bash", "Read", "Edit", "Write", "NotebookEdit", "Glob", "Grep", "WebFetch", "WebSearch", "Agent", "Skill",
        "mcp__*",
    ];
    let settings = serde_json::json!({ "permissions": { "deny": tools } });
    let folder = dir.join(".claude");
    std::fs::create_dir_all(&folder)?;
    std::fs::write(folder.join("settings.json"), settings.to_string()).context("Can't write the agent's settings")
}

struct Session {
    client: AgentClient,
    events: UnboundedReceiver<AcpEvent>,
    id: String,
    briefed: bool,
    /// Holds an `ollama serve` that was started for this session.
    _ollama: Option<LocalRuntimeManager>,
}

impl Drop for Session {
    fn drop(&mut self) {
        // The other clients' processes end with them (`kill_on_drop`).
        match &self.client {
            AgentClient::Codex(c) => c.cancel(),
            AgentClient::Local(c) => c.cancel(),
            _ => {}
        }
    }
}

pub async fn run(kind: BackendKind, model: Option<String>, mut asks: UnboundedReceiver<Ask>, reporter: Reporter) {
    let mut session = None;
    while let Some(ask) = asks.recv().await {
        let id = ask.id;
        let answer = timeout(TURN_LIMIT, turn(kind, model.as_deref(), &mut session, ask, &reporter)).await;
        let say = match answer {
            Ok(Ok(text)) => Say::Done(text),
            Ok(Err(error)) => Say::Failed(format!("{error:#}")),
            Err(_) => Say::Failed(format!("{} took more than 15 minutes", kind.label())),
        };
        if matches!(say, Say::Failed(_)) {
            session = None;
        }
        reporter.say(id, say);
    }
}

async fn start(kind: BackendKind, model: Option<&str>, reporter: &Reporter) -> Result<Session> {
    let dir = table_dir()?;
    if kind == BackendKind::Claude {
        deny_claude_tools(&dir)?;
    }
    let cwd = dir.to_string_lossy().into_owned();
    let (tx, events) = unbounded_channel();
    let (bin, mode, fresh) = (binary(kind), careful_mode(kind), ResumeMode::Fresh);
    let mut ollama = None;
    let client = match kind {
        BackendKind::Claude => {
            AgentClient::Claude(ClaudeClient::spawn(bin, &cwd, model, Some(mode), &fresh, false, tx)?)
        }
        BackendKind::Codex => {
            AgentClient::Codex(CodexClient::start(bin.into(), cwd.clone(), model, Some(mode), &fresh, tx))
        }
        BackendKind::Agy => AgentClient::Agy(AcpClient::spawn(bin, &cwd, tx)?),
        BackendKind::Kimi => AgentClient::Agy(AcpClient::spawn_kimi(bin, &cwd, tx)?),
        BackendKind::Local => {
            let url = ollama_url();
            let manager = LocalRuntimeManager::new(url.clone());
            if !manager.acquire().await {
                bail!("Ollama isn't running at {url}");
            }
            ollama = Some(manager);
            AgentClient::Local(LocalClient::start(url, cwd.clone(), Some(mode), &fresh, tx))
        }
    };
    let mut session = Session { client, events, id: String::new(), briefed: false, _ollama: ollama };
    if matches!(kind, BackendKind::Agy | BackendKind::Kimi) {
        session.client.initialize().await?;
        session.client.session_new(&cwd).await?;
    }
    loop {
        match session.events.recv().await.context("The agent closed its connection")? {
            AcpEvent::SessionReady { session_id, models, .. } => {
                session.id = session_id;
                if !models.is_empty() {
                    reporter.send(Report::Models(kind, models));
                }
                break;
            }
            AcpEvent::RpcError { context, message } => bail!("{context}: {message}"),
            AcpEvent::Disconnected(why) => bail!("{why}"),
            _ => {}
        }
    }
    if matches!(kind, BackendKind::Agy | BackendKind::Kimi) {
        session.client.session_set_mode(&session.id, mode).await?;
    }
    // Claude and Codex got theirs at launch.
    if let Some(model) = model
        && !matches!(kind, BackendKind::Claude | BackendKind::Codex)
    {
        session.client.session_set_model(&session.id, model).await?;
    }
    Ok(session)
}

async fn turn(
    kind: BackendKind,
    model: Option<&str>,
    slot: &mut Option<Session>,
    ask: Ask,
    reporter: &Reporter,
) -> Result<String> {
    // An agent that exited between turns gets a new session, and with it the briefing.
    if let Some(session) = slot {
        while let Ok(event) = session.events.try_recv() {
            if matches!(event, AcpEvent::Disconnected(_)) {
                *slot = None;
                break;
            }
        }
    }
    if slot.is_none() {
        let started = timeout(START_LIMIT, start(kind, model, reporter)).await;
        *slot = Some(started.with_context(|| format!("{} didn't start in time", kind.label()))??);
    }
    let session = slot.as_mut().context("No session")?;
    let prompt = if session.briefed { ask.prompt } else { format!("{}\n{}", ask.briefing, ask.prompt) };
    session.client.session_prompt(&session.id, &prompt).await?;
    session.briefed = true;

    let mut text = String::new();
    let mut error: Option<String> = None;
    loop {
        let event = if let Some(why) = &error {
            match timeout(ERROR_GRACE, session.events.recv()).await {
                Ok(event) => event,
                Err(_) => bail!("{why}"),
            }
        } else {
            session.events.recv().await
        };
        match event.context("The agent closed its connection")? {
            AcpEvent::AgentMessageChunk(chunk) => {
                text.push_str(&chunk);
                reporter.say(ask.id, Say::Text(chunk));
            }
            AcpEvent::AgentThoughtChunk(chunk) => reporter.say(ask.id, Say::Thought(chunk)),
            AcpEvent::ToolCall(call) => {
                // Text around a tool call arrives without a break between the two parts.
                if !text.is_empty() && !text.ends_with('\n') {
                    text.push('\n');
                }
                let what = [call.title, call.raw_input].into_iter().flatten().collect::<Vec<_>>().join(" ");
                reporter.say(ask.id, Say::Tool(what));
            }
            AcpEvent::PermissionRequested(request) => {
                let no = request.find_option(&["reject_once", "reject_always"]).map(|o| o.option_id.as_str());
                session.client.respond_permission(request.rpc_id.clone(), no, &request.raw_input)?;
                reporter.say(ask.id, Say::Tool(format!("refused: {}", request.title)));
            }
            AcpEvent::ModelsUpdated(models) if !models.is_empty() => reporter.send(Report::Models(kind, models)),
            // The session id can change with the first turn (Codex's thread).
            AcpEvent::SessionReady { session_id, .. } => session.id = session_id,
            AcpEvent::RpcError { context, message } => match context.as_str() {
                "session/set_model" | "session/set_mode" => bail!("{context}: {message}"),
                "JSON-RPC parse" => {}
                _ => error = Some(message),
            },
            AcpEvent::PromptFinished { stop_reason } => {
                if let Some(why) = error {
                    bail!("{why}");
                }
                if text.trim().is_empty() {
                    bail!("{} gave no answer ({stop_reason})", kind.label());
                }
                return Ok(text);
            }
            AcpEvent::Disconnected(why) => bail!("{}", error.unwrap_or(why)),
            _ => {}
        }
    }
}
