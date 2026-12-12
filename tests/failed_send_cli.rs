//! #s805 end to end (Hong's choice on #s804): a SendMessage whose result says `success: false`, in
//! the records Claude Code writes (a tool_result NOT marked `is_error`, the receipt in its text and
//! in `toolUseResult`), reads `failed` in the TUI's dump, the `--json` stream and the page's data
//! alike, its receipt sentence kept; the 2.1.333 unconfirmed send (`delivery: "unconfirmed"`,
//! #s803) too. A delivered send reads as before: no status.
use std::process::Command;

const SID: &str = "0f0e0d0c-0000-4000-8000-000000000805";
const REFUSED: &str = "No session is listening at that address.";
const UNCONFIRMED: &str = "Message delivery was not confirmed; it may still have arrived.";
const SENT: &str = "Message sent.";

fn record(v: serde_json::Value) -> String {
    format!("{v}\n")
}

fn transcript() -> String {
    let at = |s: u32| format!("2026-12-01T10:00:{s:02}Z");
    let head = serde_json::json!({"cwd": "/w", "sessionId": SID, "version": "2.1.333"});
    let with = |mut v: serde_json::Value, s: u32| {
        for (k, x) in head.as_object().unwrap() {
            v[k] = x.clone();
        }
        v["timestamp"] = serde_json::json!(at(s));
        record(v)
    };
    let send = |id: &str, summary: &str, s: u32| {
        with(
            serde_json::json!({"type": "assistant", "message": {"role": "assistant", "content": [
                {"type": "tool_use", "id": id, "name": "SendMessage", "input": {
                    "to": "uds:/tmp/cc-socks/101.sock", "summary": summary,
                    "message": format!("{summary}, in words."), "type": "message"}}]}}),
            s,
        )
    };
    // As the client writes it: the receipt as the result's text and as `toolUseResult`, and no
    // `is_error` on the result, whether the send went or not.
    let receipt = |id: &str, r: serde_json::Value, s: u32| {
        with(
            serde_json::json!({"type": "user", "toolUseResult": r,
                "message": {"role": "user", "content": [
                    {"type": "tool_result", "tool_use_id": id,
                     "content": [{"type": "text", "text": r.to_string()}]}]}}),
            s,
        )
    };
    let say = |text: &str, s: u32| {
        with(
            serde_json::json!({"type": "assistant", "message": {"role": "assistant", "content": [
                {"type": "text", "text": text}]}}),
            s,
        )
    };
    [
        with(
            serde_json::json!({"type": "user", "message": {"role": "user", "content": [
                {"type": "text", "text": "Tell the other sessions where the notes are."}]}}),
            0,
        ),
        send("s1", "Notes for alpha", 1),
        receipt(
            "s1",
            serde_json::json!({"success": true, "message": SENT}),
            2,
        ),
        say("One went.", 3),
        send("s2", "Notes for beta", 4),
        receipt(
            "s2",
            serde_json::json!({"success": false, "message": REFUSED}),
            5,
        ),
        say("One was refused.", 6),
        send("s3", "Notes for gamma", 7),
        receipt(
            "s3",
            serde_json::json!({"success": false, "message": UNCONFIRMED, "delivery": "unconfirmed"}),
            8,
        ),
        say("One may have arrived.", 9),
    ]
    .concat()
}

#[test]
fn a_send_message_whose_result_says_success_false_reads_failed_everywhere() {
    let dir = std::env::temp_dir().join(format!("cr-failed-send-cli-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(format!("{SID}.jsonl"));
    std::fs::write(&path, transcript()).unwrap();
    let run = |args: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_agent-replay"))
            .arg(&path)
            .args(args)
            .env("CLAUDE_REPLAY_CACHE", dir.join("cache"))
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).into_owned()
    };

    // The --json stream: a failed send's status is the word, a delivered one has none; each keeps
    // its receipt as its output.
    let json = run(&["--dump", "-", "--json"]);
    let sends: Vec<serde_json::Value> = json
        .lines()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .flat_map(|v| match v.get("tools").and_then(|t| t.as_array()) {
            Some(tools) => tools.clone(),
            None => vec![v],
        })
        .filter(|v| v["name"] == "SendMessage")
        .collect();
    assert_eq!(sends.len(), 3, "three sends: {json}");
    let by_summary = |needle: &str| {
        sends
            .iter()
            .find(|v| v["target"].as_str().is_some_and(|t| t.contains(needle)))
            .unwrap_or_else(|| panic!("no send for {needle} in {json}"))
    };
    for (needle, status, message) in [
        ("alpha", None, SENT),
        ("beta", Some("failed"), REFUSED),
        ("gamma", Some("failed"), UNCONFIRMED),
    ] {
        let v = by_summary(needle);
        assert_eq!(v["status"].as_str(), status, "{needle}: {v}");
        assert!(
            v["output"].as_str().is_some_and(|o| o.contains(message)),
            "{needle}: the receipt is kept: {v}"
        );
    }

    // The TUI's dump: the word on a failed send's head, never on the delivered one's, and every
    // receipt sentence under its message.
    let text = run(&["--dump", "-", "--full", "--width", "120"]);
    let heads: Vec<&str> = text
        .lines()
        .filter(|l| l.contains("SendMessage("))
        .collect();
    assert_eq!(heads.len(), 3, "three heads:\n{text}");
    for head in &heads {
        assert_eq!(
            head.contains("failed"),
            !head.contains("alpha"),
            "failed on the refused and unconfirmed heads only: {head}\n{text}"
        );
    }
    for message in [SENT, REFUSED, UNCONFIRMED] {
        assert!(
            text.contains(message),
            "the receipt is drawn: {message}\n{text}"
        );
    }

    // The page's data: a failed send's head carries the failure chip, as a failed Bash's does.
    // Since #s993 a Claude call's chip ends with its time, one second for each send here.
    let html = run(&["--dump-html", "-"]);
    assert_eq!(
        html.matches(r#"{"c":"fail","x":"failed · 1s"}"#).count(),
        2,
        "the refused and the unconfirmed send each carry the failure chip"
    );
    assert!(
        html.contains(REFUSED) && html.contains(UNCONFIRMED) && html.contains(SENT),
        "the page's data carries each receipt"
    );
    let _ = std::fs::remove_dir_all(&dir);
}
