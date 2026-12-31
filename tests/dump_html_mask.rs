//! `--dump-html --mask-secrets` (#365): a dump is what gets sent on, so the secrets a transcript
//! carries are `*` in the file — and only when asked; without the flag the page is as it was.
use std::process::Command;

#[test]
fn a_dump_masks_the_secrets_it_carries_only_when_asked() {
    let dir = std::env::temp_dir().join(format!("cr-dump-mask-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    // Assembled here, so no line of this source is a whole key (CI runs gitleaks over it).
    let key = format!("ghp_{}", "Q".repeat(36));
    let path = dir.join("0f0e0d0c-0000-4000-8000-000000000365.jsonl");
    std::fs::write(
        &path,
        format!(
            "{}\n",
            serde_json::json!({
                "type": "user", "cwd": "/w", "sessionId": "0f0e0d0c-0000-4000-8000-000000000365",
                "version": "2.1.300", "timestamp": "2026-10-02T00:00:00Z",
                "message": {"role": "user", "content": [{"type": "text", "text": format!("push with {key} please")}]}
            })
        ),
    )
    .unwrap();
    let dump = |extra: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_agent-replay"))
            .arg(&path)
            .args(["--dump-html", "-"])
            .args(extra)
            .env("CLAUDE_REPLAY_CACHE", dir.join("cache"))
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        (
            String::from_utf8_lossy(&out.stdout).into_owned(),
            String::from_utf8_lossy(&out.stderr).into_owned(),
        )
    };
    let (plain, _) = dump(&[]);
    assert!(
        plain.contains(&key),
        "without the flag the page is as it was"
    );
    let (masked, err) = dump(&["--mask-secrets"]);
    assert!(!masked.contains(&key), "with it, the key is gone");
    assert!(!masked.contains("QQQQ"), "no piece of it either");
    assert!(
        masked.contains(&"*".repeat(40)) && masked.contains("push with "),
        "…replaced by *, the words kept"
    );
    // The prompt's words appear more than once in the stream (its head and its body): each is masked.
    assert!(
        err.contains("masked ") && err.contains("secret(s)"),
        "and it says so: {err}"
    );
    assert_eq!(
        masked.len(),
        plain.len(),
        "the same length: only bytes inside strings change"
    );
}

/// `fill` over and over, `n` characters of it.
fn of(fill: &str, n: usize) -> String {
    fill.repeat(n / fill.len() + 1)[..n].to_string()
}

/// Where `text` still shows four letters in a row of `fill` repeated, with a little around them.
fn shown(text: &str, fill: &str) -> Option<String> {
    let twice = fill.repeat(4);
    let at = (0..fill.len()).find_map(|i| text.find(&twice[i..i + 4]))?;
    let from = (0..=at.saturating_sub(60))
        .rev()
        .find(|&i| text.is_char_boundary(i))
        .unwrap_or(0);
    Some(text[from..].chars().take(120).collect())
}

/// #s1448: nothing of a secret anywhere in a masked file, the Turns pane's labels and the page's
/// title included: a key glued to a word once the label drops the marks between them, one cut at
/// the label's width, and one in the session's own title. A dump without the flag is the page it
/// was.
#[test]
fn a_masked_dump_shows_no_piece_of_a_secret_in_its_labels_or_title() {
    let dir = std::env::temp_dir().join(format!("cr-dump-labels-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let sid = "0f0e0d0c-0000-4000-8000-000000001448";
    // Assembled here, so no line of this source is a whole key (CI runs gitleaks over it).
    let token = |fill: &str| format!("{}{}", ["sk", "ant", "api03-"].join("-"), of(fill, 40));
    let pem = |fill: &str| {
        let tail = ["PRIVATE", "KEY-----"].join(" ");
        format!(
            "-----BEGIN RSA {tail}\n{}\n-----END RSA {tail}",
            of(fill, 64)
        )
    };
    // `column` characters of short words, ending in a space.
    let pad = |column: usize| match column {
        0 => String::new(),
        n if n % 2 == 0 => "a ".repeat(n / 2),
        n => format!("bb {}", "a ".repeat((n - 3) / 2)),
    };
    let mut fills: Vec<(&str, &str)> = Vec::new();
    let mut prompts = Vec::new();
    fills.push(("a key behind code", "Zjq2"));
    prompts.push(format!("key`{}` please", token("Zjq2")));
    fills.push(("a JWT behind bold", "Wxq3"));
    prompts.push(format!(
        "glued**eyJ{}.eyJ{}.{}** now",
        of("Wxq3", 21),
        of("Wxq3", 21),
        of("Wxq3", 24)
    ));
    fills.push(("a bearer behind a link", "Vkq4"));
    prompts.push(format!(
        "see[Bearer {}](https://tern.example/x)",
        of("Vkq4", 32)
    ));
    fills.push(("a key behind a space", "Ybq5"));
    prompts.push(format!("use {} now", token("Ybq5")));
    fills.push(("a key cut at the label's width", "Gdq6"));
    fills.push(("a URL's password cut", "Hfq7"));
    fills.push(("a private key cut", "Lmq8"));
    for column in (0..=46).filter(|&c| c != 1) {
        prompts.push(format!("{}{}", pad(column), token("Gdq6")));
        prompts.push(format!(
            "{}https://hong:{}@tern.example/r.git",
            pad(column),
            of("Hfq7", 30)
        ));
        prompts.push(format!("{}{}", pad(column), pem("Lmq8")));
    }
    // In the title: one key glued to a word, which the records hold too, and one of its own.
    fills.push(("the session's title", "Ntq9"));
    let mut lines: Vec<serde_json::Value> = prompts
        .iter()
        .map(|text| {
            serde_json::json!({
                "type": "user", "cwd": "/w", "sessionId": sid,
                "version": "2.1.300", "timestamp": "2026-10-02T00:00:00Z",
                "message": {"role": "user", "content": [{"type": "text", "text": text}]}
            })
        })
        .collect();
    lines.push(serde_json::json!({
        "type": "custom-title", "sessionId": sid,
        "customTitle": format!("tern{} and {}", token("Ybq5"), token("Ntq9"))
    }));
    let path = dir.join(format!("{sid}.jsonl"));
    let text: String = lines.iter().map(|v| format!("{v}\n")).collect();
    std::fs::write(&path, text).unwrap();
    let run = |args: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_agent-replay"))
            .arg(&path)
            .args(args)
            .env("CLAUDE_REPLAY_CACHE", dir.join("cache"))
            .current_dir(&dir)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let err = String::from_utf8_lossy(&out.stderr);
        if let Some(count) = err.lines().find(|l| l.starts_with("masked ")) {
            eprintln!("{args:?}: {count}");
        }
        String::from_utf8(out.stdout).unwrap()
    };
    let plain = run(&["--dump-html", "-"]);
    let masked = run(&["--dump-html", "-", "--mask-secrets"]);
    // What a dump without the flag holds, the fixture's own folder aside: compare across a change.
    let here = plain.replace(dir.to_str().unwrap(), "DIR");
    let hash = here.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    });
    eprintln!("plain dump: {} bytes, {hash:016x}", here.len());
    assert_eq!(masked.len(), plain.len(), "the same length");
    let title = |page: &str| {
        let from = page.find("<title>").unwrap();
        page[from..page.find("</title>").unwrap()].to_string()
    };
    assert!(
        title(&plain).contains("Ntq9Ntq9"),
        "premise: the title carries its key: {}",
        title(&plain)
    );
    let mut leaks = Vec::new();
    for (name, fill) in &fills {
        assert!(shown(&plain, fill).is_some(), "premise: {name}");
        if let Some(around) = shown(&masked, fill) {
            leaks.push(format!("{name}: {around}"));
        }
    }
    assert!(leaks.is_empty(), "in the file:\n{}", leaks.join("\n"));

    // The directory bundle: its page's title, and every stream.
    run(&["--dump-all-html", "bundle", "--mask-secrets"]);
    let mut read = 0;
    for entry in std::fs::read_dir(dir.join("bundle")).unwrap() {
        let file = entry.unwrap().path();
        let Ok(text) = std::fs::read_to_string(&file) else {
            continue;
        };
        read += 1;
        for (name, fill) in &fills {
            assert_eq!(
                shown(&text, fill),
                None,
                "{name}, in the bundle's {}",
                file.display()
            );
        }
    }
    assert!(read >= 2, "the page and its stream");
}
