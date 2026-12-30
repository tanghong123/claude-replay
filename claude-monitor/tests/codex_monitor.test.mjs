import assert from "node:assert/strict";
import { test } from "node:test";
import { monitorSessionId, nativeSessionGroups, nativeSessionTree, tierOptions } from "../src/codex-workspace/monitor-model.js";
import { groupSessions, hideAction, visibleTree } from "../src/codex-ui/shared/session-visibility.js";
import { hiddenTotal, unlistedHides } from "../src/codex-ui/session-list.js";
import { sessionBucket, needsPerson, denoteState, displayState } from "../src/codex-ui/shared/state-labels.js";
import { modelOptions } from "../src/codex-workspace/model.js";

test("native path identifies the exact original Monitor stream, independent of UUID-shaped filename suffixes", () => {
  assert.equal(monitorSessionId({ id: "native-a", path: "/home/sessions/rollout-t-native-a_suffix.jsonl" }), "rollout-t-native-a_suffix");
  assert.equal(monitorSessionId({ id: "new" }), "native:new");
});

test("native history owns visibility and project identity while original parser metadata survives", () => {
  const old = { groups: [{ rows: [{ id: "rollout-t-native-a", agent: "codex", name: "old", family: "family", cost: 12, state: "idle" }, { id: "foreign", agent: "codex", name: "Must disappear" }] }] };
  const threads = [{ id: "native-a", path: "/home/rollout-t-native-a.jsonl", cwd: "/repo", projectId: "p", name: "Native title", status: { type: "active" }, updatedAt: 3 }, { id: "new", cwd: "/repo", projectId: "p" }];
  const result = nativeSessionGroups(old, threads, [{ id: "p", name: "Project" }]);
  assert.equal(result.groups.length, 1); assert.equal(result.groups[0].label, "Project");
  assert.equal(result.groups[0].rows.length, 2);
  const row = result.groups[0].rows[0];
  assert.equal(row.nativeThreadId, "native-a"); assert.equal(row.cost, 12); assert.equal(row.family, "family"); assert.equal(row.name, "Native title"); assert.equal(row.state, "growing");
  assert.equal(result.groups[0].rows.some(row => row.id === "foreign"), false);
});

test("Fast picks the native advertised tier and preserves Standard as explicit null", () => {
  const [model] = modelOptions([{ id: "m", serviceTiers: [{ id: "priority", name: "Fast", description: "2x speed" }, null], defaultServiceTier: null }]);
  assert.deepEqual(tierOptions(model), [{ id: null, name: "Standard", description: "Standard speed" }, { id: "priority", name: "Fast", description: "2x speed" }]);
  assert.deepEqual(tierOptions(modelOptions([{ id: "unsupported" }])[0]), [{ id: null, name: "Standard", description: "Standard speed" }]);
});

test("overlapping native project roots keep distinct project identities without changing Monitor hide keys", () => {
  const groups = nativeSessionGroups({ groups: [] }, [
    { id: "a", cwd: "/repo", projectId: "one" }, { id: "b", cwd: "/repo", projectId: "two" },
    { id: "c", cwd: "/repo/nested", projectId: "one" },
  ], [{ id: "one", name: "One" }, { id: "two", name: "Two" }]).groups;
  const [agent] = nativeSessionTree(groups, groupSessions);
  assert.deepEqual(agent.projects.map(project => project.name), ["One", "Two"]);
  assert.deepEqual(agent.projects.map(project => project.sessions.map(row => row.nativeThreadId)), [["a", "c"], ["b"]]);
  assert.notEqual(agent.projects[0].id, agent.projects[1].id);
  assert.equal(agent.projects[0].ignoreKey, "p:/repo");
});

test("native idle status retires stale busy metadata from an earlier Monitor scan", () => {
  const result = nativeSessionGroups({ groups: [{ rows: [{ id: "rollout", state: "growing", agentState: "busy" }] }] }, [
    { id: "thread", path: "/home/rollout.jsonl", cwd: "/repo", status: { type: "idle" } },
  ], []);
  assert.equal(result.groups[0].rows[0].state, "idle");
  assert.equal(result.groups[0].rows[0].agentState, "idle");
});


test("native waiting flags and completion update every original Monitor state consumer together", () => {
  let row = { id: "rollout", state: "growing", agentState: "busy", stateReason: "tool", stateConfidence: "inferred" };
  const advance = status => {
    row = nativeSessionGroups({ groups: [{ rows: [row] }] }, [{ id: "thread", path: "/home/rollout.jsonl", cwd: "/repo", updatedAt: 20, status }], []).groups[0].rows[0];
    return row;
  };
  advance({ type: "active", activeFlags: ["waitingOnApproval"] });
  assert.equal(sessionBucket(row), "blocked"); assert.equal(needsPerson(row), true);
  assert.deepEqual(denoteState(row), { label: "Awaiting permission", tone: "wait" });
  advance({ type: "active", activeFlags: ["waitingOnUserInput"] });
  assert.equal(sessionBucket(row), "blocked"); assert.equal(displayState(row).label, "Awaiting an answer");
  advance({ type: "active", activeFlags: [] });
  assert.equal(sessionBucket(row), "active"); assert.equal(needsPerson(row), false);
  advance({ type: "idle" });
  assert.equal(sessionBucket(row), "idle"); assert.equal(needsPerson(row), false);
  assert.deepEqual(denoteState(row, 0), { label: "New result", tone: "unread" }); assert.equal(denoteState(row, 20), null);
  row.stateReason = "permission"; row.agentState = "wait";
  advance({ type: "idle" }); assert.equal(sessionBucket(row), "idle"); assert.equal(displayState(row).label, "Done");
  advance({ type: "systemError" }); assert.equal(sessionBucket(row), "blocked"); assert.equal(needsPerson(row), true);
});


test("current observed terminal failures or questions survive native idle but older transcript evidence retires", () => {
  for (const reason of ["ended-question", "error", "failed", "stalled", "exited-mid-work"]) {
    const previous = { id: "rollout", state: "idle", agentState: "idle", stateReason: reason, stateConfidence: "observed", stateDetail: "Current transcript evidence", activityTs: 20 };
    const row = updatedAt => nativeSessionGroups({ groups: [{ rows: [previous] }] }, [{ id: "thread", path: "/home/rollout.jsonl", cwd: "/repo", updatedAt, status: { type: "idle" } }], []).groups[0].rows[0];
    assert.equal(sessionBucket(row(20)), "blocked"); assert.equal(row(20).stateDetail, previous.stateDetail);
    assert.equal(sessionBucket(row(21)), "idle"); assert.equal(row(21).stateReason, "done");
  }
});


test("a hidden native project retains Monitor visibility and its original Restore action", () => {
  const legacy = { groups: [{ kind: "project", label: "repo", ignoreKey: "p:/repo", hidden: true, rows: [{ id: "rollout", hidden: true }] }] };
  const native = nativeSessionGroups(legacy, [{ id: "thread", path: "/home/rollout.jsonl", cwd: "/repo", projectId: "project" }], [{ id: "project", name: "Project" }]);
  const tree = nativeSessionTree(native.groups, groupSessions);
  assert.deepEqual(visibleTree(tree), []);
  const [agent] = visibleTree(tree, { showHidden: true });
  assert.equal(agent.projects[0].hidden, true);
  assert.equal(agent.projects[0].sessions[0].hidden, true);
  assert.deepEqual(hideAction(agent.projects[0], "project"), { op: "remove", key: "p:/repo", title: "Restore this project", icon: "back" });
});

/** What Include hidden opens for an answer: its count, the hidden rows of the list, and the foot's keys. */
const included = native => {
  const rows = native.groups.flatMap(group => group.rows), foot = unlistedHides(native.hiddenUnlisted, native.groups);
  return { count: hiddenTotal(rows, foot), rows: rows.filter(row => row.hidden && !row.startedBy).map(row => row.id), foot: foot.map(entry => entry.ignoreKey) };
};

test("a hide no server row stands for is the native group's or thread's that has its key (#s1414)", () => {
  const entry = ignoreKey => ({ ignoreKey, kind: "project", label: ignoreKey, secondary: "" });
  const threads = [{ id: "a", path: "/home/ra.jsonl", cwd: "/repo/sub" }, { id: "b", cwd: "/other" }, { id: "c", cwd: "/other" }];
  // The server files ra under the repository; the native group goes by the thread's own folder.
  const legacy = { groups: [{ kind: "project", label: "repo", ignoreKey: "p:/repo", hidden: false, rows: [{ id: "ra", agent: "codex", ignoreKey: "s:ra", hidden: false }] }],
    hiddenUnlisted: [entry("p:/repo/sub"), entry("s:native:b"), entry("p:/gone")] };
  const native = nativeSessionGroups(legacy, threads, []);
  assert.deepEqual(native.groups.map(group => [group.ignoreKey, group.hidden, group.rows.map(row => !!row.hidden)]), [["p:/repo/sub", true, [true]], ["p:/other", false, [true, false]]]);
  assert.equal(included(native).count, 3, "both count as hidden with the one in the foot, so Include hidden can show them");
  assert.deepEqual(unlistedHides(native.hiddenUnlisted, native.groups).map(e => e.ignoreKey), ["p:/gone"], "each has its Restore on its row, the third in the foot");
  const tree = nativeSessionTree(native.groups, groupSessions);
  assert.deepEqual(visibleTree(tree)[0].projects.map(project => [project.ignoreKey, project.rows.map(row => row.id)]), [["p:/other", ["native:c"]]]);
  const [sub] = visibleTree(tree, { showHidden: true })[0].projects;
  assert.deepEqual(hideAction(sub, "project"), { op: "remove", key: "p:/repo/sub", title: "Restore this project", icon: "back" });
});

test("whatever the native threads leave of a hide, it is counted once and has one way back (#s1414)", () => {
  const row = (id, more = {}) => ({ id, agent: "codex", name: `the ${id} count`, ignoreKey: `s:${id}`, hidden: false, ...more });
  const group = (path, rows, hidden = false) => ({ kind: "project", label: path.slice(1), secondary: `~${path}`, ignoreKey: `p:${path}`, hidden, rows: rows.map(one => hidden ? { ...one, hidden: true } : one) });
  const play = (groups, threads = [], hiddenUnlisted = []) => included(nativeSessionGroups({ groups, hiddenUnlisted }, threads, []));
  const thread = (id, cwd) => ({ id, path: `/home/${id}.jsonl`, cwd });
  // A hidden repository's thread is filed under its own folder: the row there, and the project in the foot.
  assert.deepEqual(play([group("/repo", [row("ra")], true)], [thread("ra", "/repo/sub")]), { count: 2, rows: ["ra"], foot: ["p:/repo"] });
  // The same with another project's worker left in the repository, which has no head in the list.
  assert.deepEqual(play([group("/repo", [row("ra"), row("w", { agent: "claude", startedBy: "x" })], true)], [thread("ra", "/repo/sub")]), { count: 2, rows: ["ra"], foot: ["p:/repo"] });
  // A hidden session that is no native thread now, as an archived one, by its name over its project's path.
  const archived = nativeSessionGroups({ groups: [group("/repo", [row("ra", { hidden: true }), row("rb")])] }, [thread("rb", "/repo")], []);
  assert.deepEqual(included(archived), { count: 1, rows: [], foot: ["s:ra"] });
  assert.deepEqual(archived.hiddenUnlisted, [{ ignoreKey: "s:ra", kind: "session", label: "the ra count", secondary: "~/repo" }]);
  // A hidden project none of whose sessions is a native thread now: one entry, not one more for the session.
  assert.deepEqual(play([group("/repo", [row("ra")], true)]), { count: 1, rows: [], foot: ["p:/repo"] });
  // A thread hidden in a project that isn't, and one in a hidden project it stays in: on their rows alone.
  assert.deepEqual(play([group("/repo", [row("ra", { hidden: true }), row("rb")])], [thread("ra", "/repo"), thread("rb", "/repo")]), { count: 1, rows: ["ra"], foot: [] });
  assert.deepEqual(play([group("/repo", [row("ra")], true)], [thread("ra", "/repo")]), { count: 1, rows: ["ra"], foot: [] });
  // A hidden project of workers alone comes named by the server, and isn't named again.
  assert.deepEqual(play([group("/w", [row("w", { agent: "claude", startedBy: "x" })], true)], [], [{ ignoreKey: "p:/w", kind: "project", label: "w", secondary: "~/w" }]), { count: 1, rows: [], foot: ["p:/w"] });
  assert.ok(!("hiddenUnlisted" in nativeSessionGroups({ groups: [group("/repo", [row("ra")])] }, [], [])), "nothing hidden, nothing named");
});
