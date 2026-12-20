param([Parameter(Mandatory)][string]$Out, [switch]$Presentation, [switch]$Short, [switch]$Full,
      [switch]$SyncCheck, [switch]$Pair, [switch]$SinceChunks)
$ErrorActionPreference='Stop'
if ($SyncCheck -and $Presentation) { throw 'Use -SyncCheck for offscreen image checks only.' }
$o="$env:USERPROFILE\gzf-bench"
$d=$env:GZF_INPUTS
if (-not $d) { throw "Set GZF_INPUTS to the folder containing root and work." }
$env:INTEGRA_NO_VSYNC='1'
$env:INTEGRA_ADAPTER='vulkan'
$env:GZF_CITY="$o\GZF-Wroclaw-0.6.0\city"
$env:GZF_SKY="$d\root\assets\textures\sky.hdr"
$env:GZF_NOTREES='1'
$env:GZF_SET='cascades=2,shadow_distance=95,shadow_resolution=1024,ambient_occlusion=0,contact_shadows=0,probes=0,bloom=0,auto_exposure=0,volumetrics=0,tone_mapping=linear'
if ($Full) {
    $env:GZF_SKY=$null
    $env:GZF_NOTREES=$null
    $env:GZF_SET=$null
}
$run="$o\runs\$Out"
New-Item -ItemType Directory -Path $run | Out-Null
$dest="$run\stats"
New-Item -ItemType Directory -Path $dest | Out-Null
$env:GZF_PIXELS="$run\images"
New-Item -ItemType Directory -Path $env:GZF_PIXELS | Out-Null
$monitor=Start-Process nvidia-smi -ArgumentList '--query-gpu=timestamp,clocks.gr,clocks.mem,power.draw,temperature.gpu,utilization.gpu,pstate','--format=csv','-lms','500' -NoNewWindow -RedirectStandardOutput "$dest\gpu.csv" -PassThru
try {
 $variants = if ($Full -or $Pair -or $SinceChunks) { 'old','filtered' } else { 'old','gate','wide','pages','filtered' }
 if (!$Short) {
    $reverse = $variants.Clone()
    [array]::Reverse($reverse)
    $variants += $reverse | ForEach-Object { "${_}2" }
 }
 if ($Presentation) {
    $variants += 'window','drain','mailbox','mailbox2','drain2','window2'
 }
 foreach ($v in $variants) {
    if ($v -like "mailbox*" -and !(Select-String -Quiet -Path "$dest\window.log" -Pattern "^SURFACE .*available=.*Mailbox")) {
        "Skipping unsupported Mailbox mode"
        continue
    }
    $windowed = $v -match '^(window|drain|mailbox)'
    $env:GZF_WINDOW = if ($windowed) {'1'} else {$null}
    $env:GZF_DRAIN = if ($SyncCheck -or $v -like 'drain*') {'1'} else {$null}
    $env:GZF_PRESENT = if ($v -like 'mailbox*') {'mailbox'} else {$null}
    $env:GZF_CHUNKS = if (!$SinceChunks -and $v -match '^(old|gate)') {$null} else {'1'}
    $env:GZF_WIDE_DEPTH = if ($v -like 'wide*') {'1'} else {$null}
    $env:GZF_SAVE_REFERENCE = if ($v -eq 'old') {'1'} else {$null}
    $exe = if ($v -like 'old*') {'baseline'} elseif ($v -like 'filtered*' -or $windowed) {'filtered'} else {'current'}
    $env:GZF_OUT="$dest\$v.csv"
    "$v $(Get-Date -Format o)" | Tee-Object -FilePath "$dest\times.txt" -Append
    & "$PSScriptRoot\$exe.exe" "$d\root" "$d\work" time 2>&1 | Tee-Object -FilePath "$dest\$v.log" | Where-Object {$_ -match 'adapter=|SURFACE|BENCH|panic|error|^DONE sky|CHUNKS centrum|DIFF centrum'}
    if ($LASTEXITCODE -ne 0) {throw "$v failed with $LASTEXITCODE"}
 }
} finally {
 if (!$monitor.HasExited) { $monitor.Kill() }
}
