use crate::{Error, Result, command, dsp::Band, home, xdg};
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

const APP: &str = "com.github.wwmm.easyeffects";
const EQ: &str = "equalizer#0";
const LIMITER: &str = "limiter#0";

pub trait Effects {
    fn call(&self, args: &[&str]) -> Option<String>;
    fn active(&self) -> bool {
        self.call(&["-b", "3"]).is_some_and(|v| v.trim() == "2")
    }
}
pub struct Install {
    pub flatpak: bool,
    pub dir: PathBuf,
    pub help: String,
    pub limiter: bool,
}
// Same read-only request as 8.3.3 LocalClient::getGlobalBypass. Avoid
// starting a Qt process on every presentation. Flatpak has its own socket.
fn native_active() -> std::io::Result<bool> {
    use std::{
        io::{Read, Write},
        os::unix::net::UnixStream,
        time::Duration,
    };
    let runtime = std::env::var_os("XDG_RUNTIME_DIR").ok_or(std::io::ErrorKind::NotFound)?;
    let mut server = UnixStream::connect(PathBuf::from(runtime).join("EasyEffectsServer"))?;
    server.set_read_timeout(Some(Duration::from_millis(500)))?;
    server.write_all(b"get_global_bypass\n")?;
    let mut state = [0];
    server.read_exact(&mut state)?;
    Ok(state[0] == b'2')
}
impl Effects for Install {
    fn active(&self) -> bool {
        if !self.flatpak
            && let Ok(active) = native_active()
        {
            return active;
        }
        self.call(&["-b", "3"]).is_some_and(|v| v.trim() == "2")
    }

    fn call(&self, args: &[&str]) -> Option<String> {
        let mut cmd = if self.flatpak {
            Command::new("flatpak")
        } else {
            Command::new("easyeffects")
        };
        if self.flatpak {
            cmd.args(["run", APP]);
        }
        command(cmd.args(args))
    }
}
fn schema(version: &str) -> Result<()> {
    if version.trim() == "easyeffects 8.3.3" {
        Ok(())
    } else {
        Err(Error::Schema(version.trim().into()))
    }
}

// Check LV2 plugin revisions against the installed 1.2.37 TTL metadata.
// Nix wraps the binary with a private LV2_PATH.
fn plugins(flatpak: bool) -> Result<bool> {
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
            for field in bytes.split(|&x| x == 0 || x == b':') {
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
    if !matches("para_equalizer_x32_lr.ttl", "lv2:microVersion 41 ;") {
        return Err(Error::Schema(
            "unverified LSP para_equalizer_x32_lr revision".into(),
        ));
    }
    Ok(matches("sc_limiter_stereo.ttl", "lv2:microVersion 38 ;"))
}

pub fn detect(skip: bool) -> Result<Install> {
    let mut ee = Install {
        flatpak: false,
        dir: PathBuf::new(),
        help: String::new(),
        limiter: false,
    };
    let version = if let Some(v) = ee.call(&["--version"]) {
        v
    } else {
        ee.flatpak = true;
        ee.call(&["--version"]).ok_or(Error::Missing)?
    };
    schema(&version)?;
    ee.dir = if ee.flatpak {
        home()?.join(".var/app").join(APP).join("data")
    } else {
        xdg("XDG_DATA_HOME", ".local/share")?
    }
    .join("easyeffects/output");
    ee.help = ee.call(&["--help"]).unwrap_or_default();
    ee.limiter = plugins(ee.flatpak)? && !skip;
    println!(
        "{} ({}) • {} • limiter {}",
        version.trim(),
        if ee.flatpak { "Flatpak" } else { "native" },
        ee.dir.display(),
        if ee.limiter {
            "on"
        } else if skip {
            "skipped"
        } else {
            "unavailable or unverified"
        }
    );
    Ok(ee)
}

pub fn load(ee: &dyn Effects, help: &str, name: &str, path: &Path) -> Result<()> {
    let failure = || Error::Load(path.to_owned());
    if !path.is_file()
        || path
            .parent()
            .and_then(Path::parent)
            .is_some_and(|base| base.join("input").join(format!("{name}.json")).exists())
    {
        return Err(failure());
    }
    ee.call(&["-l", name]).ok_or_else(failure)?;
    let ok = if help.contains("--last-loaded-preset ") {
        ee.call(&["-a", "output"]).is_some_and(|s| s.trim() == name)
    } else if help.contains("--last-loaded-presets") {
        ee.call(&["-s"]).is_some_and(|s| {
            s.lines().any(|line| {
                line.split_once(": ")
                    .is_some_and(|(typ, v)| typ.eq_ignore_ascii_case("output") && v == name)
            })
        })
    } else {
        // -p lists available names. It cannot attest to activation.
        false
    };
    if !ok {
        return Err(failure());
    }
    println!("Confirmed EasyEffects output preset {name}");
    Ok(())
}

// Source: v8.3.3 {equalizer,limiter}_preset.cpp, presets_manager.cpp and KConfig.
pub fn preset(bands: &[Band], input: f64, limiter: bool) -> Value {
    let mut eq = json!({"bypass":false,"input-gain":input,"output-gain":0.0,"mode":"IIR",
        "decramp":"Off","split-channels":true,"balance":0.0,"pitch-left":0.0,"pitch-right":0.0,
        "num-bands":bands.len()});
    for (e, side) in ["left", "right"].iter().enumerate() {
        for (i, b) in bands.iter().enumerate() {
            eq[*side][format!("band{i}")] = json!({"type":"Bell","mode":"APO (DR)","slope":"x1",
                "solo":false,"mute":false,"gain":b.gain[e],"frequency":b.hz,"q":b.q,"width":4.0});
        }
    }
    let mut output = json!({"blocklist":[],"plugins_order":[EQ],(EQ):eq});
    if limiter {
        output["plugins_order"] = json!([EQ, LIMITER]);
        output[LIMITER] = json!({"mode":"Herm Thin","oversampling":"None","dithering":"None",
            "sidechain-type":"Internal","bypass":false,"input-gain":0.0,"output-gain":0.0,
            "lookahead":5.0,"attack":5.0,"release":5.0,"threshold":-1.0,"sidechain-preamp":0.0,
            "stereo-link":100.0,"alr-attack":5.0,"alr-release":50.0,"alr-knee":0.0,
            "alr-knee-smooth":-5.0,"alr":false,"gain-boost":false,
            "input-to-sidechain":-80.01,"input-to-link":-80.01,"sidechain-to-input":-80.01,
            "sidechain-to-link":-80.01,"link-to-input":-80.01,"link-to-sidechain":-80.01});
    }
    json!({"output":output})
}

#[test]
fn only_verified_schema() {
    assert!(schema("easyeffects 8.3.3\n").is_ok());
    assert!(schema("easyeffects 8.3.30").is_err());
}
