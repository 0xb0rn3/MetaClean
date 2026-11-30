# MetaClean Windows upstream updater
# Downloads the complete current main-branch archive; it does not depend on
# individual raw.githubusercontent.com files remaining at the same paths.
$ErrorActionPreference = "Stop"
$RepoZip = "https://github.com/0xb0rn3/MetaClean/archive/refs/heads/main.zip"
$TempDir = Join-Path $env:TEMP ("MetaClean-Update-" + [guid]::NewGuid().ToString("N"))
try {
    New-Item -ItemType Directory -Force -Path $TempDir | Out-Null
    $ZipPath = Join-Path $TempDir "MetaClean-main.zip"
    Invoke-WebRequest -Uri $RepoZip -OutFile $ZipPath -UseBasicParsing
    Expand-Archive -Path $ZipPath -DestinationPath $TempDir -Force
    $LatestInstaller = Join-Path $TempDir "MetaClean-main\install.ps1"
    $LatestApp = Join-Path $TempDir "MetaClean-main\metaclean\app.py"
    if (-not (Test-Path $LatestInstaller) -or -not (Test-Path $LatestApp)) {
        throw "The latest upstream archive is incomplete; the existing installation was not changed."
    }
    & powershell.exe -NoProfile -ExecutionPolicy Bypass -File $LatestInstaller
    if ($LASTEXITCODE -ne 0) { throw "The latest upstream installer failed with exit code $LASTEXITCODE." }
}
finally {
    if (Test-Path $TempDir) { Remove-Item -Recurse -Force $TempDir -ErrorAction SilentlyContinue }
}
