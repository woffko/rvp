# RVP's windows over fullscreen on a real display
# (`rvp --selftest=fullscreen`, shell/qml/SelfTestFullscreen.qml), run only
# with the owner's permission after advance notice, every time. RVP's
# window appears for each run (about 35 s, no sound), most of it in
# fullscreen, with the settings window, the control panel and the context
# menu opened over it.
#
# It plays -File four times: with the OpenGL and with the Direct3D 11
# renderer, each in RVP's own fullscreen (the window over the screen and a
# row of pixels more) and in Qt's (`qt`), for the comparison. Each run
# prints its checks and, for every part, the dropped frames, the window
# thread's longest pause and how bright the screen is as Windows hands it
# to screen sharing. nvidia-smi must see the card before and after each
# run (D17): a lost card stops the script (`gpu_lost`, exit 3). It is plain
# playback without smoothing or shaders, so the power limit stays as it is.
#
# -Vm leaves nvidia-smi out and takes software OpenGL, for a try on the
# Windows test VM (its session 0 shows nothing).
param(
    [Parameter(Mandatory)][string]$Bundle,
    [Parameter(Mandatory)][string]$File,
    [string]$Out = "$env:USERPROFILE\rvp-test\fullscreen-host",
    [string[]]$Runs = @('opengl', 'opengl-qt', 'direct3d11', 'direct3d11-qt'),
    [switch]$Vm
)
$Runs = $Runs | ForEach-Object { $_ -split ',' } | Where-Object { $_ -ne '' }

function Test-Card {
    if ($Vm) { return }
    $card = & nvidia-smi --query-gpu=name,power.draw,utilization.gpu --format=csv,noheader 2>&1
    if ($LASTEXITCODE -ne 0) {
        Write-Host "gpu_lost: $card"
        exit 3
    }
    Write-Host "gpu $card"
}

if ($Vm) { $env:QT_OPENGL = 'software' }
foreach ($run in $Runs) {
    Test-Card
    $folder = Join-Path $Out $run
    Remove-Item -Recurse -Force "$folder\config", "$folder\state" -ErrorAction SilentlyContinue
    New-Item -ItemType Directory -Force "$folder\config", "$folder\state" | Out-Null
    $renderer = $run -replace '-qt$', ''
    Set-Content "$folder\config\settings.json" -Encoding ascii -Value (
        '{ "ipc-server": "", "log": { "level": "debug" }, "render": { "renderer": "' + $renderer + '" } }')
    $env:RVP_CONFIG_DIR = "$folder\config"
    $env:RVP_STATE_DIR = "$folder\state"
    $arguments = @('--selftest=fullscreen', '--log-geometry', '--instance=rvp-fullscreen-host', "--out=$folder",
        '--mpv-options=ao=null,loop-file=inf')
    if ($run -like '*-qt') { $arguments += '--qt-fullscreen' }
    Write-Host "== $run"
    $process = Start-Process -FilePath "$Bundle\rvp.exe" -ArgumentList ($arguments + "`"$File`"") `
        -WorkingDirectory $Bundle -RedirectStandardOutput "$folder\out.txt" `
        -RedirectStandardError "$folder\err.txt" -PassThru -NoNewWindow
    # Kept, or the exit code reads as nothing.
    $null = $process.Handle
    if (-not $process.WaitForExit(90000)) {
        Write-Host 'timed out: ended'
        $process.Kill()
        $process.WaitForExit()
    }
    Get-Content "$folder\out.txt" | Where-Object { $_ -match '^(check|metric fullscreen|failures)' } |
        ForEach-Object { Write-Host $_ }
    Write-Host "exit=$($process.ExitCode)"
}
Test-Card
