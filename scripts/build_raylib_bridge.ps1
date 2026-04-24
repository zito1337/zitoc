$ErrorActionPreference = "Stop"

$repoRoot = Split-Path -Parent $PSScriptRoot
$manifest = Join-Path $repoRoot "native\zito_raylib_bridge\Cargo.toml"
$output = Join-Path $repoRoot "native\zito_raylib_bridge\target\release\zito_raylib_bridge.dll"
$dest = Join-Path $repoRoot "lib\zito_raylib_bridge.dll"

cargo build --manifest-path $manifest --release --offline
Copy-Item -Force $output $dest

Write-Host "Updated $dest"
