//! CLAUDE.md stays small, and its map names exactly the notes in `docs/notes/` (#s910).
//!
//! Every session in this repository loads CLAUDE.md on every model call. It had grown to
//! 243 KB, about 60,000 tokens, before each area's detail moved into a note of its own;
//! these cases keep it from growing back and keep the map and the notes in step.

use std::collections::BTreeSet;
use std::path::Path;

/// The most CLAUDE.md may hold.
const CAP_BYTES: usize = 32 * 1024;

const WHERE_DETAIL_GOES: &str = "CLAUDE.md holds what applies everywhere and a map of the notes. \
     Put an area's detail in its note under docs/notes/ (the map names each one), or in a new \
     note with one line in the map.";

fn read(path: &str) -> String {
    let full = Path::new(env!("CARGO_MANIFEST_DIR")).join(path);
    std::fs::read_to_string(&full).unwrap_or_else(|e| panic!("reading {}: {e}", full.display()))
}

/// Every `docs/notes/<name>.md` a text names.
fn notes_named(text: &str) -> BTreeSet<String> {
    const PREFIX: &str = "docs/notes/";
    text.match_indices(PREFIX)
        .filter_map(|(at, _)| {
            let rest = &text[at + PREFIX.len()..];
            let name: String = rest
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
                .collect();
            let after = rest[name.len()..].strip_prefix(".md")?;
            let whole = !after.starts_with(|c: char| c.is_ascii_alphanumeric());
            (!name.is_empty() && whole).then(|| name + ".md")
        })
        .collect()
}

#[test]
fn claude_md_stays_under_its_cap() {
    let text = read("CLAUDE.md");
    assert!(
        text.len() <= CAP_BYTES,
        "CLAUDE.md is {} bytes, over its cap of {CAP_BYTES}. {WHERE_DETAIL_GOES}",
        text.len()
    );
}

/// The map: CLAUDE.md's `## Map` section, up to the next heading.
fn map_section(text: &str) -> &str {
    let start = text
        .find("\n## Map")
        .expect("CLAUDE.md has a `## Map` section listing the notes");
    let body = &text[start + 1..];
    let end = body[1..].find("\n## ").map_or(body.len(), |at| at + 1);
    &body[..end]
}

#[test]
fn the_map_names_every_note_and_no_note_that_is_missing() {
    let named = notes_named(map_section(&read("CLAUDE.md")));
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/notes");
    let present: BTreeSet<String> = std::fs::read_dir(&dir)
        .unwrap_or_else(|e| panic!("reading {}: {e}", dir.display()))
        .map(|entry| {
            entry
                .expect("a directory entry")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .filter(|name| name.ends_with(".md"))
        .collect();
    let unmapped: Vec<_> = present.difference(&named).collect();
    let missing: Vec<_> = named.difference(&present).collect();
    assert!(
        unmapped.is_empty() && missing.is_empty(),
        "notes CLAUDE.md's map does not name: {unmapped:?}; notes it names that do not exist: \
         {missing:?}. Each note gets one line in the map (its `## Map` section)."
    );
}

#[test]
fn no_note_is_imported_into_every_session() {
    // Claude Code inlines a file named after an `@` when it loads CLAUDE.md, which would put
    // the note back into every session. Name a note as a plain path instead.
    let text = read("CLAUDE.md");
    for import in ["@docs/", "@./docs/"] {
        assert!(
            !text.contains(import),
            "CLAUDE.md imports a note with `{import}`: name it as a plain path. {WHERE_DETAIL_GOES}"
        );
    }
}

#[test]
fn the_map_ends_at_the_next_heading() {
    let text = "# T\n\n## Map\n- a: `docs/notes/a.md`\n\n## Rules\n- see `docs/notes/b.md`\n";
    assert_eq!(
        notes_named(map_section(text)),
        BTreeSet::from(["a.md".to_string()])
    );
}

#[test]
fn a_note_is_named_only_with_its_whole_name() {
    let named = notes_named("see `docs/notes/app-shell.md`, docs/notes/, and docs/notes/x.mdx");
    assert_eq!(
        named,
        BTreeSet::from(["app-shell.md".to_string()]),
        "a bare folder names no note, nor does another extension"
    );
}
