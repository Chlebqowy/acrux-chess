//! Drives the window headless. `SHOTS=<folder>` also saves pictures of it.

use acrux::orbit::backend::BackendKind;
use acrux_games::game::{Game, Special};
use acrux_games::player::Seat;
use acrux_games::ui::ChessApp;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;

fn window(white: Seat, black: Seat) -> Harness<'static, Option<ChessApp>> {
    window_at(white, black, 0.25)
}

/// `step` is how many seconds pass from one frame to the next.
fn window_at(white: Seat, black: Seat, step: f32) -> Harness<'static, Option<ChessApp>> {
    let mut harness = Harness::builder().with_size([1080.0, 740.0]).with_step_dt(step).build_ui_state(
        move |ui, app: &mut Option<ChessApp>| {
            let app = app.get_or_insert_with(|| {
                let agents = vec![(BackendKind::Claude, true), (BackendKind::Codex, false)];
                ChessApp::with_players(ui.ctx(), white.clone(), black.clone(), Vec::new(), agents).unwrap()
            });
            app.show(ui);
        },
        None,
    );
    // The fonts are there from the second frame on.
    harness.run_steps(3);
    harness
}

fn click(harness: &mut Harness<'_, Option<ChessApp>>, labels: &[&str]) {
    for label in labels {
        harness.get_by_label(label).click();
        harness.run_steps(3);
    }
}

fn shot(harness: &mut Harness<'_, Option<ChessApp>>, name: &str) {
    if let Some(folder) = std::env::var_os("SHOTS") {
        let image = harness.render().unwrap();
        image.save(std::path::Path::new(&folder).join(format!("{name}.png"))).unwrap();
    }
}

fn game<'a>(harness: &'a Harness<'_, Option<ChessApp>>) -> &'a Game {
    &harness.state().as_ref().unwrap().table.game
}

fn set_position(harness: &mut Harness<'_, Option<ChessApp>>, fen: &str) {
    harness.state_mut().as_mut().unwrap().table.new_game(Game::from_fen(fen).unwrap());
    harness.run_steps(3);
}

#[test]
fn clicks_play_legal_moves_only() {
    let mut h = window(Seat::Human, Seat::Human);
    click(&mut h, &["e2 White pawn"]);
    shot(&mut h, "picked");
    click(&mut h, &["e5"]);
    assert!(game(&h).moves().is_empty());
    click(&mut h, &["e2 White pawn", "e4", "e7 Black pawn", "e5"]);
    assert_eq!(game(&h).movetext(), "1. e4 e5");
}

#[test]
fn castling_en_passant_and_promotion_by_mouse() {
    let mut h = window(Seat::Human, Seat::Human);
    set_position(&mut h, "r3k2r/8/8/8/8/8/8/R3K2R w KQkq - 0 1");
    click(&mut h, &["e1 White king", "g1", "e8 Black king", "c8"]);
    assert_eq!(game(&h).movetext(), "1. O-O O-O-O");

    set_position(&mut h, "4k3/8/8/3pP3/8/8/8/4K3 w - d6 0 1");
    click(&mut h, &["e5 White pawn", "d6"]);
    assert!(matches!(game(&h).moves()[0].special, Special::EnPassant(_)));

    set_position(&mut h, "7k/4P3/8/8/8/8/8/4K3 w - - 0 1");
    click(&mut h, &["e7 White pawn", "e8"]);
    assert!(game(&h).moves().is_empty());
    shot(&mut h, "promotion");
    click(&mut h, &["Promote to knight"]);
    assert_eq!(game(&h).movetext(), "1. e8=N");
}

#[test]
fn chat_is_there_only_with_an_agent() {
    let h = window(Seat::Human, Seat::Human);
    assert!(h.query_by_label("Send").is_none());
    let mut h = window(Seat::Human, Seat::agent(BackendKind::Claude));
    assert!(h.query_by_label("Send").is_some());
    shot(&mut h, "agent");
}

fn drag(h: &mut Harness<'_, Option<ChessApp>>, button: egui::PointerButton, from: &str, to: &str) {
    let (start, end) = (h.get_by_label(from).rect().center(), h.get_by_label(to).rect().center());
    let press = |pos, pressed| egui::Event::PointerButton { pos, button, pressed, modifiers: Default::default() };
    for event in [
        egui::Event::PointerMoved(start),
        press(start, true),
        egui::Event::PointerMoved(start.lerp(end, 0.5)),
        egui::Event::PointerMoved(end),
        press(end, false),
    ] {
        h.event(event);
        h.run_steps(1);
    }
    h.run_steps(2);
}

#[test]
fn illegal_attempts_fade_without_moving_the_piece() {
    let mut h = window_at(Seat::Human, Seat::Human, 0.05);
    for by_drag in [false, true] {
        if by_drag {
            drag(&mut h, egui::PointerButton::Primary, "e2 White pawn", "e5");
        } else {
            click(&mut h, &["e2 White pawn", "e5"]);
        }
        h.run_steps(3);
        let during = h.output().shapes.len();
        shot(&mut h, "illegal-attempt");
        h.run_steps(12);
        assert!(h.output().shapes.len() < during);
        assert!(game(&h).moves().is_empty());
        h.get_by_label("e2 White pawn");
    }
}

#[test]
fn right_button_draws_and_never_moves() {
    use egui::PointerButton::{Primary, Secondary};
    let marks = |h: &Harness<'_, Option<ChessApp>>| h.state().as_ref().unwrap().board.marks().len();
    let mut h = window(Seat::Human, Seat::Human);
    drag(&mut h, Secondary, "e2 White pawn", "e4");
    drag(&mut h, Secondary, "g1 White knight", "f3");
    h.get_by_label("d5").click_secondary();
    h.run_steps(3);
    assert_eq!((marks(&h), game(&h).moves().len()), (3, 0));
    shot(&mut h, "arrows");
    // The same arrow again removes it.
    drag(&mut h, Secondary, "e2 White pawn", "e4");
    assert_eq!(marks(&h), 2);
    click(&mut h, &["a5"]);
    assert_eq!(marks(&h), 0);
    // Dragging with the left button still plays, and a move clears the drawings.
    drag(&mut h, Secondary, "g1 White knight", "f3");
    drag(&mut h, Primary, "e2 White pawn", "e4");
    assert_eq!((marks(&h), game(&h).movetext()), (0, "1. e4".into()));

    // Drawing also works while waiting for the opponent.
    let engine = Seat::Engine { name: "None".into(), path: "/nonexistent".into(), millis: 1, elo: None };
    let mut h = window(engine, Seat::Human);
    drag(&mut h, Secondary, "e7 Black pawn", "e5");
    assert_eq!(marks(&h), 1);
}

#[test]
fn shows_material() {
    let mut h = window(Seat::Human, Seat::Human);
    for mv in ["e4", "d5", "exd5", "Qxd5", "Nc3", "Qxa2", "Rxa2", "Bh3", "Nxh3"] {
        h.state_mut().as_mut().unwrap().table.play_human(mv).unwrap();
    }
    h.run_steps(3);
    h.get_by_label("White has taken: queen, bishop, pawn; ahead by 11");
    h.get_by_label("Black has taken: pawn, pawn; behind by 11");
    shot(&mut h, "material");
}

/// Runs the real engine if there is one on this computer.
#[test]
fn reviews_a_finished_game() {
    let engines = acrux_games::player::engine::discover();
    if engines.is_empty() {
        eprintln!("skipped: no engine installed");
        return;
    }
    let mut h = Harness::builder().with_size([1080.0, 740.0]).build_ui_state(
        move |ui, app: &mut Option<ChessApp>| {
            app.get_or_insert_with(|| {
                ChessApp::with_players(ui.ctx(), Seat::Human, Seat::Human, engines.clone(), Vec::new()).unwrap()
            })
            .show(ui);
        },
        None,
    );
    h.run_steps(3);
    // Black falls for the scholar's mate.
    for mv in ["e4", "e5", "Bc4", "Nc6", "Qh5"] {
        h.state_mut().as_mut().unwrap().table.play_human(mv).unwrap();
    }
    h.run_steps(3);
    click(&mut h, &["Review"]);
    assert!(h.state().as_ref().unwrap().review.is_none(), "no help during a game");
    // Unless it is asked for: then every move gets its verdict at once.
    click(&mut h, &["Live review"]);
    let started = std::time::Instant::now();
    while !h.state().as_ref().unwrap().review.as_ref().unwrap().done() {
        assert!(started.elapsed().as_secs() < 40);
        std::thread::sleep(std::time::Duration::from_millis(50));
        h.run_steps(1);
    }
    h.run_steps(20);
    shot(&mut h, "live-person");
    h.get_by_label("e4, Book");
    assert!(h.query_by_label("Move by move").is_none() && h.query_by_label("Allow illegal moves").is_none());
    click(&mut h, &["Live review"]);
    assert!(h.state().as_ref().unwrap().review.is_none());
    for mv in ["Nf6", "Qxf7"] {
        h.state_mut().as_mut().unwrap().table.play_human(mv).unwrap();
    }
    h.run_steps(1);
    assert!(h.query_by_label("Play again").is_none(), "the mate is seen first");
    h.run_steps(10);
    h.get_by_label("Checkmate, White wins");
    let started = std::time::Instant::now();
    while !h.state().as_ref().unwrap().review.as_ref().unwrap().done() {
        assert!(started.elapsed().as_secs() < 40, "{:?}", h.state().as_ref().unwrap().review.as_ref().unwrap().trouble);
        std::thread::sleep(std::time::Duration::from_millis(50));
        h.run_steps(1);
    }
    use acrux_games::review::Verdict;
    use cozy_chess::Color::{Black, White};
    h.run_steps(5);
    h.get_by_label("Blunder: White 0, Black 1");
    shot(&mut h, "end");
    click(&mut h, &["Game review"]);
    h.key_press(egui::Key::ArrowLeft);
    h.run_steps(20);
    shot(&mut h, "review");
    let review = h.state().as_ref().unwrap().review.as_ref().unwrap();
    assert_eq!(review.ply, 6);
    let last = review.judged[5].as_ref().unwrap();
    assert_eq!(last.verdict, Verdict::Blunder);
    assert!(last.better.is_some());
    assert_eq!((review.count(Black, Verdict::Blunder), review.count(White, Verdict::Blunder)), (1, 0));
    assert!(review.accuracy(White).unwrap() > review.accuracy(Black).unwrap());
    click(&mut h, &["Close"]);
    h.run_steps(10);
    assert!(h.query_by_label("Play again").is_none(), "once is enough");
    assert_eq!(game(&h).moves().len(), 7);
    // Another end gets its own card and review.
    h.state_mut().as_mut().unwrap().table.undo();
    h.run_steps(3);
    assert!(h.state().as_ref().unwrap().review.is_none());
    h.state_mut().as_mut().unwrap().table.game.resign(White);
    h.run_steps(12);
    h.get_by_label("White resigned, Black wins");
    click(&mut h, &["Play again"]);
    assert!(game(&h).moves().is_empty() && h.state().as_ref().unwrap().review.is_none());
}

#[test]
fn an_engine_and_an_agent_start_with_one_button() {
    let engine = acrux_games::player::engine::Found { name: "Missing".into(), path: "/nonexistent".into() };
    let mut h = Harness::builder().with_size([1080.0, 740.0]).build_ui_state(
        move |ui, app: &mut Option<ChessApp>| {
            app.get_or_insert_with(|| {
                let agent = Seat::agent(BackendKind::Claude);
                let agents = vec![(BackendKind::Claude, true)];
                ChessApp::with_players(ui.ctx(), Seat::Human, agent, vec![engine.clone()], agents).unwrap()
            })
            .show(ui);
        },
        None,
    );
    h.run_steps(3);
    assert!(h.query_by_label("Start the game").is_none());
    h.get_by_role_and_label(egui::Role::ComboBox, "White").click();
    h.run_steps(5);
    click(&mut h, &["Missing"]);
    let table = |h: &Harness<'_, Option<ChessApp>>| {
        let t = &h.state().as_ref().unwrap().table;
        (t.paused, t.busy().is_some() || t.trouble().is_some())
    };
    assert_eq!(table(&h), (true, false));
    shot(&mut h, "pair");
    // The engine is asked at once, and as it doesn't exist, that never reaches the agent.
    click(&mut h, &["Start the game"]);
    assert_eq!(table(&h), (false, true));
    // Another thinking time doesn't pause a running game.
    click(&mut h, &["Limit strength"]);
    assert!(!table(&h).0);
}

/// Two real engines, one click per move, with the live review beside the board.
#[test]
fn stepping_with_a_live_review() {
    let engines = acrux_games::player::engine::discover();
    let Some(first) = engines.first().cloned() else {
        eprintln!("skipped: no engine installed");
        return;
    };
    let engine = Seat::Engine { name: first.name, path: first.path, millis: 50, elo: None };
    let mut h = Harness::builder().with_size([1080.0, 740.0]).build_ui_state(
        move |ui, app: &mut Option<ChessApp>| {
            app.get_or_insert_with(|| {
                ChessApp::with_players(ui.ctx(), engine.clone(), engine.clone(), engines.clone(), Vec::new()).unwrap()
            })
            .show(ui);
        },
        None,
    );
    h.run_steps(3);
    click(&mut h, &["Live review", "Allow illegal moves"]);
    let wait = |h: &mut Harness<'_, Option<ChessApp>>, ready: &dyn Fn(&ChessApp) -> bool| {
        let started = std::time::Instant::now();
        while !ready(h.state().as_ref().unwrap()) {
            assert!(started.elapsed().as_secs() < 20);
            std::thread::sleep(std::time::Duration::from_millis(20));
            h.run_steps(1);
        }
    };
    for (n, label) in ["Start the game", "Next move", "Next move"].into_iter().enumerate() {
        click(&mut h, &[label]);
        wait(&mut h, &|app| app.table.game.moves().len() == n + 1 && app.table.waiting());
        // It stays at one move per click.
        h.run_steps(5);
        assert_eq!(game(&h).moves().len(), n + 1);
    }
    h.key_press(egui::Key::ArrowRight);
    h.run_steps(2);
    wait(&mut h, &|app| app.table.game.moves().len() == 4);
    // What an agent could answer in an unchecked game.
    let table = &mut h.state_mut().as_mut().unwrap().table;
    assert!(!table.checked());
    table.game.play_unchecked("d1f7").unwrap();
    h.run_steps(2);
    wait(&mut h, &|app| app.review.as_ref().is_some_and(|r| r.positions.len() == 6 && r.done()));
    h.run_steps(20);
    let judged = h.state().as_ref().unwrap().review.as_ref().unwrap().judged[4].clone().unwrap();
    assert_eq!(judged.verdict, acrux_games::review::Verdict::Illegal);
    shot(&mut h, "live");
    // A takeback starts the review over; the full screen opens and closes without ending it.
    click(&mut h, &["Take back"]);
    assert_eq!(h.state().as_ref().unwrap().review.as_ref().unwrap().positions.len(), 5);
    click(&mut h, &["Review", "Close"]);
    assert!(h.state().as_ref().unwrap().review.is_some());
    click(&mut h, &["Live review"]);
    assert!(h.state().as_ref().unwrap().review.is_none());
}

#[test]
fn agents_have_an_effort_and_a_playstyle() {
    let mut h = window(Seat::agent(BackendKind::Claude), Seat::agent(BackendKind::Claude));
    h.get_by_label("Black's playstyle").focus();
    h.run_steps(2);
    h.get_by_label("Black's playstyle").type_text("Trade queens early.");
    h.run_steps(2);
    let table = |h: &Harness<'_, Option<ChessApp>>, side| h.state().as_ref().unwrap().table.style(side).to_owned();
    assert_eq!(table(&h, cozy_chess::Color::Black), "", "still typing");
    click(&mut h, &["Flip"]);
    assert_eq!(table(&h, cozy_chess::Color::Black), "Trade queens early.");
    assert_eq!(table(&h, cozy_chess::Color::White), "");
    let app = h.state_mut().as_mut().unwrap();
    let seat = Seat::Agent { kind: BackendKind::Claude, model: None, effort: Some("max".into()) };
    app.table.set_seat(cozy_chess::Color::White, seat);
    use acrux::orbit::usage::{UsageLevel, UsageNotice};
    app.notices = vec![(
        UsageNotice {
            level: UsageLevel::Warn,
            key: "k".into(),
            title: "Claude Code 5-hour usage at 93%".into(),
            body: "The window resets at 15:40 (in 1 h 12 min).".into(),
        },
        0.93,
    )];
    h.run_steps(3);
    shot(&mut h, "settings");
    click(&mut h, &["Dismiss"]);
    assert!(h.query_by_label("Claude Code 5-hour usage at 93%").is_none());
}

#[test]
fn an_unfinished_game_survives_closing_the_window() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("game.json");
    let mut h = window(Seat::Human, Seat::Human);
    h.state_mut().as_mut().unwrap().keep_game(path.clone());
    click(&mut h, &["e2 White pawn", "e4"]);
    drop(h);
    let mut h = window(Seat::Human, Seat::agent(BackendKind::Claude));
    h.state_mut().as_mut().unwrap().keep_game(path.clone());
    h.run_steps(3);
    assert_eq!(game(&h).movetext(), "1. e4");
    // The players come back with it, so no agent is asked here.
    assert!(h.query_by_label("Send").is_none());
    click(&mut h, &["e7 Black pawn", "e5", "New game"]);
    assert!(!path.exists());
}

#[test]
fn knights_arrows_are_a_setting() {
    use acrux_games::ui::board::Knight;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.json");
    let knight = |h: &Harness<'_, Option<ChessApp>>| h.state().as_ref().unwrap().board.knight;
    let mut h = window(Seat::Human, Seat::Human);
    h.state_mut().as_mut().unwrap().keep_settings(path.clone());
    assert_eq!(knight(&h), Knight::LongFirst);
    for way in Knight::ALL {
        click(&mut h, &["Arrows", way.name()]);
        assert_eq!(knight(&h), way);
        shot(&mut h, &format!("knight-menu-{way:?}"));
        h.key_press(egui::Key::Escape);
        h.run_steps(3);
        for (from, to) in [("g1 White knight", "f3"), ("b8 Black knight", "d7 Black pawn"), ("f1 White bishop", "b5")] {
            drag(&mut h, egui::PointerButton::Secondary, from, to);
        }
        shot(&mut h, &format!("knight-{way:?}"));
        click(&mut h, &["a5"]);
    }
    let mut h = window(Seat::Human, Seat::Human);
    h.state_mut().as_mut().unwrap().keep_settings(path);
    assert_eq!(knight(&h), Knight::Diagonal);
}

#[test]
fn arrows_snap_to_legal_moves() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.json");
    let mut h = window(Seat::Human, Seat::Human);
    h.state_mut().as_mut().unwrap().keep_settings(path.clone());
    let draw = |h: &mut Harness<'_, Option<ChessApp>>, from: &str, to: &str| {
        drag(h, egui::PointerButton::Secondary, from, to);
        let last = h.state().as_ref().unwrap().board.marks().last().map(|(a, b)| format!("{a}{b}"));
        click(h, &["a5"]);
        last.unwrap()
    };
    assert_eq!(draw(&mut h, "e2 White pawn", "e6"), "e2e6");
    click(&mut h, &["Arrows", "Snap to legal moves"]);
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    assert_eq!(draw(&mut h, "e2 White pawn", "e6"), "e2e4");
    assert_eq!(draw(&mut h, "g1 White knight", "g4"), "g1f3");
    // The side that isn't to move, and a piece or square without any move, which stay free.
    assert_eq!(draw(&mut h, "b8 Black knight", "a5"), "b8a6");
    assert_eq!(draw(&mut h, "a1 White rook", "a4"), "a1a4");
    assert_eq!(draw(&mut h, "e4", "e6"), "e4e6");
    let mut h = window(Seat::Human, Seat::Human);
    h.state_mut().as_mut().unwrap().keep_settings(path);
    assert!(h.state().as_ref().unwrap().board.snap);
}

/// A knight takes all there is, without rules: fifteen icons have to fit.
#[test]
fn shows_all_the_material() {
    let mut h = window(Seat::Human, Seat::Human);
    set_position(&mut h, "rnbq1bnr/pppppppp/8/8/8/8/N7/k6K w - - 0 1");
    let table = &mut h.state_mut().as_mut().unwrap().table;
    let squares = ["a8", "b8", "c8", "d8", "f8", "g8", "h8", "a7", "b7", "c7", "d7", "e7", "f7", "g7", "h7"];
    let mut from = "a2";
    for (n, to) in squares.into_iter().enumerate() {
        table.game.play_unchecked(&format!("{from}{to}")).unwrap();
        from = to;
        if n < 14 {
            table.game.play(if n % 2 == 0 { "a1b1" } else { "b1a1" }).unwrap();
        }
    }
    h.run_steps(3);
    let icons = h.get_by_label_contains("White has taken: queen, rook, rook").rect();
    assert!(h.state().as_ref().unwrap().table.game.taken(cozy_chess::Color::White).len() == 15 && icons.width() <= 190.0);
    shot(&mut h, "material-all");
}

fn workshop<'a>(h: &'a Harness<'_, Option<ChessApp>>) -> &'a acrux_games::ui::workshop::Workshop {
    &h.state().as_ref().unwrap().workshop
}

/// Drags over the middles of these squares of the big board.
fn draw(h: &mut Harness<'_, Option<ChessApp>>, way: &[&str]) {
    let button = egui::PointerButton::Primary;
    let press = |pos, pressed| egui::Event::PointerButton { pos, button, pressed, modifiers: Default::default() };
    let at: Vec<_> = way.iter().map(|label| h.get_by(|n| n.label().is_some_and(|l| l == *label || l.starts_with(&format!("{label}: ")))).rect().center()).collect();
    h.event(egui::Event::PointerMoved(at[0]));
    h.event(press(at[0], true));
    h.run_steps(1);
    for (n, pos) in at.iter().enumerate().skip(1) {
        h.event(egui::Event::PointerMoved(*pos));
        h.run_steps(1);
        if n + 1 == at.len() {
            shot(h, "fairy-drawing");
        }
    }
    h.event(press(at[at.len() - 1], false));
    h.run_steps(3);
}

#[test]
fn a_drawn_piece_plays_and_its_arrows_follow_the_drawing() {
    use cozy_chess::Color::White;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("fairy.json");
    let mut h = window(Seat::Human, Seat::Human);
    h.state_mut().as_mut().unwrap().keep_pieces(path.clone());
    click(&mut h, &["Pieces", "New piece", "Nothing yet"]);
    // Two ways to a knight's squares, in all eight directions.
    draw(&mut h, &["The piece", "0 right, 1 forward", "0 right, 2 forward", "1 right, 2 forward"]);
    assert_eq!(workshop(&h).library.pieces[0].moves.len(), 8);
    click(&mut h, &["Jumps over pieces"]);
    draw(&mut h, &["The piece", "1 right, 0 forward", "1 right, 2 forward"]);
    assert_eq!(workshop(&h).library.pieces[0].moves.len(), 16);
    let first = |h: &Harness<'_, Option<ChessApp>>, x, y| {
        workshop(h).library.pieces[0].moves.iter().find(|r| r.end() == (x, y)).unwrap().steps[0]
    };
    assert_eq!((first(&h, 1, 2), first(&h, -2, -1)), ((0, 1), (-1, 0)));
    click(&mut h, &["Choose arrows"]);
    shot(&mut h, "fairy-choose");
    click(&mut h, &["1 right, 2 forward: goes there in 2 ways"]);
    assert_eq!((first(&h, 1, 2), first(&h, -2, -1)), ((1, 0), (0, -1)));
    click(&mut h, &["Choose arrows"]);

    // A line for a rook of three squares, only for captures; a click takes a square away, and Undo brings it back.
    click(&mut h, &["Captures the way it moves", "Clear the board", "Jumps over pieces", "Stops anywhere on the way"]);
    draw(&mut h, &["The piece", "0 right, 3 forward"]);
    let captures = |h: &Harness<'_, Option<ChessApp>>| workshop(h).library.pieces[0].captures().len();
    assert_eq!(captures(&h), 12);
    click(&mut h, &["0 right, 2 forward: goes there"]);
    assert_eq!(captures(&h), 8);
    click(&mut h, &["Undo"]);
    assert_eq!((captures(&h), workshop(&h).library.pieces[0].moves.len()), (12, 16));
    shot(&mut h, "fairy-captures");

    // Into a position, saved, and played.
    click(&mut h, &["Set-ups", "Only kings", "White Piece 1", "d4", "Black pawn", "d7", "e6", "White begins"]);
    h.get_by_label("Name of the set-up").focus();
    h.run_steps(2);
    h.get_by_label("Name of the set-up").type_text("Duel");
    h.run_steps(2);
    click(&mut h, &["Save"]);
    shot(&mut h, "fairy-setup");
    click(&mut h, &["Play this position"]);
    assert_eq!(game(&h).fen(), "4k3/3p4/4p3/8/3P4/8/8/4K3 w - - 0 1".replace("3P4", "3E4"));
    click(&mut h, &["d4 White piece 1"]);
    shot(&mut h, "fairy-picked");
    drag(&mut h, egui::PointerButton::Secondary, "d4 White piece 1", "c2");
    drag(&mut h, egui::PointerButton::Secondary, "d4 White piece 1", "d7 Black pawn");
    drag(&mut h, egui::PointerButton::Secondary, "d4 White piece 1", "e6 Black pawn");
    shot(&mut h, "fairy-arrows");
    // It is still picked up.
    click(&mut h, &["d7 Black pawn"]);
    assert_eq!(game(&h).moves()[0].san, "Exd7");
    assert!(game(&h).lead(White) > 0);
    h.run_steps(3);
    drop(h);

    // All of it is there the next time.
    let mut h = window(Seat::Human, Seat::Human);
    h.state_mut().as_mut().unwrap().keep_pieces(path);
    h.run_steps(2);
    assert_eq!((workshop(&h).library.pieces.len(), workshop(&h).library.setups[0].name.as_str()), (1, "Duel"));
    click(&mut h, &["Game", "Duel"]);
    assert!(game(&h).board().has_fairies() && game(&h).moves().is_empty());
}

#[test]
fn a_knook_with_a_picture_of_its_own() {
    use cozy_chess::Color::White;
    let dir = tempfile::tempdir().unwrap();
    let mut h = window(Seat::Human, Seat::Human);
    h.state_mut().as_mut().unwrap().keep_pieces(dir.path().join("fairy.json"));
    click(&mut h, &["Pieces", "New piece", "Knook"]);
    assert_eq!(workshop(&h).library.pieces[0].moves.len(), 28 + 8);
    shot(&mut h, "knook");
    for name in ["Rook", "Archbishop", "Amazon", "Camel", "Zebra", "Nightrider", "Queen", "Pawn"] {
        click(&mut h, &["New piece", name]);
    }
    click(&mut h, &["Set-ups", "White Knook", "a1 White rook", "h1 White rook", "Black Knook", "a8 Black rook", "h8 Black rook"]);
    for (n, name) in ["My rook", "Archbishop", "Amazon", "Camel", "Zebra", "Nightrider", "My queen", "My pawn"].into_iter().enumerate() {
        let file = (b'a' + n as u8) as char;
        click(&mut h, &[&format!("White {name}"), &format!("{file}4"), &format!("Black {name}"), &format!("{file}5")]);
    }
    shot(&mut h, "looks");
    // A wide picture, for White alone.
    let file = dir.path().join("wide.png");
    image::RgbaImage::from_fn(90, 30, |x, _| image::Rgba([(x * 2) as u8, 180, 60, 255])).save(&file).unwrap();
    let app = h.state_mut().as_mut().unwrap();
    app.workshop.take_picture('K', White, &file).unwrap();
    let letter = app.workshop.library.pieces[0].letter;
    app.workshop.take_picture(letter, White, &file).unwrap();
    std::fs::remove_file(&file).unwrap();
    std::fs::write(&file, "no picture").unwrap();
    assert!(app.workshop.take_picture(letter, White, &file).is_err());
    h.run_steps(3);
    let kept = workshop(&h).library.pieces[0].pictures[0].clone().unwrap();
    assert!(kept.starts_with(dir.path()) && kept.exists());
    shot(&mut h, "picture");
}

#[test]
fn checkers_come_in_pairs_and_jump() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = window(Seat::Human, Seat::Human);
    h.state_mut().as_mut().unwrap().keep_pieces(dir.path().join("fairy.json"));
    click(&mut h, &["Pieces", "New piece", "Checker"]);
    assert_eq!(workshop(&h).library.pieces.len(), 2);
    shot(&mut h, "checker");
    click(&mut h, &["Set-ups", "Only kings", "White Checker", "c3", "a3", "Black Checker", "g5", "White Crowned checker", "h4"]);
    click(&mut h, &["Black Crowned checker", "a6", "Black rook", "d4", "Black knight", "d6", "White begins", "Play this position"]);
    click(&mut h, &["c3 White checker"]);
    shot(&mut h, "checker-picked");
    drag(&mut h, egui::PointerButton::Secondary, "c3 White checker", "c7");
    shot(&mut h, "checker-arrow");
    click(&mut h, &["c7"]);
    let m = &game(&h).moves()[0];
    assert_eq!((m.uci.as_str(), m.more.len()), ("c3e5c7", 1));
    shot(&mut h, "checker-taken");
}

#[test]
fn blended_voices_are_kept() {
    use acrux_games::save::Settings;
    use acrux_games::speech::Blend;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.json");
    let mut wanted = Settings::default();
    wanted.voices[0] = Blend(vec![("af_heart".into(), 0.9), ("bm_george".into(), 0.45), ("am_fenrir".into(), 0.2)]);
    wanted.save(&path).unwrap();
    let mut h = window(Seat::Human, Seat::Human);
    h.state_mut().as_mut().unwrap().keep_settings(path.clone());
    click(&mut h, &["Speech"]);
    shot(&mut h, "blend");
    // The last one is taken out again.
    h.get_all_by_label("×").last().unwrap().click();
    h.run_steps(4);
    wanted.voices[0].0.pop();
    assert_eq!(h.state().as_ref().unwrap().speech.voices, wanted.voices);
    assert_eq!(Settings::load(&path), wanted);
}

#[test]
fn offers_to_install_an_engine_for_fairy_pieces() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = window(Seat::Human, Seat::Human);
    h.state_mut().as_mut().unwrap().keep_pieces(dir.path().join("fairy.json"));
    click(&mut h, &["Pieces", "New piece", "Knook", "Set-ups", "White Knook", "a1 White rook"]);
    assert!(h.query_by_label("Install Fairy-Stockfish").is_some());
    shot(&mut h, "install");
    // It couldn't play this one.
    h.state_mut().as_mut().unwrap().workshop.library.add_checkers().unwrap();
    h.run_steps(3);
    click(&mut h, &["White Checker", "b2 White pawn"]);
    assert!(h.query_by_label("Install Fairy-Stockfish").is_none());
}

/// With the real voices, if Kokoro is installed.
#[test]
fn changes_voices_in_the_menu() {
    if acrux_games::speech::discover().is_none() {
        eprintln!("skipped: no Kokoro installed");
        return;
    }
    let mut h = window(Seat::Human, Seat::Human);
    let ctx = h.ctx.clone();
    h.state_mut().as_mut().unwrap().set_speech(&ctx, true);
    h.run_steps(3);
    click(&mut h, &["Speech"]);
    let voices = |h: &Harness<'_, Option<ChessApp>>| h.state().as_ref().unwrap().speech.voices.clone().map(|b| b.0);
    let names = |blend: &[(String, f32)]| blend.iter().map(|(name, _)| name.clone()).collect::<Vec<_>>();
    // The list is there once the model is loaded.
    let limit = std::time::Instant::now() + std::time::Duration::from_secs(40);
    let black = h.get_by_label_contains("George, British, male").rect().center();
    let list = h.get_by_label_contains("Fenrir, American, male").rect().center();
    h.hover_at(list);
    while h.query_by_label("Heart, American, female").is_none() {
        assert!(std::time::Instant::now() < limit, "{:?}", h.state().as_ref().unwrap().speech.trouble());
        std::thread::sleep(std::time::Duration::from_millis(50));
        h.run_steps(2);
    }
    shot(&mut h, "voices");
    click(&mut h, &["Heart, American, female"]);
    assert_eq!(names(&voices(&h)[0]), ["af_heart"]);
    // The menu is still open, for Black's voice and a blend.
    h.hover_at(black);
    h.run_steps(20);
    h.run_steps(20);
    click(&mut h, &["Nova, American, female"]);
    assert_eq!(names(&voices(&h)[1]), ["af_nova"]);
    click(&mut h, &["+ Blend another voice into White's", "+ Blend another voice into White's"]);
    assert_eq!(voices(&h)[0].len(), 3);
    // An exact share, typed in.
    let number = h.get_all_by_role(egui::accesskit::Role::SpinButton).next().unwrap().rect().center();
    h.hover_at(number);
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos: number, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() });
        h.run_steps(2);
    }
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.event(egui::Event::Text("70".into()));
    h.run_steps(2);
    h.key_press(egui::Key::Enter);
    h.run_steps(3);
    let blend = h.state().as_ref().unwrap().speech.voices[0].clone();
    assert_eq!([0, 1, 2].map(|n| blend.percent(n)), [70, 15, 15]);
    shot(&mut h, "voices-blend");
    assert!(h.query_by_label("Read comments aloud").is_some());
}

/// Whatever is in it, the sidebar stays where it is and shows all of its rows.
#[test]
fn the_sidebar_never_shifts() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::NodeT;
    let engine = |name: &str| Seat::Engine { name: name.into(), path: "/nonexistent".into(), millis: 1000, elo: Some(1500) };
    let long = "Stockfish 17.1 (x86-64-avx512, development build)";
    let agent = Seat::Agent { kind: BackendKind::Local, model: Some("a-model-with-quite-a-long-name-2026-12-22".into()), effort: Some("xhigh".into()) };
    for (n, (white, black)) in
        [(Seat::Human, Seat::Human), (engine(long), agent.clone()), (Seat::Human, engine(long)), (agent.clone(), Seat::Human)].into_iter().enumerate()
    {
        let mut h = window(white, black);
        // Nobody's account is asked.
        h.state_mut().as_mut().unwrap().table.fallback = Some(BackendKind::Local);
        for step in 0..3 {
            if step == 1 {
                let ctx = h.ctx.clone();
                let app = h.state_mut().as_mut().unwrap();
                app.set_speech(&ctx, true);
                app.table.send_chat(&"averyveryverylongwordwithoutanyspace".repeat(6));
            }
            if step == 2 {
                set_position(&mut h, "rnbq1bnr/pppppppp/8/8/8/8/N7/k6K w - - 0 1");
                h.state_mut().as_mut().unwrap().table.paused = false;
            }
            h.run_steps(6);
            shot(&mut h, &format!("sidebar-{n}-{step}"));
            let left = h.get_by_label("White to move").rect().left();
            assert!((left - 686.0).abs() < 1.0, "{n}/{step}: {left}");
            let nodes = h.query_all_by(|_| true).filter(|n| matches!(n.accesskit_node().role(), Role::Button | Role::ComboBox | Role::CheckBox | Role::SpinButton | Role::TextInput | Role::MultilineTextInput));
            for node in nodes.filter(|n| n.rect().left() > 680.0) {
                assert!(node.rect().right() <= 1061.0, "{n}/{step}: {:?} {:?}", node.accesskit_node().label(), node.rect());
            }
        }
    }
}

#[test]
fn a_spectator_writes_to_both_players() {
    let agent = Seat::agent(BackendKind::Local);
    let mut h = window(agent.clone(), agent);
    h.state_mut().as_mut().unwrap().table.paused = true;
    h.run_steps(3);
    let field = h.get_by_role(egui::accesskit::Role::TextInput);
    field.focus();
    h.run_steps(2);
    h.get_by_role(egui::accesskit::Role::TextInput).type_text("Play a wild gambit, both of you!");
    h.run_steps(2);
    shot(&mut h, "tell-draft");
    click(&mut h, &["Fullscreen"]);
    assert!(h.query_by_label("e2 White pawn").is_none());
    click(&mut h, &["Back to board", "Fullscreen"]);
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    h.get_by_label("e2 White pawn");
    click(&mut h, &["Send"]);
    shot(&mut h, "tell");
    let log = h.state().as_ref().unwrap().table.log();
    assert_eq!((log.len(), log[0].text.as_str()), (1, "Play a wild gambit, both of you!"));
    assert!(game(&h).moves().is_empty() && h.state().as_ref().unwrap().table.busy().is_none());
}

#[test]
fn spectator_selects_a_recipient() {
    let agent = Seat::agent(BackendKind::Local);
    let mut h = window(agent.clone(), agent);
    h.state_mut().as_mut().unwrap().table.paused = true;
    h.run_steps(3);
    h.get_by_role_and_label(egui::Role::ComboBox, "Who receives your message").click();
    h.run_steps(3);
    h.get_all_by_label("Black").last().unwrap().click();
    h.run_steps(3);
    h.get_by_role(egui::accesskit::Role::TextInput).focus();
    h.run_steps(2);
    h.get_by_role(egui::accesskit::Role::TextInput).type_text("Why that opening?");
    h.run_steps(2);
    click(&mut h, &["Send"]);
    h.get_by_label("To Black · Why that opening?");
    let log = h.state().as_ref().unwrap().table.log();
    assert!(matches!(log[0].kind, acrux_games::table::EntryKind::Direct { to: cozy_chess::Color::Black, heard: false }));
    shot(&mut h, "spectator-direct");
}

#[test]
fn pieces_slide_to_their_squares() {
    let mut h = window_at(Seat::Human, Seat::Human, 0.05);
    set_position(&mut h, "r3k2r/8/8/3p4/4P3/8/8/R3K2R w KQkq - 0 1");
    h.run_steps(6);
    let app = |h: &mut Harness<'_, Option<ChessApp>>, mv: Option<&str>, name: &str| {
        let table = &mut h.state_mut().as_mut().unwrap().table;
        match mv {
            Some(mv) => table.play_human(mv).unwrap(),
            None => table.undo(),
        }
        h.run_steps(1);
        assert!(h.state().as_ref().unwrap().board.animating(), "{name}");
        h.run_steps(2);
        shot(h, name);
        assert!(h.state().as_ref().unwrap().board.animating(), "{name}");
        h.run_steps(4);
        assert!(!h.state().as_ref().unwrap().board.animating(), "{name}");
    };
    app(&mut h, Some("e4d5"), "motion-take");
    app(&mut h, Some("e8c8"), "motion-castle");
    app(&mut h, None, "motion-back");
    // A dragged piece is where it was dropped at once.
    set_position(&mut h, "4k3/8/8/8/8/8/4P3/4K3 w - - 0 1");
    h.run_steps(6);
    drag(&mut h, egui::PointerButton::Primary, "e2 White pawn", "e4");
    assert_eq!(game(&h).movetext(), "1. e4");
    assert!(!h.state().as_ref().unwrap().board.animating());
}

#[test]
fn check_and_game_end_effects_settle() {
    use acrux_games::{game::Outcome, ui::board::BoardView};
    let winner = cozy_chess::Color::White;
    for (mv, outcome, name) in [
        ("g6h6", None, "check.png"),
        ("g6g7", Some(Outcome::Checkmate { winner }), "mate.png"),
        ("g6f7", Some(Outcome::Stalemate), "draw.png"),
        ("", Some(Outcome::Resignation { winner }), "resign.png"),
    ] {
        let game = Game::from_fen("7k/8/5KQ1/8/8/8/8/8 w - - 0 1").unwrap();
        let mut fonts = false;
        let mut h = Harness::builder().with_size([640.0, 640.0]).with_step_dt(0.05).build_ui_state(
            move |ui, (view, game): &mut (BoardView, Game)| {
                if !std::mem::replace(&mut fonts, true) {
                    return acrux_games::ui::look::install(ui.ctx());
                }
                view.show(ui, game, false);
            },
            (BoardView::default(), game),
        );
        h.run_steps(2);
        if mv.is_empty() {
            h.state_mut().1.resign(!winner);
            h.run_steps(6);
        } else {
            h.state_mut().1.play(mv).unwrap();
            h.run_steps(11);
        }
        assert!(!h.state().0.animating());
        assert_eq!(h.state().1.outcome(), outcome);
        let impact = h.output().shapes.len();
        if let Some(folder) = std::env::var_os("SHOTS") {
            h.render().unwrap().save(std::path::Path::new(&folder).join(name)).unwrap();
        }
        h.run_steps(15);
        assert!(h.output().shapes.len() < impact);
    }
}

#[test]
fn move_effects_run_after_the_slide() {
    use acrux_games::{review::Verdict, ui::board::BoardView};
    for (verdict, seconds) in [
        (Verdict::Great, 0.85), (Verdict::Brilliant, 1.9), (Verdict::Best, 0.3), (Verdict::Inaccuracy, 0.3),
        (Verdict::Good, 0.18), (Verdict::Excellent, 0.18),
        (Verdict::Mistake, 0.65), (Verdict::Blunder, 1.05), (Verdict::Illegal, 0.78),
    ] {
        let mut game = Game::from_fen("r1bqkb1r/ppp2ppp/2n5/3np1N1/2B5/8/PPPP1PPP/RNBQK2R w KQkq - 0 6").unwrap();
        let mut fonts = false;
        let mut h = Harness::builder().with_size([640.0, 640.0]).with_step_dt(0.05).build_ui_state(
            move |ui, view: &mut BoardView| {
                if !std::mem::replace(&mut fonts, true) {
                    // They are there from the next frame on.
                    return acrux_games::ui::look::install(ui.ctx());
                }
                view.notes.badge = (!game.moves().is_empty() && verdict != Verdict::Illegal).then_some((cozy_chess::Square::F7, verdict));
                view.show(ui, &game, false);
                if game.moves().is_empty() {
                    if verdict == Verdict::Illegal {
                        // An unchecked game shows the warning even without a review.
                        assert!(game.play_unchecked("g5g7").unwrap().is_some());
                    } else {
                        game.play("g5f7").unwrap();
                    }
                }
            },
            BoardView::default(),
        );
        // First the piece slides.
        while h.state().animating() || !h.state().celebrating() {
            assert!(!h.state().celebrating());
            h.run_steps(1);
        }
        let mut frames = 0;
        while h.state().celebrating() {
            if let Some(folder) = std::env::var_os("SHOTS").filter(|_| frames % 3 == 2) {
                h.render().unwrap().save(std::path::Path::new(&folder).join(format!("{verdict:?}-{frames:02}.png"))).unwrap();
            }
            frames += 1;
            assert!(frames < 60);
            h.run_steps(1);
        }
        assert!((frames as f32 * 0.05 - seconds).abs() < 0.11, "{verdict:?}: {frames} frames");
        h.run_steps(5);
        assert!(!h.state().celebrating(), "only once");
    }
}

#[test]
fn an_agent_keeps_its_voice() {
    use acrux_games::save::Settings;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.json");
    let (local, codex) = (Seat::agent(BackendKind::Local), Seat::agent(BackendKind::Codex));
    let mut h = window(local.clone(), codex.clone());
    h.state_mut().as_mut().unwrap().table.paused = true;
    h.state_mut().as_mut().unwrap().keep_settings(path.clone());
    let name = local.player().unwrap();
    click(&mut h, &["Speech", &format!("Always {name}'s voice")]);
    shot(&mut h, "voice-kept");
    h.run_steps(3);
    let wanted = Settings::default().voices;
    assert_eq!(Settings::load(&path).own_voices, [(name.clone(), wanted[0].clone())].into());
    // Another player comes, and then it plays Black, after a restart.
    let mut h = window(codex.clone(), codex.clone());
    let app = h.state_mut().as_mut().unwrap();
    app.table.paused = true;
    app.keep_settings(path.clone());
    app.table.set_seat(cozy_chess::Color::Black, local);
    let players = [codex.player(), Some(name.clone())];
    assert_eq!(app.speech.heard(&players), [wanted[1].clone(), wanted[0].clone()]);
    click(&mut h, &["Speech", &format!("Always {name}'s voice")]);
    h.run_steps(3);
    assert!(Settings::load(&path).own_voices.is_empty());
}

#[test]
fn a_saved_game_is_gone_through_by_hand() {
    use acrux_games::pgn;
    let text = "[White \"Claude Code (opus)\"]\n[Black \"Stockfish 17.1\"]\n[Result \"*\"]\n\n\
        {[%eval 0.3]} {Host: Play boldly!} 1. e4 {[%eval 0.35] Rating: Book.} {[%cal Gg1f3,Ye7e5] White: I take the centre and eye f3.} \
        {White to Black: Good luck!} 1... e5 {[%eval 0.3] Rating: Best.} {Black: Solid.} \
        2. iQd1f7 {illegal: d1f7} {[%eval -9] Rating: Illegal. Better: Nf3 (2. Nf3 Nc6)} {White: Surprise!} 2... Kxf7 $3 {[%eval -9.5] Rating: Brilliant.} *";
    let mut h = window(Seat::Human, Seat::Human);
    click(&mut h, &["e2 White pawn", "e4"]);
    h.state_mut().as_mut().unwrap().replay(pgn::read(text).unwrap());
    h.run_steps(6);
    shot(&mut h, "replay-start");
    let ply = |h: &Harness<'_, Option<ChessApp>>| h.state().as_ref().unwrap().replayed().map(|r| r.review.ply);
    assert_eq!(ply(&h), Some(0));
    assert!(h.query_by_label("Play boldly!").is_some() && h.query_by_label("Surprise!").is_none());
    click(&mut h, &["Next"]);
    h.run_steps(6);
    assert!(h.query_by_label("Good luck!").is_some() && h.query_by_label("e4 White pawn").is_some());
    shot(&mut h, "replay-first");
    click(&mut h, &["Fullscreen"]);
    assert!(h.query_by_label("Good luck!").is_some() && h.query_by_label("Surprise!").is_none());
    click(&mut h, &["Back to board"]);
    assert_eq!(ply(&h), Some(1));
    for _ in 0..2 {
        h.key_press(egui::Key::ArrowRight);
        h.run_steps(6);
    }
    shot(&mut h, "replay-illegal");
    assert!(h.query_by_label("Surprise!").is_some() && h.query_by_label("f7 White queen").is_some());
    click(&mut h, &["End"]);
    h.run_steps(12);
    shot(&mut h, "replay-end");
    assert_eq!(ply(&h), Some(4));
    // The game on the board is as it was.
    click(&mut h, &["Close"]);
    assert_eq!((ply(&h), game(&h).movetext()), (None, "1. e4".to_owned()));
    let file = h.state().as_ref().unwrap().file();
    assert_eq!(pgn::read(&file).unwrap().game.movetext(), "1. e4");
    click(&mut h, &["Game"]);
    assert!(h.query_by_label("Open game…").is_some());
    shot(&mut h, "game-menu");
    click(&mut h, &["Analyse on chess.com"]);
    assert!(h.query_by_label_contains("Paste it under").is_some());
}

#[test]
fn spectator_can_choose_commentary_and_a_player_to_explain() {
    use acrux_games::table::Commentary;
    let agent = Seat::agent(BackendKind::Local);
    let mut h = window(agent.clone(), agent);
    let app = h.state_mut().as_mut().unwrap();
    app.table.paused = true;
    app.table.game.play("e4").unwrap();
    h.run_steps(4);
    h.get_by_role_and_label(egui::Role::ComboBox, "Move commentary").click();
    h.run_steps(3);
    click(&mut h, &["Interesting only", "Player discussion"]);
    assert_eq!(h.state().as_ref().unwrap().table.conversation(), (Commentary::Interesting, false));
    click(&mut h, &["Explain move · e4"]);
    h.get_by_label("Ask White · Local LLM");
    h.get_by_label("Ask Black · Local LLM");
    shot(&mut h, "explain-move");
}

#[test]
fn a_note_is_written_over_the_board() {
    let mut h = window(Seat::Human, Seat::agent(BackendKind::Claude));
    let text = |h: &mut Harness<'_, Option<ChessApp>>, text: &str| {
        h.event(egui::Event::Text(text.into()));
        h.run_steps(3);
    };
    h.event(egui::Event::PointerMoved(egui::pos2(60.0, 600.0)));
    h.run_steps(1);
    text(&mut h, "/");
    text(&mut h, "Watch this pawn w/ care");
    shot(&mut h, "note");
    // Without the slash that opened it, but with later ones.
    assert_eq!(h.get_by_label("Note").value().as_deref(), Some("Watch this pawn w/ care"));
    shot(&mut h, "note");
    // Its edge moves it.
    let before = h.get_by_label("Note").rect();
    assert!(before.height() < 40.0, "it fits on one line");
    assert!((before.left() - 60.0).abs() < 40.0 && (before.top() - 600.0).abs() < 40.0, "it opens at the mouse: {before:?}");
    let edge = before.left_center() - egui::vec2(9.0, 0.0);
    let press = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
    let up = egui::vec2(0.0, -400.0);
    for event in [egui::Event::PointerMoved(edge), press(edge, true), egui::Event::PointerMoved(edge + up), press(edge + up, false)] {
        h.event(event);
        h.run_steps(1);
    }
    h.run_steps(2);
    assert!((h.get_by_label("Note").rect().top() - before.top() - up.y).abs() < 2.0);
    shot(&mut h, "note-moved");
    // It stays while a move is played.
    set_position(&mut h, "4k3/8/8/8/8/8/4P3/4K3 w - - 0 1");
    h.state_mut().as_mut().unwrap().table.set_seat(cozy_chess::Color::Black, Seat::Human);
    h.run_steps(3);
    click(&mut h, &["e2 White pawn", "e4"]);
    assert_eq!(game(&h).movetext(), "1. e4");
    assert!(h.query_by_label("Note").is_some());
    h.key_press(egui::Key::Enter);
    h.run_steps(3);
    assert!(h.query_by_label("Note").is_none());
    // It opens empty again, and hides while it is being written in too.
    text(&mut h, "/");
    assert_eq!(h.get_by_label("Note").value().unwrap_or_default(), "");
    text(&mut h, &"A long line that goes on. ".repeat(6));
    let long = h.get_by_label("Note").rect();
    assert!(long.width() <= 540.0 && long.height() > 50.0, "it wraps at half the window: {long:?}");
    shot(&mut h, "note-wrapped");
    h.key_press(egui::Key::Enter);
    h.run_steps(3);
    assert!(h.query_by_label("Note").is_none());
}

#[test]
fn a_slash_in_the_chat_opens_no_note() {
    let mut h = window(Seat::Human, Seat::agent(BackendKind::Claude));
    h.get_by_role(egui::accesskit::Role::TextInput).focus();
    h.run_steps(3);
    h.event(egui::Event::Text("/".into()));
    h.run_steps(3);
    assert!(h.query_by_label("Note").is_none());
    assert_eq!(h.get_by_role(egui::accesskit::Role::TextInput).value().as_deref(), Some("/"));
}

#[test]
fn the_history_shows_nothing_that_came_later() {
    use acrux_games::pgn;
    let mut h = window(Seat::Human, Seat::Human);
    click(&mut h, &["e2 White pawn", "e4", "e7 Black pawn", "e5", "g1 White knight", "f3"]);
    let ply = |h: &Harness<'_, Option<ChessApp>>| h.state().as_ref().unwrap().replayed().map(|r| r.review.ply);
    click(&mut h, &["History"]);
    assert_eq!(ply(&h), Some(3));
    h.key_press(egui::Key::ArrowLeft);
    h.run_steps(4);
    assert!(ply(&h) == Some(2) && h.query_by_label("g1 White knight").is_some());
    h.key_press(egui::Key::Space);
    h.run_steps(4);
    assert!(ply(&h) == Some(3) && h.query_by_label("f3 White knight").is_some());
    shot(&mut h, "history");
    // Shift goes on too, only without the voice.
    h.key_press(egui::Key::ArrowLeft);
    h.run_steps(4);
    h.key_press_modifiers(egui::Modifiers::SHIFT, egui::Key::Space);
    h.run_steps(4);
    assert_eq!(ply(&h), Some(3));
    // From the end it plays from the start, by itself.
    click(&mut h, &["Play"]);
    assert_eq!(ply(&h), Some(0));
    h.run_steps(30);
    assert!(ply(&h) == Some(3) && h.query_by_label("Play").is_some());
    click(&mut h, &["Close"]);
    assert_eq!((ply(&h), game(&h).moves().len()), (None, 3));
    // A move in the list leads there too.
    click(&mut h, &["e4, not judged"]);
    assert_eq!(ply(&h), Some(1));
    click(&mut h, &["Close"]);

    // Its messages, on a game with some.
    let text = "[White \"Claude Code\"]\n[Black \"Stockfish\"]\n\n1. e4 {White: First.} e5 {Black: Second.} {Black to White: Third.} 2. Nf3 {White: Fourth.} *";
    h.state_mut().as_mut().unwrap().replay(pgn::read(text).unwrap());
    h.run_steps(3);
    for (seen, unseen) in [("First.", "Second."), ("Third.", "Fourth.")] {
        h.key_press(egui::Key::Space);
        h.run_steps(4);
        assert!(h.query_by_label(seen).is_some() && h.query_by_label(unseen).is_none());
    }
    h.key_press(egui::Key::ArrowLeft);
    h.run_steps(4);
    assert!(h.query_by_label("First.").is_some() && h.query_by_label("Second.").is_none());
}

#[test]
fn middle_clicks_highlight_squares() {
    use cozy_chess::Square;
    let mut h = window(Seat::Human, Seat::Human);
    let middle = |h: &mut Harness<'_, Option<ChessApp>>, label: &str| {
        let pos = h.get_by_label(label).rect().center();
        h.event(egui::Event::PointerMoved(pos));
        for pressed in [true, false] {
            h.event(egui::Event::PointerButton { pos, button: egui::PointerButton::Middle, pressed, modifiers: Default::default() });
            h.run_steps(1);
        }
        h.run_steps(2);
    };
    let lit = |h: &Harness<'_, Option<ChessApp>>| h.state().as_ref().unwrap().board.lit().to_vec();
    middle(&mut h, "e4");
    middle(&mut h, "d2 White pawn");
    assert_eq!((lit(&h), game(&h).moves().len()), (vec![Square::E4, Square::D2], 0));
    middle(&mut h, "e4");
    assert_eq!(lit(&h), [Square::D2]);
    // Held down it takes every square on the way, however quick the hand, and from a highlighted one it clears.
    for count in [5, 0] {
        let [from, to] = ["b4", "f4"].map(|s| h.get_by_label(s).rect().center());
        let button = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Middle, pressed, modifiers: Default::default() };
        for event in [egui::Event::PointerMoved(from), button(from, true), egui::Event::PointerMoved(to), button(to, false)] {
            h.event(event);
            h.run_steps(1);
        }
        h.run_steps(1);
        assert_eq!(lit(&h).len(), 1 + count, "{:?}", lit(&h));
        if count > 0 {
            shot(&mut h, "highlight");
        }
    }
    click(&mut h, &["a5"]);
    assert!(lit(&h).is_empty());
    // In the history too, and gone with the position.
    click(&mut h, &["e2 White pawn", "e4", "History"]);
    middle(&mut h, "d5");
    assert_eq!(lit(&h), [Square::D5]);
    h.key_press(egui::Key::ArrowLeft);
    h.run_steps(3);
    assert!(lit(&h).is_empty());
}

#[test]
fn second_pass_toggle() {
    let mut h = window(Seat::Human, Seat::agent(BackendKind::Claude));
    for (width, height) in [(1080., 740.), (760., 520.)] {
        h.set_size(egui::vec2(width, height));
        h.run_steps(3);
        for enabled in [false, true] {
            assert_eq!(h.state().as_ref().unwrap().table.second_pass(), enabled);
            shot(&mut h, &format!("second-{width}-{enabled}"));
            click(&mut h, &["Second pass"]);
        }
    }
}
