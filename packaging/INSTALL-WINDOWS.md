# MetaClean for Windows

The ZIP contains `MetaClean.exe`, the native Rust desktop application. It does not install Python, Go, Flask or a browser dashboard.

## Per-user installation

Open PowerShell in the extracted folder and run:

```powershell
powershell -ExecutionPolicy Bypass -File .\install-windows.ps1
```

The installer copies the executable to `%LOCALAPPDATA%\Programs\MetaClean` and creates a Start Menu shortcut for the current Windows user. Administrator rights are not required.

You can also run `MetaClean.exe` directly from the extracted folder.

## Uninstall

Run `uninstall-windows.ps1` from the extracted folder. It removes the application files and shortcut only; saved profiles, media and backup files are not removed.
