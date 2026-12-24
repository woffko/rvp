# RVP's update of itself (D23) on the Windows test VM (session 0 over SSH):
# the installed copy (in a folder with a space) and the portable copy.
#
# Each copy of the older build is offered the newer one from a folder
# (--update-feed), downloads it, closes, installs it and starts again:
# `rvp --selftest=update` presses the window's buttons while a film plays,
# and this script checks what is on the disk after it. The installer keeps
# the language the first installation chose, a removed Start menu entry
# stays removed, and its uninstaller leaves the registry as it was. The
# portable copy keeps its settings and the files the ZIP does not name.
# The RVP that starts after each update is ended by its process number, and
# a plain start then asks GitHub itself.
#
# Layout, in C:\rvp-test\update: old\RVP-*-setup.exe and
# old\RVP-*-portable.zip (the older version); feed\releases.json and
# feed\vVERSION\ with the newer version's files, by the names a release
# gives them; associations.tsv. The film is
# C:\rvp-test\rvp-bundle\fixture-60s.mkv.
param([string]$Version, [ValidateSet('all', 'installed', 'portable')][string]$Part = 'all')
$base = 'C:\rvp-test\update'
$film = 'C:\rvp-test\rvp-bundle\fixture-60s.mkv'
$setup = Get-ChildItem "$base\old\RVP-*-setup.exe" | Select-Object -First 1
$zip = Get-ChildItem "$base\old\RVP-*-portable.zip" | Select-Object -First 1
$shortcut = "$env:APPDATA\Microsoft\Windows\Start Menu\Programs\RVP.lnk"
$script:failures = 0

function Check([string]$Name, [bool]$Ok, [string]$Detail = '') {
    if ($Ok) { Write-Host "check $Name=PASS $Detail" } else { $script:failures++; Write-Host "check $Name=FAIL $Detail" }
}

function WaitUntil([scriptblock]$Done, [int]$Seconds) {
    $deadline = (Get-Date).AddSeconds($Seconds)
    while (-not (& $Done)) {
        if ((Get-Date) -ge $deadline) { return $false }
        Start-Sleep -Milliseconds 300
    }
    return $true
}

function KeyText([string]$Path) {
    if (-not (Test-Path "Registry::$Path")) { return "$Path absent" }
    $lines = @("$Path")
    $key = Get-Item "Registry::$Path"
    foreach ($name in ($key.GetValueNames() | Sort-Object)) { $lines += "$Path :: $name = $($key.GetValue($name))" }
    foreach ($sub in (Get-ChildItem "Registry::$Path" | Sort-Object Name)) { $lines += KeyText $sub.Name }
    return ($lines -join "`n")
}

$types = (Get-Content "$base\associations.tsv" | Where-Object { $_ -and -not $_.StartsWith('#') } |
    ForEach-Object { ($_ -split "`t")[0] })
function Snapshot {
    $keys = @('HKEY_CURRENT_USER\Software\Classes\Applications\rvp.exe', 'HKEY_CURRENT_USER\Software\RVP',
        'HKEY_CURRENT_USER\Software\Microsoft\Windows\CurrentVersion\Uninstall\RVP')
    foreach ($type in $types) {
        $keys += "HKEY_CURRENT_USER\Software\Classes\.$type", "HKEY_CURRENT_USER\Software\Classes\RVP.$type"
    }
    return ($keys | ForEach-Object { KeyText $_ }) -join "`n"
}

# The RVP that runs from `$Folder` now, if any.
function Running([string]$Folder) {
    Get-Process rvp -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq "$Folder\rvp.exe" }
}

# Updates the copy in `$Folder`, whose settings and state are in `$Config`
# and `$State`, and checks the RVP that starts after it.
function Update([string]$Name, [string]$Folder, [string]$Config, [string]$State) {
    $out = "$base\out-$Name"
    Remove-Item -Recurse -Force $out -ErrorAction SilentlyContinue
    New-Item -ItemType Directory -Force $out, $Config, $State | Out-Null
    Set-Content "$Config\settings.json" '{ "log": { "level": "info" }, "ipc-server": "", "general": { "file-close": "keep" } }' -Encoding ascii
    $env:QT_OPENGL = 'software'
    $env:RVP_TEST_HOOKS = '1'
    Push-Location $Folder
    $feed = 'file:///' + ("$base\feed" -replace '\\', '/')
    # The new RVP inherits a pipe of this script's and would hold it open:
    # the output goes to a file.
    $first = Start-Process "$Folder\rvp.exe" -PassThru -RedirectStandardOutput "$out\out.txt" -RedirectStandardError "$out\err.txt" `
        -ArgumentList '--selftest=update', "--update-feed=$feed", "--update-version=$Version", "--out=$out", '--mpv-options=ao=null', $film
    [void]$first.Handle
    if (-not $first.WaitForExit(240000)) { Stop-Process -Id $first.Id }
    Pop-Location
    Remove-Item Env:RVP_TEST_HOOKS
    $output = Get-Content "$out\out.txt", "$out\err.txt"
    $output | Select-String '^check |^failures=' | ForEach-Object { Write-Host "  $($_.Line)" }
    Check "${Name}_selftest" ([bool]($output | Select-String '^failures=0'))
    $clock = [Diagnostics.Stopwatch]::StartNew()
    $started = WaitUntil { Running $Folder } 180
    $new = Running $Folder | Select-Object -First 1
    Check "${Name}_starts_again" $started "process $($new.Id), $([int]$clock.Elapsed.TotalSeconds) s after the old one"
    # The new RVP reads what the old one left (`pending`) when it starts.
    $told = WaitUntil {
        $kept = Get-Content "$State\updates\state.json" -Raw -ErrorAction SilentlyContinue | ConvertFrom-Json
        $null -ne $kept -and $null -eq $kept.pending
    } 60
    Check "${Name}_nothing_pending" $told
    Check "${Name}_program_replaced" ((Get-Item "$Folder\rvp.exe").VersionInfo.ProductVersion -eq $Version) `
        "$((Get-Item "$Folder\rvp.exe").VersionInfo.ProductVersion)"
    # A thread of the new RVP's removes the old files and the download.
    $cleared = WaitUntil {
        -not (Get-ChildItem "$State\updates" -File -ErrorAction SilentlyContinue | Where-Object { $_.Length -gt 1MB }) -and
            -not (Test-Path "$Folder\rvp-update")
    } 120
    Check "${Name}_leaves_nothing" $cleared "$(Get-ChildItem "$State\updates" -Name -ErrorAction SilentlyContinue)"
    if ($new) {
        Stop-Process -Id $new.Id
        [void](WaitUntil { -not (Running $Folder) } 20)
    }
    # A plain start asks GitHub itself. No screen shows its window here, so
    # its log stays closed: the standard error has the answer.
    $plain = Start-Process "$Folder\rvp.exe" -PassThru -RedirectStandardOutput "$out\plain.txt" -RedirectStandardError "$out\plain-err.txt"
    [void](WaitUntil { Select-String -Path "$out\plain-err.txt" -Pattern 'updates: ' -Quiet } 60)
    $answer = Select-String -Path "$out\plain-err.txt" -Pattern 'updates: ' | Select-Object -Last 1 | ForEach-Object { $_.Line }
    Check "${Name}_asks_github" ("$answer" -match 'is the newest|is available') "$answer"
    Stop-Process -Id $plain.Id
    [void](WaitUntil { -not (Running $Folder) } 20)
}

if ($Part -ne 'portable') {
    Write-Host '== the installed copy'
    $folder = "$base\R V P"
    if (Test-Path "$folder\rvp.exe") { throw "$folder is still there: uninstall it first" }
    $before = Snapshot
    $home1 = "$base\home-installed"
    Remove-Item -Recurse -Force $home1 -ErrorAction SilentlyContinue
    # Ukrainian (1058): the update must keep it.
    Start-Process -Wait -FilePath $setup.FullName -ArgumentList "/S /LANG=1058 /D=$folder"
    Check 'installed' (Test-Path "$folder\rvp.exe") $setup.Name
    Remove-Item $shortcut -ErrorAction SilentlyContinue
    $env:RVP_CONFIG_DIR = "$home1\config"
    $env:RVP_STATE_DIR = "$home1\state"
    Update 'installed' $folder "$home1\config" "$home1\state"
    Remove-Item Env:RVP_CONFIG_DIR, Env:RVP_STATE_DIR
    $uninstall = Get-ItemProperty 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\RVP' -ErrorAction SilentlyContinue
    Check 'installed_version' ("$($uninstall.DisplayVersion)" -like "$Version*") "$($uninstall.DisplayVersion)"
    $language = (Get-ItemProperty 'HKCU:\Software\RVP' -ErrorAction SilentlyContinue).InstallerLanguage
    Check 'installed_language_kept' ("$language" -eq '1058') "$language"
    Check 'installed_start_menu_stays_removed' (-not (Test-Path $shortcut))
    $ended = WaitUntil { -not (Get-Process | Where-Object { $_.Path -like "$home1\state\updates\*" }) } 20
    Check 'installer_ended' $ended
    Start-Process -Wait -FilePath "$folder\uninstall.exe" -ArgumentList '/S'
    Check 'uninstalled' (WaitUntil { -not (Test-Path $folder) } 120) $folder
    $after = Snapshot
    Check 'registry_as_before' ($after -eq $before)
    if ($after -ne $before) {
        Compare-Object ($before -split "`n") ($after -split "`n") | ForEach-Object { Write-Host "  $($_.SideIndicator) $($_.InputObject)" }
    }
}

if ($Part -ne 'installed') {
    Write-Host '== the portable copy'
    $unpacked = "$base\portable"
    Remove-Item -Recurse -Force $unpacked -ErrorAction SilentlyContinue
    New-Item -ItemType Directory -Force $unpacked | Out-Null
    & "$env:SystemRoot\System32\tar.exe" -xf $zip.FullName -C $unpacked
    $folder = (Get-ChildItem $unpacked -Recurse -Filter rvp.exe | Select-Object -First 1).DirectoryName
    Set-Content "$folder\my notes.txt" 'the user''s' -Encoding ascii
    Remove-Item Env:RVP_CONFIG_DIR, Env:RVP_STATE_DIR -ErrorAction SilentlyContinue
    # Portable mode: the settings beside rvp.exe, the state in `state`.
    Update 'portable' $folder $folder "$folder\state"
    Check 'portable_marker_kept' (Test-Path "$folder\rvp.portable")
    Check 'portable_own_file_kept' (Test-Path "$folder\my notes.txt")
    Check 'portable_settings_kept' ([bool](Select-String -Path "$folder\settings.json" -Pattern '"level": "info"' -Quiet))
}
Write-Host "failures=$script:failures"
exit $script:failures
