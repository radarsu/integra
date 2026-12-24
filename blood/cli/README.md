# ig.cli

A game's command-line tools. A **command** is a function that offers itself to a `Program` under its name; a game's
program calls the ones it wants, and `Program.finish` answers the rest (`--help`, a name nobody offered).

```blood
pub fn main() -> u8 needs { std.sys.Host } {
    provide { std.os.Libc, std.tasks.PoolTasks, http.DnsLookup, ig.gpu.Driver, ig.render.Shaders } {
        let p = ig.cli.Program.open("shinobi", "0.1.0", "What it says of itself.", std.os.args())
        let game = my_game()            // ig.cli.Driven: the game, its hosting, its tools, its build
        ig.cli.replay(mut p, game)      // a command of the engine's that plays the game
        ig.cli.motion(mut p)            // some that need no game: `model motion compile`, `body`…
        ig.cli.turnaround(mut p)        // those that draw: `image`, `terrain`, `prop`, `surface`, `kit`, `shatter`…
        p.offer<PlayArgs>("play") { a => play(a) }   // one of the game's own
        p.finish()
    }
}
```

**A command of yours** is a file here with its arguments and one `pub fn` named after it:

```blood
/// The first line is what `--help` lists it with.
@derive(cli.Command)
priv struct CropArgs {
    @cli.Command(positional: true)
    picture: str
    /// Told by `image crop --help`.
    scale: u32 = 1
}

pub fn crop(mut p: Program) needs { std.sys.Stdio, std.sys.Fs } {
    p.offer<CropArgs>("image crop") { a => try a.crop() }     // several words: one of a group
}

priv fn CropArgs.crop(a: CropArgs) -> std.json.Value needs { std.sys.Fs } fails { Failed } { … }
```

- It answers one `std.json.Value` (printed sorted by key and indented), or `.Null` when it printed a text itself
  (`print_out`). A failure is a `Failed { why }`, printed as `{"error":why,"ok":false}`.
- The program's code: 0; 1 for a failure or an answer that says `"ok": false`; 2 for arguments it does not take. What
  `@cli.Command` cannot say of an argument (a size that is none, a list that may not be empty) the command says by failing
  with `misused(why)`: told, and coded, as any other argument it does not take.
- `--help` does not show the default of a list or of an enum: say it in the field's comment (`(default: high,max)`).
- `--help` shows the first line of a field's doc comment alone: make it a sentence.
- What it needs (`std.sys.Fs`, `ig.gpu.Gpu`…) goes in its `needs`; the program provides it.
- Then add its line to `main.blood` (the toy's program, with every command there is) and its tests beside it.

Shared: `files.blood` (`read_text`, `write_text`, `absolute`, `file_bytes` for `ig.model.bake_file`), `picture.blood`
(`parse_size`), `regions.blood` (where a body's parts are in a rendered sheet, and framing them), `driven.blood`
(recordings and stored worlds, JSON helpers), `edit.blood` (`--set`), `stage.blood` (a renderer opened, a frame drawn into
a picture, frames timed), `numbers.blood` (`2.5,0.8` read, lengths and enums told), `image/raster.blood` and
`image/font.blood` (lines, boxes and words drawn on a picture).

**Building.** `blood build ig.cli.main -o integra`, then `sh cli/stamp.sh integra` writes the commit it was built from
at the program's end, where `commit()` reads it: recordings name it and replays are checked against it.
`../oracle/cli/compare.sh PROGRAM` plays the commands in `fixtures/golden.cases` on it and on the Rust program and
compares what they print; without a program it writes the hashes `golden_tests.blood` holds the port to.
`../oracle/cli/pictures.sh PROGRAM [WORDS]` does the same for the tools that make and draw art
(`fixtures/pictures.cases`): what they answer, and how far apart the pictures are.
