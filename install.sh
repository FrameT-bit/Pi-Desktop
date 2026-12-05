#!/usr/bin/env bash
# Pi Desktop installer: installs Pi Desktop into the current user's home.
#
#   curl -fsSL https://framet-bit.github.io/Pi-Desktop/install.sh | bash
#   curl -fsSL ... | bash -s -- --update
#   curl -fsSL ... | bash -s -- --uninstall
#
# By default it downloads the release's self-contained package (an AppImage
# that carries GTK4), so no password is needed and nothing is compiled.
# --from-source builds on this computer instead.
#
# Options:
#   --version X.Y.Z   install a specific release instead of the latest one
#   --update          same as a plain run: install the latest release
#   --from-source     build on this computer instead of downloading the package
#   --no-pi           do not offer to install the Pi coding agent
#   --from PATH       build a local checkout instead of downloading a release
#   --container       with --from-source: build inside a rootless podman
#                     container, never touching the host packages
#   --deps-only       with --from-source: install the build dependencies and stop
#   --jobs N          compiler parallelism (default: half the cores, 2 to 8)
#   --no-sudo         never call sudo; print the commands instead
#   --background      detach a build and print the log path
#   --dry-run         print the plan and write nothing
#   --yes             accept defaults; never prompt
#   --uninstall       remove the app, keeping configuration and cache
#   --purge           with --uninstall: also remove the download and build cache
#   --status          report what is installed
#   --self-test       check the installer's own helpers
#   --verbose         stream the complete compiler output
#
# Installation is user-level. Only a build from source needs root, for the
# GTK4 development packages.
set -Eeuo pipefail

# Child processes must not inherit translated libc messages. The application
# does the same in src/main.rs. LC_ALL is left alone so UTF-8 paths still work.
export LC_MESSAGES=C
export LANGUAGE=C

readonly APP=pi-desktop
readonly APP_LABEL="Pi Desktop"
readonly REPO=FrameT-bit/Pi-Desktop
readonly PROJECT_URL="https://github.com/$REPO"
readonly MIN_GTK=4.16
readonly MIN_LIBADWAITA=1.5
readonly MIN_RUST=1.83
NEED_KB=3145728
readonly CONTAINER_IMAGE=${PI_DESKTOP_CONTAINER_IMAGE:-docker.io/library/fedora:42}
readonly CONTAINER_PACKAGES="gtk4-devel libadwaita-devel gcc pkgconf-pkg-config patchelf file desktop-file-utils curl tar findutils rust cargo"
# Where the releases keep the package and its manifest (see
# packaging/build-appimage.sh): $RELEASES_URL/download/vX.Y.Z/
readonly RELEASES_URL=${PI_DESKTOP_RELEASES_URL:-https://github.com/$REPO/releases/download}

BIN_DIR=$HOME/.local/bin
DATA_HOME=${XDG_DATA_HOME:-$HOME/.local/share}
STATE_HOME=${XDG_STATE_HOME:-$HOME/.local/state}
CACHE_HOME=${XDG_CACHE_HOME:-$HOME/.cache}
APP_DATA=$DATA_HOME/pi-desktop
TOOLCHAIN=$APP_DATA/rust
CACHE=$CACHE_HOME/pi-desktop
SRC_DIR=$CACHE/src
TARGET_DIR=$CACHE/target
PACKAGE_DIR=$CACHE/packages
BUILD_LOG=$CACHE/build.log
STATE_FILE=$STATE_HOME/pi-desktop/install.json
DESKTOP_FILE=$DATA_HOME/applications/io.github.FrameT.PiDesktop.desktop
ICON_DIR=$DATA_HOME/icons/hicolor

VERSION=""
FROM_DIR=""
JOBS=""
ACTION=install
ASSUME_YES=0
DRY_RUN=0
NO_SUDO=0
DEPS_ONLY=0
BACKGROUND=0
VERBOSE=0
WANT_CONTAINER=0
WANT_SOURCE=0
NO_PI=0
INSTALL_PI=0
PURGE=0
SELF_TEST=0
# package: download the release's self-contained package (the default);
# native: build here with the system's development packages;
# container: build here inside podman.
METHOD=package
PACKAGE_FILE=""
PACKAGE_SIZE=""
PACKAGE_SHA256=""
PACKAGE_GLIBC=""
PACKAGE_SYSTEM_LIBS=""
PACKAGE_MANAGER=unknown
DISTRO_ID=""
DISTRO_LIKE=""
DEPS_ATTEMPTED=0
GTK_VERSION=""
LIBADWAITA_VERSION=""
ARCH=$(uname -m)
SUDO=""
RUST_OWNED=0
COMMIT=""
SOURCE_DIR=""
BUILT_BINARY=""
BUILT_IMAGE=""
INSTALLED_PATH=""
APP_DIR=""

if [ -t 1 ] && [ -z "${NO_COLOR:-}" ]; then
    C_RESET=$'\033[0m'; C_BOLD=$'\033[1m'; C_DIM=$'\033[2m'
    C_OK=$'\033[32m'; C_WARN=$'\033[33m'; C_ERR=$'\033[31m'
else
    C_RESET=""; C_BOLD=""; C_DIM=""; C_OK=""; C_WARN=""; C_ERR=""
fi

say() { printf '%s\n' "$*"; }
dim() { printf '%s%s%s\n' "$C_DIM" "$*" "$C_RESET"; }
step() { printf '\n%s==> %s%s\n' "$C_BOLD" "$*" "$C_RESET"; }
ok() { printf '  %s+%s %s\n' "$C_OK" "$C_RESET" "$*"; }
warn() { printf '  %s!%s %s\n' "$C_WARN" "$C_RESET" "$*"; }
die() { printf '\nerror: %s%s%s\n' "$C_ERR" "$*" "$C_RESET" >&2; exit 1; }
have() { command -v "$1" >/dev/null 2>&1; }

trap_trap() {
    # This handler must not trigger itself.
    trap - ERR
    local status=$1 line=$2
    printf '\nerror: the installer stopped in %s (line %s, exit %s).\n' "${FUNCNAME[1]:-the main script}" "$line" "$status" >&2
    if [ -f "$BUILD_LOG" ]; then printf 'log: %s\n' "$BUILD_LOG" >&2; fi
    printf 'If it happens again, report it at %s/issues with the lines above.\n' "$PROJECT_URL" >&2
    exit "$status"
}
trap 'trap_trap $? $LINENO' ERR

tty_available() { { true >/dev/tty; } 2>/dev/null; }

ask() {
    local prompt=$1 default=${2:-}
    if [ "$ASSUME_YES" = 1 ] || ! tty_available; then
        printf '%s\n' "$default"
        return 0
    fi
    local answer=""
    printf '%s' "$prompt" >/dev/tty 2>/dev/null || { printf '%s\n' "$default"; return 0; }
    IFS= read -r answer </dev/tty 2>/dev/null || true
    printf '%s\n' "${answer:-$default}"
}

numbers_of() {
    local value=${1:-0} out="" part
    # pacman prints an epoch in front of the version: 1:4.24.2-1 is 4.24.2.
    case $value in
        [0-9]*:[0-9]*) value=${value#*:} ;;
    esac
    local IFS=.
    for part in $value; do
        part=${part%%[!0-9]*}
        out=$out.${part:-0}
    done
    printf '%s\n' "${out#.}" | cut -d. -f1-3
}

version_ge() {
    local have_version want_version idx have_part want_part
    have_version=$(numbers_of "$1")
    want_version=$(numbers_of "$2")
    for idx in 1 2 3; do
        have_part=$(printf '%s' "$have_version" | cut -d. -f"$idx")
        want_part=$(printf '%s' "$want_version" | cut -d. -f"$idx")
        have_part=${have_part:-0}
        want_part=${want_part:-0}
        if [ "$have_part" -gt "$want_part" ]; then return 0; fi
        if [ "$have_part" -lt "$want_part" ]; then return 1; fi
    done
    return 0
}

pkg_version() {
    have pkg-config || return 0
    pkg-config --modversion "$1" 2>/dev/null | head -1 || true
}

read_gtk_versions() {
    GTK_VERSION=$(pkg_version gtk4)
    LIBADWAITA_VERSION=$(pkg_version libadwaita-1)
    if [ -n "${PD_INSTALLER_FAKE_GTK:-}" ]; then
        GTK_VERSION=$PD_INSTALLER_FAKE_GTK
        LIBADWAITA_VERSION=${PD_INSTALLER_FAKE_LIBADWAITA:-$MIN_LIBADWAITA}
    fi
}

gtk_sufficient() {
    [ -n "$GTK_VERSION" ] && version_ge "$GTK_VERSION" "$MIN_GTK" || return 1
    [ -n "$LIBADWAITA_VERSION" ] && version_ge "$LIBADWAITA_VERSION" "$MIN_LIBADWAITA" || return 1
    return 0
}

detect_package_manager() {
    if have dnf; then printf 'dnf\n'
    elif have apt-get; then printf 'apt\n'
    elif have pacman; then printf 'pacman\n'
    elif have zypper; then printf 'zypper\n'
    else printf 'unknown\n'
    fi
}

read_distro() {
    DISTRO_ID=unknown
    DISTRO_LIKE=""
    if [ -r /etc/os-release ]; then
        DISTRO_ID=$(. /etc/os-release; printf '%s' "${ID:-unknown}")
        DISTRO_LIKE=$(. /etc/os-release; printf '%s' "${ID_LIKE:-}")
    fi
}

distro_name() {
    local id=""
    if [ -r /etc/os-release ]; then
        id=$(. /etc/os-release; printf '%s %s' "${NAME:-Linux}" "${VERSION_ID:-}")
    fi
    printf '%s\n' "${id:-Linux}"
}

default_jobs() {
    if [ -n "$JOBS" ]; then printf '%s\n' "$JOBS"; return 0; fi
    local cores jobs
    cores=$(getconf _NPROCESSORS_ONLN 2>/dev/null || printf '2\n')
    jobs=$((cores / 2))
    [ "$jobs" -lt 2 ] && jobs=2
    [ "$jobs" -gt 8 ] && jobs=8
    printf '%s\n' "$jobs"
}

sudo_prepare() {
    if [ "$(id -u)" = 0 ]; then SUDO=""; return 0; fi
    if [ "$NO_SUDO" = 1 ]; then return 0; fi
    have sudo || die "sudo is not installed. Install the development packages as root, then run the installer again:
  $(dependency_hint)"
    if [ "$ASSUME_YES" = 1 ]; then
        sudo -n true 2>/dev/null || die "sudo needs a password; rerun without --yes, or install the development packages yourself."
        SUDO="sudo -n"
        return 0
    fi
    # Some sudo setups ask for a password on -v even when the user needs none.
    if sudo -n true 2>/dev/null; then SUDO="sudo"; return 0; fi
    sudo -v || die "sudo authentication failed."
    SUDO="sudo"
}

dependency_hint() {
    case $PACKAGE_MANAGER in
        dnf) printf 'sudo dnf install gtk4-devel libadwaita-devel gcc pkgconf-pkg-config\n' ;;
        apt) printf 'sudo apt-get install libgtk-4-dev libadwaita-1-dev build-essential pkg-config\n' ;;
        pacman) printf 'sudo pacman -S --needed gtk4 libadwaita gcc pkgconf\n' ;;
        zypper) printf 'sudo zypper install gtk4-devel libadwaita-devel gcc pkgconf-pkg-config\n' ;;
        *) printf 'install the GTK4 (>= %s) and libadwaita (>= %s) development packages\n' "$MIN_GTK" "$MIN_LIBADWAITA" ;;
    esac
}

install_dependencies() {
    case $PACKAGE_MANAGER in
        dnf) $SUDO dnf -y install gtk4-devel libadwaita-devel gcc pkgconf-pkg-config ;;
        apt)
            $SUDO env DEBIAN_FRONTEND=noninteractive apt-get update -qq
            $SUDO env DEBIAN_FRONTEND=noninteractive apt-get install -y libgtk-4-dev libadwaita-1-dev build-essential pkg-config
            ;;
        pacman) $SUDO pacman -S --needed --noconfirm gtk4 libadwaita gcc pkgconf ;;
        zypper) $SUDO zypper -n install gtk4-devel libadwaita-devel gcc pkgconf-pkg-config ;;
        *) die "I do not know how to install packages on this system. Run:\n  $(dependency_hint)" ;;
    esac
}

candidate_gtk_version() {
    if [ -n "${PD_INSTALLER_FAKE_CANDIDATE:-}" ]; then
        printf '%s\n' "$PD_INSTALLER_FAKE_CANDIDATE"
        return 0
    fi
    # A query fails when the package metadata is missing or cannot be read by
    # this user. That leaves the version unknown; it is not a reason to stop.
    local candidate=""
    case $PACKAGE_MANAGER in
        dnf) candidate=$(timeout 30 dnf -q info --available gtk4-devel 2>/dev/null | sed -n 's/^Version *: *//p' | head -1 || true) ;;
        apt) candidate=$(timeout 30 apt-cache policy libgtk-4-dev 2>/dev/null | sed -n 's/^ *Candidate: *//p' | grep -vx '(none)' | head -1 || true) ;;
        pacman) candidate=$(timeout 30 pacman -Si gtk4 2>/dev/null | sed -n 's/^Version *: *//p' | head -1 || true) ;;
        zypper) candidate=$(timeout 30 zypper -q info gtk4-devel 2>/dev/null | sed -n 's/^Version *: *//p' | head -1 || true) ;;
    esac
    printf '%s\n' "$candidate"
}

upgrade_hint() {
    case $DISTRO_ID in
        ubuntu) say "  Ubuntu: sudo do-release-upgrade    (24.04 LTS -> 26.04 LTS)" ;;
        debian) say "  Debian: upgrade to 13 (trixie), which ships GTK4 4.18" ;;
        fedora) say "  Fedora: sudo dnf system-upgrade download --releasever=42 && sudo dnf system-upgrade reboot" ;;
        arch) say "  Arch:   sudo pacman -Syu" ;;
        opensuse*|suse*) say "  openSUSE: sudo zypper dup" ;;
        *)
            case $PACKAGE_MANAGER in
                dnf) say "  Fedora: sudo dnf system-upgrade download --releasever=42 && sudo dnf system-upgrade reboot" ;;
                apt) say "  Use Debian 13 or newer, or Ubuntu 25.04 or newer." ;;
                pacman) say "  Arch: sudo pacman -Syu" ;;
                *) say "  Use a distribution that ships GTK4 $MIN_GTK or newer." ;;
            esac
            ;;
    esac
    say "  Supported without extra work: Fedora 41+, Ubuntu 25.04+, Debian 13+, Arch, openSUSE Tumbleweed."
}

require_podman() {
    have podman || die "podman is not installed. Install podman, or upgrade to a supported release."
    ok "podman $(podman --version 2>/dev/null | awk '{print $3}')"
}

decide_without_gtk() {
    local current=${GTK_VERSION:-not installed}
    local candidate
    candidate=$(candidate_gtk_version)
    if [ -n "$candidate" ] && version_ge "$candidate" "$MIN_GTK"; then
        METHOD=native
        return 0
    fi
    if [ -z "$candidate" ] && [ "$DEPS_ATTEMPTED" = 0 ]; then
        METHOD=native
        return 0
    fi
    step "GTK4 $MIN_GTK or newer is required"
    if [ "$current" = "not installed" ]; then
        say "  This system has no GTK4 development files, and its packages are older than $MIN_GTK."
    else
        say "  This system provides GTK4 $current, libadwaita ${LIBADWAITA_VERSION:-none}."
    fi
    say "  $APP_LABEL needs GTK4 $MIN_GTK or newer, and that is a distribution package."
    say ""
    if ! tty_available || [ "$ASSUME_YES" = 1 ]; then
        upgrade_hint
        die "cannot build on this system. Upgrade it, or pass --container to build in podman."
    fi
    say "  ${C_BOLD}1)${C_RESET} Upgrade to a supported release ${C_DIM}(recommended, nothing is written)${C_RESET}"
    say "  ${C_BOLD}2)${C_RESET} Build inside a rootless podman container, leaving this system untouched"
    say ""
    local answer
    answer=$(ask "  Choose [1]: " 1)
    case $answer in
        1) upgrade_hint; say ""; say "Nothing was installed."; exit 0 ;;
        2) require_podman; METHOD=container; ok "using the container build" ;;
        *) die "cancelled." ;;
    esac
}

ensure_dependencies() {
    read_gtk_versions
    if gtk_sufficient; then
        ok "GTK4 $GTK_VERSION, libadwaita $LIBADWAITA_VERSION"
        return 0
    fi
    if [ "$NO_SUDO" = 1 ] && [ "$(id -u)" != 0 ]; then
        warn "development packages are missing and --no-sudo was given"
        say ""
        say "  $(dependency_hint)"
        die "install them and run the installer again."
    fi
    step "Installing the GTK4 development packages"
    DEPS_ATTEMPTED=1
    sudo_prepare
    install_dependencies
    read_gtk_versions
    gtk_sufficient || decide_without_gtk
    ok "GTK4 $GTK_VERSION, libadwaita $LIBADWAITA_VERSION"
}

resolve_version() {
    if [ -n "$FROM_DIR" ]; then
        [ -f "$FROM_DIR/Cargo.toml" ] || die "$FROM_DIR does not look like the $APP_LABEL source tree."
        FROM_DIR=$(cd "$FROM_DIR" && pwd)
        VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' "$FROM_DIR/Cargo.toml" | head -1)
        [ -n "$VERSION" ] || die "cannot read the version from $FROM_DIR/Cargo.toml"
        COMMIT=$(git -C "$FROM_DIR" rev-parse --short HEAD 2>/dev/null || printf 'local')
        ok "building $VERSION from $FROM_DIR ($COMMIT)"
        return 0
    fi
    if [ -n "$VERSION" ]; then
        ok "release $VERSION requested"
        return 0
    fi
    step "Resolving the latest release"
    local response tags
    response=$(curl -fsSL --max-time 20 -H 'User-Agent: Pi-Desktop-Installer' \
        "https://api.github.com/repos/$REPO/releases?per_page=100") ||
        die "cannot reach GitHub. Check the network, or pass --version X.Y.Z."
    tags=$(printf '%s' "$response" | grep -oE '"tag_name":[[:space:]]*"v[0-9][0-9.]*"' | sed 's/.*"v//; s/"//' | sort -V)
    VERSION=$(printf '%s\n' "$tags" | tail -1)
    [ -n "$VERSION" ] || die "no published release found for $REPO."
    ok "latest release is $VERSION"
}

fetch_tag_with_git() {
    local tag=$1 dir=$2
    git init --quiet "$dir" || return 1
    git -C "$dir" remote add origin "$PROJECT_URL.git" || return 1
    git -C "$dir" -c advice.detachedHead=false fetch --quiet --depth 1 origin "refs/tags/$tag" || return 1
    git -C "$dir" -c advice.detachedHead=false checkout --quiet FETCH_HEAD || return 1
}

ensure_source() {
    if [ -n "$FROM_DIR" ]; then
        SOURCE_DIR=$FROM_DIR
        return 0
    fi
    SOURCE_DIR=$SRC_DIR/v$VERSION
    if [ -d "$SOURCE_DIR/.git" ] && git -C "$SOURCE_DIR" rev-parse -q --verify HEAD >/dev/null 2>&1; then
        COMMIT=$(git -C "$SOURCE_DIR" rev-parse --short HEAD)
        ok "source already cached at $SOURCE_DIR"
        return 0
    fi
    step "Downloading the $VERSION source"
    mkdir -p "$SRC_DIR"
    rm -rf "$SOURCE_DIR"
    if have git; then
        fetch_tag_with_git "v$VERSION" "$SOURCE_DIR" ||
            die "cannot fetch tag v$VERSION from $PROJECT_URL."
        COMMIT=$(git -C "$SOURCE_DIR" rev-parse --short HEAD)
    else
        curl -fsSL --max-time 120 "https://codeload.github.com/$REPO/tar.gz/refs/tags/v$VERSION" |
            tar xz -C "$SRC_DIR" || die "cannot download the v$VERSION source archive."
        mv "$SRC_DIR/Pi-Desktop-$VERSION" "$SOURCE_DIR"
        COMMIT="tarball"
    fi
    ok "source in $SOURCE_DIR ($COMMIT)"
}

ensure_rust() {
    local current=""
    if have rustc; then
        current=$(rustc --version 2>/dev/null | awk '{print $2}')
    fi
    if [ -n "$current" ] && version_ge "$current" "$MIN_RUST"; then
        ok "rustc $current"
        return 0
    fi
    step "Installing a Rust toolchain (${MIN_RUST}+)"
    say "  It goes to $TOOLCHAIN and is removed again by --uninstall."
    mkdir -p "$TOOLCHAIN" "$CACHE"
    local bootstrap=$CACHE/rustup-init.sh
    curl --proto '=https' --tlsv1.2 -fsSL --max-time 120 https://sh.rustup.rs -o "$bootstrap" ||
        die "cannot download rustup. Install Rust $MIN_RUST+ yourself and rerun."
    env RUSTUP_HOME=$TOOLCHAIN/rustup CARGO_HOME=$TOOLCHAIN/cargo \
        sh "$bootstrap" -y --profile minimal --no-modify-path --default-toolchain stable >/dev/null ||
        die "rustup failed; see $BUILD_LOG"
    RUST_OWNED=1
    export RUSTUP_HOME=$TOOLCHAIN/rustup
    export CARGO_HOME=$TOOLCHAIN/cargo
    export PATH=$TOOLCHAIN/cargo/bin:$PATH
    ok "rustc $(cargo --version | awk '{print $2}') in $TOOLCHAIN"
}

low_priority() {
    local -a prefix=()
    have nice && prefix+=(nice -n 15)
    have ionice && prefix+=(ionice -c 3)
    printf '%s\n' "${prefix[@]+"${prefix[@]}"}"
}

filter_build_output() {
    # Build noise stays out; failures of any tool (cargo, dnf, podman) get through.
    grep --line-buffered -iE '^ *(Compiling) |^ *(Finished) |error' || true
}

build_native() {
    step "Compiling $APP_LABEL (this is the slow part)"
    mkdir -p "$TARGET_DIR" "$(dirname "$BUILD_LOG")"
    local jobs prefix_line rc=0
    jobs=$(default_jobs)
    prefix_line=$(low_priority)
    say "  $jobs jobs at low priority; log: $BUILD_LOG"
    say "  Ctrl-C is safe: rerunning this command continues from here."
    set +e
    trap - ERR
    (
        cd "$SOURCE_DIR" || exit 1
        # shellcheck disable=SC2086
        CARGO_TARGET_DIR=$TARGET_DIR env $prefix_line cargo build --release --jobs "$jobs"
    ) 2>&1 | tee -a "$BUILD_LOG" | {
        if [ "$VERBOSE" = 1 ]; then cat; else filter_build_output; fi
    }
    rc=${PIPESTATUS[0]}
    set -e
    trap 'trap_trap $? $LINENO' ERR
    [ "$rc" = 0 ] || die "the build failed. Full output: $BUILD_LOG"
    BUILT_BINARY=$TARGET_DIR/release/$APP
    [ -x "$BUILT_BINARY" ] || die "the build produced no binary at $BUILT_BINARY"
    ok "binary: $BUILT_BINARY"
}

build_in_container() {
    step "Building inside podman ($CONTAINER_IMAGE)"
    say "  No system packages are touched. First run pulls the image and the tools."
    # Said here, before the long build, and again if the binary cannot load.
    if wayland_client_missing; then
        warn "this system has no Wayland client library (libwayland-client.so.0), and the app needs it to start"
        say "    install it with: $(wayland_client_hint)"
    fi
    # The glibc of the bundle is checked with objdump when the bundle is installed.
    have objdump || warn "objdump is missing, so the glibc check of the bundle will be skipped; install binutils to have it"
    # podman does not create a bind-mount source that carries a relabel option (:z).
    mkdir -p "$(dirname "$BUILD_LOG")" "$CACHE/container-target"
    rm -rf "$SOURCE_DIR/dist" "$SOURCE_DIR/build"
    local rc=0
    set +e
    trap - ERR
    podman run --rm \
        -v "$SOURCE_DIR:/src:rw,z" -w /src \
        -v "$CACHE/container-target:/target:rw,z" \
        -e CARGO_TARGET_DIR=/target \
        -e APPIMAGE_EXTRACT_AND_RUN=1 \
        "$CONTAINER_IMAGE" bash -lc \
        "dnf -y install $CONTAINER_PACKAGES >/tmp/dnf.log 2>&1 && bash packaging/build-appimage.sh" \
        2>&1 | tee -a "$BUILD_LOG" | {
        if [ "$VERBOSE" = 1 ]; then cat; else filter_build_output; fi
    }
    rc=${PIPESTATUS[0]}
    set -e
    trap 'trap_trap $? $LINENO' ERR
    [ "$rc" = 0 ] || die "the container build failed. Full output: $BUILD_LOG"
    BUILT_IMAGE=$(printf '%s\n' "$SOURCE_DIR"/dist/*.AppImage 2>/dev/null | tail -1)
    [ -f "$BUILT_IMAGE" ] || die "the container build produced no AppImage."
    ok "bundle: $BUILT_IMAGE"
}

glibc_host() {
    ldd --version 2>/dev/null | sed -n '1s/.* //p' || printf '0\n'
}

glibc_required() {
    objdump -p "$1" 2>/dev/null | grep -o 'GLIBC_[0-9.]*' | sed 's/GLIBC_//' | sort -V | tail -1 || true
}

glibc_required_tree() {
    local root=$1 highest="" candidate file
    while IFS= read -r file; do
        candidate=$(glibc_required "$file")
        [ -n "$candidate" ] || continue
        if [ -z "$highest" ] || ! version_ge "$highest" "$candidate"; then
            highest=$candidate
        fi
    done < <(find "$root" -type f \( -name '*.so' -o -name '*.so.*' -o -perm -u+x \) 2>/dev/null)
    printf '%s\n' "$highest"
}

glibc_compatible() {
    local required=$1 host_version=$2
    [ -z "$required" ] && return 0
    version_ge "$host_version" "$required"
}

check_runtime_compatibility() {
    local root=$1 host required
    have objdump || { warn "objdump is missing; skipping the runtime check"; return 0; }
    host=$(glibc_host)
    required=$(glibc_required_tree "$root")
    if glibc_compatible "$required" "$host"; then
        ok "needs glibc ${required:-any}, this system has $host"
        return 0
    fi
    printf '\nerror: this bundle needs glibc %s but the system has %s.\n' "$required" "$host" >&2
    printf 'The container image (%s) is newer than this system.\n' "$CONTAINER_IMAGE" >&2
    printf 'Upgrading the distribution is the supported path here.\n' >&2
    exit 1
}

# --- the package ------------------------------------------------------------

# A quoted or a numeric field of a small JSON text; empty when it is absent.
json_field() {
    local json=$1 name=$2
    json=$(printf '%s' "$json" | tr -d '\n')
    printf '%s\n' "$json" | sed -n "s/.*\"$name\": *\"\([^\"]*\)\".*/\1/p" | head -1
    printf '%s\n' "$json" | sed -n "s/.*\"$name\": *\([0-9][0-9]*\).*/\1/p" | head -1
}

sha256_of() {
    if have sha256sum; then sha256sum "$1" | cut -d' ' -f1
    else shasum -a 256 "$1" | cut -d' ' -f1
    fi
}

download_file() {
    local url=$1 out=$2
    if [ -t 1 ]; then curl -fL --progress-bar --max-time 1800 -o "$out" "$url"
    else curl -fsSL --max-time 1800 -o "$out" "$url"; fi
}

# Reads the manifest of the release into the PACKAGE_* variables. Fails when
# the release has no package, or when the manifest does not describe this
# release's package.
read_manifest() {
    local manifest
    manifest=$(curl -fsSL --max-time 30 "$RELEASES_URL/download/v$VERSION/manifest.json" 2>/dev/null) || return 1
    PACKAGE_SHA256=$(json_field "$manifest" sha256)
    PACKAGE_FILE=$(json_field "$manifest" file)
    PACKAGE_SIZE=$(json_field "$manifest" size)
    PACKAGE_GLIBC=$(json_field "$manifest" glibc_required)
    PACKAGE_SYSTEM_LIBS=$(printf '%s' "$manifest" | tr -d '\n' |
        sed -n 's/.*"system_libraries": *\[\([^]]*\)\].*/\1/p' | tr -d '"' | tr ',' ' ')
    printf '%s' "$PACKAGE_SHA256" | grep -qE '^[a-f0-9]{64}$' || return 1
    [ "$PACKAGE_FILE" = "Pi-Desktop-$VERSION-x86_64.AppImage" ] || return 1
    [ -n "$PACKAGE_SIZE" ] || return 1
}

# Decides how to install: from the package when the release has one for this
# system, otherwise by building on this computer.
choose_method() {
    if [ "$WANT_SOURCE" = 0 ] && [ "$ARCH" = x86_64 ]; then
        if read_manifest; then
            METHOD=package
            # The package, the unpacked copy, and room to spare.
            NEED_KB=$((PACKAGE_SIZE / 1024 * 2 + 204800))
            return 0
        fi
        say "  release $VERSION has no prebuilt package for this system; building on this computer instead"
    elif [ "$WANT_SOURCE" = 0 ]; then
        say "  there is no prebuilt package for $ARCH; building on this computer instead"
    fi
    if [ "$WANT_CONTAINER" = 1 ]; then
        require_podman
        METHOD=container
    elif gtk_sufficient; then
        METHOD=native
    else
        decide_without_gtk
    fi
}

# The package was built on a system of some glibc version; its manifest names
# the newest glibc symbol it uses.
check_package_glibc() {
    [ -n "$PACKAGE_GLIBC" ] || return 0
    local host
    host=$(glibc_host)
    glibc_compatible "$PACKAGE_GLIBC" "$host" && return 0
    printf '\nerror: the Pi Desktop %s package needs glibc %s or newer, and this system has glibc %s.\n' \
        "$VERSION" "$PACKAGE_GLIBC" "$host" >&2
    printf 'Upgrade the distribution to install it.\n' >&2
    exit 1
}

# The package leaves a few base libraries to the system; its manifest names
# them. They are checked before anything is downloaded.
x11_hint() {
    case $PACKAGE_MANAGER in
        apt) printf 'sudo apt-get install libx11-6 libxcb1' ;;
        dnf) printf 'sudo dnf install libX11 libxcb' ;;
        pacman) printf 'sudo pacman -S --needed libx11 libxcb' ;;
        zypper) printf 'sudo zypper install libX11-6 libxcb1' ;;
        *) printf 'the packages that provide libX11.so.6 and libxcb.so.1' ;;
    esac
}

check_package_system_libs() {
    [ -n "$PACKAGE_SYSTEM_LIBS" ] || return 0
    have ldconfig || return 0
    local name missing=""
    for name in $PACKAGE_SYSTEM_LIBS; do
        ldconfig -p 2>/dev/null | grep -q "$name" || missing="$missing $name"
    done
    [ -z "$missing" ] && return 0
    printf '\nerror: this system lacks base libraries the package needs from it:%s\n' "$missing" >&2
    printf 'Install them with: %s\n' "$(x11_hint)" >&2
    exit 1
}

install_package() {
    local url="$RELEASES_URL/download/v$VERSION/$PACKAGE_FILE"
    local pkg=$PACKAGE_DIR/$PACKAGE_FILE scratch actual
    step "Downloading Pi Desktop $VERSION"
    say "  about $((PACKAGE_SIZE / 1024 / 1024)) MB; nothing is compiled and no password is needed"
    mkdir -p "$PACKAGE_DIR"
    actual=""
    [ -f "$pkg" ] && actual=$(sha256_of "$pkg")
    if [ "$actual" != "$PACKAGE_SHA256" ]; then
        rm -f "$pkg"
        download_file "$url" "$pkg" || die "cannot download $url."
        actual=$(sha256_of "$pkg")
    fi
    if [ "$actual" != "$PACKAGE_SHA256" ]; then
        rm -f "$pkg"
        die "the downloaded package does not match the checksum in the release manifest. Nothing was installed; run the command again."
    fi
    ok "downloaded $(( $(stat -c %s "$pkg") / 1024 / 1024 )) MB, checksum ok"

    step "Installing"
    # The AppImage unpacks itself; FUSE is not needed for that. curl saves it
    # without the execution bit.
    chmod +x "$pkg"
    scratch=$(mktemp -d)
    if ! ( cd "$scratch" && "$pkg" --appimage-extract >/dev/null 2>&1 ); then
        rm -rf "$scratch"
        die "cannot unpack $pkg."
    fi
    APP_DIR=$APP_DATA/opt/$VERSION
    rm -rf "$APP_DIR"
    mkdir -p "$(dirname "$APP_DIR")"
    mv "$scratch/squashfs-root" "$APP_DIR"
    rm -rf "$scratch"
    check_runtime_compatibility "$APP_DIR/usr"
    mkdir -p "$BIN_DIR"
    printf '#!/bin/sh\nexec "%s/AppRun" "$@"\n' "$APP_DIR" >"$BIN_DIR/$APP"
    chmod 755 "$BIN_DIR/$APP"
    INSTALLED_PATH=$BIN_DIR/$APP
    install_icon_and_launcher
    # Only the installed version is kept.
    local dir
    for dir in "$APP_DATA"/opt/*; do
        if [ -d "$dir" ] && [ "$dir" != "$APP_DIR" ]; then rm -rf "$dir"; fi
    done
}

install_native() {
    step "Installing"
    local built
    built=$(version_of_binary "$BUILT_BINARY")
    [ "$built" = "$VERSION" ] || die "built version $built does not match $VERSION"
    bash "$SOURCE_DIR/tools/install-icons.sh" "$BUILT_BINARY"
    if [ -d "$APP_DATA/opt" ]; then rm -rf "$APP_DATA/opt"; ok "removed the previous package"; fi
    INSTALLED_PATH=$BIN_DIR/$APP
    APP_DIR=""
}

install_bundle() {
    step "Installing from the bundle"
    APP_DIR=$APP_DATA/opt/$VERSION
    local scratch
    scratch=$(mktemp -d)
    ( cd "$scratch" && "$BUILT_IMAGE" --appimage-extract >/dev/null ) ||
        die "cannot extract $BUILT_IMAGE"
    rm -rf "$APP_DIR"
    mkdir -p "$(dirname "$APP_DIR")"
    mv "$scratch/squashfs-root" "$APP_DIR"
    rm -rf "$scratch"
    check_runtime_compatibility "$APP_DIR/usr"
    mkdir -p "$BIN_DIR"
    cat > "$BIN_DIR/$APP" <<WRAPPER
#!/bin/sh
exec "$APP_DIR/AppRun" "\$@"
WRAPPER
    chmod 755 "$BIN_DIR/$APP"
    # The launcher's Exec line is written from this path.
    INSTALLED_PATH=$BIN_DIR/$APP
    install_icon_and_launcher
}

install_icon_and_launcher() {
    local icon size
    for size in 32 64 128 256; do
        # The package carries one icon per size; older bundles only the 256 one.
        icon=$APP_DIR/usr/share/icons/hicolor/${size}x${size}/apps/$APP.png
        [ -f "$icon" ] || icon=$APP_DIR/$APP.png
        [ -f "$icon" ] || return 0
        install -Dm644 "$icon" "$ICON_DIR/${size}x${size}/apps/$APP.png"
    done
    mkdir -p "$(dirname "$DESKTOP_FILE")"
    cat > "$DESKTOP_FILE" <<DESKTOP
[Desktop Entry]
Type=Application
Name=$APP_LABEL
Comment=$APP_LABEL - talk to Pi over RPC
Exec=$INSTALLED_PATH
Icon=$APP
Terminal=false
Categories=Development;
StartupNotify=true
StartupWMClass=pi-desktop
DESKTOP
    chmod 644 "$DESKTOP_FILE"
    have gtk-update-icon-cache && gtk-update-icon-cache -f -t "$ICON_DIR" >/dev/null 2>&1 || true
    have update-desktop-database && update-desktop-database "$(dirname "$DESKTOP_FILE")" >/dev/null 2>&1 || true
}

version_of_binary() {
    "$1" --version 2>/dev/null | awk '{print $NF}' | head -1 || true
}

report_runtime_failure() {
    local binary=$1 missing
    have ldd || return 0
    # A bundle starts through a wrapper script; its program sits in usr/bin.
    # ldd is run on the program itself: through the AppRun.wrapped link it
    # does not find the bundled libraries.
    if [ -n "$APP_DIR" ] && [ -f "$APP_DIR/usr/bin/$APP" ]; then binary=$APP_DIR/usr/bin/$APP; fi
    missing=$(ldd "$binary" 2>&1 | grep -m4 -E 'not found|version .* not found' || true)
    if [ -n "$missing" ]; then
        say ""
        warn "this system cannot load the installed binary:"
        printf '%s\n' "$missing" | sed 's/^[[:space:]]*/    /'
        # A bundle leaves the Wayland client library to the system, and a
        # server installation does not have it.
        case $missing in
            *libwayland-client*)
                say "  The bundle relies on the system for the Wayland client library. Install it with:"
                say "    $(wayland_client_hint)"
                ;;
        esac
    fi
}

wayland_client_hint() {
    case $PACKAGE_MANAGER in
        apt) printf 'sudo apt-get install libwayland-client0' ;;
        dnf) printf 'sudo dnf install libwayland-client' ;;
        pacman) printf 'sudo pacman -S --needed wayland' ;;
        zypper) printf 'sudo zypper install libwayland-client0' ;;
        *) printf 'the package named libwayland-client0 (Debian, Ubuntu) or libwayland-client (Fedora)' ;;
    esac
}

wayland_client_missing() {
    have ldconfig || return 1
    ! ldconfig -p 2>/dev/null | grep -q 'libwayland-client\.so\.0'
}

write_state() {
    mkdir -p "$(dirname "$STATE_FILE")"
    cat > "$STATE_FILE" <<STATE
{
  "method": "$1",
  "version": "$VERSION",
  "commit": "$COMMIT",
  "installed_at": "$(date -u +%Y-%m-%dT%H:%M:%SZ)",
  "binary": "$INSTALLED_PATH",
  "app_dir": "${APP_DIR:-}",
  "source": "$SOURCE_DIR",
  "cache": "$CACHE",
  "toolchain_owned": $RUST_OWNED
}
STATE
}

# The Pi coding agent, which the app talks to. When it is missing and a person
# is present, the person decides whether Pi's own installer runs; --no-pi skips
# the question. Without a terminal nothing is asked, and the end of the run
# only says that the agent is missing.
pi_found() {
    local found
    found=$(command -v pi 2>/dev/null || true)
    # The app looks in ~/.local/bin and ~/.pi/agent/bin before it searches PATH.
    if [ -z "$found" ] && [ -x "$BIN_DIR/pi" ]; then found=$BIN_DIR/pi; fi
    if [ -z "$found" ] && [ -x "$HOME/.pi/agent/bin/pi" ]; then found=$HOME/.pi/agent/bin/pi; fi
    printf '%s\n' "$found"
}

ask_about_pi() {
    [ "$NO_PI" = 0 ] || return 0
    [ "$DRY_RUN" = 0 ] || return 0
    [ -z "$(pi_found)" ] || return 0
    if [ "$ASSUME_YES" = 1 ] || [ "$BACKGROUND" = 1 ] || ! tty_available; then return 0; fi
    local answer
    answer=$(ask "  $APP_LABEL needs the Pi coding agent (pi.dev), which is not installed. Install it now as well? [Y/n] " y)
    case $answer in
        y|Y|yes|Yes|YES) INSTALL_PI=1 ;;
    esac
}

# Pi's installer reads the script from stdin and its answers from the terminal.
install_pi_cli() {
    step "Installing the Pi coding agent"
    say "  Pi's own installer asks its questions on this terminal."
    trap - ERR
    set +e
    curl -fsSL --max-time 60 https://pi.dev/install.sh | sh
    local rc=$?
    set -e
    trap 'trap_trap $? $LINENO' ERR
    [ "$rc" -eq 0 ] || warn "Pi's installer ended with exit $rc"
}

check_pi_cli() {
    local found
    found=$(pi_found)
    if [ -z "$found" ]; then
        warn "the pi CLI is not installed; $APP_LABEL talks to it over RPC"
        say "    install Pi with its own installer:  curl -fsSL https://pi.dev/install.sh | sh"
        say "    or, with Node.js 22.19 or newer:     npm install -g @earendil-works/pi-coding-agent"
        return 0
    fi
    ok "pi CLI: $found"
}


report() {
    step "Done"
    ok "version $VERSION ($1)"
    ok "launcher $DESKTOP_FILE"
    local run=$APP
    case ":$PATH:" in
        *":$BIN_DIR:"*) ;;
        *) run=$INSTALLED_PATH ;;
    esac
    say ""
    dim "  open it from your applications menu, or run:"
    dim "  $run"
    dim "  update:     rerun this installer with --update"
    dim "  uninstall:  rerun this installer with --uninstall"
}

print_plan() {
    step "Plan"
    say "  version     $VERSION"
    local method_label=$METHOD
    case $METHOD in
        container) method_label="$METHOD ($CONTAINER_IMAGE)" ;;
        native) method_label="$METHOD (built on this computer)" ;;
        package) method_label="$METHOD (self-contained, nothing compiled, no password)" ;;
    esac
    say "  method      $method_label"
    if [ "$METHOD" = package ]; then
        say "  download    $RELEASES_URL/download/v$VERSION/$PACKAGE_FILE ($((PACKAGE_SIZE / 1024 / 1024)) MB)"
        say "  package     $APP_DATA/opt/$VERSION"
    else
        say "  source      ${SOURCE_DIR:-$SRC_DIR/v$VERSION}"
        say "  jobs        $(default_jobs)"
    fi
    say "  cache       $CACHE"
    say "  installs    $BIN_DIR/$APP"
    say "  launcher    $DESKTOP_FILE"
    local pi_label; pi_label=$(pi_found)
    say "  pi CLI      ${pi_label:-not installed: the installer offers to install it}"
    local packages_label='none on the host'
    if [ "$METHOD" = native ]; then packages_label="GTK4 $MIN_GTK+, libadwaita $MIN_LIBADWAITA+"; fi
    say "  packages    $packages_label"
    if [ "$METHOD" = package ]; then
        say "  system      $(distro_name), glibc $(glibc_host) (the package needs ${PACKAGE_GLIBC:-any} or newer${PACKAGE_SYSTEM_LIBS:+ and $PACKAGE_SYSTEM_LIBS from the system})"
        say "  estimate    about a minute"
    else
        say "  system      $(distro_name), GTK4 ${GTK_VERSION:-none}, libadwaita ${LIBADWAITA_VERSION:-none}"
        say "  estimate    4-8 minutes and about 1 GB of disk on a first install"
    fi
    say ""
    say "  dry run: nothing was written."
}

check_disk() {
    local target=$HOME available
    available=$(df -Pk "$target" 2>/dev/null | awk 'NR==2 {print $4}')
    [ -n "$available" ] || return 0
    if [ "$available" -lt "$NEED_KB" ]; then
        die "need about $((NEED_KB / 1024)) MB free in $target, found $((available / 1024)) MB."
    fi
}

check_platform() {
    [ "$(uname -s)" = Linux ] || die "$APP_LABEL installs on Linux only."
    case $ARCH in
        x86_64|aarch64) ;;
        *) warn "untested architecture: $ARCH" ;;
    esac
    have curl || die "curl is required."
    if [ "$METHOD" = package ]; then
        have sha256sum || have shasum || die "sha256sum is required to check the package (package coreutils)."
        check_package_glibc
        check_package_system_libs
    fi
    if [ "$METHOD" != package ]; then have tar || die "tar is required."; fi
    if [ "$METHOD" = container ] && [ "$ARCH" != x86_64 ]; then
        die "the container build produces an x86_64 bundle only; build natively on $ARCH."
    fi
    check_disk
}

detach() {
    if [ "$BACKGROUND" = 0 ] || [ "$DRY_RUN" = 1 ]; then return 0; fi
    if [ ! -f "$0" ]; then
        warn "--background needs the script on disk; saving it is enough:"
        say "    curl -fsSL https://framet-bit.github.io/Pi-Desktop/install.sh -o install.sh && bash install.sh --background"
        BACKGROUND=0
        return 0
    fi
    mkdir -p "$CACHE"
    setsid bash "$0" ${ORIGINAL_ARGS[@]+"${ORIGINAL_ARGS[@]}"} --_child </dev/null >>"$BUILD_LOG" 2>&1 &
    say "building in the background (pid $!); follow it with:"
    say "    tail -f $BUILD_LOG"
    say "when it finishes: $BIN_DIR/$APP --version"
    exit 0
}

run_install() {
    step "$APP_LABEL installer"
    ask_about_pi
    detach
    check_platform
    resolve_version
    read_gtk_versions
    choose_method
    if [ "$DRY_RUN" = 1 ]; then print_plan; exit 0; fi
    check_platform
    if [ "$METHOD" = package ] && package_installed "$VERSION"; then
        ok "version $VERSION is already installed and is the latest release"
        exit 0
    fi
    if [ "$METHOD" = package ]; then
        install_package
    else
        if [ "$METHOD" = native ]; then
            ensure_dependencies
            if [ "$DEPS_ONLY" = 1 ]; then ok "development packages ready"; exit 0; fi
            ensure_rust
        fi
        ensure_source
        if [ "$METHOD" = container ]; then
            build_in_container
            install_bundle container
        else
            build_native
            install_native
        fi
    fi
    local method_name=source
    case $METHOD in
        container) method_name=bundle ;;
        package) method_name=package ;;
    esac
    local reported
    reported=$(version_of_binary "$INSTALLED_PATH")
    if [ "$reported" != "$VERSION" ]; then
        report_runtime_failure "$INSTALLED_PATH"
        # Nothing is recorded: the next run installs again and reports.
        die "the installed binary reports '${reported:-nothing}', expected $VERSION"
    fi
    write_state "$method_name"
    if [ "$INSTALL_PI" = 1 ]; then install_pi_cli; fi
    check_pi_cli
    local origin='compiled here'
    case $METHOD in
        container) origin='built in a container' ;;
        package) origin='prebuilt package' ;;
    esac
    report "$origin"
}

# True when this version was installed from the package and its command runs.
package_installed() {
    local version=$1
    [ -x "$APP_DATA/opt/$version/AppRun" ] &&
        [ "$(sed -n 's/.*"version": *"\([^"]*\)".*/\1/p' "$STATE_FILE" 2>/dev/null)" = "$version" ] &&
        [ "$(version_of_binary "$BIN_DIR/$APP")" = "$version" ]
}

run_status() {
    step "$APP_LABEL status"
    if [ -f "$STATE_FILE" ]; then
        sed 's/^/  /' "$STATE_FILE"
    else
        say "  no install record in $STATE_FILE"
    fi
    say ""
    if [ -x "$BIN_DIR/$APP" ]; then ok "binary $BIN_DIR/$APP"; else warn "no binary at $BIN_DIR/$APP"; fi
    if [ -f "$DESKTOP_FILE" ]; then ok "launcher $DESKTOP_FILE"; else warn "no launcher at $DESKTOP_FILE"; fi
    if [ -d "$CACHE" ]; then ok "cache $(du -sh "$CACHE" 2>/dev/null | cut -f1) in $CACHE"; fi
}

run_uninstall() {
    step "Removing $APP_LABEL"
    local app_dir=""
    if [ -f "$STATE_FILE" ]; then
        app_dir=$(sed -n 's/.*"app_dir": *"\([^"]*\)".*/\1/p' "$STATE_FILE")
    fi
    rm -f "$BIN_DIR/$APP" && ok "removed $BIN_DIR/$APP"
    rm -f "$DESKTOP_FILE" && ok "removed the launcher"
    local size
    for size in 32 64 128 256; do rm -f "$ICON_DIR/${size}x${size}/apps/$APP.png"; done
    ok "removed the icons"
    if [ -d "$DATA_HOME/fonts/$APP" ]; then rm -rf "$DATA_HOME/fonts/$APP"; ok "removed the bundled fonts"; fi
    if [ -n "$app_dir" ] && [ -d "$app_dir" ]; then rm -rf "$(dirname "$app_dir")"; ok "removed the bundle"; fi
    rm -rf "$APP_DATA/rust"
    rmdir "$APP_DATA/opt" 2>/dev/null || true
    if rmdir "$APP_DATA" 2>/dev/null; then ok "removed $APP_DATA"; fi
    rm -f "$STATE_FILE"
    if [ "$PURGE" = 1 ] && [ -d "$CACHE" ]; then
        rm -rf "$CACHE"; ok "removed the build cache"
    elif [ -d "$CACHE" ]; then
        say "  kept the download and build cache in $CACHE (use --purge to remove it)"
    fi
    say "  kept your settings in ${XDG_CONFIG_HOME:-$HOME/.config}/$APP"
    have update-desktop-database && update-desktop-database "$(dirname "$DESKTOP_FILE")" >/dev/null 2>&1 || true
    have gtk-update-icon-cache && gtk-update-icon-cache -f -t "$ICON_DIR" >/dev/null 2>&1 || true
    step "Removed"
}

run_self_test() {
    local failures=0
    trap - ERR
    expect() {
        local label=$1 expected=$2 actual=$3
        if [ "$expected" = "$actual" ]; then printf '  ok   %s\n' "$label"
        else printf '  FAIL %s (expected %s, got %s)\n' "$label" "$expected" "$actual"; failures=$((failures + 1)); fi
    }
    ge() { if version_ge "$1" "$2"; then printf '0\n'; else printf '1\n'; fi; }
    check() {
        local label=$1
        shift
        if "$@"; then printf '  ok   %s\n' "$label"
        else printf '  FAIL %s\n' "$label"; failures=$((failures + 1)); fi
    }
    step "self test"
    expect "version_ge 4.16 >= 4.16" 0 "$(ge 4.16 4.16)"
    expect "version_ge 4.18 >= 4.16" 0 "$(ge 4.18 4.16)"
    expect "version_ge 4.22.5 >= 4.16" 0 "$(ge 4.22.5 4.16)"
    expect "version_ge 4.14.5 < 4.16" 1 "$(ge 4.14.5 4.16)"
    expect "version_ge 4.8.3 < 4.16" 1 "$(ge 4.8.3 4.16)"
    expect "version_ge 1.5 >= 1.5" 0 "$(ge 1.5 1.5)"
    expect "version_ge 1.2.0 < 1.5" 1 "$(ge 1.2.0 1.5)"
    expect "version_ge 10.0 >= 9.9" 0 "$(ge 10.0 9.9)"
    expect "version_ge 1:4.24.2-1 (pacman epoch) >= 4.16" 0 "$(ge 1:4.24.2-1 4.16)"
    expect "numbers_of 1:4.24.2-1" 4.24.2 "$(numbers_of 1:4.24.2-1)"
    expect "numbers_of 1:3.24.4-1 (pacman epoch) < 4.16" 1 "$(ge 1:3.24.4-1 4.16)"
    expect "numbers_of 4.14.5+ds-0ubuntu0.4" 4.14.5 "$(numbers_of 4.14.5+ds-0ubuntu0.4)"
    expect "numbers_of 4.18.6+ds-2" 4.18.6 "$(numbers_of 4.18.6+ds-2)"
    expect "numbers_of 1.7.6-1~deb13u1" 1.7.6 "$(numbers_of 1.7.6-1~deb13u1)"
    expect "numbers_of 4.22.5" 4.22.5 "$(numbers_of 4.22.5)"
    check "gtk_sufficient false for 4.14" bash -c 'GTK_VERSION=4.14.5 LIBADWAITA_VERSION=1.5.0; ! gtk_sufficient'
    check "gtk_sufficient true for 4.18" bash -c 'GTK_VERSION=4.18.5 LIBADWAITA_VERSION=1.7.0; gtk_sufficient'
    check "gtk_sufficient false when libadwaita is old" bash -c 'GTK_VERSION=4.18.5 LIBADWAITA_VERSION=1.2; ! gtk_sufficient'
    check "gtk_sufficient false when missing" bash -c 'GTK_VERSION="" LIBADWAITA_VERSION=""; ! gtk_sufficient'
    check "default_jobs is at least 2" bash -c '[ "$(default_jobs)" -ge 2 ]'
    check "default_jobs honours --jobs" bash -c 'JOBS=3; [ "$(default_jobs)" = 3 ]'
    check "glibc 2.39 fits a 2.43 host" bash -c 'glibc_compatible 2.39 2.43'
    check "glibc 2.43 fits a 2.43 host" bash -c 'glibc_compatible 2.43 2.43'
    check "glibc 2.44 does not fit a 2.43 host" bash -c '! glibc_compatible 2.44 2.43'
    check "missing requirement always fits" bash -c 'glibc_compatible "" 2.43'
    expect "json_field reads a quoted field" 4.18.6 "$(json_field '{"gtk4": "4.18.6", "size": 43}' gtk4)"
    expect "json_field reads a numeric field" 43 "$(json_field '{"gtk4": "4.18.6", "size": 43}' size)"
    expect "json_field reads across lines" a9b8 "$(json_field $'{"sha256":\n  "a9b8"}' sha256)"
    expect "json_field is empty for null" "" "$(json_field '{"glibc_required": null}' glibc_required)"
    expect "json_field is empty when absent" "" "$(json_field '{"size": 1}' missing)"
    trap 'trap_trap $? $LINENO' ERR
    say ""
    if [ "$failures" = 0 ]; then ok "all checks passed"; return 0; fi
    die "$failures check(s) failed"
}

usage() {
    cat <<'USAGE'
Pi Desktop installer: installs Pi Desktop into the current user's home.

  curl -fsSL https://framet-bit.github.io/Pi-Desktop/install.sh | bash
  curl -fsSL ... | bash -s -- --update
  curl -fsSL ... | bash -s -- --uninstall

By default the release's self-contained package is downloaded: nothing is
compiled and no password is needed.

Options:
  --version X.Y.Z   install a specific release instead of the latest one
  --update          same as a plain run: install the latest release
  --from-source     build on this computer instead of downloading the package
  --no-pi           do not offer to install the Pi coding agent
  --from PATH       build a local checkout instead of downloading a release
  --container       with --from-source: build inside a rootless podman container
  --deps-only       with --from-source: install the build dependencies and stop
  --jobs N          compiler parallelism (default: half the cores, 2 to 8)
  --no-sudo         never call sudo; print the commands instead
  --background      detach a build and print the log path
  --dry-run         print the plan and write nothing
  --yes             accept defaults; never prompt
  --uninstall       remove the app, keeping configuration and cache
  --purge           with --uninstall: also remove the download and build cache
  --status          report what is installed
  --self-test       check the installer's own helpers
  --verbose         stream the complete compiler output
USAGE
}

export SELF_TEST MIN_GTK MIN_LIBADWAITA MIN_RUST
export -f version_ge numbers_of gtk_sufficient default_jobs glibc_compatible

ORIGINAL_ARGS=("$@")

while [ $# -gt 0 ]; do
    case $1 in
        --version) VERSION=${2:-}; shift 2 ;;
        --from) FROM_DIR=${2:-}; WANT_SOURCE=1; shift 2 ;;
        --from-source) WANT_SOURCE=1; shift ;;
        --no-pi) NO_PI=1; shift ;;
        --jobs|-j) JOBS=${2:-}; shift 2 ;;
        --update) ACTION=install; shift ;;
        --container) WANT_CONTAINER=1; WANT_SOURCE=1; shift ;;
        --deps-only) DEPS_ONLY=1; shift ;;
        --no-sudo) NO_SUDO=1; shift ;;
        --background) BACKGROUND=1; shift ;;
        --dry-run) DRY_RUN=1; shift ;;
        --yes|-y) ASSUME_YES=1; shift ;;
        --uninstall|--remove) ACTION=uninstall; shift ;;
        --purge) PURGE=1; shift ;;
        --status) ACTION=status; shift ;;
        --self-test) SELF_TEST=1; shift ;;
        --verbose) VERBOSE=1; shift ;;
        --_child) BACKGROUND=0; ASSUME_YES=1; VERBOSE=0; shift ;;
        -h|--help) usage; exit 0 ;;
        *) die "unknown option: $1 (see --help)" ;;
    esac
done

if [ -n "$VERSION" ]; then VERSION=${VERSION#v}; fi
PACKAGE_MANAGER=$(detect_package_manager)
read_distro

if [ "$SELF_TEST" = 1 ]; then run_self_test; exit 0; fi

case $ACTION in
    install) run_install ;;
    status) run_status ;;
    uninstall) run_uninstall ;;
esac

exit 0
