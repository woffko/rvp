# M20 checks on the Windows test VM (session 0 over SSH, software OpenGL,
# no sound device): the import of PotPlayer's settings.
#
# Layout: this file and run.ps1 in C:\rvp-test, the bundle in
# C:\rvp-test\rvp-bundle, testdata/settings/potplayer.reg in
# C:\rvp-test\m20. Needs no PotPlayer: the synthetic file is written to
# the test user's registry where PotPlayer would have its settings, and
# taken out at the end. Nothing runs where a PotPlayer has settings already
# (never the owner's host).
#
# 1. The self-test (`--selftest=m20`, shell/qml/SelfTestM20.qml) with the
#    file: listed, imported, undone, each value.
# 2. The same from the registry, and the window the first start opens.
# 3. The same from the .ini file in the program's folder, which counts
#    before the registry.
#
# -Part file, registry or ini runs one of them (each takes about a minute
# there).
param(
    [string]$Exe = 'C:\rvp-test\rvp-bundle\rvp.exe',
    [string]$File = 'C:\rvp-test\m20\potplayer.reg',
    [ValidateSet('all', 'file', 'registry', 'ini')][string]$Part = 'all'
)
$bundle = Split-Path $Exe
$settings = 'HKCU:\Software\DAUM\PotPlayerMini64'
$program = 'HKCU:\Software\DAUM\PotPlayer64'
$folder = 'C:\rvp-test\m20\program'

function Check([string]$name, [bool]$ok, [string]$detail = '') {
    Write-Host "check $name=$(if ($ok) { 'PASS' } else { 'FAIL' }) $detail"
}
function Run([string]$part, [string[]]$extra) {
    $out = "C:\rvp-test\out\m20-$part"
    Remove-Item -Recurse -Force C:\rvp-test\state, C:\rvp-test\config, $out -ErrorAction SilentlyContinue
    New-Item -ItemType Directory -Force C:\rvp-test\config, $out | Out-Null
    Set-Content -Path C:\rvp-test\config\settings.json -Value '{ "ipc-server": "" }' -Encoding ascii
    $all = @('--selftest=m20', "--out=$out", '--mpv-options=ao=null') + $extra + "$bundle\fixture-60s.mkv"
    $lines = & "$PSScriptRoot\run.ps1" -Exe $Exe -Extra $all | Select-String '^check |^failures|^exit' | ForEach-Object { $_.Line }
    $lines | ForEach-Object { Write-Host $_ }
    Check "m20_$part" (@($lines | Where-Object { $_ -match '^failures=0' }).Count -eq 1)
    $lines
}

$own = "$env:APPDATA\PotPlayerMini64\PotPlayerMini64.ini"
if ((Test-Path $settings) -or (Test-Path $program) -or (Test-Path $own)) { throw 'a PotPlayer has settings here' }
$hadDaum = Test-Path 'HKCU:\Software\DAUM'
try {
    if ($Part -in 'all', 'file') {
        Write-Host '== 1. from the file'
        $null = Run 'file' @("--potplayer-file=$File")
    }
    reg.exe import $File 2>&1 | Out-Null
    if ($Part -in 'all', 'registry') {
        Write-Host '== 2. from the registry'
        $lines = Run 'registry' @()
        Check 'm20_registry_was_read' (@($lines | Where-Object { $_ -match 'm20_settings_are_read=PASS .* 11 groups' }).Count -eq 1)
    }
    if ($Part -in 'all', 'ini') {
        Write-Host '== 3. from the .ini file'
        New-Item -ItemType Directory -Force $folder | Out-Null
        New-Item -Force $program | Out-Null
        New-ItemProperty -Path $program -Name ProgramFolder -Value $folder -PropertyType String -Force | Out-Null
        Set-Content -Path "$folder\PotPlayerMini64.ini" -Encoding Unicode -Value "[Settings]`r`nPlayMoveTime0=7`r`nPlaySpeedUnit=NMMMMEOD"
        $lines = Run 'ini' @()
        Check 'm20_ini_counts_first' (@($lines | Where-Object { $_ -match 'm20_settings_are_read=PASS .* 2 groups' }).Count -eq 1)
    }
} finally {
    Remove-Item -Recurse -Force $settings, $program, $folder -ErrorAction SilentlyContinue
    if (-not $hadDaum) { Remove-Item -Recurse -Force 'HKCU:\Software\DAUM' -ErrorAction SilentlyContinue }
}
Check 'm20_registry_is_as_it_was' (-not (Test-Path $settings) -and -not (Test-Path $program))
