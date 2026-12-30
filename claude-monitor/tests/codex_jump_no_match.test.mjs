import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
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

test("one monitor's answer is a list; over several machines one of them must have answered", () => {
  const machines = (...states) => states.map(state => ({ state }));
  assert.equal(jumpQuery.listHasCome([]), true);
  for (const states of [["live"], ["stale"], ["failed", "live"], ["waiting", "stale"]]) assert.equal(jumpQuery.listHasCome(machines(...states)), true, `${states}`);
  for (const states of [["failed"], ["waiting"], ["failed", "failed"], ["failed", "waiting"]]) assert.equal(jumpQuery.listHasCome(machines(...states)), false, `${states}`);
});

test("when every machine has failed to answer it says so, and while one may yet it is reading", () => {
  for (const query of ["", "payments"]) {
    assert.equal(jumpQuery.emptyJumpMessage(query, false, false, [{ state: "failed" }, { state: "failed" }]), "No machine has answered yet");
    assert.equal(jumpQuery.emptyJumpMessage(query, false, false, [{ state: "failed" }, { state: "waiting" }]), "Reading the session list…");
  }
});

test("closed, the dialog computes nothing as the list changes", () => {
  const mount = readFileSync(new URL("../src/codex-ui/app-mount.js", import.meta.url), "utf8");
  const source = /^function redrawJump\(\) \{\n[^]*?^\}$/m.exec(mount)[0];
  let drawn = 0, open = false;
  const page = { byId: () => ({ classList: { contains: () => open } }) };
  const redraw = new Function("page", "renderGlobalSearch", `let jumpHeld = false, jumpWanted = false; ${source}; return redrawJump;`)(page, () => drawn++);
  redraw();
  assert.equal(drawn, 0, "closed");
  open = true;
  redraw();
  assert.equal(drawn, 1, "open: the stub is the drawing it calls");
});
