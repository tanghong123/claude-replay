//! `agent-monitor-fleet` — SSH tunnels to several machines' monitors, for the Agent Monitor Mac app.
//!
//! `agent-monitor` answers "what is happening on THIS machine" and is documented as
//! single-machine on purpose (`design/claude-monitor.md`: "Not multi-machine. Everything assumes
//! one filesystem and one process table."). That is a good boundary and this crate does not move
//! it: the monitor gains no flag, no remote mode and no extension point. This is a separate
//! binary that opens the mechanism the design already named — an SSH tunnel — once per machine,
//! and publishes where each tunnel is on `/api/fleet`, which the Mac app reads to list those
//! machines beside every other (`design/monitor-hub.md` D10: the sandboxed app cannot run `ssh`
//! with the reader's keys). Its page of tabs, those monitors' own pages in iframes, is retired
//! (#s824, D12): `/` says so and where the machines are read now.
//!
//! Nothing about the user's setup is assumed. There is no default host list (`config`), no default
//! port ladder (`tunnel`), and the port each monitor serves on is read from that monitor's own
//! lock file rather than guessed (`probe`). Discovery, when asked for, reads the user's own SSH
//! config and adds nothing to it. On a machine with no SSH config and no monitor running, every
//! command still works and reports finding nothing.
//!
//! Read-only and loopback, like the monitor: this process forwards ports and answers `/api/fleet`.

mod config;
mod probe;
mod sshconf;
mod tunnel;

use anyhow::{Context, Result};
use claude_replay_html::{spawn_listener, HttpResponse};
use config::Env;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tunnel::Tunnel;

/// What `/` answers since the page of tabs retired (#s824): that it did, and where the machines
/// are read now. `{{VERSION}}` substituted.
const RETIRED_PAGE: &str = "<!doctype html>
<html lang=\"en\"><head><meta charset=\"utf-8\"><title>agent-monitor-fleet</title>
<meta name=\"viewport\" content=\"width=device-width,initial-scale=1\">
<style>body{font:15px/1.5 system-ui,sans-serif;max-width:36em;margin:3em auto;padding:0 1em}
code{font-size:90%}</style></head><body>
<h1>agent-monitor-fleet {{VERSION}}</h1>
<p>The fleet's page of tabs is retired. This fleet still holds an SSH tunnel to each machine in
its config, for the <b>Agent Monitor</b> Mac app, which lists those machines with every other:
in the app, open Machines and give The fleet this port.</p>
<p>Each machine's own monitor page is still at its own address. Where each machine is now, and
whether it answers: <a href=\"/api/fleet\"><code>/api/fleet</code></a>.</p>
</body></html>
";

const HELP: &str = "\
agent-monitor-fleet — SSH tunnels to several machines' agent-monitor, for the Agent Monitor Mac app

USAGE:
  agent-monitor-fleet up [--port N] [--discover]
  agent-monitor-fleet discover [--add] [--host DEST]... [--ssh-config PATH]
  agent-monitor-fleet list | status
  agent-monitor-fleet add NAME [--ssh DEST] [--ssh-option ARG]... [--cache-root PATH] [--port N]
  agent-monitor-fleet remove NAME

  up          Open one SSH tunnel per configured environment and answer /api/fleet, which the
              Mac app reads (Machines, The fleet, this --port). The page of tabs is retired.
              --discover uses what discovery finds instead of the config, without saving it.
  discover    Probe this machine and every literal Host in your SSH config for a running
              monitor. --add writes what it finds to the config.
  status      Probe the configured environments and report, without opening anything.
  add         Add or update one environment. No --ssh means this machine.

The config is a JSON file you can edit: $CLAUDE_MONITOR_FLEET_CONFIG, else
$XDG_CONFIG_HOME/agent-monitor/fleet.json, else ~/.config/agent-monitor/fleet.json.
It ships empty — every host in it is one you or discovery put there.

A monitor's port is READ from its own lock (<cache root>/LOCK), never assumed, so a monitor on
a non-default --port, or a second one under its own $CLAUDE_MONITOR_CACHE, is found as it is.
Local tunnel ports are allocated by the kernel, so nothing collides with what you already run.

Discovery uses ssh BatchMode: a host that needs a passphrase typed is skipped rather than left
hanging. Load your key into an agent, or add that host with `add`, where prompts work.
";

fn main() -> Result<()> {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() || args[0] == "--help" || args[0] == "-h" {
        print!("{HELP}");
        return Ok(());
    }
    if args[0] == "--version" || args[0] == "-V" {
        println!("agent-monitor-fleet {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    let cmd = args.remove(0);
    match cmd.as_str() {
        "up" => up(&args),
        "discover" => discover(&args),
        "list" => list(),
        "status" => status(),
        "add" => add(&args),
        "remove" => remove(&args),
        other => anyhow::bail!("unknown command {other:?} (try --help)"),
    }
}

/// One environment this process brought up: where it is, and what reaches it from here.
struct Live {
    name: String,
    via: String,
    /// The loopback port on THIS machine — a tunnel's local end, or the local monitor's own port.
    /// Not fixed for the process's life: a re-opened forward can land on a different one, and
    /// `/api/fleet` publishes it so the Mac app follows.
    port: u16,
    /// `None` for this machine: there is nothing to forward.
    forward: Option<Forward>,
}

/// A forward this process holds, together with what it takes to put it back.
///
/// The two live in one field on purpose. A tunnel whose re-open recipe could go missing is a tunnel
/// that can drop and stay dropped while `/api/fleet` cheerfully reports it as being repaired.
struct Forward {
    tunnel: Tunnel,
    spec: Reopen,
}

/// Where a forward goes: the same destination, the same ssh options, the same remote port it was
/// opened with. Everything needed to re-establish it and nothing else, so re-opening cannot quietly
/// take a different route than the first connect did.
#[derive(Clone)]
struct Reopen {
    host: String,
    ssh_options: Vec<String>,
    remote_port: u16,
}

impl Live {
    fn url(&self) -> String {
        format!("http://127.0.0.1:{}/", self.port)
    }
}

/// The one-column answer to "where is this". Everything that prints an environment goes through
/// here, so "no `ssh` destination means this machine" is decided in exactly one place
/// ([`Env::is_local`]) rather than re-derived at each print site.
fn location(env: &Env) -> &str {
    match &env.ssh {
        Some(dest) if !env.is_local() => dest,
        _ => "this machine",
    }
}

// ---------------------------------------------------------------------------------------------
// up
// ---------------------------------------------------------------------------------------------

fn up(args: &[String]) -> Result<()> {
    let mut port = 0u16; // 0 ⇒ the kernel picks; a fixed default would be a guess about the user's ports
    let mut use_discovery = false;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--port" => {
                port = it
                    .next()
                    .and_then(|v| v.parse().ok())
                    .context("--port needs a number")?
            }
            // Nothing is opened since the page retired (#s824); still accepted, so a script or a
            // login item written for the page keeps working.
            "--no-open" => {}
            "--discover" => use_discovery = true,
            other => anyhow::bail!("up: unknown flag {other:?}"),
        }
    }

    let envs = if use_discovery {
        let found = survey(&Survey::default())?;
        found.into_iter().map(|f| f.env).collect()
    } else {
        let at = config::path()?;
        let fleet = config::load(&at)?;
        anyhow::ensure!(
            !fleet.environments.is_empty(),
            "no environments configured in {}\n  \
             run `agent-monitor-fleet discover --add` to find the ones you have, or \
             `agent-monitor-fleet up --discover` to use them once without saving",
            at.display()
        );
        fleet.environments
    };

    // Sequential on purpose: an SSH passphrase or host-key prompt needs the terminal to itself.
    let mut live: Vec<Live> = Vec::new();
    for env in &envs {
        match bring_up(env) {
            Ok(l) => {
                eprintln!("  {:<20} {:<24} → 127.0.0.1:{}", l.name, l.via, l.port);
                live.push(l);
            }
            // One unreachable machine must not cost the user the others: the fleet comes up
            // without it and says which one and why.
            Err(e) => eprintln!("  {:<20} skipped: {e:#}", env.name),
        }
    }
    anyhow::ensure!(
        !live.is_empty(),
        "nothing came up — no environment answered"
    );

    let page = retired_page();

    // The tunnels live here for the rest of the process: dropping this vec takes them down on a
    // normal exit, and each tunnel's stdin pipe takes it down on the paths where no destructor runs
    // (`Ctrl-C`, `kill`) — see `tunnel`. Either way the user gets their ports back.
    let live = Arc::new(Mutex::new(live));
    let handler = {
        let live = live.clone();
        Arc::new(move |req: &claude_replay_html::Request| -> HttpResponse {
            route(req.name, &page, &live)
        })
    };
    let bound = spawn_listener(port, handler).with_context(|| format!("bind 127.0.0.1:{port}"))?;
    let url = format!("http://127.0.0.1:{bound}/");
    eprintln!(
        "fleet serving {url}api/fleet for the Agent Monitor Mac app (loopback only — Ctrl-C to \
         stop, tunnels close with it; a tunnel that drops is re-opened)"
    );
    println!("{url}");
    // Holding the tunnels is not a one-off: networks change and laptops sleep, so one thread watches
    // the forwards this process owns and puts back the ones that drop, per environment.
    {
        let live = live.clone();
        std::thread::spawn(move || supervise(&live));
    }
    loop {
        std::thread::park();
    }
}

/// Resolve one configured environment to something reachable from here.
fn bring_up(env: &Env) -> Result<Live> {
    let (remote_port, _root) = resolve_port(env)?;
    match &env.ssh {
        None => {
            anyhow::ensure!(
                tunnel::serves_http(remote_port),
                "nothing serves 127.0.0.1:{remote_port} on this machine"
            );
            Ok(Live {
                name: env.name.clone(),
                via: "this machine".into(),
                port: remote_port,
                forward: None,
            })
        }
        Some(host) => {
            let tunnel = Tunnel::open(host, &env.ssh_options, remote_port, 3)?;
            Ok(Live {
                name: env.name.clone(),
                via: format!("ssh {host}"),
                port: tunnel.local_port(),
                forward: Some(Forward {
                    tunnel,
                    spec: Reopen {
                        host: host.clone(),
                        ssh_options: env.ssh_options.clone(),
                        remote_port,
                    },
                }),
            })
        }
    }
}

/// The port a configured environment's monitor is on: pinned if the user pinned it, otherwise read
/// from that machine's lock.
///
/// Two monitors and no `cache_root` is refused rather than guessed. Picking one silently is how an
/// aggregator ends up showing yesterday's build under a name labelled with today's.
fn resolve_port(env: &Env) -> Result<(u16, Option<String>)> {
    if let Some(p) = env.port {
        return Ok((p, env.cache_root.clone()));
    }
    let found = probe::probe(
        env.ssh.as_deref(),
        &env.ssh_options,
        env.cache_root.as_deref(),
        true,
    )?;
    if let Some(root) = &env.cache_root {
        let hit = found
            .iter()
            .find(|f| &f.root == root)
            .with_context(|| format!("no monitor lock under {root}"))?;
        return Ok((hit.port, Some(hit.root.clone())));
    }
    match found.as_slice() {
        [] => anyhow::bail!(
            "no running monitor found — start one there, or pin it with `add {} --port N`",
            env.name
        ),
        [one] => Ok((one.port, Some(one.root.clone()))),
        many => {
            let list = many
                .iter()
                .map(|f| format!("{} (port {})", f.root, f.port))
                .collect::<Vec<_>>()
                .join(", ");
            anyhow::bail!(
                "{} runs {} monitors — say which: `add {} --cache-root <one of: {list}>`",
                env.name,
                many.len(),
                env.name
            )
        }
    }
}

/// The port a health probe names in `Host` (#s150): the monitor's own, which through a forward is
/// the remote port the tunnel was opened to, not the local end the probe connects to.
fn probe_authority(local: u16, spec: Option<&Reopen>) -> u16 {
    spec.map_or(local, |s| s.remote_port)
}

/// The answer to `GET /api/fleet`: `{"envs": [{"name", "url", "up", "code", "why"}, …]}`, one
/// entry per environment, in the order they were brought up.
///
/// Its reader is the Agent Monitor Mac app: the reader runs `agent-monitor-fleet up --port N` as the
/// app's tunnel helper, tells the app the port, and the app reads this answer every few seconds
/// (design/monitor-hub.md D10); the fleet's
/// own page, which followed `url` too, is retired (#s824). The app makes the shape a contract:
/// - It keeps an entry only when `name` is a non-empty string and `url` is exactly
///   `http://127.0.0.1:<port>/`. It sets anything else aside.
/// - It sends to a machine only while `up` is JSON `true`. Any other value reads as down. `up`
///   is true for any HTTP answer, a paired monitor's `401` included, so a paired machine reads
///   up.
/// - While a dropped forward is being re-opened, `url` keeps the old local port and `up` is
///   false. From the app's first read after the drop, that is what keeps it from sending a token
///   to a port another process may now hold. `supervise` keeps the dead forward in place until
///   `Tunnel::reopen` returns, for this reason.
///
/// Changing any of these changes the app's contract.
/// `the_fleet_answer_keeps_the_shape_the_mac_app_reads` holds it.
fn health_json(live: &Mutex<Vec<Live>>) -> String {
    let mut envs = Vec::new();
    if let Ok(mut guard) = live.lock() {
        for l in guard.iter_mut() {
            let forward_up = match &mut l.forward {
                Some(f) => f.tunnel.is_up(),
                None => true,
            };
            let code = if forward_up {
                tunnel::status_code_as(
                    l.port,
                    probe_authority(l.port, l.forward.as_ref().map(|f| &f.spec)),
                )
            } else {
                None
            };
            envs.push(serde_json::json!({
                "name": l.name,
                // Published every poll: a re-opened forward can land on a different local port,
                // and this is how the Mac app follows its machine.
                "url": l.url(),
                "up": code.is_some(),
                "code": code,
                "why": if !forward_up {
                    "the ssh tunnel dropped — re-opening it"
                } else if code.is_none() {
                    "the monitor is not answering"
                } else { "" },
            }));
        }
    }
    serde_json::json!({ "envs": envs }).to_string()
}

/// How often the supervisor looks at the forwards this process holds. Cheap by design: a `try_wait`
/// per child and no I/O, so it can be often enough that a blip costs seconds.
const WATCH_TICK: Duration = Duration::from_secs(2);

/// How long to wait before trying a host again after a failed re-open, doubling to [`BACKOFF_MAX`].
/// The first attempt is immediate — the common case is an ssh that died while the network is fine.
const BACKOFF_MIN: Duration = Duration::from_secs(2);

/// The ceiling on that backoff. A host that is off the network for an hour is asked once a minute,
/// not once a tick, and a host whose key needs a passphrase nobody is there to type does not spin.
const BACKOFF_MAX: Duration = Duration::from_secs(60);

/// The next wait after a failed re-open: twice the last one, up to the ceiling.
fn backoff_after(previous: Duration) -> Duration {
    (previous * 2).min(BACKOFF_MAX)
}

/// Keep the forwards this process opened for as long as it runs — the half of R6 that is not about
/// cleanup.
///
/// The fleet is not a supervisor of other people's processes (`design/monitor-fleet.md` §7): a
/// monitor that is down stays down and is reported down. A forward is not someone else's process.
/// This process spawned it, the machine it runs on sleeps and changes networks, and without this
/// the first blip costs a machine for the rest of the process's life while `/api/fleet` truthfully
/// reports a tunnel nobody is going to fix. So a dropped forward is re-opened, and a stopped monitor is
/// still only reported.
///
/// Per environment, and re-opening happens OUTSIDE the lock: `ssh` can take twenty seconds to
/// decide, and `/api/fleet` must keep answering meanwhile — a health strip that freezes while one
/// tunnel is repaired looks exactly like a fleet that died.
fn supervise(live: &Mutex<Vec<Live>>) {
    // Retry state is the supervisor's, not the environment's: nothing else needs it, and keeping it
    // here means a `Live` cannot carry a stale schedule around.
    let mut wait: Vec<Duration> = Vec::new();
    let mut not_before: Vec<Option<Instant>> = Vec::new();
    loop {
        std::thread::sleep(WATCH_TICK);
        let now = Instant::now();
        let mut dropped: Vec<(usize, String, Reopen, u16)> = Vec::new();
        {
            let Ok(mut guard) = live.lock() else {
                // Something panicked holding the lock; this thread can no longer trust that the
                // tunnels it would repair are the ones in the vec. Say so instead of looping.
                eprintln!(
                    "fleet: the environment list is poisoned — forwards are no longer watched"
                );
                return;
            };
            wait.resize(guard.len(), BACKOFF_MIN);
            not_before.resize(guard.len(), None);
            for (i, l) in guard.iter_mut().enumerate() {
                if not_before[i].is_some_and(|t| now < t) {
                    continue;
                }
                // An exited `ssh` is the only thing that counts as dropped. A forward that is up
                // while nothing answers HTTP through it is a stopped monitor — reported, never
                // repaired, since re-opening would tear down a working tunnel over someone else's
                // process.
                if let Some(f) = &mut l.forward {
                    if !f.tunnel.is_up() {
                        dropped.push((i, l.name.clone(), f.spec.clone(), l.port));
                    }
                }
            }
        }
        // The dead forward and its old port stay in `Live` until `reopen` returns: they are what
        // `/api/fleet` reads the machine as down from, and the Mac app sends nothing to a machine
        // read down (see `health_json`). Without the forward the old port would be probed as this
        // machine's, and whatever answers there now would read as up.
        for (i, name, spec, had_port) in dropped {
            match Tunnel::reopen(&spec.host, &spec.ssh_options, spec.remote_port, had_port) {
                Ok(tunnel) => {
                    let port = tunnel.local_port();
                    if let Ok(mut guard) = live.lock() {
                        if let Some(l) = guard.get_mut(i) {
                            l.port = port;
                            l.forward = Some(Forward { tunnel, spec });
                        }
                    }
                    wait[i] = BACKOFF_MIN;
                    not_before[i] = None;
                    if port == had_port {
                        eprintln!("  {name:<20} forward re-opened → 127.0.0.1:{port}");
                    } else {
                        eprintln!(
                            "  {name:<20} forward re-opened → 127.0.0.1:{port} \
                             (port {had_port} was taken; /api/fleet names the new one)"
                        );
                    }
                }
                Err(e) => {
                    eprintln!(
                        "  {name:<20} re-open failed: {e:#} — trying again in {}s",
                        wait[i].as_secs()
                    );
                    not_before[i] = Some(Instant::now() + wait[i]);
                    wait[i] = backoff_after(wait[i]);
                }
            }
        }
    }
}

/// What `/` answers: the retirement notice, naming this build.
fn retired_page() -> String {
    RETIRED_PAGE.replace("{{VERSION}}", env!("CARGO_PKG_VERSION"))
}

/// The fleet's routes, by the request's path less its leading slash: the notice at `/`, the
/// machines at `/api/fleet`, and nothing else.
fn route(name: &str, page: &str, live: &Mutex<Vec<Live>>) -> HttpResponse {
    match name {
        "" | "index.html" => HttpResponse::html(page.to_owned()),
        // Health is probed HERE: the Mac app reaches each machine through its tunnel and asks this
        // process where each one is and whether it answers.
        "api/fleet" => HttpResponse::json(health_json(live)),
        _ => HttpResponse::not_found("the fleet serves /api/fleet"),
    }
}

// ---------------------------------------------------------------------------------------------
// discover / status / list / add / remove
// ---------------------------------------------------------------------------------------------

/// What to look at. Empty by default in every field that could name a machine.
#[derive(Default)]
struct Survey {
    /// Extra destinations to probe beyond the SSH config's own literal hosts.
    hosts: Vec<String>,
    /// Override the SSH config to read. `None` ⇒ the default location.
    ssh_config: Option<std::path::PathBuf>,
}

/// One monitor discovery found, as a config entry plus what it took to describe it.
struct Discovered {
    env: Env,
    port: u16,
    alive: Option<bool>,
}

/// Probe this machine and every candidate host, in parallel, and report every monitor found.
///
/// The candidate list is the user's own: literal `Host` entries from their SSH config, plus
/// anything passed with `--host`. This function invents no destination — with no SSH config and no
/// local monitor it returns nothing, which is the correct answer on such a machine.
fn survey(what: &Survey) -> Result<Vec<Discovered>> {
    let ssh_config = what
        .ssh_config
        .clone()
        .or_else(sshconf::default_path)
        .unwrap_or_default();
    let mut hosts = sshconf::candidates(&ssh_config);
    for h in &what.hosts {
        if !hosts.contains(h) {
            hosts.push(h.clone());
        }
    }
    eprintln!(
        "probing this machine and {} host(s) from {}",
        hosts.len(),
        ssh_config.display()
    );

    // One thread per host. They are all blocked on ssh, and doing them in series makes a
    // twenty-host config a two-minute wait.
    let mut out = Vec::new();
    // One machine reached through two `Host` aliases (`box` and `box.internal`, a direct route and
    // one through a jump host) is still ONE monitor, and offering it twice would list the same
    // machine twice in the Mac app. The first destination to report a monitor keeps it: this
    // machine is probed first, so a monitor here is never offered as a tunnel back to itself, and
    // remote aliases fall back to the order the user's own ssh config lists them in.
    let mut seen: HashMap<(String, String, u32), String> = HashMap::new();
    std::thread::scope(|scope| {
        let mut jobs = Vec::new();
        // `None` is this machine, and it is a candidate like any other — not assumed to have a
        // monitor, not assumed to be interesting.
        jobs.push((None, scope.spawn(|| probe::probe(None, &[], None, false))));
        for host in &hosts {
            let h = host.clone();
            jobs.push((
                Some(host.clone()),
                scope.spawn(move || probe::probe(Some(&h), &[], None, false)),
            ));
        }
        for (host, job) in jobs {
            let Ok(Ok(found)) = job.join() else { continue };
            let multiple = found.len() > 1;
            for f in found {
                let key = probe::machine_key(host.as_deref(), &f);
                let here = host.clone().unwrap_or_else(|| "this machine".into());
                if let Some(kept) = seen.get(&key) {
                    eprintln!(
                        "  {here} is the same monitor as {kept} (one machine, two names) — skipped"
                    );
                    continue;
                }
                seen.insert(key, here);
                out.push(Discovered {
                    env: Env {
                        name: probe::suggest_name(host.as_deref(), &f.root),
                        ssh: host.clone(),
                        ssh_options: Vec::new(),
                        // Recorded only when it is needed to tell two monitors on one machine
                        // apart. Pinning it otherwise would break the day the user moves it.
                        cache_root: multiple.then(|| f.root.clone()),
                        port: None,
                    },
                    port: f.port,
                    alive: f.alive,
                });
            }
        }
    });
    out.sort_by(|a, b| a.env.name.cmp(&b.env.name));
    Ok(out)
}

fn discover(args: &[String]) -> Result<()> {
    let mut what = Survey::default();
    let mut save = false;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--add" => save = true,
            "--host" => what
                .hosts
                .push(it.next().context("--host needs a destination")?.clone()),
            "--ssh-config" => {
                what.ssh_config = Some(
                    it.next()
                        .context("--ssh-config needs a path")?
                        .clone()
                        .into(),
                )
            }
            other => anyhow::bail!("discover: unknown flag {other:?}"),
        }
    }

    let found = survey(&what)?;
    if found.is_empty() {
        println!("no monitors found");
        println!(
            "  a monitor publishes its port when it binds; if one is running somewhere this did \
             not look, add it with `add NAME --ssh DEST` or `--cache-root PATH`"
        );
        return Ok(());
    }
    for d in &found {
        println!(
            "{:<22} {:<20} port {:<6} {}{}",
            d.env.name,
            location(&d.env),
            d.port,
            d.env.cache_root.as_deref().unwrap_or(""),
            match d.alive {
                Some(false) => "  (lock pid not signalable from there)",
                _ => "",
            }
        );
    }
    if !save {
        println!(
            "\n{} found — `discover --add` writes them to the config",
            found.len()
        );
        return Ok(());
    }
    let at = config::path()?;
    let mut fleet = config::load(&at)?;
    for d in found {
        let name = d.env.name.clone();
        if fleet.upsert(d.env) {
            println!("~ updated {name}");
        } else {
            println!("+ added {name}");
        }
    }
    config::save(&at, &fleet)?;
    println!("wrote {}", at.display());
    Ok(())
}

fn list() -> Result<()> {
    let at = config::path()?;
    let fleet = config::load(&at)?;
    if fleet.environments.is_empty() {
        println!("no environments in {}", at.display());
        println!("  `agent-monitor-fleet discover --add` looks through your own SSH config");
        return Ok(());
    }
    for e in &fleet.environments {
        println!(
            "{:<22} {:<20} {}{}",
            e.name,
            location(e),
            match e.port {
                Some(p) => format!("port {p} (pinned)  "),
                None => "port discovered  ".to_string(),
            },
            e.cache_root.as_deref().unwrap_or("")
        );
    }
    println!("\n{}", at.display());
    Ok(())
}

fn status() -> Result<()> {
    let at = config::path()?;
    let fleet = config::load(&at)?;
    anyhow::ensure!(
        !fleet.environments.is_empty(),
        "no environments in {} — try `discover --add`",
        at.display()
    );
    for e in &fleet.environments {
        match resolve_port(e) {
            Ok((port, root)) => println!(
                "{:<22} {:<20} port {:<6} {}",
                e.name,
                location(e),
                port,
                root.unwrap_or_default()
            ),
            Err(err) => println!("{:<22} {:<20} {err:#}", e.name, location(e)),
        }
    }
    Ok(())
}

fn add(args: &[String]) -> Result<()> {
    let mut it = args.iter();
    let name = it.next().context("add needs a NAME")?.clone();
    let mut env = Env {
        name: name.clone(),
        ..Default::default()
    };
    while let Some(a) = it.next() {
        match a.as_str() {
            "--ssh" => env.ssh = Some(it.next().context("--ssh needs a destination")?.clone()),
            "--ssh-option" => env
                .ssh_options
                .push(it.next().context("--ssh-option needs an argument")?.clone()),
            "--cache-root" => {
                env.cache_root = Some(it.next().context("--cache-root needs a path")?.clone())
            }
            "--port" => {
                env.port = Some(
                    it.next()
                        .and_then(|v| v.parse().ok())
                        .context("--port needs a number")?,
                )
            }
            other => anyhow::bail!("add: unknown flag {other:?}"),
        }
    }
    let at = config::path()?;
    let mut fleet = config::load(&at)?;
    let updated = fleet.upsert(env);
    config::save(&at, &fleet)?;
    println!(
        "{} {name} in {}",
        if updated { "updated" } else { "added" },
        at.display()
    );
    Ok(())
}

fn remove(args: &[String]) -> Result<()> {
    let name = args.first().context("remove needs a NAME")?;
    let at = config::path()?;
    let mut fleet = config::load(&at)?;
    anyhow::ensure!(fleet.remove(name), "no environment called {name:?}");
    config::save(&at, &fleet)?;
    println!("removed {name} from {}", at.display());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A pinned port is used as given, and never probed for — the escape hatch for a monitor whose
    /// lock this machine cannot read (another user's, a container's).
    #[test]
    fn a_pinned_port_is_taken_at_its_word() {
        let env = Env {
            name: "pinned".into(),
            ssh: Some("nowhere.invalid".into()),
            port: Some(45678),
            ..Default::default()
        };
        assert_eq!(resolve_port(&env).unwrap(), (45678, None));
    }

    /// With nothing running and nothing pinned, the failure names the remedy instead of picking a
    /// port. This is the test that would fail if a default like 2727 ever crept back in.
    #[test]
    fn an_absent_monitor_is_reported_not_guessed() {
        let root = std::env::temp_dir().join(format!("cmf-empty-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let env = Env {
            name: "here".into(),
            cache_root: Some(root.to_string_lossy().into_owned()),
            ..Default::default()
        };
        let e = resolve_port(&env).expect_err("no lock there");
        assert!(
            e.to_string().contains("no monitor lock under"),
            "must not fall back to a port: {e}"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// The page of tabs is retired (#s824): `/` says so, names where the machines are read now and
    /// the answer the Mac app reads, and carries no tab, frame or script of the old page.
    #[test]
    fn the_page_says_it_is_retired_and_where_the_machines_are_read() {
        let page = retired_page();
        assert!(!page.contains("{{"), "every placeholder is substituted");
        assert!(page.contains(env!("CARGO_PKG_VERSION")));
        assert!(page.contains("page of tabs is retired"));
        assert!(page.contains("Agent Monitor</b> Mac app"));
        assert!(page.contains("href=\"/api/fleet\""));
        for gone in ["<iframe", "<script", "ENVS"] {
            assert!(!page.contains(gone), "the retired page carries no {gone}");
        }
    }

    /// `/` (and `/index.html`, where a bookmark of the old page may point) answers the notice,
    /// `/api/fleet` the machines as JSON, and any other path 404.
    #[test]
    fn the_routes_are_the_notice_and_api_fleet_alone() {
        let page = retired_page();
        let live = Mutex::new(Vec::new());
        for name in ["", "index.html"] {
            let r = route(name, &page, &live);
            assert_eq!(r.code, "200 OK", "/{name}");
            assert!(r.content_type.starts_with("text/html"), "/{name}");
            assert_eq!(r.body, page.as_bytes(), "/{name} is the notice");
        }
        let r = route("api/fleet", &page, &live);
        assert_eq!(r.code, "200 OK");
        assert!(r.content_type.starts_with("application/json"));
        let json: serde_json::Value = serde_json::from_slice(&r.body).unwrap();
        assert_eq!(json["envs"], serde_json::json!([]));
        for name in ["fleet.html", "api/fleet/x", "h/0/"] {
            assert_eq!(route(name, &page, &live).code, "404 Not Found", "/{name}");
        }
    }

    /// Health is reported per environment, and a local entry with nothing behind it reads as down
    /// rather than as "no tunnel, therefore fine". The payload also carries the environment's
    /// current URL, which is what lets the Mac app follow a forward re-opened on another port.
    #[test]
    fn health_reports_a_dead_target_as_down() {
        let dead = tunnel::free_port().unwrap();
        let live = Mutex::new(vec![Live {
            name: "gone".into(),
            via: "this machine".into(),
            port: dead,
            forward: None,
        }]);
        let json: serde_json::Value = serde_json::from_str(&health_json(&live)).unwrap();
        let env = &json["envs"][0];
        assert_eq!(env["name"], "gone");
        assert_eq!(env["up"], false);
        assert_eq!(env["why"], "the monitor is not answering");
        assert_eq!(env["url"], format!("http://127.0.0.1:{dead}/"));
    }

    /// A loopback listener that answers every request with `status`, as a monitor does (`200 OK`
    /// unpaired, `401 Unauthorized` paired and asked with no token), until it is dropped.
    struct Answering {
        port: u16,
        stop: Arc<std::sync::atomic::AtomicBool>,
        thread: Option<std::thread::JoinHandle<()>>,
    }

    impl Answering {
        fn start(status: &'static str) -> Self {
            use std::io::{Read, Write};
            use std::sync::atomic::{AtomicBool, Ordering};
            let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
            let port = listener.local_addr().unwrap().port();
            listener.set_nonblocking(true).unwrap();
            let stop = Arc::new(AtomicBool::new(false));
            let stopping = Arc::clone(&stop);
            let thread = std::thread::spawn(move || {
                while !stopping.load(Ordering::Relaxed) {
                    let Ok((mut stream, _)) = listener.accept() else {
                        std::thread::sleep(Duration::from_millis(10));
                        continue;
                    };
                    // An accepted stream inherits the listener's non-blocking mode on macOS.
                    let _ = stream.set_nonblocking(false);
                    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                    let mut request = Vec::new();
                    let mut buffer = [0u8; 256];
                    while !request.ends_with(b"\r\n\r\n") {
                        match stream.read(&mut buffer) {
                            Ok(n) if n > 0 => request.extend_from_slice(&buffer[..n]),
                            _ => break,
                        }
                    }
                    let reply = format!("HTTP/1.1 {status}\r\nContent-Length: 0\r\n\r\n");
                    let _ = stream.write_all(reply.as_bytes());
                }
            });
            Self {
                port,
                stop,
                thread: Some(thread),
            }
        }
    }

    impl Drop for Answering {
        fn drop(&mut self) {
            self.stop.store(true, std::sync::atomic::Ordering::Relaxed);
            if let Some(thread) = self.thread.take() {
                let _ = thread.join();
            }
        }
    }

    /// #s820: the answer the Mac app reads, held as it reads it (see [`health_json`]). Four
    /// machines: this one answering, one with nothing behind it, one through a held forward to a
    /// paired monitor (a `401`, which is up: the app sends to paired machines), and one whose
    /// forward has dropped. At the dropped one's old local port something answers HTTP, as another
    /// process may once the port is free. It must still read as down at that old address, since a
    /// probe of the port would say up.
    #[test]
    fn the_fleet_answer_keeps_the_shape_the_mac_app_reads() {
        let here = Answering::start("200 OK");
        let near = Answering::start("401 Unauthorized");
        let taken = Answering::start("200 OK");
        let dead = tunnel::free_port().unwrap();
        let forward = |tunnel: Tunnel, host: &str| {
            Some(Forward {
                tunnel,
                spec: Reopen {
                    host: host.into(),
                    ssh_options: Vec::new(),
                    remote_port: 2727,
                },
            })
        };
        let mut dropped = Tunnel::stand_in(taken.port, 2727);
        dropped.drop_forward();
        let env = |name: &str, port: u16, forward: Option<Forward>| Live {
            name: name.into(),
            via: String::new(),
            port,
            forward,
        };
        let live = Mutex::new(vec![
            env("here", here.port, None),
            env("gone", dead, None),
            env(
                "near",
                near.port,
                forward(Tunnel::stand_in(near.port, 2727), "near"),
            ),
            env("far", taken.port, forward(dropped, "far")),
        ]);

        let json: serde_json::Value = serde_json::from_str(&health_json(&live)).unwrap();
        let envs = json["envs"].as_array().expect("`envs` is an array");
        let read: Vec<(String, String, bool)> = envs
            .iter()
            .map(|e| {
                (
                    e["name"].as_str().expect("`name` is a string").to_owned(),
                    e["url"].as_str().expect("`url` is a string").to_owned(),
                    e["up"]
                        .as_bool()
                        .expect("`up` is a JSON bool: the app reads anything else as down"),
                )
            })
            .collect();
        let at = |port: u16| format!("http://127.0.0.1:{port}/");
        assert_eq!(
            read,
            vec![
                ("here".to_owned(), at(here.port), true),
                ("gone".to_owned(), at(dead), false),
                ("near".to_owned(), at(near.port), true),
                ("far".to_owned(), at(taken.port), false),
            ],
            "each machine by name, at http://127.0.0.1:<port>/ exactly, in the fleet's order"
        );
        assert_eq!(
            envs[2]["code"], 401,
            "a paired monitor's challenge is an answer: up"
        );
        assert_eq!(
            envs[3]["why"], "the ssh tunnel dropped — re-opening it",
            "the dropped forward is down for its tunnel, whatever answers at its old port"
        );
    }

    /// #s150: a probe names the monitor's own port, which through a forward is the remote one the
    /// tunnel was opened to and on this machine is the port it connects to.
    #[test]
    fn a_probe_names_the_monitor_s_own_port() {
        let spec = Reopen {
            host: "far".into(),
            ssh_options: Vec::new(),
            remote_port: 2727,
        };
        assert_eq!(probe_authority(41234, Some(&spec)), 2727, "forwarded");
        assert_eq!(probe_authority(2727, None), 2727, "this machine");
        assert_eq!(
            probe_authority(41234, None),
            41234,
            "this machine, another port"
        );
    }

    /// A machine that is simply gone must not be hammered once a tick, and one that comes back must
    /// not wait a minute for the tick that notices. So the wait grows and stops growing.
    #[test]
    fn a_failing_host_is_asked_less_and_less_but_never_never() {
        assert!(BACKOFF_MIN < BACKOFF_MAX, "there is room to back off");
        assert!(
            WATCH_TICK <= BACKOFF_MIN,
            "the watch itself must not be the slowest part of noticing"
        );
        let mut wait = BACKOFF_MIN;
        for _ in 0..12 {
            let next = backoff_after(wait);
            assert!(next > wait || next == BACKOFF_MAX, "it grows until it caps");
            assert!(next <= BACKOFF_MAX, "and never past the ceiling");
            wait = next;
        }
        assert_eq!(
            wait, BACKOFF_MAX,
            "a host that stays gone settles at the cap"
        );
        assert_eq!(
            backoff_after(BACKOFF_MAX),
            BACKOFF_MAX,
            "the cap is a fixed point, not a step that overflows"
        );
    }
}
