#!/usr/bin/env bash
# Build the self-contained Pi Desktop package for x86_64: an AppImage that
# carries GTK4, for systems whose own GTK4 is too old or missing.
#
# It runs inside the package's build container, where it leaves two files in
# dist/: the AppImage and manifest.json (file name, size, SHA-256 and the
# newest glibc the package needs). install.sh reads the manifest.
#
#   podman run --rm -v "$PWD:/src:Z" -w /src docker.io/library/fedora:42 bash -lc '
#     dnf -y -q install gcc binutils gtk4-devel libadwaita-devel pkgconf-pkg-config \
#         patchelf file desktop-file-utils curl tar findutils rust cargo &&
#     packaging/build-appimage.sh'
#
# The container image is the compatibility baseline: the package runs on
# systems with a glibc at least as new as glibc_required in the manifest.
set -Eeuo pipefail

root="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)"
version="$(sed -n 's/^version = "\(.*\)"/\1/p' "$root/Cargo.toml" | head -1)"
tools="$root/.tools"
appdir="$root/build/AppDir"
dist="$root/dist"
appimage="$dist/Pi-Desktop-${version}-x86_64.AppImage"

mkdir -p "$tools" "$dist"
rm -rf "$appdir"
mkdir -p "$appdir"/usr/bin "$appdir"/usr/share/applications \
    "$appdir"/usr/share/fonts/pi-desktop "$appdir"/usr/share/licenses/pi-desktop

fetch() {
    local url=$1 out=$2
    [[ -x $out ]] && return 0
    echo "downloading $(basename "$out")..."
    curl -fsSL --max-time 120 "$url" -o "$out"
    chmod +x "$out"
}

fetch "https://github.com/AppImage/AppImageKit/releases/download/continuous/appimagetool-x86_64.AppImage" "$tools/appimagetool"
fetch "https://github.com/linuxdeploy/linuxdeploy/releases/download/continuous/linuxdeploy-x86_64.AppImage" "$tools/linuxdeploy"
fetch "https://raw.githubusercontent.com/linuxdeploy/linuxdeploy-plugin-gtk/master/linuxdeploy-plugin-gtk.sh" "$tools/linuxdeploy-plugin-gtk.sh"

echo "building release..."
( cd "$root" && cargo build --release )

# The installer's build keeps its cache in CARGO_TARGET_DIR.
cp "${CARGO_TARGET_DIR:-$root/target}/release/pi-desktop" "$appdir/usr/bin/pi-desktop"

# One icon per size, so that the installer can set each of them without the
# source tree.
for size in 32 64 128 256; do
    mkdir -p "$appdir/usr/share/icons/hicolor/${size}x${size}/apps"
    cp "$root/resources/brand/logo-$size.png" "$appdir/usr/share/icons/hicolor/${size}x${size}/apps/pi-desktop.png"
done
cp "$root/resources/brand/logo-256.png" "$appdir/pi-desktop.png"
cp "$root"/resources/fonts/*.ttf "$root"/resources/fonts/*-OFL.txt "$appdir/usr/share/fonts/pi-desktop/"
cp "$root/LICENSE" "$root/THIRD_PARTY_LICENSES.md" "$appdir/usr/share/licenses/pi-desktop/"
cp "$root/resources/icons/src/LICENSE" "$appdir/usr/share/licenses/pi-desktop/Phosphor-Icons-MIT.txt"
cp "$root/resources/icons/src/LICENSE-pixelarticons" "$appdir/usr/share/licenses/pi-desktop/Pixelarticons-MIT.txt"

# The window presents itself as "pi-desktop" (the program's name), so that is
# the class a launcher has to name.
cat > "$appdir/usr/share/applications/io.github.FrameT.PiDesktop.desktop" <<EOF
[Desktop Entry]
Type=Application
Name=Pi Desktop
Comment=Talk to Pi over RPC
Exec=pi-desktop
Icon=pi-desktop
Terminal=false
Categories=Development;
StartupNotify=true
StartupWMClass=pi-desktop
EOF

# Keep the text stack together: Pango and HarfBuzz Subset use symbols that
# older host Fontconfig/HarfBuzz/FreeType copies may not provide. GTK4 and
# Pango also link the Wayland client and the FriBidi libraries, which
# linuxdeploy leaves to the system; the package carries them, so that it runs
# on a system without a desktop, where nothing else provides them.
# libX11 and libxcb are different: linuxdeploy always leaves them out, so the
# package needs them from the system (SYSTEM_LIBRARIES in the manifest), and
# the installer says so before downloading.
carried_libs=(
    fontconfig:libfontconfig.so.1 harfbuzz:libharfbuzz.so.0 freetype2:libfreetype.so.6
    wayland-client:libwayland-client.so.0 fribidi:libfribidi.so.0
)
carried_args=()
local_libs=()
for entry in "${carried_libs[@]}"; do
    local_libs+=("$(pkg-config --variable=libdir "${entry%%:*}")/${entry##*:}")
done
for lib in "${local_libs[@]}"; do
    carried_args+=(--library "$lib")
done

PATH="$tools:$PATH" APPIMAGE_EXTRACT_AND_RUN=1 LINUXDEPLOY_OUTPUT_VERSION="$version" \
    "$tools/linuxdeploy" --appdir "$appdir" \
    --executable "$appdir/usr/bin/pi-desktop" \
    "${carried_args[@]}" \
    --desktop-file "$appdir/usr/share/applications/io.github.FrameT.PiDesktop.desktop" \
    --icon-file "$appdir/usr/share/icons/hicolor/256x256/apps/pi-desktop.png" \
    --plugin gtk

# The program is started through its own path, not through AppRun.wrapped:
# the name in that path becomes the name of the process and of its window.
cat > "$appdir/AppRun" <<'EOF'
#!/bin/sh
set -e
this_dir="$(readlink -f "$(dirname "$0")")"
program="$this_dir/usr/bin/pi-desktop"
case "${1:-}" in
    --version|-V) exec "$program" "$@" ;;
esac
requested_gdk_backend="${GDK_BACKEND:-}"
if [ -r "$this_dir/apprun-hooks/linuxdeploy-plugin-gtk.sh" ]; then
    . "$this_dir/apprun-hooks/linuxdeploy-plugin-gtk.sh"
fi
if [ -n "$requested_gdk_backend" ]; then
    export GDK_BACKEND="$requested_gdk_backend"
fi
font_dir="${XDG_DATA_HOME:-$HOME/.local/share}/fonts/pi-desktop"
if [ ! -f "$font_dir/PixelifySans.ttf" ]; then
    mkdir -p "$font_dir"
    cp "$this_dir"/usr/share/fonts/pi-desktop/*.ttf "$font_dir"/
    cp "$this_dir"/usr/share/fonts/pi-desktop/*-OFL.txt "$font_dir"/ 2>/dev/null || true
    if command -v fc-cache >/dev/null 2>&1; then
        fc-cache -f "$font_dir" >/dev/null 2>&1 || true
    fi
fi
exec "$program" "$@"
EOF
chmod 755 "$appdir/AppRun"

echo "packing $appimage..."
rm -f "$appimage"
APPIMAGE_EXTRACT_AND_RUN=1 ARCH=x86_64 "$tools/appimagetool" "$appdir" "$appimage"

# --- manifest.json ---------------------------------------------------------
# glibc_required is the newest glibc symbol version any ELF file of the
# package asks for. The installer compares it with the system's glibc before
# downloading the package.
glibc_required() {
    command -v objdump >/dev/null 2>&1 || return 0
    local file
    while IFS= read -r -d '' file; do
        if [ -f "$file" ] && file -b "$file" 2>/dev/null | grep -q '^ELF'; then
            objdump -T "$file" 2>/dev/null | grep -oE 'GLIBC_[0-9]+\.[0-9]+(\.[0-9]+)?'
        fi
    done < <(find -L "$appdir" -type f -print0) | sed 's/^GLIBC_//' | sort -uV | tail -n 1
}
gtk_version=$(pkg-config --modversion gtk4 2>/dev/null || printf '')
adw_version=$(pkg-config --modversion libadwaita-1 2>/dev/null || printf '')
glibc=$(glibc_required || true)
if [ -n "$glibc" ]; then glibc_json="\"$glibc\""; else glibc_json=null; fi
# Libraries the package does not carry and the system has to provide. The
# workflow checks, in a bare container, that nothing else is missing.
system_libraries='["libX11.so.6", "libxcb.so.1"]'
sha256=$(sha256sum "$appimage" | cut -d' ' -f1)
size=$(stat -c %s "$appimage")
manifest="$dist/manifest.json"
cat > "$manifest" <<EOF
{
  "version": "$version",
  "file": "$(basename "$appimage")",
  "size": $size,
  "sha256": "$sha256",
  "glibc_required": $glibc_json,
  "system_libraries": $system_libraries,
  "built_with": {
    "image": "${PI_DESKTOP_BUILD_IMAGE:-}",
    "gtk4": "$gtk_version",
    "libadwaita": "$adw_version"
  }
}
EOF
echo "$appimage"
echo "$manifest"
