// Treat the negotiated graph as evidence. Session policy can override a requested target.
use crate::{Error, Result};
use serde_json::{Value, json};
use std::{
    io::BufReader,
    process::{Child, Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::Duration,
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
fn levels(props: &Value) -> Result<Value> {
    let valid = |v: &Value| v.as_f64().is_some_and(|x| x > 0. && x <= 1.);
    let pair = |v: &Value| {
        v.as_array()
            .is_some_and(|a| a.len() == 2 && a.iter().all(valid))
    };
    if props["mute"] != false
        || props["softMute"] == true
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

#[derive(PartialEq, Debug)]
struct Route {
    signature: Value,
    watched: Vec<u64>,
    source: u64,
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
        let mut watched = vec![
            source,
            dst["id"].as_u64().ok_or(CHANGED)?,
            dst["info"]["props"]["device.id"].as_u64().ok_or(CHANGED)?,
        ];
        let mut links = [0; 2];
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
            if links[e] != 0
                || a["audio.channel"] != b["audio.channel"]
                || a["node.id"] != source
                || b["node.id"] != dst["id"]
                || a["port.direction"] != "out"
                || b["port.direction"] != "in"
            {
                return Err(CHANGED);
            }
            links[e] = serial(link)?;
            for v in [link, out, input] {
                watched.push(v["id"].as_u64().ok_or(CHANGED)?);
            }
        }
        if links.contains(&0) {
            return Err(CHANGED);
        }
        watched.sort_unstable();
        let signature = json!([
            sink.identity,
            sink.rate,
            volume,
            serial(src)?,
            links,
            src["info"]["params"]["Format"],
            dst["info"]["params"]["Format"]
        ]);
        Ok(Self {
            signature,
            watched,
            source,
        })
    }
    fn affected(&self, changes: &[Value]) -> bool {
        changes.iter().any(|v| {
            v["id"].as_u64().is_none_or(|id| self.watched.contains(&id))
                || v["info"]["output-node-id"] == self.source
                || v["metadata"].as_array().is_some_and(|ms| {
                    ms.iter().any(|m| {
                        matches!(
                            m["key"].as_str(),
                            Some("default.audio.sink" | "clock.rate" | "clock.force-rate")
                        )
                    })
                })
        })
    }
}

// Latch changes even if a level is restored before the listener responds.
// Never accept a graph merely because a command to connect succeeded.
pub struct Guard {
    monitor: Child,
    invalid: Arc<AtomicBool>,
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
        let start = std::time::Instant::now();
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
            sink: sink.clone(),
            name,
            pid,
            route,
        };
        let invalid = guard.invalid.clone();
        let (tx, rx) = mpsc::sync_channel(1);
        let (sink, name) = (sink.clone(), guard.name.clone());
        thread::spawn(move || {
            let mut events =
                serde_json::Deserializer::from_reader(BufReader::new(stdout)).into_iter::<Graph>();
            if let Some(Ok(initial)) = events.next()
                && let Ok(route) = Route::verify(&initial, &sink, &name, pid)
                && tx.send(()).is_ok()
            {
                for event in events {
                    if !matches!(event,Ok(ref g) if !route.affected(g)) {
                        break;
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
    pub fn confirm(&self) -> Result<()> {
        if Route::verify(&dump()?, &self.sink, &self.name, self.pid)? != self.route {
            return Err(CHANGED);
        }
        self.check()
    }
    pub fn fingerprint(&self) -> Value {
        json!({"sink":self.sink.identity,"rate":self.sink.rate,"stream":self.route.signature[2],"format":self.route.signature[6]})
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
            g.push(json!({"id":id,"info":{"props":{"node.id":3,"audio.channel":ch,"port.direction":"out"}}}));
            g.push(json!({"id":id+1,"info":{"props":{"node.id":2,"audio.channel":ch,"port.direction":"in"}}}));
            g.push(json!({"id":id+2,"info":{"props":{"object.serial":id+40},"state":"active","output-node-id":3,"input-node-id":2,"output-port-id":id,"input-port-id":id+1}}));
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
        assert!(!route.affected(&[json!({"id":98,"info":{"output-node-id":33}})]));
        assert!(route.affected(&[json!({"id":98,"info":{"output-node-id":3}})]));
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
            ("/7/info/input-node-id", json!(99)),
            ("/7/info/state", json!("paused")),
        ] {
            let mut data = Value::Array(g.clone());
            *data.pointer_mut(path).unwrap() = value;
            let changed = data.as_array().unwrap();
            assert!(
                route.affected(
                    changed
                        .iter()
                        .zip(&g)
                        .find(|(a, b)| a != b)
                        .map(|(a, _)| std::slice::from_ref(a))
                        .unwrap()
                )
            );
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
    fn read_only_volume_and_format_checks() {
        let mut g = fixture();
        let old = g.clone();
        let sink = Sink::read(&g, None).unwrap();
        let args = format!("{:?}", sink.playback("test"));
        assert!(args.contains("42") && !args.contains("volume") && !args.contains("mute"));
        assert_eq!(old, g);
        g[2]["info"]["params"]["Format"] = json!([]);
        assert_eq!(Sink::read(&g, None).unwrap().rate, 0);
        for v in [0., 1.1] {
            g[2]["info"]["params"]["Props"][0]["channelVolumes"][0] = v.into();
            assert!(Sink::read(&g, None).is_err());
        }
    }
}
