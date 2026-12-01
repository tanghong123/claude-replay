//! `agent-replay --dump -` draws a spawn as the viewer does (#s795). The viewer opens a session
//! flat, through its cache, so a spawn's chip never counts its sub-agent's tools; the text dump
//! used to load every sub-agent transcript and wrote "2 tools · done" where the viewer wrote
//! "done". A sub-agent with tool calls of its own is beside the session here, so a dump that loads
//! it again shows the count and fails.

use std::path::PathBuf;
use std::process::Command;

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("cr-dump-spawn-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn the_text_dump_draws_a_spawn_without_its_sub_agents_tool_count() {
    let dir = scratch("chip");
    let sess = dir.join("proj").join("sid.jsonl");
    let subagents = dir.join("proj").join("sid").join("subagents");
    std::fs::create_dir_all(&subagents).unwrap();
    std::fs::write(
        &sess,
        concat!(
            "{\"type\":\"user\",\"cwd\":\"/w\",\"message\":{\"content\":\"start\"}}\n",
            "{\"type\":\"assistant\",\"message\":{\"content\":[{\"type\":\"tool_use\",\"id\":\"toolu_A\",\"name\":\"Agent\",\"input\":{\"subagent_type\":\"general-purpose\",\"description\":\"child\",\"prompt\":\"go\"}}]}}\n",
            "{\"type\":\"user\",\"toolUseResult\":{\"agentId\":\"achild01\",\"status\":\"completed\"},\"message\":{\"content\":[{\"type\":\"tool_result\",\"tool_use_id\":\"toolu_A\",\"content\":\"done\"}]}}\n",
        ),
    )
    .unwrap();
    // The sub-agent's own transcript: two Reads, which a loaded tree counts on the spawn's chip.
    std::fs::write(
        subagents.join("agent-achild01.jsonl"),
        concat!(
            "{\"type\":\"user\",\"message\":{\"content\":\"go\"}}\n",
            "{\"type\":\"assistant\",\"message\":{\"content\":[{\"type\":\"tool_use\",\"id\":\"c1\",\"name\":\"Read\",\"input\":{\"file_path\":\"/a\"}}]}}\n",
            "{\"type\":\"assistant\",\"message\":{\"content\":[{\"type\":\"tool_use\",\"id\":\"c2\",\"name\":\"Read\",\"input\":{\"file_path\":\"/b\"}}]}}\n",
        ),
    )
    .unwrap();

    for extra in [&[][..], &["--full"][..]] {
        let out = Command::new(env!("CARGO_BIN_EXE_agent-replay"))
            .args(["--dump", "-", "--width", "120"])
            .args(extra)
            .arg(&sess)
            .env("CLAUDE_REPLAY_CACHE", dir.join("cache"))
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let text = String::from_utf8_lossy(&out.stdout);
        let heads: Vec<&str> = text
            .lines()
            .filter(|l| l.contains("Agent(general-purpose: child)"))
            .collect();
        assert_eq!(heads.len(), 1, "one spawn head {extra:?}:\n{text}");
        let chip = heads[0].split("child)").nth(1).unwrap().trim();
        assert!(
            chip.starts_with("done"),
            "the chip reads as the viewer draws it, with no tool count {extra:?}: {chip:?}"
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}
