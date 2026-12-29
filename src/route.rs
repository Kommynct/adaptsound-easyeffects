// Treat the negotiated graph as evidence. Session policy can override a requested target.
use crate::{Error, Result};
use serde_json::{Value, json};
use std::{
    io::BufReader,
    process::{Child, Command, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

const CHANGED: Error = Error::Audio(
    "output, volume or direct stereo route changed or unavailable. Check the headphones and restart",
);
const PHYSICAL: Error =
    Error::Audio("select a physical stereo ALSA or Bluetooth output with an active route");
const LEVEL: Error = Error::Audio(
    "muted, zero, amplified or unknown playback level. Set a comfortable level before starting",
);
type Graph = Vec<Value>;

fn dump() -> Result<Graph> {
    let out = Command::new("pw-dump")
        .arg("-N")
        .output()
        .map_err(|_| CHANGED)?;
    if !out.status.success() {
        return Err(CHANGED);
    }
    serde_json::from_slice(&out.stdout).map_err(|_| CHANGED)
}
fn one<'a>(mut it: impl Iterator<Item = &'a Value>) -> Result<&'a Value> {
    let v = it.next().ok_or(CHANGED)?;
    it.next().is_none().then_some(v).ok_or(CHANGED)
}
fn object<'a>(g: &'a [Value], id: &Value) -> Result<&'a Value> {
    id.as_u64().ok_or(CHANGED)?;
    one(g.iter().filter(|v| v["id"] == *id))
}
fn serial(v: &Value) -> Result<u64> {
    v["info"]["props"]["object.serial"].as_u64().ok_or(CHANGED)
}
fn mixer_silenced(props: &Value) -> bool {
    props["params"].as_array().is_some_and(|params| {
        params
            .as_chunks::<2>()
            .0
            .iter()
            .any(|pair| pair[0] == "channelmix.max-volume" && pair[1].as_f64() == Some(0.))
    })
}
fn levels(props: &Value) -> Result<Value> {
    let valid = |v: &Value| v.as_f64().is_some_and(|x| x > 0. && x <= 1.);
    let pair = |v: &Value| {
        v.as_array()
            .is_some_and(|a| a.len() == 2 && a.iter().all(valid))
    };
    if props["mute"] != false
        || props["softMute"] == true
        || mixer_silenced(props)
        || !pair(&props["channelVolumes"])
        || (!props["softVolumes"].is_null() && !pair(&props["softVolumes"]))
        || (!props["volume"].is_null() && !valid(&props["volume"]))
        || props["channelMap"] != json!(["FL", "FR"])
    {
        return Err(LEVEL);
    }
    Ok(json!([
        props["volume"],
        props["channelVolumes"],
        props["softVolumes"],
        props["softMute"]
    ]))
}
fn rate(node: &Value) -> Result<Option<u32>> {
    let f = &node["info"]["params"]["Format"][0];
    if f.is_null() {
        return Ok(None);
    }
    if f["channels"] != 2 || f["position"] != json!(["FL", "FR"]) {
        return Err(PHYSICAL);
    }
    Ok(Some(
        f["rate"]
            .as_u64()
            .filter(|r| (20000..=384000).contains(r))
            .ok_or(PHYSICAL)? as u32,
    ))
}

#[derive(Clone, Debug, PartialEq)]
pub struct Sink {
    pub name: String,
    pub serial: u64,
    pub rate: u32,
    pub identity: Value,
}
impl Sink {
    pub fn detect(target: Option<&str>) -> Result<Self> {
        Self::read(&dump()?, target)
    }
    fn read(g: &[Value], target: Option<&str>) -> Result<Self> {
        let meta = one(g
            .iter()
            .filter(|v| v["props"]["metadata.name"] == "default"))?;
        let default = &one(meta["metadata"]
            .as_array()
            .ok_or(CHANGED)?
            .iter()
            .filter(|m| m["key"] == "default.audio.sink" && m["subject"] == 0))?["value"]["name"];
        let name = target.or_else(|| default.as_str()).ok_or(PHYSICAL)?;
        let sink = one(g.iter().filter(|n| n["info"]["props"]["node.name"] == name))
            .map_err(|_| PHYSICAL)?;
        let p = &sink["info"]["props"];
        if p["media.class"] != "Audio/Sink"
            || p["node.virtual"] == true
            || name == "easyeffects_sink"
        {
            return Err(PHYSICAL);
        }
        let device = object(g, &p["device.id"]).map_err(|_| PHYSICAL)?;
        let dp = &device["info"]["props"];
        if device["type"] != "PipeWire:Interface:Device"
            || !matches!(dp["device.api"].as_str(), Some("alsa" | "bluez5"))
            || p["card.profile.device"].as_u64().is_none()
        {
            return Err(PHYSICAL);
        }
        let params = &device["info"]["params"];
        let route = one(params["Route"]
            .as_array()
            .ok_or(PHYSICAL)?
            .iter()
            .filter(|r| r["direction"] == "Output" && r["device"] == p["card.profile.device"]))
        .map_err(|_| PHYSICAL)?;
        if route["available"] == "no"
            || !route["name"].is_string()
            || !params["Profile"][0]["name"].is_string()
        {
            return Err(PHYSICAL);
        }
        let gain = levels(&sink["info"]["params"]["Props"][0])?;
        let route_gain = levels(&route["props"])?;
        let core = g
            .iter()
            .find(|v| v["type"] == "PipeWire:Interface:Core")
            .ok_or(CHANGED)?;
        let cookie = core["info"]["cookie"].as_u64().ok_or(CHANGED)?;
        let identity = json!({"server":cookie,"default":default,"name":name,"node":serial(sink)?,
            "card":serial(device)?,"port":p["card.profile.device"],
            "profile":[params["Profile"][0]["index"],params["Profile"][0]["name"]],
            "codec":params["Props"][0]["bluetoothAudioCodec"],
            "route":[route["index"],route["name"],route_gain],"volume":gain});
        Ok(Self {
            name: name.into(),
            serial: serial(sink)?,
            rate: rate(sink)?.unwrap_or(0),
            identity,
        })
    }
    pub fn playback(&self, name: &str) -> Command {
        let mut cmd = Command::new("pw-cat");
        let props = format!(
            r#"{{ node.name = "{name}" application.name = "AdaptSound"
            state.restore-target = false node.dont-move = true node.dont-fallback = true
            node.dont-reconnect = true stream.dont-remix = true }}"#
        );
        cmd.args([
            "--playback",
            "--raw",
            "--format",
            "f32",
            "--channels",
            "2",
            "--channel-map",
            "FL,FR",
            "--target",
            &self.serial.to_string(),
            "--latency",
            "10ms",
            "--properties",
            &props,
        ]);
        if self.rate != 0 {
            cmd.args(["--rate", &self.rate.to_string()]);
        }
        cmd.arg("-").stdout(Stdio::null()).stderr(Stdio::null());
        cmd
    }
    pub fn negotiated(mut self) -> Result<Self> {
        if self.rate == 0 {
            let zero = std::fs::File::open("/dev/zero").map_err(|_| CHANGED)?;
            let mut probe = self
                .playback("adaptsound_probe")
                .stdin(zero)
                .spawn()
                .map_err(|_| CHANGED)?;
            let result = (|| {
                for _ in 0..40 {
                    thread::sleep(Duration::from_millis(50));
                    let current = Self::detect(Some(&self.name))?;
                    if current.identity != self.identity {
                        return Err(CHANGED);
                    }
                    if current.rate != 0 {
                        return Ok(current.rate);
                    }
                }
                Err(CHANGED)
            })();
            let _ = probe.kill();
            let _ = probe.wait();
            self.rate = result?;
        }
        println!("Stereo output {} • {} Hz", self.name, self.rate);
        Ok(self)
    }
}

#[derive(Clone, PartialEq, Debug)]
struct Route {
    watched: Vec<u64>,
    source: u64,
    target: u64,
    stream_serial: u64,
    volume: Value,
    stream_format: Value,
    sink_format: Value,
    links: [Value; 2],
}
impl Route {
    fn verify(g: &[Value], sink: &Sink, name: &str, pid: u32) -> Result<Self> {
        if Sink::read(g, Some(&sink.name))? != *sink {
            return Err(CHANGED);
        }
        let src = one(g.iter().filter(|v| v["info"]["props"]["node.name"] == name))?;
        let p = &src["info"]["props"];
        let client = object(g, &p["client.id"])?;
        let dst = one(g
            .iter()
            .filter(|v| v["info"]["props"]["node.name"] == sink.name))?;
        if client["info"]["props"]["application.process.id"] != pid
            || p["target.object"] != sink.serial
            || p["node.dont-move"] != true
            || p["node.dont-fallback"] != true
            || p["node.dont-reconnect"] != true
            || p["stream.dont-remix"] != true
            || rate(src)? != Some(sink.rate)
            || src["info"]["state"] != "running"
            || dst["info"]["state"] != "running"
        {
            return Err(CHANGED);
        }
        let volume = levels(&src["info"]["params"]["Props"][0])?;
        let source = src["id"].as_u64().ok_or(CHANGED)?;
        let target = dst["id"].as_u64().ok_or(CHANGED)?;
        let mut watched = vec![
            source,
            target,
            client["id"].as_u64().ok_or(CHANGED)?,
            dst["info"]["props"]["device.id"].as_u64().ok_or(CHANGED)?,
        ];
        let mut links = [Value::Null, Value::Null];
        for link in g.iter().filter(|v| v["info"]["output-node-id"] == source) {
            let info = &link["info"];
            if info["input-node-id"] != dst["id"] || info["state"] != "active" {
                return Err(CHANGED);
            }
            let out = object(g, &info["output-port-id"])?;
            let input = object(g, &info["input-port-id"])?;
            let a = &out["info"]["props"];
            let b = &input["info"]["props"];
            let e = match a["audio.channel"].as_str() {
                Some("FL") => 0,
                Some("FR") => 1,
                _ => return Err(CHANGED),
            };
            if !links[e].is_null()
                || a["audio.channel"] != b["audio.channel"]
                || a["node.id"] != source
                || b["node.id"] != dst["id"]
                || a["port.direction"] != "out"
                || b["port.direction"] != "in"
            {
                return Err(CHANGED);
            }
            // A shared input port's Tag and Latency can change every time
            // another app plays. Pin the actual endpoints and formats.
            links[e] = json!([
                serial(link)?,
                info["format"],
                serial(out)?,
                out["info"]["params"]["Format"],
                serial(input)?,
                input["info"]["params"]["Format"]
            ]);
            for v in [link, out, input] {
                watched.push(v["id"].as_u64().ok_or(CHANGED)?);
            }
        }
        if links.contains(&Value::Null) {
            return Err(CHANGED);
        }
        watched.sort_unstable();
        Ok(Self {
            watched,
            source,
            target,
            stream_serial: serial(src)?,
            volume,
            stream_format: src["info"]["params"]["Format"].clone(),
            sink_format: dst["info"]["params"]["Format"].clone(),
            links,
        })
    }

    // pw-dump -m sends complete changed objects, except for metadata which
    // is a list of key updates. Verify the event itself, not a later dump:
    // changing a level and quickly restoring it must still stop the test.
    fn update(
        &self,
        g: &mut Graph,
        changes: Graph,
        sink: &Sink,
        name: &str,
        pid: u32,
    ) -> Result<()> {
        for v in changes {
            let id = v["id"].as_u64().ok_or(CHANGED)?;
            let index = g.iter().position(|old| old["id"] == id);
            if let Some(items) = v["metadata"].as_array() {
                for m in items {
                    if matches!(
                        m["key"].as_str(),
                        Some("default.audio.sink" | "clock.rate" | "clock.force-rate")
                    ) && !index.is_some_and(|i| {
                        g[i]["metadata"]
                            .as_array()
                            .is_some_and(|old| old.contains(m))
                    }) {
                        return Err(CHANGED);
                    }
                }
                continue;
            }
            let watched = self.watched.contains(&id);
            if !watched && v["info"]["output-node-id"] == self.source {
                return Err(CHANGED);
            }
            if v["info"].is_null() {
                if watched {
                    return Err(CHANGED);
                }
                if let Some(i) = index {
                    if matches!(
                        g[i]["props"]["metadata.name"].as_str(),
                        Some("default" | "settings")
                    ) {
                        return Err(CHANGED);
                    }
                    g.swap_remove(i);
                }
            } else if let Some(i) = index {
                g[i] = v;
                if watched && Self::verify(g, sink, name, pid)? != *self {
                    return Err(CHANGED);
                }
            } else {
                g.push(v);
            }
        }
        Ok(())
    }

    fn competing(&self, g: &[Value]) -> bool {
        g.iter().any(|link| {
            let info = &link["info"];
            let peer = &info["output-node-id"];
            if info["input-node-id"] != self.target
                || *peer == self.source
                || info["state"] != "active"
            {
                return false;
            }
            let Some(n) = g.iter().find(|n| n["id"] == *peer) else {
                return false;
            };
            let p = &n["info"]["params"]["Props"][0];
            n["info"]["props"]["media.class"] == "Stream/Output/Audio"
                && n["info"]["state"] == "running"
                && p["mute"] != true
                && p["softMute"] != true
                && !mixer_silenced(p)
        })
    }
}

// Latch changes even if a level is restored before the listener responds.
// Never accept a graph merely because a command to connect succeeded.
pub struct Guard {
    monitor: Child,
    invalid: Arc<AtomicBool>,
    quiet_since: Arc<Mutex<Option<Instant>>>,
    sink: Sink,
    name: String,
    pid: u32,
    route: Route,
}
impl Drop for Guard {
    fn drop(&mut self) {
        let _ = self.monitor.kill();
        let _ = self.monitor.wait();
    }
}
impl Guard {
    pub fn new(sink: &Sink, name: String, pid: u32, invalid: Arc<AtomicBool>) -> Result<Self> {
        let start = Instant::now();
        let route = loop {
            if let Ok(route) = Route::verify(&dump()?, sink, &name, pid) {
                break route;
            }
            if start.elapsed() > Duration::from_secs(2) {
                return Err(CHANGED);
            }
            thread::sleep(Duration::from_millis(30));
        };
        let mut monitor = Command::new("pw-dump")
            .args(["-m", "-N"])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|_| CHANGED)?;
        let stdout = monitor.stdout.take().ok_or(CHANGED)?;
        let guard = Self {
            monitor,
            invalid,
            quiet_since: Arc::new(Mutex::new(None)),
            sink: sink.clone(),
            name,
            pid,
            route,
        };
        let invalid = guard.invalid.clone();
        let (tx, rx) = mpsc::sync_channel(1);
        let (sink, name) = (sink.clone(), guard.name.clone());
        let route = guard.route.clone();
        let quiet = guard.quiet_since.clone();
        thread::spawn(move || {
            let mut events =
                serde_json::Deserializer::from_reader(BufReader::new(stdout)).into_iter::<Graph>();
            if let Some(Ok(mut graph)) = events.next()
                && Route::verify(&graph, &sink, &name, pid).is_ok_and(|r| r == route)
            {
                let mut busy = route.competing(&graph);
                if !busy {
                    *quiet.lock().unwrap() = Some(Instant::now());
                }
                let _ = tx.send(());
                while let Some(Ok(changes)) = events.next() {
                    if route
                        .update(&mut graph, changes, &sink, &name, pid)
                        .is_err()
                    {
                        break;
                    }
                    let now_busy = route.competing(&graph);
                    if now_busy != busy {
                        busy = now_busy;
                        *quiet.lock().unwrap() = (!busy).then(Instant::now);
                    }
                }
            }
            invalid.store(true, Ordering::Release);
        });
        rx.recv_timeout(Duration::from_secs(2))
            .map_err(|_| CHANGED)?;
        // Allow late session policy moves to surface before the first pulse.
        thread::sleep(Duration::from_millis(200));
        guard.confirm()?;
        println!("Direct FL/FR links verified with silence. Volume unchanged.");
        Ok(guard)
    }
    pub fn check(&self) -> Result<()> {
        if self.invalid.load(Ordering::Acquire) {
            Err(CHANGED)
        } else {
            Ok(())
        }
    }
    pub fn quiet_since(&self) -> Result<Option<Instant>> {
        self.check()?;
        self.quiet_since.lock().map(|q| *q).map_err(|_| CHANGED)
    }
    pub fn stream_serial(&self) -> u64 {
        self.route.stream_serial
    }
    pub fn confirm(&self) -> Result<()> {
        if Route::verify(&dump()?, &self.sink, &self.name, self.pid)? != self.route {
            return Err(CHANGED);
        }
        self.check()
    }
    pub fn fingerprint(&self) -> Value {
        json!({"sink":self.sink.identity,"rate":self.sink.rate,"stream":self.route.volume,"format":self.route.sink_format})
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> Graph {
        let props = json!({"mute":false,"channelVolumes":[0.24,0.25],"channelMap":["FL","FR"],"softMute":false});
        let params =
            json!({"Props":[props],"Format":[{"channels":2,"position":["FL","FR"],"rate":48000}]});
        let mut g = vec![
            json!({"id":0,"props":{"metadata.name":"default"},"metadata":[{"subject":0,"key":"default.audio.sink","value":{"name":"hp"}}]}),
            json!({"id":1,"type":"PipeWire:Interface:Device","info":{"props":{"object.serial":41,"device.api":"bluez5"},"params":{"Profile":[{"name":"a2dp"}],"Route":[{"name":"phones","device":1,"direction":"Output","props":props}]}}}),
            json!({"id":2,"info":{"state":"running","props":{"object.serial":42,"media.class":"Audio/Sink","device.id":1,"node.name":"hp","card.profile.device":1},"params":params}}),
            json!({"id":3,"info":{"state":"running","props":{"node.name":"test","object.serial":43,"target.object":42,"client.id":4,"node.dont-move":true,"node.dont-reconnect":true,"node.dont-fallback":true,"stream.dont-remix":true},"params":params}}),
            json!({"id":4,"info":{"props":{"application.process.id":321}}}),
        ];
        for ch in ["FL", "FR"] {
            let id = g.len();
            g.push(json!({"id":id,"info":{"props":{"node.id":3,"object.serial":id+40,"audio.channel":ch,"port.direction":"out"}}}));
            g.push(json!({"id":id+1,"info":{"props":{"node.id":2,"object.serial":id+41,"audio.channel":ch,"port.direction":"in"}}}));
            g.push(json!({"id":id+2,"info":{"props":{"object.serial":id+42},"state":"active","output-node-id":3,"input-node-id":2,"output-port-id":id,"input-port-id":id+1}}));
        }
        g.push(json!({"id":19,"type":"PipeWire:Interface:Core","info":{"cookie":12}}));
        g
    }
    #[test]
    fn direct_stereo_only_and_latch_changes() {
        let g = fixture();
        let sink = Sink::read(&g, None).unwrap();
        let verify = |g: &[Value]| Route::verify(g, &sink, "test", 321);
        let route = verify(&g).unwrap();
        let apply = |event| route.update(&mut g.clone(), vec![event], &sink, "test", 321);
        assert!(apply(json!({"id":98,"info":{"output-node-id":33}})).is_ok());
        assert!(apply(json!({"id":98,"info":{"output-node-id":3}})).is_err());
        for id in &route.watched {
            assert!(apply(json!({"id":id,"info":null})).is_err());
        }
        for (path, value) in [
            ("/0/metadata/0/value/name", json!("other")),
            ("/1/info/params/Profile/0/name", json!("hfp")),
            ("/1/info/params/Route/0/name", json!("speaker")),
            ("/2/info/props/node.name", json!("easyeffects_sink")),
            ("/2/info/props/object.serial", json!(44)),
            ("/2/info/params/Props/0/channelVolumes/1", json!(0.2501)),
            ("/2/info/params/Props/0/mute", json!(true)),
            ("/2/info/params/Format/0/rate", json!(44100)),
            ("/3/info/params/Props/0/channelVolumes/0", json!(0.1)),
            ("/3/info/params/Props/0/softMute", json!(true)),
            ("/6/info/props/audio.channel", json!("FR")),
            ("/6/info/props/object.serial", json!(999)),
            ("/4/info/props/application.process.id", json!(999)),
            ("/7/info/input-node-id", json!(99)),
            ("/7/info/state", json!("paused")),
        ] {
            let mut data = Value::Array(g.clone());
            *data.pointer_mut(path).unwrap() = value;
            let changed = data.as_array().unwrap();
            let (event, _) = changed.iter().zip(&g).find(|(a, b)| a != b).unwrap();
            assert!(apply(event.clone()).is_err(), "{path}");
            assert!(!verify(changed).is_ok_and(|r| r == route), "{path}");
        }
        assert!(verify(&g[..10]).is_err());
        let mut extra = g.clone();
        extra.push(g[7].clone());
        assert!(verify(&extra).is_err());
        extra[2]["info"]["props"]["node.virtual"] = true.into();
        assert!(Sink::read(&extra, None).is_err());
    }
    #[test]
    fn notification_tags_do_not_change_the_verified_path() {
        let mut g = fixture();
        let sink = Sink::read(&g, None).unwrap();
        let route = Route::verify(&g, &sink, "test", 321).unwrap();
        let update = |g: &mut Graph, events| route.update(g, events, &sink, "test", 321);
        let mut port = g[6].clone();
        port["info"]["change-mask"] = json!(["params"]);
        port["info"]["params"] = json!({
            "Tag": [{"direction":"Output","info":[1,"media.role","Notification"]}],
            "Latency": [{"direction":"Output","minQuantum":1}]
        });
        let mut stream = json!({"id":98, "info":{"state":"running",
            "props":{"media.class":"Stream/Output/Audio"},
            "params":{"Props":[{"mute":false,"softMute":false}]}}});
        let link =
            json!({"id":99, "info":{"state":"active","input-node-id":2,"output-node-id":98}});
        update(&mut g, vec![port.clone(), stream.clone(), link]).unwrap();
        assert!(route.competing(&g));
        stream["info"]["params"]["Props"][0]["params"] = json!(["channelmix.max-volume", 0.0]);
        update(&mut g, vec![stream]).unwrap();
        assert!(!route.competing(&g));
        update(
            &mut g,
            vec![json!({"id":99,"info":null}), json!({"id":98,"info":null})],
        )
        .unwrap();
        assert_eq!(Route::verify(&g, &sink, "test", 321).unwrap(), route);
        port["info"]["params"]["Format"] = json!([{"format":"S16"}]);
        assert!(update(&mut g, vec![port]).is_err());
    }

    #[test]
    fn monitor_preserves_transient_faults_and_handles_metadata_deltas() {
        let mut g = fixture();
        let sink = Sink::read(&g, None).unwrap();
        let route = Route::verify(&g, &sink, "test", 321).unwrap();
        let update = |g: &mut Graph, events| route.update(g, events, &sink, "test", 321);
        let initial = g[0].clone();
        update(
            &mut g,
            vec![
                json!({"id":0,"metadata":[{"subject":98,"key":"target.node","value":-1}]}),
                initial,
            ],
        )
        .unwrap();
        for event in [
            json!({"id":0,"info":null}),
            json!({"id":20,"metadata":[{"key":"clock.force-rate","value":44100}]}),
            json!({"id":20,"metadata":[{"key":"clock.rate","value":44100}]}),
            json!({"id":2,"info":{"state":"running"}}),
            json!({}),
        ] {
            assert!(update(&mut g.clone(), vec![event]).is_err());
        }
        let original = g[2].clone();
        let mut raised = original.clone();
        raised["info"]["params"]["Props"][0]["channelVolumes"][1] = json!(0.26);
        assert!(update(&mut g, vec![raised, original]).is_err());
    }

    #[test]
    fn read_only_volume_and_format_checks() {
        let mut g = fixture();
        let old = g.clone();
        let sink = Sink::read(&g, None).unwrap();
        let args = format!("{:?}", sink.playback("test"));
        assert!(args.contains("42") && !args.contains("volume") && !args.contains("mute"));
        assert_eq!(old, g);
        g[2]["info"]["params"]["Format"] = json!([]);
        assert_eq!(Sink::read(&g, None).unwrap().rate, 0);
        g[3]["info"]["params"]["Props"][0]["params"] = json!(["channelmix.max-volume", 0.0]);
        assert!(levels(&g[3]["info"]["params"]["Props"][0]).is_err());
        for v in [0., 1.1] {
            g[2]["info"]["params"]["Props"][0]["channelVolumes"][0] = v.into();
            assert!(Sink::read(&g, None).is_err());
        }
    }
}
