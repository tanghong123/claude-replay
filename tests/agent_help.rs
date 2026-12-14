//! `agent-replay --help` names every agent it reads (#s1059). Its `--agent` line said "claude or
//! codex" while six agents were read, and a tester took the help's word over the README's.

use std::process::Command;

#[test]
fn the_agent_option_names_every_agent_read() {
    let out = Command::new(env!("CARGO_BIN_EXE_agent-replay"))
        .arg("--help")
        .output()
        .expect("agent-replay runs");
    assert!(out.status.success());
    let help = String::from_utf8(out.stdout).unwrap();
    let line = help
        .split("--agent <AGENT>")
        .nth(1)
        .expect("the help describes --agent")
        .split("\n      --")
        .next()
        .unwrap();
    for adapter in claude_replay_core::adapters() {
        let label = adapter.agent().label();
        assert!(line.contains(label), "--agent names {label}: {line}");
    }
}
