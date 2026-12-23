# M14 checks on the Windows test VM (session 0 over SSH, software OpenGL,
# no sound device, no GPU). Copy this file and run.ps1 to C:\rvp-test with
# the bundle in C:\rvp-test\rvp-bundle, fixture-60s.mkv and
# fixture-tone.ogg next to rvp.exe, the test copy of BlackSpace in
# C:\rvp-test\BlackSpace_en.dsf, and the headless tests built for Windows
# next to the bundle's libmpv-2.dll:
#   cargo xwin test --no-run --release --target x86_64-pc-windows-msvc \
#       -p rvp-app --test settings --test translations --test menus \
#       --test spectrum_live
#   cargo xwin test --no-run --release --target x86_64-pc-windows-msvc \
#       -p rvp-skin --test synthetic
# copied as rvp-bundle\settings.exe, translations.exe, menus.exe,
# spectrum.exe (the skins' spectrum on Windows' FFmpeg) and synthetic.exe. synthetic.exe reads its geometry snapshot where the
# build had it: copy crates/skin/tests/snapshots/synthetic-100x60.txt to
# C:\home\<user>\rvp\crates\skin\tests\snapshots after a change to it.
# translations.exe reads the translations the same way: copy shell/i18n/*.ts
# to C:\home\<user>\rvp\shell\i18n and packaging/linux/rvp.desktop to
# C:\home\<user>\rvp\packaging\linux after a change to them.
#
# 1. The M14 self-test (`--selftest=m14 --registry-check`,
#    shell/qml/SelfTestM14.qml) with RVP Default and with BlackSpace: skin
#    switching, colour themes, opacity, the audio skin, auto hide and the
#    on-screen control, copied times, menu files and styles, OSD and info
#    items, Playback/System Info, presets, the Accessibility options, the
#    interface in Russian, the settings window's search and Reset Page,
#    the playlist's thumbnail images, and on Windows the Run key and the
#    file types in the current user's registry (each put back).
# 2. The registry after the runs: no Run value, and the RVP.* types the
#    VM had before (an installed copy's) and no more; without an installed
#    copy, RVP's application registration the self-test left goes too.
# 3. With Windows' app theme dark (the steps above run in the VM's own,
#    light): the settings window's pages (`--selftest=language`: every
#    text fits and stands out from the window) and the screenshot tour's
#    windows, saved in C:\rvp-test\out\m14-dark to be looked through. The
#    current user's theme (AppsUseLightTheme) is put back.
# 4. The headless tests: settings and presets, the translations, the menus
#    and the synthetic skin.
param(
    [string]$Exe = 'C:\rvp-test\rvp-bundle\rvp.exe',
    [string]$Skin = 'C:\rvp-test\BlackSpace_en.dsf'
)
$bundle = Split-Path $Exe
$filter = 'DPI|DpiAware|^grabbed=|^qt\.|pw\.conf|ametadata|astats|Parsed_'

function Get-RvpTypes {
    @(Get-ChildItem 'HKCU:\Software\Classes' -ErrorAction SilentlyContinue |
        Where-Object { $_.PSChildName -like 'RVP.*' }).Count
}
$typesBefore = Get-RvpTypes

$runs = @(
    @{ Name = 'default'; Skin = @() },
    @{ Name = 'blackspace'; Skin = @("--skin=$Skin") }
)
foreach ($run in $runs) {
    $out = "C:\rvp-test\out\m14-$($run.Name)"
    Remove-Item -Recurse -Force C:\rvp-test\state, C:\rvp-test\config, $out -ErrorAction SilentlyContinue
    New-Item -ItemType Directory -Force C:\rvp-test\config, $out | Out-Null
    Set-Content -Path C:\rvp-test\config\settings.json -Value '{ "ipc-server": "" }' -Encoding ascii
    if ($run.Skin.Count -gt 0 -and -not (Test-Path $Skin)) {
        Write-Host "check m14_$($run.Name)=SKIPPED no $Skin"
        continue
    }
    Write-Host "== M14 self-test: $($run.Name)"
    $extra = @('--selftest=m14', '--registry-check', "--out=$out", '--mpv-options=ao=null') + $run.Skin +
        @("$bundle\fixture-60s.mkv", "$bundle\fixture-tone.ogg")
    & "$PSScriptRoot\run.ps1" -Exe $Exe -Extra $extra | Select-String -NotMatch $filter |
        ForEach-Object { Write-Host $_.Line }
}

Write-Host '== the registry after the runs'
$runValue = Get-ItemProperty -Path 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run' -Name RVP `
    -ErrorAction SilentlyContinue
Write-Host "check run_key_left_clean=$(if ($null -eq $runValue) { 'PASS' } else { 'FAIL' })"
$typesAfter = Get-RvpTypes
Write-Host "check types_left_clean=$(if ($typesAfter -eq $typesBefore) { 'PASS' } else { 'FAIL' }) before $typesBefore after $typesAfter"
# With every type off, Apply to System keeps RVP registered as an
# application ("Open with"). Without an installed copy before, that came
# from the self-test: it goes, or m8-all.ps1 takes it for the VM's own and
# misses it after the uninstaller.
if ($typesBefore -eq 0 -and -not (Test-Path 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\RVP')) {
    Remove-Item -Recurse -Force 'HKCU:\Software\RVP', 'HKCU:\Software\Classes\Applications\rvp.exe' `
        -ErrorAction SilentlyContinue
    Remove-ItemProperty -Path 'HKCU:\Software\RegisteredApplications' -Name RVP -ErrorAction SilentlyContinue
}

$themeKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize'
$themeBefore = (Get-ItemProperty $themeKey -ErrorAction SilentlyContinue).AppsUseLightTheme
$out = 'C:\rvp-test\out\m14-dark'
Remove-Item -Recurse -Force $out -ErrorAction SilentlyContinue
New-Item -ItemType Directory -Force $out | Out-Null
try {
    Set-ItemProperty $themeKey AppsUseLightTheme 0 -Type DWord
    foreach ($mode in @(@('--selftest=language', '--language=ru'), @('--selftest=tour', '--tour-grab'))) {
        Write-Host "== the dark app theme: $mode"
        Remove-Item -Recurse -Force C:\rvp-test\state, C:\rvp-test\config -ErrorAction SilentlyContinue
        New-Item -ItemType Directory -Force C:\rvp-test\config | Out-Null
        Set-Content -Path C:\rvp-test\config\settings.json -Value '{ "ipc-server": "" }' -Encoding ascii
        $extra = $mode + @("--out=$out", '--mpv-options=ao=null', "$bundle\fixture-60s.mkv",
            "$bundle\fixture-chapters.mkv")
        & "$PSScriptRoot\run.ps1" -Exe $Exe -Extra $extra | Select-String -NotMatch $filter |
            Select-String -Pattern '^(check |failures=|exit=)' | ForEach-Object { Write-Host $_.Line }
    }
} finally {
    if ($null -eq $themeBefore) {
        Remove-ItemProperty $themeKey AppsUseLightTheme -ErrorAction SilentlyContinue
    } else {
        Set-ItemProperty $themeKey AppsUseLightTheme $themeBefore -Type DWord
    }
}

$env:RVP_TEST_SKIN = $Skin
foreach ($test in @('settings', 'translations', 'menus', 'spectrum', 'synthetic')) {
    Write-Host "== headless tests: $test"
    $binary = "$bundle\$test.exe"
    if (-not (Test-Path $binary)) {
        Write-Host "check headless_$test=SKIPPED no $test.exe"
        continue
    }
    Push-Location $bundle
    $lines = & $binary --test-threads=1 2>&1 | ForEach-Object { "$_" }
    $code = $LASTEXITCODE
    Pop-Location
    $lines | Select-String -Pattern 'test result|panicked|FAILED' | ForEach-Object { Write-Host $_.Line }
    Write-Host "check headless_$test=$(if ($code -eq 0) { 'PASS' } else { 'FAIL' })"
}
