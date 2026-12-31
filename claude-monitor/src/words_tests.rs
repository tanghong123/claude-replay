//! The search in all conversations over made-up stores (#s1437).

use super::*;
use crate::index::{Index, StateEnv};
use std::time::Instant;

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs()
}

/// A Claude store with an index over it, both this test's own.
struct World {
    root: PathBuf,
    idx: Index,
    _env: StateEnv,
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

/// A line of a Claude transcript, `ago` seconds old.
fn line(role: &str, ago: u64, content: Value) -> String {
    let at = crate::state::rfc3339_from_epoch(now() - ago);
    let line = json!({
        "type": role, "timestamp": at, "cwd": "/tmp/find/harbour",
        "message": {"role": role, "content": content},
    });
    format!("{line}\n")
}

fn prompt(ago: u64, text: &str) -> String {
    line("user", ago, json!(text))
}

fn reply(ago: u64, text: &str) -> String {
    line("assistant", ago, json!([{"type": "text", "text": text}]))
}

impl World {
    fn new(tag: &str) -> Self {
        let root = std::env::temp_dir().join(format!("cm-words-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("store")).unwrap();
        let _env = StateEnv::set(root.join("state"));
        let idx = Self::index(&root);
        Self { root, idx, _env }
    }

    fn index(root: &Path) -> Index {
        Index::new(root.join("cache"), root.join("state"), vec![])
            .with_stores(vec![(Agent::CLAUDE, root.join("store"))])
            .without_process_probes()
    }

    fn transcript(&self, sid: &str) -> PathBuf {
        self.transcript_in("harbour", sid)
    }

    fn transcript_in(&self, project: &str, sid: &str) -> PathBuf {
        let dir = self.root.join("store").join(format!("-tmp-find-{project}"));
        fs::create_dir_all(&dir).unwrap();
        dir.join(format!("{sid}.jsonl"))
    }

    fn write(&self, sid: &str, lines: &[String]) {
        fs::write(self.transcript(sid), lines.concat()).unwrap();
    }

    fn append(&self, sid: &str, text: &str) {
        let mut file = fs::OpenOptions::new()
            .append(true)
            .open(self.transcript(sid))
            .unwrap();
        file.write_all(text.as_bytes()).unwrap();
    }

    fn copy(&self, sid: &str) -> PathBuf {
        self.root.join("cache/words").join(format!("{sid}.words"))
    }

    fn scan(&self) {
        self.idx.native_sessions_changed();
        self.idx.sessions_json(|_| {});
    }

    /// The answer once every session has been read, however slow the machine is.
    fn answer(&self, ask: &Ask) -> Value {
        let begun = Instant::now();
        loop {
            self.idx.native_sessions_changed();
            let found = self.idx.find(ask, |_| {}).unwrap();
            if found["read"] == found["of"] {
                return found;
            }
            assert!(begun.elapsed() < Duration::from_secs(60), "{found}");
        }
    }

    fn find(&self, words: &str) -> Vec<Value> {
        self.answer(&ask(words))["sessions"]
            .as_array()
            .unwrap()
            .clone()
    }

    /// The sessions found, by their names.
    fn ids(&self, words: &str) -> Vec<String> {
        ids(&self.find(words))
    }
}

fn ask(words: &str) -> Ask {
    Ask {
        words: words.into(),
        agents: vec![],
        projects: vec![],
        limit: LIMIT,
        masked: false,
    }
}

fn ids(found: &[Value]) -> Vec<String> {
    found
        .iter()
        .map(|row| row["id"].as_str().unwrap().to_string())
        .collect()
}

/// The words a row marks, cut out of its line the way a page cuts them.
fn marked(row: &Value) -> String {
    let units: Vec<u16> = row["text"].as_str().unwrap().encode_utf16().collect();
    let at = row["at"].as_u64().unwrap() as usize;
    let len = row["len"].as_u64().unwrap() as usize;
    String::from_utf16(&units[at..at + len]).unwrap()
}

#[test]
fn what_was_said_is_found_with_who_said_it_and_when() {
    let world = World::new("said");
    world.write(
        "older",
        &[
            prompt(7_200, "Raise the 🚩 Tide Table, please"),
            reply(7_100, "The **tide** `table` is up. 潮汐表已经挂好了"),
        ],
    );
    world.write(
        "newer",
        &[
            prompt(600, "Does the tide table show the ferry?"),
            line(
                "assistant",
                500,
                json!([
                    {"type": "thinking", "thinking": "the lantern"},
                    {"type": "tool_use", "id": "t1", "name": "Bash", "input": {"command": "cat lantern"}},
                ]),
            ),
            line(
                "user",
                490,
                json!([{"type": "tool_result", "tool_use_id": "t1", "content": "a lantern"}]),
            ),
        ],
    );

    let answer = world.answer(&ask("TIDE table"));
    assert_eq!(
        (
            &answer["t"],
            &answer["days"],
            &answer["more"],
            &answer["of"]
        ),
        (&json!("find"), &json!(14), &json!(false), &json!(2)),
        "{answer}"
    );
    let rows = answer["sessions"].as_array().unwrap();
    assert_eq!(ids(rows), ["newer", "older"], "the session last used first");
    assert_eq!(rows[0]["who"], "user");
    assert_eq!(rows[0]["text"], "Does the tide table show the ferry?");
    assert_eq!(rows[0]["hits"], 1);
    // The newest message that holds them, across the bold and the code; the prompt counts as another.
    assert_eq!(rows[1]["who"], "agent");
    assert_eq!(rows[1]["text"], "The tide table is up. 潮汐表已经挂好了");
    assert_eq!(rows[1]["hits"], 2);
    let ts = rows[1]["ts"].as_u64().unwrap();
    assert!(ts.abs_diff(now() - 7_100) < 60, "when it was written: {ts}");
    for row in rows {
        assert_eq!(marked(row), "tide table");
    }

    // Two Chinese characters, and words behind a character that is two UTF-16 units.
    assert_eq!(marked(&world.find("潮汐")[0]), "潮汐");
    assert_eq!(
        marked(&world.find("Tide Table, please")[0]),
        "Tide Table, please"
    );
    // Thinking, a tool's call and its output are not what was said; nor is a line's own head.
    assert!(world.find("lantern").is_empty());
    assert!(world.find(&ts.to_string()).is_empty());
    // Digits every line's head begins with are found in the message that says them, not in a later one.
    let digits = &ts.to_string()[..4];
    world.write(
        "digits",
        &[
            prompt(300, &format!("berth {digits}")),
            reply(200, "No number here."),
        ],
    );
    let rows = world.find(digits);
    assert_eq!(ids(&rows), ["digits"]);
    assert_eq!(
        (&rows[0]["who"], &rows[0]["hits"]),
        (&json!("user"), &json!(1))
    );
    // A pattern's characters are looked for as typed.
    assert!(world.find("t.de").is_empty());
    assert_eq!(world.ids("ferry?"), ["newer"]);
}

/// A phrase stands in one line of what somebody said, as in the session's own search.
#[test]
fn a_phrase_is_not_found_across_two_lines_or_two_messages() {
    let world = World::new("lines");
    world.write(
        "one",
        &[
            reply(100, "the north\n\n- mast\n- flag"),
            prompt(90, "quay"),
        ],
    );
    for (words, found) in [
        ("mast", 1),
        ("north mast", 0),
        ("mast flag", 0),
        ("flagquay", 0),
    ] {
        assert_eq!(world.find(words).len(), found, "{words}");
    }
    // Quoted on one line all the same.
    assert_eq!(world.find("mast")[0]["text"], "the north mast flag");
}

#[test]
fn what_a_session_gains_is_read_from_where_the_last_look_ended() {
    let world = World::new("grows");
    world.write("one", &[prompt(300, "raise the mast")]);
    assert_eq!(world.ids("mast"), ["one"]);
    let first = fs::read(world.copy("one")).unwrap();
    // Told from the rest of the copy only if the copy is written on, not made again.
    let marked = [&b"m"[..], &first[1..]].concat();
    fs::write(world.copy("one"), &marked).unwrap();

    let next = reply(200, "the pennant is up");
    let (half, rest) = next.split_at(next.len() - 12);
    world.append("one", half);
    assert!(
        world.find("pennant").is_empty(),
        "a line still being written is not read"
    );
    world.append("one", rest);
    assert_eq!(world.ids("pennant"), ["one"]);
    let grown = fs::read(world.copy("one")).unwrap();
    assert!(grown.starts_with(&marked) && grown.len() > marked.len());
    assert_eq!(world.find("mast")[0]["hits"], 1, "nothing is read twice");

    // Another run of the monitor goes on from the same copy.
    let later = World::index(&world.root);
    world.append("one", &reply(100, "and the lantern"));
    let begun = Instant::now();
    while later.find(&ask("lantern"), |_| {}).unwrap()["sessions"] == json!([]) {
        assert!(begun.elapsed() < Duration::from_secs(60));
        later.native_sessions_changed();
    }
    assert!(fs::read(world.copy("one")).unwrap().starts_with(&grown));
}

#[test]
fn a_transcript_written_anew_is_read_anew() {
    let world = World::new("anew");
    world.write("one", &[prompt(300, "raise the mast")]);
    assert_eq!(world.ids("mast"), ["one"]);
    // Longer than what was there, so only its bytes tell that it did not grow.
    world.write(
        "one",
        &[prompt(300, "lower the anchor"), reply(200, "It is down.")],
    );
    assert_eq!(world.ids("anchor"), ["one"]);
    assert!(world.find("mast").is_empty());
    // Cut short.
    world.write("one", &[prompt(300, "row")]);
    assert_eq!(world.ids("row"), ["one"]);
    assert!(world.find("anchor").is_empty());
}

#[test]
fn a_session_that_goes_takes_its_words_with_it() {
    let world = World::new("gone");
    world.write("one", &[prompt(300, "raise the mast")]);
    world.write("two", &[prompt(200, "raise the flag")]);
    assert_eq!(world.ids("raise"), ["two", "one"]);
    fs::remove_file(world.transcript("one")).unwrap();
    // The next look at the list is enough; nobody has to search.
    world.scan();
    assert!(!world.copy("one").exists() && world.copy("two").exists());
    assert!(!world.root.join("cache/words/one.json").exists());
    assert_eq!(world.ids("raise"), ["two"]);

    // So it is for what an earlier run of the monitor left.
    fs::remove_file(world.transcript("two")).unwrap();
    World::index(&world.root).sessions_json(|_| {});
    let left: Vec<_> = fs::read_dir(world.root.join("cache/words"))
        .unwrap()
        .collect();
    assert!(left.is_empty(), "{left:?}");
}

#[test]
fn only_the_last_two_weeks_are_kept_and_a_session_that_comes_back_is_whole() {
    const DAY: u64 = 24 * 60 * 60;
    let world = World::new("window");
    world.write("old", &[prompt(15 * DAY, "raise the mast")]);
    world.write("new", &[prompt(13 * DAY, "lower the mast")]);
    let answer = world.answer(&ask("the mast"));
    assert_eq!(ids(answer["sessions"].as_array().unwrap()), ["new"]);
    assert_eq!(answer["of"], 1, "{answer}");
    assert!(!world.copy("old").exists());

    // Taken up again: all of it is searched, its old lines too.
    world.append("old", &reply(60, "Here again."));
    assert_eq!(world.ids("raise the"), ["old"]);
    assert_eq!(world.ids("the mast"), ["old", "new"]);

    // Out of the window once more, as the clock would have it.
    world.write("old", &[prompt(15 * DAY, "raise the mast")]);
    let transcript = world.transcript("old");
    world.scan();
    assert!(transcript.exists() && !world.copy("old").exists());
    assert_eq!(world.ids("the mast"), ["new"]);
}

/// A session that can't be read is said to be missing from the answer, and nobody waits for it: the page
/// asks again only while fewer are read than there are.
#[test]
fn a_session_that_cannot_be_read_is_counted_as_missed() {
    let world = World::new("missed");
    world.write("one", &[prompt(100, "raise the mast")]);
    world.write("two", &[prompt(90, "raise the mast again")]);
    // Nowhere to keep a copy.
    let folder = world.root.join("cache/words");
    fs::create_dir_all(folder.parent().unwrap()).unwrap();
    fs::write(&folder, "").unwrap();
    let answer = world.answer(&ask("mast"));
    assert_eq!(
        (&answer["missed"], &answer["read"], &answer["sessions"]),
        (&json!(2), &json!(2), &json!([]))
    );
    // It is tried again at each search, and an answer that looked everywhere says nothing of it.
    fs::remove_file(&folder).unwrap();
    let answer = world.answer(&ask("mast"));
    assert_eq!(ids(answer["sessions"].as_array().unwrap()), ["two", "one"]);
    assert_eq!(answer.get("missed"), None, "{answer}");

    // A transcript that can't be read any more: what was read of it is still found.
    let words = Words::new(&world.root.join("cache"));
    let listed = |sid: &str, ts| Listed {
        sid: sid.into(),
        agent: Agent::CLAUDE,
        path: world.transcript(sid),
        ts,
        project: String::new(),
    };
    let sessions = [listed("two", 2), listed("one", 1)];
    fs::remove_file(world.transcript("one")).unwrap();
    fs::create_dir(world.transcript("one")).unwrap();
    let begun = Instant::now();
    let answer = loop {
        let answer = words.find(&sessions, &ask("mast"));
        if answer["read"] == 2 {
            break answer;
        }
        assert!(begun.elapsed() < Duration::from_secs(60), "{answer}");
    };
    assert_eq!(answer["missed"], 1, "{answer}");
    assert_eq!(ids(answer["sessions"].as_array().unwrap()), ["two", "one"]);
}

/// A transcript that comes back as it was, its length and time too, is the one its copy was made of.
#[test]
fn a_transcript_that_comes_back_as_it_was_is_missed_no_more() {
    let world = World::new("back");
    world.write("one", &[prompt(100, "raise the mast")]);
    assert_eq!(world.ids("mast"), ["one"]);
    let (transcript, aside) = (world.transcript("one"), world.root.join("aside"));
    let words = Words::new(&world.root.join("cache"));
    let session = Listed {
        sid: "one".into(),
        agent: Agent::CLAUDE,
        path: transcript.clone(),
        ts: 1,
        project: String::new(),
    };
    let missed = || {
        let begun = Instant::now();
        loop {
            let answer = words.find(std::slice::from_ref(&session), &ask("mast"));
            if answer["read"] == 1 {
                return answer["missed"].clone();
            }
            assert!(begun.elapsed() < Duration::from_secs(60), "{answer}");
        }
    };
    fs::rename(&transcript, &aside).unwrap();
    fs::create_dir(&transcript).unwrap();
    assert_eq!(missed(), 1);
    fs::remove_dir(&transcript).unwrap();
    fs::rename(&aside, &transcript).unwrap();
    assert_eq!(missed(), Value::Null);
}

/// However long the sessions that can't be read take to fail, a page that asks again until all are read
/// comes to an end: one that failed is tried again only after an answer has said so.
#[test]
fn sessions_that_cannot_be_read_do_not_keep_a_page_asking() {
    let world = World::new("ends");
    let words = Words::new(&world.root.join("cache"));
    let sessions = ["two", "one"].map(|sid| {
        world.write(sid, &[prompt(100, "raise the mast")]);
        // A folder where its copy goes, so the read fails at its very end.
        fs::create_dir_all(world.copy(sid)).unwrap();
        Listed {
            sid: sid.into(),
            agent: Agent::CLAUDE,
            path: world.transcript(sid),
            ts: 1,
            project: String::new(),
        }
    });
    // As if the reading thread were at it, one session between two asks.
    words.lock().reading = true;
    let asked = || {
        let answer = words.find(&sessions, &ask("mast"));
        (answer["read"].clone(), answer["missed"].clone())
    };
    assert_eq!(asked(), (json!(0), Value::Null));
    words.bring(&sessions[0]);
    assert_eq!(asked(), (json!(1), json!(1)));
    words.bring(&sessions[1]);
    assert_eq!(asked(), (json!(2), json!(2)));
    // Said: the next search tries both again.
    assert_eq!(asked(), (json!(0), Value::Null));
    let left = fs::read_dir(&words.dir).unwrap().flatten();
    let left = left.filter(|e| e.file_name().to_string_lossy().starts_with(NEW));
    assert_eq!(left.count(), 0, "what a failed read wrote is gone");
}

/// A reader whose replies are masked learns nothing about a secret by looking for pieces of it.
#[test]
fn a_masked_reader_finds_no_part_of_a_secret() {
    let world = World::new("masked");
    let secret = ["sk-", "ant-", "api03-", &"harbour7".repeat(6)].concat();
    world.write(
        "one",
        &[
            prompt(300, "the lighthouse has no key"),
            reply(200, &format!("the lighthouse key is `{secret}`, keep it")),
        ],
    );
    let masked = |words: &str| {
        world.answer(&Ask {
            masked: true,
            ..ask(words)
        })["sessions"]
            .as_array()
            .unwrap()
            .clone()
    };
    for piece in ["harbour7", "ant-api", &secret[..20], secret.as_str()] {
        assert_eq!(
            world.find(piece).len(),
            1,
            "the owner's own search: {piece}"
        );
        assert!(masked(piece).is_empty(), "{piece}");
    }
    // What stands beside it is found and counted, with the secret covered.
    let rows = masked("lighthouse");
    assert_eq!(rows[0]["hits"], 2);
    let text = rows[0]["text"].as_str().unwrap();
    assert!(
        text.ends_with("***, keep it") && !text.contains("harbour7"),
        "{text}"
    );
    // A message that holds the piece only in its secret is not counted beside one that says it.
    world.append("one", &prompt(100, "harbour7 is a berth"));
    let hits = |rows: Vec<Value>| rows[0]["hits"].clone();
    assert_eq!(hits(world.find("harbour7")), 2);
    assert_eq!(hits(masked("harbour7")), 1);
    // One whose edge is a tag's, as the page covers it: a key in code right after a word.
    world.write(
        "two",
        &[reply(50, &format!("the pier key`{secret}` is new"))],
    );
    assert_eq!(world.ids("ant-api03"), ["two", "one"]);
    assert!(masked("ant-api03").is_empty());
    let text = masked("pier key")[0]["text"].as_str().unwrap().to_string();
    assert!(
        text.ends_with("*** is new") && !text.contains("harbour7"),
        "{text}"
    );
    // A phrase that runs into the secret is not found either, so its first letters stay unknown.
    assert_eq!(world.find("key is sk-").len(), 1);
    assert!(masked("key is sk-").is_empty());
}

/// A secret that one message holds twice, once where no shape reads it, is covered in both places, as
/// the page covers it (#s1448).
#[test]
fn a_masked_reader_finds_no_bare_copy_of_a_covered_secret() {
    let token = "k7".repeat(16);
    let key = ["sk-", "ant-", "api03-", &"k7".repeat(20)].concat();
    let other = ["sk-", "ant-", "api03-", &"m4".repeat(20)].concat();
    let pier = ["sk-", "ant-", "api03-", &"p3".repeat(20)].concat();
    let messages = [
        format!("the token is {token} so run curl -H 'Authorization: Bearer {token}'"),
        format!("the token is `{token}`:\n\n```\ncurl -H 'Authorization: Bearer {token}'\n```"),
        format!("the token is {key}, or in a file the token is my{key}"),
        // With a key that only an edge shows, so the words keep a covered text too (#s1454).
        format!(
            "the token is {token} so run curl -H 'Authorization: Bearer {token}', and the \
             key`{other}` is new"
        ),
        format!(
            "the token is `{token}` so run curl -H 'Authorization: Bearer {token}', and the \
             key`{other}` is new"
        ),
    ];
    // Each message, words its row is found by, and a piece of its secret.
    let messages = messages
        .map(|message| (message, "token is", "k7k7k7k7"))
        .into_iter()
        // A key that only an edge shows, and a copy of it glued to a word (#s1454).
        .chain([(
            format!("the pier key`{pier}` is new, in the file it reads my{pier}"),
            "pier key",
            "p3p3p3p3",
        )]);
    let mut shown = Vec::new();
    for (i, (message, near, piece)) in messages.enumerate() {
        let world = World::new(&format!("bare{i}"));
        world.write("one", &[prompt(300, &message)]);
        let masked = |words: &str| {
            world.answer(&Ask {
                masked: true,
                ..ask(words)
            })["sessions"]
                .as_array()
                .unwrap()
                .clone()
        };
        assert_eq!(world.find(piece).len(), 1, "the owner's: {message}");
        let row = masked(near)[0]["text"].as_str().unwrap().to_string();
        if !masked(piece).is_empty() || row.contains(&piece[..4]) {
            shown.push(format!("{message}\n  -> {row}"));
        }
    }
    assert!(shown.is_empty(), "{shown:#?}");
}

/// A notice agent-accounts typed into the pane and signed is nobody's words (#s754): the session's own
/// page draws it as a notice. One it did not sign is what the page shows, a prompt.
#[test]
fn a_signed_notice_is_not_found() {
    let world = World::new("notice");
    claude_replay_core::claude_notice::install_key_source(|| Some(vec![0; 32]));
    let element = "<agent-accounts v=\"1\" kind=\"resume\" at=\"2026-11-29T07:18:00+08:00\" \
        id=\"aa-1-000001\" on=\"A\" sig=\"-\">\n<headline>The mast has room again.</headline>\n\
        <ask>Carry on.</ask>\n</agent-accounts>";
    let pasted = |notice: &str| {
        format!("<pasted_content id=\"a1\">\n{notice}\n</pasted_content id=\"a1\">\n")
    };
    let signed = claude_replay_core::claude_notice::sign_for_test(&[0; 32], element);
    world.write(
        "signed",
        &[prompt(300, &pasted(&signed)), reply(200, "Going on.")],
    );
    world.write("not signed", &[prompt(300, &pasted(element))]);
    assert_eq!(world.ids("mast has room"), ["not signed"]);
    assert_eq!(world.ids("Going on"), ["signed"]);
}

/// Until the first pass is over, an answer says how far it has got and shows what there is.
#[test]
fn a_search_during_the_first_pass_says_how_far_it_has_got() {
    let world = World::new("first");
    world.write("one", &[prompt(300, "raise the mast")]);
    world.write("two", &[prompt(200, "lower the mast")]);
    world.scan();
    let words = Words::new(&world.root.join("cache"));
    let listed = |sid: &str, ts| Listed {
        sid: sid.into(),
        agent: Agent::CLAUDE,
        path: world.transcript(sid),
        ts,
        project: String::new(),
    };
    let sessions = [listed("two", 2), listed("one", 1)];
    // As if the reading thread were busy.
    words.lock().reading = true;
    let begun = Instant::now();
    let answer = words.find(&sessions, &ask("mast"));
    assert!(begun.elapsed() >= WAIT, "it gives the thread a moment");
    assert_eq!(
        (&answer["read"], &answer["of"], &answer["sessions"]),
        (&json!(0), &json!(2), &json!([]))
    );
    words.bring(&sessions[0]);
    let answer = words.find(&sessions, &ask("mast"));
    assert_eq!((&answer["read"], &answer["of"]), (&json!(1), &json!(2)));
    assert_eq!(ids(answer["sessions"].as_array().unwrap()), ["two"]);

    // Opening the search reads what moved, and waits for nothing.
    let begun = Instant::now();
    let answer = words.find(&sessions, &ask(" m "));
    assert!(begun.elapsed() < WAIT);
    assert_eq!(
        (&answer["read"], &answer["of"], &answer["sessions"]),
        (&json!(1), &json!(2), &json!([])),
        "one character is too few to look for"
    );
    words.lock().reading = false;
    let begun = Instant::now();
    while words.find(&sessions, &ask(""))["read"] != 2 {
        assert!(begun.elapsed() < Duration::from_secs(60));
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(
        ids(words.find(&sessions, &ask("mast"))["sessions"]
            .as_array()
            .unwrap()),
        ["two", "one"]
    );
    let begun = Instant::now();
    while words.lock().reading {
        assert!(begun.elapsed() < Duration::from_secs(60), "the thread ends");
        std::thread::sleep(Duration::from_millis(5));
    }

    // One that moved and whose copy is gone as well is one session unread, not two.
    words.lock().reading = true;
    for sid in ["one", "two"] {
        world.append(sid, &reply(100, "It is done."));
        fs::remove_file(world.copy(sid)).unwrap();
    }
    let answer = words.find(&sessions, &ask("mast"));
    assert_eq!((&answer["read"], &answer["of"]), (&json!(0), &json!(2)));
}

/// A session that left the list while it was being read leaves nothing behind.
#[test]
fn a_session_dropped_while_it_is_read_is_not_kept() {
    let world = World::new("dropped");
    world.write("one", &[prompt(300, "raise the mast")]);
    let words = Words::new(&world.root.join("cache"));
    let one = Listed {
        sid: "one".into(),
        agent: Agent::CLAUDE,
        path: world.transcript("one"),
        ts: 1,
        project: String::new(),
    };
    words.lock().behind.insert("one".into(), one.clone());
    words.keep(&HashSet::new());
    words.bring(&one);
    assert!(words.copy_of("one").is_none());
    let left: Vec<_> = fs::read_dir(&words.dir).unwrap().collect();
    assert!(left.is_empty(), "{left:?}");
}

/// A session resumed in a new file, or forked, starts with its origin's own lines.
#[test]
fn a_message_two_sessions_hold_is_found_once_in_the_one_last_used() {
    let world = World::new("fork");
    let shared = [prompt(3_000, "raise the mast"), reply(2_900, "It is up.")];
    world.write("origin", &[shared.concat(), prompt(2_000, "and the flag")]);
    world.write("fork", &[shared.concat(), prompt(1_000, "and the lantern")]);
    assert_eq!(world.ids("the mast"), ["fork"]);
    assert_eq!(world.ids("the flag"), ["origin"]);
    // The same words said twice are two messages, in one second too.
    let at = |ms: &str| prompt(500, "raise the mast").replacen("Z\"", &format!(".{ms}Z\""), 1);
    world.write("other", &[at("100")]);
    assert_eq!(world.ids("the mast"), ["other", "fork"]);
    world.write("another", &[at("350")]);
    assert_eq!(world.ids("the mast"), ["another", "other", "fork"]);
}

#[test]
fn an_answer_is_cut_at_its_limit_and_narrowed_before_it() {
    let world = World::new("limit");
    for n in 0..5u64 {
        let at = world.transcript_in(
            if n % 2 == 0 { "quay" } else { "harbour" },
            &format!("s{n}"),
        );
        let project = if n % 2 == 0 { "quay" } else { "harbour" };
        let text = prompt(100 + n, "raise the mast")
            .replace("/tmp/find/harbour", &format!("/tmp/find/{project}"));
        fs::write(at, text).unwrap();
    }
    let asked = |limit, agents: &[&str], projects: &[&str]| {
        let answer = world.answer(&Ask {
            limit,
            agents: agents.iter().map(|a| a.to_string()).collect(),
            projects: projects.iter().map(|p| p.to_string()).collect(),
            ..ask("mast")
        });
        (
            ids(answer["sessions"].as_array().unwrap()),
            answer["more"].as_bool().unwrap(),
            answer["of"].as_u64().unwrap(),
        )
    };
    let named = |ids: &[&str]| ids.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    assert_eq!(asked(2, &[], &[]), (named(&["s0", "s1"]), true, 5));
    assert_eq!(
        asked(9, &[], &[]),
        (named(&["s0", "s1", "s2", "s3", "s4"]), false, 5)
    );
    assert_eq!(asked(2, &[], &["HARB"]), (named(&["s1", "s3"]), false, 2));
    assert_eq!(asked(1, &[], &["quay", "none"]), (named(&["s0"]), true, 3));
    assert_eq!(asked(9, &["claude"], &["/find/quay"]).2, 3);
    assert_eq!(asked(9, &["codex"], &[]), (named(&[]), false, 0));
    // No limit takes an answer past the most it may list, nor below one.
    assert_eq!(asked(0, &[], &[]).0.len(), 1);
}

/// An agent that writes its transcript whole each time is read whole, and one caught in the middle of
/// it keeps the words it had.
#[test]
fn an_agent_that_rewrites_its_transcript_is_read_whole() {
    let world = World::new("rewrites");
    let step = |n: u64, kind: &str, text: &str| {
        let at = crate::state::rfc3339_from_epoch(now() - 100 + n);
        let step = json!({"step_index": n, "type": kind, "source": "USER", "status": "DONE",
            "created_at": at, "content": text});
        format!("{step}\n")
    };
    let path = world.root.join("trajectory.jsonl");
    let words = Words::new(&world.root.join("cache"));
    let session = Listed {
        sid: "one".into(),
        agent: Agent::ANTIGRAVITY,
        path: path.clone(),
        ts: 1,
        project: String::new(),
    };
    let said = |text: &str| {
        let begun = Instant::now();
        loop {
            let found = words.find(std::slice::from_ref(&session), &ask(text));
            if found["read"] == 1 {
                return found["sessions"].as_array().unwrap().len();
            }
            assert!(begun.elapsed() < Duration::from_secs(60));
        }
    };
    let mast = step(1, "USER_INPUT", "raise the mast");
    fs::write(&path, &mast).unwrap();
    assert_eq!(said("mast"), 1);
    let flag = step(1, "USER_INPUT", "raise the flag, and the anchor too");
    let answer = step(2, "PLANNER_RESPONSE", "Both are up.");
    let whole = format!("{flag}{answer}");
    fs::write(&path, &whole[..whole.len() - 9]).unwrap();
    assert_eq!((said("mast"), said("flag")), (1, 0), "not finished yet");
    fs::write(&path, &whole).unwrap();
    assert_eq!((said("mast"), said("flag"), said("both are")), (0, 1, 1));

    // Changed far back and longer: the bytes before the old end are what they were.
    let long = step(3, "PLANNER_RESPONSE", &"a long watch ".repeat(8_000));
    assert!(long.len() as u64 > 64 * 1024);
    fs::write(&path, format!("{flag}{long}")).unwrap();
    assert_eq!((said("flag"), said("long watch")), (1, 1));
    let sail = flag.replace("flag", "sail");
    fs::write(&path, format!("{sail}{long}{answer}")).unwrap();
    assert_eq!((said("flag"), said("sail"), said("both are")), (0, 1, 1));
}

/// Codex compresses a rollout nobody has touched for a week; its words are the same.
#[test]
fn a_compressed_transcript_is_read_as_the_one_it_was() {
    let world = World::new("zst");
    let at = |ago| crate::state::rfc3339_from_epoch(now() - ago);
    let path = world.root.join("rollout-one.jsonl");
    let text: String = [
        json!({"timestamp": at(300), "type": "response_item", "payload": {"type": "message",
            "role": "user", "content": [{"type": "input_text", "text": "raise the mast"}]}}),
        json!({"timestamp": at(200), "type": "response_item", "payload": {"type": "message",
            "role": "assistant", "content": [{"type": "output_text", "text": "It is up."}]}}),
    ]
    .iter()
    .map(|line| format!("{line}\n"))
    .collect();
    fs::write(&path, text).unwrap();
    let packed = source::compress_in_place_for_tests(&path).unwrap();
    assert!(packed.exists() && !path.exists());
    let words = Words::new(&world.root.join("cache"));
    let session = Listed {
        sid: "rollout-one".into(),
        agent: Agent::CODEX,
        path: packed,
        ts: 1,
        project: String::new(),
    };
    words
        .lock()
        .behind
        .insert(session.sid.clone(), session.clone());
    words.bring(&session);
    let found = words.find(&[session], &ask("it is up"));
    assert_eq!(found["sessions"][0]["who"], "agent", "{found}");
}

/// What the reader had learned from the lines it does not read again goes with the copy: a Codex child
/// opens with its parent's history, which is not its own, and the read may stop in the middle of it.
#[test]
fn what_the_reader_learned_is_kept_between_two_reads() {
    let world = World::new("learned");
    let begun = now() - 300;
    let at = crate::state::rfc3339_from_epoch(begun);
    let reply = |text: &str| {
        json!({"timestamp": at, "type": "response_item", "payload": {"type": "message",
            "role": "assistant", "content": [{"type": "output_text", "text": text}]}})
    };
    let lines = [
        json!({"timestamp": at, "type": "session_meta", "payload": {"id": "child", "source":
            {"subagent": {"thread_spawn": {"parent_thread_id": "p", "agent_path": "a"}}}}}),
        json!({"timestamp": at, "type": "session_meta", "payload": {"id": "p"}}),
        reply("the parent raised a mast"),
        json!({"timestamp": at, "type": "event_msg", "payload": {"type": "task_started",
            "started_at": begun}}),
        reply("the child raised a flag"),
    ]
    .map(|line| format!("{line}\n"));
    let path = world.root.join("rollout-child.jsonl");
    let words = Words::new(&world.root.join("cache"));
    let session = Listed {
        sid: "rollout-child".into(),
        agent: Agent::CODEX,
        path: path.clone(),
        ts: 1,
        project: String::new(),
    };
    for upto in [2, 3, 5] {
        fs::write(&path, lines[..upto].concat()).unwrap();
        words
            .lock()
            .behind
            .insert(session.sid.clone(), session.clone());
        words.bring(&session);
    }
    let found = |text: &str| {
        words.find(std::slice::from_ref(&session), &ask(text))["sessions"]
            .as_array()
            .unwrap()
            .len()
    };
    assert_eq!((found("flag"), found("mast")), (1, 0));
}

/// The words are the user's own: nobody else on the machine opens them.
#[cfg(unix)]
#[test]
fn the_copies_are_the_users_alone_and_a_cleared_cache_is_made_again() {
    use std::os::unix::fs::PermissionsExt;
    let world = World::new("modes");
    world.write("one", &[prompt(300, "raise the mast")]);
    assert_eq!(world.ids("mast"), ["one"]);
    let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
    let dir = world.root.join("cache/words");
    assert_eq!(mode(&dir), 0o700);
    let files: Vec<PathBuf> = fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    assert_eq!(files.len(), 2, "{files:?}");
    for file in &files {
        assert_eq!(mode(file), 0o600, "{}", file.display());
    }
    fs::remove_dir_all(&dir).unwrap();
    // The search that finds the copy gone doesn't pass for one that looked in it.
    assert_eq!(world.ids("mast"), ["one"]);
}

#[test]
fn an_index_that_may_write_nothing_searches_nothing() {
    let world = World::new("nowrites");
    world.write("one", &[prompt(300, "raise the mast")]);
    let idx = World::index(&world.root).without_writes();
    assert!(idx.find(&ask("mast"), |_| {}).is_none());
    assert!(!world.root.join("cache").exists());
}

/// A long message is quoted around the words, on one line, with a mark where it was cut.
#[test]
fn a_quote_is_the_piece_around_the_words() {
    let text = format!(
        "{}the\n  mast   stands{}",
        "far ".repeat(50),
        " on".repeat(200)
    );
    let at = text.find("mast").unwrap();
    let (line, start, len) = quote(&text, at..at + 4);
    assert!(line.starts_with('…') && line.ends_with('…'), "{line}");
    assert!(line.contains("far the mast stands on on"), "{line}");
    assert!(
        line.chars().count() <= QUOTED + 2,
        "{}",
        line.chars().count()
    );
    let units: Vec<u16> = line.encode_utf16().collect();
    assert_eq!(
        String::from_utf16(&units[start..start + len]).unwrap(),
        "mast"
    );
    assert_eq!(quote("mast", 0..4), ("mast".into(), 0, 4));
}
