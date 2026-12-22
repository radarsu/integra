<#
One run of the lit arena's Unreal entry on radarsu-omen (a packaged build from rebuild.ps1).

  Measured loop: pwsh -File run.ps1 -Config matched|defaults|deferred-matched -Lights 0|128 -Out <report.json>
                     [-WarmupLoops 1] [-Windowed]
  Stills:        pwsh -File run.ps1 -Config matched|defaults|deferred-matched -Lights 0|128 -Shots <folder>
                     [-Windowed]

-Root (default %USERPROFILE%\integra-lit-arena\unreal) holds <build>\Windows\LitArena.exe for the builds "matched" and
"defaults"; "deferred-matched" is the defaults build with the runtime cvars below. -Scene is the folder with scene.json.

The game runs on D3D12 at 1920x1080 (-ForceRes: the size is not clamped to the desktop), vsync off, uncapped, sound
off, rendering offscreen (-RenderOffscreen): in a session with no signed-in desktop (session 0) D3D12 cannot create a
window's swap chain (DXGI_ERROR_NOT_CURRENTLY_AVAILABLE). -Windowed presents to a window instead, for a signed-in
desktop.
The engine runs a fixed 1/60 s time step (-benchmark -fps=60; this also turns off frame-rate smoothing) and the
level sequence advances one frame per engine frame (its clock is PlayEveryFrame), so CSV frame k shows path frame
k mod F whatever each took. Unreal's CSV profiler records every frame from boot
(-csvCaptureFrames) and the game exits when it has them (-ExitAfterCsvProfiling). The camera's position per frame
(the CSV's View/Pos) is matched against the path: the report's window is the F frames starting at the first frame
showing path frame 0 after at least WarmupLoops * F frames, and every one of them is checked to show the path frame
it should. Per frame: interval_ms (FrameTime), gpu_ms (GPUTime), game_ms (GameThreadTime), render_thread_ms
(RenderThreadTime), rhi_ms (RHIThreadTime) and cpu_ms (the largest of the three). screen_percentage comes from a
ProfileGPU dump taken after the window (the upscaler's input width over 1920, or 100 with no upscale).

Stills: map Stills_L<N> holds each shot Hold frames, looping; in its second loop (the first draws while pipelines
compile) a screenshot is taken ShotAt frames into each hold (checked against the camera position at that frame) and
saved as <Shots>\unreal-<config>-l<N>-f<frame:0000>.png.
#>
param(
    [Parameter(Mandatory)][ValidateSet('matched', 'defaults', 'deferred-matched')][string]$Config,
    [Parameter(Mandatory)][ValidateSet(0, 128)][int]$Lights,
    [string]$Out,
    [string]$Shots,
    [int]$WarmupLoops = 1,
    [switch]$Windowed,
    [string]$Root = "$env:USERPROFILE\integra-lit-arena\unreal",
    [string]$Scene = "$env:USERPROFILE\integra-lit-arena\scene"
)
$ErrorActionPreference = 'Stop'
if ([bool]$Out -eq [bool]$Shots) { throw 'give -Out <report.json> or -Shots <folder>' }

$Hold = 90
$ShotAt = 60
$Tail = 30
# The CSV frame that draws the sequence's first frame (measured: 0), and a margin for the measured loop's start.
$SequenceStart = 0
$Lead = 120

$desc = Get-Content "$Scene\scene.json" -Raw | ConvertFrom-Json
$frames = [int]$desc.camera.frames
# The path's eyes as Unreal places them: glTF (x, y, z) m -> (x, z, y) cm.
$eyes = @($desc.camera.path | ForEach-Object { , @((100.0 * $_[0]), (100.0 * $_[2]), (100.0 * $_[1])) })
$build = if ($Config -eq 'matched') { 'matched' } else { 'defaults' }
$game = "$Root\$build\Windows"
$saved = "$game\Engine\Saved"

$gameArgs = @('-ResX=1920', '-ResY=1080', '-ForceRes', '-windowed', '-d3d12', '-benchmark', '-fps=60', '-nosound', '-unattended', '-nosplash', '-ExitAfterCsvProfiling')
if (-not $Windowed) { $gameArgs += '-RenderOffscreen' }
if ($Config -eq 'deferred-matched') {
    # Deferred, but the matched feature set where cvars reach it: no Lumen, no virtual shadow maps, no Nanite (its
    # fallback meshes), TAA (MSAA is forward-only), full resolution, 2048 shadow maps, no AO, SSR, bloom, motion blur,
    # lens effects, local exposure, vignette (tonemapper quality 1: the same curve) or texture streaming.
    $gameArgs += '-dpcvars=r.DynamicGlobalIlluminationMethod=0,r.ReflectionMethod=0,r.Shadow.Virtual.Enable=0,r.Nanite=0,r.AntiAliasingMethod=2,r.ScreenPercentage=100,r.DynamicRes.OperationMode=0,r.Shadow.MaxResolution=2048,r.Shadow.MaxCSMResolution=2048,r.AmbientOcclusionLevels=0,r.DistanceFieldAO=0,r.SSR.Quality=0,r.BloomQuality=0,r.MotionBlurQuality=0,r.LensFlareQuality=0,r.SceneColorFringeQuality=0,r.LocalExposure=0,r.Tonemapper.Quality=1,r.TextureStreaming=0'
}
if ($Out) {
    $map = "/Game/Maps/Town_L$Lights"
    $total = $Lead + ($WarmupLoops + 1) * $frames + $Tail
    $cmds = @("$($total - [int]($Tail / 2)):ProfileGPU")
} else {
    $map = "/Game/Maps/Stills_L$Lights"
    $shotFrames = @($desc.camera.shots | ForEach-Object { [int]$_ })
    $loop = $shotFrames.Count * $Hold
    $total = $SequenceStart + 2 * $loop + $Tail
    $shotAt = @(for ($i = 0; $i -lt $shotFrames.Count; $i++) { $SequenceStart + $loop + $i * $Hold + $ShotAt })
    $cmds = @($shotAt | ForEach-Object { "${_}:shot" }) + @("$($total - [int]($Tail / 2)):ProfileGPU")
}
$gameArgs = @($map) + $gameArgs + @("-csvCaptureFrames=$total", "-csvExecCmds=$($cmds -join ',')")

$start = Get-Date
$p = Start-Process -FilePath "$game\LitArena.exe" -ArgumentList ($gameArgs -join ' ') -PassThru
if (-not $p.WaitForExit(30 * 60 * 1000)) { Stop-Process -Id $p.Id -Force; throw 'LitArena did not exit in 30 min' }
$logFile = "$saved\Logs\LitArena.log"
$csvFile = Get-ChildItem "$saved\Profiling\CSV\*.csv" | Where-Object { $_.LastWriteTime -ge $start } | Sort-Object LastWriteTime | Select-Object -Last 1
if (-not $csvFile) { throw "no CSV written under $saved\Profiling\CSV (exit $($p.ExitCode)); see $logFile" }

# The CSV: a header, a row per frame, the full header again (columns that appeared during the capture are appended,
# earlier rows stop short of them), then one row of [key],value metadata. A name can repeat: columns go by index.
$lines = @(Get-Content $csvFile.FullName)
$n = $lines.Count
if (-not $lines[$n - 1].StartsWith('[HasHeaderRowAtEnd]')) { throw "no metadata row at the end of $($csvFile.FullName)" }
$meta = $lines[$n - 1]
$header = $lines[$n - 2].Split(',')
$col = @{}
foreach ($name in 'FrameTime', 'GPUTime', 'GameThreadTime', 'RenderThreadTime', 'RHIThreadTime', 'View/PosX', 'View/PosY', 'View/PosZ') {
    $col[$name] = [array]::IndexOf($header, $name)
    if ($col[$name] -lt 0) { throw "no $name column in $($csvFile.FullName)" }
}
$need = ($col.Values | Measure-Object -Maximum).Maximum + 1
$rows = @(for ($i = 1; $i -lt $n - 2; $i++) {
        $f = $lines[$i].Split(',')
        if ($f.Count -lt $need) { throw "CSV row $i has $($f.Count) fields, fewer than $need" }
        , $f
    })
if ($rows.Count -ne $total) { throw "the CSV has $($rows.Count) frames, expected $total" }
function Value($k, $name) { [double]$rows[$k][$col[$name]] }
function Meta($key) {
    $m = [regex]::Match($meta, '\[' + [regex]::Escape($key) + '\],([^,]*)')
    if (-not $m.Success) { throw "no [$key] in the CSV's metadata" }
    $m.Groups[1].Value
}
$size = "$(Meta 'systemresolution.resx')x$(Meta 'systemresolution.resy')"
if ($size -ne '1920x1080') { throw "rendered at $size" }

function Shows($frame, $k) {
    $e = $eyes[$k]
    [math]::Abs((Value $frame 'View/PosX') - $e[0]) -lt 0.5 -and [math]::Abs((Value $frame 'View/PosY') - $e[1]) -lt 0.5 -and
    [math]::Abs((Value $frame 'View/PosZ') - $e[2]) -lt 0.5
}

# Screen percentage: ProfileGPU names each pass with its sizes; an upscale reads "<in> -> 1920x1080".
$log = Get-Content $logFile
$ups = @($log | Select-String -Pattern '(\d+)x(\d+) -> 1920x1080' | ForEach-Object { [int]$_.Matches[0].Groups[1].Value })
if ($ups.Count) {
    $screenPercentage = [math]::Round(100.0 * ($ups | Measure-Object -Minimum).Minimum / 1920, 2)
} elseif ($log | Select-String -Pattern 'Tonemap 1920x1080' -Quiet) {
    $screenPercentage = 100.0
} else {
    throw "no ProfileGPU pass sizes in $logFile"
}

if ($Shots) {
    for ($i = 0; $i -lt $shotFrames.Count; $i++) {
        if (-not (Shows $shotAt[$i] $shotFrames[$i])) { throw "frame $($shotAt[$i]) does not show path frame $($shotFrames[$i])" }
    }
    $taken = @(Get-ChildItem "$saved\Screenshots\Windows\ScreenShot*.png" | Where-Object { $_.LastWriteTime -ge $start } | Sort-Object Name)
    if ($taken.Count -ne $shotFrames.Count) { throw "expected $($shotFrames.Count) screenshots, found $($taken.Count)" }
    New-Item -ItemType Directory -Force $Shots | Out-Null
    for ($i = 0; $i -lt $taken.Count; $i++) {
        Move-Item -Force $taken[$i].FullName (Join-Path $Shots ('unreal-{0}-l{1}-f{2:D4}.png' -f $Config, $Lights, $shotFrames[$i]))
    }
    "stills: $($taken.Count) in $Shots ($(Meta 'rhiname'), screen percentage $screenPercentage)"
    return
}

# The window: the first frame at or after WarmupLoops * F showing path frame 0 (and the next showing frame 1).
$first = -1
for ($k = $WarmupLoops * $frames; $k -le $total - $Tail - $frames; $k++) {
    if ((Shows $k 0) -and (Shows ($k + 1) 1)) { $first = $k; break }
}
if ($first -lt 0) { throw "no frame after $($WarmupLoops * $frames) starts the path with a full loop after it" }
for ($j = 0; $j -lt $frames; $j++) {
    if (-not (Shows ($first + $j) $j)) { throw "frame $($first + $j) does not show path frame $j" }
}
function Column($name) { , @(for ($k = $first; $k -lt $first + $frames; $k++) { Value $k $name }) }
$game_ms = Column 'GameThreadTime'
$render_ms = Column 'RenderThreadTime'
$rhi_ms = Column 'RHIThreadTime'
$cpu_ms = @(for ($k = 0; $k -lt $frames; $k++) { [math]::Max($game_ms[$k], [math]::Max($render_ms[$k], $rhi_ms[$k])) })

$report = [ordered]@{
    engine            = 'unreal'
    config            = $Config
    lights            = $Lights
    adapter           = Meta 'gpu'
    rhi               = Meta 'rhiname'
    screen_percentage = $screenPercentage
    path_frames       = $frames
    warmup_frames     = $first
    recorded          = [ordered]@{
        frames    = $frames
        per_frame = [ordered]@{
            interval_ms      = Column 'FrameTime'
            gpu_ms           = Column 'GPUTime'
            game_ms          = $game_ms
            render_thread_ms = $render_ms
            rhi_ms           = $rhi_ms
            cpu_ms           = $cpu_ms
        }
    }
}
New-Item -ItemType Directory -Force (Split-Path -Parent ([System.IO.Path]::GetFullPath($Out))) | Out-Null
$report | ConvertTo-Json -Depth 5 -Compress | Set-Content -Path $Out -Encoding utf8
"report: $Out (frames $first..$($first + $frames - 1) of $total, $($report.rhi), screen percentage $screenPercentage, csv $($csvFile.Name))"
