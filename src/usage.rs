//! How much of their plans the agents have used, read by Acrux's own tracker. It shares Acrux's saved
//! readings, since both apps draw on the same accounts.

use acrux::orbit::backend::BackendKind;
use acrux::orbit::usage::{LimitsSnapshot, UsageCommand, UsageTracker, UsageView, describe_limits, now_ms};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{mpsc, watch};

/// How often to look when no turn ended in between. The tracker itself asks the services at most
/// every five minutes.
const INTERVAL: Duration = Duration::from_secs(60);

pub struct Usage {
    pub(crate) commands: mpsc::UnboundedSender<UsageCommand>,
    limits: watch::Receiver<LimitsSnapshot>,
}

impl Usage {
    pub fn start(rt: &tokio::runtime::Handle, wake: Arc<dyn Fn() + Send + Sync>) -> Self {
        let (commands, mut queue) = mpsc::unbounded_channel();
        let (tx, limits) = watch::channel(LimitsSnapshot::default());
        rt.spawn(async move {
            let program = crate::player::agent::binary(BackendKind::Agy).to_owned();
            let mut tracker = UsageTracker::new(program, crate::player::agent::installed(BackendKind::Agy));
            // What is known already comes first; asking the services takes a moment.
            let mut fast = true;
            let mut next = Some(None);
            while let Some(command) = next {
                let done = tokio::task::spawn_blocking(move || {
                    match command {
                        Some(UsageCommand::ClaudeRateLimit(info)) => tracker.note_claude_rate_limit(&info),
                        Some(UsageCommand::LimitError { backend, text }) => {
                            tracker.note_limit_error(backend, &text);
                        }
                        Some(UsageCommand::TurnSucceeded { backend }) => {
                            tracker.clear_limit_error(backend);
                        }
                        Some(UsageCommand::Refresh { .. }) | None => {}
                    }
                    let snapshot = if fast { tracker.snapshot_fast(0, 0) } else { tracker.scan(false, 0, 0) };
                    (tracker, snapshot)
                });
                let Ok((back, snapshot)) = done.await else { return };
                tracker = back;
                if tx.send(snapshot).is_err() {
                    return;
                }
                wake();
                next = if std::mem::take(&mut fast) {
                    Some(None)
                } else {
                    match tokio::time::timeout(INTERVAL, queue.recv()).await {
                        Ok(None) => None,
                        Ok(command) => Some(command),
                        Err(_) => Some(None),
                    }
                };
            }
        });
        Self { commands, limits }
    }

    pub fn view(&self, kind: BackendKind) -> UsageView {
        let limits = self.limits.borrow();
        describe_limits(kind, kind.label(), Some(limits.for_backend(kind)), now_ms())
    }
}
