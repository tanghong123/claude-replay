//! **What a Qoder record says of its turn, and of the client that took it** — the vocabulary the
//! Claude format lacks. Everything else about a Qoder transcript is Claude's (`QoderAdapter`).

use claude_replay_engine::seam::SessionWriter;
use serde_json::Value;
use std::path::Path;

/// How the path of the Qoder desktop app's program ends on macOS (#s1282, Qoder 0.6.9): its main
/// process, and those it starts from the same program. The `qodercli` the Qoder CLI runs as is not
/// under it. Where the app keeps its program elsewhere it is not seen, and its sessions read as those
/// of a client that is not running.
pub(crate) const DESKTOP_APP: &str = "/Qoder.app/Contents/MacOS/Qoder";

/// How much of a transcript's end [`written_by`] reads, a longer read only when the one
/// before it held no prompt that names its client.
const PROMPT_WINDOWS: [u64; 2] = [256 * 1024, 4 * 1024 * 1024];

/// How much of its start is read when its end names no client: a turn longer than the last window.
const HEAD_WINDOW: u64 = 256 * 1024;

/// Which client wrote the session at `path` (#s1282), by the newest prompt that says which took it: a
/// session begun in one client can be taken up in the other.
///
/// `businessIdentity.product` is on the prompts a person sent, "app" from the desktop app and "cli"
/// from the Qoder CLI. Measured on one Mac, 2026-12-26, over 72 sessions of both: of 19 the app wrote,
/// the 5 of client 1.1.86-hotfix.5.3 and later carry it on every prompt; of the CLI's 53, 10 do, and
/// none says "app". Older clients write none, so nothing says who wrote their sessions: the
/// `workspace-directories` record and `entrypoint` ("cli" in both) are the same from both clients.
pub(crate) fn written_by(path: &Path) -> SessionWriter {
    let Ok(len) = std::fs::metadata(path).map(|m| m.len()) else {
        return SessionWriter::NotSaid;
    };
    let newest = PROMPT_WINDOWS.iter().find_map(|&window| {
        let start = len.saturating_sub(window);
        // A window opening mid-record starts with the end of one: it is no record, and names nothing.
        let text = read_range(path, start, window)?;
        text.lines().rev().find_map(prompt_product)
    });
    let product = newest.or_else(|| {
        read_range(path, 0, HEAD_WINDOW)?
            .lines()
            .rev()
            .find_map(prompt_product)
    });
    match product.as_deref() {
        Some("app") => SessionWriter::DesktopApp,
        Some("cli") => SessionWriter::Cli,
        _ => SessionWriter::NotSaid,
    }
}

/// The client a prompt names, `None` for any other record.
fn prompt_product(line: &str) -> Option<String> {
    if !line.contains("\"businessIdentity\"") {
        return None;
    }
    let record: Value = serde_json::from_str(line).ok()?;
    if record.get("type")?.as_str()? != "user" {
        return None;
    }
    record
        .pointer("/businessIdentity/product")?
        .as_str()
        .map(str::to_string)
}

fn read_range(path: &Path, start: u64, len: u64) -> Option<String> {
    use std::io::{Read, Seek, SeekFrom};
    let mut file = std::fs::File::open(path).ok()?;
    file.seek(SeekFrom::Start(start)).ok()?;
    let mut raw = Vec::new();
    file.take(len).read_to_end(&mut raw).ok()?;
    Some(String::from_utf8_lossy(&raw).into_owned())
}

/// Claude's word on whether the turn is over (#194), and an API error record's (#s1282): it ends the
/// turn. Up to client 1.1.81 its `stop_reason` says so; 1.1.86 and 1.1.87 write null there. After 11
/// of 11 such records, on both clients, the next word was the person's, or none.
pub(crate) fn turn_ended(raw_line: &str) -> Option<bool> {
    let ended = crate::agents::claude::model::turn_ended(raw_line)?;
    Some(ended || is_api_error(raw_line))
}

fn is_api_error(raw_line: &str) -> bool {
    raw_line.contains("\"isApiErrorMessage\":true")
        && serde_json::from_str::<Value>(raw_line).is_ok_and(|record| {
            record.get("type").and_then(Value::as_str) == Some("assistant")
                && record.get("isApiErrorMessage").and_then(Value::as_bool) == Some(true)
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn prompt(product: Option<&str>) -> String {
        let identity = product.map_or(String::new(), |p| {
            format!(r#","businessIdentity":{{"id":"b1","product":"{p}","type":"t"}}"#)
        });
        format!(
            r#"{{"type":"user","message":{{"role":"user","content":[{{"type":"text","text":"count the terns"}}]}},"entrypoint":"cli","timestamp":"2026-12-26T10:00:00Z"{identity}}}"#
        ) + "\n"
    }

    /// A tool result that quotes a prompt of the app's.
    fn quoting(filler: usize) -> String {
        let quoted = prompt(Some("app"))
            .replace('\\', "\\\\")
            .replace('"', "\\\"");
        format!(
            r#"{{"type":"user","message":{{"role":"user","content":[{{"type":"tool_result","tool_use_id":"toolu_1","content":"{}{}"}}]}},"timestamp":"2026-12-26T10:00:01Z"}}"#,
            quoted.trim_end(),
            "x".repeat(filler)
        ) + "\n"
    }

    fn written(tag: &str, text: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!("qd-client-{tag}-{}", std::process::id()));
        std::fs::write(&path, text).unwrap();
        path
    }

    /// The newest prompt that names its client decides, wherever it lies: at the end, behind a turn
    /// longer than a window, or at the start alone. Where no prompt names one, or names one not known
    /// here, nothing is said, and so with a file that isn't there; a result that quotes the app's prompt
    /// names none, and neither does a record that isn't a prompt.
    #[test]
    fn the_newest_prompt_s_client_wrote_the_session() {
        use SessionWriter::{Cli, DesktopApp, NotSaid};
        let workspace = r#"{"type":"workspace-directories","sessionId":"s1"}"#.to_string() + "\n";
        let long = quoting(300 * 1024);
        let longer = long.repeat(16);
        let answer = r#"{"type":"assistant","businessIdentity":{"product":"app"},"message":{"role":"assistant","content":[]}}"#.to_string() + "\n";
        let cases = [
            ("app", workspace.clone() + &prompt(Some("app")), DesktopApp),
            ("cli", workspace.clone() + &prompt(Some("cli")), Cli),
            ("old", workspace.clone() + &prompt(None), NotSaid),
            ("another", prompt(Some("ide")), NotSaid),
            ("quoted", prompt(Some("cli")) + &quoting(0), Cli),
            ("quoted-alone", prompt(None) + &quoting(0), NotSaid),
            ("not-a-prompt", prompt(Some("cli")) + &answer, Cli),
            (
                "resumed-in-cli",
                prompt(Some("app")) + &prompt(Some("cli")),
                Cli,
            ),
            (
                "resumed-in-app",
                prompt(Some("cli")) + &prompt(Some("app")),
                DesktopApp,
            ),
            ("behind-one-window", prompt(Some("app")) + &long, DesktopApp),
            (
                "behind-every-window",
                prompt(Some("app")) + &longer,
                DesktopApp,
            ),
            ("empty", String::new(), NotSaid),
        ];
        for (tag, text, writer) in cases {
            let path = written(tag, &text);
            assert_eq!(written_by(&path), writer, "{tag}");
            let _ = std::fs::remove_file(path);
        }
        assert_eq!(written_by(Path::new("/no/such/session.jsonl")), NotSaid);
    }

    /// An API error ends the turn, `stop_reason` or none; an answer mid-turn, a call whose input
    /// quotes the flag, and a prompt don't.
    #[test]
    fn an_api_error_ends_the_turn() {
        let said = |stop: &str, more: &str| {
            format!(
                r#"{{"type":"assistant","message":{{"role":"assistant","stop_reason":{stop},"content":[{{"type":"text","text":"no answer"}}]}}{more}}}"#
            )
        };
        let error = r#","isApiErrorMessage":true,"error":"unknown""#;
        assert_eq!(turn_ended(&said("null", error)), Some(true));
        assert_eq!(turn_ended(&said("\"stop_sequence\"", error)), Some(true));
        assert_eq!(turn_ended(&said("null", "")), Some(false));
        let call = r#"{"type":"assistant","message":{"role":"assistant","stop_reason":null,"content":[{"type":"tool_use","id":"toolu_1","name":"Probe","input":{"isApiErrorMessage":true}}]}}"#;
        assert_eq!(turn_ended(call), Some(false));
        assert_eq!(turn_ended(prompt(Some("app")).trim_end()), Some(false));
        assert_eq!(turn_ended(r#"{"type":"active-leaf"}"#), None);
    }
}
