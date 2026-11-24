# The desktop app for Windows: the Windows counterpart of `make desktop` (#591).
# Needs JDK 21, Maven, bun, Python 3, Rust (MSVC) and the Tauri CLI (cargo install tauri-cli --version "^2").
# Run from the repository root: powershell -File desktop\scripts\build-windows.ps1
$ErrorActionPreference = "Stop"
function Step($command) { & $command[0] $command[1..($command.Length - 1)]; if ($LASTEXITCODE) { throw "failed: $command" } }

Push-Location backend; Step @("mvn", "-q", "package", "-DskipTests"); Pop-Location
Push-Location frontend; Step @("bun", "install", "--frozen-lockfile"); Step @("bun", "run", "build"); Pop-Location
Step @("python", "desktop/scripts/fetch_runtime.py")
Push-Location desktop/src-tauri; Step @("cargo", "tauri", "build"); Pop-Location
