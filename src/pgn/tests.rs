use super::*;
use std::sync::Arc;

fn entry(id: u64, from: Color, kind: EntryKind, about: Option<usize>, text: &str) -> Entry {
    Entry { id, from, kind, text: text.into(), about, arrows: Vec::new(), answered: true }
}

/// A table of two machines with this game and log.
fn table(game: Game, log: Vec<Entry>) -> Table {
    let engine = Seat::Engine { name: "Stockfish 17.1".into(), path: "/home/someone/stockfish".into(), millis: 1, elo: Some(1500) };
    let claude = Seat::Agent { kind: BackendKind::Claude, model: Some("opus".into()), effort: None };
    let mut table = Table::new(Seat::Human, Seat::Human, Arc::new(|| {})).unwrap();
    table.resume(game, [claude, engine], Default::default(), log);
    table
}

fn moves(game: &Game) -> Vec<(String, String, bool)> {
    game.moves().iter().map(|m| (m.uci.clone(), m.shown.clone(), m.legal)).collect()
}

#[test]
fn everything_comes_back() {
    let mut game = Game::default();
    for mv in ["e2e4", "e7e5", "d1f7", "e8f7", "g1f3"] {
        game.play_unchecked(mv).unwrap();
    }
    assert!(!game.moves()[2].legal);
    let (white, black) = (Color::White, Color::Black);
    let host = EntryKind::Told { host: true, heard: [true; 2] };
    let mut plan = entry(1, white, EntryKind::Said, Some(1), "Centre {first}.\nThen [%eval 9] e5: \"mine\"");
    plan.arrows = vec![
        Arrow { side: white, reply: false, from: Square::G1, to: Square::F3 },
        Arrow { side: black, reply: true, from: Square::E7, to: Square::E5 },
    ];
    let log = vec![
        entry(0, white, host, None, "Play boldly!"),
        plan,
        entry(2, white, EntryKind::Told { host: false, heard: [true; 2] }, None, "Good luck!"),
        entry(3, white, EntryKind::Note, Some(3), "That was illegal"),
        entry(4, black, EntryKind::Said, Some(4), "Thanks for the queen."),
        entry(5, white, EntryKind::Direct { to: white, heard: true }, None, "What now?"),
    ];
    let noted = |score: &str, verdict, better: Option<(&str, &str)>| Noted {
        score: score.parse().ok(),
        verdict,
        better: better.map(|(a, b)| (a.to_owned(), b.to_owned())),
    };
    let review = Review::recorded(
        &game,
        "Judge 1",
        vec![
            noted("0.2", None, None),
            noted("0.35", Some(Verdict::Book), None),
            noted("0.3", Some(Verdict::Best), None),
            noted("-9", Some(Verdict::Illegal), Some(("Nf3", "2. Nf3 Nc6"))),
            noted("#-3", Some(Verdict::Brilliant), None),
            noted("-8.5", Some(Verdict::Miss), Some(("Nc3", "3. Nc3"))),
        ],
        "*",
    );
    let text = write(&table(game.clone(), log), Some(&review));
    assert!(!text.contains("/home"), "{text}");
    assert!(text.contains("{illegal: d1f7}"), "{text}");
    let back = read(&text).unwrap_or_else(|e| panic!("{e}\n{text}"));
    assert_eq!(moves(&back.game), moves(&game));
    assert_eq!(back.names, ["Claude Code (opus)", "Stockfish 17.1 (1500 Elo)"]);
    assert_eq!(back.seats.clone().map(|s| s.player().unwrap()), ["Claude Code", "Stockfish"]);
    let said: Vec<_> = back.remarks.iter().map(|r| (r.ply, r.by, r.text.as_str())).collect();
    assert_eq!(said, [
        (0, By::Host, "Play boldly!"),
        (1, By::Player(white), "Centre (first).\nThen [ %eval 9] e5: \"mine\""),
        (1, By::ToOpponent(white), "Good luck!"),
        (3, By::Referee(white), "That was illegal"),
        (4, By::Player(black), "Thanks for the queen."),
        (4, By::HostTo(white), "What now?"),
    ]);
    assert_eq!(back.remarks[1].arrows, [
        Arrow { side: white, reply: false, from: Square::G1, to: Square::F3 },
        Arrow { side: black, reply: true, from: Square::E7, to: Square::E5 },
    ]);
    assert_eq!(back.ideas(1).len(), 2);
    let ratings = |r: &Review| r.judged.iter().map(|j| j.as_ref().map(|j| (j.verdict, j.better.as_ref().map(|b| (b.from, b.to, b.line.clone()))))).collect::<Vec<_>>();
    assert_eq!(ratings(&back.review), ratings(&review));
    let evals = |r: &Review| r.evals.iter().map(|e| e.as_ref().map(|e| (e.text.clone(), e.opening))).collect::<Vec<_>>();
    assert_eq!(evals(&back.review), evals(&review));
    assert_eq!(back.review.engine, "Judge 1");
    // Again and again.
    assert_eq!(write(&table(back.game.clone(), Vec::new()), Some(&back.review)), write(&table(game, Vec::new()), Some(&review)));
}

#[test]
fn fairy_pieces_come_along() {
    let [mut man, king] = crate::game::kind::checkers();
    man.pictures = [Some("/home/someone/secret.png".into()), None];
    let (m, k) = (man.letter, king.letter.to_ascii_lowercase());
    let start = format!("4k3/8/1p6/8/3p4/{m}1{m}5/8/4K2{k} w - - 0 1");
    let mut game = Game::with_kinds(&start, &[man, king]).unwrap();
    game.play("c3e5").unwrap();
    // One from nowhere, and one that can't go there.
    game.play_unchecked("b6b2").unwrap();
    game.play_unchecked("Qh5").unwrap();
    let text = write(&table(game.clone(), Vec::new()), None);
    assert!(!text.contains("secret"));
    let back = read(&text).unwrap_or_else(|e| panic!("{e}\n{text}"));
    assert_eq!((moves(&back.game), back.game.fen()), (moves(&game), game.fen()));
    assert_eq!(back.game.start().kinds().len(), 2);
    // Pieces that make no sense aren't let in.
    let mad = Kind { letter: 'A', moves: vec![crate::game::kind::Route { steps: vec![(0, 99)], jumps: true }], ..game.start().kinds()[0].clone() };
    let json = serde_json::to_string(&[mad]).unwrap().replace('"', "\\\"");
    let why = read(&format!("[FEN \"4k3/8/8/8/8/8/8/A3K3 w - - 0 1\"]\n[AcruxPieces \"{json}\"]\n*")).err().unwrap();
    assert!(why.contains("leads nowhere"), "{why}");
}

#[test]
fn games_from_elsewhere() {
    let text = "\u{feff}[Event \"Live Chess\"]\r\n[White \"A \\\"B\\\"\"]\r\n[Black \"Magnus\"]\r\n[Result \"1-0\"]\r\n[Termination \"A won on time\"]\r\n\r\n\
                1. e4 {[%clk 0:03:00] [%eval 0.3,12] good} 1... e5!? 2.Nf3 $1 (2. f4 exf4 (2... d5) {no}) 2... Nc6 ; aside\n\
                % hidden\n3. Bb5 a6?? {[%eval #4]} 4. O-O 1-0\n\n[Event \"Next\"]\n\n1. d4 *\n";
    let record = read(text).unwrap();
    assert_eq!(record.game.movetext(), "1. e4 e5 2. Nf3 Nc6 3. Bb5 a6 4. O-O");
    assert_eq!((record.names.clone(), record.ending.as_str()), (["A \"B\"".to_owned(), "Magnus".into()], "A won on time"));
    let said: Vec<_> = record.remarks.iter().map(|r| (r.ply, r.by, r.text.as_str())).collect();
    assert_eq!(said, [(1, By::Nobody, "good"), (4, By::Nobody, "aside")]);
    let ratings: Vec<_> = record.review.judged.iter().map(|j| j.as_ref().map(|j| j.verdict)).collect();
    assert_eq!(ratings, [None, None, Some(Verdict::Great), None, None, Some(Verdict::Blunder), None]);
    assert_eq!(record.review.evals[7].as_ref().unwrap().text, "1-0");
    assert_eq!(read("1. 0-0").err().map(|e| e.contains("Move 1 (0-0)")), Some(true));
    // Longer than a claimed draw would allow.
    let shuffle = "Nf3 Nf6 Ng1 Ng8 ".repeat(5);
    assert_eq!(read(&shuffle).unwrap().game.moves().len(), 20);
}

#[test]
fn nonsense_is_refused() {
    for text in ["", "hello { there", "[White \"x", "1. e4 {illegal: zz}", "[FEN \"8/8 w\"] *", "[AcruxPieces \"[1]\"] *", "1. e4 żółć"] {
        assert!(read(text).is_err(), "{text}");
    }
    // Whatever is cut off or in the wrong place, it doesn't crash.
    let whole = "[White \"x\"]\n1. e4 {[%cal Ge2e4,Yż] White: hi} e5 $1 {Rating: Best. Better: Nf3 (x)} (2. d4) 1/2-1/2";
    for (n, _) in whole.char_indices() {
        let _ = (read(&whole[..n]), read(&whole[n..]));
    }
    assert!(read(&"Nf3 Nf6 Ng1 Ng8 ".repeat(300)).is_err());
}

#[test]
fn chess_com_gets_what_it_understands() {
    let mut game = Game::default();
    for mv in ["e2e4", "e7e5"] {
        game.play(mv).unwrap();
    }
    assert_eq!(plain(&game).map(|(n, g)| (n, g.movetext())), Some((0, "1. e4 e5".into())));
    game.play_unchecked("b1b5").unwrap();
    game.play("a7a6").unwrap();
    let (left_out, rest) = plain(&game).unwrap();
    assert_eq!((left_out, rest.movetext(), rest.fen()), (3, "2... a6".into(), game.fen()));
    let kind = Kind { letter: 'A', ..crate::game::kind::checkers()[1].clone() };
    assert!(plain(&Game::with_kinds("4k3/8/8/8/8/8/8/A3K3 w - - 0 1", &[kind]).unwrap()).is_none());
}

#[test]
fn the_history_dates_what_was_said() {
    let mut game = Game::default();
    for mv in ["e2e4", "e7e5", "g1f3"] {
        game.play(mv).unwrap();
    }
    let (white, black) = (Color::White, Color::Black);
    let told = EntryKind::Told { host: false, heard: [true; 2] };
    let log = vec![
        entry(0, black, EntryKind::Said, Some(2), "Solid."),
        // The engine's voice took its time.
        entry(1, white, EntryKind::Said, Some(1), "The {centre}."),
        entry(2, black, told, None, "Your turn."),
        entry(3, white, told, Some(3), "Here I come."),
        // About a move that was taken back.
        entry(4, black, EntryKind::Said, Some(9), "Gone."),
    ];
    let table = table(game, log);
    let record = record(&table, None).unwrap();
    let said: Vec<_> = record.remarks.iter().map(|r| (r.ply, r.text.as_str())).collect();
    assert_eq!(said, [(2, "Solid."), (1, "The {centre}."), (2, "Your turn."), (3, "Here I come."), (3, "Gone.")]);
    assert_eq!((record.names, record.seats), (table.names(), Color::ALL.map(|c| table.seat(c).clone())));
}
