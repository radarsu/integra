# Seeing what the player saw

The client's own records (flight log, journal) that show what a player's screen showed, which the server's recording cannot.

The server's recording replays the world bit for bit, but not a player's screen: where the
prediction put you, where the timeline drew the others and the monsters, a state that came late,
a correction that snapped you back, a stalled link, a pipeline the GPU refused. Those live on the
client, so the client keeps a **flight log** (the engine's `crates/web/src/flight.rs`, with what
any client writes in it: the frame's laps and its layers' costs, the netcode's summary, corrections
and cues, what looks wrong, `flight::anomalies`, read through the client's own names for its
events, `anomalies::Vocabulary`, when the log and the journal go to the server, `flight::Reports`,
the pictures of the last moments, `flight::shots`, and the frames' pace; what each line holds of
the game, and what it calls its kinds of thing, is the game's): a
header (game, schema, commit, tick rate, who played where) and a line per frame with the ticks
predicted and confirmed, the link (in flight, margin at the server, round trip, stalled), the
command sent, you as predicted, confirmed and drawn, everyone else and every monster as drawn and
as last confirmed, the camera, and the frame's events: each state's arrival (its bytes on the
wire, its wait for the frame, how the server says it travelled, and what reconciling it took: the ticks replayed, their
cost and why), corrections with their cause (`misprediction`, or a `disturbance` the game said no
prediction could know), now and then a `net` summary of the link and the netcode (`flight::network`), on-screen jumps,
sign-in and moves, ops and their answers, GPU errors (`Renderer::capture_errors`: on the web wgpu
reports them to nobody, so a shader the browser refuses is otherwise only a black canvas). A browser
keeps the last minute and sends it on F8 (`POST /api/flight`, as the signed-in player; the server
keeps it next to the session's recording); `integra trace` reads it like a recording.

A game's client can also run **without a browser**, as Shinobi Society's does. Its `App` asks little of
its page, and the modules that ask it (`input`, `net`, `assets`, `loading`, `platform`, `login`,
`hud`, `chat`, `progress`, the creator's form) each have a native twin with the same interface
(in a browser `net`, `loading` and `platform` are `integra_web`'s):
controls a script holds, a WebSocket on a thread of its own (with added latency on demand), files
read from the page's own folder, forms and panels as plain data the driver fills and reads. Everything
else, prediction, timelines, animation, effects, the HUD and the renderer, is the code the browser
runs. Its `integra play`
draws it into an image on the GPU, takes pictures when asked and writes the flight log as it goes,
so an agent can play, look and measure where no browser can keep up (a software-rendered headless
Chromium manages a frame a second).

## `replay-client --layers`

A game's `integra replay-client <journal>` (Shinobi Society's, the example here) lives a page's
journal again in the same client, headless,
and draws the frames asked for (`--shots`, `--shots-every`, every mark). With **`--layers`** each
of those pictures also says what is on screen as data, for a tool that must read a take rather
than look at it (a motion capture, say). The renderer is made with
`Settings { tags: true, layers: true, .. }` (again after a `context_restored`): the tags image
and the picture's layers ([*Tags*](tags.md)). The tags are `High` only: below it the
replay fails before writing anything, with the renderer's error (`` `Settings::tags` is off:
nothing keeps what this reads ``).

**Who is tagged.** Only while the renderer has its tags on (never in a browser: there no frame is
marked and no table made) and only on frames drawn, the client keeps a tag table
(made once the frame is assembled): one entry per thing drawn, its tag its index plus one, every model of it and every vertex of its
guides carrying that tag. `kind` and `name` are:

- `figure`: a character, per entity, all its models (body, what it wears and holds), named as the
  game knows its character; `own` says whether it is yours.
- `monster`: per entity, its models as the game marks their owners, named by its kind.
- `prop`: per entity, a prop drawn as its model, named by its kind; a model the props drew
  without one is the one `props` (a prop drawn as a box or sphere while its model loads is not
  tagged).
- `model`: a layer's models (`layers::Layers::draw`), per layer and per entity `Owners` marked
  them with (the entity absent where none did), named as the frame's costs name the layer
  (in Shinobi Society `kunai::Planted`, `laden::Gear`).
- `guide`: per source, its vertices: each layer's (named as above) and each the app draws itself
  (in Shinobi Society `monsters::telegraph`, `crosshair::lock_mark`, `hitboxes::draw`,
  `furnish::guides`, `aiming::draw`).

A thing is followed from frame to frame by its kind and entity (a figure, a monster, a prop) or its
kind and name (a guide, a layer's models with their entity if any), never by its tag
(the tracker). It **enters** once it has covered at least 0.0005 of the picture
on 2 drawn frames in a row, and **exits** after 2 drawn frames in a row under half that or
absent; in between it stays as it was. The frames stepped over are the pictures the replay
writes, one after the next (a capture draws every frame of its window).

**What is written**, in `--out` beside the replay's own report, flight log and pictures:

- per picture, besides `frame-NNNNNN.png` (`mark-NNNNNN.png` at a journal mark), the same name
  under `world/` (the world before the UI, RGBA8 sRGB), `ui/` (the UI alone: straight alpha,
  sRGB, fully transparent where there is no UI) and `tags/` (false colour: each thing a bright
  colour of its own, chosen by its identity so the same from frame to frame, guides over models,
  black where nothing tagged is). All four are the picture's size.
- `client.audio.wav`: what the player heard, the whole session (16-bit stereo, 48 kHz), rendered
  in step with the journal's clock from the first frame the client ran (its header kept whole as
  it grows). A page that played silent (`?sound=off`) has none. The sounds are the recordings in
  the `www/` given (`assets/sounds/`, `integra-assets sound pack`), which must be the very files
  the page played with, as every asset must for a replay to hold: a page that had none heard
  nothing of the world, and a replay given some it did not have goes another way.
- `frames.jsonl`: one line per picture, in order.
- `report.json` gains `"layers": {"frames": <lines written>, "frames_jsonl": <path>, "audio":
  <path, or null where the page played silent>}`.

**A line of `frames.jsonl`**, the contract a reader holds to: here frame 506 of a capture of the
Great Cleaver's mashed string, the first swing's danger arc just in (two of its five `visible`
entries left out; the file writes each object's keys sorted, shares to 5 decimals, fractions to
3, metres to 2, the camera to 3 and its field of view to 4):

```json
{
  "frame": 506,
  "t_ms": 21242.1,
  "tick": 2654,
  "audio_sample": 1006359,
  "input": {"aim": [1036,-1398,-32720], "aim_distance": 234, "buttons": 2, "move": [0,0], "target": 18446744073709551615},
  "camera": {"eye": [-10.995,6.323,92.673], "fov_y": 1.2217, "target": [-11.69,5.141,88.915]},
  "size": [960,540],
  "visible": [
    {"bounds": [0.27,0.57,0.749,0.776], "centroid": [0.509,0.671], "kind": "guide", "layer": "over", "name": "danger::Danger", "pixels": 19857, "region": "bottom", "share": 0.0383},
    {"bounds": [0.421,0.628,0.604,0.902], "centroid": [0.498,0.75], "distance_m": 3.48, "entity": 13, "kind": "figure", "layer": "stands", "name": "attacker", "own": true, "pixels": 8656, "region": "bottom", "share": 0.0167},
    {"bounds": [0.479,0.437,0.518,0.635], "centroid": [0.502,0.532], "distance_m": 5.86, "entity": 11, "kind": "figure", "layer": "stands", "name": "dummy", "own": false, "pixels": 1839, "region": "center", "share": 0.00355}
  ],
  "events": [{"kind": "guide", "name": "danger::Danger", "region": "bottom", "type": "enters"}],
  "caption": "guide danger::Danger bottom 4%; you bottom 2%; dummy center 0.4% 5.9 m; guide crosshair::lock_mark center 0.2%; Barrel center 0.10% 13.5 m",
  "layers": {"full": "frame-000506.png", "tags": "tags/frame-000506.png", "ui": "ui/frame-000506.png", "world": "world/frame-000506.png"}
}
```

- `frame`: the journal's frame number (`f`), as the picture's file is named; `t_ms`: the page's
  clock at that frame (the journal's `t`, ms); `tick`: the predicted tick the frame drew (the
  flight log's, null without a world).
- `audio_sample`: how many sample frames `client.audio.wav` holds once this frame was drawn: the
  frame's moment in the sound is `audio_sample / 48000` s into the file, which is `t_ms` less the
  journal's first frame's `t` (to within a few samples). Null where the page played silent.
- `input`: the command the frame sent, as the flight log has it (`move`, `aim`, `aim_distance`,
  `buttons`, `target`: an entity, 18446744073709551615 for none, past what a double holds
  exactly).
- `camera`: the camera as drawn (shaken and kicked): `eye` and `target` in world metres, `fov_y`
  in radians; null for a frame drawn without a world.
- `size`: the tags image's width and height (the pictures').
- `lock`: the entity the camera is held onto (null: none); `ground`: how high the ground under your
  feet is (metres; null: nobody of yours in the world). For whoever judges the take (`review.md`).
- `visible`: everything the frame's tags image shows, from the first frame a thing is drawn and
  however small (the enter and exit rule is for `events` alone), largest share first (ties by
  identity), each:
  `kind`; `entity` (absent where none); `name`; `own` (figures only); `layer` (`stands`: a model
  surface nearest the eye; `over`: a guide drawn over the scene); `pixels` it covers and their
  `share` of the image; `bounds` `[x0, y0, x1, y1]` and `centroid` `[x, y]`, fractions of the
  image (0..1, y down, the box's ends exclusive); `region`, the cell of a 3×3 grid its centroid
  is in (`top-left`, `top`, `top-right`, `left`, `center`, `right`, `bottom-left`, `bottom`,
  `bottom-right`); `distance_m`, from the camera's eye to where it is drawn (a figure's,
  monster's or prop's box centre; a layer's models, the middle of their origins; absent for
  guides). A thing drawn under several tags (a guide drawn in pieces) is one entry, its pixels
  summed and its box round them all. A guide's pixels are all those its look covers by at least
  one 8-bit level, its faint fill too (`tags.md`): a danger arc drawn as a bright rim over a
  barely tinted fan covers the whole fan.
  Every thing has its `colour`, `[r, g, b]`, in the tags' picture. A figure or a monster has more,
  what a reader cannot tell from pixels: `at`, where its middle stands (metres); `head`, where its
  head is in the picture (fractions, past 0..1 when it is out of it, null behind the eye); `foe`,
  that it hunts you; `attacks`, that it winds up or strikes; `inside`, whose drawn body its trunk
  is in and how far the shortest way out is (`{"entity", "depth_m"}`, absent where none). A game's client hands these
  in with its tags; one that does not leaves them out.
- `events`: what entered on this frame (largest first) then what exited, each `type` (`enters` or
  `exits`), `kind`, `name`, `entity` (absent where none) and `region` (an exit's where it was last
  seen).
- `caption`: `visible` said in a line, at most 8 things joined by `; `, each its name (`you` for
  your own figure, `guide <name>` for a guide), its region, its share (whole percent from 1 %,
  one decimal from 0.1 %, else two) and its distance where it has one and is not you. Empty on a
  frame with nothing tagged in it.
- `layers`: the four pictures' paths, relative to `--out`.

**What it costs.** On the CPU renderer (lavapipe) at 960×540, the window of that capture (114
pictures, every other frame, so 232 frames drawn) took 2.15 to 2.56 s a picture with `--layers`
against 1.87 to 2.14 s without, beyond the 20 s the replay takes drawing none of them (two pairs
of runs on the same journal, the machine otherwise busy): some 0.3 to 0.4 s, 15 to 20 %, more a
picture, for the tags pass on every frame drawn, the three images read back, the table and its
facts, and three more PNGs written. Without `--layers` nothing of it runs: no frame is marked and
the renderer has neither setting on.
