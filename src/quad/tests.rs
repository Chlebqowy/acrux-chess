use super::*;
use std::collections::HashSet;

fn square(text: &str) -> Square {
    text.parse().unwrap()
}

/// `RKh1` is Red's king on h1.
pub(super) fn position(turn: Side, men: &str) -> Position {
    let mut position = Position::empty(turn);
    for man in men.split_whitespace() {
        let side = Side::ALL.into_iter().find(|s| s.name().starts_with(&man[..1])).unwrap();
        let piece = Piece::from_letter(man.as_bytes()[1] as char).unwrap();
        position.put(square(&man[2..]), side, piece);
    }
    // Whoever has no king isn't there.
    position.alive = Side::ALL.map(|s| position.king(s).is_some());
    position
}

fn play(game: &mut Game, moves: &str) {
    for mv in moves.split_whitespace() {
        game.play(mv).unwrap_or_else(|why| panic!("{why}"));
    }
}

#[test]
fn the_board_has_160_squares_and_reads_its_own_names() {
    assert_eq!(Square::all().count(), 160);
    for s in Square::all() {
        assert_eq!(s.to_string().parse(), Ok(s));
        for side in Side::ALL {
            let (file, rank) = side.sees(s);
            assert_eq!(side.at(file, rank), Some(s));
        }
    }
    for wrong in ["a1", "c3", "n14", "l12", "o5", "d0", "d15", "d", "", "é4"] {
        assert!(wrong.parse::<Square>().is_err(), "{wrong}");
    }
    for text in ["d2d4", "d2-d4", "d2xd4"] {
        assert_eq!(text.parse::<Move>().unwrap().to_string(), "d2d4");
    }
    assert_eq!("Na10-c11".parse::<Move>().unwrap().to_string(), "a10c11");
    for wrong in ["", "d2", "żółć", "d2d4q", "e", "--"] {
        assert!(wrong.parse::<Move>().is_err(), "{wrong}");
    }
}

#[test]
fn everyone_starts_alike() {
    let mut position = Position::default();
    assert_eq!(position.men().count(), 64);
    for (at, piece) in [("g1", Piece::Queen), ("h1", Piece::King), ("a7", Piece::King), ("g14", Piece::King), ("n8", Piece::King)] {
        assert_eq!(position.on(square(at)).unwrap().piece, piece, "{at}");
    }
    // Sixteen pawn moves and four of the knights.
    for side in Side::ALL {
        position.turn = side;
        assert_eq!(position.legal().len(), 20);
    }
}

#[test]
fn turns_go_clockwise() {
    let mut game = Game::default();
    play(&mut game, "h2h3 b7c7 g13g12 m8l8");
    assert_eq!(game.turn(), Side::Red);
    let by: Vec<_> = game.played().iter().map(|p| p.by).collect();
    assert_eq!(by, Side::ALL);
    assert!(game.play("b8c8").unwrap_err().contains("Blue's"));
    assert!(game.play("h3h5").unwrap_err().contains("can't go"));
    assert!(game.play("nonsense").is_err());
    assert_eq!(game.played().len(), 4);
}

#[test]
fn castling_to_both_sides_for_everyone() {
    for side in Side::ALL {
        for (text, king, rook) in [("O-O", 9, 8), ("0-0-0", 5, 6)] {
            let mut position = position(side, "RKd5 BKd10 YKk10 GKk5");
            position.men.iter_mut().for_each(|m| *m = m.filter(|m| m.side != side));
            position.put(side.at(7, 0).unwrap(), side, Piece::King);
            ROOK_FILES.iter().for_each(|f| position.put(side.at(*f, 0).unwrap(), side, Piece::Rook));
            position.castling[side as usize] = [true; 2];
            let mut game = Game::from_position(position);
            game.play(text).unwrap();
            let at = |file| game.position().on(side.at(file, 0).unwrap()).map(|m| m.piece);
            assert_eq!((at(king), at(rook), at(7)), (Some(Piece::King), Some(Piece::Rook), None), "{side:?} {text}");
            assert_eq!(game.position().castling[side as usize], [false; 2]);
        }
    }
}

#[test]
fn no_castling_through_check() {
    let mut p = position(Side::Red, "RKh1 RRk1 RRd1 BKa7 YRi10 YKg14 GKn8");
    p.castling[0] = [true; 2];
    let legal: Vec<_> = p.legal().iter().map(Move::to_string).collect();
    assert!(!legal.contains(&"h1j1".to_owned()) && legal.contains(&"h1f1".to_owned()));
    // The rook is taken, and its right goes with it.
    let mut game = Game::from_position(position(Side::Red, "RKh1 RRk1 BKa7 YRk10 YKg14 GKn8"));
    game.positions[0].castling[0] = [true, false];
    play(&mut game, "h1h2 a7a8 k10k1");
    assert_eq!((game.position().castling[0], game.position().points(Side::Yellow)), ([false; 2], 5));
}

#[test]
fn a_pawn_can_be_taken_in_passing_until_its_owner_moves_again() {
    let start = position(Side::Red, "RPe2 RKh1 BPd3 BKa7 YPf4 YKg14 GPf3 GKn8");
    let mut game = Game::from_position(start.clone());
    play(&mut game, "e2e4 a7a8 g14g13");
    // Green's pawn goes to the left, so it takes on e3 only from f2 or f4.
    assert!(game.play("f3e2").is_err());
    game.undo();
    play(&mut game, "f4e3");
    let p = game.position();
    assert_eq!((p.points(Side::Yellow), p.on(square("e4"))), (1, None));
    let mut game = Game::from_position(start);
    play(&mut game, "e2e4 a7a8 g14g13 n8n9 h1h2 a8a7");
    assert!(game.play("f4e3").is_err());
}

#[test]
fn pawns_become_queens_on_the_eighth_row_worth_a_pawn() {
    let mut game = Game::from_position(position(Side::Red, "RPe7 RKh1 BKa7 YKg14 YRe14 GKn8"));
    play(&mut game, "e7e8");
    let queen = game.position().on(square("e8")).unwrap();
    assert_eq!((queen.piece, queen.points()), (Piece::Queen, 1));
    assert!(game.played()[0].shown.starts_with("e7-e8=Q"));
    // It gives check to Blue along the diagonal or the row, or not; Yellow takes it either way.
    play(&mut game, "a7b7");
    play(&mut game, "e14e8");
    assert_eq!(game.position().points(Side::Yellow), 1);
}

#[test]
fn mate_counts_only_when_its_victims_turn_comes() {
    // Blue is mated in the corner beside a4 by Red, with Yellow and Green looking on.
    let mut game = Game::from_position(position(Side::Red, "RKh1 RRn5 RRm6 BKa4 YKg14 GKj12 YPd9"));
    // a4 is on the edge: b4, b5 and a5 are around it.
    play(&mut game, "m6m4");
    let p = game.position();
    assert_eq!((p.alive(Side::Blue), p.points(Side::Red), p.turn()), (false, KING, Side::Yellow));
    assert_eq!(game.played()[0].effects.fell, [(Side::Blue, Fall::Mated { by: Side::Red })]);
    assert!(game.played()[0].shown.ends_with('#'));
    // Its king stays, in grey, and its turn is left out.
    assert!(p.king(Side::Blue).is_some());
    play(&mut game, "g14g13 j12j11 h1h2");
    assert_eq!(game.turn(), Side::Yellow);
    // Taking what is grey is worth nothing.
    play(&mut game, "g13g14 j11j10 m4a4");
    assert_eq!(game.position().points(Side::Red), KING);
}

#[test]
fn a_king_can_be_taken_after_someone_else_opened_the_way() {
    // Red steps out of the line between Blue's rook and Yellow's king.
    let mut game = Game::from_position(position(Side::Red, "RKh1 RNf13 BKa7 BRd13 YKi13 GKn8 YPg5"));
    play(&mut game, "f13e11");
    assert!(game.position().in_check(Side::Yellow));
    play(&mut game, "d13i13");
    assert_eq!(game.played()[1].effects.fell, [(Side::Yellow, Fall::Taken { by: Side::Blue })]);
    assert_eq!((game.position().points(Side::Blue), game.turn()), (KING, Side::Green));
}

#[test]
fn stalemate_is_worth_a_king_to_its_victim() {
    let mut game = Game::from_position(position(Side::Red, "RKh1 RRn5 RQm6 BKa4 YKg14 GKn10"));
    // The rook holds the fifth row, the queen the b-file: a4 itself isn't attacked.
    play(&mut game, "m6b6");
    let p = game.position();
    assert!(!p.alive(Side::Blue));
    let (_, why) = game.played()[0].effects.fell[0];
    assert_eq!((why, p.points(Side::Blue), p.points(Side::Red)), (Fall::Stalemated, KING, 0));
}

#[test]
fn the_most_points_win_not_the_last_king() {
    let mut start = position(Side::Red, "RKh1 RPd2 BKa7 YKg14 GKn8");
    start.points = [3, 90, 0, 5];
    let mut game = Game::from_position(start);
    play(&mut game, "d2d3 resign resign");
    assert_eq!(game.position().points(Side::Red), 3);
    assert_eq!((game.end(), game.turn()), (None, Side::Green));
    play(&mut game, "resign");
    assert_eq!((game.end(), game.winners()), (Some(End::Last), vec![Side::Blue]));
    assert!(game.result().unwrap().starts_with("Blue wins with 90 points"));
    // Red, the last one, gets the three kings that were given up.
    assert_eq!((game.score(Side::Red), game.score(Side::Green)), (63, 5));
    assert!(game.play("d3d4").is_err());
    assert!(game.undo());
    assert_eq!((game.end(), game.turn()), (None, Side::Green));
}

#[test]
fn last_man_standing_ignores_points_and_ranks_by_survival() {
    let mut start = position(Side::Red, "RKh1 RPd2 BKa7 YKg14 GKn8");
    start.points = [3, 90, 0, 5];
    let mut game = Game::from_position_with_mode(start, Mode::LastManStanding);
    assert!(!game.can_claim());
    play(&mut game, "d2d3 resign resign resign");
    assert_eq!((game.end(), game.winners()), (Some(End::Last), vec![Side::Red]));
    assert_eq!(game.result().as_deref(), Some("Red wins. Only one player is left"));
    assert_eq!(Side::ALL.map(|s| game.place(s)), [1, 4, 3, 2]);
    // Resigning never claims a win, even with a big points lead.
    let mut claim_test = position(Side::Red, "RKh1 RPd2 BKa7 BPb5");
    claim_test.points = [50, 0, 0, 0];
    let mut lms = Game::from_position_with_mode(claim_test, Mode::LastManStanding);
    assert!(!lms.can_claim());
    play(&mut lms, "resign");
    assert_eq!((lms.winners(), lms.played()[0].shown.as_str()), (vec![Side::Blue], "resigns"));
    // Draws share the result among survivors.
    let mut drawn = Game::from_position_with_mode(position(Side::Red, "RKh1 BKa7 BPg2 GKn8"), Mode::LastManStanding);
    play(&mut drawn, "h1g2");
    assert_eq!(drawn.end(), Some(End::OnlyKings));
    assert_eq!(drawn.winners(), vec![Side::Red, Side::Blue, Side::Green]);
    assert_eq!(drawn.result().as_deref(), Some("Draw between Red, Blue and Green. Only kings are left"));
}

#[test]
fn a_win_can_be_claimed_with_more_than_a_king_ahead() {
    for (lead, claims) in [(20, false), (21, true)] {
        let mut start = position(Side::Red, "RKh1 RPd2 BKa7 BPb5");
        start.points = [lead, 0, 0, 0];
        assert_eq!(start.can_claim(), claims);
        let mut game = Game::from_position(start);
        play(&mut game, "resign");
        assert_eq!((game.winners() == [Side::Red], game.played()[0].shown.starts_with("claims")), (claims, claims));
    }
}

#[test]
fn checking_several_kings_is_worth_points() {
    for (piece, points) in [("N", 5), ("Q", 1)] {
        // From g6, the knight reaches h8 and f8; the queen looks along the diagonals to j9 and d9.
        let kings = if piece == "N" { "BKf8 YKh8" } else { "BKd9 YKj9" };
        let mut game = Game::from_position(position(Side::Red, &format!("RKh1 R{piece}{} {kings} GKn8", if piece == "N" { "e5" } else { "g2" })));
        play(&mut game, if piece == "N" { "e5g6" } else { "g2g6" });
        assert_eq!(game.played()[0].effects.fork, points);
        assert_eq!(game.position().points(Side::Red), points);
    }
}

#[test]
fn draws_give_points_to_those_still_playing() {
    let mut game = Game::from_position(position(Side::Red, "RKh1 RRd1 BKa7 GKn8"));
    for _ in 0..2 {
        assert_eq!(game.end(), None);
        play(&mut game, "d1d2 a7a8 n8n9 d2d1 a8a7 n9n8");
    }
    assert_eq!(game.end(), Some(End::Threefold));
    assert_eq!(Side::ALL.map(|s| game.score(s)), [DRAW, DRAW, 0, DRAW]);
    assert_eq!(game.winners().len(), 3);

    let mut start = position(Side::Red, "RKh1 RRd1 BKa7 GKn8");
    start.quiet = 149;
    let mut game = Game::from_position(start);
    play(&mut game, "d1d2");
    assert_eq!(game.end(), Some(End::FiftyMoves));

    let mut game = Game::from_position(position(Side::Red, "RKh1 BKa7 BPg2 GKn8"));
    play(&mut game, "h1g2");
    assert_eq!(game.end(), Some(End::OnlyKings));
}

/// The generator against a second, slower opinion: a move is legal if afterwards no reply by anyone could take
/// the king, whoever's turn it were.
#[test]
fn random_games_hold_together() {
    let mut seed = 7_u64;
    let mut random = |n: usize| {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (seed >> 33) as usize % n
    };
    let mut ends = HashSet::new();
    for _ in 0..12 {
        let mut game = Game::default();
        while game.end().is_none() && game.played().len() < 500 {
            let before = game.position().clone();
            let legal = before.legal();
            assert!(!legal.is_empty());
            for mv in &legal {
                let mut after = before.clone();
                after.shift(*mv);
                let king = after.king(before.turn).unwrap();
                for (from, _) in after.men().filter(|(_, m)| m.side != before.turn && after.alive(m.side)) {
                    after.reach(from, |to| assert_ne!(to, king, "{mv}"));
                }
            }
            // Something is taken whenever it can be, or the games would never end.
            let captures: Vec<_> = legal.iter().filter(|m| before.on(m.to).is_some()).collect();
            let mv = if captures.is_empty() { legal[random(legal.len())] } else { *captures[random(captures.len())] };
            // The engine's board has to agree about everything.
            let mut fast = board::Board::from(&before);
            let mut steps = Vec::new();
            fast.moves(false, &mut steps);
            steps.retain(|s| fast.clone().make(*s).is_some());
            let mut both = [
                steps.iter().map(|s| (board::square(s.from).unwrap().0, board::square(s.to).unwrap().0)).collect::<Vec<_>>(),
                legal.iter().map(|m| (m.from.0, m.to.0)).collect(),
            ];
            both.iter_mut().for_each(|list| list.sort_unstable());
            assert_eq!(both[0], both[1], "turn {}", game.played().len());
            fast.make(board::Step { from: board::at(mv.from), to: board::at(mv.to) }).unwrap();
            while fast.living() > 1 {
                steps.clear();
                fast.moves(false, &mut steps);
                if steps.iter().any(|s| fast.clone().make(*s).is_some()) {
                    break;
                }
                fast.strand();
            }
            game.play(&mv.to_string()).unwrap();
            assert!(board::same(&fast, game.position()), "{mv} on turn {}", game.played().len());
            let after = game.position();
            let count = |p: &Position| p.men().count();
            assert!(count(&before) - count(after) <= 1);
            assert!(Side::ALL.iter().all(|s| after.points(*s) >= before.points(*s)));
            assert!(after.alive(after.turn) || game.end().is_some());
        }
        ends.insert(game.end().map(End::text));
        let turns = game.played().len();
        for _ in 0..turns {
            assert!(game.undo());
        }
        assert_eq!(*game.position(), Position::default());
    }
    assert!(ends.iter().any(Option::is_some));
}

#[test]
fn as_many_positions_as_others_count() {
    fn count(position: &board::Board, depth: u32) -> u64 {
        let mut steps = Vec::new();
        position.moves(false, &mut steps);
        let next = steps.into_iter().filter_map(|s| {
            let mut next = position.clone();
            next.make(s).map(|_| next)
        });
        if depth == 1 { next.count() as u64 } else { next.map(|n| count(&n, depth - 1)).sum() }
    }
    // Published by Athena, stockfish_4pc and Tetrarch for this start.
    let start = board::Board::from(&Position::default());
    for (depth, nodes) in [(1, 20), (2, 395), (3, 7_800), (4, 152_050), (5, 3_452_310)] {
        assert_eq!(count(&start, depth), nodes);
    }
}

#[test]
fn positions_can_be_written_and_read() {
    let mut game = Game::default();
    for mv in ["h2h3", "b7c7", "resign", "m8l8"] {
        game.play(mv).unwrap();
    }
    let text = game.position().fen4();
    assert!(text.starts_with("R-0,0,1,0-1,1,0,1-1,1,0,1-0,0,0,0-"), "{text}");
    let back = Position::from_fen4(&text).unwrap();
    assert_eq!((back.fen4(), back.legal()), (text, game.position().legal()));
    let start = Position::default().fen4();
    assert_eq!(Position::from_fen4(&start.replace("-3,", "-{'x':1}-3,")).unwrap(), Position::default());
    for bad in ["", "R", &start.replace("14", "13"), &start.replace("rK", "rX"), &start.replace("rK", "1"), &start.replace("rQ", "rK"), &start.replace("bP", "bP,bP")] {
        assert!(Position::from_fen4(bad).is_err(), "{bad}");
    }
}

#[test]
fn without_checking_a_piece_goes_anywhere() {
    let mut game = Game::default();
    assert!(game.play("g1a7").is_err() && game.play_unchecked("a7a8").is_err() && game.play_unchecked("d1h1").is_err());
    // The queen takes a king from afar, and an own piece is worth nothing.
    game.play_unchecked("g1a7").unwrap();
    let last = &game.played()[0];
    assert!(!last.legal && last.shown.starts_with("Qig1xa7"), "{}", last.shown);
    assert_eq!((game.score(Side::Red), game.position().alive(Side::Blue), game.turn()), (20, false, Side::Yellow));
    game.play_unchecked("g14g13").unwrap();
    assert_eq!(game.score(Side::Yellow), 0);
    assert!(game.position().on("g13".parse().unwrap()).is_some_and(|m| m.piece == Piece::King));
}
