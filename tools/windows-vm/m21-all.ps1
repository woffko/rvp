# M21 checks on the Windows test VM (session 0 over SSH, software OpenGL, no
# sound device): the remote control page for a phone's browser.
#
# Layout: this file and run.ps1 in C:\rvp-test, the bundle in
# C:\rvp-test\rvp-bundle, and rvp-shell's unit tests (`cargo xwin test
# --release --no-run -p rvp-shell`) as C:\rvp-test\m21\shell-tests.exe.
#
# 1. The unit tests of the networks and of the firewall's rule
#    (shell/src/networks.rs): they make rules for the test program alone and
#    remove them; an administrator's session gets no prompt.
# 2. The self-test (`--selftest=m21`, shell/qml/SelfTestM21.qml) in the
#    VM's network.
#    Then the access rules of the folder with the phones' keys.
# 3. With -Serve SECONDS only the self-test that waits for a browser
#    elsewhere in the network: pass this script's output to
#    tools/phone/rvp.mjs there.
param(
    [string]$Exe = 'C:\rvp-test\rvp-bundle\rvp.exe',
    [string]$Tests = 'C:\rvp-test\m21\shell-tests.exe',
    [int]$Serve = 0
)
$bundle = Split-Path $Exe
$out = 'C:\rvp-test\out\m21'

function Check([string]$name, [bool]$ok, [string]$detail = '') {
    Write-Host "check $name=$(if ($ok) { 'PASS' } else { 'FAIL' }) $detail"
}
if ($Serve -eq 0) {
    if (Test-Path $Tests) {
        # The libraries of the bundle, which the program links.
        Copy-Item $Tests "$bundle\rvp-shell-tests.exe" -Force
        $env:RVP_TEST_FIREWALL = '1'
        Push-Location $bundle
        $lines = & "$bundle\rvp-shell-tests.exe" networks --nocapture --test-threads=1 2>&1 | ForEach-Object { "$_" }
        $ended = $LASTEXITCODE
        Pop-Location
        Remove-Item Env:RVP_TEST_FIREWALL
        $lines | Select-String 'test |panicked|left:|right:|Network ' | ForEach-Object { Write-Host $_.Line }
        Check 'm21_networks_and_firewall' ($ended -eq 0) "exit $ended"
        $left = @(netsh advfirewall firewall show rule name=all dir=in verbose | Select-String 'rvp-shell-tests').Count
        Check 'm21_no_rule_left' ($left -eq 0) "$left"
        Remove-Item "$bundle\rvp-shell-tests.exe" -Force
    } else {
        Write-Host "no ${Tests}: the firewall's rule is not checked"
    }
}
Remove-Item -Recurse -Force C:\rvp-test\state, C:\rvp-test\config, $out -ErrorAction SilentlyContinue
New-Item -ItemType Directory -Force C:\rvp-test\config, $out | Out-Null
Set-Content -Path C:\rvp-test\config\settings.json -Value '{ "ipc-server": "", "general": { "check-updates": false } }' -Encoding ascii
$all = @('--selftest=m21', "--out=$out", '--mpv-options=ao=null')
if ($Serve -gt 0) { $all += "--phone-serve=$Serve" }
$all += "$bundle\fixture-60s.mkv"
$failed = $true
& "$PSScriptRoot\run.ps1" -Exe $Exe -Extra $all | ForEach-Object {
    if ($_ -match '^failures=0') { $failed = $false }
    if ($_ -match '^check |^failures|^exit|^m21_') { Write-Host $_ }
}
Check 'm21_self_test' (-not $failed)
# The folder with the phones' keys: the user and SYSTEM alone, by rules of
# its own, which its files take from it.
$keys = 'C:\rvp-test\state\phone-page'
$me = [Security.Principal.WindowsIdentity]::GetCurrent().User.Value
$expected = (@('S-1-5-18', $me) | Sort-Object) -join ' '
foreach ($path in @($keys) + @(Get-ChildItem $keys -Force | ForEach-Object { $_.FullName })) {
    $rules = (Get-Acl $path).GetAccessRules($true, $true, [Security.Principal.SecurityIdentifier])
    $who = (@($rules | ForEach-Object { $_.IdentityReference.Value }) | Sort-Object -Unique) -join ' '
    Check 'm21_keys_private' ($who -eq $expected) "$(Split-Path $path -Leaf): $who"
}
