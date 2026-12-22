use super::kind::{MODELS, Mirror, Route, model};
use super::*;

fn kind(letter: char, name: &str) -> Kind {
    let (moves, captures) = model(name);
    Kind { letter, name: format!("My {name}"), look: 0, pictures: Default::default(), rule: Default::default(), value: None, moves, captures }
}

fn route(steps: &[(i8, i8)], jumps: bool) -> Route {
    Route { steps: steps.to_vec(), jumps }
}

fn drawn(moves: Vec<Route>, captures: Option<Vec<Route>>) -> Kind {
    Kind { letter: 'D', name: "Dragon".into(), look: 0, pictures: Default::default(), rule: Default::default(), value: None, moves, captures }
}

fn targets(g: &Game, from: Square) -> String {
    let mut all: Vec<_> = g.targets(from).iter().map(Square::to_string).collect();
    all.sort();
    all.join(" ")
}

/// Our board against cozy-chess, in every position of random games.
#[test]
fn agrees_with_cozy_chess() {
    let mut seed = 7_u64;
    let mut random = |below: usize| {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (seed >> 33) as usize % below
    };
    let starts = [
        "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1",
        "r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q1p/PPPBBPPP/R3K2R w KQkq - 0 1",
        "r3k2r/Pppp1ppp/1b3nbN/nP6/BBP1P3/q4N2/Pp1P2PP/R2Q1RK1 w kq - 0 1",
        "4k3/pppppppp/8/8/8/8/PPPPPPPP/4K3 w - - 0 1",
        "8/2p5/3p4/KP5r/1R3p1k/8/4P1P1/8 w - - 0 1",
    ];
    let mut seen = 0;
    for round in 0..100 {
        let fen = starts[round % starts.len()];
        let mut ours = Board::from_fen(fen, &[]).unwrap();
        let mut theirs = cozy_chess::Board::from_fen(fen, false).unwrap();
        for _ in 0..80 {
            assert_eq!(ours.to_string(), theirs.to_string());
            assert_eq!(Board::from_fen(&ours.to_string(), &[]).as_ref(), Ok(&ours));
            assert_eq!(ours.in_check(), !theirs.checkers().is_empty());
            let moves = ours.moves();
            let mut a: Vec<_> = moves.iter().map(|m| (m.to_string(), ours.san(*m, &moves))).collect();
            let mut b = Vec::new();
            theirs.generate_moves(|some| {
                b.extend(some.into_iter().map(|m| {
                    use cozy_chess::util::{display_san_move, display_uci_move};
                    (display_uci_move(&theirs, m).to_string(), display_san_move(&theirs, m).to_string())
                }));
                false
            });
            a.sort();
            b.sort();
            assert_eq!(a, b, "{ours}");
            if moves.is_empty() || ours.halfmove_clock() >= 100 {
                break;
            }
            let mv = moves[random(moves.len())];
            let same = cozy_chess::util::parse_uci_move(&theirs, &mv.to_string()).unwrap();
            ours.play(mv);
            theirs.play(same);
            seen += 1;
        }
    }
    assert!(seen > 4_000, "{seen}");
}

/// Drawn copies of the chess pieces have to do exactly what those do.
#[test]
fn drawn_copies_play_like_the_originals() {
    fn count(board: &Board, depth: u32) -> u64 {
        let moves = board.moves();
        // Pawns could also become the drawn pieces.
        let usual = moves.into_iter().filter(|m| !matches!(m.promotion, Some(Piece::Fairy(_))));
        if depth == 1 {
            return usual.count() as u64;
        }
        usual.map(|mv| {
            let mut next = board.clone();
            next.play(mv);
            count(&next, depth - 1)
        }).sum()
    }
    let kinds = [kind('A', "Knight"), kind('C', "Bishop"), kind('D', "Queen"), kind('E', "Rook")];
    for (fen, copies, depth, nodes) in [
        ("r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q1p/PPPBBPPP/R3K2R w KQkq - 0 1", "NABCQD", 3, 97_862),
        ("8/2p5/3p4/KP5r/1R3p1k/8/4P1P1/8 w - - 0 1", "RE", 4, 43_238),
        ("r3k2r/Pppp1ppp/1b3nbN/nP6/BBP1P3/q4N2/Pp1P2PP/R2Q1RK1 w kq - 0 1", "NABCQD", 3, 9_467),
    ] {
        let (pieces, rest) = fen.split_once(' ').unwrap();
        let copy = |c: char| {
            let at = copies.chars().step_by(2).position(|o| o == c.to_ascii_uppercase());
            let Some(new) = at.and_then(|n| copies.chars().nth(2 * n + 1)) else { return c };
            if c.is_ascii_uppercase() { new } else { new.to_ascii_lowercase() }
        };
        let fen = format!("{} {rest}", pieces.chars().map(copy).collect::<String>());
        let board = Board::from_fen(&fen, &kinds).unwrap();
        assert!(board.has_fairies() && board.to_string() == fen);
        assert_eq!(count(&board, depth), nodes, "{fen}");
    }
}

#[test]
fn estimates_give_the_usual_values() {
    let worth: Vec<_> = MODELS.iter().map(|name| kind('A', name).value()).collect();
    assert_eq!(worth[..4], [5, 3, 9, 3]);
    assert!(worth.iter().all(|v| (1..=20).contains(v)), "{worth:?}");
}

#[test]
fn routes_block_jump_and_mirror() {
    let fen = "4k3/8/8/3p4/3P4/3D4/8/4K3 w - - 0 1";
    let hook = &[(0, 1), (0, 2), (1, 2)][..];
    let around = &[(1, 0), (1, 1), (1, 2)][..];
    let g = |routes: Vec<Route>| Game::with_kinds(fen, &[drawn(routes, None)]).unwrap();
    assert_eq!(targets(&g(vec![route(hook, false)]), Square::D3), "", "a pawn is in the way");
    assert_eq!(targets(&g(vec![route(hook, true)]), Square::D3), "e5");
    // Another way to the same square is enough, and the arrow keeps to the first.
    let both = g(vec![route(hook, false), route(around, false)]);
    assert_eq!(targets(&both, Square::D3), "e5");
    assert_eq!(both.arrow(&[], Square::D3, Square::E5), Some(vec![(0, 2), (1, 2)]));
    assert_eq!(both.arrow(&[(Square::D3, Square::A1)], Square::A1, Square::B3), Some(vec![(0, 2), (1, 2)]));
    assert_eq!(both.arrow(&[], Square::D3, Square::A8), None);
    assert!(both.reaches(Color::White, &[], Square::D3, Square::E5) && !both.reaches(Color::White, &[], Square::D3, Square::E6));
    // For Black forward is down. Off the board is no way for a piece that doesn't jump.
    let black = Game::with_kinds("4k3/8/8/3d4/8/8/8/4K3 b - - 0 1", &[drawn(vec![route(around, false)], None)]).unwrap();
    assert_eq!(targets(&black, Square::D5), "e3");
    assert_eq!(black.arrow(&[], Square::D5, Square::E3), Some(vec![(1, 0), (1, -2)]));
    let edge = |jumps| {
        let kind = drawn(vec![route(&[(1, 0), (1, 1), (0, 1)], jumps)], None);
        targets(&Game::with_kinds("4k3/8/8/8/8/7D/8/4K3 w - - 0 1", &[kind]).unwrap(), Square::H3)
    };
    assert_eq!((edge(false), edge(true)), (String::new(), "h4".into()));
}

#[test]
fn captures_can_differ_from_moves() {
    let kind = drawn(vec![route(&[(0, 1)], false)], Some(vec![route(&[(2, 0)], false), route(&[(0, 3)], false)]));
    let mut g = Game::with_kinds("4k3/8/8/2p5/8/p1D5/8/4K3 w - - 0 1", std::slice::from_ref(&kind)).unwrap();
    assert_eq!(targets(&g, Square::C3), "c4", "nothing to take at e3 and c6, and the pawn at c5 is out of reach");
    g.play("Dc4").unwrap();
    assert_eq!((g.moves()[0].san.as_str(), g.moves()[0].uci.as_str()), ("Dc4", "c3c4"));
    let mut g = Game::with_kinds("4k3/8/2p5/8/8/2D1p3/8/K7 w - - 0 1", &[kind]).unwrap();
    assert_eq!(targets(&g, Square::C3), "c4 c6 e3");
    assert_eq!(g.arrow(&[], Square::C3, Square::E3), Some(vec![(2, 0)]));
    g.play("Dxe3").unwrap();
    assert_eq!((g.lead(Color::White), g.fen().as_str()), (g.board().value(Piece::Fairy(b'D')) - 1, "4k3/8/2p5/8/8/4D3/8/K7 b - - 0 1"));
}

#[test]
fn fairy_pieces_give_check_and_mate() {
    let kinds = [kind('A', "Amazon"), kind('C', "Camel")];
    let mut g = Game::with_kinds("7k/8/8/8/8/5A2/8/K7 w - - 0 1", &kinds).unwrap();
    g.play("Ah5").unwrap();
    assert!(g.in_check() && g.outcome().is_none());
    g.play("Kg8").unwrap();
    g.play("Af3").unwrap();
    g.play("Kh8").unwrap();
    // The knight's part of it covers g8 and h7.
    assert_eq!(g.play("Af6").unwrap().san, "Af6#");
    assert_eq!(g.outcome(), Some(Outcome::Checkmate { winner: Color::White }));
    // A pawn can become one, and it keeps its king out of danger.
    let mut g = Game::with_kinds("4k3/P7/8/8/8/8/7C/4K3 w - - 0 1", &kinds).unwrap();
    assert!(g.find("a8=A").is_err(), "it isn't in this game");
    assert_eq!(g.play("a7a8c").unwrap().san, "a8=C");
    let pinned = Game::with_kinds("4e3/8/8/8/8/8/4C3/K3K3 w - - 0 1", &[]);
    assert!(pinned.is_err());
    let g = Game::with_kinds("k3a3/8/8/8/8/8/4C3/4K3 w - - 0 1", &kinds).unwrap();
    assert_eq!(targets(&g, Square::E2), "");
    assert!(g.find("e2f5").unwrap_err().contains("leave White's king in check"));
    assert!(g.find("e2e4").unwrap_err().contains("the my camel on e2 can't reach e4"));
    // Not a dead position: nobody knows what it can do.
    assert_eq!(g.outcome(), None);
}

#[test]
fn games_with_fairy_pieces_replay_and_run_unchecked() {
    let kinds = [kind('A', "Archbishop")];
    let fen = "rabqkbar/pppppppp/8/8/8/8/PPPPPPPP/RABQKBAR w KQkq - 0 1";
    let mut g = Game::with_kinds(fen, &kinds).unwrap();
    for mv in ["Ac3", "e5", "Ad5", "Af6"] {
        g.play(mv).unwrap();
    }
    assert_eq!(g.play("Axc7").unwrap().captured, Some(Piece::Pawn));
    assert!(g.in_check());
    assert!(g.pgn("", "").contains(fen));
    assert!(g.play_unchecked("f6h4").unwrap().is_some());
    assert_eq!(g.outcome(), Some(Outcome::KingLost { winner: Color::White }));
    g.undo();
    assert_eq!(g.play_unchecked("Axc7"), Ok(None));
    assert!(g.play_unchecked("A@a4").unwrap().is_some_and(|why| why.contains("archbishop")));
    assert_eq!(g.moves().last().unwrap().shown, "Ai--a4");
    assert!(g.beyond(Skill::Chess).is_some() && g.unreviewable(Skill::Chess).is_some());
}

#[test]
fn engines_join_once_the_fairy_pieces_are_gone() {
    let mut g = Game::with_kinds("4k3/8/8/8/8/8/4a3/4K3 w - - 0 1", &[kind('A', "Pawn")]).unwrap();
    assert!(g.beyond(Skill::Chess).is_some());
    g.play("Kxe2").unwrap();
    assert_eq!(g.uci_position(Skill::Chess), "position fen 4k3/8/8/8/8/8/4K3/8 b - - 0 1");
    assert!(g.beyond(Skill::Chess).is_none() && g.unreviewable(Skill::Chess).is_some());
    g.play("Kd7").unwrap_err();
    let many = Game::from_fen("4k3/8/8/8/8/PPPPPPPP/PPPPPPPP/4K3 w - - 0 1").unwrap();
    assert!(many.beyond(Skill::Chess).is_some() && many.unreviewable(Skill::Chess).is_some());
    assert!(Game::default().beyond(Skill::Chess).is_none() && Game::default().unreviewable(Skill::Chess).is_none());
}

#[test]
fn looks_can_change_during_a_game_but_moves_cannot() {
    let mut old = drawn(vec![route(&[(0, 1), (1, 1)], false), route(&[(1, 0), (1, 1)], false)], None);
    let mut g = Game::with_kinds("4k3/8/8/8/8/3D4/8/4K3 w - - 0 1", &[old.clone()]).unwrap();
    old.moves.reverse();
    old.name = "Drake".into();
    g.restyle(&[old.clone()]);
    assert_eq!(g.arrow(&[], Square::D3, Square::E4), Some(vec![(1, 0), (1, 1)]));
    assert_eq!(g.board().name(Piece::Fairy(b'D')), "drake");
    old.moves.pop();
    old.name = "Other".into();
    g.restyle(&[old]);
    assert_eq!(g.board().name(Piece::Fairy(b'D')), "drake");
}

#[test]
fn bad_positions_say_what_is_wrong() {
    for (fen, why) in [
        ("8/8/8/8/8/8/8/4K3 w - - 0 1", "Black needs exactly one king"),
        ("4k3/8/8/8/8/8/8/3KK3 w - - 0 1", "White needs exactly one king"),
        ("P3k3/8/8/8/8/8/8/4K3 w - - 0 1", "pawn"),
        ("4k3/8/8/8/8/8/8/4K2D w - - 0 1", "letter D"),
        ("4k3/4R3/8/8/8/8/8/4K3 w - - 0 1", "Black is in check"),
        ("4k3/8/8/8/8/8/8/4K3 w K - 0 1", "Castling"),
        ("4k3/8/8/8/8/8/8/4K3 w - e6 0 1", "passed e6"),
        ("4k3/8/8 w - - 0 1", "eight rows"),
        ("4k4/8/8/8/8/8/8/4K3 w - - 0 1", "Row 8"),
        ("", "eight rows"),
    ] {
        let error = Game::from_fen(fen).unwrap_err();
        assert!(error.contains(why), "{fen}: {error}");
    }
    assert!(Game::from_fen("4k3/8/8/8/8/8/8/R3K3").is_ok());
}

#[test]
fn mirrors_turn_a_route() {
    let hook = route(&[(0, 1), (0, 2), (1, 2)], true);
    assert_eq!(Mirror::ALL.map(|m| m.of(&hook).len()), [1, 2, 4, 8]);
    assert_eq!(Mirror::ALL.map(|m| m.of(&Route::straight((0, 3))).len()), [1, 1, 4, 4]);
    assert_eq!(route(&[(1, 1), (2, 2), (3, 2), (4, 2), (3, 2)], false).corners(), [(2, 2), (4, 2), (3, 2)]);
    assert_eq!(Route::straight((3, 6)).steps, [(3, 6)]);
}

/// Both the piece's letter and a file can be A to H.
#[test]
fn letters_that_are_files_are_told_apart() {
    let kinds = [kind('A', "Rook")];
    let mut g = Game::with_kinds("4k3/8/2A5/8/8/8/8/N1A3K1 w - - 0 1", &kinds).unwrap();
    // Two of them on one file: the rank says which. A knight on a1 could go there as well.
    let up = g.legal().iter().find(|l| l.uci == "c1c2").unwrap().san.clone();
    assert_eq!(up, "A1c2");
    for l in g.legal() {
        assert_eq!(g.find(&l.san).as_ref(), Ok(l), "{}", l.san);
        assert_eq!(g.find(&l.uci).as_ref(), Ok(l), "{}", l.uci);
    }
    assert_eq!(g.find("a1c2").unwrap().san, "Nc2");
    assert_eq!(g.find("A1C2").unwrap().san, "Nc2", "a square in capitals");
    // The same when the rules don't count.
    let mut loose = g.clone();
    loose.play_unchecked("A1d5").unwrap();
    assert_eq!(loose.moves()[0].shown, "Aic1d5");
    g.play_unchecked("a1d5").unwrap();
    assert_eq!(g.moves()[0].shown, "Nia1d5");
}

#[test]
fn illegal_fairy_moves_can_be_played() {
    let bent = drawn(vec![route(&[(0, 1), (1, 1)], false)], Some(vec![route(&[(0, 2)], false)]));
    let kinds = [kind('A', "Knook"), bent];
    let fen = "4k3/3p4/8/8/8/P7/2P5/A2DK3 w - - 0 1";
    for (text, san, shown, fen) in [
        ("Ab7", "Ab7", "Aia1b7", "4k3/1A1p4/8/8/8/P7/2P5/3DK3 b - - 1 1"),
        ("a1a8", "Aa8", "Aia1a8", "A3k3/3p4/8/8/8/P7/2P5/3DK3 b - - 1 1"),
        ("Aa1xd7", "Axd7", "Aixa1d7", "KINGLOST"),
        ("d1d7", "Dxd7", "Dixd1d7", "4k3/3D4/8/8/8/P7/2P5/A3K3 b - - 0 1"),
        ("Dxc2", "Dxc2", "Did1c2 ic2--", "4k3/3p4/8/8/8/P7/2D5/A3K3 b - - 0 1"),
        ("Dh8", "Dh8", "Did1h8", "4k2D/3p4/8/8/8/P7/2P5/A3K3 b - - 1 1"),
        ("D@h4", "Dh4", "Di--h4", "4k3/3p4/8/8/7D/P7/2P5/A2DK3 b - - 0 1"),
        ("Af4h4", "Ah4", "Ai--h4", "4k3/3p4/8/8/7A/P7/2P5/A2DK3 b - - 0 1"),
        ("a3b8d", "a3b8=D", "ia3b8=D", "1D2k3/3p4/8/8/8/8/2P5/A2DK3 b - - 0 1"),
        ("c2h8=A", "ch8=A", "ic2h8=A", ""),
        ("e8d8", "Ke8d8", "Kie8d8", "3k4/3p4/8/8/8/P7/2P5/A2DK3 b - - 1 1"),
    ] {
        let mut g = Game::with_kinds("4k3/3p4/8/8/8/P7/2P5/A2DK3 w - - 0 1", &kinds).unwrap();
        assert!(g.play_unchecked(text).unwrap().is_some(), "{text} was legal");
        let m = g.moves()[0].clone();
        if text != "c2h8=A" {
            assert_eq!(m.san, san, "{text}");
        }
        assert_eq!(m.shown, shown, "{text}");
        assert!(!m.legal && g.pgn("", "").contains("{illegal: "));
        if fen.contains('/') {
            assert_eq!(g.fen(), fen, "{text}");
        }
        // It is saved in this spelling, and taken back cleanly.
        let mut again = Game::with_kinds("4k3/3p4/8/8/8/P7/2P5/A2DK3 w - - 0 1", &kinds).unwrap();
        again.play_unchecked(&m.uci).unwrap();
        assert_eq!(again.fen(), g.fen(), "{}", m.uci);
        assert!(g.undo());
        assert_eq!(g.fen(), "4k3/3p4/8/8/8/P7/2P5/A2DK3 w - - 0 1");
    }
    // Taking the king, and leaving one's own to a fairy piece, end the game.
    let start = |fen: &str| Game::with_kinds(fen, &kinds).unwrap();
    let mut g = start(fen);
    g.play_unchecked("Axe8").unwrap();
    assert_eq!(g.outcome(), Some(Outcome::KingLost { winner: Color::White }));
    let mut g = start("4k3/8/8/8/8/2a5/8/6K1 w - - 0 1");
    g.play_unchecked("Kb1").unwrap();
    assert_eq!(g.outcome(), Some(Outcome::KingLost { winner: Color::Black }));
    // A piece that isn't in this game can't appear, and two that fit need a square.
    let mut g = start("4k3/8/8/8/8/8/8/A3K2A w - - 0 1");
    for text in ["C@d4", "Cd4", "Dd4", "Ad6", "A@a9"] {
        assert!(g.play_unchecked(text).is_err(), "{text}");
    }
}

#[test]
fn refusals_explain_fairy_moves() {
    let odd = drawn(vec![route(&[(0, 1), (1, 1)], false)], Some(vec![route(&[(0, 2)], false), route(&[(0, 1), (0, 3)], false)]));
    let g = Game::with_kinds("4k3/8/4n3/3n4/8/3D4/8/4K3 w - - 0 1", std::slice::from_ref(&odd)).unwrap();
    let why = |g: &Game, text: &str, part: &str| {
        let error = g.find(text).unwrap_err();
        assert!(error.contains(part), "{text}: {error}");
    };
    why(&g, "d3d6", "only to capture, and it is empty");
    why(&g, "d3h7", "can't reach h7. It moves to (1,1) by way of (0,1)");
    let blocked = Game::with_kinds("4k3/8/8/8/3nn3/3D4/8/4K3 w - - 0 1", std::slice::from_ref(&odd)).unwrap();
    why(&blocked, "d3e4", "can move to e4, but not capture there");
    let blocked = Game::with_kinds("4k3/8/8/8/3n4/3D4/8/4K3 w - - 0 1", &[odd]).unwrap();
    why(&blocked, "d3e4", "a piece in the way on d4");
}

/// C is a checker, W a crowned one.
fn checkers_game(fen: &str) -> Game {
    let [mut man, mut crowned] = kind::checkers();
    crowned.letter = 'W';
    man.rule = Rule::Checker { crown: Some('W') };
    Game::with_kinds(fen, &[man, crowned]).unwrap()
}

fn list(g: &Game, from: Square) -> String {
    let mut all: Vec<_> = g.legal().iter().filter(|l| l.mv.from == from).map(|l| l.san.clone()).collect();
    all.sort();
    all.join(" ")
}

#[test]
fn checkers_jump_as_long_as_they_can() {
    let g = checkers_game("7k/8/3p1n2/8/3r4/2C5/8/K7 w - - 0 1");
    // To e5 over the rook, then left or right; b4 is a quiet step, d4 is occupied.
    assert_eq!(list(&g, Square::C3), "Cb4 Cxe5xc7 Cxe5xg7");
    let mut a = g.clone();
    let m = a.play("c3e5g7").unwrap().clone();
    assert_eq!((m.uci.as_str(), m.from, m.to, m.captured, m.more.as_slice()), ("c3e5g7", Square::C3, Square::G7, Some(Piece::Rook), &[Piece::Knight][..]));
    assert_eq!(a.fen(), "7k/6C1/3p4/8/8/8/8/K7 b - - 0 1");
    assert_eq!(a.taken(Color::White), [Piece::Rook, Piece::Knight]);
    assert!(crate::prompt::describe(&a).contains("taking a rook and a knight"));
    assert!(a.undo() && a.fen() == g.fen());
    // Other spellings of it, and half of it.
    for text in ["c3g7", "Cxe5xg7", "Ce5g7", "Cxg7"] {
        assert_eq!(g.find(text).unwrap().uci, "c3e5g7", "{text}");
    }
    assert!(g.find("c3e5").unwrap_err().contains("goes on jumping"));
    assert_eq!(g.arrow(&[], Square::C3, Square::C7), Some(vec![(2, 2), (0, 4)]));
    assert!(g.reaches(Color::White, &[], Square::C3, Square::G7) && !g.reaches(Color::White, &[], Square::C3, Square::B2));
}

#[test]
fn checkers_are_crowned_and_then_go_back() {
    // Landing on the last row ends the move, although a crowned one could go on.
    let mut g = checkers_game("8/1p1p4/C7/8/8/8/8/K6k w - - 0 1");
    let m = g.play("Cxc8").unwrap().clone();
    assert_eq!((m.special, m.more.len()), (Special::Promotion(Piece::Fairy(b'W')), 0));
    assert_eq!(g.fen(), "2W5/3p4/8/8/8/8/8/K6k b - - 0 1");
    g.play("Kg1").unwrap();
    assert_eq!(list(&g, Square::C8), "Wb7 Wxe6");
    // Black's go down the board.
    let g = checkers_game("k7/8/8/2c5/3P4/8/8/K7 b - - 0 1");
    assert_eq!(list(&g, Square::C5), "Cb4 Cxe3");
    // A pawn becomes the crowned one only.
    let g = checkers_game("8/P7/8/8/8/2C5/8/K6k w - - 0 1");
    assert!(g.find("a8=W").is_ok() && g.find("a8=C").is_err());
}

#[test]
fn checkers_give_check_by_jumping() {
    // The square behind the king is free, or it isn't.
    assert!(checkers_game("8/8/8/4k3/3C4/8/8/K7 b - - 0 1").in_check());
    assert!(!checkers_game("8/8/5p2/4k3/3C4/8/8/K7 b - - 0 1").in_check());
    // At the end of a chain too, and the king may not step into one.
    assert!(checkers_game("8/8/5k2/8/3p4/2C5/8/K7 b - - 0 1").in_check());
    let g = checkers_game("8/8/8/3k4/8/3C4/8/K7 b - - 0 1");
    assert!(g.find("d5c4").unwrap_err().contains("attacked"));
    assert!(g.find("d5d4").is_ok());
    // A man that is pinned.
    let g = checkers_game("4r2k/8/8/8/4C3/8/8/4K3 w - - 0 1");
    assert_eq!(list(&g, Square::E4), "");
}

#[test]
fn illegal_checker_moves() {
    for (fen, text, shown, after) in [
        // Backward over a piece, two jumps of which the second is over nothing, and far away.
        ("7k/8/8/8/3C4/2p5/8/K7 w - - 0 1", "d4b2", "Cixd4b2", "7k/8/8/8/8/8/1C6/K7 b - - 0 1"),
        ("7k/8/8/8/3p4/2C5/8/K7 w - - 0 1", "Cxe5xg7", "Cixc3e5g7", "7k/6C1/8/8/8/8/8/K7 b - - 0 1"),
        ("7k/8/8/8/3P4/2C5/8/K7 w - - 0 1", "Ce5", "Cic3e5", "7k/8/8/4C3/3P4/8/8/K7 b - - 1 1"),
        ("7k/8/8/8/3P4/2C5/8/K7 w - - 0 1", "Cb8", "Cic3b8", "1W5k/8/8/8/3P4/8/8/K7 b - - 1 1"),
        ("7k/8/8/8/3n4/2C5/8/K7 w - - 0 1", "Cxd4", "Cixc3d4", "7k/8/8/8/3C4/8/8/K7 b - - 0 1"),
        ("7k/8/8/8/3n4/2C5/8/K7 w - - 0 1", "C@h2", "Ci--h2", "7k/8/8/8/3n4/2C5/7C/K7 b - - 0 1"),
    ] {
        let mut g = checkers_game(fen);
        assert!(g.play_unchecked(text).unwrap().is_some(), "{text}");
        assert_eq!((g.moves()[0].shown.as_str(), g.fen().as_str()), (shown, after), "{text}");
        let mut again = checkers_game(fen);
        again.play_unchecked(&g.moves()[0].uci.clone()).unwrap();
        assert_eq!(again.fen(), g.fen(), "{text}");
    }
    let mut g = checkers_game("8/8/8/8/3k4/2C5/8/K7 b - - 0 1");
    g.play_unchecked("Kd4d8").unwrap();
    let mut g = checkers_game("8/8/8/3k4/8/2C5/8/K7 b - - 0 1");
    g.play_unchecked("Kd4").unwrap();
    assert_eq!(g.outcome(), Some(Outcome::KingLost { winner: Color::White }));
}
