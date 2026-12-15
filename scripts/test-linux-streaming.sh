#!/usr/bin/env bash
# OBS Studio 30 (Ubuntu 24.04), obs-plugins, PulseAudio, Xvfb, ffmpeg and Python 3.
# The only recorder is a separate OBS inside a loopback-only network namespace.
set -euo pipefail
if [[ ${1:-} != --isolated ]];then
  cd "$(dirname "$0")/.."
  for cmd in obs pactl pulseaudio python3 xvfb-run ffmpeg ffprobe ip unshare ss; do
    command -v "$cmd" >/dev/null || { echo "Missing $cmd" >&2;exit 1; }
  done
  HYPEWAVE_LAB_EXE=$(cargo test --locked --manifest-path src-tauri/Cargo.toml --bin hypewave \
    --no-run --message-format=json | python3 -c '
import sys,json
tests = []
for line in sys.stdin:
    job = json.loads(line)
    if job.get("message",{}).get("rendered"):
        print(job["message"]["rendered"],file=sys.stderr)
    if job.get("executable") and job["target"]["name"]=="hypewave" and job["profile"].get("test"):
        tests.append(job["executable"])
assert len(tests)==1
print(tests[0])')
  export HYPEWAVE_LAB_EXE
  HYPEWAVE_ORIGINAL_NETNS=$(readlink /proc/self/ns/net)
  export HYPEWAVE_ORIGINAL_NETNS
  exec timeout -k 5 90 unshare -Urn -- xvfb-run -a -s "-screen 0 1400x960x24 -nolisten tcp" \
    bash scripts/test-linux-streaming.sh --isolated
fi
[[ -x ${HYPEWAVE_LAB_EXE:?} && $(readlink /proc/self/ns/net) != "${HYPEWAVE_ORIGINAL_NETNS:?}" ]]
[[ $(ip -o link show | cut -d: -f2 | xargs) == "lo" ]] || { echo "No network isolation"; exit 1; }
ip link set lo up
testdir=$(mktemp -d /tmp/hypewave-test-obs-XXXXXXXX)
export HYPEWAVE_OBS_TEST="$testdir"
export HOME="$testdir" XDG_RUNTIME_DIR="$testdir" XDG_CONFIG_HOME="$testdir/config"
export XDG_DATA_HOME="$testdir/data" XDG_CACHE_HOME="$testdir/cache" XDG_SESSION_TYPE=x11
export PULSE_RUNTIME_PATH="$testdir/pulse" PULSE_STATE_PATH="$testdir/state"
export PULSE_COOKIE="$testdir/cookie" PULSE_CLIENTCONFIG="$testdir/client.conf"
export PULSE_SERVER="unix:$testdir/pulse/native" PIPEWIRE_REMOTE="hypewave-test-no-pipewire"
export DBUS_SESSION_BUS_ADDRESS="unix:path=$testdir/no-bus" DBUS_SYSTEM_BUS_ADDRESS="unix:path=$testdir/no-bus"
unset WAYLAND_DISPLAY
mkdir -m 700 "$PULSE_RUNTIME_PATH" "$PULSE_STATE_PATH" "$testdir/records"
printf '%s\n' 'autospawn = no' > "$PULSE_CLIENTCONFIG"
modules=()
if [[ -n ${HYPEWAVE_TEST_MODULE_DIR:-} ]];then modules+=(--dl-search-path="$HYPEWAVE_TEST_MODULE_DIR");fi
pulseaudio --daemonize=no --use-pid-file=no --exit-idle-time=-1 --disable-shm "${modules[@]}" \
    -n -L "module-native-protocol-unix socket=$PULSE_RUNTIME_PATH/native auth-cookie=$PULSE_COOKIE" > "$testdir/pulse.log" 2>&1 &
pulse_id=$!
obs_id=
finish(){
 if [[ -n "$obs_id" ]];then
   kill -TERM "$obs_id" 2>/dev/null || :
   wait "$obs_id" || :
 fi
 kill "$pulse_id" 2>/dev/null || :
 wait "$pulse_id" || :
 if [[ $testdir == /tmp/hypewave-test-obs-???????? && -d $testdir && ! -L $testdir ]];then
   rm -rf -- "$testdir"
 fi
}
trap finish EXIT
for i in {1..100};do [[ -S "$PULSE_RUNTIME_PATH/native" ]] && break; sleep 0.05;done
if ! pactl info >/dev/null; then grep -v "system bus" "$testdir/pulse.log"|tail -10;exit 1;fi
for n in 1 2;do
 name="hypewave_cable_${n}_27_99"
 pactl load-module module-null-sink "sink_name=${name}_sink" "sink_properties='device.description=\"HYPEWave Cable $n\"'" rate=48000 channels=2 channel_map=front-left,front-right
 pactl load-module module-remap-source "source_name=${name}_source" "master=${name}_sink.monitor" "source_properties='device.description=\"HYPEWave Cable $n\"'" rate=48000 channels=2 channel_map=front-left,front-right
done
pactl list short sources
usercfg="$XDG_CONFIG_HOME/obs-studio"
mkdir -p "$usercfg/basic/profiles/Lab" "$usercfg/basic/scenes"
cat > "$usercfg/global.ini" <<EOF
[General]
FirstRun=true
LastVersion=50332160
Pre19Defaults=false
Language=en-US
[Basic]
Profile=Lab
ProfileDir=Lab
SceneCollection=HYPEWave Lab
SceneCollectionFile=Lab
[BasicWindow]
PreviewEnabled=false
WarnBeforeStartingStream=true
[OBSWebSocket]
FirstLoad=false
ServerEnabled=true
ServerPort=47193
AlertsEnabled=false
AuthRequired=true
ServerPassword=local-fixture
EOF
cp "$usercfg/global.ini" "$usercfg/user.ini"
cat > "$usercfg/basic/profiles/Lab/basic.ini" <<EOF
[General]
Name=Lab
[Video]
BaseCX=320
BaseCY=240
OutputCX=320
OutputCY=240
FPSCommon=10
FPSType=0
[Audio]
SampleRate=48000
ChannelSetup=Stereo
[Output]
Mode=Advanced
[AdvOut]
TrackIndex=1
RecType=Standard
RecFilePath=$testdir/records
RecFormat=mkv
RecFormat2=mkv
RecEncoder=obs_x264
RecTracks=3
RecAudioEncoder=ffmpeg_aac
Encoder=obs_x264
[SimpleOutput]
FilePath=$testdir/records
RecFormat=mkv
RecTracks=3
RecQuality=Small
RecEncoder=x264
EOF
cat > "$usercfg/basic/scenes/Lab.json" <<EOF
{"name":"HYPEWave Lab","current_scene":"Blank","current_program_scene":"Blank","scene_order":[{"name":"Blank"}],"sources":[{"name":"Blank","id":"scene","settings":{"items":[]}}],"AuxAudioDevice1":{"name":"Lab Live","id":"pulse_input_capture","settings":{"device_id":"hypewave_cable_1_27_99_source"},"mixers":63,"volume":1.0,"muted":false},"AuxAudioDevice2":{"name":"Lab Replay","id":"pulse_input_capture","settings":{"device_id":"hypewave_cable_2_27_99_source"},"mixers":63,"volume":1.0,"muted":false}}
EOF
if [[ -n ${HYPEWAVE_LAB_EMPTY:-} ]];then
  printf '%s\n' '{"name":"HYPEWave Lab","current_scene":"Blank","current_program_scene":"Blank","scene_order":[{"name":"Blank"}],"sources":[{"name":"Blank","id":"scene","settings":{"items":[]}}]}' >"$usercfg/basic/scenes/Lab.json"
fi
obs --multi --disable-shutdown-check --disable-updater --profile Lab --collection 'HYPEWave Lab' >"$testdir/obs.log" 2>&1 &
obs_id=$!
for i in {1..150};do
 if ! kill -0 "$obs_id" 2>/dev/null;then break; fi
 if ss -lnt | grep -q ':47193 '; then echo "OBS server ready";break;fi
 sleep 0.1
done
if ! ss -lnt | grep -q ':47193 ';then tail -25 "$testdir/obs.log"; exit 1;fi
"$HYPEWAVE_LAB_EXE" obs::route_tests::isolated_obs_records_live_and_clean_feeds \
  --exact --ignored --nocapture || { tail -25 "$testdir/obs.log";exit 1; }
for _ in {1..160};do grep -q 'Recording Stop' "$testdir/obs.log" && break;sleep .1;done
python3 - "$testdir/records" <<'PY'
import array, json, math, statistics, subprocess, sys
from pathlib import Path
files = list(Path(sys.argv[1]).glob("*.mkv"))
assert len(files) == 1, files
file = files[0]
tracks=json.loads(subprocess.check_output(["ffprobe","-v","error","-select_streams","a","-show_entries","stream=codec_name,sample_rate,channels","-of","json",file]))["streams"]
assert len(tracks)==2, tracks
print("OBS file",file.stat().st_size,"bytes", tracks)
n = 4800
def energy(samples, hz):
    kernel=[complex(math.cos(t),math.sin(t)) for t in (2*math.pi*hz*i/48000 for i in range(n))]
    windows = [abs(sum(v*k for v,k in zip(samples[j:j+n],kernel)))*2/n for j in range(n*4,len(samples)-n*4,n)]
    assert len(windows)>=12, len(windows)
    return statistics.median(windows)
values=[]
for i in range(2):
    assert tracks[i]["channels"]==2
    frames = array.array("f",subprocess.check_output(["ffmpeg","-v","error","-i",file,"-map",f"0:a:{i}","-ar","48000","-ac","2","-f","f32le","-"]))
    levels=[(energy(frames[channel::2],440),energy(frames[channel::2],880)) for channel in (0,1)]
    values.append(levels)
    print("Track",i+1,"duration",round(len(frames)/96000,3),"s | 440 Hz voice, 880 Hz music per channel",levels)
for live,clean in zip(*values):
    assert min(live)>0.005 and clean[0]>0.005, "Unexpected silence"
    assert 0.75<clean[0]/live[0]<1.25, "Voice level differs unexpectedly"
    assert clean[1]<live[1]*0.01, "Music in replay"
print("Verified both stereo channels. Voice on both tracks and over 40 dB music rejection on track 2.")
PY
