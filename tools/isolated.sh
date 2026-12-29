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
python3 tools/notifications.py "$bin"
cat >"$db/easyeffectsrc" <<'EOF'
[StreamOutputs]
plugins=equalizer#0,limiter#0,equalizer#2
blocklist=example
EOF
cat >"$db/equalizerrc" <<'EOF'
[soe][Equalizer#0]
inputGain=-3
bypass=true
[soe][Equalizer#2]
viewLeftChannel=false
EOF
printf '[soe][Limiter#0]\nbypass=true\n' >"$db/limiterrc"
cp "$db/easyeffectsrc"  "$HOME/original"
cp "$db/equalizerrc" "$HOME/old"
python3 - <<'PY'
import os,json
s=dict(name="Fixture",version=1,mode="boost+cut",cap=6,kind="over-ear",first="left",catches=0,
       results=[[e,hz,False,-70+5*e] for e in [0,1] for hz in [1000,2000,3000,4000,6000,8000,500,250]]+
               [[e,1000,True,-70+5*e] for e in [0,1]])
s["false-alarms"]=0
json.dump(s,open(os.environ["XDG_STATE_HOME"]+"/adaptsound/session.json","w"))
PY
stage="$XDG_STATE_HOME/adaptsound/Fixture.eq.json"
"$bin" generate --strength=0.4 > "$HOME/generate.log"
jq -e '.strict == true' "$stage" >/dev/null
cp "$stage" "$HOME/default.eq.json"
"$bin" generate --sine-headroom --strength=0.4 > "$HOME/sine.log"
jq -e --slurpfile default_eq "$HOME/default.eq.json" \
    '.strict == false and .input > $default_eq[0].input and .filters == $default_eq[0].filters' "$stage" >/dev/null
if echo cancel | "$bin" load --eq=2 > "$HOME/cancel.log"; then exit 1; fi
grep -F 'dB (sine peak)' "$HOME/cancel.log"
grep -q 'Type apply' "$HOME/cancel.log"
cmp "$HOME/old" "$db/equalizerrc"
expect_usage_error() {
    local message=$1
    shift
    if "$bin" "$@" </dev/null >"$HOME/usage.log" 2>&1; then exit 1; else test "$?" -eq 2; fi
    grep -qF "$message" "$HOME/usage.log"
}
expect_usage_error 'only one headroom mode' generate --strict-headroom --sine-headroom
expect_usage_error 'only one headroom mode' generate --sine-headroom --strict-headroom
expect_usage_error 'headroom on generate' load --sine-headroom
expect_usage_error 'headroom on generate' load --strict-headroom
"$bin" generate --strict-headroom --strength=0.4 > "$HOME/strict.log"
cmp "$HOME/default.eq.json" "$stage"
printf '2\napply\n' | "$bin" load > "$HOME/load.log"
grep -F 'dB (L1)' "$HOME/load.log"
cmp "$HOME/original" "$db/easyeffectsrc"
grep 'viewLeftChannel=false' "$db/equalizerrc"
easyeffects --service-mode > "$HOME/ee.log" 2>&1 & ee=$!
# Portal startup can be slow while the simulation is running. Wait for
# both the local server and the EE playback node on this private bus.
for ((i = 0; i < 300; i++)); do
    kill -0 "$ee"
    if [[ -S "$XDG_RUNTIME_DIR/EasyEffectsServer" ]] &&
        "$REAL_DUMP" -N | jq -e 'any(.[]; .info.props["node.name"]=="easyeffects_sink")' >/dev/null; then
        break
    fi
    sleep .1
done
if (( i == 300 )); then
    cat "$HOME/ee.log" >&2
    exit 1
fi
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
# Measure the actual plugin cascade with a synthetic impulse, in the null graph.
python3 - <<'PY'
import array,cmath,json,math,os,subprocess,tempfile,time
assert "adaptsound_null" in subprocess.check_output(["wpctl","inspect","@DEFAULT_AUDIO_SINK@"],text=True)
eq=json.load(open(os.environ["XDG_STATE_HOME"]+"/adaptsound/Fixture.eq.json"))
args=["pw-cat","--raw","--format","f32","--channels","2","--channel-map","FL,FR","--rate","48000"]
with tempfile.TemporaryFile() as f:
    rec=subprocess.Popen(args+["--record","--properties","{ stream.capture.sink = true }","--target","adaptsound_null","-"],stdout=f)
    try:
        time.sleep(.3)
        signal=array.array("f",[0.])*(48000*3)
        signal[48000]=signal[48001]=.005
        subprocess.run(args+["--playback","--target","easyeffects_sink","-"],input=signal.tobytes(),check=True)
        time.sleep(.2)
    finally:
        rec.terminate()
        rec.wait()
    f.seek(0)
    samples=array.array("f",f.read())
for ear in (0,1):
    h=samples[ear::2]
    peak=max(range(len(h)),key=lambda i:abs(h[i]))
    h=h[peak-64:peak+8192]
    assert len(h)==8256 and abs(sum(h))>1e-7
    errors=[]
    for i in range(81):
        z=cmath.exp(-2j*math.pi*250*2**(i/16)/48000)
        actual=0
        for x in reversed(h):
            actual=x+actual*z
        model=1
        for freq,q,gains in eq["filters"]:
            a=10**(gains[ear]/40)
            w=2*math.pi*freq/48000
            alpha=math.sin(w)/(2*q)
            base=1-2*math.cos(w)*z+z*z
            model*=(base+alpha*a*(1-z*z))/(base+alpha/a*(1-z*z))
        errors.append(abs(20*math.log10(abs(actual/sum(h)/model))))
    print(f"Channel {ear}, maximum impulse shape error relative to DC {max(errors):.4f} dB")
    assert max(errors)<0.05
PY
if echo continue | "$bin" load --eq=2 > "$HOME/live.log"; then exit 1; fi
wpctl get-volume @DEFAULT_AUDIO_SINK@ | grep 0.43
# Test pause, resume and a real stream-time gain change confined to the null graph.
python3 - "$bin" <<'PY'
import os, pty, select, sys, time, subprocess, json
def exercise(args, action, expected):
    pid,fd=pty.fork()
    if not pid:
        os.environ.update(TERM="dumb",NO_COLOR="1")
        os.execv(sys.argv[1],[sys.argv[1],"test","--output=adaptsound_null",*args])
    before=b"" if args else b"\n"*5
    os.write(fd,before+b"start\n")
    end=time.monotonic()+8
    output=b""
    while time.monotonic()<end:
        if not select.select([fd],[],[],0.1)[0]:
            continue
        try:
            chunk=os.read(fd,4096)
        except OSError:
            break
        if not chunk:
            break
        output+=chunk
        if b"001" in output and b"PRACTICE" in output and action:
            if action=="pause":
                os.write(fd,b"p")
            else:
                subprocess.run(["wpctl","set-volume","@DEFAULT_AUDIO_SINK@","39%"],check=True)
            action=None
    else:
        os.kill(pid,15)
    status=os.waitpid(pid,0)[1]
    os.close(fd)
    assert os.waitstatus_to_exitcode(status)==expected and not action,output
    state=json.load(open(os.environ["XDG_STATE_HOME"]+"/adaptsound/session.json"))
    assert state["results"]==[]
exercise([],"pause",12)
exercise(["--resume"],"change",5)
exercise(["--resume"],None,5)
print("Verified pause, gain change during playback and mismatched resume")
PY
wpctl get-volume @DEFAULT_AUDIO_SINK@ | grep 0.39
INNER
