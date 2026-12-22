<#
Rebuild the lit arena's Unreal 5.8 entry on radarsu-rog: headless (commandlets with -nullrhi, no editor
window), below-normal priority, everything it writes under -Work (its derived-data cache included).

  pwsh -File rebuild.ps1 [-Scene <folder with scene.json>] [-Work <folder>] [-Configs matched,defaults]
                         [-Steps project,content,package] [-Engine <UE_5.8 folder>]
                         [-ShaderWorkers 10]

Per config: <Work>\projects\<config>\LitArena (this folder's LitArena.uproject, config\common and
config\<config> as its Config, build_town.py's content and maps), then <Work>\packages\<config>\Windows
(RunUAT BuildCookRun, Win64 Development, the engine's precompiled game: no compiler needed).
Logs: <Work>\logs\{content,package}-<config>.log.

Python and the sequencer's scripting are enabled for the content step only (-EnablePlugins): enabled in
the .uproject, their runtime modules would make the project need a C++ game build to package.
#>
param(
    [string]$Scene = "$env:USERPROFILE\integra-lit-arena",
    [string]$Work = "$env:USERPROFILE\integra-lit-arena\unreal",
    [string]$Configs = 'matched,defaults',
    [string]$Steps = 'project,content,package',
    [string]$Engine = 'C:\Program Files\Epic Games\UE_5.8',
    # Shader compile workers: the default (all cores but 3) starves the computer of memory.
    [int]$ShaderWorkers = 10
)
$ErrorActionPreference = 'Stop'
$configList = $Configs -split ','
$stepList = $Steps -split ','
# Children (the editor, the cooker, shader compilers) inherit the class.
(Get-Process -Id $PID).PriorityClass = 'BelowNormal'

$editor = "$Engine\Engine\Binaries\Win64\UnrealEditor-Cmd.exe"
$uat = "$Engine\Engine\Build\BatchFiles\RunUAT.bat"
$ddc = "$Work\ddc"
# A file-system cache under -Work instead of the user-wide Zen store.
[Environment]::SetEnvironmentVariable('UE-LocalDataCachePath', $ddc)
$cache = @('-ddc=InstalledNoZenLocalFallback', "-LocalDataCachePath=$ddc")
$unused = [Environment]::ProcessorCount - $ShaderWorkers
$workers = "-ini:Engine:[DevOptions.Shaders]:NumUnusedShaderCompilingThreads=$unused"
New-Item -ItemType Directory -Force "$Work\logs" | Out-Null

function Step($text) { "$(Get-Date -Format HH:mm:ss) $text" }

foreach ($config in $configList) {
    $proj = "$Work\projects\$config\LitArena"
    $uproject = "$proj\LitArena.uproject"
    if ('project' -in $stepList) {
        Step "project $config"
        if (Test-Path $proj) { Remove-Item -Recurse -Force $proj }
        New-Item -ItemType Directory -Force "$proj\Config" | Out-Null
        Copy-Item "$PSScriptRoot\LitArena.uproject" $proj
        Copy-Item "$PSScriptRoot\config\common\*.ini", "$PSScriptRoot\config\$config\*.ini" "$proj\Config"
    }
    if ('content' -in $stepList) {
        Step "content $config"
        $log = "$Work\logs\content-$config.log"
        $done = "$Work\logs\content-$config.done"
        Remove-Item $done -ErrorAction SilentlyContinue
        $env:LITARENA_SCENE = $Scene
        $env:LITARENA_CONFIG = $config
        $env:LITARENA_DONE = $done
        & $editor $uproject -run=pythonscript "-script=$PSScriptRoot\build_town.py" `
            '-EnablePlugins=PythonScriptPlugin,SequencerScripting,EditorScriptingUtilities' `
            -nullrhi -unattended -nosplash -nop4 @cache $workers -stdout -FullStdOutLogOutput *> $log
        if ($LASTEXITCODE -ne 0 -or -not (Test-Path $done) -or (Select-String -Path $log -Pattern 'LogPython: Error' -Quiet)) {
            throw "content $config failed (exit $LASTEXITCODE): $log"
        }
    }
    if ('package' -in $stepList) {
        Step "package $config"
        $log = "$Work\logs\package-$config.log"
        $out = "$Work\packages\$config"
        if (Test-Path $out) { Remove-Item -Recurse -Force $out }
        & $uat BuildCookRun "-project=$uproject" -noP4 -platform=Win64 -clientconfig=Development `
            -cook -stage -pak -iostore -archive "-archivedirectory=$out" -nocompile -nocompileeditor -skipbuildeditor `
            -installed -utf8output -unattended "-unrealexe=$editor" "-AdditionalCookerOptions=-ddc=InstalledNoZenLocalFallback $workers" *> $log
        if ($LASTEXITCODE -ne 0 -or -not (Test-Path "$out\Windows\LitArena.exe")) {
            throw "package $config failed (exit $LASTEXITCODE): $log"
        }
    }
}
Step 'done'
