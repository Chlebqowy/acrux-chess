//! Coding agents, through Acrux's own backends (`acrux::orbit`): the same clients, protocols and
//! sign-ins as an Acrux tab.

use acrux::orbit::usage::UsageCommand;
use super::{Ask, Report, Reporter, Say};
use acrux::orbit::acp::{AcpClient, AcpEvent, ModelOption, RawDirection, kimi};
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

/// Models known without starting the agent. [`load_models`] gets Codex's and Kimi's own lists.
pub fn known_models(kind: BackendKind) -> Vec<ModelOption> {
    match kind {
        BackendKind::Claude => claude_default_models(),
        BackendKind::Agy => agy_default_models(),
        BackendKind::Local => backend::local_default_models(),
        BackendKind::Kimi => kimi::default_models(),
        BackendKind::Codex => Vec::new(),
    }
}

/// Asks Codex and Kimi for their models in the background.
pub fn load_models(rt: &tokio::runtime::Handle, reporter: &Reporter) {
    for kind in [BackendKind::Codex, BackendKind::Kimi].into_iter().filter(|kind| installed(*kind)) {
        let reporter = reporter.clone();
        rt.spawn(async move {
            let models = match (kind, table_dir()) {
                (BackendKind::Kimi, _) => kimi::models(binary(kind)).await,
                (_, Ok(cwd)) => backend::codex_models(binary(kind), &cwd).await,
                (_, Err(error)) => Err(error),
            };
            if let Ok(models) = models
                && !models.is_empty()
            {
                reporter.send(Report::Models(kind, models));
            }
        });
    }
}

/// What an agent can be told about how hard to think. Empty if it has no such setting.
pub fn efforts(kind: BackendKind, model: Option<&str>, models: &[ModelOption]) -> Vec<String> {
    let list = |levels: &[&str]| levels.iter().map(|l| (*l).to_owned()).collect();
    let known = model.and_then(|id| models.iter().find(|m| m.id == id));
    match (kind, known) {
        (_, Some(m)) if !m.efforts.is_empty() => m.efforts.iter().map(|e| e.to_lowercase()).collect(),
        (BackendKind::Claude, None) => list(&["low", "medium", "high", "xhigh", "max"]),
        (BackendKind::Codex, _) => list(&["low", "medium", "high"]),
        // Antigravity's effort is part of the model's id, so it needs a model.
        (BackendKind::Agy, Some(m)) if split_effort(&m.id).is_none() => list(&["low", "medium", "high"]),
        _ => Vec::new(),
    }
}

/// `gemini-4-neon-high` is `gemini-4-neon` at high effort.
fn split_effort(id: &str) -> Option<(&str, &str)> {
    id.rsplit_once('-').filter(|(_, e)| ["minimal", "low", "medium", "high", "xhigh", "max"].contains(e))
}

/// Antigravity lists every effort as a model of its own. This makes one of them, with its efforts.
fn fold_efforts(models: Vec<ModelOption>) -> Vec<ModelOption> {
    let plain: Vec<_> = models.iter().map(|m| m.id.clone()).collect();
    let mut out: Vec<ModelOption> = Vec::new();
    for mut model in models {
        if let Some((base, effort)) = split_effort(&model.id).filter(|(base, _)| !plain.iter().any(|id| id == base)) {
            if let Some(first) = out.iter_mut().find(|m| m.id == base) {
                first.efforts.push(effort.to_owned());
                continue;
            }
            model.efforts = vec![effort.to_owned()];
            if let Some((name, _)) = model.name.rsplit_once(" (") {
                model.name = name.to_owned();
            }
            model.id = base.to_owned();
        }
        out.push(model);
    }
    for model in &mut out {
        model.efforts.sort_by_key(|e| ["minimal", "low", "medium", "high", "xhigh", "max"].iter().position(|l| l == e));
    }
    out
}

fn report_models(kind: BackendKind, models: Vec<ModelOption>, reporter: &Reporter) {
    // A Kimi session only tells the efforts of its current model; `load_models` has them all.
    if kind == BackendKind::Kimi {
        return;
    }
    let models = if kind == BackendKind::Agy { fold_efforts(models) } else { models };
    reporter.send(Report::Models(kind, models));
}

/// A folder of their own to run in, so no project's files or instructions reach the player.
fn table_dir() -> Result<PathBuf> {
    let dir = crate::save::state_dir().context("No home folder")?.join("table");
    std::fs::create_dir_all(&dir).with_context(|| format!("Can't create {}", dir.display()))?;
    Ok(dir)
}

/// Claude Code runs some commands without asking, and the user's own settings may allow more. A deny
/// rule in the folder it runs in beats both. The effort goes there too: Acrux's client has no setting
/// for it, and only this way takes every level.
fn claude_settings(dir: &std::path::Path, effort: Option<&str>) -> Result<()> {
    let tools = [
        "Bash", "Read", "Edit", "Write", "NotebookEdit", "Glob", "Grep", "WebFetch", "WebSearch", "Agent", "Skill",
        "mcp__*",
    ];
    let mut settings = serde_json::json!({ "permissions": { "deny": tools } });
    if let Some(effort) = effort {
        settings["env"] = serde_json::json!({ "CLAUDE_CODE_EFFORT_LEVEL": effort });
    }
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

pub async fn run(
    kind: BackendKind,
    model: Option<String>,
    effort: Option<String>,
    mut asks: UnboundedReceiver<Ask>,
    reporter: Reporter,
) {
    let choice = Choice { kind, model, effort };
    let mut session = None;
    while let Some(ask) = asks.recv().await {
        let id = ask.id;
        let answer = timeout(TURN_LIMIT, turn(&choice, &mut session, ask, &reporter)).await;
        let say = match answer {
            Ok(Ok(text)) => Say::Done(text),
            Ok(Err(error)) => Say::Failed(format!("{error:#}")),
            Err(_) => Say::Failed(format!("{} took more than 15 minutes", kind.label())),
        };
        reporter.send(Report::Usage(match &say {
            Say::Failed(why) => UsageCommand::LimitError { backend: kind, text: why.clone() },
            _ => UsageCommand::TurnSucceeded { backend: kind },
        }));
        if matches!(say, Say::Failed(_)) {
            session = None;
        }
        reporter.say(id, say);
    }
}

struct Choice {
    kind: BackendKind,
    model: Option<String>,
    effort: Option<String>,
}

async fn start(choice: &Choice, reporter: &Reporter) -> Result<Session> {
    let (kind, model, effort) = (choice.kind, choice.model.as_deref(), choice.effort.as_deref());
    let mut dir = table_dir()?;
    if kind == BackendKind::Claude {
        // One folder for each effort, so that two players don't get each other's.
        if let Some(effort) = effort {
            dir.push(format!("effort-{effort}"));
        }
        claude_settings(&dir, effort)?;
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
    let mut live = Vec::new();
    loop {
        match session.events.recv().await.context("The agent closed its connection")? {
            AcpEvent::SessionReady { session_id, models, .. } => {
                session.id = session_id;
                if !models.is_empty() {
                    live = models.clone();
                    report_models(kind, models, reporter);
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
        let model = if kind == BackendKind::Agy {
            backend::resolve_live_model_id(&live, model, effort.unwrap_or_default())
        } else {
            model.to_owned()
        };
        session.client.session_set_model(&session.id, &model).await?;
    }
    if effort.is_some() {
        session.client.set_effort(&session.id, effort.map(str::to_owned)).await?;
    }
    Ok(session)
}

async fn turn(
    choice: &Choice,
    slot: &mut Option<Session>,
    ask: Ask,
    reporter: &Reporter,
) -> Result<String> {
    let kind = choice.kind;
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
        let started = timeout(START_LIMIT, start(choice, reporter)).await;
        *slot = Some(started.with_context(|| format!("{} didn't start in time", kind.label()))??);
    }
    let session = slot.as_mut().context("No session")?;
    let index = |id: &str| acrux_core::register(&format!("{}:{id}", kind.short_label()), ask.origin, "Game session");
    index(&session.id)?;
    let prompt = if session.briefed { ask.prompt } else { format!("{}\n{}", ask.briefing, ask.prompt) };
    session.client.session_prompt(&session.id, &prompt).await?;
    session.briefed = true;

    let mut text = String::new();
    let mut codex_detail = None;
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
            AcpEvent::RawLog(line) if kind == BackendKind::Codex && matches!(line.direction, RawDirection::Stderr) => {
                if let Some(detail) = codex_diagnostic(&line.payload) {
                    codex_detail = Some(detail);
                }
            }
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
            AcpEvent::ClaudeRateLimit(info) => reporter.send(Report::Usage(UsageCommand::ClaudeRateLimit(info))),
            AcpEvent::ModelsUpdated(models) if !models.is_empty() => report_models(kind, models, reporter),
            // The session id can change with the first turn (Codex's thread).
            AcpEvent::SessionReady { session_id, .. } => {
                index(&session_id)?;
                session.id = session_id;
            }
            AcpEvent::RpcError { context, message } => match context.as_str() {
                "session/set_model" | "session/set_mode" | "session/set_config_option" => bail!("{context}: {message}"),
                "JSON-RPC parse" => {}
                "codex" if message == "Codex exited before the turn completed" => {
                    error = Some(match codex_detail.take() {
                        Some(detail) => format!("{message}. Codex stderr: {detail}"),
                        None => message,
                    });
                }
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

// Keep only a short CLI diagnostic. Raw logs also carry prompts and unrelated startup warnings.
fn codex_diagnostic(line: &str) -> Option<String> {
    let line = line.trim();
    let lower = line.to_ascii_lowercase();
    ["error:", "fatal:", "error ", "thread '"].iter()
        .any(|prefix| lower.starts_with(prefix))
        .then(|| line.chars().filter(|c| !c.is_control()).take(300).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codex_diagnostics_skip_noise_and_bound_the_message() {
        assert_eq!(codex_diagnostic("WARNING: startup"), None);
        assert_eq!(codex_diagnostic("  ERROR: invalid option "), Some("ERROR: invalid option".into()));
        assert_eq!(codex_diagnostic(&format!("error: {}", "x".repeat(500))).unwrap().len(), 300);
    }

    fn model(id: &str, name: &str) -> ModelOption {
        ModelOption { id: id.into(), name: name.into(), ..Default::default() }
    }

    #[test]
    fn antigravity_efforts_become_one_model() {
        let live = vec![
            model("gemini-4-neon-high", "Gemini Neon (High)"),
            model("gemini-4-neon-low", "Gemini Neon (Low)"),
            model("gemini-pro-orchestrator", "Orchestrator (Carbon)"),
        ];
        let folded = fold_efforts(live.clone());
        assert_eq!(folded.len(), 2);
        assert_eq!((folded[0].id.as_str(), folded[0].name.as_str()), ("gemini-4-neon", "Gemini Neon"));
        assert_eq!(folded[1].name, "Orchestrator (Carbon)");
        assert_eq!(efforts(BackendKind::Agy, Some("gemini-4-neon"), &folded), ["low", "high"]);
        assert!(efforts(BackendKind::Agy, None, &folded).is_empty());
        assert_eq!(backend::resolve_live_model_id(&live, "gemini-4-neon", "low"), "gemini-4-neon-low");
    }

    #[test]
    fn kimis_models_can_be_chosen_before_its_first_move() {
        let models = known_models(BackendKind::Kimi);
        assert_eq!((models[0].id.as_str(), models[0].name.as_str()), ("kimi-code/k3.2-flash", "K3.2 Flash"));
        assert_eq!(efforts(BackendKind::Kimi, Some("kimi-code/k3.2-flash"), &models), ["low", "high", "max"]);
        assert!(efforts(BackendKind::Kimi, None, &models).is_empty());
    }

    #[test]
    fn claude_gets_its_effort_and_no_tools() {
        let dir = tempfile::tempdir().unwrap();
        let read = || -> serde_json::Value {
            serde_json::from_str(&std::fs::read_to_string(dir.path().join(".claude/settings.json")).unwrap()).unwrap()
        };
        claude_settings(dir.path(), Some("max")).unwrap();
        assert_eq!(read()["env"]["CLAUDE_CODE_EFFORT_LEVEL"], "max");
        claude_settings(dir.path(), None).unwrap();
        assert!(read()["env"].is_null() && read()["permissions"]["deny"].as_array().unwrap().len() > 5);
    }
}
