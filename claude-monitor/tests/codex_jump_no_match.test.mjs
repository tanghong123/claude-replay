import assert from "node:assert/strict";
import { test } from "node:test";
import * as jumpQuery from "../src/codex-ui/jump-query.js";

test("unmatched text query explains that jump-to only matches names", () => {
  assert.equal(
    jumpQuery.emptyJumpMessage("RETRY-274"),
    "No agent, project or session has this name.",
  );
});

test("unmatched qualifiers-only query explains that jump-to only matches names", () => {
  assert.equal(
    jumpQuery.emptyJumpMessage("agent:nonexistent"),
    "No agent, project or session has this name.",
  );
  assert.equal(
    jumpQuery.emptyJumpMessage("project:nonexistent"),
    "No agent, project or session has this name.",
  );
});

test("empty or whitespace input keeps neutral No matches", () => {
  assert.equal(jumpQuery.emptyJumpMessage(""), "No matches");
  assert.equal(jumpQuery.emptyJumpMessage("   "), "No matches");
});
