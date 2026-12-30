# Updates real installations from a server on this computer, and checks what comes out:
#   powershell -ExecutionPolicy Bypass -File tools\test-update.ps1
# It builds three versions with a key made for this run, and installs into target\update-test. Your
# own settings stay untouched. Quit your own wallpaper first, because only one can run. Takes some
# minutes, most of them for the first build. -NoBuild uses the programs of the last run.
param([switch]$NoBuild)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot
Set-Location $root
if (Get-Process synxengine -ErrorAction SilentlyContinue) { throw 'Quit the wallpaper in the tray first.' }
$test = "$root\target\update-test"
$port = 8917
$cargo = $env:CARGO_TARGET_DIR
$entry, $run = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\synxengine', 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
$real = $env:APPDATA, $env:LOCALAPPDATA
$parts = if ($NoBuild) { 'home', 'www' } else { 'home', 'www', 'files' }
foreach ($folder in $parts) { Remove-Item -Recurse -Force "$test\$folder" -ErrorAction SilentlyContinue }
New-Item -ItemType Directory -Force "$test\src", "$test\files", "$test\www\latest\download", "$test\home\roaming", "$test\home\local" | Out-Null

# --- Builds -------------------------------------------------------------------------------------
if (!$NoBuild) {
$rsa = New-Object Security.Cryptography.RSACng 3072
[IO.File]::WriteAllText("$test\files\key.xml", $rsa.ToXmlString($true))
[IO.File]::WriteAllBytes("$test\files\key.blob", $rsa.Key.Export([Security.Cryptography.CngKeyBlobFormat]::GenericPublicBlob))
[IO.File]::WriteAllText("$test\files\feed.txt", "http://localhost:$port")
robocopy $root "$test\src" /MIR /XD target dist .git /NFL /NDL /NJH /NJS /NP | Out-Null
$env:SYNXENGINE_TEST, $env:CARGO_TARGET_DIR = "$test\files", "$test\build"
Push-Location "$test\src"
foreach ($v in '90.0.1', '90.0.2', '90.0.3') {
    $toml = (Get-Content "$root\Cargo.toml" -Raw) -replace '(?m)^version = ".+"', "version = `"$v`""
    [IO.File]::WriteAllText("$test\src\Cargo.toml", $toml)
    # Cargo writes to its error stream, which is not an error.
    $ErrorActionPreference = 'Continue'
    cargo build -q --profile fast -p synxengine -p synxengine-settings -p synxengine-setup -p xtask
    if ($LASTEXITCODE) { throw 'The build failed.' }
    # The last version has a wallpaper that ends at once.
    if ($v -eq '90.0.3') { Copy-Item "$env:SystemRoot\System32\whoami.exe" "$test\build\fast\synxengine.exe" -Force }
    & "$test\build\fast\xtask.exe" dist "$test\build\fast" "$test\files\$v.exe" | Out-Null
    $ErrorActionPreference = 'Stop'
}
Remove-Item "$test\build\fast\synxengine.exe"
Pop-Location
$env:SYNXENGINE_TEST, $env:CARGO_TARGET_DIR = $null, $cargo
}
$rsa = New-Object Security.Cryptography.RSACng
$rsa.FromXmlString([IO.File]::ReadAllText("$test\files\key.xml"))

# --- Tools --------------------------------------------------------------------------------------
function Publish([string]$v, [string]$file = "$test\files\$v.exe") {
    $line = "synxengine $v $((Get-Item $file).Length) $((Get-FileHash $file).Hash.ToLower())"
    $sha, $padding = [Security.Cryptography.HashAlgorithmName]::SHA256, [Security.Cryptography.RSASignaturePadding]::Pkcs1
    $signature = $rsa.SignData([Text.Encoding]::ASCII.GetBytes($line), $sha, $padding)
    New-Item -ItemType Directory -Force "$test\www\download\v$v" | Out-Null
    Copy-Item $file "$test\www\download\v$v\synxengine-setup.exe" -Force
    [IO.File]::WriteAllText("$test\www\latest\download\synxengine-update.txt", "$line`n$(($signature | % { $_.ToString('x2') }) -join '')`n")
}
$app = "$test\home\local\Programs\synxengine"
function Installed { (Get-ItemProperty $entry).DisplayVersion }
function Wallpaper { Get-Process synxengine -ErrorAction SilentlyContinue | Where-Object { $_.Path -like "$app*" } }
function Report { (Get-Content "$test\home\local\synxengine\update.txt" -Raw) -split "`t" }
function Requests { @(Get-Content "$test\www\log.txt" -ErrorAction SilentlyContinue).Count }
function Check([string]$name, [bool]$ok) {
    if ($ok) { Write-Host "ok      $name" } else { $script:failed++; Write-Host "FAILED  $name" -ForegroundColor Red }
}
# Start-Process -Wait would also wait for the wallpaper that a setup file starts.
function Run([string]$file, [string[]]$arguments) {
    $p = Start-Process $file $arguments -PassThru
    $null = $p.Handle
    if (!$p.WaitForExit(60000)) { throw "$file did not end." }
    $p.ExitCode
}
function Update([string[]]$arguments = @('--update', '--manual')) { Run "$app\synxengine-setup.exe" $arguments }
function Install([string]$v) { Check "$v installs" ((Run "$test\files\$v.exe" '--silent') -eq 0) }
function Until([scriptblock]$done, [int]$seconds) {
    $end = (Get-Date).AddSeconds($seconds)
    while (!(& $done)) { if ((Get-Date) -gt $end) { return $false }; Start-Sleep -Milliseconds 100 }
    $true
}

$failed = 0
$server = Start-Job -ArgumentList "$test\www", $port {
    param($www, $port)
    $http = New-Object Net.HttpListener
    $http.Prefixes.Add("http://localhost:$port/")
    $http.Start()
    while ($true) {
        $c = $http.GetContext()
        Add-Content "$www\log.txt" $c.Request.Url.AbsolutePath
        $file = Join-Path $www $c.Request.Url.AbsolutePath
        if (Test-Path $file -PathType Leaf) {
            $data = [IO.File]::ReadAllBytes($file)
            $c.Response.ContentLength64 = $data.Length
            $c.Response.OutputStream.Write($data, 0, $data.Length)
        } else { $c.Response.StatusCode = 404 }
        $c.Response.Close()
    }
}
if (Test-Path $entry) { reg export 'HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\synxengine' "$test\files\entry.reg" /y | Out-Null }
$start = (Get-ItemProperty $run).synxengine
try {
    $env:APPDATA, $env:LOCALAPPDATA = "$test\home\roaming", "$test\home\local"
    New-Item -ItemType Directory -Force "$env:APPDATA\Microsoft\Windows\Start Menu\Programs" | Out-Null

    # --- An update by itself, with the window open ----------------------------------------------
    Install '90.0.1'
    Check 'the first version is installed and runs' ((Installed) -eq '90.0.1' -and (Wallpaper))
    Start-Process "$app\synxengine-settings.exe"
    Start-Sleep 3
    $window = Get-Process synxengine-settings | Where-Object { $_.Path -like "$app*" }
    $old = (Wallpaper).Id
    Publish '90.0.2'
    $clock = [Diagnostics.Stopwatch]::StartNew()
    Check 'the wallpaper finds the new version by itself' (Until { (Installed) -eq '90.0.2' } 60)
    Write-Host "        after $([int]$clock.Elapsed.TotalSeconds) seconds"
    Check 'the new wallpaper runs' ((Wallpaper) -and (Wallpaper).Id -ne $old)
    Check 'it runs at normal priority' ((Wallpaper).PriorityClass -eq 'Normal')
    Check 'the open window stays open' (!$window.HasExited)
    Check 'the report says so' ((Report)[0] -eq 'installed' -and (Report)[2] -eq '90.0.2')
    Check 'start with Windows stays off' (!(Get-ItemProperty $run).synxengine)
    Stop-Process $window
    $asked = Requests
    Start-Sleep 22
    Check 'the new version does not ask again at once' ((Requests) -eq $asked)
    Check 'the next look finds nothing newer' ((Update '--update') -eq 0 -and (Report)[0] -eq 'current')
    Check 'and downloads nothing' ((Requests) -eq $asked + 1)
    $names = (Get-ChildItem $app).Name -join ' '
    Check "nothing is left over ($names)" ($names -eq 'synxengine-settings.exe synxengine-setup.exe synxengine.exe')

    # --- Releases that must be refused ------------------------------------------------------------
    $before = (Get-FileHash "$app\*.exe").Hash -join ''
    $running = (Wallpaper).Id
    function Refused([string]$name, [string]$why) {
        $code = Update
        $same = ((Get-FileHash "$app\*.exe").Hash -join '') -eq $before -and (Wallpaper).Id -eq $running
        Check "$name ($((Report)[4].Trim()))" ($code -eq 1 -and $same -and (Report)[4] -like "*$why*")
    }
    Publish '90.0.3'
    $file = "$test\www\download\v90.0.3\synxengine-setup.exe"
    $data = [IO.File]::ReadAllBytes($file); $data[5000] = $data[5000] -bxor 1; [IO.File]::WriteAllBytes($file, $data)
    Refused 'a changed setup file is refused' 'damaged'
    $text = "$test\www\latest\download\synxengine-update.txt"
    [IO.File]::WriteAllText($text, ([IO.File]::ReadAllText($text) -replace '90\.0\.3', '90.0.4'))
    Refused 'a changed description is refused' 'not signed'
    Remove-Item $text
    Refused 'a release without a description changes nothing' 'no update file'
    Publish '90.0.1'
    Check 'an older version is not installed' ((Update) -eq 0 -and (Report)[0] -eq 'current' -and (Installed) -eq '90.0.2')

    # --- A new version that does not start --------------------------------------------------------
    Publish '90.0.3'
    Check 'a version that does not start is taken back' ((Update) -eq 1 -and (Report)[3] -eq '90.0.3')
    Write-Host "        $((Report)[4].Trim())"
    Check 'the old files are back' (((Get-FileHash "$app\*.exe").Hash -join '') -eq $before -and (Installed) -eq '90.0.2')
    Check 'the old wallpaper runs again' (Until { (Wallpaper) } 5)
    $asked = Requests
    Check 'it is not tried again by itself' ((Update '--update') -eq 0 -and (Requests) -eq $asked + 1)

    # --- What the user turned off stays off -------------------------------------------------------
    Stop-Process (Wallpaper)
    Install '90.0.1'
    Stop-Process (Wallpaper)
    Publish '90.0.2'
    Check 'an update works while the wallpaper is off' ((Update) -eq 0 -and (Installed) -eq '90.0.2')
    Check 'and leaves it off' (!(Wallpaper))
    Install '90.0.1'
    Stop-Process (Wallpaper)
    New-Item -ItemType Directory -Force "$env:APPDATA\synxengine" | Out-Null
    [IO.File]::WriteAllText("$env:APPDATA\synxengine\config.txt", "updates=false`n")
    $asked = Requests
    Start-Process "$app\synxengine.exe"
    Start-Sleep 22
    Check 'without automatic updates it asks for nothing' ((Requests) -eq $asked)
    Check 'the button still works then' ((Update) -eq 0 -and (Installed) -eq '90.0.2')

    $null = Run "$app\synxengine-setup.exe" '--uninstall', '--silent'
    Check 'it can be removed' (Until { !(Test-Path $app) -and !(Test-Path $entry) } 20)
} finally {
    Get-Process synxengine, synxengine-settings, synxengine-setup -ErrorAction SilentlyContinue |
        Where-Object { $_.Path -like "$test*" } | Stop-Process
    Stop-Job $server; Remove-Job $server
    $env:APPDATA, $env:LOCALAPPDATA = $real
    Remove-Item $entry -Recurse -ErrorAction SilentlyContinue
    if (Test-Path "$test\files\entry.reg") { cmd /c "reg import `"$test\files\entry.reg`" >nul 2>&1" }
    if ($start) { Set-ItemProperty $run synxengine $start } else { Remove-ItemProperty $run synxengine -ErrorAction SilentlyContinue }
}
if ($failed) { Write-Host "$failed failed."; exit 1 }
Write-Host 'All update tests passed.'
