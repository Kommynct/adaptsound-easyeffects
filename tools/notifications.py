"""Exercise a real competing stream on the private null sink from isolated.sh."""
import array
import contextlib
import json
import os
import pty
import select
import shutil
import struct
import subprocess
import sys
import tempfile
import time

binary = sys.argv[1]
sink = "adaptsound_null"
assert os.environ["PIPEWIRE_RUNTIME_DIR"] == os.environ["HOME"] + "/runtime"
assert sink in subprocess.check_output(["wpctl", "inspect", "@DEFAULT_AUDIO_SINK@"], text=True)
audio = ["pw-cat", "--raw", "--rate", "48000", "--format", "f32", "--latency", "10ms",
         "--channels", "2", "--channel-map", "FL,FR", "--target", sink]


def stream(name, quiet=None):
    end = time.monotonic() + 3
    while time.monotonic() < end:
        graph = json.loads(subprocess.check_output([os.environ["REAL_DUMP"], "-N"]))
        for node in graph:
            info = node.get("info", {})
            if info.get("props", {}).get("node.name") != name or info["state"] != "running":
                continue
            props = info["params"]["Props"][0]
            settings = props["params"]
            capped = settings[settings.index("channelmix.max-volume") + 1] == 0
            if quiet is None or quiet == capped:
                return str(node["id"]), props
        time.sleep(.02)
    raise AssertionError((name, quiet))


@contextlib.contextmanager
def playback(name):
    # Only the private null sink receives these markers. The first practice
    # tone uses the left channel, so any right-channel audio is interference.
    args = audio + ["--playback", "--media-role", "Notification", "--properties",
                    f"{{ node.name={name} application.name={name} state.restore-props=false }}", "-"]
    with tempfile.TemporaryFile() as data:
        data.write(struct.pack("ff", 0., .002) * (48000 * 20))
        data.seek(0)
        with subprocess.Popen(args, stdin=data) as p:
            try:
                yield
            finally:
                p.terminate()


def exercise(recording=None):
    mute = recording is not None
    pid, fd = pty.fork()
    if not pid:
        os.environ.update(TERM="dumb", NO_COLOR="1")
        if not mute:
            # Restrict the test client's PATH to exercise a missing wpexec.
            path = os.environ["HOME"] + "/no-helper"
            os.mkdir(path)
            for exe in ("pw-cat", "pw-dump", "jq", "stty"):
                os.symlink(shutil.which(exe), path + "/" + exe)
            os.environ["PATH"] = path
        os.execv(binary, [binary, "test", "--output=" + sink])

    output = bytearray()

    def expect(text):
        start = len(output)
        end = time.monotonic() + 6
        while time.monotonic() < end:
            if select.select([fd], [], [], .05)[0]:
                output.extend(os.read(fd, 4096))
                if text in output[start:]:
                    return
        raise AssertionError(output)

    try:
        os.write(fd, b"\n" * 5 + b"start\n")
        expect(b"001 -")
        if mute:
            _, p = stream("existing", True)
            assert not p["mute"]
            start = recording.tell() // 8
            for _ in range(3):
                with playback("incoming"):
                    stream("incoming", True)
                    time.sleep(.15)
            end = recording.tell() // 8
        else:
            with playback("incoming"):
                stream("incoming", False)
                expect(b"Waiting for quiet")
                os.write(fd, b" n")  # neither answer should count
                time.sleep(.1)
            expect(b"001 -")
            assert b"002" not in output
        # Both the notification appearing and disappearing must be harmless.
        time.sleep(.4)
        os.write(fd, b" ")
        expect(b"002 Heard")
        os.write(fd, b"p")
        expect(b"paused, use --resume")
        status = os.waitpid(pid, 0)[1]
        pid = None
        assert os.waitstatus_to_exitcode(status) == 12, output
        if mute:
            return start, end
    finally:
        os.close(fd)
        if pid:
            os.kill(pid, 9)
            os.waitpid(pid, 0)


with playback("existing"), playback("already_muted"):
    existing, _ = stream("existing", False)
    subprocess.run(["wpctl", "set-volume", existing, "40%"], check=True)
    muted_id, _ = stream("already_muted")
    subprocess.run(["wpctl", "set-mute", muted_id, "1"], check=True)
    before = stream("existing", False)
    subprocess.run([binary, "check"], check=True)
    assert before == stream("existing")
    with tempfile.TemporaryFile() as recording:
        args = audio + ["--record", "--properties", "{ stream.capture.sink=true }", "-"]
        with subprocess.Popen(args, stdout=recording) as rec:
            try:
                time.sleep(.4)
                start, end = exercise(recording)
                assert before == stream("existing", False)
                assert stream("already_muted")[1]["mute"]
                time.sleep(.4)
            finally:
                rec.terminate()
        recording.seek(0)
        samples = array.array("f", recording.read())
        left, right = samples[::2], samples[1::2]
        assert abs(max(left[start:end]) - 10 ** (-75 / 20)) < 1e-6
        assert not any(right[start:end])
        # Compare actual PCM. Matching mixer flags alone missed an earlier
        # implementation that restored the app at a different gain.
        assert 0 < max(right[:start]) == max(right[end:]) < .002
exercise()
print("Verified notification mute, restoration and automatic replay without wpexec")
