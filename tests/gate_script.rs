//! #s1258: `scripts/gate/gate.sh` says how the comparison went in its exit status as well as in its
//! last line. It printed `BYTE-IDENTICAL: FAIL` and exited 0, so a caller that read the status, as
//! `a && b && gate.sh` does, took a failed gate for a passed one. The real scripts run here in a
//! scratch tree, with stand-ins for `cargo` and for the viewer, so nothing is built.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// Writes `text` at `path`, ready to run. A child writes the final file, so no other test's fork
/// holds it open for writing when it is run (`Text file busy` on Linux).
fn put_script(path: &Path, text: &str) {
    let source = path.with_extension("src");
    std::fs::write(&source, text).unwrap();
    let made = Command::new("install")
        .args(["-m", "755"])
        .arg(&source)
        .arg(path)
        .status()
        .unwrap();
    assert!(made.success());
}

/// A tree with the gate's scripts, a viewer that prints one line whatever it is asked, and the
/// frozen inputs' names.
fn tree(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("gate-script-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    for d in ["repo/scripts/gate", "repo/target/release", "bin", "data"] {
        std::fs::create_dir_all(dir.join(d)).unwrap();
    }
    let scripts = Path::new(env!("CARGO_MANIFEST_DIR")).join("scripts/gate");
    for f in ["gate.sh", "gate-dir.sh"] {
        std::fs::copy(scripts.join(f), dir.join("repo/scripts/gate").join(f)).unwrap();
    }
    let verify = std::fs::read_to_string(scripts.join("verify.sh")).unwrap();
    put_script(&dir.join("repo/scripts/gate/verify.sh"), &verify);
    put_script(&dir.join("bin/cargo"), "#!/bin/sh\nexit 0\n");
    put_script(
        &dir.join("repo/target/release/agent-replay"),
        "#!/bin/sh\necho 'what it draws'\n",
    );
    for f in [
        "frozen_self",
        "frozen_claude_sa",
        "frozen_codex",
        "frozen_codex_desktop",
    ] {
        std::fs::write(dir.join("data").join(format!("{f}.jsonl")), "{}\n").unwrap();
    }
    dir
}

fn gate(dir: &Path) -> Output {
    let path = format!(
        "{}:{}",
        dir.join("bin").display(),
        std::env::var("PATH").unwrap_or_default()
    );
    Command::new("bash")
        .arg(dir.join("repo/scripts/gate/gate.sh"))
        .env("PATH", path)
        .env("SC_GATE_DIR", dir.join("data"))
        .output()
        .expect("bash scripts/gate/gate.sh")
}

/// The last line it printed, and whether it exited 0.
fn said(out: &Output) -> (String, bool) {
    let text = String::from_utf8_lossy(&out.stdout);
    let last = text.lines().last().unwrap_or_default().to_string();
    (last, out.status.success())
}

#[test]
fn the_gate_exits_as_its_last_line_says() {
    let dir = tree("says");
    let base = dir.join("data/BASE");

    // No BASE to compare with.
    let none = gate(&dir);
    assert_eq!(said(&none), ("BYTE-IDENTICAL: FAIL".into(), false));

    // The same bytes.
    std::fs::create_dir_all(&base).unwrap();
    std::fs::write(base.join("self.dump.txt"), "what it draws\n").unwrap();
    let same = gate(&dir);
    assert_eq!(
        said(&same),
        ("BYTE-IDENTICAL: PASS".into(), true),
        "{}",
        String::from_utf8_lossy(&same.stdout)
    );

    // Other bytes in one file: the word and the status both say so.
    std::fs::write(base.join("self.dump.txt"), "what it drew\n").unwrap();
    let other = gate(&dir);
    let text = String::from_utf8_lossy(&other.stdout).into_owned();
    assert!(text.contains("DIFF: self.dump.txt"), "{text}");
    assert_eq!(said(&other), ("BYTE-IDENTICAL: FAIL".into(), false));

    let _ = std::fs::remove_dir_all(&dir);
}
