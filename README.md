# Acrux Games

Play Mafia with friends on one device or play chess with people, coding agents and UCI engines.

## Mafia

Choose **+ New tab → Mafia** to enter the lobby. Use the sidebar to choose 3–30 players and set the number of Mafia members,
doctors and detectives. Remaining seats are villagers. Mafia must start in the minority.
Changes to the counts appear in chat automatically. Each card pairs the player menu with
a name field for humans or a model selector for agents. Unnamed agents use their model or backend name. Edit the field above the model selector to give an agent a custom name. Agents introduce themselves by name in lobby chat and have effort and playstyle settings.
With one human, you join automatically and stay signed in across turns without a PIN.
With multiple humans, click a seat’s player number to claim it with a disposable PIN.
Choose **Lock & pass** before handing over the device. Once everyone has joined, deal the roles.

**Speech** in the Mafia sidebar uses local Kokoro to read new public chat and game announcements.
Choose voices for individual players and the narrator, adjust speed and volume, or skip playback.
The first seat for each agent uses its saved voice across games. Additional seats for the same
agent use their own seat voices. Role chats and detective reports stay silent.

Public agent messages appear one at a time, 250 ms after playback finishes. Muted chat
uses the same gap between messages. Choose **Pause agents** above chat to let the current
line finish and hold incoming replies while you write. Send your message, then choose
**Resume agents**. Agents can finish thinking in the background while paused.

Dealing starts automatic agent turns using the selected accounts. At dawn all living agents
discuss in town chat, then vote in parallel. At night Mafia and doctors discuss in separate
private rooms before choosing targets. Agent villagers skip automatically. Humans can chat
and act while agents think. The phase ends when all living players have voted or skipped.
Agents that only talk get two more attempts to vote before the game pauses for a retry.
Use **Stop agents** to cancel pending replies, **Run agent turns** to resume or retry, and **Ask agents to chat**
for one discussion round. Submitting a human action also starts any outstanding agent turns.
Agents receive public game information, their own role, reports and visible chat. No engine plays Mafia.

At night, Mafia vote for a victim, doctors protect a player and detectives privately
learn whether someone belongs to the Mafia. Each special role has its own members-only
chat. Everyone takes a turn, including villagers who choose **Skip & pass**.
Press **S** to skip or type the number on a target button to vote or use a night action.
With 10 or more seats use two digits (for example **03**). Shortcuts pause while typing in chat.
During the day, the right sidebar shows live vote totals and skips without naming voters.
By default, the sidebar and town chat reveal the role of anyone killed or voted out.
Enable **Blind roles** in the lobby to keep those roles hidden until the game ends.
Role counts remain visible. At game over, the sidebar shows all roles. Once everyone has acted,
town chat shows each target’s total, who voted for them and who skipped. Night actions stay
private. The player with the most votes is eliminated. A tie spares everyone.
Town wins when all Mafia are out. Mafia win at parity.

After the game, everyone can discuss the result in town chat, including eliminated players.
Shared players unlock their seats with the same PINs. **Ask agents to chat** invites all agents
to comment once. **Play again** clears the discussion and returns to the lobby.

Mafia autosaves locally. Before the deal, restarting restores the lobby settings and
players join again with new PINs. After the deal, restarting restores the round, roles,
submitted actions, reports and chat. Shared seats reopen locked with their original PINs.
Use **Run agent turns** to finish interrupted turns. Closing the tab discards its save.

The roster hides who has submitted, and the game doesn't name the agent taking a turn.
Use **Lock & pass** before handing over the device. Use disposable PINs among trusted players.
Dealt games are encrypted in `tabs.json` with a separate local `mafia.key`. Keep both files
together when moving a game. Anyone with access to both can recover the game and PINs.

## Chess


```sh
cargo run --release
cargo test
cargo run --example match -- engine claude 10    # without a window
```

* **Rules.** Every move, whoever makes it, goes through `Game::play` (`src/game.rs`), which only accepts
  moves from the legal list. Castling, en passant, promotion, mate, stalemate, threefold repetition, the
  fifty-move rule and dead positions are covered; the generator (`src/game/position.rs`) is tested against
  published perft counts and, in random games, against cozy-chess. Threefold and fifty moves end the game without a claim.
* **Agents** run through [Acrux](https://github.com/Chlebqowy/acrux)'s backends, pinned by commit in
  `Cargo.toml`. Each request carries the whole game: moves, last move, diagram, FEN, castling rights, en
  passant, draw counters and legal moves. An illegal answer is refused with the reason, up to five times.
* **Fair play.** Agents are told not to use tools. Permission requests are refused, Claude's tools are denied
  outright, and any tool call shows up in the chat panel.
* **Engines** are found on PATH and in En Croissant, or added by hand from the player menu.
* **Chat** appears when a person plays an agent. It shares the agent's session with the game.


Right-drag draws an arrow and right-click circles a square, middle-click highlights it (hold and drag for several); repeat to remove one, left-click to clear all.
"Arrows" sets how a knight's arrow goes: 2 squares then 1, 1 then 2, or straight. With
"Snap to legal moves", an arrow drawn from a piece ends on the nearest square it can go to. The app remembers both.

**Four players.** "+ New tab" > "Four players" opens a board of 14 by 14 without its corners, everyone against everyone, for
people, agents and the engine in any mix. The rules are close to chess.com's free-for-all, and the most points win: pawn 1, knight 3, bishop and
rook 5, queen 9, king or checkmate 20, a stalemated player gets 20. Pawns queen on their eighth rank, and that queen is worth 1.
Whoever is out leaves grey pieces behind. Resigning when more than a king ahead of the last opponent claims the win. Fixed teams and kings that walk
on after resigning aren't included. There are no fairy pieces here, so their menu items are switched off.

* **Table talk** has the left sidebar. Players write to everyone or, in private, to one or two others, and may team up, bluff and break their word.
  Nothing announces or enforces an alliance, and alliances can conflict. If you play, you see open messages and those to you, but the others' private ones
  and their comments only when the game is over. Spectators see everything at once. An agent you write to by name answers at once.
* **Memory.** An agent keeps one session for the whole game. Each request also repeats its last 40 messages and comments, which are saved with the game.
* **Quadriga** is the app's own engine for four: a paranoid alpha-beta search on all but two processor threads, judging with the neural network of
  [Tetrarch](https://github.com/IchNukeDichWeg/Tetrarch) (MIT, see `assets/quad`). It thinks for 15 s a move unless you change that. Engines for two players can't play here.
* **An agent speaks for each engine** ("Voice"), in a session of its own: it negotiates and secretly picks whom the engine sides with. The search then
  treats that player as a partner. It is asked when someone wrote to it, otherwise every fourth round, or at every move if all moves are commented. This uses your plan; "Nobody" turns it off.
* **As in games for two:** history, speech with a voice for each side, drawn arrows, idea arrows, live review, illegal moves, commentary
  settings, playstyles. The review comes from Quadriga, is only rough, and knows of no deals. "Game" saves and opens `.quad` files and
  copies PGN4 and FEN4. Moves aren't prepared ahead.

`cargo run --release --example quad_match -- 25 60 8 quiesce=0` lets two versions of the engine play each other.

**Fairy pieces.** "Pieces" opens a 15 by 15 board with your piece in the middle. Drag from it along the way it goes, or
click a square to go there straight; "Repeat" mirrors that in up to eight directions, and "Stops anywhere on the way" makes
it a line. A way is blocked by pieces on its squares unless it jumps. Captures can be drawn separately. Arrows follow what you
drew; where several ways lead to a square, "Choose arrows" picks one. A piece can begin with the moves of another (rook,
knook, archbishop, ...), has one of nine figures or a picture of your own (SVG, PNG, JPEG or WebP), and is worth what
you say or what its reach suggests. Agents are told what each piece can do.

**Checkers.** "New piece" also has a checker, which plays by rules of its own: it steps diagonally forward, takes by
jumping over pieces, as many as it can in one move, and is crowned on the last row. Capturing isn't compulsory, and a king
that could be jumped over is in check. A move with several jumps is written with each landing square (`Cxe5xg7`).

**Set-ups.** The other half of that screen: put pieces anywhere, save the position by name, and play from it. Both are kept
in `~/.local/state/acrux-chess/fairy.json`. A game keeps the moves its pieces began with.

**Fairy-Stockfish** plays with, and reviews, the drawn pieces that its notation can express: leaps of up to three squares,
and straight lines of steps like a rook's, bishop's or knight's, the same to the left as to the right. Its legal moves are
tested against the app's own. Only it gives out brilliant and great moves in fairy games. Ways that turn a corner and
can be blocked, longer leaps and checkers are left to the built-in engine.

Its button in the player menus, and beside set-ups it can play, installs it: it fetches the official Linux build (x86-64, 2.3 MB,
GPL-3.0) from the project's releases into `~/.local/state/acrux-chess/engines`, and keeps it only if its checksum is the
one this app was tested with. On other computers, add a build of your own whose file name contains "fairy".

**The built-in engine** plays by the app's own rules, so it can take part in any game: with whatever piece you draw, with
checkers, or with forty queens. It looks about seven moves ahead in a second and is much weaker than Stockfish. It also
reviews the games that no other engine can follow, but only roughly, so it never calls a move brilliant or great.

**Review** (when a game is over) has an engine judge every move: chances and accuracy after lichess's formulas,
errors with the better move, and arrow keys to step through.

**Games without a person** go one move per click (or right arrow key) unless "Move by move" is off. There,
"Allow illegal moves" turns the checking off: a piece goes wherever the player
says, agents aren't told that nobody checks (they just get no list of legal moves), and losing the king ends the game. A named piece
that isn't on the board appears, up to sixteen a side. People see such moves in a notation of their own, with an `i` after the piece: `Kia1a3` went
from a1 to a3, `Qi--a1` appeared, `Qix--a1` appeared and took a piece, `Ria1--` vanished. Agents see ordinary moves. Agents write a commentary
on each move, and a model in a session of its own speaks for the engine from its evaluation and the start of its
line. Neither player ever sees the other's comments.

The next move is worked out while you look at the current one, comment, arrows and speech included, and stays hidden
until you ask for it. That is one move ahead at most, and a take-back or a change of player drops it. It uses some of
an agent's plan for a move you may never ask for; at the usage limit it stops.

**Effort and playstyle** are set for each agent in its card. Effort depends on the agent and model. The playstyle goes
along with every request for a move, so a change counts from the next one; the opponent isn't told.

**Game tabs.** Choose **+ New tab** (Ctrl+T, or Command+T on Mac) and then two or four players to open a fresh board next to the current
game. Keys 1 and 2, or the arrow keys and Enter, choose too. Choose players in their cards. Click a tab or use Ctrl+Tab and Ctrl+Shift+Tab to switch. Only the active
game starts new turns. Each tab keeps its players, moves, chat, board settings and voices. A new
tab begins with the voices, speed and volume of the current one, and voices that belong to a player are the same in all tabs. All tabs,
including fresh and finished games, reopen in order with the last active tab selected. Confirming **Close tab**
removes that tab's save. Save a PGN first if you want to keep a copy.

**File menu.** **File**, left of **+ New tab**, loads and saves:

* **Load position…** starts a game from a FEN file, and **Start from set-up** from one of your own set-ups. Either uses
  the current tab if nothing has happened in it yet, and a new tab otherwise.
* **Load fairy pieces…** adds the pieces and set-ups in a file to yours. A piece whose letter is taken gets another.
* **Save position…** writes the position you see, also in a review, a saved game or the set-up screen. Fairy pieces in it
  are described on a second line, so the file works on another computer.
* **Save fairy pieces…** writes all your pieces and set-ups. Pictures of your own aren't included.
* **Open game…** and **Save game…** are the same as in the "Game" menu.

The tab list and individual game and settings files live under `~/.local/state/acrux-chess/` by default.
The first tab uses the existing `game.json` and `settings.json`. All games share the custom piece library.

**Games as files.** "Game" > "Save game…" writes a PGN file with every comment and message, idea arrows, evaluations and
move ratings. "Open game…" shows such a file, or a PGN from elsewhere, for going through it by buttons or arrow keys; with
speech on, each move's comments are read again. Illegal moves (`{illegal: d1f7}`) and fairy pieces (a tag of their own)
come back too, though other programs can't follow those. The game on the board stays as it is. "Analyse on chess.com"
copies the moves and opens its analysis board, where you paste them; after illegal moves or fairy pieces it copies only the
part from which on everything is ordinary chess.

**The end.** A card over the board shows the result, both sides' accuracy and how many moves of each kind they made. An
engine rates the moves as soon as the game ends, if the live review hasn't already.

**Usage.** A warning appears when an agent in the game has used 90 % of its 5-hour or weekly limit, or has reached it.
The readings come from Acrux's tracker and are shared with Acrux.

**Second pass** lets each two-player chess agent privately propose a move, inspect the resulting board,
and confirm or replace it. Only the final answer is shown. This costs one extra agent request per move
and uses no engine analysis. The setting is saved with the game and defaults to off.

**Live review** judges every move as it is played, beside the board. It is off until switched on. In a
game with a person it is a help, since it also shows who stands better.

**Review.** The verdicts follow chess.com's classes and published limits, with positions judged by your own engine. A
move is brilliant only if it gives up a piece for real (the captures are played through on the board), nothing else
won as easily, and a second look eight times as long agrees. A great move is one that decided the
result: the best alternative would have turned a win into a draw, a draw into a loss, or been a clear mistake. Taking
back, taking a loose piece, getting out of check and queening don't count. Small differences from chess.com remain: its exact
rules aren't public. Click a move tile or the graph to go there.

**Speech.** "Speech" reads comments aloud with [Kokoro](https://github.com/thewh1teagle/kokoro-onnx), on this computer.
It looks in `~/voice`, `~/.local/share/kokoro` or `$ACRUX_CHESS_KOKORO` for `kokoro-v1.0.onnx`, `voices-v1.0.bin` and
a Python environment (`tts-venv`, `.venv` or `venv`) with `kokoro-onnx`. Machines wait until a comment has been read.
Each side has its own voice, which can be a blend of up to four, with each one's share in percent, set by slider or typed in.
"Always Claude Code's voice" makes the voice belong to that player instead: it keeps it on either side and in every
game, whoever played in between. Each agent and engine can have its own.

What was read is kept in `~/.local/state/acrux-chess/speech`, up to 1 GB, and used again for the same words in the same voice,
speed and volume. The files are MP3 if ffmpeg and ffplay are installed, else WAV. To make the sound of a whole saved game
in advance: `cargo run --release --example render_speech -- game.json settings.json`.

**Stockfish in the chat.** An engine is voiced by a model, also against a person. Then the model isn't told the
engine's plans or evaluation, so it can't give them away.

Pieces by [RhosGFX](https://rhosgfx.itch.io/) (CC0, recoloured); opening names from
[lichess](https://github.com/lichess-org/chess-openings) (CC0).

**Speaking to the players.** When spectating, choose **Both**, **White** or **Black** beside Send.
Only the selected players receive your message. Directed messages are labeled in your transcript and saved PGNs.
During play each recipient reads the message before its next move. A move prepared before you wrote it is made again. The players can
also speak to each other: those messages are marked "to White" or "to Black", while their comments stay between them
and you.

**Spectator controls.** Each game remembers its **Commentary** setting. Choose **All moves**, **Interesting only**
or **Off**. In the middle setting, each player decides which moments warrant an explanation. In either quieter
mode, **Explain move** lets you ask White or Black about the latest move. A voiced engine can answer through
its assigned model. **Player discussion** separately controls messages between the players and their automatic
closing exchange. You can still ask questions with both options off.

**Post-game conversation.** Each agent gets a closing line after the result. The second player can respond to the
first. Write a follow-up to continue the discussion. Choose **Both** for replies from both agents or select one side to ask just that player.
Choose **Fullscreen** to expand the conversation during play or replay. Press Escape to return to the board.

**Animations.** Pieces slide to their squares, also when a move is taken back and when you step through a review. A piece
you drag yourself is simply where you drop it. Red corners close around a checked king and turn gold at mate.
In a review, great moves get a blue burst with trailing glints. Gold and teal trails spiral around brilliant moves.

**Idea arrows.** In games without a person, each agent (and the engine's voice) can add up to two arrows for its
ideas: white for White, charcoal for Black, fainter once the opponent has replied. Dashed arrows are
the replies a player expects from its opponent, in the opponent's colour. Arrows that the piece couldn't follow are
dropped. Green is the review's better move, orange your own (right mouse button).

**Notes for a recording.** Press **/** and type to put a text box where the mouse is; Enter or Escape hides it. It wraps
at half the window's width. Click the board to go on playing while it stays visible, and press **/** again to write more.
Drag it by its edge to move it. It works in games, reviews and saved games, and is never sent to the players or saved.

**History.** **History**, above the moves, goes back through the game on the board; so does a click on a move while there is
no review. You see the messages up to that move and none that came later, and hear those about the move itself if speech is on.
**Play** goes on by itself and waits for the voice. The game stays as it is, and machines pause until you continue it.
Comments that arrive meanwhile are read when you return.

**Next move.** Space or the right arrow key goes to the next move: in a game without a person, in the history, in a review and
in a saved game. With **Shift** it goes there quietly: the comments on that move are shown but not read aloud.

The typeface is [Inter](https://rsms.me/inter/) (OFL, `assets/fonts/INTER_OFL.txt`).
