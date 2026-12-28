# Everything that must pass before a commit: format, lints and tests of the whole workspace.
#   powershell -ExecutionPolicy Bypass -File tools\check.ps1
$env:RUSTUP_TOOLCHAIN = 'stable-x86_64-pc-windows-msvc'
$env:CARGO_TARGET_DIR = 'target\check'
$steps = @(
    @('fmt', '--check'),
    @('clippy', '--profile', 'fast', '--workspace', '--all-targets', '--', '-D', 'warnings'),
    @('test', '--profile', 'fast', '--workspace', '-q')
)
foreach ($step in $steps) {
    cargo @step
    if ($LASTEXITCODE) { Write-Host "cargo $step failed"; exit 1 }
}
Write-Host 'All checks passed.'
