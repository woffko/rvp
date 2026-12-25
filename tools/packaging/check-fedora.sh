#!/bin/bash
# Checks RVP's AppImage on Fedora, run as root inside a container of it
# (CI: fedora:44):
#
#   docker run --rm -v "$PWD:/src:ro" fedora:44 \
#       bash /src/tools/packaging/check-fedora.sh /src/packages /src/testdata/media
#
# Issue #3: the AppImage asked for libbz2.so.1.0 and libjpeg.so.8, which
# are Debian's and Ubuntu's names, and did not start there. The container
# gets the libraries a Fedora Workstation installs by itself (LIBRARIES;
# never add one here only because RVP asks for it: look first whether the
# Workstation has it), then every library the AppImage's files load must
# resolve, and the functional self-test must pass under Xvfb: software
# OpenGL, no sound, no session bus. The AppImage is extracted, as a
# container has no FUSE. Arguments: the folder with RVP-*-x86_64.AppImage
# and testdata/media (fixture-60s.mkv, fixture-3s.mkv).
set -u
packages=$1
fixtures=$2
failures=0

check() {
    # check <name> <PASS|FAIL> [detail]
    echo "check $1=$2 ${3:-}"
    [ "$2" = PASS ] || failures=$((failures + 1))
}

LIBRARIES="libX11 libX11-xcb libXext libXfixes libXrandr libXv libxcb libxkbcommon libxkbcommon-x11
    libva libvdpau vulkan-loader lcms2 libacl nettle gnutls libwebp pulseaudio-libs alsa-lib gtk3 fribidi
    libbrotli libglvnd-egl libglvnd-glx mesa-dri-drivers mesa-libEGL mesa-libGL libwayland-client
    libwayland-cursor libwayland-egl fontconfig freetype harfbuzz krb5-libs lz4-libs xz-libs libzstd libdrm"
. /etc/os-release
echo "system: $PRETTY_NAME"
# shellcheck disable=SC2086
if ! dnf -y -q --setopt=install_weak_deps=False --setopt=tsflags=nodocs install \
    $LIBRARIES dejavu-sans-fonts xorg-x11-server-Xvfb findutils > /tmp/dnf.log 2>&1; then
    # A container of one user (no root's other users to give files to)
    # fails a few packages RVP does not need; the checks below decide.
    echo "dnf: $(grep -m1 -i 'failed' /tmp/dnf.log)"
fi

cd /tmp || exit 1
image=$(ls "$packages"/RVP-*-x86_64.AppImage)
"$image" --appimage-extract > /dev/null 2>&1
root=/tmp/squashfs-root
[ -x "$root/AppRun" ] || { check appimage_extracted FAIL "$image"; exit 1; }

# As check-deb.sh's: vs-mlrt needs NVIDIA's library, which RVP downloads on
# request, and Python's extension modules take their symbols from the
# interpreter. _crypt (libcrypt.so.1) is a module nothing of RVP's imports.
missing=$( {
    find "$root/usr/bin" -type f -perm -u+x -not -name '*.so*' -not -path '*/vs-mlrt/*' -exec ldd -r {} \;
    find "$root" -name '*.so*' -type f -not -path '*/vs-mlrt/*' -not -name '_crypt.*' |
        while read -r library; do
            case $library in
                */python/lib/python3*) LD_LIBRARY_PATH=$root/usr/lib ldd "$library" ;;
                *) LD_LIBRARY_PATH=$root/usr/lib ldd -r "$library" ;;
            esac
        done
} 2>&1 | grep -E 'not found|undefined symbol' | sort -u | tr -s ' \t' ' ' | tr '\n' ';')
if [ -z "$missing" ]; then
    check libraries_resolve PASS "$(find "$root" -name '*.so*' -type f | wc -l) libraries"
else
    check libraries_resolve FAIL "$missing"
fi

work=$(mktemp -d)
mkdir -p "$work/config" "$work/state" "$work/run"
chmod 700 "$work/run"
echo '{ "ipc-server": "" }' > "$work/config/settings.json"
Xvfb :77 -screen 0 1920x1080x24 > "$work/xvfb.log" 2>&1 &
xvfb=$!
sleep 2
DISPLAY=:77 QT_QPA_PLATFORM=xcb LIBGL_ALWAYS_SOFTWARE=1 XDG_RUNTIME_DIR=$work/run \
    RVP_CONFIG_DIR=$work/config RVP_STATE_DIR=$work/state \
    timeout 300 "$root/AppRun" --selftest --instance=check-fedora --mpv-options=ao=null "--out=$work/out" \
    "$fixtures/fixture-60s.mkv" "$fixtures/fixture-3s.mkv" > "$work/selftest.log" 2>&1
code=$?
kill "$xvfb"
grep '=FAIL' "$work/selftest.log"
if [ "$code" -eq 0 ]; then
    check appimage_selftest PASS "$(grep -c '=PASS' "$work/selftest.log") checks"
else
    tail -20 "$work/selftest.log"
    check appimage_selftest FAIL "exit $code"
fi
echo "failures=$failures"
[ "$failures" -eq 0 ]
