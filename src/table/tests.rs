use super::*;

fn agent() -> Seat {
    Seat::agent(BackendKind::Claude)
}

fn table(white: Seat, black: Seat) -> Table {
    Table::new(white, black, Arc::new(|| {})).unwrap()
}

/// Pretends that `side` was asked, without starting a real agent.
fn awaiting(t: &mut Table, side: Color, tries: Option<u32>) {
    let messages = t.unanswered().len();
    t.pending = Some(Pending { review: None, id: 999, side, tries, messages, said: Words::default() });
}

#[test]
fn agents_moves_go_through_the_rules() {
    let mut t = table(Seat::Human, agent());
    t.play_human("e2e4").unwrap();
    assert!(t.play_human("d2d4").is_err(), "not the person's move");
    awaiting(&mut t, Color::Black, Some(1));
    t.answer("Classical.\nMOVE: e7e5");
    assert_eq!(t.game.movetext(), "1. e4 e5");
    assert_eq!(t.log.last().unwrap().text, "Classical.");
}

#[test]
fn stops_after_too_many_illegal_answers() {
    for answer in ["MOVE: e7e4", "I like e5"] {
        let mut t = table(Seat::Human, agent());
        t.play_human("e2e4").unwrap();
        awaiting(&mut t, Color::Black, Some(TRIES));
        t.answer(answer);
        assert!(t.trouble().unwrap().contains("in 5 tries"));
        assert_eq!(t.game.moves().len(), 1);
    }
}

#[test]
fn engines_are_checked_too() {
    let engine = Seat::Engine { name: "Broken".into(), path: "/nonexistent".into(), millis: 1, elo: None };
    let mut t = table(engine, Seat::Human);
    awaiting(&mut t, Color::White, Some(1));
    t.answer("e2e5");
    assert!(t.trouble().is_some());
    assert!(t.game.moves().is_empty());
}

#[test]
fn chat_only_with_an_agent() {
    let engine = Seat::Engine { name: "E".into(), path: "/nonexistent".into(), millis: 1, elo: None };
    assert_eq!(table(Seat::Human, engine.clone()).chat_partner(), None);
    assert_eq!(table(engine, agent()).chat_partner(), None);
    assert_eq!(table(agent(), agent()).chat_partner(), None);
    assert_eq!(table(Seat::Human, Seat::Human).chat_partner(), None);

    let mut t = table(agent(), Seat::Human);
    assert_eq!(t.chat_partner(), Some(Color::White));
    t.send_chat("  ");
    assert!(t.log().is_empty());
    t.send_chat("first");
    awaiting(&mut t, Color::White, None);
    // Written while the agent answers the first one.
    t.send_chat("second");
    // A chat answer never moves a piece.
    t.answer("Hello!\nMOVE: e2e4");
    assert!(t.game.moves().is_empty());
    assert_eq!(t.unanswered(), ["second"]);
    assert_eq!(t.log().last().unwrap().text, "Hello!");
}

#[test]
fn takeback_returns_to_the_person_and_drops_the_answer() {
    let mut t = table(Seat::Human, agent());
    t.play_human("e2e4").unwrap();
    awaiting(&mut t, Color::Black, Some(1));
    t.answer("MOVE: e7e5");
    t.undo();
    assert!(t.game.moves().is_empty());

    t.play_human("e2e4").unwrap();
    awaiting(&mut t, Color::Black, Some(1));
    t.undo();
    assert!(t.busy().is_none() && t.game.moves().is_empty());
}

#[test]
fn resigning() {
    let mut t = table(Seat::Human, agent());
    t.play_human("e2e4").unwrap();
    awaiting(&mut t, Color::Black, Some(1));
    t.answer("MOVE: resign");
    assert_eq!(t.game.outcome(), Some(Outcome::Resignation { winner: Color::White }));
    t.undo();
    assert_eq!((t.game.outcome(), t.game.moves().len()), (None, 1));
    t.resign_human();
    assert_eq!(t.game.outcome(), Some(Outcome::Resignation { winner: Color::Black }));
}

#[test]
fn unchecked_games_play_illegal_moves() {
    let mut t = table(agent(), agent());
    t.set_unchecked(true);
    awaiting(&mut t, Color::White, Some(1));
    t.answer("Surprise.\nMOVE: d1f7");
    assert_eq!(t.game.movetext(), "1. Qxf7");
    assert!(t.log()[0].text.contains("can't reach f7"));
    assert!(t.trouble().is_none());

    // With a person at the board the rules are back.
    t.new_game(Game::default());
    t.set_seat(Color::Black, Seat::Human);
    assert!(t.checked());
    awaiting(&mut t, Color::White, Some(TRIES));
    t.answer("MOVE: d1f7");
    assert!(t.game.moves().is_empty());
}

#[test]
fn agents_never_see_each_others_plans() {
    let mut t = table(agent(), agent());
    for (side, answer) in [(Color::White, "SECRET-W\nMOVE: e2e4"), (Color::Black, "SECRET-B\nMOVE: e7e5")] {
        awaiting(&mut t, side, Some(1));
        t.answer(answer);
    }
    assert_eq!(t.log().len(), 2, "spectators see both");
    for (side, own, other) in [(Color::White, "SECRET-W", "SECRET-B"), (Color::Black, "SECRET-B", "SECRET-W")] {
        let chat = t.chat_for(side);
        let sent = prompt::briefing(side, &t.seat(!side).described(), false, true, &chat)
            + &prompt::move_request(&t.game, side, true, true, "", &t.unanswered())
            + &prompt::rejection(&t.game, true, "why");
        assert!(sent.contains(own) && !sent.contains(other), "{sent}");
    }
}

fn engine() -> Seat {
    Seat::Engine { name: "E".into(), path: "/nonexistent".into(), millis: 1, elo: None }
}

#[test]
fn machines_wait_for_each_step() {
    let mut t = table(engine(), engine());
    t.tick();
    assert!(t.waiting() && t.busy().is_none());
    t.advance();
    t.tick();
    assert_eq!(t.busy(), Some(Color::White));
    awaiting(&mut t, Color::White, Some(1));
    t.answer("e2e4");
    t.tick();
    assert!(t.waiting() && t.busy().is_none(), "one step, one move");
    t.stepping = false;
    t.tick();
    assert_eq!(t.busy(), Some(Color::Black));
    // A person never has to press anything for the opponent to answer.
    let mut t = table(Seat::Human, engine());
    t.play_human("e2e4").unwrap();
    t.tick();
    assert_eq!(t.busy(), Some(Color::Black));
}

#[test]
fn only_engines_get_a_voice() {
    assert_eq!(table(engine(), agent()).speaker(Color::White), Some(agent()));
    assert_eq!(table(engine(), agent()).speaker(Color::Black), None);
    assert_eq!(table(engine(), Seat::Human).speaker(Color::White), None);
    let mut t = table(engine(), Seat::Human);
    t.fallback = Some(BackendKind::Claude);
    assert_eq!(t.speaker(Color::White), Some(agent()));
    let mut t = table(engine(), engine());
    assert_eq!(t.speaker(Color::White), None);
    t.set_voice(Voice::Agent(BackendKind::Claude));
    assert_eq!(t.speaker(Color::Black), Some(agent()));
}

#[test]
fn an_engines_comment_stays_in_place_and_secret() {
    let mut t = table(engine(), agent());
    t.game.play("e4").unwrap();
    t.comment = Some(Comment { id: 7, side: Color::White, ply: Some(1), messages: 0, text: String::new() });
    // The reply comes before the comment is done.
    awaiting(&mut t, Color::Black, Some(1));
    t.answer("Mine.\nMOVE: e7e5");
    t.hear_comment(Say::Done("ENGINE-PLAN".into()));
    let order: Vec<_> = t.log().iter().map(|e| (e.text.as_str(), e.about)).collect();
    assert_eq!(order, [("ENGINE-PLAN", Some(1)), ("Mine.", Some(2))]);
    assert_eq!(t.chat_for(Color::Black).len(), 1);

    // A failing commentator doesn't stop the game.
    t.comment = Some(Comment { id: 8, side: Color::White, ply: Some(1), messages: 0, text: String::new() });
    t.hear_comment(Say::Failed("no".into()));
    assert!(t.trouble().is_none() && t.voice() == Voice::Off);
}

#[test]
fn a_person_can_chat_with_an_engines_voice() {
    let mut t = table(Seat::Human, engine());
    assert_eq!(t.chat_partner(), None, "no model to speak for it");
    t.fallback = Some(BackendKind::Claude);
    assert_eq!(t.chat_partner(), Some(Color::Black));
    t.send_chat("hi");
    t.comment = Some(Comment { id: 7, side: Color::Black, ply: None, messages: 1, text: String::new() });
    t.play_human("e4").unwrap();
    // The engine is asked for its move meanwhile, and the message isn't its business.
    t.tick();
    assert_eq!((t.busy(), t.pending.as_ref().unwrap().messages), (Some(Color::Black), 0));
    t.hear_comment(Say::Done("hello".into()));
    assert!(t.unanswered().is_empty());
    assert_eq!(t.log().last().unwrap().text, "hello");
    let ids: Vec<_> = t.log().iter().map(|e| e.id).collect();
    assert!(ids[0] < ids[1]);
    // Another thinking time keeps the chat, another player doesn't.
    t.set_seat(Color::Black, Seat::Engine { name: "E".into(), path: "/nonexistent".into(), millis: 2, elo: None });
    assert_eq!(t.log().len(), 2);
    t.set_seat(Color::Black, agent());
    assert!(t.log().is_empty());
}

#[test]
fn arrows_belong_to_a_move() {
    use cozy_chess::Square::*;
    let own = |side, from, to| Arrow { side, reply: false, from, to };
    let mut t = table(engine(), agent());
    t.game.play("e4").unwrap();
    t.comment = Some(Comment { id: 1, side: Color::White, ply: Some(1), messages: 0, text: String::new() });
    // White can't move Black's pawn, and the rook doesn't jump like that.
    t.hear_comment(Say::Done("Space.\nARROWS: d7d5 f1c4 a1b3 g1f3 d2d4\nREPLY: e7e5 d2d4 c7c5".into()));
    assert_eq!(t.log()[0].text, "Space.");
    let plans = [(own(Color::White, F1, C4), true), (own(Color::White, G1, F3), true)];
    let reply = |from, to| (Arrow { side: Color::Black, reply: true, from, to }, true);
    assert_eq!(t.ideas(1)[..2], plans);
    assert_eq!(t.ideas(1)[2..], [reply(E7, E5), reply(C7, C5)]);
    t.game.play("e5").unwrap();
    t.settle(Color::Black, 0, Words { said: "Mine too.".into(), told: String::new() }, vec![own(Color::Black, B8, C6)]);
    // The expected replies are gone once there is one.
    assert_eq!(t.ideas(2).iter().map(|i| i.1).collect::<Vec<_>>(), [false, false, true]);
    assert_eq!(t.ideas(2)[2].0, own(Color::Black, B8, C6));
    // Once the knight has moved, its old arrow is gone.
    t.game.play("Nf3").unwrap();
    assert_eq!(t.ideas(3), [(own(Color::Black, B8, C6), false)]);
    t.undo();
    t.undo();
    assert_eq!(t.ideas(1)[..2], plans);
    t.game.play("e6").unwrap();
    assert!(t.ideas(2).iter().all(|i| i.0.side == Color::White), "not those of the move taken back");
    // A person would be shown the plan.
    let mut t = table(Seat::Human, agent());
    t.game.play("e4").unwrap();
    t.game.play("e5").unwrap();
    assert!(t.sensible(Color::Black, 2, &[(B8, C6)], &[(G1, F3)]).is_empty());
}

#[test]
fn agents_arent_told_that_moves_go_unchecked() {
    let mut t = table(agent(), agent());
    t.set_unchecked(true);
    for mv in ["a1a2", "a7a4", "Q@h5"] {
        t.game.play_unchecked(mv).unwrap();
    }
    assert!(t.game.moves()[0].shown == "Ria1a2 ia2--" && t.game.moves()[2].shown == "Qi--h5" && t.game.pgn("", "").contains("{illegal: "));
    let side = Color::Black;
    let sent = prompt::briefing(side, "x", false, t.checked(), &[])
        + &prompt::move_request(&t.game, side, t.checked(), true, "", &[])
        + &prompt::rejection(&t.game, t.checked(), "There is no piece on e5")
        + &prompt::voice_request(&t.game, None, "");
    for hint in ["legal", "rules", "checked", "obody", "as you wrote it", "Qi", "--", "@"] {
        assert!(!sent.contains(hint), "{hint}: {sent}");
    }
    // The usual game does say so.
    assert!(prompt::briefing(side, "x", false, true, &[]).contains("Every move is checked"));
}

/// Two agents that never answer by themselves, one move into the game.
fn ahead() -> Table {
    let mut t = table(agent(), agent());
    t.workers = [Some(Worker::mute(&t.rt)), Some(Worker::mute(&t.rt))];
    t.advance();
    t.tick();
    say(&mut t, "First.\nMOVE: e2e4");
    t
}

fn say(t: &mut Table, text: &str) {
    let id = t.pending.as_ref().unwrap().id;
    t.reporter.say(id, Say::Done(text.into()));
    t.tick();
}

#[test]
fn the_next_move_is_ready_but_hidden() {
    let mut t = ahead();
    // Black is thinking already, and nothing shows it.
    assert_eq!(t.pending.as_ref().unwrap().side, Color::Black);
    assert_eq!((t.busy(), t.waiting(), t.game.moves().len()), (None, true, 1));
    say(&mut t, "Second.\nREPLY: g1f3\nMOVE: e7e4");
    say(&mut t, "Again.\nMOVE: e7e5");
    assert_eq!((t.game.moves().len(), t.log().len()), (1, 1), "neither the move nor the refusal");
    assert!(t.upcoming().iter().any(|e| e.text == "Second."));
    // It stays at one move.
    t.tick();
    assert!(t.pending.is_none());
    t.advance();
    assert_eq!(t.game.movetext(), "1. e4 e5");
    assert!(t.log().iter().any(|e| e.text == "Second."));
    t.tick();
    assert_eq!((t.pending.as_ref().unwrap().side, t.busy()), (Color::White, None));
}

#[test]
fn a_move_asked_for_early_is_seen_while_it_is_made() {
    let mut t = ahead();
    t.advance();
    assert_eq!((t.busy(), t.waiting()), (Some(Color::Black), false));
    say(&mut t, "MOVE: e7e5");
    assert_eq!(t.game.movetext(), "1. e4 e5");
}

#[test]
fn a_takeback_or_another_player_drops_the_hidden_move() {
    let mut t = ahead();
    say(&mut t, "MOVE: e7e5");
    t.undo();
    assert_eq!((t.game.moves().len(), t.upcoming().len()), (0, 0));
    assert!(t.workers[1].is_none(), "it remembers a move that never happened");
    let mut t = ahead();
    t.set_seat(Color::White, engine());
    t.tick();
    assert!(t.pending.is_none() && t.ahead.is_none() && t.waiting());
    // At the usage limit nothing is prepared.
    let mut t = ahead();
    say(&mut t, "MOVE: e7e5");
    t.may_look_ahead = false;
    t.advance();
    t.tick();
    assert!(t.pending.is_none() && t.waiting());
    t.advance();
    t.tick();
    assert_eq!(t.busy(), Some(Color::White));
}

#[test]
fn hidden_trouble_shows_with_the_next_move() {
    let mut t = ahead();
    let id = t.pending.as_ref().unwrap().id;
    t.reporter.say(id, Say::Failed("no".into()));
    t.tick();
    assert_eq!((t.trouble(), t.waiting()), (None, true));
    t.advance();
    assert!(t.trouble().is_some());
}

#[test]
fn read_aloud_games_wait_for_the_voice() {
    let mut t = ahead();
    t.stepping = false;
    t.speaking = true;
    t.hold = true;
    say(&mut t, "Second.\nMOVE: e7e5");
    assert_eq!(t.game.moves().len(), 1);
    t.hold = false;
    t.tick();
    // Shown at once, and White's answer is on its way unseen.
    assert_eq!((t.game.moves().len(), t.busy()), (2, None));
    assert_eq!(t.pending.as_ref().unwrap().side, Color::White);
}

#[test]
fn each_player_has_its_own_style() {
    let mut t = ahead();
    t.set_style(Color::White, "Only gambits.".into());
    assert!(t.ahead.is_some(), "Black's prepared move doesn't depend on it");
    t.set_style(Color::Black, "Solid.".into());
    assert!(t.ahead.is_none(), "it was made in the old style");
    t.workers[1] = Some(Worker::mute(&t.rt));
    t.tick();
    assert_eq!(t.pending.as_ref().unwrap().side, Color::Black, "and is made again");
    let ask = |t: &Table, side: Color| prompt::move_request(&t.game, side, true, true, t.style(side), &[]);
    assert!(ask(&t, Color::White).contains("Only gambits.") && !ask(&t, Color::White).contains("Solid."));
    assert!(ask(&t, Color::Black).contains("Solid.") && !ask(&t, Color::Black).contains("gambits"));
}

#[test]
fn another_effort_keeps_the_chat() {
    let mut t = ahead();
    let effort = Seat::Agent { kind: BackendKind::Claude, model: None, effort: Some("low".into()) };
    t.set_seat(Color::White, effort);
    assert_eq!((t.log().len(), t.game.moves().len()), (1, 1));
    // The voice of an engine doesn't take part in the game and needs no such effort.
    t.set_seat(Color::Black, engine());
    assert_eq!(t.speaker(Color::Black), Some(agent()));
}

#[test]
fn engines_that_only_know_chess_say_so() {
    let (moves, captures) = crate::game::kind::model("Knook");
    let kind = crate::game::Kind { letter: 'A', name: "Knook".into(), look: 0, pictures: Default::default(), rule: Default::default(), value: None, moves, captures };
    let mut t = table(engine(), Seat::Human);
    t.new_game(Game::with_kinds("4k3/8/8/8/8/8/8/A3K3 w - - 0 1", &[kind]).unwrap());
    t.tick();
    assert!(t.trouble().unwrap().contains("only knows the pieces of chess") && t.pending.is_none());
    t.set_seat(Color::White, Seat::Human);
    t.play_human("Aa7").unwrap();
    assert_eq!(t.trouble(), None);
}

#[test]
fn the_built_in_engine_plays_and_reviews_fairy_games() {
    use crate::player::{builtin, engine::Found};
    use crate::review::{Review, Verdict};
    let (moves, captures) = crate::game::kind::model("Knook");
    let kind = crate::game::Kind { letter: 'A', name: "Knook".into(), look: 0, pictures: Default::default(), rule: Default::default(), value: None, moves, captures };
    let seat = Seat::Engine { name: builtin::NAME.into(), path: builtin::PATH.into(), millis: 50, elo: None };
    let mut t = table(seat, Seat::Human);
    t.fallback = None;
    t.new_game(Game::with_kinds("3qk3/8/8/8/8/8/8/3AK3 w - - 0 1", &[kind]).unwrap());
    t.paused = false;
    let wait = |done: &mut dyn FnMut() -> bool| {
        let limit = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while !done() {
            assert!(std::time::Instant::now() < limit, "too slow");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    };
    wait(&mut || {
        t.tick();
        !t.game.moves().is_empty()
    });
    assert_eq!((t.trouble(), t.game.moves()[0].san.as_str()), (None, "Axd8+"));
    t.play_human("Kxd8").unwrap();
    let found = Found { name: builtin::NAME.into(), path: builtin::PATH.into() };
    let mut review = Review::start(t.runtime(), &t.game, &found, 50, Arc::new(|| {}));
    wait(&mut || {
        review.tick();
        assert_eq!(review.trouble, None);
        review.done()
    });
    // Whatever it thinks of it, it gives no exclamation marks.
    assert_eq!(review.judged[0].as_ref().map(|j| j.verdict), Some(Verdict::Best));
}

#[test]
fn a_person_can_speak_to_both_players() {
    let mut t = table(agent(), agent());
    assert!(t.can_tell());
    t.send_chat("  ");
    t.send_chat("Play boldly!");
    // Before the game, and nobody is asked for anything yet.
    assert!(t.pending.is_none() && t.log().len() == 1);
    for (side, mv) in [(Color::White, "MOVE: e2e4"), (Color::Black, "MOVE: e7e5")] {
        let news = t.news(side);
        assert!(news.contains("to both players:\n> Play boldly!"), "{news}");
        awaiting(&mut t, side, Some(1));
        // One that comes while a player is thinking waits for the next time.
        if side == Color::White {
            t.send_chat("And quickly!");
        }
        t.answer(mv);
    }
    let news = t.news(Color::White);
    assert!(news.contains("quickly") && !news.contains("boldly"));
    // A new session is told what was said before.
    let past = t.chat_for(Color::White);
    assert_eq!((past.len(), past[0].who, past[0].text.as_str()), (1, Who::Host, "Play boldly!"));
    // A new player hears all of it, a person at the board none.
    t.set_seat(Color::Black, engine());
    assert_eq!(t.log().len(), 2);
    assert!(t.news(Color::White).contains("boldly"));
    t.set_seat(Color::Black, Seat::Human);
    assert!(t.log().is_empty() && !t.can_tell());
    // Two silent engines have no ears.
    let mut t = table(engine(), engine());
    t.set_voice(Voice::Off);
    t.send_chat("Hello?");
    assert!(!t.can_tell() && t.log().is_empty());
}

#[test]
fn a_message_makes_a_prepared_move_new() {
    let mut t = table(agent(), agent());
    awaiting(&mut t, Color::White, Some(1));
    t.answer("MOVE: e2e4");
    t.workers = [Some(Worker::mute(&t.rt)), Some(Worker::mute(&t.rt))];
    t.tick();
    assert!(t.ahead.is_some());
    t.send_chat("Surprise us");
    assert!(t.ahead.is_none() && t.pending.is_none());
    assert_eq!(t.log().len(), 1);
}

#[test]
fn players_talk_to_each_other() {
    let mut t = table(agent(), agent());
    awaiting(&mut t, Color::White, Some(1));
    t.answer("SECRET\nTO OPPONENT: Good luck!\nMOVE: e2e4");
    assert_eq!(t.log().iter().map(|e| e.text.as_str()).collect::<Vec<_>>(), ["SECRET", "Good luck!"]);
    let news = t.news(Color::Black);
    assert!(news.contains("Your opponent says to you:\n> Good luck!") && !news.contains("SECRET"));
    assert!(t.news(Color::White).is_empty(), "not its own words");
    awaiting(&mut t, Color::Black, Some(1));
    t.answer("TO OPPONENT: You too.\nMOVE: e7e5");
    assert!(t.news(Color::Black).is_empty());
    let past: Vec<_> = t.chat_for(Color::Black).into_iter().map(|l| (l.who, l.text)).collect();
    assert_eq!(past, [(Who::Opponent, "Good luck!".into()), (Who::YouToOpponent, "You too.".into())]);
    // An engine without a voice can't be spoken to.
    let mut t = table(agent(), engine());
    t.set_voice(Voice::Off);
    awaiting(&mut t, Color::White, Some(1));
    t.answer("TO OPPONENT: Anyone there?\nMOVE: e2e4");
    assert!(t.log().is_empty());
}

#[test]
fn post_game_waits_for_the_host_after_both_closing_lines() {
    let mut t = table(agent(), agent());
    t.game.play("e4").unwrap();
    t.game.resign(Color::Black);
    let result = t.game.outcome();
    for round in 0..2 {
        if round == 1 {
            t.send_chat("What about the opening?");
        }
        for side in [Color::Black, Color::White] {
            assert_eq!(t.post_game(), Some(side));
            let news = t.news(side);
            assert_eq!(news.contains("opening"), round == 1);
            awaiting(&mut t, side, None);
            t.answer("Well played.\nMOVE: e5");
            assert_eq!(t.game.outcome(), result);
            assert_eq!(t.game.moves().len(), 1);
            assert_eq!(t.log.last().unwrap().about, None);
        }
        assert_eq!(t.post_game(), None);
    }
    let folder = tempfile::tempdir().unwrap();
    let mut keeper = crate::save::Keeper::new(folder.path().join("game.json"));
    keeper.open_tab = true;
    keeper.keep(&t).unwrap();
    let mut restored = table(Seat::Human, Seat::Human);
    assert_eq!(keeper.restore(&mut restored), Ok(true));
    assert_eq!(restored.game.outcome(), result);
    assert_eq!(restored.log(), t.log());
    assert_eq!(restored.post_game(), None);
    t.undo();
    assert_eq!(t.closing, [None; 2]);
}

#[test]
fn spectator_can_address_one_agent_only() {
    let (white, black) = (Color::White, Color::Black);
    let mut t = table(agent(), agent());
    t.send_to(black, "Watch the bishop.");
    assert!(t.news(white).is_empty());
    t.has_heard(white);
    assert!(t.news(black).contains("Watch the bishop."));
    t.has_heard(black);
    assert!(t.news(black).is_empty());
    assert_eq!(t.chat_for(black)[0].who, Who::HostToYou);
    assert!(t.chat_for(white).is_empty());
    t.game.resign(white);
    t.closing = [Some(2), Some(3)];
    t.send_to(white, "Why resign?");
    assert_eq!(t.post_game(), Some(white));
    let folder = tempfile::tempdir().unwrap();
    let mut keeper = crate::save::Keeper::new(folder.path().join("game.json"));
    keeper.open_tab = true;
    keeper.keep(&t).unwrap();
    let mut restored = table(Seat::Human, Seat::Human);
    assert_eq!(keeper.restore(&mut restored), Ok(true));
    assert_eq!(restored.post_game(), Some(white));
    assert!(restored.news(black).is_empty());
    assert!(restored.news(white).contains("Why resign?"));
    awaiting(&mut restored, white, None);
    restored.answer("I was out of ideas.");
    assert_eq!(restored.post_game(), None);
    assert_eq!(restored.chat_for(black), t.chat_for(black));
    assert!(restored.chat_for(white).iter().all(|line| !line.text.contains("bishop")));
}

#[test]
fn commentary_and_discussion_are_independent() {
    let (white, black) = (Color::White, Color::Black);
    let mut t = table(agent(), agent());
    t.set_conversation(Commentary::Off, true);
    awaiting(&mut t, white, Some(1));
    t.answer("Routine comment.\nTO OPPONENT: Your turn!\nMOVE: e4");
    assert_eq!(t.log.len(), 1);
    assert!(t.news(black).contains("Your turn!"));
    t.set_conversation(Commentary::Interesting, false);
    assert!(t.news(black).is_empty());
    awaiting(&mut t, black, Some(1));
    t.answer("Routine reply.\nTO OPPONENT: Thanks.\nMOVE: e5");
    assert_eq!(t.log.len(), 1);
    awaiting(&mut t, white, Some(1));
    t.answer("INTERESTING: A double threat.\nTO OPPONENT: Watch out!\nMOVE: Nf3");
    assert_eq!(t.log.len(), 2);
    assert_eq!(t.log[1].text, "A double threat.");
    t.set_conversation(Commentary::Off, false);
    t.send_to(black, "What are you planning?");
    t.news(black);
    awaiting(&mut t, black, Some(1));
    t.answer("Developing a knight.\nMOVE: Nc6");
    assert_eq!(t.log.last().unwrap().text, "Developing a knight.");
    t.game.resign(white);
    assert_eq!(t.post_game(), None);
    t.send_to(white, "Why resign?");
    assert_eq!(t.post_game(), Some(white));
}

#[test]
fn clarification_is_about_the_visible_move_and_cannot_play_another() {
    for mode in [Commentary::Interesting, Commentary::Off] {
        let mut t = table(agent(), agent());
        t.set_conversation(mode, false);
        t.workers = [Some(Worker::mute(&t.rt)), Some(Worker::mute(&t.rt))];
        t.advance();
        t.tick();
        say(&mut t, "MOVE: e4");
        assert!(t.ahead.is_some());
        t.explain_move(Color::White);
        assert!(t.ahead.is_none());
        let id = t.explanation.as_ref().unwrap().id;
        t.reporter.say(id, Say::Done("I want the center.\nTO OPPONENT: hello\nMOVE: e5".into()));
        t.may_look_ahead = false;
        t.tick();
        assert_eq!(t.game.movetext(), "1. e4");
        assert_eq!(t.log().len(), 1);
        assert_eq!(t.log[0].text, "I want the center.");
        assert_eq!(t.log[0].about, Some(1));
        assert!(t.chat_for(Color::Black).is_empty());
        assert!(t.explaining().is_none());
    }
}

#[test]
fn second_pass_keeps_proposals_private_and_can_replace_them() {
    let mut t = table(agent(), agent());
    assert!(!t.second_pass());
    t.set_second_pass(true);
    t.workers = [Some(Worker::mute(&t.rt)), Some(Worker::mute(&t.rt))];
    t.advance();
    t.tick();
    t.hear(Say::Text("secret".into()));
    assert!(t.live[0].text.is_empty());
    say(&mut t, "MOVE: e2e5");
    assert!(t.pending.as_ref().unwrap().review.is_some());
    say(&mut t, "secret\nMOVE: e2e4");
    assert!(t.pending.as_ref().unwrap().review.is_none());
    assert!(t.game.moves().is_empty() && t.log().is_empty());
    say(&mut t, "Final.\nMOVE: d2d4");
    assert_eq!(t.game.movetext(), "1. d4");
    assert_eq!(t.log()[0].text, "Final.");
    say(&mut t, "MOVE: d7d5");
    assert_eq!(t.game.moves().len(), 1);
    t.set_second_pass(false);
    assert!(t.pending.is_none() && t.ahead.is_none());
}

#[test]
fn review_simulates_the_selected_rules_without_mutating_the_position() {
    let t = table(agent(), agent());
    let preview = prompt::review_proposal(&t.game, Some("e2e4"), true).unwrap();
    assert!(preview.contains("4  . . . . P . . ."));
    assert!(prompt::review_proposal(&t.game, Some("e2e5"), true).is_err());
    assert!(prompt::review_proposal(&t.game, Some("e2e5"), false).is_ok());
    assert!(prompt::review_proposal(&t.game, None, true).is_err());
    assert!(prompt::review_proposal(&t.game, Some("resign"), true).unwrap().contains("defence"));
    assert!(t.game.moves().is_empty() && t.game.outcome().is_none());
}
