# MetaClean for Linux

The portable archive contains the native Rust desktop application. It does not install Python, Go, Flask or a browser dashboard.

## Install for the current user

Extract the archive, open the extracted folder in a terminal and run:

```sh
sh install-linux.sh
```

The installer copies the binary to `~/.local/bin`, installs a desktop launcher under `~/.local/share/applications`, and installs the application icon. No administrator access is required.

If `~/.local/bin` is not already on your PATH, add it to your shell environment or launch MetaClean from the installed path.

## Distribution packages

For Debian, Ubuntu and compatible distributions, install the matching architecture `.deb` package from the official GitHub Release:

```sh
sudo apt install ./MetaClean-linux-x86_64.deb
```

For Fedora, RHEL and compatible distributions, install the matching architecture `.rpm` package:

```sh
sudo dnf install ./MetaClean-linux-x86_64.rpm
```

For ARM64 systems, use the corresponding `aarch64` package filename. The portable `.tar.xz` archive remains available for distributions that do not use DEB or RPM package management. Only install packages attached to a tagged official release and verify their accompanying SHA-256 checksum.

## Runtime requirements

MetaClean is a native Linux GUI application built with Slint and Winit. Your distribution must provide either X11 or Wayland plus the corresponding system runtime libraries (including XKB common). A desktop session and a working file portal are recommended for folder selection.

The archive is built for the GNU/Linux x86-64 or AArch64 ABI and is not a static musl binary. It is designed for mainstream glibc distributions; very old distributions may not provide the required glibc and GUI runtime versions.

## Uninstall

Run:

```sh
sh uninstall-linux.sh
```

Your original media, cleaned exports, backups and saved identity profiles are not removed by the uninstaller.
