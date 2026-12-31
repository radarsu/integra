# The engine's packages

The whole engine, written in [Blood](https://blood-lang.org): from the kernel to the renderer, the server, the
browser client and the command-line tools. The package in `x/` is `ig.x`. `../ARCHITECTURE.md` and
`../docs/architecture/` describe the mechanisms.

## Working on it

```sh
../scripts/blood-compiler/build.sh ~/blood   # Blood itself: its release with two patches (that folder's README.md says why);
                                  # put ~/blood/blood on the PATH. It links with clang and lld.
blood check                       # types and ownership, the whole workspace: about a minute
blood test math/ray.blood         # a file's tests; `blood test kernel` a package's; add --release for the golden sweeps
                                  # (not for net, protocol, data, host and web: their fuzz tests run in the interpreter)
blood lint                        # nothing but advice, and what only a game would use (`unwired_export`)
blood build ig.cli.tool.main --release --lto thin -o integra      # the tools, for the toy game
scripts/wgpu-native.sh            # once a computer: the library `ig.gpu` draws with outside a browser
scripts/faults.py math            # which planted faults no test catches (../docs/architecture/faults.md)
uv run scripts/bench.py --quick   # this checkout against another revision, the same work on the same inputs (bench/)
demo/play.sh                      # builds a whole game and has two people play it in headless browsers
demo/play.sh --serve              # the same on http://127.0.0.1:8080, for you to play
```

- Editing or checking while a test runs makes the test "superseded": refused, not failed. Run it again.
- An executable wants `--lto thin`: without it calls between packages are not inlined, and some kernels take twice as
  long.
- On WSL, where `/dev/dxg` is the host's GPU, run what renders through `gpu-run --cpu --` or `../scripts/soft.sh`.

## The packages

[The engine's table](../README.md#architecture) says what each is.

`ig.model` also holds the PNG, JPEG and SVG codecs, `ig.ui` the flexbox layout. Dependencies from outside: ten packages
of Blood's own repository, and wgpu-native.

## How it is made

- **State is a struct of columns.** `World<S>` holds a game's own struct of `Column<T>` and `One<T>`, so there is no type
  erasure, no component registry and no query by type: a rule names the columns it touches. See [the kernel](#the-kernel).
- **A game is a value**, `Game<S, C>`, that drivers hold beside its worlds; hooks are fields.
- **Hooks are handed the game's data.** A stored function captures nothing and there are no statics, so each hook of
  `Hosting`, `Founding` and `Toolkit` that is asked of no world takes the game's atlas (`game.rules.atlas`: definitions,
  settings and the tables made of the data, no entities) as its first argument. Ask them through `Hosting.builds`,
  `takes_profile`, `takes_record`, `Toolkit.command` and `commands`, which take the game. `ig.server.Title.hosting` and
  `observed` are handed the game itself, for what of them comes from its data.
- **One portable version of each kernel**; x86-64 and wasm32 come from the compiler. Where a loop wants a different form,
  `std.os.target()` picks it.
- **The GPU is recorded, then run.** `ig.gpu` writes words into a stream which wgpu-native, WebGPU or WebGL2 plays at
  submit, so a renderer's frame allocates nothing and costs the caller little.
- **The network is one loop**: non-blocking sockets by number in one thread, no async runtime, no task a connection.
- **The shaders are WGSL**, in `render/shaders/wgsl`.
- **Arithmetic traps.** Integer overflow stops a program here in every build.
- **Presentation keeps to the engine's own `sin` and `exp`** too, never the platform's.

### Not there

- Nothing here has run on a real GPU, in a browser with WebGPU (its pages ran on WebGL2), or on Windows: the server
  compiles for Windows, and was neither linked nor started there.
- The cryptography (Blood's `std.crypto` and `tls`, and what `ig.net` adds to them) has been audited by nobody. QUIC
  has no Retry, no 0-RTT and no ECN.
- `ig.font` reads TrueType outlines: no CFF, no WOFF, no variable fonts, no Arabic or Indic shaping.
- `ig.model`'s SVG has no text, patterns or filters, and refuses them by name.
- A graphics driver that resets while wgpu-native submits ends the program.

## Keeping it right

**Same bits.** Whatever the simulation, generation or a file format depends on returns the same bits on every target and in
every version, unless the change says otherwise. `<package>/golden_tests.blood` runs a seeded sweep and asserts a FNV-1a
hash of each function's answers. When a hash differs, hash the steps apart until the one that differs is found. Pictures
and presentation are compared within a tolerance, which the test says.

**Goldens.** What never changes by itself (inputs drawn from a seed, a package's own files) is held to a hash in the
test or to `<package>/testdata/golden.txt`: nothing writes those, and a change of them is a decision. What follows the
game's data or the engine's shaders is a snapshot of our own, `<package>/testdata/game.txt` (`cli/testdata/regions/`,
`render/testdata/shaders.txt`, `model/testdata/anim/game.txt`, `model/testdata/vector/game.txt`): it says that something
changed, not what is right. After a change that was meant, write it anew and read the difference:

```sh
GOLDEN=write blood test settlement --release --show-output    # says each line that went and came
```

A test hands its lines to `ig.seq.hold` (`seq/golden_tests.blood`) under the word they begin with, so tests that share a
file write their own lines only.

**Tests** are few, each for a bug seen or a rule a likely change would break unnoticed, in `<file>_tests.blood`: one that
catches no real bug within 21 days is deleted. What must hold though it never broke (a password, a store's erasure) is a
planted fault, `ig.math.fault("package.name")`, and some test must fail when it is planted.

**What stays out**: twins of a kernel for one target (one portable version; `std.simd` where measuring says so),
re-export layers, builders and newtypes nothing asked for, and comments that explain LLVM or V8.

**A bug in Blood** gets a minimal repro and an issue in `anomalyco/blood`; the way around it here says nothing of it
unless the code would look wrong without.

## House style

- `namespace ig.x` heads each file, a `///` doc above it saying what the file is for. `pub` on what
  other packages use, `priv` on every other `fn`, `struct` and `const` (bare is public today). A
  sibling file can call a `priv fn helper`, but not a `priv fn Type.method`.
- Points are `ig.math.Vec2/Vec3/Vec4` with methods (`a.add(b)`, `a.scale(s)`, `a.add_scaled(b, s)`,
  `a.dot(b)`), never `[f32; 3]`. Triangles are `ig.math.Triangle`. Vec2 and friends write themselves
  as `[x, y]` in JSON.
- The rules and generation use `ig.math.sin/cos/tan/atan2/exp/ln/powf/hypot` (the same bits on every
  target); so may presentation.
- Lines up to 120 columns, methods on types rather than free functions, enums rather than pairs of
  `bool`s, names spelled out.

## Blood, as this engine found it

- No operator overloading, no `dyn`, no imports, no `as`: `x.to_f32()`, `ig.math.Vec3`. Inside
  `Rng.unit`, a bare `unit(..)` is `Rng.unit` itself: write `ig.math.unit(..)`.
- **Closures** are passed directly at a call and never stored; plain `fn(..) -> ..` pointers can be
  stored in fields (`let f = s.run` then `f(mut w)`). A closure cannot name a failure set.
- **Dispatch** over kinds is an `enum` and a `match`, or a struct of `fn` pointers.
- `self` is a keyword; a method's receiver has any other name. A function cannot return a `mut T`;
  it can return a mutable `[T]`, take a closure `(mut T) -> R`, or work by index.
- A trait's function cannot have `needs`: let it say what is wanted, and do that outside (`ig.server.Title.holds`).
- Traits have no supertraits: bound at the use (`<T: Point + std.Copy>`). `Vec<T>[i]` of a generic
  Copy `T` is a view: `.clone()` it to keep it. Structs with no `Copy` move; `Clone` is built in.
- `[]` needs a type (`let v: Vec<T> = []`); `Vec.filled(n, x)`, `slice.to_vec()`, `v.view_of_mut()`
  for a `mut [T]`, `v.try_pop()` for an `Option`. Fixed arrays: `[0.0; N]` with a typed `let`.
- Integer `+ - *` trap on overflow in every build: `@overflow(wrap)` on a hashing function, or
  `.wrapping_add`. Indices are `u64`; `for i in 0..n`. Float to integer saturates, NaN to 0.
- `f32.min/max` ignore NaN and order `-0 < +0`, which costs a few instructions: in a hot loop write
  `if a < b { a } else { b }`. `round` is half away from zero. No multiply-add is ever fused.
- A `const` can be computed by a function with loops (tables). `@cold` already implies not inlined.
- `match` arms that make text need one type: `"ok".clone()` beside an interpolated `"at $x"`.
  Bind a `try f()` before matching on it. Parenthesise closures in `if`/`while`/`match` heads.
- **JSON** is `@derive(std.Json)`, read by its header `@std.Json(deny_unknown_fields,
  rename_all: "snake_case", tag: "type", transparent: true)`, field `@std.Json(default: true, rename:
  "x", omit_empty: true, flatten: true)`, a declared default (`speed: f32 = 1.5`) fills a missing key,
  and enums are externally tagged. Not derived: a variant with two or more *positional* fields (name
  them), fixed arrays (`ig.math.get_floats`/`put_floats`) and untagged enums (write the four functions
  of `impl std.Json`, looking at the first byte; `math/json.blood` shows one). A variant
  with one positional field derives as `{"Name": {"0": …}}`, not `{"Name": …}`: write its
  functions by hand too (`setpieces/text.blood`).
- Bytes: load from a `[u8]` (`std.bytes.load_u32_le(b, at)`), build with `std.bytes.Bytes`, store with
  `v.put_u32_le(at, x)`.
- C libraries are called through `extern service`; every C symbol is listed in the manifest's
  `ffi.symbols`, your own `@export`s included. See `blood guide ffi`.
- `blood guide list` names the guides; `blood map --sig 'std.text.*'` prints signatures.
- **Generic code and views.** For all the compiler knows a generic value holds a view of whatever it met:
  "`w` borrows `input` here", "the result borrows param 0". Bound the type parameter `std.Storable` (it
  holds no views) and the refusal is gone. A copy out of a column in generic code is `Pod.own(x)`.
- A generic struct that holds a `World<S>`, a `fn(World<S>, ..)` and a type that holds itself (`std.json.Value`)
  counts as a view whatever its bounds, for other packages only: they cannot take one in and hand it back. Keep the
  recursive one as text (`Part.listing` of `control/directory.blood`).
- One call cannot lend `w` whole and `w.state.x` too: write a function of just the fields it touches
  (`land(was, w.state.bodies, mut w.signals)`) and call it with them.
- Only a named, non-generic function can be kept as an `fn` pointer, and nothing generic over `fn`
  pointers moves out of a parameter: keep them in one place and name them by index.
- In generic code call a trait's function by the trait's name (`EventKey.id(key, bank)`): `key.id(..)` is refused as
  soon as any other package has a trait with an `id`.
- Generic methods in traits cannot be called statically: use a struct of `fn` pointers. A generic trait's functions can,
  by the trait's name and the type (`Culled.spheres<T>(list, at, by)`).
- `region`, `self`, `copy` and `test` are taken. `Map.lookup(k)` is the `Option` one, `Map.get` fails.
  A closure passed last goes after the call: `f(a, mut b) { x, mut y => .. }`, with no parameters
  `f(a) { now() }`. Test helpers of one package share one namespace: name them after what they test.
- `blood build` leaves out files named `*_tests.blood`, `*_test.blood` and `*_spec.blood`: nothing a program uses goes in one.
- **Inlining.** `@inline` is a hint, and few of them are followed: write `@inline(always)` on whatever a hot loop
  calls. Every hint of the engine made strict at once: `play.fire` 0.64 of the time on the web, `play.paths` 0.65,
  `ecs.spawn` 0.7, `mesh.gltf` 0.54 natively and 0.76 there; over all cases 6 and 3% less, for 4% more code. It
  loses where a long scalar function lands in a loop that V8 then runs out of registers for: the polynomials of
  `math/elementary.blood` and `math/power.blood` keep the hint (`vfx.*`, `shown.synth`: 10 to 14% slower with them
  strict), and so do `march`, `crossing` and `Land.surface_at` of the terrain (`terrain.raycast`: 26%).
- A closure given to an inlined function is still called each time, its answer passed in memory: a trait's function
  marked `@inline(always)` is not (`ViewCull.cull`: 76 to 61 µs).
- A value handed back as an `Option` that nobody reads is copied all the same: offer the caller one that answers nothing
  (`Column.forget` beside `Column.remove`: `ecs.despawn` 40 to 29 µs).
- `v.push` checks its capacity each time: reserve, then write blocks, where thousands are pushed.
- A rare path a hot loop calls takes plain numbers, not vectors, and is `@cold`: a vector handed over by where it is lies
  in memory for the common path too, whether the call is ever made or not (`ig.math.ray_box`: 51 to 12 µs). It shows only
  once the compiler stops folding the rare path in, which any other change of the program can bring about.
- A test that takes a `std.Tape` runs only on the VM (`blood test` without `--release`), and there no `Vec.cap()`, no
  `MemFs`. A test has 30 s unless `--timeout` says more: pictures drawn on a busy CPU need it.

## The kernel

Worth knowing before using `ig.kernel`:

- **State** is a struct of the game's: `Column<T>` (a component), `One<T>` (a resource) and nested
  structs of them, deriving `ig.kernel.Columns`; `@ig.kernel.Columns(derived: true)` marks a field that is
  worked out from the rest and in no snapshot. A library's state (spatial's, matter's) is such a struct,
  which a game nests: `world.state.matter.pages`. No type ids, no schema registry, no `World.query`.
- **Components** derive `ig.kernel.Pod` and `ig.kernel.Component` (name, version, view).
- **Rules read and write columns**: `join(a, b) { id, x, y => .. }`, `join_mut`, `join_both`,
  `join_amend`, `Column.each/each_mut/get/amend/put/insert/remove`, `One.get/amend/set`. Write a rule as a
  function of the columns it touches (`fn fall(mut bodies: Column<Body>, grounded: Column<Grounded>)`), so
  any game can use it; a game wraps it in a one-line system `fn(mut World<S>, TickInput<C>)`.
- **`World<S>`** has plain fields: `w.tick`, `w.state`, `w.own.random`, `w.signals`, `w.notes`.
  `w.replica()` is a copy, `w.become(other)` a copy in place costing what differs, `w.snapshot()`,
  `w.restore(bytes)`, `w.hash()`.
- **`Rules<S, C>`** is what features register in: `rules.system(name, run, When { after, before, any })`,
  `rules.signal(..)`, `rules.edge(..)`.
- **`Game<S, C>`** is a value, `rules.game(name, tick_hz, Play { init, think, .. })`. Drivers hold it and their worlds: `game.start(level, seed)`,
  `game.step(mut w, input)`, `game.resume(snapshot)`. A hook is a field of `Play` or a struct of `fn`s.
- Library code generic over a game bounds `<S: ig.kernel.Columns + std.Storable, C: Copy + std.Storable>`.
  `kernel/game_tests.blood` is a whole small game.
