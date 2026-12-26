//! A script that a test writes and runs is put in place by a `cp` child, never by the test's own
//! process (#s241, #s1287).
//!
//! Linux refuses to run a file that any process holds open for writing (ETXTBSY, "Text file
//! busy"). A test that starts a child while another test is still writing its script hands that
//! child a copy of the write descriptor until the child execs, so the script fails to run now and
//! then, on Linux only. Renaming the file afterwards doesn't help: the descriptor belongs to the
//! file, not to its name. Four files had learned this one at a time and a fifth had not
//! (`taskq_journal.rs`, red twice on 2026-12-26), so this case reads every source file.
//!
//! It knows the spelling those five had, and only that: `fs::write(` or `File::create(`, then at most
//! 40 lines below `set_permissions(` with the same first argument and `from_mode(0o7` in the call. It
//! doesn't see a `chmod` child, `set_mode`, a mode of `0o555` or in a constant, `OpenOptions`, the
//! same path spelled another way, or a mode set further down: none is in the tree today, and they are
//! the author's to avoid. It can also refuse right code: a draft under another name than `draft`, or a
//! data file written above a script of the same name.

use std::path::{Path, PathBuf};

const HOW: &str = "Write a draft, have a `cp` child put it in place, then set its mode: the \
     `write_script` helper of that crate's tests, or a copy of it (claude-monitor/src/lib.rs). Name \
     the draft `draft`: this check takes any other name for the script itself.";

/// The first argument of the call that opens at `at` (just after its bracket), its `&` dropped.
fn first_argument(text: &str, at: usize) -> &str {
    let rest = &text[at..];
    let end = rest.find([',', ')']).unwrap_or(rest.len());
    rest[..end].trim().trim_start_matches('&')
}

/// The lines that make a file runnable which this process wrote itself a little above.
fn written_here(text: &str) -> Vec<(usize, &str)> {
    const SET: &str = "set_permissions(";
    text.match_indices(SET)
        .filter_map(|(at, _)| {
            let name = first_argument(text, at + SET.len());
            let call = &text[at..];
            let runnable = call[..call.find(';').unwrap_or(call.len())].contains("from_mode(0o7");
            // A draft is what the helpers write, and nothing runs one.
            if !runnable || name == "draft" {
                return None;
            }
            let above: Vec<&str> = text[..at].rsplitn(41, '\n').collect();
            let from = above.iter().take(40).map(|l| l.len() + 1).sum::<usize>();
            let near = &text[at.saturating_sub(from.saturating_sub(1))..at];
            ["fs::write(", "File::create("]
                .iter()
                .any(|write| {
                    near.match_indices(write)
                        .any(|(w, _)| first_argument(near, w + write.len()) == name)
                })
                .then(|| (text[..at].matches('\n').count() + 1, name))
        })
        .collect()
}

fn sources(dir: &Path, found: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        if path.is_dir() {
            if !name.starts_with('.') && !["target", "vendor", "node_modules"].contains(&&*name) {
                sources(&path, found);
            }
        } else if name.ends_with(".rs") {
            found.push(path);
        }
    }
}

#[test]
fn no_test_runs_a_script_its_own_process_wrote() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut files = Vec::new();
    sources(root, &mut files);
    // This file quotes the shape it looks for.
    files.retain(|file| !file.ends_with("tests/written_scripts.rs"));
    assert!(files.len() > 100, "only {} source files read", files.len());
    let found: Vec<String> = files
        .iter()
        .flat_map(|file| {
            let text = std::fs::read_to_string(file).unwrap();
            let at = file.strip_prefix(root).unwrap().display().to_string();
            written_here(&text)
                .into_iter()
                .map(|(line, name)| format!("{at}:{line}: `{name}`"))
                .collect::<Vec<_>>()
        })
        .collect();
    assert!(
        found.is_empty(),
        "written by this process, then made runnable:\n{}\n{HOW}",
        found.join("\n")
    );
}

#[test]
fn the_reading_tells_a_script_from_a_draft_and_from_a_folder() {
    let own = "std::fs::write(\n    &fake,\n    body,\n)\n.unwrap();\n{\n    std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();\n}\n";
    assert_eq!(written_here(own), [(7, "fake")]);
    let created = "let f = std::fs::File::create(&fake).unwrap();\nfs::set_permissions(&fake, fs::Permissions::from_mode(0o700)).unwrap();\n";
    assert_eq!(written_here(created), [(2, "fake")]);
    for fine in [
        // The helper: a draft, then `path` by a child.
        "std::fs::write(&draft, body).unwrap();\ncp(&draft, path);\nstd::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();\n",
        // A folder, and a file nobody runs.
        "std::fs::create_dir_all(&dir).unwrap();\nstd::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();\n",
        "std::fs::write(&key, k).unwrap();\nstd::fs::set_permissions(&key, std::fs::Permissions::from_mode(0o600)).unwrap();\n",
    ] {
        assert_eq!(written_here(fine), [], "{fine}");
    }
}
