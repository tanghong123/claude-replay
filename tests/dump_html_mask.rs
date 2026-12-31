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

/// Base64, for the made-up session's one text image.
fn base64(bytes: &[u8]) -> String {
    let abc: Vec<char> = ('A'..='Z')
        .chain('a'..='z')
        .chain('0'..='9')
        .chain(['+', '/'])
        .collect();
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let n = chunk
            .iter()
            .enumerate()
            .fold(0, |n, (i, b)| n | usize::from(*b) << (16 - 8 * i));
        for i in 0..4 {
            out.push(if i <= chunk.len() {
                abc[n >> (18 - 6 * i) & 63]
            } else {
                '='
            });
        }
    }
    out
}

/// Every file under `root`: its name from there, and its bytes.
fn folder(root: &std::path::Path) -> std::collections::BTreeMap<String, Vec<u8>> {
    let mut files = std::collections::BTreeMap::new();
    let mut dirs = vec![root.to_path_buf()];
    while let Some(dir) = dirs.pop() {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                dirs.push(path);
            } else {
                let name = path.strip_prefix(root).unwrap().display().to_string();
                files.insert(name, std::fs::read(&path).unwrap());
            }
        }
    }
    files
}

/// #s1451: a masked directory bundle shows no piece of a secret in any file or file name, the
/// attachments it writes into `assets/` included, and its records still link them. A file that is
/// not text is written as it is, and named. Without the flag the folder is as it was.
#[test]
fn a_masked_bundle_shows_no_piece_of_a_secret_in_its_folder() {
    use serde_json::json;
    let dir = std::env::temp_dir().join(format!("cr-dump-assets-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let sid = "0f0e0d0c-0000-4000-8000-000000001451";
    std::fs::create_dir_all(dir.join(sid).join("subagents")).unwrap();
    // Assembled here, so no line of this source is a whole key (CI runs gitleaks over it).
    let key = |fill: &str| format!("{}{}", ["sk", "ant", "api03-"].join("-"), of(fill, 40));
    let fills = [
        ("a key in the prompt", "Aqv1"),
        ("a key in a short text file", "Bqv2"),
        ("a key in a file's name", "Cqv3"),
        ("a key in a second file's name", "Dqv4"),
        ("a key in a sub-agent's description", "Eqv5"),
        ("a key in a sub-agent's prompt", "Fqv6"),
        ("a key in a plan", "Gqv7"),
        ("a key in a plan file", "Hqv8"),
        ("a key in a long text file", "Jqv9"),
        ("a key in an SVG", "Kqw1"),
        ("a key in a sub-agent's file", "Lqw2"),
        (
            "a token used in the prompt, bare in a file and its name",
            "Mqw3",
        ),
        ("a key joined to a file's name by _", "Pqw5"),
        ("a token used in a file, bare in the prompt", "Nqw4"),
        (
            "a key in the name of a file that is only referred to",
            "Rqw6",
        ),
    ];
    let [in_prompt, short, name, second, described, asked, plan, plan_file, long, svg, childs] =
        std::array::from_fn(|i| key(fills[i].1));
    let joined = key("Pqw5");
    let referred = key("Rqw6");
    let [token, other] = [of("Mqw3", 32), of("Nqw4", 32)];
    let at = "2026-10-02T00:00:00Z";
    let file = |name: &str, content: &str| {
        json!({"type": "attachment", "timestamp": at, "attachment": {
            "type": "file", "filename": format!("/w/{name}"), "displayPath": name,
            "content": {"type": "text",
                "file": {"filePath": format!("/w/{name}"), "content": content}}}})
    };
    let tool = |id: &str, tool: &str, input: serde_json::Value| {
        json!({"type": "assistant", "timestamp": at, "message": {"role": "assistant",
            "content": [{"type": "tool_use", "id": id, "name": tool, "input": input}]}})
    };
    let drawing = format!("<svg xmlns=\"http://www.w3.org/2000/svg\"><text>{svg}</text></svg>");
    // The eight bytes a PNG starts with: not UTF-8.
    let png = "iVBORw0KGgo=";
    let image = |mime: &str, data: &str| json!({"type": "image", "source": {"type": "base64", "media_type": mime, "data": data}});
    let text_files = [
        ("notes.md", format!("tern\nexport TERN_KEY={short}\n")),
        (
            "long.md",
            format!(
                "heron\n{}export TERN_KEY={long}\n",
                "a line of the log\n".repeat(80)
            ),
        ),
        (&*format!("notes-{name}.txt"), "the first\n".to_string()),
        (&*format!("notes-{second}.txt"), "the second\n".to_string()),
        (&*format!("key_{joined}.txt"), "the third\n".to_string()),
        (
            &*format!("{token}.txt"),
            format!("the bare one is {token}\n"),
        ),
        (
            "curl.sh",
            format!("curl -H 'Authorization: Bearer {other}'\n"),
        ),
    ]
    .map(|(name, content)| (name.to_string(), content));
    let mut lines = vec![json!({"type": "user", "cwd": "/w", "sessionId": sid,
    "version": "2.1.300", "timestamp": at, "message": {"role": "user", "content": [
        {"type": "text", "text": format!(
            "the key is {in_prompt}, run curl -H 'Authorization: Bearer {token}' and keep \
             {other} by")},
        image("image/png", png),
        image("image/svg+xml", &base64(drawing.as_bytes())),
    ]}})];
    lines.extend(text_files.iter().map(|(name, content)| file(name, content)));
    lines.push(
        json!({"type": "attachment", "timestamp": at, "attachment": {
        "type": "compact_file_reference", "filename": format!("/w/ref-{referred}.txt"),
        "displayPath": format!("ref-{referred}.txt")}}),
    );
    lines.push(
        json!({"type": "attachment", "timestamp": at, "attachment": {
        "type": "plan_file_reference", "planFilePath": "/p/the-plan.md",
        "planContent": format!("# the plan\n{plan_file}\n")}}),
    );
    lines.push(tool(
        "ep1",
        "ExitPlanMode",
        json!({"plan": format!("# to do\n{plan}\n")}),
    ));
    lines.push(tool(
        "toolu_A",
        "Agent",
        json!({"subagent_type": "gp", "description": format!("dig {described}"),
            "prompt": format!("use {asked}")}),
    ));
    lines.push(json!({"type": "user", "timestamp": at,
        "toolUseResult": {"agentId": "a1", "status": "async_launched"},
        "message": {"content": [{"type": "tool_result", "tool_use_id": "toolu_A",
            "content": "async_launched"}]}}));
    let stream =
        |lines: &[serde_json::Value]| lines.iter().map(|v| format!("{v}\n")).collect::<String>();
    let path = dir.join(format!("{sid}.jsonl"));
    std::fs::write(&path, stream(&lines)).unwrap();
    std::fs::write(
        dir.join(sid).join("subagents").join("agent-a1.jsonl"),
        stream(&[
            json!({"type": "user", "timestamp": at, "message": {"content": format!("use {asked}")}}),
            file("child.md", &format!("lark\n{childs}\n")),
        ]),
    )
    .unwrap();

    let dump = |out: &str, extra: &[&str]| {
        let run = Command::new(env!("CARGO_BIN_EXE_agent-replay"))
            .arg(&path)
            .args(["--dump-all-html", out])
            .args(extra)
            .env("CLAUDE_REPLAY_CACHE", dir.join("cache"))
            .current_dir(&dir)
            .output()
            .unwrap();
        let err = String::from_utf8_lossy(&run.stderr).into_owned();
        assert!(run.status.success(), "{err}");
        (folder(&dir.join(out)), err)
    };
    let shows = |files: &std::collections::BTreeMap<String, Vec<u8>>, fill: &str| {
        files.iter().find_map(|(name, bytes)| {
            shown(name, fill)
                .map(|_| format!("the name {name}"))
                .or_else(|| {
                    shown(&String::from_utf8_lossy(bytes), fill)
                        .map(|around| format!("in {name}: {around}"))
                })
        })
    };
    // The files each stream's records link, by their `att_href`.
    let linked = |files: &std::collections::BTreeMap<String, Vec<u8>>| {
        let mut linked = Vec::new();
        for (name, bytes) in files {
            if name.ends_with(".jsonl") {
                for line in String::from_utf8_lossy(bytes).lines() {
                    if line.is_empty() {
                        continue;
                    }
                    let record: serde_json::Value = serde_json::from_str(line).unwrap();
                    if let Some(href) = record["head"]["att_href"].as_str() {
                        linked.push(href.to_string());
                    }
                }
            }
        }
        linked.sort();
        linked
    };
    let assets = |files: &std::collections::BTreeMap<String, Vec<u8>>| {
        files
            .keys()
            .filter(|name| name.starts_with("assets/"))
            .cloned()
            .collect::<Vec<_>>()
    };

    let (plain, err) = dump("plain", &[]);
    for (what, fill) in &fills {
        assert!(shows(&plain, fill).is_some(), "premise: {what}");
    }
    assert_eq!(linked(&plain), assets(&plain), "each file is linked");
    for (name, content) in &text_files {
        assert_eq!(
            plain[&format!("assets/{name}")],
            content.as_bytes(),
            "without the flag a file is as it was: {name}"
        );
    }
    assert_eq!(plain["assets/image.svg+xml"], drawing.as_bytes());
    let said: Vec<&str> = err.lines().collect();
    assert!(
        said.len() == 2 && said[0].starts_with("wrote ") && said[1].starts_with("  serve it:"),
        "without the flag nothing more is said: {err}"
    );

    let (masked, err) = dump("masked", &["--mask-secrets"]);
    let leaks: Vec<String> = fills
        .iter()
        .filter_map(|(what, fill)| shows(&masked, fill).map(|at| format!("{what}: {at}")))
        .collect();
    assert!(leaks.is_empty(), "{}", leaks.join("\n"));
    assert_eq!(
        assets(&masked).len(),
        assets(&plain).len(),
        "no file is lost"
    );
    assert_eq!(linked(&masked), assets(&masked), "each link names its file");
    // Each attachment has a word of its own, and the file that its record links holds it: the root
    // stream's records in the transcript's order, then the sub-agent's.
    let own: [(String, &[&str]); 2] = [
        (
            format!("{sid}.jsonl"),
            &[
                "PNG",
                "<svg",
                "tern",
                "heron",
                "the first",
                "the second",
                "the third",
                "the bare one",
                "curl -H",
                "# the plan",
                "# to do",
            ],
        ),
        ("a1.jsonl".to_string(), &["lark"]),
    ];
    for files in [&plain, &masked] {
        for (stream, words) in &own {
            let held: Vec<String> = String::from_utf8_lossy(&files[stream])
                .lines()
                .filter(|line| !line.is_empty())
                .filter_map(|line| {
                    let record: serde_json::Value = serde_json::from_str(line).unwrap();
                    let href = record["head"]["att_href"].as_str()?;
                    Some(String::from_utf8_lossy(&files[href]).into_owned())
                })
                .collect();
            assert_eq!(held.len(), words.len(), "{stream}");
            for (held, word) in held.iter().zip(*words) {
                assert!(
                    held.contains(word),
                    "each record links its own file: {word:?} is not in {held:.80}"
                );
            }
        }
    }
    let covered = |n: usize| "_".repeat(n);
    let stars = |n: usize| "*".repeat(n);
    for (file, content) in [
        (
            format!("notes-{}.txt", covered(name.len())),
            "the first\n".into(),
        ),
        (
            format!("notes-{}-1.txt", covered(second.len())),
            "the second\n".into(),
        ),
        (
            format!("key_{}.txt", covered(joined.len())),
            "the third\n".into(),
        ),
        (
            format!("{}.txt", covered(32)),
            format!("the bare one is {}\n", stars(32)),
        ),
        (
            "notes.md".into(),
            format!("tern\nexport TERN_KEY={}\n", stars(short.len())),
        ),
    ] {
        let found = masked.get(&format!("assets/{file}"));
        assert_eq!(
            found.map(|b| String::from_utf8_lossy(b).into_owned()),
            Some(content),
            "{file}: {:?}",
            assets(&masked)
        );
    }
    assert_eq!(masked["assets/image.png"], plain["assets/image.png"]);
    let unread: Vec<&str> = err
        .lines()
        .filter(|l| l.contains("covers text alone"))
        .collect();
    assert!(
        unread.len() == 1 && unread[0].contains("1 file(s)") && unread[0].ends_with(": image.png"),
        "the image is named, and only it: {err}"
    );
    let counted = |err: &str, n: usize| {
        let line = format!("masked {n} secret(s) in assets/");
        assert!(err.lines().any(|l| l == line), "{line}: {err}");
    };
    counted(&err, 7);
    assert!(
        !err.contains("did not write"),
        "a new folder held nothing: {err}"
    );
    // Into the folder dumped without the flag: what that run left is said, and stays.
    let (again, err) = dump("plain", &["--mask-secrets"]);
    let line =
        "assets/ also holds 4 file(s) that this run did not write; they are left as they are";
    assert!(err.lines().any(|l| l == line), "{err}");
    let named = format!("assets/notes-{name}.txt");
    assert_eq!(
        again[&named], plain[&named],
        "nothing is deleted or changed"
    );
    let (_, err) = dump("plain", &[]);
    assert_eq!(
        err.lines().count(),
        2,
        "without the flag nothing more is said: {err}"
    );

    // A file that cannot be written, a folder standing where it would go: not counted, not linked.
    std::fs::create_dir_all(dir.join("blocked").join("assets").join("notes.md")).unwrap();
    let (blocked, err) = dump("blocked", &["--mask-secrets"]);
    counted(&err, 6);
    assert!(!err.contains("did not write"), "a folder is no file: {err}");
    assert_eq!(assets(&blocked).len(), assets(&plain).len() - 1);
    assert_eq!(
        linked(&blocked),
        assets(&blocked),
        "no link to what is not there"
    );

    // The one-file page names the same files, and writes none of them.
    let one = Command::new(env!("CARGO_BIN_EXE_agent-replay"))
        .arg(&path)
        .args(["--dump-html", "-", "--mask-secrets"])
        .env("CLAUDE_REPLAY_CACHE", dir.join("cache"))
        .output()
        .unwrap();
    let page = String::from_utf8_lossy(&one.stdout);
    assert!(page.contains("ref-"), "premise: the page names the file");
    for fill in ["Cqv3", "Dqv4", "Pqw5", "Rqw6"] {
        assert_eq!(shown(&page, fill), None, "a name, in the one-file page");
    }
    // A text image is in its file alone, never as base64 in a stream, where no mask would read it.
    let head = &base64(drawing.as_bytes())[..40];
    for (name, bytes) in &masked {
        assert!(
            !String::from_utf8_lossy(bytes).contains(head),
            "{name} holds the drawing's base64"
        );
    }
}

/// #s1459: in a directory bundle each record links a file of its own that holds its own words,
/// where one attachment's name is what another's was given, whichever comes first, with
/// `--mask-secrets` and without.
#[test]
fn a_bundle_s_records_each_link_their_own_file() {
    use serde_json::json;
    let dir = std::env::temp_dir().join(format!("cr-dump-names-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let sid = "0f0e0d0c-0000-4000-8000-000000001459";
    let at = "2026-10-02T00:00:00Z";
    let mut wrong = Vec::new();
    for names in [["a.txt", "a.txt", "a-1.txt"], ["a-1.txt", "a.txt", "a.txt"]] {
        let words = ["the first", "the second", "the third"];
        let mut lines = vec![json!({"type": "user", "cwd": "/w", "sessionId": sid,
            "version": "2.1.300", "timestamp": at,
            "message": {"role": "user", "content": "three files"}})];
        for (name, word) in names.iter().zip(words) {
            lines.push(
                json!({"type": "attachment", "timestamp": at, "attachment": {
                "type": "file", "filename": format!("/w/{name}"), "displayPath": name,
                "content": {"type": "text",
                    "file": {"filePath": format!("/w/{name}"), "content": word}}}}),
            );
        }
        let path = dir.join(format!("{sid}.jsonl"));
        let lines: String = lines.iter().map(|v| format!("{v}\n")).collect();
        std::fs::write(&path, lines).unwrap();
        for flag in [None, Some("--mask-secrets")] {
            let _ = std::fs::remove_dir_all(dir.join("out"));
            let run = Command::new(env!("CARGO_BIN_EXE_agent-replay"))
                .arg(&path)
                .args(["--dump-all-html", "out"])
                .args(flag)
                .env("CLAUDE_REPLAY_CACHE", dir.join("cache"))
                .current_dir(&dir)
                .output()
                .unwrap();
            assert!(run.status.success());
            let files = folder(&dir.join("out"));
            let linked: Vec<(String, String)> =
                String::from_utf8_lossy(&files[&format!("{sid}.jsonl")])
                    .lines()
                    .filter(|line| !line.is_empty())
                    .filter_map(|line| {
                        let record: serde_json::Value = serde_json::from_str(line).unwrap();
                        let href = record["head"]["att_href"].as_str()?;
                        let held = String::from_utf8_lossy(&files[href]).into_owned();
                        Some((href.to_string(), held))
                    })
                    .collect();
            let held: Vec<&str> = linked.iter().map(|(_, held)| held.as_str()).collect();
            let kept = files.keys().filter(|f| f.starts_with("assets/")).count();
            if held != words || kept != 3 {
                wrong.push(format!("{names:?} {flag:?}: {kept} file(s), {linked:?}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    let _ = std::fs::remove_dir_all(&dir);
}
