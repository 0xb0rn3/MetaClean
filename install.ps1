# MetaClean Windows bootstrapper
# Usage:
# irm https://raw.githubusercontent.com/0xb0rn3/MetaClean/main/install.ps1 | iex

$ErrorActionPreference = "Stop"
$RepoZip = "https://github.com/0xb0rn3/MetaClean/archive/refs/heads/main.zip"
$InstallDir = Join-Path $env:LOCALAPPDATA "MetaClean"
$BinDir = Join-Path $HOME "bin"
$TempDir = Join-Path $env:TEMP ("MetaClean-Setup-" + [guid]::NewGuid().ToString("N"))
$Packages = @(
    "Python.Python.3.12",
    "Gyan.FFmpeg",
    "OliverBetz.ExifTool",
    "QPDF.QPDF",
    "GoLang.Go"
)

function Write-Step([string]$Message) {
    Write-Host ([Environment]::NewLine + "[MetaClean] " + $Message) -ForegroundColor Cyan
}
function Refresh-Path {
    $MachinePath = [Environment]::GetEnvironmentVariable("Path", "Machine")
    $UserPath = [Environment]::GetEnvironmentVariable("Path", "User")
    $env:Path = "$MachinePath;$UserPath"
}

try {
    Write-Step "Checking Windows Package Manager"
    if (-not (Get-Command winget -ErrorAction SilentlyContinue)) {
        throw "winget is required. Install Microsoft's App Installer from the Microsoft Store, then rerun this command."
    }

    Write-Step "Installing Python, FFmpeg/ffprobe, ExifTool, qpdf and Go"
    foreach ($Package in $Packages) {
        Write-Host "Installing $Package ..."
        & winget install --exact --id $Package --silent --accept-package-agreements --accept-source-agreements --disable-interactivity
        if ($LASTEXITCODE -ne 0) {
            Write-Warning "winget returned exit code $LASTEXITCODE for $Package. The tool may already be installed; it will be checked below."
        }
    }
    Refresh-Path

    $Py = Get-Command py -ErrorAction SilentlyContinue
    if ($Py) {
        & py -3.12 --version
        if ($LASTEXITCODE -ne 0) { throw "Python 3.12 was not found after installation." }
    } else {
        $Python = Get-Command python -ErrorAction SilentlyContinue
        if (-not $Python) { throw "Python was not found. Rerun the installer after Python setup completes." }
    }

    Write-Step "Downloading MetaClean"
    New-Item -ItemType Directory -Force -Path $TempDir | Out-Null
    $ZipPath = Join-Path $TempDir "MetaClean-main.zip"
    Invoke-WebRequest -Uri $RepoZip -OutFile $ZipPath -UseBasicParsing
    Expand-Archive -Path $ZipPath -DestinationPath $TempDir -Force
    $SourceDir = Join-Path $TempDir "MetaClean-main\metaclean"
    if (-not (Test-Path (Join-Path $SourceDir "app.py"))) {
        throw "The downloaded repository did not contain metaclean/app.py."
    }

    Write-Step "Installing the application and Python environment"
    if (Test-Path $InstallDir) { Remove-Item -Recurse -Force $InstallDir }
    New-Item -ItemType Directory -Force -Path $InstallDir, (Join-Path $HOME "MetaClean\Files"), $BinDir | Out-Null
    Copy-Item -Path (Join-Path $SourceDir "*") -Destination $InstallDir -Recurse -Force

    Write-Step "Building the required native Go engine"
    $Go = Get-Command go -ErrorAction SilentlyContinue
    if (-not $Go) { throw "The Go compiler is required. Install GoLang.Go, open a new PowerShell window, and rerun the installer." }
    $NativeDir = Join-Path $InstallDir "bin"
    New-Item -ItemType Directory -Force -Path $NativeDir | Out-Null
    $NativeExe = Join-Path $NativeDir "metaclean-fast.exe"
    $env:CGO_ENABLED = "0"
    & go build -trimpath -ldflags "-s -w" -o $NativeExe (Join-Path $InstallDir "native\fastscan.go")
    $GoBuildExit = $LASTEXITCODE
    Remove-Item Env:CGO_ENABLED -ErrorAction SilentlyContinue
    if ($GoBuildExit -ne 0 -or -not (Test-Path $NativeExe)) {
        throw "The native Go engine failed to build. MetaClean will not install without it."
    }
    & $NativeExe --version | Out-Null
    if ($LASTEXITCODE -ne 0) { throw "The native Go engine failed its startup check." }
    Write-Host "  Required native Go engine built and verified." -ForegroundColor Green

    $VenvPython = Join-Path $InstallDir ".venv\Scripts\python.exe"
    if ($Py) {
        & py -3.12 -m venv (Join-Path $InstallDir ".venv")
    } else {
        & python -m venv (Join-Path $InstallDir ".venv")
    }
    if ($LASTEXITCODE -ne 0 -or -not (Test-Path $VenvPython)) {
        throw "Could not create MetaClean's Python virtual environment."
    }
    & $VenvPython -m pip install --upgrade pip
    if ($LASTEXITCODE -ne 0) { throw "Could not upgrade pip." }
    & $VenvPython -m pip install -r (Join-Path $InstallDir "requirements.txt")
    if ($LASTEXITCODE -ne 0) { throw "Could not install MetaClean's Python dependencies." }

    Write-Step "Creating the metaclean command"
    $Launcher = Join-Path $BinDir "metaclean.cmd"
    $NewLine = [Environment]::NewLine
    $Quote = [char]34
    $AppFile = Join-Path $InstallDir "app.py"
    $LauncherText = "@echo off" + $NewLine + "cd /d " + $Quote + $InstallDir + $Quote + $NewLine + $Quote + $VenvPython + $Quote + " " + $Quote + $AppFile + $Quote + " %*" + $NewLine
    Set-Content -Path $Launcher -Value $LauncherText -Encoding ASCII

    # Keep a self-contained updater in the installed bin directory. It downloads
    # the complete upstream ZIP, so it still works if individual raw files move.
    $UpdaterSource = Join-Path $TempDir "MetaClean-main\\update.ps1"
    $UpdaterPs1 = Join-Path $BinDir "metaclean-update.ps1"
    if (Test-Path $UpdaterSource) {
        Copy-Item -Path $UpdaterSource -Destination $UpdaterPs1 -Force
    } elseif (-not (Test-Path $UpdaterPs1)) {
        throw "The repository archive has no update.ps1 and no previously installed updater exists."
    }
    $UpdaterCmd = Join-Path $BinDir "metaclean-update.cmd"
    $UpdaterText = "@echo off" + $NewLine + "powershell.exe -NoProfile -ExecutionPolicy Bypass -File " + $Quote + $UpdaterPs1 + $Quote + " %*" + $NewLine
    Set-Content -Path $UpdaterCmd -Value $UpdaterText -Encoding ASCII
    Copy-Item -Path $UpdaterCmd -Destination (Join-Path $BinDir "metaclean-setup.cmd") -Force

    $UserPath = [Environment]::GetEnvironmentVariable("Path", "User")
    $PathParts = @()
    if ($UserPath) { $PathParts = $UserPath -split ";" }
    if ($PathParts -notcontains $BinDir) {
        $NewUserPath = (@($PathParts | Where-Object { $_ }) + $BinDir) -join ";"
        [Environment]::SetEnvironmentVariable("Path", $NewUserPath, "User")
    }
    if (($env:Path -split ";") -notcontains $BinDir) { $env:Path = "$env:Path;$BinDir" }

    Write-Step "Verifying all required native tools"
    foreach ($Tool in @("exiftool", "ffmpeg", "ffprobe", "qpdf", "go")) {
        if (-not (Get-Command $Tool -ErrorAction SilentlyContinue)) {
            throw "Required tool $Tool is unavailable after installation. Check winget output and PATH, then rerun install.ps1."
        }
        Write-Host "  $Tool : available" -ForegroundColor Green
    }
    & $VenvPython -c "import flask, werkzeug, waitress"
    if ($LASTEXITCODE -ne 0) { throw "The Python web dependencies failed their import check." }

    Write-Host ([Environment]::NewLine + "MetaClean is installed.") -ForegroundColor Green
    Write-Host "Open a NEW PowerShell window, then run: metaclean" -ForegroundColor Green
    Write-Host "Dashboard: http://127.0.0.1:5000"
    Write-Host "Default file root: $HOME\MetaClean\Files"
    Write-Host "For shared-network processing, open Cleaning options > Host for devices on your local network."
}
finally {
    if (Test-Path $TempDir) { Remove-Item -Recurse -Force $TempDir -ErrorAction SilentlyContinue }
}
