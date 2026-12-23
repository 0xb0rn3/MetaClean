param([switch]$SkipTests)
$ErrorActionPreference = "Stop"
$ProgressPreference = "SilentlyContinue"
$Root = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
$RustDir = Join-Path $Root "android-rust"
$OutDir = Join-Path $Root "dist"
$VsBootstrap = Join-Path $env:TEMP "metaclean-vs-buildtools.exe"

function Fail([string]$Message) { throw "[MetaClean] $Message" }
function Info([string]$Message) { Write-Host ""; Write-Host "[MetaClean] $Message" }
function Run-Checked([string]$Program,[string[]]$Arguments) {
    & $Program @Arguments
    if ($LASTEXITCODE -ne 0) { Fail "$Program failed with exit code $LASTEXITCODE" }
}
function Refresh-Path {
    $machine = [Environment]::GetEnvironmentVariable("Path","Machine")
    $user = [Environment]::GetEnvironmentVariable("Path","User")
    $env:Path = "$machine;$user;$env:Path"
}
function Ensure-Rust {
    Refresh-Path
    if (-not (Get-Command rustup -ErrorAction SilentlyContinue)) {
        Info "Installing Rustup stable for the current user."
        $installer = Join-Path $env:TEMP "metaclean-rustup-init.exe"
        Invoke-WebRequest -UseBasicParsing -Uri "https://static.rust-lang.org/rustup/dist/x86_64-pc-windows-msvc/rustup-init.exe" -OutFile $installer
        Run-Checked $installer @("-y","--profile","minimal","--default-toolchain","stable","--default-host","x86_64-pc-windows-msvc")
        Remove-Item $installer -Force -ErrorAction SilentlyContinue
    }
    Refresh-Path
    if (-not (Get-Command rustup -ErrorAction SilentlyContinue)) { Fail "Rustup installation did not complete." }
    Run-Checked rustup @("toolchain","install","stable","--profile","minimal")
    Run-Checked rustup @("default","stable-x86_64-pc-windows-msvc")
    Run-Checked rustup @("target","add","x86_64-pc-windows-msvc")
    Run-Checked rustup @("component","add","rustfmt")
}
function Find-VsDevCmd {
    $programFilesX86=[Environment]::GetEnvironmentVariable("ProgramFiles(x86)")
    $vswhere=Join-Path $programFilesX86 "Microsoft Visual Studio\Installer\vswhere.exe"
    if (-not (Test-Path $vswhere)) { return $null }
    $install=(& $vswhere -latest -products "*" -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath 2>$null | Select-Object -First 1)
    if ($install) {
        $dev=Join-Path $install "Common7\Tools\VsDevCmd.bat"
        if (Test-Path $dev) { return $dev }
    }
    return $null
}
function Ensure-Msvc {
    $dev=Find-VsDevCmd
    if ($dev) { return $dev }
    Info "Installing Visual Studio 2022 Build Tools (C++ workload and Windows SDK). Windows will request administrator approval."
    Invoke-WebRequest -UseBasicParsing -Uri "https://aka.ms/vs/17/release/vs_BuildTools.exe" -OutFile $VsBootstrap
    $arguments=@("--quiet","--wait","--norestart","--nocache","--add","Microsoft.VisualStudio.Workload.VCTools","--includeRecommended")
    $p=Start-Process -FilePath $VsBootstrap -Verb RunAs -Wait -PassThru -ArgumentList $arguments
    if ($p.ExitCode -notin @(0,3010)) { Fail "Visual Studio Build Tools installer exited with code $($p.ExitCode)." }
    Remove-Item $VsBootstrap -Force -ErrorAction SilentlyContinue
    $dev=Find-VsDevCmd
    if (-not $dev) { Fail "MSVC Build Tools installed but VsDevCmd was not found. Restart Windows if requested, then rerun." }
    return $dev
}
if ($env:PROCESSOR_ARCHITECTURE -ne "AMD64") { Fail "The public Windows desktop target is x86-64; run on 64-bit Windows." }

Ensure-Rust
& (Join-Path $Root "scripts\fetch-vision-model.ps1")
$VsDevCmd=Ensure-Msvc
if (-not $SkipTests) {
    Info "Checking formatting and running Rust tests."
    $cmd='call "'+$VsDevCmd+'" -arch=amd64 -host_arch=amd64 && cd /d "'+$RustDir+'" && cargo fmt --all -- --check && cargo test --features desktop,visual-ai'
    & cmd.exe /d /s /c $cmd
    if ($LASTEXITCODE -ne 0) { Fail "Rust format/test validation failed." }
}
Info "Building the native Windows executable."
$cmd='call "'+$VsDevCmd+'" -arch=amd64 -host_arch=amd64 && cd /d "'+$RustDir+'" && cargo build --release --features desktop,visual-ai --bin metaclean'
& cmd.exe /d /s /c $cmd
if ($LASTEXITCODE -ne 0) { Fail "Windows desktop build failed." }

$source=Join-Path $RustDir "target\release\metaclean.exe"
if (-not (Test-Path $source)) { Fail "Windows executable was not created." }
New-Item -ItemType Directory -Force -Path $OutDir | Out-Null
$bundle=Join-Path $OutDir "MetaClean-windows-x86_64"
if (Test-Path $bundle) { Remove-Item $bundle -Recurse -Force }
New-Item -ItemType Directory -Force -Path $bundle | Out-Null
Copy-Item $source (Join-Path $bundle "MetaClean.exe")
Copy-Item (Join-Path $Root "packaging\INSTALL-WINDOWS.md") $bundle
Copy-Item (Join-Path $Root "packaging\install-windows.ps1") $bundle
Copy-Item (Join-Path $Root "packaging\uninstall-windows.ps1") $bundle
Copy-Item (Join-Path $Root "LICENSE") $bundle
Copy-Item (Join-Path $Root "NOTICE") $bundle

$exe=Join-Path $OutDir "MetaClean-windows-x86_64.exe"
Copy-Item $source $exe -Force
$exeHash=(Get-FileHash -LiteralPath $exe -Algorithm SHA256).Hash.ToLowerInvariant()
"$exeHash  MetaClean-windows-x86_64.exe" | Set-Content -LiteralPath "$exe.sha256" -Encoding ascii
$zip=Join-Path $OutDir "MetaClean-windows-x86_64.zip"
Compress-Archive -Path (Join-Path $bundle "*") -DestinationPath $zip -Force
$zipHash=(Get-FileHash -LiteralPath $zip -Algorithm SHA256).Hash.ToLowerInvariant()
"$zipHash  MetaClean-windows-x86_64.zip" | Set-Content -LiteralPath "$zip.sha256" -Encoding ascii
Info ("Build complete. Outputs are in " + $OutDir)
Write-Host $exe
Write-Host $zip
Write-Host "$exe.sha256"
Write-Host "$zip.sha256"
