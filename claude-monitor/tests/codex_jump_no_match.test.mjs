import assert from "node:assert/strict";
import { test } from "node:test";
import * as jumpQuery from "../src/codex-ui/jump-query.js";

test("unmatched text query explains that jump-to only matches names", () => {
  assert.equal(
    jumpQuery.emptyJumpMessage("RETRY-274"),
    "No agent, project or session name matches.",
  );
});

test("unmatched qualifiers-only query explains that jump-to only matches names", () => {
  assert.equal(
    jumpQuery.emptyJumpMessage("agent:nonexistent"),
    "No agent, project or session name matches.",
  );
  assert.equal(
    jumpQuery.emptyJumpMessage("project:nonexistent"),
    "No agent, project or session name matches.",
  );
});

test("words under a qualifier read the same, since the name may exist outside it", () => {
  for (const query of ["agent:claude payments", "project:web payments"]) {
    assert.equal(jumpQuery.emptyJumpMessage(query), "No agent, project or session name matches.");
  }
});

test("before a list has come it says it is reading, typed or not", () => {
  for (const query of ["", "   ", "payments", "agent:claude"]) {
    assert.equal(jumpQuery.emptyJumpMessage(query, false), "Reading the session list…");
  }
});

test("a first reading that failed reads as the list's own toast does, not as still reading", () => {
  for (const query of ["", "payments"]) {
    assert.equal(jumpQuery.emptyJumpMessage(query, false, true), "Session scan failed — retrying");
  }
  // Once a list has come, a later failed reading changes nothing: the rows are still matched.
  assert.equal(jumpQuery.emptyJumpMessage("payments", true, true), "No agent, project or session name matches.");
});

test("empty or whitespace input keeps neutral No matches", () => {
  assert.equal(jumpQuery.emptyJumpMessage(""), "No matches");
  assert.equal(jumpQuery.emptyJumpMessage("   "), "No matches");
});
