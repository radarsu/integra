# GZF Wrocław renderer replay

This measures changes within Integra on a fixed GZF city replay. Both presets keep the corrected material tags, lit facades, generated window bays, 4× MSAA and 1920×1080 output. The default lighter preset uses the sky panorama and two 1024² sun cascades over 95 m. The port's added grove, AO, contact shadows, probe lighting, bloom, eye adaptation and volumetrics are off.

## Build the Windows executables

Extract the GZF frame-time audit archive (`gzf-audit.zip`). Its `repro/` directory supplies the original adapter, shader inputs, benchmark lockfile and timing recorder. Run from an Integra checkout containing commit `0e0d905b9dee4b5e0525492ba21511408c726ac0`. Use Bash, Git, tar, Node.js 24, Rust with the x86_64-pc-windows-gnu target, and MinGW-w64.

```sh
bash scripts/bench/gzf/build.sh /path/to/audit/repro /tmp/gzf-replay
```

The build uses disposable sources and prints their location. It copies the current renderer source, including local edits. The benchmark overrides the stock unpacked textured vertex shader to preserve GZF tags and applies the same timing instrumentation to both versions. The tagged port uses uncompressed textured vertices because its window coordinates exceed the packed colour range.

## Run on Windows

Use the GZF Wrocław 0.6.0 distribution's `city` directory under `%USERPROFILE%\gzf-bench\GZF-Wroclaw-0.6.0`. Set `GZF_INPUTS` to the prepared folder containing these two directories.

- `root` holds GZF at `b3d6813b11c24946c7931eca9ea01be60eed9c08` with assets, processed neighbourhoods and the HDR panorama.
- `work` holds the exported GZF `.tools/integra` data, including object binaries, tree lists and linden recipe. Use the export steps in GZF's `tools/integra/render.sh` and the audit's `repro/cameras.json` and `repro/scene.json`.

Copy the output folder to a machine with NVIDIA Vulkan and `nvidia-smi`. Launch from that folder in a fresh PowerShell 7 process. Choose a new run name. The script refuses to reuse an existing directory. Allow about 400 MB for the raw reference images.

```powershell
$env:GZF_INPUTS = 'D:\gzf-inputs'
pwsh -NoProfile -File .\run.ps1 -Out replay-01 -Presentation
pwsh -NoProfile -File .\run.ps1 -Out pair-01 -Pair
pwsh -NoProfile -File .\run.ps1 -Out full-01 -Full
pwsh -NoProfile -File .\run.ps1 -Out check-01 -Full -Short -SyncCheck
```

The default offscreen order goes down the table and back up with a `2` suffix. `-Short` runs the forward half only. Each run has 16 paths and 2,448 measured frames. Each path warms on the initial pose, then replays every pose once before measurement. The offscreen recorder waits for the GPU every eight frames and at each path end. Wall time includes these waits.

| Name | Executable | Change from previous row |
|---|---|---|
| old | baseline | Original renderer at 0e0d905 with benchmark instrumentation |
| gate | current | Skip half-resolution depth when no registered GPU sets or other consumers need it |
| wide | current | Share buffers and issue compatible visible ranges via multi-draw indirect, keeping the full vertex stride |
| pages | current | Add 12-byte position streams for eligible rigid depth and shadow draws |
| filtered | filtered | Skip zero-weight procedural detail, including the adapter's window glass |

`-Pair` runs only old and filtered in the lighter scene, then repeats them in reverse order. Use it for a quick timing repeat after a complete replay. Without a gate run, the analyzer checks the filtered pass counts against old excluding the prepass, and uses the first filtered run as the per-frame geometry reference for its repeat.

`-Full` compares just old and filtered, then repeats them in reverse order. It restores the added trees, marched sky, four 4096² cascades over 272 m and secondary effects. AO and contact shadows still need the prepass. Keep this series separate from the lighter one.

`-SyncCheck` waits for the GPU after every frame, including warmup, to check whether the sampled images or culling counters change with the queue drained. Keep this diagnostic separate from throughput results. It works offscreen only.

`-Presentation` also opens windows for the filtered scene in forward and reverse order. `window` requests AutoNoVsync, `drain` adds a GPU wait after every frame, and `mailbox` requests explicit Mailbox if advertised. The surface log shows the requested mode and available modes. Auto selection and actual display delivery require separate verification.

## Check the results

Copy the run's `stats` directory under `%USERPROFILE%\gzf-bench\runs` back to the analysis machine. Run the analyzer after the replay finishes.

```sh
node scripts/bench/gzf/analyze.mjs /path/to/replay-01/stats > results.json
node scripts/bench/gzf/analyze.mjs /path/to/pair-01/stats --pair > pair.json
node scripts/bench/gzf/analyze.mjs /path/to/full-01/stats --full > full.json
node scripts/bench/gzf/analyze.mjs /path/to/audit --audit > pacing.json
```

The analyzer checks the settings, midpoint resolution, pose sequence, all offscreen GPU samples, per-frame geometry against the corresponding baseline, and rounded per-pass counts per shot. It checks that only the prepass disappears between old and gate. It also checks for actual multi-draw runs and compares RGBA8 hashes at the quarter, half and three-quarter poses of each shot's unmeasured pass. It requires a `DIFF` line at each of those poses. The four values are the number of changed RGB pixels, pixels with a channel error above two, maximum absolute channel error and total absolute error. Pixel mismatches yield a nonzero exit even when the JSON summary was written. A matching sample set establishes agreement at those poses only. Windowed runs omit readback.

In `--full` mode the analyzer requires identical logical draw counts per frame and the same shot and pass names. It reports how many frames have different triangle counts. The grove uses asynchronous GPU culling, so those counts can reflect different earlier frames. Review `geometryChanges` alongside the images. Full mode still requires every GPU sample and matching image hashes.

Each interval runs from the preceding render end to this render end, including any explicit wait. CPU work excludes acquisition, presentation and explicit waits. GPU time sums timestamped passes and excludes gaps. The three times overlap. Draw counts describe logical draws, including the individual commands inside a multi-draw. `CHUNKS` shows run and grouped draw counts across prepared views at a shot's midpoint. Use `gpu.csv` and `times.txt` to check changing clock and power conditions. The analyzer keeps every interval in wall time and reports the subset below 100 ms separately for diagnosis. Stall spacing excludes shot transitions.

The audit mode reads the earlier instrumented windowed Integra and Godot controls. Those runs use other workloads and timing scopes. Do not divide a new Integra offscreen mean by a historical Godot windowed mean.
