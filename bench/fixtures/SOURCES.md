# The bench's fixtures: `bench/fixtures/`

The inputs the engine's own cases read (`src/fixture.rs`): the bench owns them, so its arenas and
guards build and run without any game. Each is a snapshot of real content taken from Shinobi
Society's data on 2026-12-13 (repository commit `639aef5b3`), copied unmodified unless said
otherwise, and kept as it is when the game's own copy changes: a case's workload only changes on
purpose (re-run, re-ratchet; see `docs/architecture/performance-guards.md`). Where it came from
and on what terms:

| File | Read by | Taken from | Terms |
|---|---|---|---|
| `characters/body.glb` | `mesh.gltf` (the whole import), `anim.*` (its 28 joints are the skeleton) | `games/shinobi-society/data/characters/base/body.glb`: a sculpted human body built from MakeHuman / MPFB2 data (skinned, 45 sparse int16 morph targets, six embedded images); its ledger is that folder's `SOURCES.md` | CC0 1.0 (MakeHuman's and MPFB2's data; none of their code) |
| `characters/motion/walk.json`, `jog.json`, `run.json` | `anim.*` | `data/characters/motion/`: one cycle each of CMU Graphics Lab Motion Capture Database subjects 35/01, 35/17 and 127/06 (the frames that folder's `SOURCES.md` names), in integra's clip format | CMU's terms: free for any use, including inside products sold; the data may not be resold on its own. Here as excerpts inside the engine's bench, never as a dataset |
| `characters/motion/idle.json`, `leap.json`, `run-leap.json` | `anim.figure` (the gait's idle and jumps) | `data/characters/motion/`: keyframed by the project (original) | the project's own |
| `characters/actions/carry.json` | `anim.figure` (the action a third of the figures hold) | `data/characters/actions/carry.json`: keyframed by the project (original) | the project's own |
| `characters/gait.json` | `anim.figure` (the gait style: cycle speeds, lean, cuts, foot IK) | `data/characters/gait.json` | the project's own |
| `characters/actions.json` | `anim.figure` | `data/characters/actions.json`, cut to its one `carry` entry | the project's own |
| `fonts/SasameSerif-Bold.ttf` | `ui.text` | `data/ui/fonts/SasameSerif-Bold.ttf`: Lora 3.021 Bold by Cyreal (<https://github.com/cyrealtype/Lora-Cyrillic>), subset to Basic Latin, Latin-1, Latin Extended-A and common punctuation, hinting dropped, renamed (a Reserved Font Name may not name a Modified Version) | SIL Open Font License 1.1, in `fonts/OFL.txt` beside it with its copyright line: may be bundled and redistributed, not sold on its own |
| `terrain/valley.json` | `terrain.*` | `data/terrain/wood-valley.json`: a biome recipe (shape, erosion, water, moisture, zones, cover, scatter) | the project's own |
| `terrain/pine.json` | `props.tree` | `data/terrain/props/pine.json`: a tree recipe | the project's own |
| `vfx/ramps.json`, `vfx/textures/smoke_puff.json` | `vfx.records_*`, `vfx.expand_*`, `vfx.seek_10k` (the synthetic emitter's colour ramp and flipbook) | `data/vfx/ramps.json`, `data/vfx/textures/smoke_puff.json`: a ramp library and a flipbook's description (its layout and timing; no image is read) | the project's own |
