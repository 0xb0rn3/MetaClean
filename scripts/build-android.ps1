param([ValidateSet("debug", "personal-release")][string]$Mode)
$ErrorActionPreference = "Stop"
$Root = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
$AndroidDir = Join-Path $Root "android"
$RustDir = Join-Path $Root "android-rust"
$NdkVersion = "30.0.16248370"
$BuildToolsVersion = "36.0.0"
$GradleVersion = "8.13"
$CargoNdkVersion = "4.1.2"

function Fail([string]$Message) { throw $Message }
function Run-Checked([string]$Program, [string[]]$Arguments) {
    & $Program @Arguments
    if ($LASTEXITCODE -ne 0) { Fail "$Program failed with exit code $LASTEXITCODE" }
}
function Read-Secret([string]$Prompt) {
    $Secure = Read-Host -Prompt $Prompt -AsSecureString
    $Ptr = [Runtime.InteropServices.Marshal]::SecureStringToBSTR($Secure)
    try { return [Runtime.InteropServices.Marshal]::PtrToStringBSTR($Ptr) }
    finally { [Runtime.InteropServices.Marshal]::ZeroFreeBSTR($Ptr) }
}

if (-not $Mode) {
    Write-Host "Android build mode:"
    Write-Host "  1) Debug APK (automatically signed with the local Gradle debug key)"
    Write-Host "  2) Personal release APK (uses a keystore stored on this computer)"
    $Choice = Read-Host "Choose [1/2, default 1]"
    if ($Choice -eq "2") { $Mode = "personal-release" } else { $Mode = "debug" }
}
foreach ($Tool in @("rustup", "cargo", "java", "keytool", "curl.exe")) {
    if (-not (Get-Command $Tool -ErrorAction SilentlyContinue)) { Fail "Required tool '$Tool' was not found in PATH." }
}
$JavaOutput = (& java -version 2>&1 | Out-String)
if ($JavaOutput -notmatch 'version "([0-9]+)') { Fail "Could not determine Java version." }
if ([int]$Matches[1] -lt 17) { Fail "JDK 17 or newer is required." }

$SdkRoot = $env:ANDROID_SDK_ROOT
if (-not $SdkRoot) { $SdkRoot = $env:ANDROID_HOME }
if (-not $SdkRoot) { $SdkRoot = Join-Path $env:LOCALAPPDATA "Android\Sdk" }
$SdkManager = Join-Path $SdkRoot "cmdline-tools\latest\bin\sdkmanager.bat"
if (-not (Test-Path $SdkManager)) {
    $SdkManagerCommand = Get-Command sdkmanager.bat -ErrorAction SilentlyContinue
    if ($SdkManagerCommand) { $SdkManager = $SdkManagerCommand.Source }
    else {
        $SdkRoot = Read-Host "Enter Android SDK root directory (install Android SDK Command-line Tools latest first)"
        $SdkManager = Join-Path $SdkRoot "cmdline-tools\latest\bin\sdkmanager.bat"
    }
}
if (-not (Test-Path $SdkManager)) { Fail "sdkmanager.bat not found. Install Android SDK Command-line Tools (latest)." }
$SdkRoot = (Resolve-Path $SdkRoot).Path
$env:ANDROID_HOME = $SdkRoot
$env:ANDROID_SDK_ROOT = $SdkRoot

Write-Host ""
Write-Host "[MetaClean] Accept Android SDK licences in the prompt."
Run-Checked $SdkManager @("--sdk_root=$SdkRoot", "--licenses")
Run-Checked $SdkManager @("--sdk_root=$SdkRoot", "--install", "platform-tools", "platforms;android-36", "build-tools;$BuildToolsVersion", "ndk;$NdkVersion")
$env:ANDROID_NDK_HOME = Join-Path $SdkRoot "ndk\$NdkVersion"
$env:ANDROID_NDK_ROOT = $env:ANDROID_NDK_HOME
if (-not (Test-Path $env:ANDROID_NDK_HOME)) { Fail "Android NDK $NdkVersion was not installed." }

$GradleCache = Join-Path $env:LOCALAPPDATA "MetaClean\build-tools"
$GradleHome = Join-Path $GradleCache "gradle-$GradleVersion"
$GradleExe = Join-Path $GradleHome "bin\gradle.bat"
if (-not (Test-Path $GradleExe)) {
    New-Item -ItemType Directory -Force -Path $GradleCache | Out-Null
    $Zip = Join-Path $GradleCache "gradle-$GradleVersion-bin.zip"
    Write-Host "[MetaClean] Downloading Gradle $GradleVersion..."
    Invoke-WebRequest -Uri "https://services.gradle.org/distributions/gradle-$GradleVersion-bin.zip" -OutFile $Zip
    Expand-Archive -LiteralPath $Zip -DestinationPath $GradleCache -Force
    Remove-Item -LiteralPath $Zip -Force
}
if (-not (Test-Path $GradleExe)) { Fail "Gradle $GradleVersion installation failed." }

Write-Host ""
Write-Host "[MetaClean] Installing Rust Android targets and cargo-ndk $CargoNdkVersion..."
Run-Checked rustup @("target", "add", "aarch64-linux-android", "armv7-linux-androideabi", "x86_64-linux-android")
try { cargo ndk --help *> $null; $CargoNdkExit = $LASTEXITCODE } catch { $CargoNdkExit = 1 }
if ($CargoNdkExit -ne 0) { Run-Checked cargo @("install", "cargo-ndk", "--version", $CargoNdkVersion, "--locked") }

Write-Host ""
Write-Host "[MetaClean] Compiling Rust libraries for arm64-v8a, armeabi-v7a and x86_64..."
Push-Location $RustDir
try {
    Run-Checked cargo @("ndk", "--platform", "26", "-t", "arm64-v8a", "-t", "armeabi-v7a", "-t", "x86_64", "-o", (Join-Path $AndroidDir "app\src\main\jniLibs"), "build", "--release", "--features", "lan")
}
finally { Pop-Location }
foreach ($Abi in @("arm64-v8a", "armeabi-v7a", "x86_64")) {
    $Library = Join-Path $AndroidDir "app\src\main\jniLibs\$Abi\libmetaclean_android.so"
    if (-not (Test-Path $Library)) { Fail "Missing Rust native library for $Abi." }
}

if ($Mode -eq "debug") {
    Write-Host ""
    Write-Host "[MetaClean] Building locally signed debug APK..."
    Run-Checked $GradleExe @("--no-daemon", "-p", $AndroidDir, ":app:assembleDebug")
    $Apk = Join-Path $AndroidDir "app\build\outputs\apk\debug\app-debug.apk"
}
else {
    Write-Host ""
    Write-Host "Personal signing stays on this computer. Do not upload your keystore or passwords to GitHub."
    $Kind = Read-Host "Generate a new personal keystore [G] or use an existing one [E]? (G/e)"
    if (-not $Kind) { $Kind = "G" }
    if ($Kind -match "^[Gg]$") {
        $DefaultKey = Join-Path $env:USERPROFILE ".metaclean\keys\metaclean-personal.jks"
        $KeyPath = Read-Host "Keystore path [$DefaultKey]"
        if (-not $KeyPath) { $KeyPath = $DefaultKey }
        New-Item -ItemType Directory -Force -Path (Split-Path -Parent $KeyPath) | Out-Null
        if (Test-Path $KeyPath) { Fail "Keystore already exists. Choose E to reuse it or select another path." }
        $Alias = Read-Host "Key alias [metaclean-personal]"
        if (-not $Alias) { $Alias = "metaclean-personal" }
        Write-Host "keytool will prompt for and confirm the keystore password and key password."
        Run-Checked keytool @("-genkeypair", "-v", "-keystore", $KeyPath, "-storetype", "JKS", "-keyalg", "RSA", "-keysize", "4096", "-validity", "10000", "-alias", $Alias, "-dname", "CN=MetaClean Personal Build, O=Local User")
    }
    elseif ($Kind -match "^[Ee]$") {
        $KeyPath = Read-Host "Existing keystore path"
        $Alias = Read-Host "Key alias"
        if (-not (Test-Path $KeyPath)) { Fail "Keystore file not found." }
    }
    else { Fail "Choose G or E." }

    $env:METACLEAN_KEYSTORE_PATH = (Resolve-Path $KeyPath).Path
    $env:METACLEAN_KEY_ALIAS = $Alias
    $env:METACLEAN_KEYSTORE_PASSWORD = Read-Secret "Keystore password (hidden)"
    $env:METACLEAN_KEY_PASSWORD = Read-Secret "Key password (hidden)"
    if (-not $env:METACLEAN_KEYSTORE_PASSWORD -or -not $env:METACLEAN_KEY_PASSWORD) { Fail "Passwords cannot be empty." }
    try {
        Write-Host "[MetaClean] Building personal release APK with your local keystore..."
        Run-Checked $GradleExe @("--no-daemon", "-p", $AndroidDir, ":app:assembleRelease")
    }
    finally {
        Remove-Item Env:METACLEAN_KEYSTORE_PASSWORD -ErrorAction SilentlyContinue
        Remove-Item Env:METACLEAN_KEY_PASSWORD -ErrorAction SilentlyContinue
    }
    $Apk = Join-Path $AndroidDir "app\build\outputs\apk\release\app-release.apk"
    if (-not (Test-Path $Apk)) { $Apk = Join-Path $AndroidDir "app\build\outputs\apk\release\app-release-unsigned.apk" }
}

if (-not (Test-Path $Apk)) { Fail "Gradle did not create the expected APK: $Apk" }
$ApkSigner = Join-Path $SdkRoot "build-tools\$BuildToolsVersion\apksigner.bat"
if (-not (Test-Path $ApkSigner)) { $ApkSigner = Join-Path $SdkRoot "build-tools\$BuildToolsVersion\apksigner.exe" }
if (-not (Test-Path $ApkSigner)) { Fail "apksigner was not found." }
Run-Checked $ApkSigner @("verify", "--verbose", $Apk)
$Hash = (Get-FileHash -Algorithm SHA256 -LiteralPath $Apk).Hash.ToLowerInvariant()
"$Hash *$(Split-Path -Leaf $Apk)" | Set-Content -LiteralPath "$Apk.sha256" -Encoding ascii -NoNewline

Write-Host ""
Write-Host "[MetaClean] Build complete."
Write-Host "APK: $Apk"
Write-Host "Checksum: $Apk.sha256"
if ($Mode -eq "personal-release") { Write-Host "Keep your keystore and passwords safe to install future updates over this build." }
else { Write-Host "Signing: local Gradle debug key, automatically managed on this computer." }
