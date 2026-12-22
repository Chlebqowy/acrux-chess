//! Makes the sound of every comment in a saved game, so that the app can play it at once. What is there already stays.
//!
//!     cargo run --release --example render_speech -- [game.json] [settings.json]
//!
//! Without them it takes the first tab's, in the app's own folder. Both are only read.

use acrux_chess::player::Seat;
use acrux_chess::save::state_dir;
use acrux_chess::speech::{discover, render};
use acrux_chess::ui::ChessApp;
use std::path::PathBuf;

fn main() -> anyhow::Result<()> {
    let home = state_dir().expect("no home folder");
    let mut given = std::env::args_os().skip(1).map(PathBuf::from);
    let game = given.next().unwrap_or_else(|| home.join("game.json"));
    let settings = given.next().unwrap_or_else(|| home.join("settings.json"));
    // Copies, since the app sets a file aside that it can't read.
    let copies = tempfile::tempdir()?;
    let (game_copy, settings_copy) = (copies.path().join("game.json"), copies.path().join("settings.json"));
    std::fs::copy(game, &game_copy)?;
    std::fs::copy(settings, &settings_copy)?;
    let mut app = ChessApp::with_players(&Default::default(), Seat::Human, Seat::Human, Vec::new(), Vec::new())?;
    app.keep_game(game_copy);
    app.keep_settings(settings_copy);

    let comments = app.comments();
    let [white, black] = app.table.names();
    println!("{white} vs {black}: {} comments", comments.len());
    let kokoro = discover().expect("Kokoro isn't installed");
    let started = std::time::Instant::now();
    let progress = |n: usize| {
        if n.is_multiple_of(10) || n == comments.len() {
            println!("{n} of {} after {:.0?}", comments.len(), started.elapsed());
        }
    };
    tokio::runtime::Runtime::new()?.block_on(render(&kokoro, home.join("speech"), &comments, progress))
}
