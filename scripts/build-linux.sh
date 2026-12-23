#!/usr/bin/env bash
# Self-contained native Linux builder: dependencies, Rust, tests, binary,
# portable archive, DEB/RPM packages and checksums.
set -Eeuo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
RUST_DIR="$ROOT/android-rust"
VERSION="$(awk -F '"' '/^version = / {print $2; exit}' "$RUST_DIR/Cargo.toml")"
ARCH="$(uname -m)"
case "$ARCH" in
  x86_64|amd64) PKG_ARCH="x86_64"; DEB_ARCH="amd64"; RPM_ARCH="x86_64" ;;
  aarch64|arm64) PKG_ARCH="aarch64"; DEB_ARCH="arm64"; RPM_ARCH="aarch64" ;;
  *) echo "Unsupported CPU architecture: $ARCH" >&2; exit 2 ;;
esac
die(){ echo "[MetaClean] ERROR: $*" >&2; exit 1; }
info(){ printf '\n[MetaClean] %s\n' "$*"; }
have(){ command -v "$1" >/dev/null 2>&1; }
as_root(){
  if [[ "$EUID" -eq 0 ]]; then "$@"
  elif have sudo; then sudo "$@"
  elif have doas; then doas "$@"
  else die "System dependencies need root privileges. Rerun as root or install sudo/doas."; fi
}
install_dependencies(){
  local pm=""
  for p in apt-get dnf yum pacman zypper apk; do if have "$p"; then pm="$p"; break; fi; done
  [[ -n "$pm" ]] || die "Unsupported package manager. Supported: apt, dnf/yum, pacman, zypper and apk."
  local -a packages=()
  case "$pm" in
    apt-get) packages=(build-essential pkg-config cmake curl ca-certificates git tar xz-utils zip unzip \
      libfontconfig1-dev libx11-dev libx11-xcb-dev libxcb1-dev libxcb-xkb-dev libxcb-randr0-dev \
      libxcb-render0-dev libxcb-shape0-dev libxcb-xfixes0-dev libxcursor-dev libxi-dev \
      libxrandr-dev libxext-dev libxfixes-dev libxinerama-dev libxrender-dev \
      libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev dpkg-dev rpm) ;;
    dnf|yum) packages=(gcc gcc-c++ make pkgconf-pkg-config cmake curl ca-certificates git tar xz zip unzip \
      fontconfig-devel libX11-devel libxcb-devel libxkbcommon-devel libxkbcommon-x11-devel \
      libXcursor-devel libXi-devel libXrandr-devel libXext-devel libXfixes-devel libXinerama-devel \
      libXrender-devel wayland-devel dpkg rpm-build) ;;
    pacman) packages=(base-devel pkgconf cmake curl ca-certificates git tar xz zip unzip \
      fontconfig libx11 libxcb libxkbcommon libxkbcommon-x11 libxcursor libxi libxrandr libxext \
      libxfixes libxinerama libxrender wayland dpkg rpm-tools) ;;
    zypper) packages=(gcc gcc-c++ make pkg-config cmake curl ca-certificates git tar xz zip unzip \
      fontconfig-devel libX11-devel libxcb-devel libxkbcommon-devel libwayland-devel libXcursor-devel \
      libXi-devel libXrandr-devel libXinerama-devel libXext-devel libXfixes-devel libXrender-devel dpkg rpm-build) ;;
    apk) packages=(build-base pkgconf cmake curl ca-certificates git tar xz zip unzip \
      fontconfig-dev libx11-dev libxcb-dev libxkbcommon-dev wayland-dev dpkg rpm) ;;
  esac
  info "Installing native GUI, Rust and package-build dependencies using $pm."
  case "$pm" in
    apt-get) as_root apt-get update; as_root apt-get install -y --no-install-recommends "${packages[@]}" ;;
    dnf) as_root dnf install -y "${packages[@]}" ;;
    yum) as_root yum install -y "${packages[@]}" ;;
    pacman) as_root pacman -Sy --needed --noconfirm "${packages[@]}" ;;
    zypper) as_root zypper --non-interactive install "${packages[@]}" ;;
    apk) as_root apk add --no-cache "${packages[@]}" ;;
  esac
}
install_dependencies
if ! have rustup; then
  info "Installing Rustup stable toolchain for the current user."
  curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal --default-toolchain stable
fi
export PATH="$HOME/.cargo/bin:$PATH"
have rustup && have cargo || die "Rustup/Cargo installation did not complete."
rustup toolchain install stable --profile minimal
rustup default stable
rustup component add rustfmt
info "Fetching and verifying the pinned offline vision model."
bash "$ROOT/scripts/fetch-vision-model.sh"
info "Checking formatting and running the shared Rust engine tests."
cd "$RUST_DIR"
cargo fmt --all -- --check
cargo test --features desktop,visual-ai
info "Building the native Linux $PKG_ARCH desktop binary."
cargo build --release --features desktop,visual-ai --bin metaclean
BIN="$RUST_DIR/target/release/metaclean"
[[ -s "$BIN" ]] || die "Native executable was not created."
cd "$ROOT"

OUT="$ROOT/dist"
mkdir -p "$OUT"
NAME="MetaClean-linux-$PKG_ARCH"
STAGE="$OUT/$NAME"
rm -rf "$STAGE"
mkdir -p "$STAGE/packaging"
install -m 755 "$BIN" "$STAGE/metaclean"
cp "$ROOT/packaging/INSTALL-LINUX.md" "$ROOT/packaging/install-linux.sh" "$ROOT/packaging/uninstall-linux.sh" "$STAGE/"
cp "$ROOT/packaging/metaclean.desktop" "$ROOT/packaging/metaclean.svg" "$STAGE/packaging/"
cp "$ROOT/LICENSE" "$ROOT/NOTICE" "$STAGE/"
tar -C "$OUT" -cJf "$OUT/$NAME.tar.xz" "$NAME"

info "Creating Debian package."
DEBROOT="$(mktemp -d)"
RPMROOT="$(mktemp -d)"
trap 'rm -rf "$DEBROOT" "$RPMROOT"' EXIT
mkdir -p "$DEBROOT/DEBIAN"
install -D -m 755 "$BIN" "$DEBROOT/usr/bin/metaclean"
install -D -m 644 "$ROOT/packaging/metaclean.desktop" "$DEBROOT/usr/share/applications/metaclean.desktop"
install -D -m 644 "$ROOT/packaging/metaclean.svg" "$DEBROOT/usr/share/icons/hicolor/scalable/apps/metaclean.svg"
install -D -m 644 "$ROOT/LICENSE" "$DEBROOT/usr/share/doc/metaclean/copyright"
cat > "$DEBROOT/DEBIAN/control" <<EOF
Package: metaclean
Version: ${VERSION}-1
Section: graphics
Priority: optional
Architecture: ${DEB_ARCH}
Depends: libc6, libfontconfig1, libx11-6, libx11-xcb1, libxkbcommon0, libxkbcommon-x11-0, libwayland-client0
Maintainer: MetaClean Project <contact@oxborn3.com>
Description: Local-first media metadata inspection and privacy tools
 Native Rust and Slint desktop application.
EOF
dpkg-deb --build --root-owner-group "$DEBROOT" "$OUT/$NAME.deb"

info "Creating RPM package."
mkdir -p "$RPMROOT/BUILD" "$RPMROOT/BUILDROOT" "$RPMROOT/RPMS" "$RPMROOT/SOURCES" "$RPMROOT/SPECS" "$RPMROOT/SRPMS"
cp "$BIN" "$RPMROOT/SOURCES/metaclean"
cp "$ROOT/packaging/metaclean.desktop" "$ROOT/packaging/metaclean.svg" "$ROOT/LICENSE" "$ROOT/NOTICE" "$RPMROOT/SOURCES/"
cat > "$RPMROOT/SPECS/metaclean.spec" <<SPEC
Name: metaclean
Version: ${VERSION}
Release: 1
Summary: Local-first media metadata inspection and privacy tools
License: Apache-2.0
%description
Native Rust and Slint desktop application for local media metadata inspection and cleaning.
%install
install -D -m 0755 "%{_sourcedir}/metaclean" "%{buildroot}/usr/bin/metaclean"
install -D -m 0644 "%{_sourcedir}/metaclean.desktop" "%{buildroot}/usr/share/applications/metaclean.desktop"
install -D -m 0644 "%{_sourcedir}/metaclean.svg" "%{buildroot}/usr/share/icons/hicolor/scalable/apps/metaclean.svg"
install -D -m 0644 "%{_sourcedir}/LICENSE" "%{buildroot}/usr/share/licenses/metaclean/LICENSE"
install -D -m 0644 "%{_sourcedir}/NOTICE" "%{buildroot}/usr/share/doc/metaclean/NOTICE"
%files
/usr/bin/metaclean
/usr/share/applications/metaclean.desktop
/usr/share/icons/hicolor/scalable/apps/metaclean.svg
%license /usr/share/licenses/metaclean/LICENSE
%doc /usr/share/doc/metaclean/NOTICE
SPEC
rpmbuild -bb --define "_topdir $RPMROOT" "$RPMROOT/SPECS/metaclean.spec"
RPMFILE="$(find "$RPMROOT/RPMS" -type f -name '*.rpm' -print -quit)"
[[ -n "$RPMFILE" ]] || die "RPM package was not created."
cp "$RPMFILE" "$OUT/$NAME.rpm"

info "Generating and verifying SHA-256 checksums."
for file in "$OUT/$NAME.tar.xz" "$OUT/$NAME.deb" "$OUT/$NAME.rpm"; do
  sha256sum "$file" > "$file.sha256"
  sha256sum --check "$file.sha256"
done
dpkg-deb -f "$OUT/$NAME.deb" Architecture | grep -Fx "$DEB_ARCH" >/dev/null
rpm -qp --qf '%{ARCH}' "$OUT/$NAME.rpm" | grep -Fx "$RPM_ARCH" >/dev/null
info "Build complete. Outputs are in $OUT:"
printf '  %s\n' "$NAME.tar.xz" "$NAME.deb" "$NAME.rpm"
