# Acrux Games
Cargo build and cargo test run the desktop game suite. src/table.rs (chess),
src/quad/table.rs and src/ui/mafia/agents.rs tag each player request with its
origin. src/player/agent.rs registers both initial and replacement thread IDs
through acrux-core. The agent runtime keeps its independent Acrux revision.
