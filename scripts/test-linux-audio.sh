#!/usr/bin/env bash
# Integration test for a dedicated local PulseAudio instance, never the desktop's server.
set -euo pipefail
cd "$(dirname "$0")/.."
command -v pulseaudio >/dev/null
export HYPEWAVE_TEST_PACTL
HYPEWAVE_TEST_PACTL=$(command -v pactl)
work=$(mktemp -d /tmp/hypewave-test-XXXXXXXX)
pid=
finish_test() {
  if [[ -n $pid ]]; then
    kill "$pid" 2>/dev/null || true
    wait "$pid" 2>/dev/null || true
  fi
  if [[ $work == /tmp/hypewave-test-???????? && -d $work && ! -L $work ]]; then
    rm -rf -- "$work"
  fi
}
trap finish_test EXIT
export XDG_RUNTIME_DIR="$work" PULSE_RUNTIME_PATH="$work/pulse" PULSE_STATE_PATH="$work/state"
export PULSE_COOKIE="$work/cookie" PULSE_CLIENTCONFIG="$work/client.conf"
export PULSE_SERVER="unix:$work/pulse/native" PIPEWIRE_REMOTE="hypewave-test-no-wire"
# The empty test daemon needs only its private Unix socket. It must not
# compete for the real session's org.PulseAudio1 name.
export DBUS_SESSION_BUS_ADDRESS="unix:path=$work/no-session-bus" DBUS_SYSTEM_BUS_ADDRESS="unix:path=$work/no-system-bus"
mkdir -m 700 "$PULSE_RUNTIME_PATH" "$PULSE_STATE_PATH"
printf '%s\n' 'autospawn = no' > "$PULSE_CLIENTCONFIG"
desktop=(--locked --manifest-path src-tauri/Cargo.toml)
if [[ ${HYPEWAVE_TEST_RELEASE:-0} == 1 ]]; then
  desktop+=(--release)
fi
engine=("${desktop[@]}" --no-default-features)
if (( $# == 0 )); then
  export HYPEWAVE_TEST_BOARD="$work/Chimes.hypewave"
  cargo run "${engine[@]}" --example soundboard -- "$HYPEWAVE_TEST_BOARD"
else
  export HYPEWAVE_TEST_BOARD
  HYPEWAVE_TEST_BOARD=$(realpath -e -- "$1")
fi
modules=()
if [[ -n ${HYPEWAVE_TEST_MODULE_DIR:-} ]]; then
  modules+=(--dl-search-path="$HYPEWAVE_TEST_MODULE_DIR")
fi
pulseaudio --daemonize=no --use-pid-file=no --exit-idle-time=-1 --disable-shm "${modules[@]}" \
  -n -L "module-native-protocol-unix socket=$PULSE_RUNTIME_PATH/native auth-cookie=$PULSE_COOKIE" \
  > "$work/daemon.log" 2>&1 &
pid=$!
for i in {1..50}; do
  if [[ -S $PULSE_RUNTIME_PATH/native ]]; then break; fi
  sleep 0.1
done
if ! "$HYPEWAVE_TEST_PACTL" --server "$PULSE_SERVER" info >/dev/null; then
  cat "$work/daemon.log" >&2
  exit 1
fi
cargo test "${engine[@]}" --lib isolated_audio_server -- --ignored --nocapture
cargo test "${desktop[@]}" --bin hypewave real_cables -- --ignored --nocapture
