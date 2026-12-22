use super::*;

fn game(fen: &str) -> Game {
    Game::from_fen(fen).unwrap()
}

fn played(moves: &str) -> Game {
    let mut g = Game::default();
    for m in moves.split_whitespace() {
        g.play(m).unwrap_or_else(|e| panic!("{m}: {e}"));
    }
    g
}

fn has(g: &Game, uci: &str) -> bool {
    g.legal().iter().any(|l| l.uci == uci)
}

fn refused(g: &Game, text: &str, why: &str) {
    let error = g.find(text).unwrap_err();
    assert!(error.contains(why), "{text}: {error}");
}

/// Counts through `Game::play` itself (UCI out, UCI back in), not through the library's own loop.
fn perft(g: &mut Game, depth: u32) -> u64 {
    if depth == 0 {
        return 1;
    }
    let moves: Vec<String> = g.legal().iter().map(|l| l.uci.clone()).collect();
    let mut nodes = 0;
    for m in moves {
        // Perft ignores draws, which `play` refuses to go past.
        if g.play(&m).is_ok() {
            nodes += perft(g, depth - 1);
            g.undo();
        }
    }
    nodes
}

/// Published counts: https://www.chessprogramming.org/Perft_Results
#[test]
fn perft_start() {
    assert_eq!(perft(&mut Game::default(), 3), 8_902);
}

#[test]
fn perft_kiwipete_castling_and_pins() {
    let mut g = game("r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q1p/PPPBBPPP/R3K2R w KQkq - 0 1");
    assert_eq!(perft(&mut g, 3), 97_862);
}

#[test]
fn perft_en_passant_pins() {
    assert_eq!(perft(&mut game("8/2p5/3p4/KP5r/1R3p1k/8/4P1P1/8 w - - 0 1"), 4), 43_238);
}

#[test]
fn perft_promotions() {
    let mut g = game("r3k2r/Pppp1ppp/1b3nbN/nP6/BBP1P3/q4N2/Pp1P2PP/R2Q1RK1 w kq - 0 1");
    assert_eq!(perft(&mut g, 3), 9_467);
}

#[test]
fn both_spellings_agree_for_every_move() {
    for fen in [
        "r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q1p/PPPBBPPP/R3K2R w KQkq - 0 1",
        "rnbq1k1r/pp1Pbppp/2p5/8/2B5/8/PPP1NnPP/RNBQK2R w KQ - 1 8",
        "4k3/8/8/2QQ4/2Q5/8/8/4K3 w - - 0 1",
    ] {
        let g = game(fen);
        for l in g.legal() {
            assert_eq!(g.find(&l.uci).as_ref(), Ok(l));
            assert_eq!(g.find(&l.san).as_ref(), Ok(l), "{}", l.san);
        }
    }
}

#[test]
fn castling_moves_both_pieces() {
    let start = game("r3k2r/8/8/8/8/8/8/R3K2R w KQkq - 0 1");
    for (text, special, king, rook) in [
        ("e1g1", Special::CastleShort, "g1", "f1"),
        ("O-O", Special::CastleShort, "g1", "f1"),
        ("0-0", Special::CastleShort, "g1", "f1"),
        ("e1c1", Special::CastleLong, "c1", "d1"),
        ("o-o-o", Special::CastleLong, "c1", "d1"),
    ] {
        let mut g = start.clone();
        let m = g.play(text).unwrap().clone();
        assert_eq!((m.special, m.captured, m.to.to_string().as_str()), (special, None, king), "{text}");
        assert_eq!(g.board().piece_on(king.parse().unwrap()), Some(Piece::King));
        assert_eq!(g.board().piece_on(rook.parse().unwrap()), Some(Piece::Rook));
        // Black's rights survive White's castling.
        assert!(g.fen().contains(" b kq "), "{}", g.fen());
    }
    // The library's internal king-takes-rook spelling is not a chess move.
    assert!(start.find("e1h1").is_err());
}

#[test]
fn castling_rules() {
    refused(&Game::default(), "e1g1", "in the way on f1, g1");
    refused(&game("4k3/8/8/8/8/8/4r3/R3K2R w KQ - 0 1"), "O-O", "while in check");
    refused(&game("4kr2/8/8/8/8/8/8/R3K2R w KQ - 0 1"), "O-O", "f1, which is attacked");
    refused(&game("4k1r1/8/8/8/8/8/8/R3K2R w KQ - 0 1"), "e1g1", "g1, which is attacked");
    // An attacked b1 or rook doesn't stop queenside castling.
    assert!(has(&game("1r2k3/8/8/8/8/8/8/R3K2R w KQ - 0 1"), "e1c1"));
    assert!(has(&game("r3k3/8/8/8/8/8/8/R3K2R w KQ - 0 1"), "e1c1"));

    // Moving the king and coming back loses the right for good.
    let g = played("e2e4 e7e5 g1f3 g8f6 f1e2 f8e7 e1f1 a7a6 f1e1 a6a5");
    refused(&g, "e1g1", "right is gone");
    // So does losing the rook, even with another rook on its square later.
    let mut g = game("4k3/8/8/8/8/6n1/8/R3K2R b KQ - 0 1");
    g.play("g3h1").unwrap();
    assert!(g.fen().contains(" w Q "), "{}", g.fen());
}

#[test]
fn en_passant() {
    let mut g = played("e2e4 a7a6 e4e5 d7d5");
    assert_eq!(en_passant_square(&g), Some(Square::D6));
    let m = g.play("exd6").unwrap().clone();
    assert_eq!((m.special, m.captured), (Special::EnPassant(Square::D5), Some(Piece::Pawn)));
    assert_eq!(g.board().piece_on(Square::D5), None);
    assert!(g.undo());
    assert_eq!(g.board().piece_on(Square::D5), Some(Piece::Pawn));

    // One move later the chance is gone.
    for m in ["h2h3", "h7h6"] {
        g.play(m).unwrap();
    }
    refused(&g, "e5d6", "right after");
    // A single step never allows it.
    assert_eq!(en_passant_square(&played("e2e4 d7d6 e4e5 a7a6 a2a3 d6d5")), None);
    // Both pawns would leave the king's rank open to the rook.
    let g = game("4k3/8/8/K2pP2r/8/8/8/8 w - d6 0 1");
    assert_eq!(en_passant_square(&g), None);
    refused(&g, "e5d6", "leave White's king in check");
}

#[test]
fn promotion_needs_a_piece() {
    let g = game("3r3k/4P3/8/8/8/8/8/4K3 w - - 0 1");
    refused(&g, "e7e8", "promotion piece");
    for (text, piece) in [("e7e8n", Piece::Knight), ("exd8=Q", Piece::Queen), ("e8=R", Piece::Rook), ("e7d8b", Piece::Bishop)] {
        let mut g = g.clone();
        assert_eq!(g.play(text).unwrap().special, Special::Promotion(piece));
    }
    refused(&Game::default(), "e2e4q", "isn't a promotion");
}

#[test]
fn refusals_name_the_rule() {
    let g = Game::default();
    refused(&g, "e3e4", "no piece on e3");
    refused(&g, "e7e5", "belongs to Black");
    refused(&g, "a1a3", "can't reach");
    refused(&g, "d1d2", "own piece");
    refused(&g, "żółw", "doesn't name");
    refused(&g, "", "doesn't name");
    refused(&game("4k3/8/8/8/8/8/4r3/K6R w - - 0 1"), "a1a2", "attacked");
    refused(&game("4r1k1/8/8/8/8/8/4N3/4K3 w - - 0 1"), "e2c3", "leave White's king in check");
    refused(&game("4r1k1/8/8/8/8/8/8/N3K3 w - - 0 1"), "a1b3", "doesn't stop it");
    // Two knights reach d2: SAN has to say which.
    refused(&game("4k3/8/8/8/8/1N3N2/8/4K3 w - - 0 1"), "Nd2", "exactly one");
}

#[test]
fn a_refused_move_changes_nothing() {
    let mut g = played("e2e4");
    let before = g.fen();
    assert!(g.play("e7e4").is_err());
    assert_eq!((g.fen(), g.moves().len()), (before, 1));
}

#[test]
fn endings() {
    let mate = played("f2f3 e7e5 g2g4 d8h4");
    assert_eq!(mate.outcome(), Some(Outcome::Checkmate { winner: Color::Black }));
    assert!(mate.clone().play("a2a3").is_err());
    assert_eq!(mate.movetext(), "1. f3 e5 2. g4 Qh4#");
    assert_eq!(game("7k/5Q2/6K1/8/8/8/8/8 b - - 0 1").outcome(), Some(Outcome::Stalemate));

    let twice = "g1f3 g8f6 f3g1 f6g8 ";
    assert_eq!(played(twice).outcome(), None);
    assert_eq!(played(&twice.repeat(2)).outcome(), Some(Outcome::Threefold));

    let mut g = game("4k3/8/8/8/8/8/8/R3K3 w - - 99 80");
    g.play("a1a2").unwrap();
    assert_eq!(g.outcome(), Some(Outcome::FiftyMoves));
    // Mate on the hundredth half-move still wins.
    let mut g = game("6k1/5ppp/8/8/8/8/8/R3K3 w - - 99 80");
    g.play("a1a8").unwrap();
    assert_eq!(g.outcome(), Some(Outcome::Checkmate { winner: Color::White }));

    for (fen, dead) in [
        ("4k3/8/8/8/8/8/8/4K3", true),
        ("4k3/8/8/8/8/8/8/4KN2", true),
        ("2b1k3/8/8/8/8/8/8/4KB2", true),
        ("4kb2/8/8/8/8/8/8/4KB2", false),
        ("4k3/8/8/8/8/8/8/3NKN2", false),
        ("4k3/8/8/8/8/8/P7/4K3", false),
    ] {
        assert_eq!(game(&format!("{fen} w - - 0 1")).outcome().is_some(), dead, "{fen}");
    }
}

/// A position doesn't repeat while its castling rights or a usable en passant differ.
#[test]
fn repetition_counts_rights() {
    // The first time round, White could still castle; after Ke1-e2-e1 it can't.
    let g = played("e2e4 e7e5 e1e2 e8e7 e2e1 e7e8 e1e2 e8e7 e2e1 e7e8");
    assert_eq!(g.repetitions(), 2);
    assert_eq!(g.outcome(), None);
}

#[test]
fn engine_position_and_pgn() {
    let g = played("e2e4 e7e5 g1f3 b8c6 f1c4 f8c5 O-O");
    assert_eq!(g.uci_position(Skill::Chess), "position startpos moves e2e4 e7e5 g1f3 b8c6 f1c4 f8c5 e1g1");
    let mut g = game("4k3/8/8/8/8/8/P7/4K3 b - - 0 12");
    g.play("Kd8").unwrap();
    g.play("a4").unwrap();
    assert_eq!(g.movetext(), "12... Kd8 13. a4");
    assert!(g.pgn("a \"b\"", "c").contains("[White \"a \\\"b\\\"\"]"));
    assert!(g.pgn("a", "c").contains("[SetUp \"1\"]"));
}

#[test]
fn material() {
    let mut g = played("e2e4 d7d5 e4d5 d8d5 b1c3 d5a2 a1a2");
    assert_eq!(g.taken(Color::White), [Piece::Queen, Piece::Pawn]);
    assert_eq!(g.taken(Color::Black), [Piece::Pawn, Piece::Pawn]);
    assert_eq!((g.lead(Color::White), g.lead(Color::Black)), (8, -8));
    g.undo();
    assert_eq!((g.taken(Color::White).len(), g.lead(Color::Black)), (1, 1));

    // En passant takes a pawn, castling takes nothing, a promotion adds points.
    assert_eq!(played("e2e4 a7a6 e4e5 d7d5 e5d6").taken(Color::White), [Piece::Pawn]);
    let mut g = game("8/k3P3/8/8/8/8/8/4K2R w K - 0 1");
    g.play("O-O").unwrap();
    assert_eq!((g.taken(Color::White).len(), g.lead(Color::White)), (0, 6));
    g.play("Ka6").unwrap();
    g.play("e8=Q").unwrap();
    assert_eq!(g.lead(Color::White), 14);
}

fn forced(fen: &str, text: &str) -> Game {
    let mut g = game(fen);
    let why = g.play_unchecked(text).unwrap_or_else(|e| panic!("{text}: {e}"));
    assert!(why.is_some(), "{text} was legal");
    g
}

#[test]
fn illegal_moves_can_be_played() {
    let start = Game::default().fen();
    for (text, san, fen) in [
        ("d1f7", "Qxf7", "rnbqkbnr/pppppQpp/8/8/8/8/PPPPPPPP/RNB1KBNR b KQkq - 0 1"),
        ("Qh5", "Qh5", "rnbqkbnr/pppppppp/8/7Q/8/8/PPPPPPPP/RNB1KBNR b KQkq - 1 1"),
        ("Rh1-h4", "Rhh4", "rnbqkbnr/pppppppp/8/8/7R/8/PPPPPPPP/RNBQKBN1 b Qkq - 1 1"),
        ("e2e5", "e5", "rnbqkbnr/pppppppp/8/4P3/8/8/PPPP1PPP/RNBQKBNR b KQkq - 0 1"),
        // Someone else's piece, and one's own as a victim.
        ("d8d3", "Qd8d3", "rnb1kbnr/pppppppp/8/8/8/3q4/PPPPPPPP/RNBQKBNR b KQkq - 1 1"),
        ("a1a2", "Raxa2", "rnbqkbnr/pppppppp/8/8/8/8/RPPPPPPP/1NBQKBNR b Kkq - 0 1"),
        ("O-O", "O-O", "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQ1RK1 b kq - 0 1"),
    ] {
        let g = forced(&start, text);
        assert_eq!((g.moves()[0].san.as_str(), g.fen().as_str()), (san, fen), "{text}");
        assert!(!g.moves()[0].legal);
        assert_eq!(g.uci_position(Skill::Chess), format!("position fen {fen}"));
    }
    assert_eq!(forced("k7/8/8/P7/8/8/8/7K w - - 0 1", "a5b8").fen(), "kQ6/8/8/8/8/8/8/7K b - - 0 1");

    // Legal moves keep to the rules, and play goes on after an illegal one.
    let mut g = Game::default();
    assert_eq!(g.play_unchecked("e4"), Ok(None));
    g.play_unchecked("a7a4").unwrap();
    g.play("d4").unwrap();
    assert_eq!(g.movetext(), "1. e4 a4 2. d4");
    assert!(g.pgn("", "").contains("1. e4 ia7a4 {illegal: a7a4} 2. d4"));
    assert!(g.uci_position(Skill::Chess).ends_with(" 2 moves d2d4"), "{}", g.uci_position(Skill::Chess));
    assert_eq!(g.replay().iter().map(Game::fen).collect::<Vec<_>>().last(), Some(&g.fen()));
    for _ in 0..3 {
        assert!(g.undo());
    }
    assert_eq!(g.fen(), start);
}

#[test]
fn a_lost_king_ends_the_game() {
    let start = Game::default().fen();
    let mated = "rnb1kbnr/pppp1ppp/8/4p3/7q/5P2/PPPPP1PP/RNBQKBNR w KQkq - 1 3";
    for (fen, text, winner) in [
        (start.as_str(), "d1e8", Color::White),
        (start.as_str(), "d1e1", Color::Black),
        (mated, "a2a3", Color::Black),
        ("4k3/8/8/8/8/8/P7/4K3 w - - 0 1", "e1e7", Color::Black),
    ] {
        let mut g = forced(fen, text);
        assert_eq!(g.outcome(), Some(Outcome::KingLost { winner }), "{text}");
        assert_eq!(g.replay().last().unwrap().outcome(), g.outcome());
        assert!(g.play_unchecked("a7a6").is_err());
        assert!(g.undo());
        assert_eq!((g.outcome(), g.moves().len()), (None, 0));
    }
}

#[test]
fn nonsense_is_still_refused() {
    let mut g = Game::default();
    // Which knight? What? From nowhere, to nowhere, and a pawn that can't exist.
    for text in ["Ne5", "hello", "", "żółw", "e4e5", "e2e2", "e2e1", "e9", "Q", "4", "Qd1f9"] {
        assert!(g.play_unchecked(text).is_err(), "{text}");
    }
    assert!(g.moves().is_empty());
}

#[test]
fn arrows_follow_the_pieces() {
    use cozy_chess::Square::*;
    let g = Game::default();
    let white = |before: &[_], from, to| g.reaches(Color::White, before, from, to);
    assert!(white(&[], G1, F3) && white(&[], F1, B5) && white(&[], E2, E4) && white(&[], D1, H5));
    assert!(!white(&[], G1, G3) && !white(&[], E2, E5) && !white(&[], E4, E5) && !white(&[], E7, E5));
    // A plan in two steps.
    assert!(white(&[(G1, F3)], F3, E5) && !white(&[(G1, F3)], F3, F5) && !white(&[], F3, E5));
}

#[test]
fn illegal_moves_have_their_own_notation() {
    let start = Game::default().fen();
    let lone = "4k3/8/8/8/3n4/8/P7/K3N3 w - - 0 1";
    for (fen, text, san, shown) in [
        (lone, "a1a3", "Ka3", "Kia1a3"),
        (&start, "d1f7", "Qxf7", "Qixd1f7"),
        (&start, "e2e5", "e5", "ie2e5"),
        // Pieces that nobody had.
        (lone, "Qb1", "Qb1", "Qi--b1"),
        (lone, "Rd4", "Rxd4", "Rix--d4"),
        (lone, "Qh5b1", "Qb1", "Qi--b1"),
        (lone, "Q@b1", "Qb1", "Qi--b1"),
        (lone, "P@b3", "b3", "i--b3"),
        // Agents get the starting square, or a part of it, only where an ordinary move would need it.
        (&start, "b1e5", "Nbe5", "Nib1e5"),
        ("4k3/8/8/8/8/N7/8/N3K3 w - - 0 1", "a1h8", "N1h8", "Nia1h8"),
        ("4k3/8/8/8/8/N7/8/N1N1K3 w - - 0 1", "a1h8", "Na1h8", "Nia1h8"),
        (&start, "e2d7", "exd7", "ixe2d7"),
        ("4k3/8/8/8/8/P7/P7/4K3 w - - 0 1", "a2a5", "a2a5", "ia2a5"),
        // One's own piece is lost, and castling moves two.
        (&start, "a1a2", "Raxa2", "Ria1a2 ia2--"),
        (&start, "O-O", "O-O", "Kie1g1 Rih1f1 Bif1-- Nig1--"),
        ("4kr2/8/8/8/8/8/8/4K2R w K - 0 1", "e1g1", "O-O", "Kie1g1 Rih1f1"),
        ("k7/8/8/P7/8/8/8/7K w - - 0 1", "a5b8", "a5b8=Q", "ia5b8=Q"),
    ] {
        let g = forced(fen, text);
        let m = &g.moves()[0];
        assert_eq!((m.san.as_str(), m.shown.as_str()), (san, shown), "{text}");
        // A saved game is played again from this spelling.
        assert_eq!(forced(fen, &m.uci).fen(), g.fen(), "{}", m.uci);
        assert_eq!(m.new, shown.contains("i--") || shown.contains("ix--"));
    }
    assert_eq!(forced(lone, "Qb1").fen(), "4k3/8/8/8/3n4/8/P7/KQ2N3 b - - 0 1");
    // Sixteen pieces a side is the most there can be.
    assert!(Game::default().play_unchecked("Q@h5").is_err());
    let mut g = Game::from_fen(lone).unwrap();
    // No second king, no pawn on the last rank, and an unnamed piece can't appear.
    for text in ["K@d1", "P@d8", "h5b1", "Q@z9", "@a1"] {
        assert!(g.play_unchecked(text).is_err(), "{text}");
    }
    g.play("Nf3").unwrap();
    assert_eq!(g.moves()[0].shown, "Nf3");
}

#[test]
fn tells_where_a_piece_can_go() {
    let to = |fen: &str, from: Square| {
        let mut all: Vec<_> = game(fen).targets(from).iter().map(Square::to_string).collect();
        all.sort();
        all.join(" ")
    };
    let castle = "r3k2r/8/8/8/8/8/8/4K3 w kq - 0 1";
    assert_eq!(to(castle, Square::E1), "d1 d2 e2 f1 f2");
    // Black isn't to move; castling ends on the king's square.
    assert_eq!(to(castle, Square::E8), "c8 d7 d8 e7 f7 f8 g8");
    assert_eq!(to(castle, Square::E4), "");
    // White is in check, so Black can't have another move.
    assert_eq!(to("4k3/8/8/8/8/8/4r3/4K3 w - - 0 1", Square::E8), "");
}
