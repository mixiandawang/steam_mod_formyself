param(
    [string]$SourceExe = "",
    [string]$OutDir = "",
    [switch]$SkipPortableFlag
)

$ErrorActionPreference = "Stop"

$RepoRoot = Split-Path -Parent $PSScriptRoot
if ([string]::IsNullOrWhiteSpace($SourceExe)) {
    $SourceExe = Join-Path $RepoRoot "src-tauri\target\release\sworkshop-downloader.exe"
}
if ([string]::IsNullOrWhiteSpace($OutDir)) {
    $OutDir = Join-Path $RepoRoot "dist-portable"
}

if (-not (Test-Path -LiteralPath $SourceExe)) {
    throw "Release binary not found at '$SourceExe'. Run 'npm.cmd run tauri build' first."
}

New-Item -ItemType Directory -Path $OutDir -Force | Out-Null

$DestExe = Join-Path $OutDir "sworkshop-downloader.exe"
Copy-Item -LiteralPath $SourceExe -Destination $DestExe -Force

$FlagPath = Join-Path $OutDir "portable.flag"
if (-not $SkipPortableFlag) {
    Set-Content -LiteralPath $FlagPath -Value "portable=1`r`n# Delete this file to store app data in %APPDATA%\SWorkshopDownloader instead of .\data" -Encoding UTF8
}

if (-not (Test-Path -LiteralPath $DestExe)) {
    throw "Verification failed: '$DestExe' was not created."
}

if (-not $SkipPortableFlag -and -not (Test-Path -LiteralPath $FlagPath)) {
    throw "Verification failed: '$FlagPath' was not created."
}

$ExeInfo = Get-Item -LiteralPath $DestExe
Write-Output "Portable package ready at: $OutDir"
Write-Output "  Binary : $DestExe ($($ExeInfo.Length) bytes)"
if (-not $SkipPortableFlag) {
    Write-Output "  Flag   : $FlagPath"
} else {
    Write-Output "  Flag   : skipped (-SkipPortableFlag)"
}
