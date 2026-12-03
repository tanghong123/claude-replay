---
description: Hold SSH tunnels to other machines' agent-monitor for the Agent Monitor Mac app (discovers monitors, opens the tunnels, answers /api/fleet)
argument-hint: [optional extra ssh destination]
allowed-tools: Bash(agent-monitor-fleet:*)
---

Set up `agent-monitor-fleet`, which holds an SSH tunnel to each machine's
`agent-monitor` so the Agent Monitor Mac app can list machines it reaches only
by SSH.

Do it in this order, and do not invent host names or ports — everything comes
from discovery or from the user. `$ARGUMENTS`, if given, is an extra SSH
destination to include.

1. Survey what actually exists (this writes nothing):

   ```
   agent-monitor-fleet discover
   ```

   With an argument: `agent-monitor-fleet discover --host $ARGUMENTS`

2. Show the user the list. If it is empty, say so — no monitor is running
   anywhere reachable — and stop rather than guessing a port.

3. Ask which local port the fleet should answer on (or pick a free one and say
   which), then save the list and hold the tunnels:

   ```
   agent-monitor-fleet discover --add
   agent-monitor-fleet up --port <N>
   ```

`up` holds the tunnels open in the foreground and they close when it exits, so
run it where it will outlive this turn. Tell the user to give that port to the
Mac app (Machines, The fleet). A tunnel that drops later is re-opened by that
same process, with backoff — a machine reading down is not a reason to restart
it. The fleet's old page of tabs is retired; it opens no browser.
