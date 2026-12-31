//! The kit's conformance check (`kit/conform.mjs`) on the size of a request's body (#s1429), against
//! a stand-in host whose limits the test sets (`conform_kit/stand_in.mjs`): a table mounted from
//! this crate has the right ones, so it can't show that a host with others is told.

#[path = "conform_kit/mod.rs"]
mod conform_kit;

use std::io::{BufRead, BufReader};
use std::path::Path;
use std::process::{Child, Command, Stdio};

/// What the contract gives `resolve`, and what it gives every other route.
const RESOLVE: &str = "327680";
const OTHERS: &str = "65536";

/// A stand-in host, and where it serves. It ends with the test, however that ends.
struct StandIn(Child, String);

impl Drop for StandIn {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// `None` where the host can't serve at its address: a machine without IPv6.
fn stand_in(args: &[&str]) -> Option<StandIn> {
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/conform_kit/stand_in.mjs");
    let mut child = Command::new("node")
        .arg(script)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut base = String::new();
    BufReader::new(child.stdout.take().unwrap())
        .read_line(&mut base)
        .unwrap();
    let served = StandIn(child, base.trim().to_string());
    (!served.1.is_empty()).then_some(served)
}

/// Whether there is a node to run the check with, as [`conform_kit::run`] has it.
fn node() -> bool {
    let found = conform_kit::real_node().is_some();
    if !found {
        eprintln!("skip: no `node` on PATH to run the conformance check");
    }
    found
}

/// What the rule `id` says of a host with `args`: its status, and why.
fn says(id: &str, args: &[&str]) -> Option<(String, String)> {
    let host = stand_in(args)?;
    let out = conform_kit::run(&host.1, &[]).unwrap();
    let rule = out.result(id);
    let word = |k: &str| rule[k].as_str().unwrap_or("").to_string();
    Some((word("status"), word("detail")))
}

/// mdrev's viewer puts up to 256 KiB in one `resolve` and takes a 413 as its answer to all it asked
/// about: a host that takes less loses the pictures and links of a large document, in the pane or in
/// a tab of its own, whichever address has the small limit.
#[test]
fn a_host_that_takes_less_than_a_whole_resolve_is_told_at_which_address() {
    if !node() {
        return;
    }
    let resolve = |args: &[&str]| says("request.resolve-limit", args).unwrap();
    let (status, detail) = resolve(&[RESOLVE, RESOLVE]);
    assert_eq!(status, "pass", "{detail}");
    assert!(
        detail.starts_with("262,14") && detail.contains("/api/mdrev/ and /api/mdrev-review/"),
        "a whole call, or a byte short of it, at both addresses: {detail}"
    );

    let (status, detail) = resolve(&[RESOLVE]);
    assert_eq!(status, "pass", "a host may serve the pane alone: {detail}");
    assert!(!detail.contains("mdrev-review"), "{detail}");

    for (limits, at) in [
        ([OTHERS, RESOLVE], "/api/mdrev/resolve"),
        ([RESOLVE, OTHERS], "/api/mdrev-review/resolve"),
        // Less than 256 KiB by a few thousand bytes, which a call that isn't whole gets by.
        (["256000", RESOLVE], "/api/mdrev/resolve"),
        ([RESOLVE, "262000"], "/api/mdrev-review/resolve"),
    ] {
        let (status, detail) = resolve(&limits);
        assert_eq!(status, "fail", "{limits:?}: {detail}");
        assert!(
            detail.contains(at) && detail.contains("answered 413"),
            "{limits:?} is told where: {detail}"
        );
        assert_eq!(detail.matches("answered 413").count(), 1, "{detail}");
    }
    let (_, detail) = resolve(&[OTHERS, OTHERS]);
    assert_eq!(detail.matches("answered 413").count(), 2, "both: {detail}");
}

/// The rule on a body that is too large speaks to the server over a socket of its own. TLS takes no
/// address for a server's name (Node 26 throws on one), and a socket takes no brackets round an
/// IPv6 address.
#[test]
fn a_body_too_large_is_asked_about_at_an_address_too() {
    if !node() {
        return;
    }
    let dir = std::env::temp_dir().join(format!("cm-conform-limits-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (key, cert) = (dir.join("key.pem"), dir.join("cert.pem"));
    let secure = certificate(&key, &cert);
    // The check's node, which this process starts, trusts the stand-in's certificate.
    std::env::set_var("NODE_EXTRA_CA_CERTS", &cert);
    let tls = ["--tls", key.to_str().unwrap(), cert.to_str().unwrap()];
    for address in ["127.0.0.1", "::1"] {
        for tls in [&[][..], &tls] {
            if !tls.is_empty() && !secure {
                eprintln!("skip: no `openssl` on PATH to make the stand-in's certificate");
                continue;
            }
            let args = [&[RESOLVE, "--host", address][..], tls].concat();
            let Some((status, detail)) = says("request.body-limit", &args) else {
                assert_eq!(address, "::1", "the host serves at {address}");
                eprintln!("skip: this machine has no {address}");
                continue;
            };
            assert_eq!(status, "pass", "{args:?}: {detail}");
            assert!(detail.ends_with("413"), "{args:?}: {detail}");
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A key and a certificate for this machine's two loopback addresses, made for this run.
fn certificate(key: &Path, cert: &Path) -> bool {
    Command::new("openssl")
        .args([
            "req", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "2",
        ])
        .args(["-subj", "/CN=stand-in"])
        .args(["-addext", "subjectAltName=IP:127.0.0.1,IP:::1"])
        .arg("-keyout")
        .arg(key)
        .arg("-out")
        .arg(cert)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}
