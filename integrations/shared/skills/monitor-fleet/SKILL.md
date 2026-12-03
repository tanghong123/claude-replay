---
name: monitor-fleet
description: Set up agent-monitor-fleet, which holds an SSH tunnel to each machine's agent-monitor so the Agent Monitor Mac app can list machines it reaches only by SSH. Trigger when the user says "add my ssh-only machines to the Mac app", "set up the fleet", "manage my environments", "monitor my other machines", "多环境管理", or otherwise wants agent activity from a machine reachable only over SSH in the Mac app.
---

# monitor-fleet

`agent-monitor` shows what is happening on **one** machine, over loopback only.
`agent-monitor-fleet` is a separate binary that opens one SSH tunnel per
environment and says where each one is on `/api/fleet`. The Agent Monitor Mac
app reads that to list those machines beside the ones it pairs with directly:
the app runs in Apple's sandbox and cannot use the user's SSH keys. The monitor
itself is unchanged and needs no flag.

A machine on the user's tailnet, or the Mac itself, needs no fleet: the app
pairs with its monitor directly. The fleet's old page of tabs is retired; its
address now only says so.

## Discover before you configure

**Never write a host name the user did not give you, and never assume a port.**
The tool ships with an empty config on purpose. Everything in it comes from
discovery or from the user.

```
agent-monitor-fleet discover
```

This probes this machine and every literal `Host` in the user's own SSH config,
reads each monitor's port out of its lock file, and prints what exists. It writes
nothing. Show the user the list.

Then persist it:

```
agent-monitor-fleet discover --add
```

Or curate by hand when the user only wants some of it:

```
agent-monitor-fleet add prod --ssh prod-box
agent-monitor-fleet remove prod
agent-monitor-fleet list
```

The config is JSON at `$AGENT_MONITOR_FLEET_CONFIG`, else `fleet.json` under
`$XDG_CONFIG_HOME` or `~/.config`, in `claude-monitor/` where that directory
already exists and `agent-monitor/` otherwise — the user can edit it directly.

## Hold the tunnels

```
agent-monitor-fleet up --port N
```

Ask the user which port to use, or pick one that is free and say which: the
Mac app is told it once (Machines, The fleet). `up` brings up the tunnels and
prints its URL. **It stays in the foreground and owns the tunnels: they close
when it exits.** So run it where it will outlive your turn — the user's own
terminal, or a login item they set up, is the honest answer; if you background
it yourself, tell the user that closing that shell takes the tunnels down with
it. It opens no browser.

To look without saving anything to the config:

```
agent-monitor-fleet up --port N --discover
```

## When something is missing

Report what the tool reported. Do not fill gaps by guessing.

- No monitor on a host: it is not running there. Suggest starting
  `agent-monitor` on that machine, or `add <name> --port N` if the user knows
  the port.
- A host skipped during discovery: discovery uses `ssh BatchMode`, so a host
  that would ask for a passphrase is skipped rather than left hanging. Suggest
  loading the key into an agent (`ssh-add`), or adding that host with `add`,
  where prompts work.
- Two monitors on one machine: they are found separately, each at its own
  published port, and told apart by cache root. That is expected, not a bug.
- An alias missing from the results: two `Host` entries for the same machine are
  collapsed to one environment — discovery says so on stderr when it happens.
- A tunnel that dies later: `/api/fleet` reports that machine down, and the
  running `up` re-opens that tunnel itself, with backoff. Report the reason and
  let it — restarting the fleet costs the tunnels that were fine. A *monitor*
  that is down is a different thing: the fleet starts nothing, so that one stays
  down until someone starts it. `agent-monitor-fleet status` re-probes from the
  command line.
- A machine the app lists as not paired: a monitor that requires pairing needs
  the app's pairing too. That is done in the app, not with this tool.

## Getting the binary

If `agent-monitor-fleet --help` fails, it is not installed:

```
brew install tanghong123/tap/agent-monitor-fleet
```

Or, from a `claude-replay` checkout: `cargo install --path claude-monitor-fleet`.
