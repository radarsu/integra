# Prediction and what you see

Client prediction and reconciliation: confirmed and predicted worlds, corrections, and what is drawn on which clock.

The client holds `confirmed` (last server snapshot) and `predicted` (confirmed + unacknowledged
local commands). Each frame it first applies whatever states arrived, then runs the local ticks it
owes, sending each command the moment it is predicted, then draws. Props (barrels, stones, water
orbs) are predicted in the present like orbs, but never block players: others move them, so a
barrel in your way would make your own movement unpredictable. What others can do to you instead
(hit you, take what you reached for first) changes `Game::disturbance`, and the corrections it
causes are counted as hits, not mispredictions. Other actors continue their last
movement (`Game::extrapolate` drops their buttons: a guessed shot would appear and vanish). A
`Moved` ends the session: predictor, timeline and everything kept per entity start over for the
new partition, and inputs carry its epoch.

**Signals are shown once, your own at once.** States carry the signals of every tick since the
last one ([*One tick on the server*](server-tick.md)), and signals are never compared: a prediction right on the
world stands whatever the signals were (a line said, an explosion nobody predicted). What your own
predicted ticks emit about what is yours (`Game::prediction_scope`) is shown as soon as it is
predicted, as your movement is; everything else is shown from the server's states, as everyone
else is drawn from them. Each signal has a key (its tick, kind, the entities it is about and its
place among its kind about them that tick) that the same rules make the same wherever the tick is
stepped, so one already shown is not shown again when a replay or a state carries it, and one the
prediction missed is shown when the state arrives (`integra_client::signals`). One predicted and
never confirmed is **withdrawn** once a state shows it never happened (a state carries the signals
of every tick since the one before, so a predicted signal of an earlier tick that none carried did
not happen on the server, Overwatch's rule for predicted cues): what played it once stays played,
what still shows it (a looping sound, a lingering effect, a sound scheduled for later) lets it go,
and the confirmed one that happened instead, if any, is shown as it arrives.

**What the rules emit is all there is to show.** What presentation plays is never found by
comparing the frames it draws: what a client compared would be whichever world it happened to read,
with nothing to tell its own predicted moment from the server's confirmed one or to withdraw a wrong
one. A moment that is the edge of some state (a jump, a landing, a knock-out and coming to, a beast
turning to hunt or beginning an attack, a shot loosed, a kunai planted, a counter catching, harm
taken, a channel at a waystone broken off, even by one who left the world) is emitted by the rules
as a signal like any other, through an edge registered with the schema (`integra_kernel::edge`: a
component compared as each step began and ended, `shinobi_society::cues`: a blow begun, a turn on a
wall); one that is a rule's own doing (a blow landing, a skill used, harm taken, a dodge, a seal
raised, a battle level reached, a tally settled, time going back) is emitted by that rule. A cue
carries the ticks whoever shows it fits to (a blow's carries when it lands and its striker is free,
read off its timeline as it begins: `integra_abilities::Timeline::until`), so nothing works a
move's phases out again. As Unreal's gameplay cues flow from the rules to presentation, a cue goes where what it
is about goes, and one about what is a player's alone (`cues::Felt`) to them alone. What
presentation draws over time from state the rules stamp (a sentry's last shot, a blow, a phase
begun) is that stamp aged on the clock its subject is drawn on, with nothing kept from the frame
before.

**The client replays only on a misprediction.** Each predicted tick keeps, with its command, the
predicted world's snapshot bytes (as `Sections`, [*Work follows change*](server-tick.md)). Each server state
replaces `confirmed` and is compared with the bytes kept for the command it acknowledges: the
server's snapshot is of the client's view (`Game::view`) and the client predicts from views, so both are the same canonical encoding of the
same kind of world, and equal bytes mean the state is exactly what the prediction had for that
tick. Then the prediction stands (`Reconciled::Confirmed`): replaying the pending commands on the
state would compute it again bit for bit. Anything else (different bytes, a tick the server
repeated a late command in, a state acknowledging nothing new) replays the pending commands on a
copy of `confirmed`, as every state used to (made in the storage of the prediction the last replay
replaced, [*Work follows change*](server-tick.md)), and keeps their bytes anew (`Reconciled::Replaced`, with the
prediction it replaced, `Predictor::replaced`, for callers to measure and smooth, and
why: `Miss::Unacknowledged`, or `Miss::Differs` with the sections the prediction had for the
state's tick, of which `World::differences` names exactly what differs: the tick, the id
counter, the entities in one list and not the other, and per column the rows). A
right prediction costs the changed columns' bytes per local tick and a comparison of the columns
whose stamps differ per state instead of re-running every pending tick's rules: in the hamlet (`sasame-hollow`: 10 commands in
flight, a few hundred µs of rules a tick) the headless client's frames (`integra play`) spent
about 7 ms receiving states before and under 1 ms after, and only the few states in a hundred
that really differed there replay. Bytes, not state hashes: equal bytes cannot be a collision,
and the kept sections already hold them. `confirmed` is still restored
from every state, in place (a few µs: what the state changed): the flight recorder and tools read
it.

**What the client does not predict is taken, not replayed.** The client knows only its own
commands: other actors are guesses (`Game::extrapolate`) drawn from the timeline, and in a fight
almost every state says they did something else (their latest command, where it took them), so
byte equality alone would replay nearly every state to change nothing the client draws from its
prediction. A game names the entities a client does not predict for itself
(`Game::extrapolated`, asked of the state and of the prediction). When the comparison fails, the
confirmed world's `World::differences` of the kept sections is taken; if the tick, the id counter
and the list of entities agree and every differing row belongs to one of those entities (alive in
the prediction), their rows are copied from the state into the prediction (`World::adopt`: every
component of each, a column whose rows already agree keeps its stamp) and nothing is replayed
(`Reconciled::Adopted`, with the entities taken). Anything else that differs (the client's own
player, what it spawned, projectiles, the world's resources, a late tick, a spawn or a
view change) replays as before. An adopted row is the state's, a few ticks behind the
prediction's present, and the next local ticks step on from it. The predictor keeps what it has
taken and asks again after every local tick: the moment one of those entities is no longer named
(it came near, a command named it) it rebuilds the prediction from the confirmed world, as a state
that differed in it would have. What may be named is still the game's to bound: Shinobi Society names only other players not engaged with yours (near, within reach of
holding you from sprinting, or trading blows with you: `shinobi_society::prediction`), and its
big-fight bench (`benches/fight/oracle.rs`) plays every client beside a replay-on-any-difference
oracle and counts the local ticks at which the client's own shinobi is not what the oracle has.
The default names none, so every difference replays.

**A stalled link holds the client.** The prediction never runs more than
`Predictor::max_ahead` past the confirmed state: the measured round trip with its jitter, a TCP
retransmission's worth on top and two state intervals, between `AHEAD_FLOOR` and
`AHEAD_CEILING`, so a far player keeps predicting through ordinary jitter and a lost packet. With
that many commands unacknowledged, local ticks stop (nothing is predicted or sent, presses wait)
until a state arrives, and the HUD says the link has stalled. Predicting on would show seconds the server never saw: your own moves, to be taken back
in one jump when the link recovers, and monsters striking you in the present while the timeline,
waiting for states, still draws them where they last stood; and the stuck inputs would reach the
server in a burst its rate limit drops (a session that drops too many is disconnected).

**Lite prediction, and a budget.** On a weak device a replay for every misprediction anywhere
in the world costs more than a frame has. In lite prediction (`integra_client::Prediction::Lite`)
a state is compared only on what is the player's own (`Game::prediction_scope`: in Shinobi
Society its body, what it threw, planted or holds; compared by `World::subset`), and the rest of
the predicted world is brought up to date by a replay at most every `LITE_REFRESH_SECONDS`. A
replay is the same in both modes, so what is in scope is predicted exactly either way. A state
is judged cheapest first: every byte the same (confirmed); in lite prediction, the scope the same
and the rest not due a refresh (confirmed, nothing compared beyond the scope); only extrapolated
rows differing (adopted, in either mode, which brings the rest up to date as a refresh would);
else a replay. A replay
may also be given a time budget (`Predictor::set_replay_budget`): one that runs over it (by the
clock, as it goes) replays what fits and drops the rest of the pending commands from the
prediction (they are still on their way, and a later state acknowledges them) instead of
stalling the frame into a spiral of late frames, late commands and more replays; the rebuild a
local tick makes when something adopted becomes engaged is the same replay, with the same budget. Both are off by
default (`integra_client::Settings::default`: full prediction, no budget): a replay cut short
snaps the player back, worse than a slower frame for anyone not short of CPU, so they engage
only when asked. `Predictor::replay_cost` says what replays cost either way; the page's shell
sets the mode and the budget (`prediction(mode, budget_ms)`: `"lite"`, `"full"`, or `""` for the
default; a budget of 0 for none) and reports them, for the client's auto-quality to build on.
In the browser a message's arrival time is its event's own time stamp (when the browser queued
it), so a busy main thread makes neither round trips nor states look late.

Monsters (`shinobi_society::npcs::monsters`: territorial bosses that hunt players) are rules like any
other, stepped in every client's prediction too, but drawn from the timeline like other players:
a monster acts on what *it* sees, which can be someone your view leaves out, so its predicted
present can be wrong where the authoritative past never is. It acts on nothing else: out of its
sight a quarry is where it last saw them (`Monster::last_seen`), so a monster, which is never
hidden from a view (it is the place's, not a player's), gives away nothing a player hides from it,
and a client predicts it rightly while neither sees its quarry. What they do to you arrives as a
knock, which `Game::disturbance` counts as a hit. Players pass through them as through props, for
the same reason: your own movement stays a function of your own commands. Their rules move them in
steps as well as strides (a ledge stepped up onto in one tick, a floor settled onto, a block that
rises round one putting it out of the way), which played back as they are would pop a beast up and
down as it runs over rubble. The client eases those out as it draws them (`integra_client::Steps`):
over the tick a step is taken in, a monster moves only as its velocity took it, and the rest fades
in as a `Smoother`'s correction does, read against the timeline's clock so it does not depend on
the frame rate. A respawn still snaps.

The build ghost is the same idea: `structures::placement` is one function, run by the rules when a
site is placed and by the client every frame for the green or red ghost, so the ghost is green
exactly when the server would accept.

Aiming a skill is the same idea again (`shinobi_society::aiming::targeting`). An aimed skill's key never
reaches the rules: the client arms it and previews it every frame with the rules' own arithmetic (a
projectile stepped tick by tick through the very obstacle checks `combat::projectiles::projectiles` makes, an
element's area and pushes as `skills` computes them, Earth Wall through `structures::placement`),
so the lane ends where the shot will and the footprint is green exactly when the wall would rise.
Confirming sends the press, aimed as at that instant, in the next few commands (one late command
still leaves a press for the next to carry); a use the preview refuses is not sent at all. The rules
see an ordinary press, so recordings, replays and bots are untouched. The renderer draws the
preview as guides (`integra_render::GuideMesh`: generic lanes, discs, shells, holograms and glyphs,
draped over a ground the caller describes), in one look for every skill (`games/shinobi-society/web/src/combat/aiming.rs`).

**Rate control** decides how early commands reach the server. The client keeps the server's
`buffered_ms` for the last second and nudges its tick rate so the *worst* of them is a few ms
(`TARGET_BUFFER_MS`): any more is input latency for nothing, any less and a late command makes the
server repeat one, which mispredicts your own movement. It speeds up as soon as recent margins run
short and slows down only after a whole window of slack (`BUFFER_SECONDS`, however many states
that is at the session's rate), gently, except when the server reports a deep queue
(`DEEP_QUEUE` beyond the state interval): then it backs off at once, up to `MAX_BACKOFF`, to
drain it within `DRAIN_SECONDS`.

The screen shows two timelines at once (`integra_client::view`):

- **You, and every orb, in the predicted present.** Your own movement is predicted exactly, so it
  responds instantly; a `Smoother` interpolates between local ticks and eases any correction out
  instead of snapping. Orbs fly straight, so the prediction has them right.
- **Everyone else, slightly in the past.** A `Timeline` buffers authoritative states and plays
  them back between two real states, so other players are never guessed and never jump back. Its
  delay is measured, not assumed: it plays tick `k` at `k · period + D`, where `D` is the latest
  any state arrived over the last 1.5 s, plus one tick (interpolating needs the next state), plus
  a small margin. A steady link costs one tick of buffer; jitter costs exactly as much as it
  measures. When a state is later than anything in the window, the clock waits and then catches
  up gently rather than jumping.

**Which clock is a property of the entity.** As Unity Netcode's predicted and interpolated ghosts
are, it is decided once, never where something is drawn (`integra_client::present`): the game's
presentation says which entities are interpolated (`Present::interpolated`: in Shinobi Society other
shinobi and monsters, `games/shinobi-society/web/src/present.rs`), which body an actor plays and
which others it drives (`Present::avatar`, `Present::inhabited`: a possessed beast), and the rest is
drawn in the predicted present a frame `alpha` through its tick. One accessor answers for every
entity, the `Frame` a session hands its drawing each frame: which clock it is on, the world it is
read from, where it is drawn (smoothed, interpolated with teleports snapped and steps eased, along
the rules' own trail between coalesced states, or back along its flight), a value between its two
states (a beast's phase), and how long ago something happened as it is drawn. A tick stamped by the
rules becomes an on-screen age on its entity's clock: above all the start ticks of a move's phases,
which a `Timeline` stores as facts rather than counting down ([*Moves as data*](../../ARCHITECTURE.md)), so a blow, a
charge's release or a beast's collapse is drawn as far along as its figure is, from the tick its
phase began, however late it was first seen. A signal's age is on the clock it is shown on: the
predicted present's for the player's own, else the clock of what it is about. A game whose rules
keep their own time (Shinobi Society's map time, which stands still while its world does: what a
`Timeline` counts in) says so once (`Present::time`), and the frame turns those ticks into seconds
in one place (`Frame::shown_age` for what one body did to another, at once if it is the player's
else `Frame::behind` later; `Frame::time_age` for a body's own phase, on its clock), never in the
layer that draws them. Ages
count from the tick drawn: a world at tick `T` is drawn at `T − 1 + alpha`, so what the step from `t`
emitted is 0 old as that step is drawn. What was shown happening is kept for a while
(`integra_client::History`) and asked of on those clocks: each signal comes **due once**, as the
clock it is shown on reaches it, so a sound or a burst of sparks plays as the figure it is about is
drawn doing it; and "the last blow on this body" is asked as of the tick that body is drawn at, so a
figure in the past is never drawn with a blow from its future.

**A session is the engine's, whole** (`integra_client::ClientSession`): the fixed-step loop (a
tenth of a second of owed ticks at most, the time let go while the link is stalled), every command
told when the timeline drew everyone (lag compensation), the smoothing of the player's own bodies
followed from body to body, every state buffered and only a frame's newest reconciled, corrections
classified as mispredictions or disturbances (`Game::disturbance`), on-screen jumps counted, and
the history released each frame. A game supplies its commands and its `Present`.

**What is kept per entity forgets by itself** (`integra_client::EntityMap`): what presentation
keeps from frame to frame per entity is swept each frame against what the frame draws from (its
worlds, and an era the driver moves on whenever another world comes: a move, a screening, a replay
sought elsewhere), entries made on first sight, so no feature lists a world change to forget.

**Aiming.** The camera sits behind and above you, so the line through the crosshair and the line
a shot flies from your muzzle differ. The client casts the crosshair ray against the level and the
other players as drawn (`shinobi_society::aiming::aim`), skipping anything between the camera and you, and aims the
shot from the muzzle at the point it hits (or 60 m out); the quantised direction is the command.

**Lag compensation.** Others are drawn a one-way trip plus the timeline's buffer in the past, while
your commands reach the server just in time for its present, so a shot struck in the present would
have to lead every figure you aim at. Instead each command carries the tick the timeline drew
everyone else at (`Input::seen`), and the rules keep where every player and monster was as each of
the last ticks ended, as many as the levels' tuning says (`Tuning::lag_depth`, in
`data/levels/tuning.json` and a level's own `tuning`; a fixed-size trail holds at most
`lag::CAPACITY`, and a level asking for more is refused as it loads) (`shinobi_society::combat::lag::Trail`,
the engine's `integra_spatial::History` ring: world state, so recordings, replays and the prediction strike alike, and redacted from a view with
the rest of a player out of sight). A projectile keeps how far behind its tick its thrower saw (at
most one tick less than that depth: past that it leads the rest itself) and meets players and
monsters where they were that long before
each tick it flies; walls, props and the ground it meets in the present. The aim preview flies the
same way, and the strike's choice of whom to go for reads the same past (its lunge and contact are
bodies meeting now, and so is its cut: measured against rewinding it in the game's
`docs/combat/lag-compensation.md`). Sentries, agents and bots in the server's present say nothing and strike in
the present; a bot behind a simulated link says how far behind it saw, as a client does. The cost is
the target's: a moment after stepping out of a shot's way, it may still meet them where they were.
A client that claims to have seen further back than it did gains at most that depth.

**The camera among walls.** That camera is placed for open air; indoors, in a tunnel, under a
roof, its place is in the wall or outside it. The client fits it into the room around you every
frame (`integra_camera::Rig` among the game's `aiming::camera::Space`, presentation only): a ball
as wide as the near plane swept against what the rules collide with (the world's blocks, the
town's standing pieces, the ground through its matter, so that what was dug is room) and open
water, trunks let between you and it but never stood in. The look point rises only as far as the ceiling lets it; the boom from it
stops short of the first thing it would touch and of anything that would hide your head, closes
in at once and opens out gently after a hold, and sweeps a moment ahead (where you head, where
the view turns) so walls are eased into rather than snapped to. Cramped, it frames you closer:
the look point comes down towards your shoulders and over to the side with more room, so you
stay in the picture and off the crosshair. The line of sight keeps the open-air camera's
direction, so the crosshair still points where you aim, and shots, the selection and the soft
lock cast from the camera this places, the one drawn. In the open it is the camera it always was.

Historical measurement with a 60 fps client against the real server logic, 3 bots, 30 s:

| 40 ms + 0..25 ms each way | 30 Hz, fixed delays (before) | 60 Hz, measured delays (now) |
|---|---|---|
| others drawn behind the server | 168 ms | 85 ms |
| your command reaches the server after | 100 ms | 83 ms |
| on-screen jumps (others / you) | 0 / 0 | 0 / 0 |
| mispredictions of your movement | 0 | 0 |
| timeline waits | 0 | 0 |

On a good link (5 ms + 0..3 ms) others are drawn 26 ms behind (was 108 ms) and commands arrive
after 17 ms (was 50 ms). Drawing others from the prediction instead would show ~100 visible jumps
of up to 3.5 m. The browser HUD shows the same quantities live (ping, commands in flight,
mispredictions vs. hits, the server's input margin, others' delay, waits, on-screen jumps); for
testing, `integra-server --sim-latency-ms 40 --sim-jitter-ms 25` puts any browser on such a link.
