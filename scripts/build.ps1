# Builds dist\ from source. Needs no administrator rights and changes nothing outside the build folders.
#   powershell -ExecutionPolicy Bypass -File scripts\build.ps1 [-SkipTests]
param([switch]$SkipTests)
$ErrorActionPreference = 'Stop'
Set-Location (Split-Path $PSScriptRoot)
function Invoke-Step([string]$name, [scriptblock]$body) {
    Write-Output "== $name"
    & $body
    if ($LASTEXITCODE) { throw "$name failed ($LASTEXITCODE)" }
}
if (-not (Test-Path node_modules)) { Invoke-Step 'npm ci' { npm ci --ignore-scripts } }
if (-not $SkipTests) {
    Invoke-Step 'typecheck' { npm run typecheck }
    Invoke-Step 'lint' { npm run lint }
    Invoke-Step 'unit tests (ui)' { npm test }
}
Invoke-Step 'ui' { npm run build }
if (-not $SkipTests) {
    Invoke-Step 'format' { cargo fmt --all --check }
    Invoke-Step 'clippy' { cargo clippy --locked --workspace --all-targets -- -D warnings }
    Invoke-Step 'tests (core)' { cargo test --locked --workspace }
}
Push-Location src-tauri
try { Invoke-Step 'app and installer' { cargo tauri build --bundles nsis -- --locked } } finally { Pop-Location }

$target = (cargo metadata --format-version 1 --no-deps --locked | ConvertFrom-Json).target_directory
$setup = @(Get-ChildItem "$target\release\bundle\nsis\*-setup.exe" | Sort-Object LastWriteTime)[-1].FullName
New-Item -ItemType Directory -Force dist\portable, dist\installer | Out-Null
Copy-Item "$target\release\PacketLink.exe" dist\portable\PacketLink.exe -Force
Copy-Item $setup dist\installer\PacketLink-Setup-x64.exe -Force
foreach ($f in 'README_VI.md', 'SECURITY.md', 'docs\TEST_REPORT.md') { if (Test-Path $f) { Copy-Item $f dist\ -Force } }
$sums = foreach ($f in 'portable/PacketLink.exe', 'installer/PacketLink-Setup-x64.exe') {
    '{0}  {1}' -f (Get-FileHash "dist\$f" -Algorithm SHA256).Hash.ToLower(), $f
}
[IO.File]::WriteAllText("$PWD\dist\SHA256SUMS.txt", ($sums -join "`n") + "`n")
$sums
