#!/usr/bin/env bash
# Linux release integration test. Only generated audio and an empty virtual desktop
# audio session enter the namespace. Never fall back to the host's audio server.
set -euo pipefail
board=$(realpath -e -- "${1:?Pass the three-pad Chimes.hypewave file}")
cd "$(dirname "$0")/.."
args=(--manifest-path src-tauri/Cargo.toml --release --locked --no-default-features --message-format=json)
executable() {
  python3 -c 'import sys,json
artifacts=[m["executable"] for m in map(json.loads,sys.stdin) if m.get("executable") and m.get("reason")=="compiler-artifact"]
if len(artifacts)!=1: sys.exit("Expected one test executable")
print(artifacts[0])'
}
tests=$(cargo test "${args[@]}" --lib --no-run | executable)
probe=$(cargo build "${args[@]}" --example probe | executable)
# The optional prefixes support a private staging area for unpacked distro packages.
pw=${HYPEWAVE_TEST_PIPEWIRE_PREFIX:-/usr}
pa=${HYPEWAVE_TEST_PULSE_PREFIX:-/usr}
arch=$(gcc -print-multiarch)
test -x "$pw/bin/pipewire-pulse" && test -x "$pw/bin/wireplumber" && test -x "$pa/bin/pactl" ||
  { echo "Install PipeWire, pipewire-pulse, WirePlumber and pactl for this test." >&2; exit 1; }
timeout 90s bwrap --unshare-all --die-with-parent --new-session --clearenv \
  --proc /proc --tmpfs /dev --dir /dev/shm --tmpfs /tmp --dir /run \
  --dev-bind /dev/null /dev/null --dev-bind /dev/zero /dev/zero --dev-bind /dev/urandom /dev/urandom \
  --ro-bind /usr /usr --symlink usr/lib /lib --symlink usr/lib64 /lib64 --symlink usr/bin /bin \
  --ro-bind /etc /etc --ro-bind "$pw" /pw --ro-bind "$pa" /pulse \
  --ro-bind "$tests" /opt/test --ro-bind "$probe" /opt/probe --ro-bind "$board" /opt/Chimes.hypewave \
  --chdir /tmp --setenv HOME /tmp --setenv PATH /usr/bin:/bin --setenv ARCH "$arch" \
  dbus-run-session -- /bin/bash -s <<'SANDBOX'
set -euo pipefail
test ! -e /dev/snd
export PATH=/pw/bin:/pulse/bin:/usr/bin:/bin LD_LIBRARY_PATH="/pw/lib/$ARCH:/pulse/lib/$ARCH:/pulse/lib/$ARCH/pulseaudio"
export HOME=/tmp/user XDG_RUNTIME_DIR=/tmp/hypewave-test-pw
mkdir -m 700 "$HOME" "$XDG_RUNTIME_DIR"
export SPA_PLUGIN_DIR="/pw/lib/$ARCH/spa-0.2" PIPEWIRE_MODULE_DIR="/pw/lib/$ARCH/pipewire-0.3"
export PIPEWIRE_CONFIG_DIR=/pw/share/pipewire XDG_DATA_DIRS=/pw/share:/usr/share
export WIREPLUMBER_DATA_DIR=/pw/share/wireplumber
# WirePlumber 0.4's Bluetooth monitor needs a system logind service.
if [[ -d $WIREPLUMBER_DATA_DIR/main.lua.d ]]; then
  export WIREPLUMBER_MODULE_DIR="/pw/lib/$ARCH/wireplumber-0.4"
  export WIREPLUMBER_CONFIG_DIR=/tmp/policy
  cp -r "$WIREPLUMBER_DATA_DIR" "$WIREPLUMBER_CONFIG_DIR"
  sed -i '/name = bluetooth.lua,/d' /tmp/policy/wireplumber.conf
  printf '%s\n' 'alsa_monitor.enabled = false' 'v4l2_monitor.enabled = false' 'libcamera_monitor.enabled = false' > /tmp/policy/main.lua.d/80-virtual.lua
fi
export PULSE_SERVER="unix:$XDG_RUNTIME_DIR/pulse/native"
export HYPEWAVE_TEST_PACTL=/pulse/bin/pactl HYPEWAVE_TEST_BOARD=/opt/Chimes.hypewave
pipewire >/tmp/core.log 2>&1 &
trap 'if (( $? != 0 )); then tail -n 10 /tmp/*.log; fi' EXIT
for i in {1..60}; do [[ -S $XDG_RUNTIME_DIR/pipewire-0 ]] && break; sleep 0.1; done
test -S "$XDG_RUNTIME_DIR/pipewire-0"
wireplumber >/tmp/policy.log 2>&1 &
manager=$!
pipewire-pulse >/tmp/pulse.log 2>&1 &
for i in {1..60}; do [[ -S $XDG_RUNTIME_DIR/pulse/native ]] && break; sleep 0.1; done
sleep 1
kill -0 "$manager"
pactl info | grep 'Server Name'
timeout 38s /opt/test isolated_audio_server --ignored --nocapture
pactl load-module module-null-sink sink_name=test_only rate=48000 channels=2 format=float32le >/dev/null
sleep 0.5
timeout 35s /opt/probe --own-process
SANDBOX
