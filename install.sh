#!/bin/sh
# install.sh — install RMTimeline on a reMarkable Paper Pro (or rM2).
#
# Expects: developer mode enabled, XOVI + appload already installed
# (via `vellum add xovi appload`). Downloads the latest GitHub release,
# verifies sha256, drops the app into /home/root/xovi/exthome/appload/rmtimeline/.
#
# Usage on the device (via SSH):
#   wget -qO- https://github.com/georgepauna/RMTimeline/releases/latest/download/install.sh | sh
#
# Re-running upgrades to the latest release in place.

set -eu

OWNER="georgepauna"
REPO="RMTimeline"
APP_ID="rmtimeline"
RELEASE_BASE="https://github.com/${OWNER}/${REPO}/releases/latest/download"
APPLOAD_HOME="/home/root/xovi/exthome/appload"
APP_DIR="${APPLOAD_HOME}/${APP_ID}"

# ───── prereq checks ────────────────────────────────────────────────────────

if [ ! -f /home/root/xovi/xovi.so ]; then
    cat <<EOF >&2
RMTimeline needs XOVI installed first.

  vellum add xovi appload
  /home/root/xovi/rebuild_hashtable
  /home/root/xovi/start

See https://github.com/asivery/xovi for details.
EOF
    exit 1
fi

if [ ! -f /home/root/xovi/extensions.d/appload.so ]; then
    cat <<EOF >&2
RMTimeline needs the appload extension installed first.

  vellum add appload

See https://github.com/asivery/rm-appload for details.
EOF
    exit 1
fi

# ───── download + verify ────────────────────────────────────────────────────

TMPDIR=$(mktemp -d /tmp/rmtimeline-install.XXXXXX)
trap 'rm -rf "$TMPDIR"' EXIT
cd "$TMPDIR"

echo "Fetching release manifest..."
wget --no-check-certificate -q "${RELEASE_BASE}/SHASUMS256.txt" -O SHASUMS256.txt
if [ ! -s SHASUMS256.txt ]; then
    echo "ERROR: could not download SHASUMS256.txt from ${RELEASE_BASE}" >&2
    exit 1
fi

# SHASUMS format: "<sha256>  <filename>" — one per release artifact.
# We expect at least the tarball.
TARBALL=$(awk '/rmtimeline-.*-aarch64\.tar\.gz/ { print $2; exit }' SHASUMS256.txt)
if [ -z "${TARBALL:-}" ]; then
    echo "ERROR: SHASUMS256.txt has no rmtimeline tarball entry:" >&2
    cat SHASUMS256.txt >&2
    exit 1
fi

echo "Downloading ${TARBALL}..."
wget --no-check-certificate -q "${RELEASE_BASE}/${TARBALL}" -O "${TARBALL}"

echo "Verifying sha256..."
# Filter SHASUMS to only the entry for our tarball, then check.
grep " ${TARBALL}$" SHASUMS256.txt > SHASUMS.filtered
if ! sha256sum -c SHASUMS.filtered >/dev/null 2>&1; then
    echo "ERROR: sha256 verification failed for ${TARBALL}" >&2
    sha256sum -c SHASUMS.filtered >&2 || true
    exit 1
fi
echo "  ok"

# ───── stop any old backend ─────────────────────────────────────────────────

# appload keeps the backend process alive across app close/reopen, so on
# upgrade we must kill the old binary so appload spawns the new one on next launch.
if [ -d "${APP_DIR}/backend" ]; then
    PIDS=$(pidof entry 2>/dev/null || true)
    for PID in $PIDS; do
        # Confirm it's actually our backend by checking the cmdline.
        if grep -q "${APP_DIR}/backend/entry" "/proc/${PID}/cmdline" 2>/dev/null; then
            kill -9 "$PID" 2>/dev/null || true
        fi
    done
fi

# ───── install ──────────────────────────────────────────────────────────────

echo "Installing to ${APP_DIR}..."
mkdir -p "$APPLOAD_HOME"
rm -rf "$APP_DIR"
cd "$APPLOAD_HOME"
tar -xzf "${TMPDIR}/${TARBALL}"
chmod +x "${APP_DIR}/backend/entry"

echo ""
echo "Installed. Open xochitl's AppLoad menu in the sidebar to launch RMTimeline."
echo "Original .rm files are backed up to <page>.rm.rmtimeline.bak on first edit."
