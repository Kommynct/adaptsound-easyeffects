"""Run from repository root. Only temporary copies of the two Rust trees are instrumented."""
import math
import os
from pathlib import Path
import shutil
import subprocess
import tempfile

BASE = "2be373d"
ROOT = Path.cwd()


def patch(path, old, new):
    text = path.read_text()
    assert text.count(old) == 1, old
    path.write_text(text.replace(old, new))


def simulate(folder, baseline):
    folder.mkdir()
    if baseline:
        archive = subprocess.check_output(["git", "archive", BASE, "Cargo.toml", "Cargo.lock", "src"])
        subprocess.run(["tar", "-xf", "-", "-C", folder], input=archive, check=True)
    else:
        for name in ("Cargo.toml", "Cargo.lock"):
            shutil.copy(name, folder)
        shutil.copytree("src", folder / "src")
    src = folder / "src"
    driver = Path("src/compare.rs").read_text().split("#[derive(Default)]")[0]
    if baseline:
        # No change to any decision, stimulus or estimate. Capture the posterior
        # before returning. An old first-heard bin T covers (T-5,T].
        patch(src / "main.rs", "    catches: u32,", "    catches: u32,\n    bounds: BTreeMap<tester::Task,[i32;4]>,")
        patch(src / "tester.rs", "Debug, PartialEq", "Debug, PartialEq, Eq, PartialOrd, Ord")
        patch(src / "tester.rs", "s.record(t, db);", "s.record(t, db); s.bounds.insert(t, crate::bayes::LAST.get());")
        patch(src / "bayes.rs", "return Ok(level(mode));", """
                    LAST.set([0.05,0.25,0.75,0.95].map(|mut q:f64|{
                        for (i,&p) in weights.iter().enumerate(){
                            if q<=p{return (10.*(level(i) as f64-5.+5.*q/p)).round() as i32;}
                            q-=p;
                        }
                        -400
                    }));
                    return Ok(level(mode));""")
        with (src / "bayes.rs").open("a") as dest:
            dest.write("thread_local!{pub static LAST:std::cell::Cell<[i32;4]>=const{std::cell::Cell::new([0;4])};}")
        driver = driver.replace("player: &mut listener,", "player: &mut listener, volume: &mut Mock::default(),")
        with (src / "dsp.rs").open("a") as dest:
            dest.write("pub fn fit(s:&Session,_:u32)->Result<Vec<Band>>{Ok(bands(s))}\n")
            dest.write("pub fn response" + Path("src/dsp.rs").read_text().split("pub fn response")[1].split("#[cfg(test)]")[0])
    (src / "compare.rs").write_text(driver + Path("tools/paired.rs").read_text())
    rows = folder / "rows"
    rows.mkdir()
    env = dict(os.environ, ROWS=str(rows), CARGO_PROFILE_TEST_OPT_LEVEL="3",
               CARGO_TARGET_DIR=str(ROOT / "target" / ("paired-old" if baseline else "paired-new")))
    subprocess.run(["cargo", "test", "--locked", "paired_rows"], cwd=folder, env=env, check=True)
    return {int(a[2]): (a[:2], list(map(float, a[3:]))) for p in rows.iterdir()
            for a in map(str.split, p.read_text().splitlines())}


def metrics(rows):
    trials = sorted(x[0] for x in rows)
    errors = [e for row in rows for e in row[1:17]]
    n = len(errors)
    if not n:
        return "no pairs"
    total = lambda i: sum(row[i] for row in rows)
    return (f"{sum(trials)/len(rows):.2f} {trials[len(rows)//2]:.0f} {trials[int(.95*len(rows))]:.0f} "
            f"{sum(map(abs,errors))/n:.3f} {math.sqrt(sum(e*e for e in errors)/n):.3f} {sum(errors)/n:+.3f} "
            f"{100*sum(abs(e)>5 for e in errors)/n:.2f} {100*sum(abs(e)>10 for e in errors)/n:.3f} "
            f"{total(17)/n:.3f} {math.sqrt(total(18)/n):.3f} "
            f"{100*total(20)/n:.2f} {100*total(19)/n:.2f} {total(21)/n:.2f} "
            f"{total(22):.0f} {100*total(23)/total(24):.2f}")


with tempfile.TemporaryDirectory() as tmp:
    old, new = [simulate(Path(tmp) / name, name == "old") for name in ("old", "new")]
    assert old.keys() == new.keys() and len(old) == 60000
    print("set case method pairs failures mean median p95 MAE RMSE bias >5% >10% EQ-MAE EQ-RMSE cover50 cover90 width90 warnings catches%")
    for start in (20000, 40000, 180000):
        for case in [-1] + list(range(14 if start == 180000 else 8)):
            ids = [i for i, (key, _) in old.items() if int(key[0]) == start and
                   (int(key[1]) == case if case >= 0 else int(key[1]) < 8)]
            paired = [i for i in ids if len(old[i][1]) == len(new[i][1]) == 25]
            for name, data in (("old", old), ("new", new)):
                failed = sum(len(data[i][1]) == 1 for i in ids)
                print(start, case, name, len(paired), failed, metrics([data[i][1] for i in paired]))
                if case in (11, 12):
                    assert failed == len(ids)
