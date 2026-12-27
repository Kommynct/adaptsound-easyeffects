#!/usr/bin/env bash
# Run from the checkout after cargo build --release. Never touch desktop services.
set -euo pipefail
root=$(mktemp -d)
export XDG_RUNTIME_DIR="$root/runtime" XDG_CONFIG_HOME="$root/config" HOME="$root"
export XDG_STATE_HOME="$root/state" XDG_CACHE_HOME="$root/cache" XDG_DATA_HOME="$root/data"
export PIPEWIRE_RUNTIME_DIR="$XDG_RUNTIME_DIR" DBUS_SYSTEM_BUS_ADDRESS="unix:path=$root/no-system"
export QT_QPA_PLATFORM=offscreen GIO_USE_VFS=local
unset PIPEWIRE_REMOTE WAYLAND_DISPLAY DISPLAY PIPEWIRE_CONFIG_DIR PIPEWIRE_CONFIG_NAME WIREPLUMBER_CONFIG_DIR
mkdir -m700 -p "$XDG_RUNTIME_DIR" "$root"/config/{pipewire/pipewire.conf.d,wireplumber/wireplumber.conf.d,easyeffects/db} "$root"/state/adaptsound
cat > "$root/config/pipewire/pipewire.conf.d/99-null.conf" <<'CONF'
context.objects = [
 { factory = adapter
   args = { factory.name = support.null-audio-sink node.name = adaptsound_null
            media.class = Audio/Sink audio.position = "FL,FR" node.always-process = true }
 }
]
CONF
cat > "$root/config/wireplumber/wireplumber.conf.d/99-disable.conf" <<'CONF'
wireplumber.profiles = {
  main = { hardware.audio = disabled hardware.bluetooth = disabled hardware.video-capture = disabled }
}
CONF
exec dbus-run-session -- bash -euo pipefail <<'INNER'
bin="$PWD/target/release/adaptsound"
db="$XDG_CONFIG_HOME/easyeffects/db"
pipewire > "$HOME/pw.log" 2>&1 & server=$!
trap 'kill ${ee:-} ${wp:-} "$server" 2>/dev/null || true' EXIT
sleep .4
wireplumber > "$HOME/wp.log" 2>&1 & wp=$!
sleep .8
wpctl inspect @DEFAULT_AUDIO_SINK@ | grep node.name | grep adaptsound_null
if "$bin" check; then exit 1; fi
# Only the missing card, route and profile are fixtures. Links, format, gains,
# service IPC and the stream are real, confined to this private null graph.
export REAL_DUMP=$(command -v pw-dump)
mkdir "$HOME/bin"
printf '#!%s\n' "$(command -v bash)" > "$HOME/bin/pw-dump"
cat >>"$HOME/bin/pw-dump" <<'EOF'
"$REAL_DUMP" "$@" | jq --unbuffered -c '
if any(.[]; .info.props["node.name"]=="adaptsound_null") then
 map(if .info.props["node.name"]=="adaptsound_null" then
 .info.props += {"card.profile.device":1,"device.id":55555} else . end)
 + [{"type":"PipeWire:Interface:Device","id":55555,"info":{"props":{"device.api":"alsa","object.serial":55555},
 "params":{"Profile":[{"name":"stereo"}],"Route":[{"device":1,"direction":"Output","name":"phones",
 "props":{"channelMap":["FL","FR"],"mute":false,"channelVolumes":[1,1]}}]}}}]
else . end'
EOF
chmod +x "$HOME/bin/pw-dump"
export PATH="$HOME/bin:$PATH"
wpctl set-volume @DEFAULT_AUDIO_SINK@ 43%
"$bin" check
wpctl get-volume @DEFAULT_AUDIO_SINK@ | grep 0.43
wpctl set-mute @DEFAULT_AUDIO_SINK@ 1
if "$bin" check; then exit 1; fi
wpctl get-volume @DEFAULT_AUDIO_SINK@ | grep MUTED
wpctl set-mute @DEFAULT_AUDIO_SINK@ 0
cat >"$db/easyeffectsrc" <<'EOF'
[StreamOutputs]
plugins=equalizer#0,limiter#0,equalizer#2
blocklist=example
EOF
cat >"$db/equalizerrc" <<'EOF'
[soe][Equalizer#0]
inputGain=-3
[soe][Equalizer#2]
viewLeftChannel=false
EOF
cp "$db/easyeffectsrc" "$HOME/original"
cp "$db/equalizerrc" "$HOME/old"
python3 - <<'PY'
import os,json
s=dict(name="Fixture",version=1,mode="boost+cut",cap=6,kind="over-ear",first="left",catches=0,
       results=[[e,hz,False,-70+5*e] for e in [0,1] for hz in [1000,2000,3000,4000,6000,8000,500,250]]+
               [[e,1000,True,-70+5*e] for e in [0,1]])
s["false-alarms"]=0
json.dump(s,open(os.environ["XDG_STATE_HOME"]+"/adaptsound/session.json","w"))
PY
"$bin" generate --strict-headroom --strength=0.4 > "$HOME/generate.log"
if echo cancel | "$bin" load --eq=2 > "$HOME/cancel.log"; then exit 1; fi
cmp "$HOME/old" "$db/equalizerrc"
printf '2\napply\n' | "$bin" load > "$HOME/load.log"
cmp "$HOME/original" "$db/easyeffectsrc"
grep 'viewLeftChannel=false' "$db/equalizerrc"
easyeffects --service-mode > "$HOME/ee.log" 2>&1 & ee=$!
sleep 1.5
"$bin" check
python3 - <<'PY'
import socket,os,json
def get(key):
    with socket.socket(socket.AF_UNIX) as s:
        s.settimeout(2)
        s.connect(os.environ['XDG_RUNTIME_DIR']+'/EasyEffectsServer')
        s.sendall(f'get_property:output:equalizer:{key}\n'.encode())
        return s.recv(256).decode().strip()
eq=json.load(open(os.environ["XDG_STATE_HOME"]+"/adaptsound/Fixture.eq.json"))
assert float(get("0:inputGain"))==-3
assert abs(float(get("2:inputGain"))-eq["input"])<0.0001
assert int(get("2:numBands"))==len(eq["filters"])
assert get("2:splitChannels")=="true"
for i,(f,q,gains) in enumerate(eq["filters"]):
    for side,gain in zip(("left","right"),gains):
        key=f"2:{side}:band{i}"
        assert int(get(key+"Type"))==int(gain!=0)
        if gain:
            for field,expected in (("Mode",6),("Slope",0),("Frequency",f),("Gain",gain),("Q",q)):
                assert abs(float(get(key+field))-expected)<0.01
print("Verified both channels via EasyEffects IPC and preserved equalizer#0")
PY
if echo continue | "$bin" load --eq=2 > "$HOME/live.log"; then exit 1; fi
wpctl get-volume @DEFAULT_AUDIO_SINK@ | grep 0.43
INNER
