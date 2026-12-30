# Builds and signs the files of a release: dist\synxengine-setup.exe and dist\synxengine-update.txt.
#   powershell -ExecutionPolicy Bypass -File tools\release.ps1
# Publish both under the tag v<version>. Installed copies then update themselves.
# The private key is in the certificate store of the account that makes releases. Without it, users
# have to install the next version by hand, so keep a backup of it.
param([string]$Subject = 'CN=synxengine, O=synx7')
$ErrorActionPreference = 'Stop'
Set-Location (Split-Path $PSScriptRoot)
if ($env:SYNXENGINE_TEST) { throw 'SYNXENGINE_TEST is set. This would build an updater for tests.' }

$public = [IO.File]::ReadAllBytes("$PWD\assets\release-public.blob")
$rsa = Get-ChildItem Cert:\CurrentUser\My | Where-Object { $_.Subject -eq $Subject -and $_.HasPrivateKey } |
    ForEach-Object { [Security.Cryptography.X509Certificates.RSACertificateExtensions]::GetRSAPrivateKey($_) } |
    Where-Object { !(Compare-Object $public $_.Key.Export([Security.Cryptography.CngKeyBlobFormat]::GenericPublicBlob) -SyncWindow 0) } |
    Select-Object -First 1
if (!$rsa) { throw 'The key that belongs to assets\release-public.blob is not on this computer.' }

# Keep the folders of this computer out of the programs.
$folders = @{ "$env:USERPROFILE\.cargo" = 'cargo'; "$env:USERPROFILE\.rustup" = 'rustup'; "$PWD" = 'synxengine' }
$remap = ($folders.GetEnumerator() | ForEach-Object { "'--remap-path-prefix=$($_.Key)=$($_.Value)'" }) -join ','
$config = "target.x86_64-pc-windows-gnullvm.rustflags=[$remap]"
cargo build --release --locked --config $config -p synxengine -p synxengine-settings -p synxengine-setup
if ($LASTEXITCODE) { throw 'The build failed.' }
cargo run --release --locked -p xtask -- dist target\release dist\synxengine-setup.exe
if ($LASTEXITCODE) { throw 'The setup file could not be made.' }

$version = [regex]::Match((Get-Content Cargo.toml -Raw), '(?m)^version = "(.+)"').Groups[1].Value
$setup = Get-Item dist\synxengine-setup.exe
$hash = (Get-FileHash $setup -Algorithm SHA256).Hash.ToLower()
$line = "synxengine $version $($setup.Length) $hash"
$sha, $padding = [Security.Cryptography.HashAlgorithmName]::SHA256, [Security.Cryptography.RSASignaturePadding]::Pkcs1
$signature = $rsa.SignData([Text.Encoding]::ASCII.GetBytes($line), $sha, $padding)
$hex = ($signature | ForEach-Object { $_.ToString('x2') }) -join ''
[IO.File]::WriteAllText("$PWD\dist\synxengine-update.txt", "$line`n$hex`n")
$line
