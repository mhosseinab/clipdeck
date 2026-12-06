#!/usr/bin/env bash
# Tarball and .deb for the GPUI ClipDeck binary.
# usage: package-linux.sh BINARY VERSION ARCH(amd64|arm64) OUT_DIR
set -euo pipefail
bin=$1 version=$2 arch=$3 out=$4
root="$(cd "$(dirname "$0")/../.." && pwd)"
assets="$root/crates/clipdeck-app/assets"
id=io.github.mhosseinab.clipdeck
mkdir -p "$out"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

# Shared install tree (/usr layout).
tree="$work/tree"
install -Dm0755 "$bin" "$tree/usr/bin/clipdeck"
install -Dm0644 "$assets/$id.desktop" "$tree/usr/share/applications/$id.desktop"
install -Dm0644 "$assets/$id.metainfo.xml" "$tree/usr/share/metainfo/$id.metainfo.xml"
install -Dm0644 "$assets/icon.png" "$tree/usr/share/icons/hicolor/256x256/apps/$id.png"
install -Dm0644 "$root/LICENSE" "$tree/usr/share/doc/clipdeck/copyright"

# Tarball: same tree plus a short README.
name="clipdeck-v$version-linux-$arch"
mkdir -p "$work/$name"
cp -R "$tree/usr" "$work/$name/"
cat > "$work/$name/README.txt" <<TXT
ClipDeck $version for Linux ($arch)

Run usr/bin/clipdeck, or copy usr/ into /usr/local (or ~/.local) to install
the launcher entry and icon. Needs xkbcommon, Wayland or X11, Vulkan,
fontconfig, freetype and D-Bus runtime libraries.
TXT
tar -C "$work" -czf "$out/$name.tar.gz" "$name"

# Debian package.
deb="$work/deb"
cp -R "$tree" "$deb"
size=$(du -sk "$deb/usr" | cut -f1)
# Depends: what the binary links (dpkg-shlibdeps, run on a runner of the
# same architecture), plus libraries GPUI and the tray dlopen at runtime.
dlopened="libvulkan1, libwayland-client0, libwayland-cursor0, libxkbcommon0, libxkbcommon-x11-0, libx11-xcb1, libxcursor1, libxi6, libxrandr2, libfontconfig1, libfreetype6, libdbus-1-3"
shlib="$work/shlib"
mkdir -p "$shlib/debian"
printf 'Source: clipdeck\n\nPackage: clipdeck\nArchitecture: any\n' > "$shlib/debian/control"
abs_bin="$(cd "$(dirname "$bin")" && pwd)/$(basename "$bin")"
# Not fatal: a library without package metadata must not stop packaging.
linked=$(cd "$shlib" && dpkg-shlibdeps --ignore-missing-info -O "$abs_bin" 2>"$work/shlibdeps.log" \
  | sed -n 's/^shlibs:Depends=//p') || true
if [ -z "$linked" ]; then
  cat "$work/shlibdeps.log" >&2
  echo "::warning::dpkg-shlibdeps failed; using libc6 only for linked libraries" >&2
  linked="libc6"
fi
# Drop dlopened entries that dpkg-shlibdeps already listed (with versions).
extra=$(printf '%s\n' "$dlopened" | tr ',' '\n' | sed 's/^ *//' | while read -r pkg; do
  printf '%s\n' "$linked" | tr ',' '\n' | sed 's/^ *//; s/ .*//' | grep -qx "$pkg" || printf '%s, ' "$pkg"
done)
depends="$linked${extra:+, ${extra%, }}"
mkdir -p "$deb/DEBIAN"
cat > "$deb/DEBIAN/control" <<CTRL
Package: clipdeck
Version: ${version/-/\~}
Architecture: $arch
Maintainer: ClipDeck maintainers <noreply@github.com>
Installed-Size: $size
Depends: $depends
Section: utils
Priority: optional
Homepage: https://github.com/mhosseinab/clipdeck
Description: Clipboard history manager
 Fast clipboard history with search, pinboards and a paste stack.
CTRL
dpkg-deb --root-owner-group --build "$deb" "$out/clipdeck_${version/-/\~}_$arch.deb"
