use crate::{Error, Result, command, dsp::Band, home, xdg};
use std::{
    collections::{BTreeMap, BTreeSet},
    io,
    os::unix::fs::OpenOptionsExt,
};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

const APP: &str = "com.github.wwmm.easyeffects";
const BAD: Error = Error::Input("ambiguous or unsupported EasyEffects settings");
const CLOSED: Error =
    Error::Input("quit EasyEffects completely, then use load to apply the staged correction");

struct Install {
    flatpak: bool,
    dir: PathBuf,
}
fn schema(version: &str) -> Result<()> {
    if version.trim() == "easyeffects 8.3.3" {
        Ok(())
    } else {
        Err(Error::Schema(version.trim().into()))
    }
}

// A desktop launcher can wrap the Nix package a second time. Read the
// actual package's embedded LV2_PATH without evaluating launcher code or
// guessing among other installed plugin revisions.
fn nix_launcher_target(bytes: &[u8]) -> Option<&Path> {
    let mut lines = std::str::from_utf8(bytes).ok()?.lines();
    lines.next()?.strip_prefix("#!")?;
    let command = lines.next()?.strip_prefix("exec ")?;
    if lines.any(|line| !line.trim().is_empty()) {
        return None;
    }
    let mut paths = command.split_ascii_whitespace().filter(|arg| {
        arg.strip_prefix("/nix/store/")
            .and_then(|rest| rest.strip_suffix("-easyeffects-8.3.3/bin/easyeffects"))
            .is_some_and(|hash| hash.len() == 32 && hash.bytes().all(|b| b.is_ascii_alphanumeric()))
    });
    let path = paths.next()?;
    paths.next().is_none().then_some(Path::new(path))
}

// Check LV2 plugin revisions against the verified 1.2.37 and 1.2.38 TTL metadata.
// Nix wraps the binary with a private LV2_PATH.
fn plugins(flatpak: bool) -> Result<()> {
    let mut dirs = Vec::new();
    // UNVERIFIED at runtime: Flatpak layout and plugin discovery (native host).
    if flatpak {
        let loc = command(Command::new("flatpak").args(["info", "--show-location", APP]))
            .ok_or(Error::Missing)?;
        dirs.push(Path::new(loc.trim()).join("files/lib/lv2"));
    } else {
        if let Some(path) = std::env::var_os("PATH").and_then(|p| {
            std::env::split_paths(&p)
                .map(|d| d.join("easyeffects"))
                .find(|p| p.is_file())
        }) && let Ok(bytes) = fs::read(path)
        {
            let package = nix_launcher_target(&bytes).and_then(|path| fs::read(path).ok());
            let wrapper = package.as_deref().unwrap_or(&bytes);
            for field in wrapper.split(|&x| x == 0 || x == b':') {
                if field.starts_with(b"/nix/store/") && field.ends_with(b"/lib/lv2") {
                    dirs.push(PathBuf::from(String::from_utf8_lossy(field).as_ref()));
                }
            }
        }
        if let Some(p) = std::env::var_os("LV2_PATH") {
            dirs.extend(std::env::split_paths(&p));
        }
        dirs.extend([
            home()?.join(".lv2"),
            "/usr/local/lib/lv2".into(),
            "/usr/lib/lv2".into(),
            "/usr/lib64/lv2".into(),
        ]);
    }
    let matches = |name: &str, micro: &str| {
        dirs.iter()
            .find_map(|dir| fs::read_to_string(dir.join("lsp-plugins.lv2").join(name)).ok())
            .is_some_and(|ttl| ttl.contains("lv2:minorVersion 0 ;") && ttl.contains(micro))
    };
    if !["lv2:microVersion 41 ;", "lv2:microVersion 42 ;"]
        .iter()
        .any(|rev| matches("para_equalizer_x32_lr.ttl", rev))
    {
        return Err(Error::Schema(
            "unverified LSP para_equalizer_x32_lr revision".into(),
        ));
    }
    Ok(())
}

fn detect() -> Result<Install> {
    let (flatpak, version) = if let Some(v) = command(Command::new("easyeffects").arg("--version"))
    {
        (false, v)
    } else {
        (
            true,
            command(Command::new("flatpak").args(["run", APP, "--version"]))
                .ok_or(Error::Missing)?,
        )
    };
    schema(&version)?;
    plugins(flatpak)?;
    let dir = if flatpak {
        home()?.join(".var/app").join(APP).join("config")
    } else {
        xdg("XDG_CONFIG_HOME", ".config")?
    }
    .join("easyeffects/db");
    Ok(Install { flatpak, dir })
}

#[test]
fn inspect_only_an_unambiguous_nix_launcher() {
    let path = "/nix/store/0123456789abcdef0123456789abcdef-easyeffects-8.3.3/bin/easyeffects";
    let target = |command: &str| {
        nix_launcher_target(format!("#!/bin/sh\nexec {command}\n").as_bytes()).map(Path::to_owned)
    };
    assert_eq!(
        target(&format!("launcher app {path} ordinary \"$@\"")),
        Some(PathBuf::from(path))
    );
    assert_eq!(target(&format!("{path} {path}")), None);
    assert_eq!(target(&path.replace("8.3.3", "8.3.4")), None);
    assert_eq!(target(&path.replace("/nix/store", "/tmp")), None);
    assert_eq!(target(&format!("something\nexec {path}")), None);
}

#[test]
fn only_verified_schema() {
    assert!(schema("easyeffects 8.3.3\n").is_ok());
    assert!(schema("easyeffects 8.3.30").is_err());
}

impl Install {
    fn closed(&self) -> Result<()> {
        if self.flatpak {
            let running = command(Command::new("flatpak").args(["ps", "--columns=application"]))
                .ok_or(CLOSED)?;
            if running.lines().any(|v| v.trim() == APP) {
                return Err(CLOSED);
            }
        } else {
            let runtime = std::env::var_os("XDG_RUNTIME_DIR")
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
                .ok_or(CLOSED)?;
            // --version can leave a stale Qt lock. Never unlink it.
            if runtime
                .join("EasyEffectsServer")
                .try_exists()
                .map_err(|_| CLOSED)?
            {
                return Err(CLOSED);
            }
            match fs::read_to_string(runtime.join("easyeffects.lock")) {
                Ok(data) => {
                    let pid = data
                        .lines()
                        .next()
                        .and_then(|v| v.parse::<u32>().ok())
                        .ok_or(CLOSED)?;
                    if Path::new("/proc")
                        .join(pid.to_string())
                        .try_exists()
                        .map_err(|_| CLOSED)?
                    {
                        return Err(CLOSED);
                    }
                }
                Err(e) if e.kind() == io::ErrorKind::NotFound => (),
                _ => return Err(CLOSED),
            }
        }
        Ok(())
    }
}

// Only accept the plain, unlocalized KConfig keys written by this schema.
// Keep untouched lines byte-for-byte, including other output and input EQs.
fn setting<'a>(data: &'a str, group: &str, key: &str) -> Result<Option<&'a str>> {
    let mut active = false;
    let mut found = None;
    let mut seen = false;
    for line in data.lines().map(str::trim) {
        if line.starts_with('[') {
            if line.contains("[$") || !line.ends_with(']') {
                return Err(BAD);
            }
            active = line == group;
            if active && std::mem::replace(&mut seen, true) {
                return Err(BAD);
            }
        } else if active && let Some((k, v)) = line.split_once('=') {
            if k.contains('[') {
                return Err(BAD);
            }
            if k.trim() == key && found.replace(v.trim()).is_some() {
                return Err(BAD);
            }
        }
    }
    Ok(found)
}
fn instances(config: &str) -> Result<Vec<u32>> {
    let mut ids = Vec::new();
    let plugins = setting(config, "[StreamOutputs]", "plugins")?.unwrap_or_default();
    for entry in plugins.split(',') {
        if let Some(id) = entry.trim().strip_prefix("equalizer#") {
            let n = id.parse::<u32>().map_err(|_| BAD)?;
            if n.to_string() != id || ids.contains(&n) {
                return Err(BAD);
            }
            ids.push(n);
        }
    }
    if ids.is_empty() {
        return Err(Error::Input(
            "add an output Equalizer in EasyEffects first, quit it, then use load",
        ));
    }
    Ok(ids)
}

type Fields = BTreeMap<String, String>;
fn replace_group(data: &str, group: &str, mut fields: Fields) -> Result<String> {
    let mut out = String::with_capacity(data.len() + 2048);
    let mut active = false;
    let mut seen = false;
    let mut keys = BTreeSet::new();
    let flush = |out: &mut String, fields: &Fields| {
        if !out.ends_with('\n') {
            out.push('\n');
        }
        for (k, v) in fields {
            out.push_str(&format!("{k}={v}\n"));
        }
    };
    for raw in data.split_inclusive('\n') {
        let line = raw.trim();
        if line.starts_with('[') {
            if line.contains("[$") || !line.ends_with(']') {
                return Err(BAD);
            }
            if active {
                flush(&mut out, &fields);
            }
            active = line == group;
            if active && std::mem::replace(&mut seen, true) {
                return Err(BAD);
            }
        } else if active && !line.is_empty() && !line.starts_with('#') {
            let k = line.split_once('=').ok_or(BAD)?.0.trim();
            if !keys.insert(k) || k.contains('[') {
                return Err(BAD);
            }
            if let Some(value) = fields.remove(k) {
                out.push_str(&format!("{k}={value}\n"));
                continue;
            }
        }
        out.push_str(raw);
    }
    if !seen {
        if !out.is_empty() && !out.ends_with('\n') {
            out.push('\n');
        }
        out.push_str(group);
        out.push('\n');
    }
    if active || !seen {
        flush(&mut out, &fields);
    }
    Ok(out)
}

fn patch(data: &str, id: u32, bands: &[Band], input: f64) -> Result<String> {
    let group = format!("[soe][Equalizer#{id}]");
    let output = setting(data, &group, "outputGain")?
        .unwrap_or("0")
        .parse::<f64>()
        .map_err(|_| BAD)?;
    let input = input - output.max(0.);
    if !(-36.0..=36.).contains(&output) || !(-36.0..=0.).contains(&input) || bands.len() > 32 {
        return Err(Error::Dsp);
    }
    let mut fields = Fields::new();
    for (k, v) in [
        ("mode", "0"),
        ("decramp", "0"),
        ("splitChannels", "true"),
        ("pitchLeft", "0"),
        ("pitchRight", "0"),
        ("balance", "0"),
    ] {
        fields.insert(k.into(), v.into());
    }
    fields.insert("numBands".into(), bands.len().max(1).to_string());
    fields.insert("inputGain".into(), input.to_string());
    let mut result = replace_group(data, &group, fields)?;
    for (e, side) in ["left", "right"].iter().enumerate() {
        let mut fields = Fields::new();
        // EE binds all 32 LSP bands even when numBands hides some of them.
        for i in 0..32 {
            let mut put = |key: &str, v: String| {
                fields.insert(format!("band{i}{key}"), v);
            };
            put("Solo", "false".into());
            if let Some(b) = bands.get(i).filter(|b| b.gain[e] != 0.) {
                put("Type", "1".into());
                put("Mode", "6".into());
                put("Slope", "0".into());
                put("Mute", "false".into());
                put("Frequency", b.hz.to_string());
                put("Q", b.q.to_string());
                put("Gain", b.gain[e].to_string());
            } else {
                put("Type", "0".into());
            }
        }
        result = replace_group(&result, &format!("[soe][Equalizer#{id}#{side}]"), fields)?;
    }
    Ok(result)
}

fn read(path: &Path) -> Result<String> {
    match fs::symlink_metadata(path) {
        Ok(m) if m.is_file() => fs::read_to_string(path).map_err(|_| BAD),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(String::new()),
        _ => Err(BAD),
    }
}

fn commit(
    dir: &Path,
    config: &str,
    id: u32,
    bands: &[Band],
    input: f64,
    validate: impl Fn() -> Result<()>,
) -> Result<()> {
    let path = dir.join("equalizerrc");
    if !instances(config)?.contains(&id) {
        return Err(BAD);
    }
    let old = read(&path)?;
    let new = patch(&old, id, bands, input)?;
    if patch(&new, id, bands, input)? != new {
        return Err(BAD);
    }
    // Respect KConfig's writer lock. Stage and fsync one complete replacement
    // before checking the running app, membership and source bytes again.
    struct Lock(PathBuf);
    impl Drop for Lock {
        fn drop(&mut self) {
            let _ = fs::remove_file(&self.0);
        }
    }
    let lock = path.with_extension("lock");
    let file = fs::File::options()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(&lock)
        .map_err(|_| Error::Write)?;
    let _cleanup = Lock(lock);
    file.try_lock().map_err(|_| Error::Write)?;
    crate::replace(&path, new.as_bytes(), || {
        validate()?;
        if read(&dir.join("easyeffectsrc"))? != config || read(&path)? != old {
            return Err(BAD);
        }
        Ok(())
    })
}
pub fn apply(requested: Option<u32>, bands: &[Band], input: f64) -> Result<()> {
    let ee = detect()?;
    if ee.closed().is_err()
        && crate::ask(
            "Quit EasyEffects completely, then press Enter (or type cancel)",
            "continue",
        )? != "continue"
    {
        return Err(Error::Input("cancelled"));
    }
    ee.closed()?;
    let config = read(&ee.dir.join("easyeffectsrc"))?;
    let ids = instances(&config)?;
    let id = match requested {
        Some(n) if ids.contains(&n) => n,
        Some(_) => return Err(Error::Input("selected output EQ is absent")),
        None if ids.len() == 1 => ids[0],
        None => {
            println!("Output equalizer instance numbers {ids:?}");
            crate::ask("Choose a number", "cancel")?
                .parse()
                .ok()
                .filter(|v| ids.contains(v))
                .ok_or(Error::Input("no valid instance selected"))?
        }
    };
    println!(
        "Update only output equalizer#{id} in {}. Bypass and output trim are retained.",
        ee.dir.display()
    );
    if crate::ask("Type apply to replace its filters", "cancel")? != "apply" {
        return Err(Error::Input("cancelled"));
    }
    commit(&ee.dir, &config, id, bands, input, || ee.closed())?;
    println!("Saved output equalizer#{id}. Reopen EasyEffects to use it.");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    const CHAIN: &str = "[StreamInputs]\nplugins=equalizer#1\n[StreamOutputs]\nplugins=equalizer#0,compressor#0,equalizer#12,limiter#0\nblocklist=a,b\noutputDevice=speaker\n";
    const OTHER: &str = "[sie][Equalizer#12]\ninputGain=7\n[soe][Equalizer#0]\nnumBands=4\n[soe][Equalizer#0#left]\nband1Gain=4\n";
    const EQ: &str = "[soe][Equalizer#12]\nviewLeftChannel=false\nbypass=true\noutputGain=2\nnumBands=32\n[soe][Equalizer#12#right]\nband0Width=3.5\nband12Type=1\nband12Solo=true\nband12Q=8\n";
    const B: Band = Band {
        hz: 1000.,
        q: 2.,
        gain: [0., 4.],
        measured: true,
    };

    #[test]
    fn selected_instance_only() {
        assert_eq!(instances(CHAIN).unwrap(), [0, 12]);
        for config in [
            "",
            "[StreamInputs]\nplugins=equalizer#0",
            "[StreamOutputs]\nplugins=equalizer#1,equalizer#1",
            "[StreamOutputs]\nplugins=equalizer#01",
        ] {
            assert!(instances(config).is_err());
        }
        let v = patch(&format!("{OTHER}{EQ}"), 12, &[B], -5.).unwrap();
        assert!(v.starts_with(OTHER));
        for item in [
            "viewLeftChannel=false",
            "bypass=true",
            "outputGain=2",
            "inputGain=-7",
            "numBands=1",
            "band0Width=3.5",
            "band12Type=0",
            "band12Solo=false",
            "band12Q=8",
            "band0Mode=6",
            "band0Gain=4",
            "band0Frequency=1000",
            "band0Slope=0",
            "band0Q=2",
            "splitChannels=true",
        ] {
            assert!(v.lines().any(|s| s == item), "{item}");
        }
        for (side, kind) in [("left", "0"), ("right", "1")] {
            assert_eq!(
                setting(&v, &format!("[soe][Equalizer#12#{side}]"), "band0Type").unwrap(),
                Some(kind)
            );
        }
        assert!(patch(EQ, 12, &[B], -36.).is_err());
        assert!(patch(&format!("{EQ}{EQ}"), 12, &[B], -1.).is_err());
        assert!(patch("[soe][Equalizer#12][$i]", 12, &[B], -1.).is_err());
        assert!(patch("", 12, &[], 0.).unwrap().contains("numBands=1"));
    }
    #[test]
    fn cancellation_and_stale_configuration_never_publish_partial_settings() {
        let dir = std::env::temp_dir().join(format!("adaptsound-eq-test-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let eq = dir.join("equalizerrc");
        let main = dir.join("easyeffectsrc");
        fs::write(&eq, EQ).unwrap();
        fs::write(&main, CHAIN).unwrap();
        let lock = dir.join("equalizerrc.lock");
        fs::write(&lock, "other writer").unwrap();
        assert!(commit(&dir, CHAIN, 12, &[B], -5., || Ok(())).is_err());
        assert_eq!(read(&lock).unwrap(), "other writer");
        fs::remove_file(lock).unwrap();
        assert!(commit(&dir, CHAIN, 12, &[B], -5., || Err(Error::Pause)).is_err());
        assert!(commit(&dir, CHAIN, 1, &[B], -5., || Ok(())).is_err());
        assert!(
            commit(&dir, CHAIN, 12, &[B], -5., || {
                fs::write(&main, "new").unwrap();
                Ok(())
            })
            .is_err()
        );
        assert_eq!(read(&eq).unwrap(), EQ);
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 2);
        fs::write(&main, CHAIN).unwrap();
        commit(&dir, CHAIN, 12, &[B], -5., || Ok(())).unwrap();
        assert_eq!(read(&eq).unwrap(), patch(EQ, 12, &[B], -5.).unwrap());
        assert_eq!(read(&main).unwrap(), CHAIN);
        fs::remove_dir_all(dir).unwrap();
    }
}
