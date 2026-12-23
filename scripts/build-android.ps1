param([ValidateSet("debug","personal-release")][string]$Mode)
$ErrorActionPreference = "Stop"
$ProgressPreference = "SilentlyContinue"
$Root = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
$AndroidDir = Join-Path $Root "android"
$RustDir = Join-Path $Root "android-rust"
$NdkVersion = "30.0.16248370"
$BuildToolsVersion = "36.0.0"
$GradleVersion = "8.13"
$CargoNdkVersion = "4.1.2"
$CmdlineToolsRevision = "15859902"
$SdkToolsUrl = "https://dl.google.com/android/repository/commandlinetools-win-15859902_latest.zip"
$SdkToolsSha = "90ae805d20434428bffcb699c290860f19bb5f66a67e6b330067e3de801fb04a"

function Fail([string]$Message) { throw "[MetaClean] $Message" }
function Info([string]$Message) { Write-Host ""; Write-Host "[MetaClean] $Message" }
function Run-Checked([string]$Program,[string[]]$Arguments) {
    & $Program @Arguments
    if ($LASTEXITCODE -ne 0) { Fail "$Program failed with exit code $LASTEXITCODE" }
}
function Read-Secret([string]$Prompt) {
    $Secure = Read-Host -Prompt $Prompt -AsSecureString
    $Ptr = [Runtime.InteropServices.Marshal]::SecureStringToBSTR($Secure)
    try { [Runtime.InteropServices.Marshal]::PtrToStringBSTR($Ptr) }
    finally { [Runtime.InteropServices.Marshal]::ZeroFreeBSTR($Ptr) }
}
function Refresh-Path {
    $machine = [Environment]::GetEnvironmentVariable("Path","Machine")
    $user = [Environment]::GetEnvironmentVariable("Path","User")
    $env:Path = "$machine;$user;$env:Path"
}
function Ensure-Jdk {
    $valid = $false
    if (Get-Command java -ErrorAction SilentlyContinue) {
        $v = (& java -version 2>&1 | Out-String)
        if ($v -match 'version "([0-9]+)' -and [int]$Matches[1] -ge 17 -and (Get-Command keytool -ErrorAction SilentlyContinue)) { $valid=$true }
    }
    if ($valid) { return }
    Info "Installing Temurin JDK 17. Windows will request administrator approval."
    $msi = Join-Path $env:TEMP "metaclean-temurin17.msi"
    Invoke-WebRequest -UseBasicParsing -Uri "https://api.adoptium.net/v3/installer/latest/17/ga/windows/x64/jdk/hotspot/normal/eclipse?project=jdk" -OutFile $msi
    $p = Start-Process msiexec.exe -Verb RunAs -Wait -PassThru -ArgumentList @("/i",$msi,"/qn","/norestart","ADDLOCAL=FeatureMain,FeatureEnvironment,FeatureJarFileRunWith,FeatureJavaHome")
    if ($p.ExitCode -notin @(0,3010)) { Fail "JDK installer exited with code $($p.ExitCode)." }
    Remove-Item $msi -Force -ErrorAction SilentlyContinue
    Refresh-Path
    $jdk = Get-ChildItem "$env:ProgramFiles\Eclipse Adoptium" -Directory -Filter "jdk-17*" -ErrorAction SilentlyContinue | Sort-Object Name -Descending | Select-Object -First 1
    if ($jdk) { $env:JAVA_HOME=$jdk.FullName; $env:Path="$($jdk.FullName)\bin;$env:Path" }
    if (-not (Get-Command java -ErrorAction SilentlyContinue) -or -not (Get-Command keytool -ErrorAction SilentlyContinue)) { Fail "Temurin JDK installed but java/keytool were not found. Restart PowerShell and rerun." }
}
function Ensure-Rust {
    Refresh-Path
    if (-not (Get-Command rustup -ErrorAction SilentlyContinue)) {
        Info "Installing Rustup stable for the current user."
        $installer = Join-Path $env:TEMP "metaclean-rustup-init.exe"
        Invoke-WebRequest -UseBasicParsing -Uri "https://static.rust-lang.org/rustup/dist/x86_64-pc-windows-msvc/rustup-init.exe" -OutFile $installer
        Run-Checked $installer @("-y","--profile","minimal","--default-toolchain","stable","--default-host","x86_64-pc-windows-msvc")
        Remove-Item $installer -Force -ErrorAction SilentlyContinue
        $env:Path="$env:USERPROFILE\.cargo\bin;$env:Path"
    }
    Refresh-Path
    if (-not (Get-Command rustup -ErrorAction SilentlyContinue)) { Fail "Rustup installation did not complete." }
    Run-Checked rustup @("toolchain","install","stable","--profile","minimal")
    Run-Checked rustup @("default","stable-x86_64-pc-windows-msvc")
}
function Ensure-AndroidSdk {
    $script:SdkRoot = $env:ANDROID_SDK_ROOT
    if (-not $script:SdkRoot) { $script:SdkRoot=$env:ANDROID_HOME }
    if (-not $script:SdkRoot) { $script:SdkRoot=Join-Path $env:LOCALAPPDATA "Android\Sdk" }
    $script:SdkManager = Join-Path $script:SdkRoot "cmdline-tools\latest\bin\sdkmanager.bat"
    if (-not (Test-Path $script:SdkManager)) {
        Info "Installing official Android SDK command-line tools. Android Studio is not required."
        $tmp = Join-Path $env:TEMP "metaclean-sdktools"
        $zip = "$tmp.zip"
        if (Test-Path $tmp) { Remove-Item $tmp -Recurse -Force }
        New-Item -ItemType Directory -Force -Path $tmp,(Join-Path $script:SdkRoot "cmdline-tools") | Out-Null
        Invoke-WebRequest -UseBasicParsing -Uri $SdkToolsUrl -OutFile $zip
        $actual=(Get-FileHash -LiteralPath $zip -Algorithm SHA256).Hash.ToLowerInvariant()
        if ($actual -ne $SdkToolsSha) { Fail "Android SDK command-line tools checksum mismatch." }
        Expand-Archive -LiteralPath $zip -DestinationPath $tmp -Force
        $latest=Join-Path $script:SdkRoot "cmdline-tools\latest"
        if (Test-Path $latest) { Remove-Item $latest -Recurse -Force }
        New-Item -ItemType Directory -Force -Path $latest | Out-Null
        Copy-Item (Join-Path $tmp "cmdline-tools\*") $latest -Recurse -Force
        Remove-Item $zip,$tmp -Recurse -Force -ErrorAction SilentlyContinue
        $script:SdkManager=Join-Path $latest "bin\sdkmanager.bat"
    }
    if (-not (Test-Path $script:SdkManager)) { Fail "Could not install Android SDK command-line tools." }
    $script:SdkRoot=(New-Item -ItemType Directory -Force -Path $script:SdkRoot).FullName
    $env:ANDROID_HOME=$script:SdkRoot
    $env:ANDROID_SDK_ROOT=$script:SdkRoot
    $env:Path="$(Join-Path $script:SdkRoot 'platform-tools');$(Join-Path $script:SdkRoot 'cmdline-tools\latest\bin');$env:Path"
}
function Ensure-Gradle {
    $cache=Join-Path $env:LOCALAPPDATA "MetaClean\build-tools"
    $script:GradleExe=Join-Path $cache "gradle-$GradleVersion\bin\gradle.bat"
    if (Test-Path $script:GradleExe) { return }
    Info "Installing pinned Gradle $GradleVersion."
    New-Item -ItemType Directory -Force -Path $cache | Out-Null
    $zip=Join-Path $cache "gradle-$GradleVersion-bin.zip"
    Invoke-WebRequest -UseBasicParsing -Uri "https://services.gradle.org/distributions/gradle-$GradleVersion-bin.zip" -OutFile $zip
    $sidecar=(Invoke-WebRequest -UseBasicParsing -Uri "https://services.gradle.org/distributions/gradle-$GradleVersion-bin.zip.sha256").Content.Trim()
    $expected=($sidecar -split "\s+")[0].ToLowerInvariant()
    $actual=(Get-FileHash -LiteralPath $zip -Algorithm SHA256).Hash.ToLowerInvariant()
    if ($actual -ne $expected) { Fail "Gradle checksum verification failed." }
    Expand-Archive -LiteralPath $zip -DestinationPath $cache -Force
    Remove-Item $zip -Force
    if (-not (Test-Path $script:GradleExe)) { Fail "Gradle installation failed." }
}

if (-not $Mode) {
    Write-Host "Android build mode:"
    Write-Host "  1) Debug APK (local key; recommended)"
    Write-Host "  2) Personal release APK (your keystore)"
    $choice=Read-Host "Choose [1/2, default 1]"
    if ($choice -eq "2") { $Mode="personal-release" } else { $Mode="debug" }
}
if ($Mode -notin @("debug","personal-release")) { Fail "Use -Mode debug or -Mode personal-release." }
if ($env:PROCESSOR_ARCHITECTURE -notmatch "AMD64|ARM64") { Fail "A 64-bit Windows build host is required." }

Ensure-Jdk
Ensure-Rust
& (Join-Path $Root "scripts\fetch-vision-model.ps1")
Ensure-AndroidSdk
Ensure-Gradle

Info "Accept Android SDK licence prompts, then install the pinned SDK/NDK components."
Run-Checked $script:SdkManager @("--sdk_root=$script:SdkRoot","--licenses")
Run-Checked $script:SdkManager @("--sdk_root=$script:SdkRoot","--install","platform-tools","platforms;android-36","build-tools;36.0.0","ndk;30.0.16248370")
$env:ANDROID_NDK_HOME=Join-Path $script:SdkRoot "ndk\$NdkVersion"
$env:ANDROID_NDK_ROOT=$env:ANDROID_NDK_HOME
if (-not (Test-Path $env:ANDROID_NDK_HOME)) { Fail "Android NDK was not installed." }

Info "Installing Rust Android targets and cargo-ndk."
Run-Checked rustup @("target","add","aarch64-linux-android","armv7-linux-androideabi","x86_64-linux-android")
try { cargo ndk --help *> $null; $cargoNdkOk=($LASTEXITCODE -eq 0) } catch { $cargoNdkOk=$false }
if (-not $cargoNdkOk) { Run-Checked cargo @("install","cargo-ndk","--version",$CargoNdkVersion,"--locked") }

Info "Compiling Rust libraries for arm64-v8a, armeabi-v7a and x86_64."
Push-Location $RustDir
try { Run-Checked cargo @("ndk","--platform","26","-t","arm64-v8a","-t","armeabi-v7a","-t","x86_64","-o",(Join-Path $AndroidDir "app\src\main\jniLibs"),"build","--release","--features","lan,visual-ai") }
finally { Pop-Location }
foreach ($abi in @("arm64-v8a","armeabi-v7a","x86_64")) {
    if (-not (Test-Path (Join-Path $AndroidDir "app\src\main\jniLibs\$abi\libmetaclean_android.so"))) { Fail "Missing Rust library for $abi." }
}

if ($Mode -eq "debug") {
    Info "Building locally signed debug APK."
    Run-Checked $script:GradleExe @("--no-daemon","-p",$AndroidDir,":app:assembleDebug")
    $apk=Join-Path $AndroidDir "app\build\outputs\apk\debug\app-debug.apk"
} else {
    Write-Host ""
    Write-Host "Personal signing stays on this computer. Do not upload your keystore or passwords."
    $kind=Read-Host "Generate a new personal keystore [G] or use existing [E]? (G/e)"
    if (-not $kind) { $kind="G" }
    if ($kind -match "^[Gg]$") {
        $defaultKey=Join-Path $env:USERPROFILE ".metaclean\keys\metaclean-personal.jks"
        $keyPath=Read-Host "Keystore path [$defaultKey]"
        if (-not $keyPath) { $keyPath=$defaultKey }
        New-Item -ItemType Directory -Force -Path (Split-Path -Parent $keyPath) | Out-Null
        if (Test-Path $keyPath) { Fail "Keystore already exists; choose E to reuse it." }
        $alias=Read-Host "Key alias [metaclean-personal]"
        if (-not $alias) { $alias="metaclean-personal" }
        Run-Checked keytool @("-genkeypair","-v","-keystore",$keyPath,"-storetype","JKS","-keyalg","RSA","-keysize","4096","-validity","10000","-alias",$alias,"-dname","CN=MetaClean Personal Build, O=Local User")
    } elseif ($kind -match "^[Ee]$") {
        $keyPath=Read-Host "Existing keystore path"; $alias=Read-Host "Key alias"
        if (-not (Test-Path $keyPath)) { Fail "Keystore file not found." }
    } else { Fail "Choose G or E." }
    $env:METACLEAN_KEYSTORE_PATH=(Resolve-Path $keyPath).Path
    $env:METACLEAN_KEY_ALIAS=$alias
    $env:METACLEAN_KEYSTORE_PASSWORD=Read-Secret "Keystore password (hidden)"
    $env:METACLEAN_KEY_PASSWORD=Read-Secret "Key password (hidden)"
    if (-not $env:METACLEAN_KEYSTORE_PASSWORD -or -not $env:METACLEAN_KEY_PASSWORD) { Fail "Passwords cannot be empty." }
    try { Info "Building personal release APK."; Run-Checked $script:GradleExe @("--no-daemon","-p",$AndroidDir,":app:assembleRelease") }
    finally { Remove-Item Env:METACLEAN_KEYSTORE_PASSWORD,Env:METACLEAN_KEY_PASSWORD -ErrorAction SilentlyContinue }
    $apk=Join-Path $AndroidDir "app\build\outputs\apk\release\app-release.apk"
    if (-not (Test-Path $apk)) { $apk=Join-Path $AndroidDir "app\build\outputs\apk\release\app-release-unsigned.apk" }
}
if (-not (Test-Path $apk)) { Fail "Gradle did not create expected APK: $apk" }
$signer=Join-Path $script:SdkRoot "build-tools\$BuildToolsVersion\apksigner.bat"
if (-not (Test-Path $signer)) { Fail "Android apksigner is missing." }
Run-Checked $signer @("verify","--verbose",$apk)
$hash=(Get-FileHash -LiteralPath $apk -Algorithm SHA256).Hash.ToLowerInvariant()
"$hash *$(Split-Path -Leaf $apk)" | Set-Content -LiteralPath "$apk.sha256" -Encoding ascii -NoNewline
Write-Host ""
Write-Host "[MetaClean] Build complete."
Write-Host "APK: $apk"
Write-Host "SHA-256: $apk.sha256"
if ($Mode -eq "personal-release") { Write-Host "Keep your personal keystore safe to install future updates." }
else { Write-Host "Each computer has its own debug key; CI APKs may require a clean reinstall." }
