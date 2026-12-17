$ErrorActionPreference = "Stop"
$Here = Split-Path -Parent $MyInvocation.MyCommand.Path
$InstallDir = Join-Path $env:LOCALAPPDATA "Programs\MetaClean"
$StartMenu = Join-Path $env:APPDATA "Microsoft\Windows\Start Menu\Programs"
$ShortcutPath = Join-Path $StartMenu "MetaClean.lnk"
New-Item -ItemType Directory -Force -Path $InstallDir | Out-Null
Copy-Item -LiteralPath (Join-Path $Here "MetaClean.exe") -Destination (Join-Path $InstallDir "MetaClean.exe") -Force
$Shell = New-Object -ComObject WScript.Shell
$Shortcut = $Shell.CreateShortcut($ShortcutPath)
$Shortcut.TargetPath = Join-Path $InstallDir "MetaClean.exe"
$Shortcut.WorkingDirectory = $InstallDir
$Shortcut.Description = "Local media metadata inspection and privacy profiles"
$Shortcut.Save()
Write-Host "MetaClean installed to $InstallDir"
Write-Host "A Start Menu shortcut is available for the current user."
