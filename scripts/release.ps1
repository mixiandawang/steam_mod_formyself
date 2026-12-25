param(
    [Parameter(Mandatory = $true)]
    [ValidatePattern('^\d+\.\d+\.\d+$')]
    [string]$Version,

    [switch]$DryRun
)

$ErrorActionPreference = "Stop"

$RepoRoot = Split-Path -Parent $PSScriptRoot
Push-Location $RepoRoot

try {
    $env:PATH = "$env:USERPROFILE\.cargo\bin;$env:PATH"

    $status = git status --porcelain
    if (-not [string]::IsNullOrWhiteSpace($status)) {
        throw "Working tree is not clean. Commit or stash your changes before running scripts/release.ps1."
    }

    $tag = "v$Version"
    $existingTag = git tag -l $tag
    if (-not [string]::IsNullOrWhiteSpace($existingTag)) {
        throw "Git tag '$tag' already exists."
    }

    Write-Host "Preparing release $tag ..." -ForegroundColor Cyan

    # 1. package.json
    $pkgPath = Join-Path $RepoRoot "package.json"
    $pkgText = Get-Content -LiteralPath $pkgPath -Raw -Encoding UTF8
    $pkgUpdated = [regex]::Replace($pkgText, '("version"\s*:\s*")([^"]+)(")', "`${1}$Version`${3}", 1)
    [System.IO.File]::WriteAllText($pkgPath, $pkgUpdated, [System.Text.UTF8Encoding]::new($false))

    # 2. package-lock.json (root version if present)
    $pkgLockPath = Join-Path $RepoRoot "package-lock.json"
    if (Test-Path -LiteralPath $pkgLockPath) {
        $lockText = Get-Content -LiteralPath $pkgLockPath -Raw -Encoding UTF8
        $lockUpdated = [regex]::Replace($lockText, '("name"\s*:\s*"sworkshop-downloader-ui",\s*\r?\n\s*"version"\s*:\s*")([^"]+)(")', "`${1}$Version`${3}")
        [System.IO.File]::WriteAllText($pkgLockPath, $lockUpdated, [System.Text.UTF8Encoding]::new($false))
    }

    # 3. src-tauri/tauri.conf.json
    $tauriConfPath = Join-Path $RepoRoot "src-tauri\tauri.conf.json"
    $tauriText = Get-Content -LiteralPath $tauriConfPath -Raw -Encoding UTF8
    $tauriUpdated = [regex]::Replace($tauriText, '("version"\s*:\s*")([^"]+)(")', "`${1}$Version`${3}", 1)
    [System.IO.File]::WriteAllText($tauriConfPath, $tauriUpdated, [System.Text.UTF8Encoding]::new($false))

    # 4. src-tauri/Cargo.toml ([package] version only)
    $cargoTomlPath = Join-Path $RepoRoot "src-tauri\Cargo.toml"
    $cargoText = Get-Content -LiteralPath $cargoTomlPath -Raw -Encoding UTF8
    $cargoUpdated = [regex]::Replace($cargoText, '(?m)^(\[package\][\s\S]*?^version\s*=\s*")([^"]+)(")', "`${1}$Version`${3}", 1)
    [System.IO.File]::WriteAllText($cargoTomlPath, $cargoUpdated, [System.Text.UTF8Encoding]::new($false))

    # 5. Refresh Cargo.lock cleanly
    cargo check --manifest-path src-tauri/Cargo.toml --quiet
    if ($LASTEXITCODE -ne 0) {
        throw "cargo check failed after version bump."
    }

    if ($DryRun) {
        Write-Host "DryRun complete. Inspect git diff; no commit/tag/push performed." -ForegroundColor Yellow
        git status --short
        return
    }

    git add package.json src-tauri/tauri.conf.json src-tauri/Cargo.toml src-tauri/Cargo.lock
    if (Test-Path -LiteralPath $pkgLockPath) {
        git add package-lock.json
    }

    git commit -m "chore(release): bump version to $tag"
    if ($LASTEXITCODE -ne 0) { throw "git commit failed." }

    git tag -a $tag -m "SWorkshop Downloader $tag"
    if ($LASTEXITCODE -ne 0) { throw "git tag failed." }

    git push origin main
    if ($LASTEXITCODE -ne 0) { throw "git push origin main failed." }

    git push origin $tag
    if ($LASTEXITCODE -ne 0) { throw "git push origin $tag failed." }

    Write-Host ""
    Write-Host "Release $tag pushed! GitHub Actions is now building & signing the update." -ForegroundColor Green
    Write-Host "Track progress: https://github.com/ZerosSyrex/SWorkshop-Downloader/actions"
}
finally {
    Pop-Location
}
