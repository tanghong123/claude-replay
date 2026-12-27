//! Native controls use the established Monitor/Stores/Chrome harness and synthetic protocol data.
mod harness;
#[path = "harness/native.rs"]
mod native;
use harness::{
    base, chrome_tab, eval, finger_tap, phone, probe, serial, until, Kind, Monitor, Stores,
};
use std::{sync::atomic::Ordering, time::Duration};

/// A made-up queued message `height` px high, so the runtime panel covers that much more. It stands in a
/// queue box of its own: the app redraws its box whenever what it may control changes. On one CI run the row
/// was gone and the composer stood alone (#s1204), most likely because a snapshot came late. The redraw is
/// made here too, so a row the app can take away is gone before the case looks.
fn queue_row(tab: &headless_chrome::Tab, height: u32) {
    eval(
        tab,
        &format!("(() => {{ const q = document.createElement('section'); q.className = 'shared-queue'; const d = document.createElement('div'); d.style.height = '{height}px'; d.textContent = 'queued'; q.append(d); document.querySelector('.shared-runtime').append(q); document.getElementById('sharedQueue').innerHTML = ''; return true; }})()"),
    );
}

fn wait(tab: &headless_chrome::Tab, condition: &str) {
    until(
        tab,
        condition,
        condition,
        Duration::from_secs(15),
        "document.body.innerText.slice(-2400)",
    );
}
/// Click `selector` once it is there and enabled, both read in the evaluation that clicks it.
/// A disabled button ignores `click()` without a word, so a click sent while the page still holds
/// a control off did nothing and the case waited out its bound (#s1144): Stop hides as soon as the
/// turn's end arrives over the event stream, while the interrupt's own answer may still be on its
/// way, and until it lands every control painted from `canControl()` (Cancel on a queued message)
/// stays disabled.
fn click(tab: &headless_chrome::Tab, selector: &str) {
    wait(
        tab,
        &format!("(() => {{ const e = document.querySelector({selector:?}); if (!e || e.disabled) return false; e.click(); return true; }})()"),
    );
}
fn tap(tab: &headless_chrome::Tab, selector: &str) {
    wait(tab, &format!("(() => {{const e=document.querySelector({selector:?});if(!e || e.disabled)return false;const r=e.getBoundingClientRect();return r.width>0 && r.height>0 && r.left>=0 && r.top>=0 && r.right<=innerWidth && r.bottom<=innerHeight && e.contains(document.elementFromPoint(r.x+r.width/2,r.y+r.height/2));}})()"));
    let point = probe(tab, &format!("(() => {{const r=document.querySelector({selector:?}).getBoundingClientRect();return {{x:r.x+r.width/2,y:r.y+r.height/2}};}})()"));
    if selector == "#composeInput" {
        // The synthetic gesture API rejects this lower-field point on macOS
        // Chrome despite a successful viewport hit test. Dispatch the established
        // touch/down/up and delayed compatibility-click sequence instead.
        harness::finger_tap_late_click(
            tab,
            point["x"].as_f64().unwrap(),
            point["y"].as_f64().unwrap(),
            Duration::from_millis(20),
        );
    } else {
        finger_tap(
            tab,
            point["x"].as_f64().unwrap(),
            point["y"].as_f64().unwrap(),
        );
    }
}

/// Exercise the real controller/dialog against synthetic ownership and stop failures.
/// The protocol fixture stays external: these tests never launch or stop an actual Codex process.
fn shutdown_confirmation(tab: &headless_chrome::Tab, root: &std::path::Path) {
    eval(
        tab,
        r#"(() => {
      window.shutdownFetch = window.fetch; window.shutdownStops = 0; window.shutdownFailure = true; window.shutdownErrors = [];
      window.addEventListener('error', e=>window.shutdownErrors.push(e.message));
      window.addEventListener('unhandledrejection', e=>window.shutdownErrors.push(String(e.reason)));
      window.fetch = async (url, options) => {
        if (String(url) === '/api/codex/stop') {
          window.shutdownStops++;
          if (window.shutdownFailure) return new Response(JSON.stringify({ok:false,error:{code:'native_disconnect_failed',message:'Synthetic stop failure'}}),{status:503});
        }
        const response = await window.shutdownFetch(url, options);
        if (String(url) !== '/api/codex/status') return response;
        const status = await response.json();
        return new Response(JSON.stringify({...status,homeProvenance:'monitor-started',ownedServerPid:123,activeWork:true,activeTurns:[{threadId:'review-thread',threadName:'Synthetic review',turnId:'review-turn-7'}]}),{status:response.status});
      }; return true;
    })()"#,
    );
    for trigger in ["#nativeEnable", "#writeSwitch"] {
        if trigger == "#nativeEnable" {
            click(tab, "#codexNativeButton");
            wait(
                tab,
                "document.getElementById('codexNativeMenu').matches(':popover-open')",
            );
        }
        click(tab, trigger);
        wait(
            tab,
            "document.getElementById('nativeStopDialog')?.open === true",
        );
        assert_eq!(eval(tab, "document.activeElement.id"), "nativeStopCancel");
        assert_eq!(eval(tab, "document.getElementById('nativeStopDescription').innerText.includes('review-turn-7') && document.getElementById('nativeStopDescription').innerText.includes('Synthetic review')"), true);
        assert_eq!(eval(tab, "window.shutdownStops"), 0);
        assert_eq!(
            eval(
                tab,
                "document.getElementById('writeSwitch').getAttribute('aria-checked')"
            ),
            "true"
        );
        assert_eq!(
            eval(
                tab,
                "document.getElementById('codexNativeButton').dataset.nativeEnabled"
            ),
            "true"
        );
        assert_eq!(eval(tab, "(() => {const d=document.getElementById('nativeStopDialog'),r=d.getBoundingClientRect();return d.checkVisibility() && r.left>=0 && r.right<=innerWidth && r.top>=0 && r.bottom<=innerHeight && ['nativeStopCancel','nativeStopConfirm'].every(id=>{const e=document.getElementById(id),b=e.getBoundingClientRect();return b.height>=44 && e.contains(document.elementFromPoint(b.x+b.width/2,b.y+b.height/2));});})()"), true);
        if trigger == "#nativeEnable" {
            std::fs::write(
                root.join("native-stop-confirmation.png"),
                tab.capture_screenshot(
                    headless_chrome::protocol::cdp::Page::CaptureScreenshotFormatOption::Png,
                    None,
                    None,
                    true,
                )
                .unwrap(),
            )
            .unwrap();
            click(tab, "#nativeStopCancel");
        } else {
            tab.press_key("Escape").unwrap();
        }
        wait(tab, "!document.getElementById('nativeStopDialog') && !document.getElementById('codexNativeButton').disabled");
        assert_eq!(eval(tab, "window.shutdownStops"), 0);
        assert_eq!(
            eval(
                tab,
                "document.getElementById('writeSwitch').getAttribute('aria-checked')"
            ),
            "true"
        );
    }
    // The whole Write switch stays on when the confirmed request fails.
    click(tab, "#writeSwitch");
    wait(
        tab,
        "document.getElementById('nativeStopDialog')?.open === true",
    );
    click(tab, "#nativeStopConfirm");
    until(tab, "window.shutdownStops === 1 && !document.getElementById('codexNativeButton').disabled", "failed shutdown settles", Duration::from_secs(15),
        "JSON.stringify({errors:window.shutdownErrors,stops:window.shutdownStops,disabled:document.getElementById('codexNativeButton').disabled,enabled:document.getElementById('codexNativeButton').dataset.nativeEnabled,toast:document.getElementById('toast').innerText,dialog:document.getElementById('nativeStopDialog')?.open})");
    assert_eq!(
        eval(
            tab,
            "document.getElementById('writeSwitch').getAttribute('aria-checked')"
        ),
        "true"
    );
    assert_eq!(
        eval(
            tab,
            "document.getElementById('codexNativeButton').dataset.nativeEnabled"
        ),
        "true"
    );
    eval(tab, "window.shutdownFailure = false; true");
    for trigger in ["#nativeEnable", "#writeSwitch"] {
        if trigger == "#nativeEnable" {
            click(tab, "#codexNativeButton");
            wait(
                tab,
                "document.getElementById('codexNativeMenu').matches(':popover-open')",
            );
        }
        click(tab, trigger);
        wait(
            tab,
            "document.getElementById('nativeStopDialog')?.open === true",
        );
        click(tab, "#nativeStopConfirm");
        wait(
            tab,
            "document.getElementById('codexNativeButton').dataset.nativeEnabled === 'false'",
        );
        assert_eq!(
            eval(
                tab,
                "document.getElementById('writeSwitch').getAttribute('aria-checked')"
            ),
            if trigger == "#nativeEnable" {
                "true"
            } else {
                "false"
            }
        );
        if trigger == "#nativeEnable" {
            click(tab, "#codexNativeButton");
            wait(
                tab,
                "document.getElementById('nativeEnable')?.getAttribute('aria-checked') === 'false'",
            );
            click(tab, "#nativeEnable");
            wait(
                tab,
                "document.getElementById('codexNativeButton').dataset.nativeEnabled === 'true'",
            );
        }
    }
    assert_eq!(eval(tab, "window.shutdownStops"), 3);
    eval(tab, "window.fetch = window.shutdownFetch; true");
}
/// Each case names its own port (#s1074): six cases shared two, chosen in here.
fn run(mobile: bool, unix: bool, port: u16) {
    run_sized(mobile, unix, 390, 844, port);
}

fn run_sized(mobile: bool, unix: bool, width: u32, height: u32, port: u16) {
    let _serial = serial();
    let root = base(match (mobile, unix, width > height) {
        (false, false, _) => "native-desktop",
        (true, false, false) => "native-phone",
        (true, false, true) => "native-phone-landscape",
        (false, true, _) => "native-unix-desktop",
        (true, true, false) => "native-unix-phone",
        (true, true, true) => "native-unix-phone-landscape",
    });
    let stores = Stores::new(&root);
    let project = root.join("project");
    std::fs::create_dir_all(&project).unwrap();
    stores.claude_session(
        "ordinary-claude",
        &(harness::user("Ordinary reader fixture", 0)
            + &harness::assistant("Claude remains ordinary", 1)),
    );
    let history = [
        serde_json::json!({"type":"session_meta","payload":{"id":"native-owned","cwd":project,"originator":"codex_cli_rs"}}),
        serde_json::json!({"timestamp":"2026-10-19T04:00:00Z","type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"Review the workspace changes."}]}}),
        serde_json::json!({"timestamp":"2026-10-19T04:00:01Z","type":"response_item","payload":{"type":"message","role":"assistant","content":[{"type":"output_text","text":"The existing session history remains readable while another Codex instance owns the conversation."}]}}),
    ].iter().map(|value| value.to_string() + "\n").collect::<String>();
    let rollout = stores.codex_session("native-owned", &history);
    let native = native::NativeServer::start_transport(
        &project,
        &root.join(format!("state-{port}")),
        &rollout,
        unix,
    );
    // Unix sharing is explicitly selected; default endpoint selection has a separate configuration probe.
    let expected_endpoint = if unix {
        let socket = stores
            .root
            .join("codex/app-server-control/app-server-control.sock");
        std::fs::create_dir_all(socket.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(native.endpoint.strip_prefix("unix://").unwrap(), &socket)
            .unwrap();
        format!("unix://{}", socket.display())
    } else {
        native.endpoint.clone()
    };
    let args = vec![
        "--codex-server-url",
        expected_endpoint.as_str(),
        "--codex-allowed-root",
        project.to_str().unwrap(),
    ];
    let monitor = Monitor::spawn_with_args(
        Kind::V1,
        port,
        &root,
        Some(&stores),
        true,
        &[
            ("HOME", root.to_str().unwrap()),
            (
                "CODEX_NATIVE_BINARY",
                "/nonexistent/native-fixture-must-not-launch-codex",
            ),
        ],
        &args,
    );
    let (browser, tab) = chrome_tab();
    if mobile {
        phone(&tab, width, height);
        harness::safe_area(
            &tab,
            if width > height {
                harness::SIDEWAYS_INSETS
            } else {
                harness::PORTRAIT_INSETS
            },
        );
    }
    monitor.pair(&tab);
    monitor.open(&tab, "/?ui=app");
    // This fixture is historical and idle; choose Everything instead of racing
    // the default recent/blocked filter while the first scan settles.
    wait(&tab, "!!document.getElementById('codexNativeButton')");
    click(&tab, "#filterBtn");
    click(&tab, "[data-filter-reset]");
    click(&tab, "#filterBtn");
    wait(
        &tab,
        "!!document.querySelector('[data-session=ordinary-claude]')",
    );
    assert_eq!(
        eval(&tab, "document.body.hasAttribute('data-codex-native')"),
        false
    );
    assert_eq!(eval(&tab, "!!document.querySelector('link[href$=\"/monitor.css\"]') || !!document.getElementById('sharedModelPicker')"), false);
    assert_eq!(eval(&tab, "performance.getEntriesByType('resource').some(e => /native-mode.js|monitor-controls.js|api\\/codex/.test(e.name))"), false);
    assert!(native.calls.lock().unwrap().is_empty());
    assert!(!monitor.state.join("codex-gateway.sqlite3").exists());
    click(&tab, "#writeSwitch");
    wait(
        &tab,
        "!document.getElementById('codexNativeButton').hidden && document.getElementById('writeBtn').contains(document.getElementById('codexNativeButton'))",
    );
    assert!(
        native.calls.lock().unwrap().is_empty(),
        "ordinary Write does not open native RPC"
    );
    click(&tab, "#codexNativeButton");
    wait(
        &tab,
        "document.getElementById('nativeEnable')?.getAttribute('aria-checked') === 'false'",
    );
    assert_eq!(
        eval(&tab, "!!document.getElementById('codexNativeStyles')"),
        false
    );
    assert!(native.calls.lock().unwrap().is_empty());
    assert_eq!(
        eval(
            &tab,
            "document.getElementById('nativeServerStatus').dataset.state"
        ),
        "running"
    );
    assert_eq!(eval(&tab, "document.getElementById('nativeServerStatus').innerText.includes('Using an existing server.') && document.getElementById('nativeServerStatus').innerText.includes('Native mode is off.')"), true);
    eval(
        &tab,
        r#"(() => {
      window.nativeIndexResponses = []; window.nativeIndexErrors = [];
      const originalWarn = console.warn; console.warn = (...args) => { window.nativeIndexErrors.push(args.map(a=>a?.stack || String(a)).join(' ')); originalWarn(...args); };
      const originalFetch = window.fetch; window.nativeTestFetch = async (...args) => {
        const response = await originalFetch(...args);
        if (String(args[0]) === '/api/sessions') window.nativeIndexResponses.push({status:response.status,body:await response.clone().text()});
        return response;
      }; window.heldNativeScans = []; window.holdNativeScans = false; window.heldNativeSends = []; window.holdNativeSends = false;
      window.initialNativeMenu = document.getElementById('codexNativeMenu'); window.nativeMenuCloses = 0;
      window.initialNativeMenu.addEventListener('beforetoggle', e => { if (e.newState === 'closed') window.nativeMenuCloses++; });
      window.fetch = (url, options) => window.holdNativeScans && String(url).startsWith('/api/codex/threads')
        ? new Promise((resolve, reject) => window.heldNativeScans.push({resolve,reject,url,options}))
        : window.holdNativeSends && String(url).endsWith("/api/codex/send")
        ? new Promise((resolve,reject) => window.heldNativeSends.push({resolve,reject,url,options}))
        : window.nativeTestFetch(url, options);
      return true;
    })()"#,
    );
    click(&tab, "#nativeEnable");
    wait(
        &tab,
        "document.getElementById('codexNativeButton')?.dataset.nativeEnabled === 'true'",
    );
    wait(&tab, "document.getElementById('codexNativeMenu').matches(':popover-open') && document.getElementById('nativeEnable').getAttribute('aria-checked') === 'true' && !document.getElementById('nativeEnable').disabled && document.getElementById('nativeServerStatus').dataset.state === 'running'");
    assert_eq!(eval(&tab, "document.getElementById('codexNativeMenu') === window.initialNativeMenu && window.nativeMenuCloses === 0"), true, "First activation retains the same open menu without a close/reopen flash");
    std::fs::write(
        root.join("native-enabled-menu.png"),
        tab.capture_screenshot(
            headless_chrome::protocol::cdp::Page::CaptureScreenshotFormatOption::Png,
            None,
            None,
            true,
        )
        .unwrap(),
    )
    .unwrap();
    wait(
        &tab,
        "!!document.querySelector('[data-session=rollout-native-owned]')",
    );
    tab.press_key("Escape").unwrap();
    wait(
        &tab,
        "!document.getElementById('codexNativeMenu').matches(':popover-open')",
    );
    click(&tab, "[data-session=rollout-native-owned]");
    assert_eq!(
        eval(
            &tab,
            "document.getElementById('codexNativeMenu').matches(':popover-open')"
        ),
        false,
        "The user can dismiss the enabled menu with Escape"
    );
    wait(&tab, "document.body.dataset.sharedCodex === 'true' && document.getElementById('sharedModelPicker')?.disabled === false");
    assert_eq!(
        eval(
            &tab,
            "document.querySelector('meta[name=viewport]').content.includes('maximum-scale')"
        ),
        false
    );
    if mobile {
        // #s577: native mode keeps the ordinary controls' attributes from when it started, and the
        // ordinary box greys its compose button for a session it cannot write to. In native mode's
        // view that state is not the dock's: its ✎ is never greyed from it.
        eval(
            &tab,
            "(()=>{const f=document.getElementById('composeFab'); window.fabClass=f.className; window.fabDisabled=f.getAttribute('aria-disabled'); f.classList.add('show','disabled'); f.setAttribute('aria-disabled','true'); return true;})()",
        );
        wait(
            &tab,
            "!document.getElementById('dockCompose').hidden && !document.getElementById('dockCompose').classList.contains('blocked') && document.getElementById('dockCompose').getAttribute('aria-disabled') !== 'true'",
        );
        eval(
            &tab,
            "(()=>{const f=document.getElementById('composeFab'); f.className=window.fabClass; if (window.fabDisabled == null) f.removeAttribute('aria-disabled'); else f.setAttribute('aria-disabled', window.fabDisabled); return true;})()",
        );
        phone_native_controls(&tab, &root);
    }
    click(&tab, "#sharedModelPicker");
    wait(
        &tab,
        "document.getElementById('sharedSettingsDialog')?.matches(':popover-open')",
    );
    eval(
        &tab,
        "document.querySelectorAll(':popover-open').forEach(p=>p.hidePopover()); true",
    );
    // Switching to an occupied session offers a bounded read retry, never an automatic action.
    eval(
        &tab,
        r#"(() => {
        const input = document.getElementById('composeInput'); input.value = 'Keep this unsent draft'; input.dispatchEvent(new Event('input'));
        const bytes = Uint8Array.from(atob('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+jBz8AAAAASUVORK5CYII='), c=>c.charCodeAt(0));
        const files = new DataTransfer(); files.items.add(new File([bytes], 'draft.png', {type:'image/png'}));
        const picker = document.getElementById('sharedImageInput'); picker.files = files.files; picker.dispatchEvent(new Event('change')); return true;
    })()"#,
    );
    wait(
        &tab,
        "document.querySelectorAll('#sharedImages .shared-image img').length === 1",
    );
    native.occupied.store(true, Ordering::SeqCst);
    click(&tab, "[data-session=ordinary-claude]");
    wait(&tab, "!document.body.hasAttribute('data-shared-codex')");
    click(&tab, "[data-session=rollout-native-owned]");
    wait(
        &tab,
        "document.getElementById('sharedSessionConflict')?.hidden === false",
    );
    wait(&tab, "document.getElementById('transcript').innerText.includes('The existing session history remains readable')");
    assert_eq!(eval(&tab, "document.getElementById('sharedError').hidden && document.getElementById('sharedControlStatus').hidden"), true);
    assert_eq!(
        eval(
            &tab,
            "getComputedStyle(document.querySelector('#composer .compose-foot')).display"
        ),
        "none"
    );
    assert_eq!(
        eval(&tab, "document.getElementById('composeInput').value"),
        "Keep this unsent draft"
    );
    assert_eq!(
        eval(
            &tab,
            "document.getElementById('sharedModelPicker').disabled"
        ),
        true
    );
    assert_eq!(
        eval(
            &tab,
            "document.getElementById('composer').innerText.includes('thread/resume')"
        ),
        false
    );
    let geometry = probe(&tab, "(() => {const r=document.getElementById('composer').getBoundingClientRect();return {left:r.left,right:r.right,bottom:r.bottom,width:innerWidth,height:innerHeight};})()");
    assert!(
        geometry["left"].as_f64().unwrap() >= 0.0
            && geometry["right"].as_f64().unwrap() <= geometry["width"].as_f64().unwrap()
            && geometry["bottom"].as_f64().unwrap() <= geometry["height"].as_f64().unwrap(),
        "{geometry}"
    );
    std::fs::write(
        root.join("native-conflict.png"),
        tab.capture_screenshot(
            headless_chrome::protocol::cdp::Page::CaptureScreenshotFormatOption::Png,
            None,
            None,
            true,
        )
        .unwrap(),
    )
    .unwrap();
    let before = native.calls.lock().unwrap().len();
    click(&tab, "#sharedConflictRetry");
    wait(&tab, "document.getElementById('sharedConflictRetry')?.disabled === false && !document.getElementById('sharedSessionConflict').hidden");
    let retry_calls = native.calls.lock().unwrap()[before..].to_vec();
    assert!(
        retry_calls.iter().any(|method| method == "thread/resume"),
        "retry must check ownership: {retry_calls:?}"
    );
    assert!(
        retry_calls.iter().all(|method| matches!(
            method.as_str(),
            "thread/read"
                | "thread/resume"
                | "thread/list"
                | "thread/queue/list"
                | "model/list"
                | "project/list"
        )),
        "retry and background polling must not mutate work: {retry_calls:?}"
    );
    click(&tab, "#sharedConflictHelp");
    wait(
        &tab,
        "document.getElementById('sharedConnectionHelp')?.open === true",
    );
    assert_eq!(
        eval(
            &tab,
            "document.querySelector('.shared-connection-steps').children.length"
        ),
        3
    );
    assert_eq!(
        eval(
            &tab,
            "document.querySelector('.shared-connection-technical').open"
        ),
        false
    );
    std::fs::write(
        root.join("native-conflict-help.png"),
        tab.capture_screenshot(
            headless_chrome::protocol::cdp::Page::CaptureScreenshotFormatOption::Png,
            None,
            None,
            true,
        )
        .unwrap(),
    )
    .unwrap();
    if unix {
        click(&tab, ".shared-connection-sharing summary");
        let prompt = eval(
            &tab,
            "document.querySelector('.shared-connection-prompt').value",
        )
        .as_str()
        .unwrap()
        .to_owned();
        assert!(prompt.contains(&expected_endpoint));
        assert!(prompt.contains(stores.root.join("codex").to_str().unwrap()));
        assert!(!prompt.contains("Bearer") && !prompt.contains("tokenFile"));
        assert!(prompt.contains("one-line terminal command"));
        assert!(prompt.contains("Do not execute it or quit/stop any App or server from this chat"));
        let token_file = root
            .join(format!("state-{port}"))
            .join("codex-server.token");
        // The premise: the folder is the monitor's own state, where a token would be written.
        assert!(
            token_file.parent().is_some_and(std::path::Path::is_dir),
            "the monitor keeps its state in {}",
            token_file.display()
        );
        assert!(!token_file.exists());
        eval(&tab, "Object.defineProperty(navigator,'clipboard',{configurable:true,value:{writeText:async text=>{window.copiedSetupPrompt=text}}});true");
        click(&tab, "#sharedCopySetup");
        wait(
            &tab,
            "document.querySelector('.shared-copy-status').textContent === 'Copied'",
        );
        assert_eq!(eval(&tab, "window.copiedSetupPrompt"), prompt);
        eval(
            &tab,
            "document.querySelector('.shared-connection-sharing').scrollIntoView({block:'start'});true",
        );
        std::fs::write(
            root.join("native-setup.png"),
            tab.capture_screenshot(
                headless_chrome::protocol::cdp::Page::CaptureScreenshotFormatOption::Png,
                None,
                None,
                true,
            )
            .unwrap(),
        )
        .unwrap();
        eval(&tab, "Object.defineProperty(navigator,'clipboard',{configurable:true,value:{writeText:async()=>{throw new Error('HTTP clipboard unavailable')}}});true");
        click(&tab, "#sharedCopySetup");
        wait(&tab, "document.querySelector('.shared-copy-status').textContent === 'Select and copy the prompt above.'");
        assert_eq!(eval(&tab, "(() => {const p=document.querySelector('.shared-connection-prompt');return p.selectionEnd-p.selectionStart===p.value.length;})()"), true);
    } else {
        assert_eq!(
            eval(
                &tab,
                "document.querySelector('.shared-connection-sharing').hidden"
            ),
            true
        );
        assert_eq!(
            eval(
                &tab,
                "document.querySelector('.shared-connection-prompt').value"
            ),
            ""
        );
        assert_eq!(
            eval(
                &tab,
                "document.getElementById('sharedConnectionHelp').innerText.includes('Token file')"
            ),
            false
        );
    }
    native.occupied.store(false, Ordering::SeqCst);
    click(&tab, "#sharedConnectionRetry");
    wait(&tab, "document.getElementById('sharedSessionConflict').hidden && !document.getElementById('sharedModelPicker').disabled");
    assert_eq!(
        eval(&tab, "document.getElementById('composeInput').value"),
        "Keep this unsent draft"
    );
    assert_eq!(
        eval(
            &tab,
            "document.querySelectorAll('#sharedImages .shared-image img').length"
        ),
        1
    );
    assert!(
        !native.calls.lock().unwrap().iter().any(|method| matches!(
            method.as_str(),
            "turn/start" | "turn/steer" | "turn/interrupt" | "thread/start"
        )),
        "recovery does not send, interrupt, or replace the session"
    );
    if mobile {
        phone_approval_controls(&tab, &native, &root);
    } else {
        cards_wrap(&tab, "on a desktop");
        // The same rule there: a window of 700px gives a card no more room than a phone does (#s1318).
        cards_held(&tab, &[(1280, 700, 66, 6)], harness::mouse_window);
        harness::clear_metrics(&tab);
    }
    if mobile {
        let geometry = probe(&tab, "(() => {const r=document.getElementById('composer').getBoundingClientRect(); return {left:r.left,right:r.right,width:innerWidth};})()");
        assert!(
            geometry["left"].as_f64().unwrap() >= -1.0
                && geometry["right"].as_f64().unwrap() <= geometry["width"].as_f64().unwrap() + 1.0,
            "{geometry}"
        );
    }
    assert_eq!(
        eval(
            &tab,
            "getComputedStyle(document.querySelector('#composer>.compose-note')).display"
        ),
        "none"
    );
    assert_eq!(
        eval(&tab, "document.getElementById('sharedNewSession') === null"),
        true
    );
    wait(
        &tab,
        "!!document.querySelector('[data-native-add-project]')",
    );
    click(&tab, "[data-native-add-project]");
    wait(&tab, "!!document.getElementById('sharedProjectName')");
    eval(&tab, "(() => {document.getElementById('sharedProjectName').value='New empty project';document.getElementById('sharedProjectDirectory').value=document.querySelector('[data-native-cwd]').dataset.nativeCwd;return true;})()");
    click(&tab, "#sharedAddProject");
    wait(&tab, "!document.getElementById('sharedNewDialog').open && !!document.querySelector('[data-native-project=added-project]')");
    assert_eq!(eval(&tab, "getComputedStyle(document.querySelector('[data-native-project=added-project]')).backgroundColor"), "rgba(0, 0, 0, 0)");
    let action_geometry = probe(&tab, "(() => {const r=document.querySelector('[data-native-project=added-project]').getBoundingClientRect();return {width:r.width,height:r.height};})()");
    if mobile {
        assert!(
            action_geometry["width"].as_f64().unwrap() >= 44.0
                && action_geometry["height"].as_f64().unwrap() >= 44.0,
            "{action_geometry}"
        );
    }
    click(&tab, "[data-native-project=added-project]");
    wait(
        &tab,
        "document.getElementById('sharedNewDialog')?.open === true",
    );
    assert_eq!(eval(&tab, "document.querySelectorAll('#sharedNewModel,#sharedNewTier,[name=sharedNewEffort]').length"), 0);
    assert_eq!(
        eval(
            &tab,
            "document.getElementById('sharedNewProject').textContent.includes('New empty project')"
        ),
        true
    );
    assert_eq!(eval(&tab, "!!document.getElementById('sharedNewProject') && !!document.getElementById('sharedNewCwd')"), true);
    let dialog_geometry = probe(&tab, "(() => {const r=document.getElementById('sharedNewDialog').getBoundingClientRect();return {left:r.left,right:r.right,width:innerWidth};})()");
    assert!(
        dialog_geometry["left"].as_f64().unwrap() >= 0.0
            && dialog_geometry["right"].as_f64().unwrap()
                <= dialog_geometry["width"].as_f64().unwrap()
    );
    let shot = tab
        .capture_screenshot(
            headless_chrome::protocol::cdp::Page::CaptureScreenshotFormatOption::Png,
            None,
            None,
            true,
        )
        .unwrap();
    std::fs::write(root.join("native-create.png"), shot).unwrap();
    // Hold the history scan independently of creation; successful creation must open
    // its own empty session immediately, not wait for every native history page.
    eval(
        &tab,
        r#"(() => {
      window.heldNativeScans = []; window.holdNativeScans = true;
      window.nativeUiErrors = []; window.nativeUiStarted = performance.now();
      new MutationObserver(() => {
        const error = document.body.innerText.match(/Cannot read this session|The monitor will retry|Session scan failed/);
        if (error) window.nativeUiErrors.push({message:error[0], afterMs:performance.now()-window.nativeUiStarted});
      }).observe(document.body, {childList:true,subtree:true,characterData:true});
      return true;
    })()"#,
    );
    click(&tab, "#sharedCreateSession");
    wait(&tab, "document.getElementById('sharedNewDialog')?.open === false && document.getElementById('sharedModelPicker')?.disabled === false");
    assert_eq!(
        eval(&tab, "new URL(location.href).searchParams.get('session')"),
        "rollout-native-created"
    );
    wait(
        &tab,
        "document.getElementById('transcript').innerText.includes('Start this session')",
    );
    // The session opened above while the index read it triggers is still to come: creation
    // calls refreshIndex after opening it, which reads /api/sessions (not held) before it asks
    // for the threads (held). So wait for that read to be held, then check the created session
    // is still the one open, with its read unanswered (#s227: on a loaded machine
    // /api/sessions was still out when the case asserted at once, and found no read held).
    wait(&tab, "window.heldNativeScans.length > 0");
    assert_eq!(
        eval(
            &tab,
            "new URL(location.href).searchParams.get('session') === 'rollout-native-created' && document.getElementById('transcript').innerText.includes('Start this session') && window.heldNativeScans.length > 0"
        ),
        true,
        "Creation finished while its index read was held"
    );
    // This barrier tests creation independence. Release it before screenshot/send
    // work so an unrelated held scan cannot time out on a slower browser host.
    eval(&tab, "(() => {window.holdNativeScans=false; for(const r of window.heldNativeScans) window.nativeTestFetch(r.url,r.options).then(r.resolve,r.reject);return true;})()");
    // Send through the real HTTP gateway to a synthetic native server, never an LLM.
    eval(&tab, "(() => {const i=document.getElementById('composeInput');i.value='Synthetic first message';i.dispatchEvent(new Event('input',{bubbles:true}));return true;})()");
    eval(&tab, "(() => {window.holdNativeSends=true;document.getElementById('sendBtn').addEventListener('click',()=>{window.previewClickAt=performance.now();},{once:true,capture:true});new MutationObserver(()=>{if(window.previewDelayMs==null && document.querySelector('[data-outgoing-state=sending]')) window.previewDelayMs=performance.now()-window.previewClickAt;}).observe(document.getElementById('sharedOutgoing'),{childList:true,subtree:true});return true;})()");
    if mobile {
        tap(&tab, "#composeInput");
    }
    click(&tab, "#sendBtn");
    wait(&tab, "window.heldNativeSends.length === 1 && document.getElementById('sharedOutgoing').innerText.includes('Synthetic first message') && document.querySelector('[data-outgoing-state=sending]') !== null");
    wait(
        &tab,
        "document.querySelector('[data-outgoing-state=sending]')?.checkVisibility() === true",
    );
    let outgoing_geometry = probe(&tab, "(() => {const n=document.querySelector('[data-outgoing-state=sending]'),r=n.getBoundingClientRect(),c=document.getElementById('composer').getBoundingClientRect();return {left:r.left,right:r.right,top:r.top,bottom:r.bottom,width:innerWidth,composerTop:c.top,hit:n.contains(document.elementFromPoint(r.left+r.width/2,r.top+r.height/2))};})()");
    assert!(
        outgoing_geometry["left"].as_f64().unwrap() >= 0.0
            && outgoing_geometry["right"].as_f64().unwrap()
                <= outgoing_geometry["width"].as_f64().unwrap()
            && outgoing_geometry["top"].as_f64().unwrap() >= 0.0
            && outgoing_geometry["bottom"].as_f64().unwrap()
                <= outgoing_geometry["composerTop"].as_f64().unwrap()
            && outgoing_geometry["hit"] == true,
        "{outgoing_geometry}"
    );
    let preview_delay = eval(&tab, "window.previewDelayMs");
    assert!(preview_delay.as_f64().unwrap() < 250.0, "{preview_delay}");
    println!("NATIVE_OUTGOING_PREVIEW_MS {preview_delay} mobile={mobile} unix={unix}");
    std::fs::write(
        root.join("native-outgoing.png"),
        tab.capture_screenshot(
            headless_chrome::protocol::cdp::Page::CaptureScreenshotFormatOption::Png,
            None,
            None,
            true,
        )
        .unwrap(),
    )
    .unwrap();
    eval(&tab, "(() => {window.holdNativeSends=false;for(const r of window.heldNativeSends) window.nativeTestFetch(r.url,r.options).then(r.resolve,r.reject);return true;})()");
    wait(
        &tab,
        "document.getElementById('transcript').innerText.includes('Loading session history…')",
    );
    wait(&tab, "document.getElementById('sharedOutgoing').innerText.includes('Synthetic first message') && document.getElementById('sharedOutgoing').innerText.includes('Sent')");
    if mobile && width > height {
        wait(&tab, "document.getElementById('composer').dataset.sharedCollapsed==='true' && document.getElementById('composeInput').value===''");
    }
    assert_eq!(
        eval(&tab, "window.nativeUiErrors.length"),
        0,
        "{:?}",
        probe(&tab, "({ui:window.nativeUiErrors,index:window.nativeIndexErrors,responses:window.nativeIndexResponses.slice(-2)})")
    );
    let new_history = history
        .replace("native-owned", "native-created")
        .replace("Review the workspace changes.", "Synthetic first message");
    stores.codex_session("native-created", &new_history);
    wait(
        &tab,
        "document.getElementById('transcript').innerText.includes('Synthetic first message') && document.getElementById('sharedOutgoing').children.length === 0",
    );
    assert_eq!(eval(&tab, "window.nativeUiErrors.length"), 0);
    assert!(native
        .calls
        .lock()
        .unwrap()
        .iter()
        .any(|method| method == "thread/start"));
    click(&tab, "#sharedModelPicker");
    wait(
        &tab,
        "document.getElementById('sharedSettingsDialog')?.matches(':popover-open') === true",
    );
    assert_eq!(eval(&tab, "!!document.getElementById('sharedModel') && !!document.getElementById('sharedEffortRange') && !!document.getElementById('sharedPickerFast')"), true);
    eval(
        &tab,
        "document.getElementById('sharedSettingsDialog').hidePopover(); true",
    );
    let shot = tab
        .capture_screenshot(
            headless_chrome::protocol::cdp::Page::CaptureScreenshotFormatOption::Png,
            None,
            None,
            true,
        )
        .unwrap();
    std::fs::write(root.join("native-active.png"), shot).unwrap();
    println!("NATIVE_REVIEW_EVIDENCE {}", root.display());
    native.active.store(true, Ordering::SeqCst);
    if mobile && width > height {
        click(&tab, "[data-session=rollout-native-owned]");
        wait(&tab, "!document.getElementById('sharedInterrupt').hidden && !document.getElementById('sharedInterrupt').disabled");
        eval(&tab, "(()=>{const i=document.getElementById('composeInput');i.value='Synthetic landscape queue';i.dispatchEvent(new Event('input'));return true;})()");
        tap(&tab, "#composeInput");
        click(&tab, "#sendBtn");
        wait(&tab, "document.getElementById('sharedQueue').innerText.includes('Synthetic landscape queue')");
        eval(
            &tab,
            "document.getElementById('jumpToBottom').classList.add('show');true",
        );
        wait(&tab, "(()=>{const j=document.getElementById('jumpToBottom'),r=j.getBoundingClientRect();return r.height>0 && j.contains(document.elementFromPoint(r.left+r.width/2,r.top+r.height/2));})()");
        std::fs::write(
            root.join("native-queued-jump.png"),
            tab.capture_screenshot(
                headless_chrome::protocol::cdp::Page::CaptureScreenshotFormatOption::Png,
                None,
                None,
                true,
            )
            .unwrap(),
        )
        .unwrap();
        click(&tab, "[data-queue-action=cancel]");
        wait(
            &tab,
            "document.getElementById('sharedQueue').children.length===0",
        );
        click(&tab, "[data-session=rollout-native-created]");
        wait(
            &tab,
            "document.getElementById('sharedModelPicker').disabled===false",
        );
    }
    click(&tab, "#codexNativeButton");
    wait(
        &tab,
        "document.getElementById('nativeEnable')?.getAttribute('aria-checked') === 'true'",
    );
    assert_eq!(eval(&tab, "document.getElementById('nativeServerStatus').innerText.includes('Monitor is connected.') && document.getElementById('nativeServerStatus').innerText.includes('externally managed server')"), true);
    let menu_geometry = probe(&tab, "(() => {const r=document.getElementById('codexNativeMenu').getBoundingClientRect();return {left:r.left,right:r.right,bottom:r.bottom,width:innerWidth,height:innerHeight};})()");
    assert!(
        menu_geometry["left"].as_f64().unwrap() >= 0.0
            && menu_geometry["right"].as_f64().unwrap() <= menu_geometry["width"].as_f64().unwrap()
            && menu_geometry["bottom"].as_f64().unwrap()
                <= menu_geometry["height"].as_f64().unwrap()
    );
    std::fs::write(
        root.join("native-server-status.png"),
        tab.capture_screenshot(
            headless_chrome::protocol::cdp::Page::CaptureScreenshotFormatOption::Png,
            None,
            None,
            true,
        )
        .unwrap(),
    )
    .unwrap();
    eval(
        &tab,
        "(() => { window.heldNativeScans=[]; window.holdNativeScans=true; return true; })()",
    );
    wait(&tab, "window.heldNativeScans.length > 0");
    eval(&tab, "(() => {window.externalCloseFetch=window.fetch;window.fetch=async(url,options)=>{const response=await window.externalCloseFetch(url,options);if(String(url)!=='/api/codex/status')return response;const status=await response.json();return new Response(JSON.stringify({...status,activeWork:true,activeTurns:[{threadId:'native-created',threadName:'Synthetic external work',turnId:'external-turn-9'}]}),{status:response.status});};return true;})()");
    click(&tab, "#nativeEnable");
    wait(
        &tab,
        "document.getElementById('nativeStopDialog')?.open === true",
    );
    assert_eq!(eval(&tab, "document.getElementById('nativeStopDescription').innerText.includes('external-turn-9') && document.getElementById('nativeStopDescription').innerText.includes('external server and its turns keep running')"), true);
    std::fs::write(
        root.join("native-external-confirmation.png"),
        tab.capture_screenshot(
            headless_chrome::protocol::cdp::Page::CaptureScreenshotFormatOption::Png,
            None,
            None,
            true,
        )
        .unwrap(),
    )
    .unwrap();
    click(&tab, "#nativeStopCancel");
    wait(&tab, "!document.getElementById('nativeStopDialog') && !document.getElementById('codexNativeButton').disabled");
    assert_eq!(
        eval(
            &tab,
            "document.getElementById('codexNativeButton').dataset.nativeEnabled"
        ),
        "true"
    );
    click(&tab, "#codexNativeButton");
    click(&tab, "#nativeEnable");
    wait(
        &tab,
        "document.getElementById('nativeStopDialog')?.open === true",
    );
    click(&tab, "#nativeStopConfirm");
    wait(&tab, "document.getElementById('codexNativeButton')?.dataset.nativeEnabled === 'false' && !document.body.hasAttribute('data-shared-codex')");
    eval(&tab, "window.fetch=window.externalCloseFetch;true");
    eval(&tab, "(() => {window.holdNativeScans=false;for(const r of window.heldNativeScans) r.reject(new Error('Stopped native scan'));return true;})()");
    wait(
        &tab,
        "!!document.querySelector('[data-session=ordinary-claude]')",
    );
    assert_eq!(eval(&tab, "window.nativeUiErrors.length"), 0);
    assert_eq!(
        eval(&tab, "!!document.getElementById('codexNativeStyles')"),
        false
    );
    assert_eq!(eval(&tab, "(async()=>{const s=await (await fetch('/api/codex/status')).json();return s.runtime==='available' && s.serverListening;})()"), true, "disconnect preserves shared server");
    assert!(
        native
            .calls
            .lock()
            .unwrap()
            .iter()
            .any(|method| method == "thread/unsubscribe"),
        "Mode off releases the Monitor subscription even with active native work"
    );
    click(&tab, "[data-session=ordinary-claude]");
    assert_eq!(
        eval(&tab, "document.body.hasAttribute('data-shared-codex')"),
        false
    );
    click(&tab, "#codexNativeButton");
    wait(
        &tab,
        "document.getElementById('nativeServerStatus')?.innerText.includes('Native mode is off.')",
    );
    assert_eq!(
        eval(
            &tab,
            "document.getElementById('nativeServerStatus').dataset.state"
        ),
        "running"
    );
    eval(
        &tab,
        "(() => {window.heldNativeScans=[];window.holdNativeScans=true;return true;})()",
    );
    click(&tab, "#nativeEnable");
    wait(&tab, "document.getElementById('codexNativeButton')?.dataset.nativeEnabled === 'true' && document.getElementById('codexNativeMenu').matches(':popover-open')");
    wait(&tab, "document.getElementById('nativeEnable')?.getAttribute('aria-checked') === 'true' && !document.getElementById('nativeEnable').disabled");
    eval(&tab, "(() => {window.holdNativeScans=false;for(const r of window.heldNativeScans) window.nativeTestFetch(r.url,r.options).then(r.resolve,r.reject);document.getElementById('codexNativeMenu').hidePopover();return true;})()");
    assert_eq!(
        eval(&tab, "document.body.hasAttribute('data-shared-codex')"),
        false,
        "Claude stays ordinary even while native is enabled"
    );
    // Turning native mode on again reconnects the gateway, whose bootstrap sends `initialize` on
    // its own thread, and the page's flags can flip before it does. So wait for the second
    // `initialize` as the case waits on the page (#s797: on a loaded machine the count was read
    // while the reconnect was still out; a 3 s delay before every gateway connect fails it).
    let initializes = || {
        native
            .calls
            .lock()
            .unwrap()
            .iter()
            .filter(|method| *method == "initialize")
            .count()
    };
    let deadline = std::time::Instant::now() + Duration::from_secs(15);
    while initializes() < 2 && std::time::Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(
        initializes() >= 2,
        "turning native mode on again reconnects the gateway: {} initialize",
        initializes()
    );
    shutdown_confirmation(&tab, &root);
    if !mobile && !unix {
        delivery_recovery(&browser, &tab, &monitor, &native, &root);
    }
}
/// How the title of the card that asks for something stands: whole, inside every box that scrolls it, clear of the
/// decisions, and with nothing over it.
const CARD_TITLE: &str = r#"(()=>{const all=document.getElementById('sharedRequests'),panel=all.closest('.shared-runtime'),e=all.querySelector('strong'),r=document.createRange();r.selectNodeContents(e);
  const boxes=[all,panel].map(b=>b.getBoundingClientRect()),lines=[...r.getClientRects()],decisions=[...all.querySelectorAll('[data-decision]')].map(b=>b.getBoundingClientRect());
  return {title:e.textContent,scrolled:all.scrollTop+panel.scrollTop,foot:Math.min(...boxes.map(b=>b.bottom)),lines:lines.map(l=>[l.left,l.top,l.right,l.bottom]),
    inside:lines.length>0&&lines.every(l=>boxes.every(b=>l.top>=b.top&&l.bottom<=b.bottom&&l.left>=b.left&&l.right<=b.right)),
    clear:lines.every(l=>decisions.every(d=>l.right<=d.left||l.left>=d.right||l.bottom<=d.top||l.top>=d.bottom)),
    seen:lines.every(l=>[0.02,0.5,0.98].every(x=>[0.1,0.5,0.9].every(y=>e.contains(document.elementFromPoint(l.left+l.width*x,l.top+l.height*y)))))};})()"#;
/// Render actual gateway requests inside the production shell, whose transcript
/// also has an unrelated `.approval` class. Touch both advertised decisions.
fn phone_approval_controls(
    tab: &headless_chrome::Tab,
    native: &native::NativeServer,
    root: &std::path::Path,
) {
    // Exercise real request rendering while varying actionability, without relying
    // on WebKit's child-insertion :has() invalidation or a stylesheet reinsertion.
    eval(
        tab,
        r#"window.requestNavigation = null; import('/codex-workspace/monitor-controls.js').then(({MonitorControls}) => {
      const requests=document.getElementById('sharedRequests'), saved=requests.innerHTML, prior=document.body.dataset.sharedPending;
      let connected=true;
      const controller=Object.assign(Object.create(MonitorControls.prototype), {active:true,state:{pending:[],queue:[]},requests,queue:document.createElement('section'),requestDrafts:new Map(),canControl:()=>connected});
      const results=[];
      try {
        for (const [name,method,canRespond,online,expected] of [
          ['approval','item/commandExecution/requestApproval',true,true,true],
          ['permissions','item/permissions/requestApproval',true,true,true],
          ['questions','item/tool/requestUserInput',true,true,true],
          ['desktop','item/tool/call',false,true,false],
          ['unsupported','unknown/request',true,true,false],
          ['disconnected','item/commandExecution/requestApproval',true,false,false],
          ['reconnected','item/commandExecution/requestApproval',true,true,true],
          ['resolved',null,true,true,false]]) {
          connected=online;
          controller.state.pending=method ? [{id:9,requestToken:name,method,canRespond,params:{threadId:'synthetic',command:'cargo test -p parser',questions:[{id:'q',question:'Continue?'}],permissions:{}}}] : [];
          controller.paintPending();
          document.getElementById('jumpToBottom').classList.add('show');
          const pending=document.body.dataset.sharedPending==='true', jump=document.getElementById('jumpToBottom').checkVisibility();
          results.push({name,pending,jump,pass:pending===expected && jump!==expected});
        }
        window.requestNavigation=results;
      } finally {requests.innerHTML=saved;if(prior===undefined)delete document.body.dataset.sharedPending;else document.body.dataset.sharedPending=prior;}
    }).catch(error=>{window.requestNavigationError=String(error)});true"#,
    );
    until(
        tab,
        "window.requestNavigation?.length===8 && window.requestNavigation.every(r=>r.pass)",
        "actionable requests alone suppress phone navigation",
        Duration::from_secs(10),
        "JSON.stringify({results:window.requestNavigation,error:window.requestNavigationError})",
    );
    std::fs::write(
        root.join("native-request-navigation.json"),
        serde_json::to_vec_pretty(&probe(tab, "window.requestNavigation")).unwrap(),
    )
    .unwrap();
    let viewport = probe(tab, "({width:innerWidth,height:innerHeight})");
    let width = viewport["width"].as_u64().unwrap() as u32;
    let height = viewport["height"].as_u64().unwrap() as u32;
    if width < height {
        cards_held_upright(tab, (width, height));
    }
    if width > height {
        phone(tab, width, 292);
        cards_held_sideways(tab, "shut");
        cards_wrap(tab, "sideways");
        // From 900px a column takes the list, and the pane covers the whole session beside it. Then a small phone with no
        // cutout, whose half breaks the title and the decisions' labels into lines, and a phone with Display Zoom on, whose
        // half is the narrowest: there the decisions leave the title the width of its longest word.
        if width < 900 {
            let half = "Math.abs(document.querySelector('#sessionView>.workspace').getBoundingClientRect().width - innerWidth / 2) <= 2";
            tap(tab, "#previewBtn");
            for (wide, high, insets) in [
                (width, 292, harness::SIDEWAYS_INSETS),
                (667, 292, (0, 0, 0, 0)),
                (693, 320, (0, 48, 16, 48)),
            ] {
                harness::safe_area(tab, insets);
                phone(tab, wide, high);
                wait(tab, &format!("innerWidth === {wide} && {half}"));
                cards_held_sideways(tab, &format!("open, {wide}px"));
            }
            harness::safe_area(tab, harness::SIDEWAYS_INSETS);
            tap(tab, "#previewBtn");
            phone(tab, width, 292);
            wait(tab, &format!("innerWidth === {width} && !({half})"));
        }
    }
    for (theme, decision) in [("light", "cancel"), ("dark", "accept")] {
        eval(tab, &format!("document.documentElement.dataset.theme={theme:?};document.getElementById('jumpToBottom').classList.add('show');true"));
        native.approval_requested.store(true, Ordering::SeqCst);
        wait(tab, "document.querySelector('#sharedRequests [data-testid=approval-card]')?.checkVisibility() === true");
        let geometry = r#"(()=>{const card=document.querySelector('#sharedRequests [data-testid=approval-card]'),pre=card.querySelector('pre'),r=card.getBoundingClientRect(),p=pre.getBoundingClientRect();return {display:getComputedStyle(card).display,cardWidth:r.width,commandWidth:p.width,command:pre.textContent,jump:document.getElementById('jumpToBottom').checkVisibility()};})()"#;
        until(tab, &format!("(()=>{{const g={geometry};return ['block','grid'].includes(g.display) && g.command==='cargo test -p parser' && g.commandWidth>=240 && g.commandWidth>=g.cardWidth-40 && !g.jump && document.body.dataset.sharedPending==='true';}})()"),
            "phone approval command uses the card width without a jump overlay", Duration::from_secs(10), &format!("JSON.stringify({geometry})"));
        std::fs::write(
            root.join(format!("native-approval-{theme}-geometry.json")),
            serde_json::to_vec_pretty(&probe(tab, geometry)).unwrap(),
        )
        .unwrap();
        // Do not scroll to reveal either the command or the decisions: the initial
        // card must expose them even with Safari's 292px landscape content area.
        wait(
            tab,
            r#"(()=>{const pre=document.querySelector('#sharedRequests pre'),r=pre.getBoundingClientRect();return r.height>=16 && pre.contains(document.elementFromPoint(r.left+r.width/2,r.top+8));})()"#,
        );
        std::fs::write(
            root.join(format!("native-approval-{theme}-command.png")),
            tab.capture_screenshot(
                headless_chrome::protocol::cdp::Page::CaptureScreenshotFormatOption::Png,
                None,
                None,
                true,
            )
            .unwrap(),
        )
        .unwrap();
        // And so must the title, which says what is asked for: whole, inside every box that scrolls it, over and under
        // nothing (#s1271: held sideways it stood under the decisions, cut by the card's foot).
        until(tab, &format!("(()=>{{const t={CARD_TITLE};return t.title==='Approve command execution' && t.scrolled===0 && t.inside && t.clear && t.seen;}})()"),
            "phone approval title is whole, and nothing lies over it", Duration::from_secs(10), &format!("JSON.stringify({CARD_TITLE})"));
        // Both decisions must already be visible and hit-testable without scrolling.
        wait(
            tab,
            r#"[...document.querySelectorAll('#sharedRequests [data-decision]')].length===2 && [...document.querySelectorAll('#sharedRequests [data-decision]')].every(b=>{const r=b.getBoundingClientRect();return !b.disabled && r.width>=44 && r.height>=44 && [0.2,0.5,0.8].every(x=>[0.1,0.5,0.9].every(y=>b.contains(document.elementFromPoint(r.left+r.width*x,r.top+r.height*y))));})"#,
        );
        assert_eq!(
            eval(
                tab,
                "document.getElementById('jumpToBottom').checkVisibility()"
            ),
            false
        );
        std::fs::write(
            root.join(format!("native-approval-{theme}-actions.png")),
            tab.capture_screenshot(
                headless_chrome::protocol::cdp::Page::CaptureScreenshotFormatOption::Png,
                None,
                None,
                true,
            )
            .unwrap(),
        )
        .unwrap();
        let before = native.approval_decisions.lock().unwrap().len();
        tap(tab, &format!("#sharedRequests [data-decision={decision}]"));
        wait(
            tab,
            "document.getElementById('sharedRequests').children.length===0",
        );
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        while native.approval_decisions.lock().unwrap().len() == before
            && std::time::Instant::now() < deadline
        {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(native.approval_decisions.lock().unwrap().len(), before + 1);
        assert_eq!(
            native.approval_decisions.lock().unwrap()[before]["decision"],
            decision
        );
        eval(
            tab,
            "document.getElementById('jumpToBottom').classList.add('show');true",
        );
        wait(
            tab,
            "document.getElementById('jumpToBottom').checkVisibility() && document.body.dataset.sharedPending==='false'",
        );
    }
    eval(tab, "document.documentElement.dataset.theme='';true");
    if width > height {
        phone(tab, width, height);
    }
}
/// Held sideways, a card that asks for something shows the start of it, its title and both decisions with nothing
/// scrolled, and all of it in the session's part of the screen (#s1271, #s1298): a card for permissions had its decisions
/// below its foot, and beside the open pane a card's right half lay under the pane. Drawn by the page's own controls, a
/// command and permissions, with the reason each quotes and without, in both themes, and put back before the page draws again.
fn cards_held_sideways(tab: &headless_chrome::Tab, pane: &str) {
    eval(
        tab,
        &r#"window.heldCards = null; Promise.all([import('/codex-workspace/monitor-controls.js'),import('/codex-workspace/requests.js')]).then(async ([{MonitorControls},{markMore}]) => {
      const requests=document.getElementById('sharedRequests'), saved=requests.innerHTML, prior=document.body.dataset.sharedPending, theme=document.documentElement.dataset.theme;
      const controller=Object.assign(Object.create(MonitorControls.prototype), {active:true,state:{pending:[],queue:[]},requests,queue:document.createElement('section'),requestDrafts:new Map(),canControl:()=>true}), cards=[];
      const kinds=[['item/commandExecution/requestApproval','Approve command execution','count --every',{availableDecisions:['accept','cancel'],command:"count --every nest in the south garden's plots and compare each with the last ringing log"}],
        ['item/permissions/requestApproval','Codex requests permissions','Network · Read and write /shared/ringing/2026',{permissions:{fileSystem:{read:['/shared/ringing'],write:['/shared/ringing/2026']},network:{enabled:true}}}],
        ['item/commandExecution/requestApproval','Approve command execution','Network · Read and write /shared/ringing/2026',{availableDecisions:['accept','cancel'],command:"count --every nest in the south garden's plots",additionalPermissions:{fileSystem:{write:['/shared/ringing/2026']},network:{enabled:true}}}],
        ['item/commandExecution/requestApproval','Approve command input','write_stdin',{kind:'writeStdin',availableDecisions:['accept','cancel'],command:"write_stdin --session-id 4 'yes\na line break\n'"}]];
      try {
        for (const shade of ['light','dark']) for (const [method,says,starts,asks] of kinds) for (const reason of ['','The count reads the ringing log.']) {
          document.documentElement.dataset.theme=shade;
          controller.state.pending=[{id:9,requestToken:shade+says+reason,method,canRespond:true,params:{threadId:'synthetic',reason,...asks}}];
          controller.paintPending();
          const title=TITLE, pre=requests.querySelector('.ws-allows,pre'), range=document.createRange(), panel=requests.closest('.shared-runtime').getBoundingClientRect(), session=document.querySelector('#sessionView>.workspace').getBoundingClientRect();
          // The permissions: the network, and the first path with what it allows. A command: its first word.
          if(pre.matches('.ws-allows')){range.setStart(pre,0);range.setEnd(pre,2);}else{range.setStart(pre.firstChild,0);range.setEnd(pre.firstChild,starts.length);}
          const said=[...range.cloneContents().childNodes].map(n=>n.textContent).join(' · '), p=pre.getBoundingClientRect(), rects=[...range.getClientRects()].filter(r=>r.width>0), shown=said===starts && rects.length>0 && rects.every(r=>r.top>=p.top-1 && r.bottom<=Math.min(p.bottom,panel.bottom)+1 && pre.contains(document.elementFromPoint(r.left+r.width/2,r.top+r.height/2)));
          // The mark: there while the text goes on, over none of its words, and gone at its end.
          const mark=()=>[pre.hasAttribute('data-more'),getComputedStyle(pre,'::after').content.includes('\u25BE')], goes=pre.scrollHeight-pre.clientHeight>1, first=mark(), tall=pre.scrollHeight, edge=p.left+pre.clientWidth-20;
          pre.scrollTop=pre.scrollHeight; markMore(requests); const last=mark(), same=pre.scrollHeight===tall; pre.scrollTop=0;
          // Word by word: the space a line ends with hangs past the edge, and nothing of it is seen.
          const words=[], texts=document.createTreeWalker(pre,NodeFilter.SHOW_TEXT);
          while(texts.nextNode()) for(const w of texts.currentNode.data.matchAll(/\S+/g)){const r=document.createRange();r.setStart(texts.currentNode,w.index);r.setEnd(texts.currentNode,w.index+w[0].length);words.push(...r.getClientRects());}
          const marked=first.every(x=>x===goes) && last.every(x=>!x) && same && words.length>0 && words.every(r=>r.right<=edge+1);
          const decisions=[...requests.querySelectorAll('[data-decision]')].map(b=>{const r=b.getBoundingClientRect();return r.width>=44 && r.height>=44 && [0.1,0.5,0.9].every(x=>[0.1,0.5,0.9].every(y=>b.contains(document.elementFromPoint(r.left+r.width*x,r.top+r.height*y))));});
          const others=[...requests.querySelectorAll('pre')].filter(o=>o!==pre).every(o=>o.getBoundingClientRect().top>=p.bottom), inside=panel.left>=session.left && panel.right<=session.right;
          cards.push({shade,reason,title,said,shown,goes,first,last,same,marked,decisions,others,inside,panel:[panel.left,panel.right],session:[session.left,session.right],
            pass:title.title===says && title.scrolled===0 && title.inside && title.clear && title.seen && shown && marked && decisions.length===2 && decisions.every(Boolean) && others && inside});
        }
        // The page's own listeners: a card that fits is marked once it is narrow, and no more at its text's end or with room for it again.
        const later=ms=>new Promise(done=>setTimeout(done,ms));
        controller.state.pending=[{id:9,requestToken:'listeners',method:kinds[1][0],canRespond:true,params:{threadId:'synthetic',permissions:{fileSystem:{write:['/w']},network:{enabled:true}}}}];
        controller.paintPending(); await later(150);
        const box=requests.querySelector('.ws-allows'), marks=[box.hasAttribute('data-more')];
        const says=async want=>{for(let k=0;k<100 && box.hasAttribute('data-more')!==want;k++)await later(50);marks.push(box.hasAttribute('data-more'));};
        box.style.width='60px'; box.style.maxHeight='16px'; requests.style.width='300px'; await says(true);
        box.scrollTop=box.scrollHeight; await says(false); box.scrollTop=0; await says(true);
        box.style.width=''; requests.style.width=''; await says(false);
        cards.push({marks,sizes:[box.clientHeight,box.scrollHeight],pass:JSON.stringify(marks)==='[false,true,false,true,false]'});
        // The session's folder changes while a request waits: the card says then where the command runs.
        controller.state.thread={cwd:'/w'}; controller.state.pending=[{id:9,requestToken:'folder',method:kinds[0][0],canRespond:true,params:{threadId:'synthetic',command:'ls',cwd:'/w'}}];
        const told=['/w','/x'].map(cwd=>{controller.state.thread={cwd};controller.paintPending();return requests.querySelector('.ws-allows')?.textContent ?? '';});
        cards.push({told,pass:JSON.stringify(told)==='["","Command lsIn the folder /w"]'});
        window.heldCards=cards;
      } finally {requests.innerHTML=saved;if(theme===undefined)delete document.documentElement.dataset.theme;else document.documentElement.dataset.theme=theme;if(prior===undefined)delete document.body.dataset.sharedPending;else document.body.dataset.sharedPending=prior;}
    }).catch(error=>{window.heldCardsError=String(error)});true"#.replace("TITLE", CARD_TITLE),
    );
    until(
        tab,
        "window.heldCards?.length===18 && window.heldCards.every(c=>c.pass)",
        &format!("a card held sideways shows what it asks for and both decisions, the pane {pane}"),
        Duration::from_secs(10),
        "JSON.stringify({wrong:window.heldCards?.filter(c=>!c.pass),error:window.heldCardsError})",
    );
}
/// `cards_held` on a phone held upright, which it leaves at `width` by `height`.
fn cards_held_upright(tab: &headless_chrome::Tab, (width, height): (u32, u32)) {
    cards_held(
        tab,
        &[(402, 714, 70, 6), (375, 553, 40, 3), (402, 900, 120, 6)],
        phone,
    );
    phone(tab, width, height);
}
/// Held upright, a card that asks for much (a command of 12 lines, permissions for 14 folders), with a reason of one line,
/// shows its title, the start of what it asks for, that more follows and both decisions with nothing scrolled (#s1308). Its
/// text took 120px whatever the screen, and under Safari's bars that put the decisions below the card's foot. On a tall
/// screen it still takes them. On the smallest two lines of it stay, so a folder to write shows beside the network, and the
/// decisions' lower edge is cut, below their words. A command without a reason keeps the line a reason would have, and
/// stands whole beside both decisions (#s1318). A request for permissions without one says its folder there, which Codex
/// always sends, so it gives up as much as with a reason. `sizes`: the page's width and height, how high what is asked
/// for stands, and how many lines of a command stand whole without a reason.
fn cards_held(
    tab: &headless_chrome::Tab,
    sizes: &[(u32, u32, u32, u32)],
    size: fn(&headless_chrome::Tab, u32, u32),
) {
    for &(wide, high, text, plain) in sizes {
        size(tab, wide, high);
        wait(
            tab,
            &format!("innerWidth === {wide} && innerHeight === {high}"),
        );
        eval(
            tab,
            &r#"window.uprightCards = null; import('/codex-workspace/monitor-controls.js').then(({MonitorControls}) => {
      const requests=document.getElementById('sharedRequests'), saved=requests.innerHTML, prior=document.body.dataset.sharedPending;
      const controller=Object.assign(Object.create(MonitorControls.prototype), {active:true,state:{pending:[],queue:[]},requests,queue:document.createElement('section'),requestDrafts:new Map(),canControl:()=>true}), cards=[];
      const twelve=Array.from({length:12},(_,i)=>`count --plot ${i+1}`).join('\n'), folders=Array.from({length:14},(_,i)=>`/shared/ringing/plot-${i+1}`);
      const kinds=[['item/commandExecution/requestApproval','Approve command execution','count --plot 1',{availableDecisions:['accept','cancel'],command:twelve}],
        ['item/permissions/requestApproval','Codex requests permissions','Network',{permissions:{fileSystem:{write:folders},network:{enabled:true}}}],
        ['item/permissions/requestApproval','Codex requests permissions','Network',{reason:null,cwd:'/shared/ringing',permissions:{fileSystem:{write:folders},network:{enabled:true}}}],
        ['item/commandExecution/requestApproval','Approve command execution','Network',{availableDecisions:['accept','cancel'],command:twelve,additionalPermissions:{fileSystem:{write:folders},network:{enabled:true}}}],
        ['item/commandExecution/requestApproval','Approve command input','write_stdin',{kind:'writeStdin',availableDecisions:['accept','cancel'],command:`write_stdin --session-id 4 '${twelve}'`}]];
      try {
        for (const [method,says,starts,asks] of kinds) {
          // A token of its own for each: a card with the token of the one before it is not drawn again.
          controller.state.pending=[{id:9,requestToken:'upright'+cards.length,method,canRespond:true,params:{threadId:'synthetic',reason:'The count reads the ringing log.',...asks}}];
          controller.paintPending();
          const title=TITLE, box=requests.querySelector('.ws-allows,pre'), panel=requests.closest('.shared-runtime').getBoundingClientRect(), p=box.getBoundingClientRect();
          const low=innerHeight<600 ? 0.6 : 0.9, at=document.createTreeWalker(box,NodeFilter.SHOW_TEXT).nextNode(), range=document.createRange(); range.setStart(at,0); range.setEnd(at,starts.length);
          const r=range.getBoundingClientRect(), shown=range.toString()===starts && r.top>=p.top-1 && r.bottom<=Math.min(p.bottom,panel.bottom)+1 && box.contains(document.elementFromPoint(r.left+r.width/2,r.top+r.height/2));
          const decisions=[...requests.querySelectorAll('[data-decision]')].map(b=>{const r=b.getBoundingClientRect();return r.width>=44 && r.height>=44 && [0.1,0.5,0.9].every(x=>[0.1,0.5,low].every(y=>b.contains(document.elementFromPoint(r.left+r.width*x,r.top+r.height*y))));});
          // The second line too: of the permissions, the first folder to write.
          const next=box.matches('ul') ? box.children[1].getBoundingClientRect() : null, second=!next || next.bottom<=Math.min(p.bottom,panel.bottom)+1;
          const more=box.hasAttribute('data-more');
          cards.push({says,title,shown,second,more,decisions,text:box.clientHeight,panel:[panel.top,panel.bottom],
            pass:title.title===says && title.scrolled===0 && title.inside && title.clear && title.seen && shown && second && more && decisions.length===2 && decisions.every(Boolean) && Math.abs(box.clientHeight-BOX_HEIGHT)<=1});
        }
        // A plain command without a reason: all of it, and both decisions whole.
        controller.state.pending=[{id:9,requestToken:'plain',method:kinds[0][0],canRespond:true,params:{threadId:'synthetic',availableDecisions:['accept','cancel'],command:Array.from({length:PLAIN_LINES},(_,i)=>`count --plot ${i+1}`).join('\n')}}];
        controller.paintPending();
        const whole=requests.querySelector('pre'), foot=requests.closest('.shared-runtime').getBoundingClientRect().bottom, acts=[...requests.querySelectorAll('[data-decision]')].map(b=>b.getBoundingClientRect().bottom-foot);
        cards.push({plain:PLAIN_LINES,sizes:[whole.clientHeight,whole.scrollHeight],acts,pass:whole.scrollHeight<=whole.clientHeight && !whole.hasAttribute('data-more') && acts.length===2 && acts.every(b=>b<=1)});
        // Two that ask, the second scrolled to: once the first is answered the second stands first, from its top. One that
        // comes behind it leaves the scroll as it is.
        const ask=(id,command)=>({id,requestToken:'scroll'+id,method:kinds[0][0],canRespond:true,params:{threadId:'synthetic',reason:'The count reads the ringing log.',command}}), tops=[];
        controller.state.pending=[ask(1,twelve),ask(2,twelve)]; controller.paintPending(); requests.scrollTop=requests.scrollHeight; tops.push(requests.scrollTop>0);
        controller.state.pending=[ask(2,twelve)]; controller.paintPending(); tops.push(requests.scrollTop===0);
        requests.scrollTop=10; const kept=requests.scrollTop; controller.state.pending=[ask(2,twelve),ask(3,twelve)]; controller.paintPending(); tops.push(kept>0 && requests.scrollTop===kept);
        cards.push({tops,kept,pass:tops.every(Boolean)});
        // The folder a command runs in is said when it is not the session's own, which the page takes from the thread it shows.
        controller.state.thread={id:'synthetic',cwd:'/w/garden'};
        const drawn=cwd=>{const card=ask(4+cwd.length,'count --every nest'); card.params.cwd=cwd; controller.state.pending=[card]; controller.paintPending(); return [requests.querySelector('.ws-allows')?.innerText.replace(/\s+/g,' '), requests.querySelector('pre')?.textContent];}, home=drawn('/w/garden'), away=drawn('/w/shed');
        cards.push({home,away,pass:home[0]===undefined && home[1]==='count --every nest' && away[0]==='Command count --every nest In the folder /w/shed' && away[1]===undefined});
        window.uprightCards=cards;
      } finally {requests.innerHTML=saved;if(prior===undefined)delete document.body.dataset.sharedPending;else document.body.dataset.sharedPending=prior;}
    }).catch(error=>{window.uprightCardsError=String(error)});true"#
                .replace("TITLE", CARD_TITLE)
                .replace("BOX_HEIGHT", &text.to_string())
                .replace("PLAIN_LINES", &plain.to_string()),
        );
        until(
            tab,
            "window.uprightCards?.length===8 && window.uprightCards.every(c=>c.pass)",
            &format!("a card that asks for much shows both decisions, upright at {wide}x{high}"),
            Duration::from_secs(10),
            "JSON.stringify({cards:window.uprightCards,error:window.uprightCardsError})",
        );
    }
}
/// The text of a card wraps wherever it must, so no box of it moves sideways and the card is as wide as its room
/// (#s1304's review). With the arrow a box had a bar at its foot, which takes a line of the text where bars take room, as on
/// a Linux desktop; and one long name with no break took the decisions off to the right on a phone held sideways. A path
/// with two spaces shows both.
fn cards_wrap(tab: &headless_chrome::Tab, how: &str) {
    eval(
        tab,
        r#"window.wrapCards = null; import('/codex-workspace/monitor-controls.js').then(({MonitorControls}) => {
      const requests=document.getElementById('sharedRequests'), saved=requests.innerHTML, prior=document.body.dataset.sharedPending;
      const controller=Object.assign(Object.create(MonitorControls.prototype), {active:true,state:{pending:[],queue:[]},requests,queue:document.createElement('section'),requestDrafts:new Map(),canControl:()=>true}), cards=[];
      const folders=Array.from({length:14},(_,i)=>`/shared/ringing/plot-${i+1}`), unbroken='petrel'.repeat(60);
      const command='item/commandExecution/requestApproval', permissions='item/permissions/requestApproval';
      // Each piece of a path stands to the right of the one before it: letters of one word, or digits of one number, together.
      const turned=['/a/\u05d0/1','/a/1/\u05d0','/srv/\u0635\u0648\u0631/2026/12','/\u0661-\u0662','/\u05d0\u05d1 \u05d2/7/\u0663/\u05d3'];
      const ordered=box=>{const parts=[],walk=document.createTreeWalker(box,NodeFilter.SHOW_TEXT);for(let n;n=walk.nextNode();){const own=n.parentElement!==box;for(let i=0;i<n.data.length;i=own?n.data.length:i+1){const r=document.createRange();r.setStart(n,i);r.setEnd(n,own?n.data.length:i+1);parts.push(r.getBoundingClientRect());}}return !!box.querySelector('bdi') && parts.length>3 && parts.every((r,i)=>r.width>0 && (!i || r.left>=parts[i-1].right-0.6));};
      const kinds=[['many folders',permissions,{reason:'The count reads the ringing log.',permissions:{fileSystem:{write:folders},network:{enabled:true}}}],
        ['a long name',permissions,{reason:unbroken,permissions:{fileSystem:{write:['/shared/'+unbroken,...folders]}}}],
        ['two spaces',permissions,{permissions:{fileSystem:{write:['/shared/ringing  2026']}}}],
        ['a long command',command,{command:Array.from({length:14},(_,i)=>`count --plot ${i+1}`).join('\n')}],
        ['a command of one word',command,{command:unbroken+unbroken}],
        ['letters from right to left',permissions,{permissions:{fileSystem:{write:turned}}}],
        ['a question of one word','item/tool/requestUserInput',{questions:[{id:'q',header:unbroken,question:unbroken,options:[{label:unbroken,description:unbroken},{label:'North',description:'The north plot'}]}]}]];
      try {
        for (const [kind,method,asks] of kinds) {
          controller.state.pending=[{id:9,requestToken:'wrap'+kind,method,canRespond:true,params:{threadId:'synthetic',...asks}}];
          controller.paintPending();
          const card=requests.querySelector('.ws-request'), asked=card.matches('.ws-questions'), boxes=[...card.querySelectorAll(asked?'fieldset,legend,.ws-question-option':'.ws-allows,pre')], panel=requests.getBoundingClientRect(), first=boxes[0];
          const still=boxes.every(b=>{const s=getComputedStyle(b);return b.scrollWidth<=b.clientWidth && b.offsetHeight-b.clientHeight===parseFloat(s.borderTopWidth)+parseFloat(s.borderBottomWidth);});
          const wide=[requests.scrollWidth-requests.clientWidth,card.scrollWidth-card.clientWidth], decisions=[...card.querySelectorAll(asked?'[type=submit],input':'[data-decision]')].map(b=>b.getBoundingClientRect()), within=decisions.length===(asked?4:2) && decisions.every(r=>r.width>=12 && r.left>=panel.left && r.right<=panel.right);
          const more=first.hasAttribute('data-more'), goes=!asked && first.scrollHeight-first.clientHeight>1, said=first.innerText.includes('"/shared/ringing  2026"');
          cards.push({kind,still,wide,within,more,goes,boxes:boxes.map(b=>[b.scrollWidth,b.clientWidth,b.offsetHeight,b.clientHeight]),pass:still && wide.every(w=>w<=0) && within && more===goes && (kind!=='many folders' || more) && said===(kind==='two spaces') && (kind!=='letters from right to left' || [...card.querySelectorAll('.ws-allows li>bdi')].filter(ordered).length===turned.length)});
        }
        window.wrapCards=cards;
      } finally {requests.innerHTML=saved;if(prior===undefined)delete document.body.dataset.sharedPending;else document.body.dataset.sharedPending=prior;}
    }).catch(error=>{window.wrapCardsError=String(error)});true"#,
    );
    until(
        tab,
        "window.wrapCards?.length===7 && window.wrapCards.every(c=>c.pass)",
        &format!("a card's text wraps and moves nothing sideways, {how}"),
        Duration::from_secs(10),
        "JSON.stringify({wrong:window.wrapCards?.filter(c=>!c.pass),error:window.wrapCardsError})",
    );
}
/// Chrome models viewport geometry and touch events; iOS keyboard/hover acceptance
/// still requires a device or simulator and is not inferred from these checks.
fn phone_native_controls(tab: &headless_chrome::Tab, root: &std::path::Path) {
    let sideways = eval(tab, "matchMedia('(orientation:landscape)').matches") == true;
    if sideways {
        // Start collapsed; a touch expands, an outside touch folds without losing text.
        tap(tab, "#sharedReaderTools");
        wait(
            tab,
            "document.getElementById('composer').dataset.sharedCollapsed==='true'",
        );
        eval(tab, "(()=>{const i=document.getElementById('composeInput');i.value='Retain sideways draft';i.dispatchEvent(new Event('input'));return true;})()");
        let collapsed = probe(tab, "(()=>{const c=document.getElementById('composer'),r=c.getBoundingClientRect();return {height:r.height,send:document.getElementById('sendBtn').checkVisibility(),input:document.getElementById('composeInput').getBoundingClientRect().height};})()");
        assert!(
            collapsed["height"].as_f64().unwrap() <= 60.0
                && collapsed["send"] == false
                && collapsed["input"].as_f64().unwrap() >= 24.0,
            "{collapsed}"
        );
        std::fs::write(
            root.join("native-landscape-collapsed.png"),
            tab.capture_screenshot(
                headless_chrome::protocol::cdp::Page::CaptureScreenshotFormatOption::Png,
                None,
                None,
                true,
            )
            .unwrap(),
        )
        .unwrap();
        // Portrait editing must not leave an unfocused composer expanded on rotation.
        let width = eval(tab, "innerWidth").as_u64().unwrap() as u32;
        let height = eval(tab, "innerHeight").as_u64().unwrap() as u32;
        phone(tab, height, width);
        tap(tab, "#composeInput");
        eval(tab, "document.getElementById('composeInput').blur();true");
        phone(tab, width, height);
        wait(
            tab,
            "document.getElementById('composer').dataset.sharedCollapsed==='true'",
        );
        tap(tab, "#composeInput");
        wait(tab, "document.getElementById('composer').dataset.sharedCollapsed==='false' && document.getElementById('sendBtn').checkVisibility() && document.activeElement.id==='composeInput' && !document.body.hasAttribute('data-shared-reader-open')");
        tap(tab, "#sharedReaderTools");
        wait(
            tab,
            "document.getElementById('composer').dataset.sharedCollapsed==='true'",
        );
        assert_eq!(
            eval(tab, "document.getElementById('composeInput').value"),
            "Retain sideways draft"
        );
        tap(tab, "#sharedReaderTools");
    }

    assert!(
        eval(
            tab,
            "parseFloat(getComputedStyle(document.getElementById('composeInput')).fontSize)"
        )
        .as_f64()
        .unwrap()
            >= 16.0
    );
    assert_eq!(
        eval(
            tab,
            "getComputedStyle(document.getElementById('phoneDock')).display"
        ),
        "none"
    );
    tap(tab, "#sharedReaderTools");
    wait(tab, "document.body.hasAttribute('data-shared-reader-open') && document.getElementById('phoneDock').checkVisibility()");
    let dock = probe(tab, "(()=>{const d=document.getElementById('phoneDock'),r=d.getBoundingClientRect();const sides=innerWidth>innerHeight?62:0;return {height:r.height,left:r.left,right:r.right,width:innerWidth,sides,overflow:d.scrollWidth>d.clientWidth+1};})()");
    assert!(
        dock["height"].as_f64().unwrap() <= 72.0
            && dock["left"].as_f64().unwrap() >= dock["sides"].as_f64().unwrap()
            && dock["right"].as_f64().unwrap()
                <= dock["width"].as_f64().unwrap() - dock["sides"].as_f64().unwrap()
            && dock["overflow"] == false,
        "single-row dock inside safe areas: {dock}"
    );
    std::fs::write(
        root.join("native-reader-tools.png"),
        tab.capture_screenshot(
            headless_chrome::protocol::cdp::Page::CaptureScreenshotFormatOption::Png,
            None,
            None,
            true,
        )
        .unwrap(),
    )
    .unwrap();
    // The jump is centred on phones; it must sit above both native input and dock.
    eval(
        tab,
        "document.getElementById('jumpToBottom').classList.add('show');true",
    );
    wait(tab, "(()=>{const j=document.getElementById('jumpToBottom').getBoundingClientRect(),d=document.getElementById('phoneDock').getBoundingClientRect();return j.height>0 && j.bottom<=d.top;})()");
    tap(tab, ".header-searchbox");
    wait(
        tab,
        "document.querySelector('.header-searchbox').classList.contains('phone-open')",
    );
    tap(tab, "#filterTranscriptBtn");
    wait(
        tab,
        "document.getElementById('filterTranscriptBtn').getAttribute('aria-expanded')==='true'",
    );
    tap(tab, "#composeInput");
    wait(tab, "!document.body.hasAttribute('data-shared-reader-open') && document.getElementById('filterTranscriptBtn').getAttribute('aria-expanded')!=='true'");
    eval(tab, "(()=>{Object.defineProperty(visualViewport,'height',{configurable:true,get:()=>innerHeight-Math.min(300,innerHeight/3)});visualViewport.dispatchEvent(new Event('resize'));return true;})()");
    wait(
        tab,
        "document.getElementById('sessionView').classList.contains('keyboard-up')",
    );
    // #s442: native mode reads the view's states where the view sets them, on #sessionView (stage
    // 2 moved them off #app). With the keyboard up the status chip gives way (upright the shell's
    // own narrow rule hides it already, so this bites sideways) and the composer drops the
    // keyboard's safe-area inset. While the reader composes, `--phone-bottom`, where the sheets rise
    // from (Info's foot among them), is just above the composer on the keyboard; it is read beside
    // the sheets, on the view's own element. And with the reader's tools opened while the field
    // keeps its focus, the transcript keeps no room for their dock, which composing hides. On the
    // iOS 26.4 Simulator (#s442's walk) a tap on that control kept the field's focus sideways only;
    // upright it took focus off the field and the keyboard went down, so there this state is a
    // script's.
    let states = "(()=>{const v=document.getElementById('sessionView'),p=document.createElement('div');p.style.cssText='position:absolute;visibility:hidden;width:1px;height:var(--phone-bottom)';v.append(p);const rise=p.getBoundingClientRect().height;p.remove();const c=document.getElementById('composer').getBoundingClientRect();return {chip:getComputedStyle(document.getElementById('statusChip')).display,safe:getComputedStyle(document.getElementById('composer')).getPropertyValue('--shared-keyboard-safe-bottom').trim(),composing:v.classList.contains('composing'),rise,lift:document.getElementById('app').getBoundingClientRect().bottom-c.top,height:c.height,padding:parseFloat(document.getElementById('transcript').style.paddingBottom),reader:document.body.hasAttribute('data-shared-reader-open'),focus:document.activeElement===document.getElementById('composeInput')};})()";
    until(
        tab,
        &format!("(()=>{{const s={states};return s.chip==='none' && s.safe==='0px' && s.composing && s.focus && s.lift>s.height+100 && s.rise>=s.lift && s.rise<=s.lift+16;}})()"),
        "the keyboard hides the status chip and the composer's inset, and the sheets rise from just above the composer",
        Duration::from_secs(10),
        &format!("JSON.stringify({states})"),
    );
    eval(
        tab,
        "document.getElementById('sharedReaderTools').click();true",
    );
    until(
        tab,
        &format!("(()=>{{const s={states};return s.reader && s.composing && s.focus && Math.abs(s.padding-(s.height+24))<=1;}})()"),
        "the transcript keeps no room for the reader's dock while the reader composes",
        Duration::from_secs(10),
        &format!("JSON.stringify({states})"),
    );
    eval(
        tab,
        "document.getElementById('composeInput').dispatchEvent(new Event('focus'));true",
    );
    wait(tab, "!document.body.hasAttribute('data-shared-reader-open') && document.getElementById('composer').dataset.sharedCollapsed==='false'");
    // Model Safari's page scroll AND viewport offsets, including the observed 337 px.
    // All assertions use the app box, as do the shell's phone-top/phone-bottom rules.
    eval(tab, "(()=>{Object.defineProperty(visualViewport,'offsetTop',{configurable:true,get:()=>337});Object.defineProperty(visualViewport,'pageTop',{configurable:true,get:()=>337});visualViewport.dispatchEvent(new Event('scroll'));return true;})()");
    let geometry_script = "(()=>{const a=document.getElementById('app').getBoundingClientRect(),c=document.getElementById('composer').getBoundingClientRect(),i=document.getElementById('composeInput').getBoundingClientRect(),b=document.getElementById('sendBtn').getBoundingClientRect(),j=document.getElementById('jumpToBottom').getBoundingClientRect();return {left:c.left,right:c.right,bottom:c.bottom-a.top,input:i.height,button:b.height,contained:b.top>=c.top&&b.bottom<=c.bottom+1,jumpClear:j.bottom<=c.top,width:innerWidth,height:visualViewport.height};})()";
    until(tab, &format!("(()=>{{const g={geometry_script};return g.input>=30 && g.button>=44 && g.contained && g.jumpClear && g.bottom<=g.height+1;}})()"),
        "native input and send controls remain visible after Safari keyboard scrolling", Duration::from_secs(10), geometry_script);
    let geometry = probe(tab, geometry_script);
    std::fs::write(
        root.join("native-keyboard-geometry.json"),
        serde_json::to_vec_pretty(&geometry).unwrap(),
    )
    .unwrap();
    assert!(
        geometry["left"].as_f64().unwrap() >= 0.0
            && geometry["right"].as_f64().unwrap() <= geometry["width"].as_f64().unwrap(),
        "{geometry}"
    );
    if sideways {
        eval(tab, "document.getElementById('sharedReaderTools').dispatchEvent(new PointerEvent('pointerdown',{bubbles:true}));true");
        assert_eq!(
            eval(
                tab,
                "document.getElementById('composer').dataset.sharedCollapsed"
            ),
            "false",
            "starting a touch scroll cannot change transcript padding"
        );
        eval(tab, "document.getElementById('sharedReaderTools').dispatchEvent(new MouseEvent('click',{bubbles:true}));true");
        wait(
            tab,
            "document.getElementById('composer').dataset.sharedCollapsed==='true'",
        );
        eval(
            tab,
            "document.getElementById('composeInput').dispatchEvent(new Event('focus'));true",
        );
        wait(tab, "document.getElementById('composer').dataset.sharedCollapsed==='false' && document.getElementById('sendBtn').checkVisibility()");
    }
    // The offset probe above shadows Safari's scroll coordinates without physically
    // scrolling Chrome. Restore those shadows for a screenshot/hit test in its real viewport.
    eval(tab, "(()=>{delete visualViewport.offsetTop;delete visualViewport.pageTop;visualViewport.dispatchEvent(new Event('scroll'));document.getElementById('jumpToBottom').classList.add('show');return true;})()");
    wait(tab, "(()=>{const b=document.getElementById('sendBtn'),r=b.getBoundingClientRect(),j=document.getElementById('jumpToBottom'),c=document.getElementById('composer').getBoundingClientRect();return r.height>=44 && r.bottom<=visualViewport.height && b.contains(document.elementFromPoint(r.left+r.width/2,r.top+r.height/2)) && j.getBoundingClientRect().bottom<=c.top;})()");
    std::fs::write(
        root.join("native-keyboard.png"),
        tab.capture_screenshot(
            headless_chrome::protocol::cdp::Page::CaptureScreenshotFormatOption::Png,
            None,
            None,
            true,
        )
        .unwrap(),
    )
    .unwrap();
    if sideways {
        eval(tab, "(()=>{Object.defineProperty(visualViewport,'height',{configurable:true,get:()=>16});visualViewport.dispatchEvent(new Event('resize'));return true;})()");
        let minimal = "(()=>{const a=document.getElementById('app').getBoundingClientRect(),c=document.getElementById('composer'),r=c.getBoundingClientRect(),i=document.getElementById('composeInput');return {inputOnly:c.dataset.sharedInputOnly,top:r.top-a.top,bottom:r.bottom-a.top,height:r.height,inputHeight:i.clientHeight,lineHeight:parseFloat(getComputedStyle(i).lineHeight),send:document.getElementById('sendBtn').checkVisibility()};})()";
        until(tab, &format!("(()=>{{const g={minimal};return g.inputOnly==='true' && g.top>=0 && g.bottom<=17 && g.height<=16 && g.lineHeight<=g.inputHeight && !g.send && !document.querySelector('.workspace>.topbar').checkVisibility({{visibilityProperty:true}}) && (()=>{{const i=document.getElementById('composeInput'),r=i.getBoundingClientRect();return i.contains(document.elementFromPoint(r.left+r.width/2,r.top+r.height/2));}})();}})()"),
            "tiny Safari viewport clips to one bottom input", Duration::from_secs(10), minimal);
        std::fs::write(
            root.join("native-tiny-keyboard-geometry.json"),
            serde_json::to_vec_pretty(&probe(tab, minimal)).unwrap(),
        )
        .unwrap();
        std::fs::write(
            root.join("native-tiny-keyboard.png"),
            tab.capture_screenshot(
                headless_chrome::protocol::cdp::Page::CaptureScreenshotFormatOption::Png,
                None,
                None,
                true,
            )
            .unwrap(),
        )
        .unwrap();
        eval(tab, "(()=>{Object.defineProperty(visualViewport,'height',{configurable:true,get:()=>innerHeight-Math.min(300,innerHeight/3)});visualViewport.dispatchEvent(new Event('resize'));return true;})()");
        wait(tab, "document.getElementById('composer').dataset.sharedInputOnly==='false' && document.getElementById('sendBtn').checkVisibility()");
    }
    eval(tab, "(()=>{Object.defineProperty(visualViewport,'scale',{configurable:true,get:()=>2});Object.defineProperty(visualViewport,'pageTop',{configurable:true,get:()=>120});visualViewport.dispatchEvent(new Event('scroll'));return true;})()");
    wait(tab, "document.getElementById('app').style.transform==='' && !document.getElementById('sessionView').classList.contains('keyboard-up')");
    // #s451: the keyboard back at scale 1 while the composer's field has focus, then the field
    // blurred with the short viewport left in place and no resize (Safari kept one 378px short in a
    // fresh tab with nothing focused): the shortfall is the keyboard only while a field has focus.
    eval(tab, "(()=>{delete visualViewport.scale;delete visualViewport.pageTop;delete visualViewport.offsetTop;visualViewport.dispatchEvent(new Event('resize'));return true;})()");
    wait(tab, "document.activeElement===document.getElementById('composeInput') && document.getElementById('sessionView').classList.contains('keyboard-up') && parseFloat(getComputedStyle(document.documentElement).getPropertyValue('--phone-kb'))>80");
    eval(tab, "document.getElementById('composeInput').blur();true");
    wait(tab, "!document.getElementById('sessionView').classList.contains('keyboard-up') && getComputedStyle(document.documentElement).getPropertyValue('--phone-kb').trim()==='0px'");
    // #s455: nor does the resident composer fit itself to that shortfall with nothing focused. A
    // viewport left 60px tall would have cut it to one clipped input row (fitComposer read
    // visualViewport.height); it reads the view's guarded --phone-kb and keeps its full height.
    eval(tab, "(()=>{Object.defineProperty(visualViewport,'height',{configurable:true,get:()=>60});visualViewport.dispatchEvent(new Event('resize'));return true;})()");
    wait(tab, "document.activeElement!==document.getElementById('composeInput') && getComputedStyle(document.documentElement).getPropertyValue('--phone-kb').trim()==='0px' && document.getElementById('composer').getAttribute('data-shared-input-only')==='false' && parseFloat(document.getElementById('composer').style.maxHeight)>100");
    eval(tab, "(()=>{delete visualViewport.height;delete visualViewport.scale;delete visualViewport.pageTop;delete visualViewport.offsetTop;document.activeElement.blur();visualViewport.dispatchEvent(new Event('resize'));return true;})()");
}
/// Reload uses the real browser journal and gateway receipts, including an accepted
/// response lost by the network and an independent second tab claiming the same input.
fn delivery_recovery(
    browser: &headless_chrome::Browser,
    tab: &headless_chrome::Tab,
    monitor: &Monitor,
    native: &native::NativeServer,
    root: &std::path::Path,
) {
    fn enable(tab: &headless_chrome::Tab) {
        wait(tab, "!!document.getElementById('codexNativeButton')");
        if eval(
            tab,
            "document.getElementById('writeSwitch').getAttribute('aria-checked')",
        ) != "true"
        {
            click(tab, "#writeSwitch");
        }
        click(tab, "#codexNativeButton");
        click(tab, "#nativeEnable");
        wait(
            tab,
            "document.getElementById('codexNativeButton').dataset.nativeEnabled === 'true'",
        );
        eval(
            tab,
            "document.getElementById('codexNativeMenu').hidePopover();true",
        );
        wait(
            tab,
            "!!document.querySelector('[data-session=rollout-native-created]')",
        );
        click(tab, "[data-session=rollout-native-created]");
        wait(
            tab,
            "document.getElementById('sharedModelPicker')?.disabled === false",
        );
    }
    let count = || {
        native
            .calls
            .lock()
            .unwrap()
            .iter()
            .filter(|m| m.as_str() == "thread/queue/add")
            .count()
    };
    monitor.open(tab, "/?ui=app&session=rollout-native-created");
    eval(
        tab,
        r#"(() => {
      const original=window.fetch; window.missingReceipt=true;
      window.fetch=async(url,options)=>{
        if(String(url).startsWith('/api/codex/receipt') && window.missingReceipt) return new Response(JSON.stringify({ok:true,result:null}));
        const response=await original(url,options);
        if(String(url)==='/api/codex/send') {await response.clone().json(); throw new TypeError('Synthetic lost HTTP response after acceptance');}
        return response;
      }; return true;
    })()"#,
    );
    enable(tab);
    let before = count();
    eval(
        tab,
        r#"(() => {
      const input=document.getElementById('composeInput'); input.value='Synthetic lost receipt'; input.dispatchEvent(new Event('input'));
      const bytes=Uint8Array.from(atob('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+jBz8AAAAASUVORK5CYII='),c=>c.charCodeAt(0));
      const files=new DataTransfer(); files.items.add(new File([bytes],'recovery.png',{type:'image/png'}));
      const picker=document.getElementById('sharedImageInput');picker.files=files.files;picker.dispatchEvent(new Event('change'));return true;
    })()"#,
    );
    wait(tab, "document.querySelectorAll('#sharedImages img').length===1 && !document.getElementById('sendBtn').disabled");
    click(tab, "#sendBtn");
    wait(tab, "!!document.querySelector('[data-outgoing-state=uncertain]') && !document.getElementById('sendBtn').disabled");
    assert_eq!(count(), before + 1);
    let id = eval(
        tab,
        "document.querySelector('[data-check-outgoing]').dataset.checkOutgoing",
    );
    click(tab, "[data-check-outgoing]");
    wait(
        tab,
        "document.getElementById('sharedError').innerText.includes('No receipt was found')",
    );
    assert_eq!(count(), before + 1, "missing receipts never replay a send");
    let second = browser.new_tab().unwrap();
    monitor.open(&second, "/?ui=app");
    let claimed = eval(
        &second,
        r#"(async()=>{
      const {DeliveryJournal}=await import('/codex-workspace/delivery-journal.js');
      const {createActionId}=await import('/codex-workspace/api.js');
      const s=await (await fetch('/api/codex/status')).json();
      const j=new DeliveryJournal(JSON.stringify([s.endpoint,s.codexHome,s.allowedRoots]),DeliveryJournal.tab(createActionId));
      const saved=await j.load();const entry=saved.attempts.find(e=>e.payload.text==='Synthetic lost receipt');
      if(!entry) throw new Error('Missing durable attempt');
      const claim=await j.prepare(createActionId(),entry.payload,entry.preview);
      return claim.recovered && claim.id;
    })()"#,
    );
    assert_eq!(
        claimed, id,
        "second tab atomically reuses the durable action ID"
    );
    second.close(true).unwrap();
    monitor.open(tab, "/?ui=app&session=rollout-native-created");
    enable(tab);
    wait(tab, "!!document.querySelector('[data-outgoing-state=uncertain]') && document.querySelectorAll('#sharedImages img').length===1");
    assert_eq!(
        eval(
            tab,
            "document.querySelector('[data-check-outgoing]').dataset.checkOutgoing"
        ),
        id
    );
    assert_eq!(
        eval(tab, "document.getElementById('composeInput').value"),
        "Synthetic lost receipt"
    );
    assert_eq!(count(), before + 1, "reload restores state without sending");
    click(tab, "[data-check-outgoing]");
    wait(tab, "!!document.querySelector('[data-outgoing-state=accepted]') && document.getElementById('composeInput').value==='' && document.querySelectorAll('#sharedImages img').length===0");
    assert_eq!(count(), before + 1, "receipt recovery is read-only");
    std::fs::write(
        root.join("native-recovered.png"),
        tab.capture_screenshot(
            headless_chrome::protocol::cdp::Page::CaptureScreenshotFormatOption::Png,
            None,
            None,
            true,
        )
        .unwrap(),
    )
    .unwrap();
    // Repeating accepted text is a deliberate new action, not an old receipt lookup.
    eval(tab, "(()=>{const i=document.getElementById('composeInput');i.value='Synthetic lost receipt';i.dispatchEvent(new Event('input'));return true;})()");
    click(tab, "#sendBtn");
    wait(tab, "document.getElementById('composeInput').value==='' && !document.querySelector('[data-outgoing-state=sending]')");
    assert_eq!(count(), before + 2);
    eval(tab, "(()=>{const i=document.getElementById('composeInput');i.value='Keep through disconnect';i.dispatchEvent(new Event('input'));return true;})()");
    native.disconnected.store(true, Ordering::SeqCst);
    wait(tab, "document.getElementById('sharedControlStatus').hidden===false && document.getElementById('sendBtn').disabled");
    native.disconnected.store(false, Ordering::SeqCst);
    click(tab, "#sharedControlStatus button");
    wait(tab, "document.getElementById('sharedModelPicker').disabled===false && document.getElementById('sendBtn').disabled===false");
    assert_eq!(
        eval(tab, "document.getElementById('composeInput').value"),
        "Keep through disconnect"
    );
    assert_eq!(count(), before + 2, "reconnect never replays accepted work");
    native.active.store(true, Ordering::SeqCst);
    click(tab, "[data-session=rollout-native-owned]");
    wait(tab,"!document.getElementById('sharedInterrupt').hidden && !document.getElementById('sharedInterrupt').disabled");
    eval(tab,"(()=>{document.querySelectorAll('.shared-image-remove').forEach(b=>b.click());const i=document.getElementById('composeInput');i.value='Synthetic queued message';i.dispatchEvent(new Event('input'));return true;})()");
    click(tab, "#sendBtn");
    wait(tab,"document.getElementById('sharedQueue').innerText.includes('Synthetic queued message') && !document.getElementById('sharedInterrupt').disabled");
    click(tab, "#sharedInterrupt");
    wait(tab, "document.getElementById('sharedInterrupt').hidden");
    assert!(native
        .calls
        .lock()
        .unwrap()
        .iter()
        .any(|m| m == "turn/interrupt"));
    click(tab, "[data-queue-action=cancel]");
    wait(
        tab,
        "document.getElementById('sharedQueue').children.length===0",
    );
    assert!(native
        .calls
        .lock()
        .unwrap()
        .iter()
        .any(|m| m == "thread/queue/delete"));
}
/// #s257 (found by the review of #s248): native mode's composer stays open over the transcript's
/// foot, and a search step only counted the ordinary box as covering it. A step lands the match's
/// record near the top; the only match here is paragraph 14 of a 30-paragraph answer, with a few
/// draft lines in the composer, so the landing alone leaves it under the composer. The step must
/// leave it in sight above the composer, its record's head above the column (only the reveal does
/// that).
#[test]
#[ignore = "requires release native Monitor and Chrome"]
fn native_desktop_search_step_never_leaves_a_match_under_the_composer() {
    let _serial = serial();
    let root = base("native-desktop-search");
    let stores = Stores::new(&root);
    let project = root.join("project");
    std::fs::create_dir_all(&project).unwrap();
    let tall = (1..=30)
        .map(|k| {
            if k == 14 {
                "paragraph 14 holds the needle the search looks for.".to_string()
            } else if k == 8 {
                "paragraph 8 holds the marker the second search looks for.".to_string()
            } else {
                format!("paragraph {k} of the long answer.")
            }
        })
        .collect::<Vec<_>>()
        .join("\n\n");
    let mut items = vec![
        serde_json::json!({"type":"session_meta","payload":{"id":"native-search","cwd":project,"originator":"codex_cli_rs"}}),
    ];
    let turns = [
        ("give me the long answer".to_string(), tall),
        ("and a short one".into(), "short.".into()),
        ("another".into(), "also short.".into()),
        ("last".into(), "done.".into()),
    ];
    for (k, (ask, answer)) in turns.iter().enumerate() {
        items.push(serde_json::json!({"timestamp":format!("2026-10-19T04:0{k}:00Z"),"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":ask}]}}));
        items.push(serde_json::json!({"timestamp":format!("2026-10-19T04:0{k}:01Z"),"type":"response_item","payload":{"type":"message","role":"assistant","content":[{"type":"output_text","text":answer}]}}));
    }
    let history = items
        .iter()
        .map(|value| value.to_string() + "\n")
        .collect::<String>();
    let rollout = stores.codex_session("native-search", &history);
    let native = native::NativeServer::start(&project, &root.join("state-19844"), &rollout);
    let endpoint = native.endpoint.clone();
    let args = vec![
        "--codex-server-url",
        endpoint.as_str(),
        "--codex-allowed-root",
        project.to_str().unwrap(),
    ];
    let monitor = Monitor::spawn_with_args(
        Kind::V1,
        19844,
        &root,
        Some(&stores),
        true,
        &[
            ("HOME", root.to_str().unwrap()),
            (
                "CODEX_NATIVE_BINARY",
                "/nonexistent/native-fixture-must-not-launch-codex",
            ),
        ],
        &args,
    );
    let (_browser, tab) = chrome_tab();
    harness::resize(&tab, 1280.0, 900.0);
    monitor.pair(&tab);
    monitor.open(&tab, "/?ui=app");
    wait(
        &tab,
        "!!document.getElementById('codexNativeButton') && innerWidth >= 1200",
    );
    click(&tab, "#filterBtn");
    click(&tab, "[data-filter-reset]");
    click(&tab, "#filterBtn");
    click(&tab, "#writeSwitch");
    wait(&tab, "!document.getElementById('codexNativeButton').hidden");
    click(&tab, "#codexNativeButton");
    wait(
        &tab,
        "document.getElementById('nativeEnable')?.getAttribute('aria-checked') === 'false'",
    );
    click(&tab, "#nativeEnable");
    wait(
        &tab,
        "document.getElementById('codexNativeButton')?.dataset.nativeEnabled === 'true'",
    );
    wait(
        &tab,
        "!!document.querySelector('[data-session=rollout-native-search]')",
    );
    tab.press_key("Escape").unwrap();
    click(&tab, "[data-session=rollout-native-search]");
    wait(&tab, "document.body.dataset.sharedCodex === 'true' && document.getElementById('composer').classList.contains('production-show') && document.getElementById('transcript').innerText.includes('paragraph 30')");
    eval(
        &tab,
        "(() => { const i = document.getElementById('composeInput'); i.value = 'draft line 1\\ndraft line 2\\ndraft line 3\\ndraft line 4\\ndraft line 5'; i.dispatchEvent(new Event('input', { bubbles: true })); return true; })()",
    );
    eval(&tab, "(() => { const b = document.getElementById('transcriptSearchInput'); b.value = 'needle'; b.dispatchEvent(new Event('input', { bubbles: true })); return true; })()");
    wait(
        &tab,
        "!!document.querySelector('.virtual-window mark.search-mark.current')",
    );
    harness::pause("the search to settle", Duration::from_millis(600));
    click(&tab, "#findNext");
    // The composer and, when it shows, the runtime panel above it are what cover the foot.
    let seen = "(() => { const m = document.querySelector('.virtual-window mark.search-mark.current'), t = document.getElementById('transcript').getBoundingClientRect(); if (!m) return 'none'; const covers = [document.getElementById('composer'), document.querySelector('.shared-runtime')].filter(e => e && getComputedStyle(e).display !== 'none' && e.getBoundingClientRect().height > 0).map(e => e.getBoundingClientRect().top); const floor = Math.min(t.bottom, ...covers); const r = m.getBoundingClientRect(), rec = m.closest('[data-block-index]').getBoundingClientRect(); return JSON.stringify({ above: r.bottom <= floor + 0.5 && r.top >= t.top - 0.5, revealed: rec.top < t.top - 0.5, mark: [Math.round(r.top), Math.round(r.bottom)], record: Math.round(rec.top), floor: Math.round(floor), col: [Math.round(t.top), Math.round(t.bottom)] }); })()";
    until(
        &tab,
        &format!("(() => {{ const g = {seen}; return g !== 'none' && JSON.parse(g).above && JSON.parse(g).revealed; }})()"),
        "a step to leave the match in sight above native mode's composer",
        Duration::from_secs(5),
        seen,
    );
    // With the runtime panel showing above the composer (a queued message, a pending approval), the
    // panel is what covers the foot. "marker" (paragraph 8) lands between the panel's top and the
    // composer's: under the panel, though above the composer, so only a floor that counts the panel
    // reveals it. The queued row is taller than the panel may grow (32dvh), so the panel stands at
    // that cap at any window height: at 150px, on a page with its whole window (#s710) CI's Linux
    // Chrome landed the marker 4px above the panel, in sight with no reveal.
    queue_row(&tab, 400);
    wait(&tab, "getComputedStyle(document.querySelector('.shared-runtime')).display !== 'none' && document.querySelector('.shared-runtime').getBoundingClientRect().height > 100");
    eval(&tab, "(() => { const b = document.getElementById('transcriptSearchInput'); b.value = 'marker'; b.dispatchEvent(new Event('input', { bubbles: true })); return true; })()");
    wait(
        &tab,
        "!!document.querySelector('.virtual-window mark.search-mark.current') && /marker/.test(document.querySelector('.virtual-window mark.search-mark.current').textContent)",
    );
    harness::pause("the search to settle", Duration::from_millis(600));
    click(&tab, "#findNext");
    until(
        &tab,
        &format!("(() => {{ const g = {seen}; return g !== 'none' && JSON.parse(g).above && JSON.parse(g).revealed; }})()"),
        "a step to leave the match in sight above native mode's runtime panel",
        Duration::from_secs(5),
        seen,
    );
}
/// #s1042 (review): a phone's search step puts the keyboard down where the transcript's end leaves
/// its hit under the find pill and the keyboard, but only under a software keyboard. The view's
/// phone family also holds a desktop window whose view is under 490px (460px here; an iPad's split
/// view is another), whose hardware keyboard covers nothing. There native mode's runtime panel,
/// grown tall, covers the transcript's end; Return steps from the end to the last hit, which stays
/// under the panel at the view's end (#s257 counts it seen), and the search field must keep the
/// focus, or the next Return goes to the page's keymap instead of stepping.
#[test]
#[ignore = "requires release native Monitor and Chrome"]
fn native_narrow_search_step_at_the_end_keeps_the_field_focused_with_no_software_keyboard() {
    let _serial = serial();
    let root = base("native-narrow-search-end");
    let stores = Stores::new(&root);
    let project = root.join("project");
    std::fs::create_dir_all(&project).unwrap();
    let mut items = vec![
        serde_json::json!({"type":"session_meta","payload":{"id":"native-narrow","cwd":project,"originator":"codex_cli_rs"}}),
    ];
    let filler = "plain words in between. ".repeat(10);
    let mut turns = vec![(
        "where is the first one".to_string(),
        "needle first sits in this answer.".to_string(),
    )];
    for k in 0..5 {
        turns.push((format!("filler {k}"), filler.clone()));
    }
    turns.push((
        "the last one".into(),
        "needle last ends the session.".into(),
    ));
    for (k, (ask, answer)) in turns.iter().enumerate() {
        items.push(serde_json::json!({"timestamp":format!("2026-10-19T04:0{k}:00Z"),"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":ask}]}}));
        items.push(serde_json::json!({"timestamp":format!("2026-10-19T04:0{k}:01Z"),"type":"response_item","payload":{"type":"message","role":"assistant","content":[{"type":"output_text","text":answer}]}}));
    }
    let history = items
        .iter()
        .map(|value| value.to_string() + "\n")
        .collect::<String>();
    let rollout = stores.codex_session("native-narrow", &history);
    let native = native::NativeServer::start(&project, &root.join("state-19853"), &rollout);
    let endpoint = native.endpoint.clone();
    let args = vec![
        "--codex-server-url",
        endpoint.as_str(),
        "--codex-allowed-root",
        project.to_str().unwrap(),
    ];
    let monitor = Monitor::spawn_with_args(
        Kind::V1,
        19853,
        &root,
        Some(&stores),
        true,
        &[
            ("HOME", root.to_str().unwrap()),
            (
                "CODEX_NATIVE_BINARY",
                "/nonexistent/native-fixture-must-not-launch-codex",
            ),
        ],
        &args,
    );
    let (_browser, tab) = chrome_tab();
    harness::resize(&tab, 1280.0, 900.0);
    monitor.pair(&tab);
    monitor.open(&tab, "/?ui=app");
    wait(
        &tab,
        "!!document.getElementById('codexNativeButton') && innerWidth >= 1200",
    );
    click(&tab, "#filterBtn");
    click(&tab, "[data-filter-reset]");
    click(&tab, "#filterBtn");
    click(&tab, "#writeSwitch");
    wait(&tab, "!document.getElementById('codexNativeButton').hidden");
    click(&tab, "#codexNativeButton");
    wait(
        &tab,
        "document.getElementById('nativeEnable')?.getAttribute('aria-checked') === 'false'",
    );
    click(&tab, "#nativeEnable");
    wait(
        &tab,
        "document.getElementById('codexNativeButton')?.dataset.nativeEnabled === 'true'",
    );
    wait(
        &tab,
        "!!document.querySelector('[data-session=rollout-native-narrow]')",
    );
    tab.press_key("Escape").unwrap();
    click(&tab, "[data-session=rollout-native-narrow]");
    wait(&tab, "document.body.dataset.sharedCodex === 'true' && document.getElementById('composer').classList.contains('production-show') && document.getElementById('transcript').innerText.includes('needle last')");
    harness::resize(&tab, 460.0, 900.0);
    wait(
        &tab,
        "innerWidth <= 490 && document.getElementById('sessionView').classList.contains('pl-phone')",
    );
    // A phone's native view keeps its dock behind the reader's tools: open them, for the search.
    let shown = "document.querySelector('.header-searchbox').getBoundingClientRect().width > 0";
    click(&tab, "#sharedReaderTools");
    until(
        &tab,
        &format!("{shown} && document.getElementById('transcript').innerText.includes('needle last')"),
        "the session open in the narrow window, its search box drawn",
        Duration::from_secs(15),
        "JSON.stringify({ app: document.getElementById('app').className, boxes: [...document.querySelectorAll('.header-searchbox')].map(b => { const r = b.getBoundingClientRect(); let p = b, chain = []; while (p && chain.length < 6) { chain.push(p.id || p.className.toString().slice(0, 30)); p = p.parentElement; } return { r: [r.left, r.top, r.width, r.height], d: getComputedStyle(b).display, chain }; }), dock: document.getElementById('phoneDock') && document.getElementById('phoneDock').getBoundingClientRect().toJSON(), w: innerWidth, h: innerHeight })",
    );
    // The runtime panel grown to its cap (32dvh) by a tall queued row, over the transcript's end.
    queue_row(&tab, 400);
    wait(&tab, "getComputedStyle(document.querySelector('.shared-runtime')).display !== 'none' && document.querySelector('.shared-runtime').getBoundingClientRect().height > 100");
    // A click on the search box opens the find pill with the field focused, as a phone's tap does.
    eval(
        &tab,
        "(() => { document.querySelector('.header-searchbox').click(); return true; })()",
    );
    until(
        &tab,
        "document.querySelector('.header-searchbox').classList.contains('phone-open') && document.activeElement === document.getElementById('transcriptSearchInput')",
        "a click on the search to open the find pill with the field focused",
        Duration::from_secs(5),
        "(() => { const r = document.querySelector('.header-searchbox').getBoundingClientRect(); return document.querySelector('.header-searchbox').className + ' | active ' + (document.activeElement && document.activeElement.id) + ' | box ' + JSON.stringify([r.left, r.top, r.width, r.height]) + ' | view ' + document.getElementById('sessionView').className; })()",
    );
    eval(&tab, "(() => { const b = document.getElementById('transcriptSearchInput'); b.value = 'needle'; b.dispatchEvent(new Event('input', { bubbles: true })); return true; })()");
    until(
        &tab,
        "/^2\\b/.test(document.getElementById('transcriptSearchCount').textContent) && document.activeElement === document.getElementById('transcriptSearchInput')",
        "the query to count its two hits, the field still focused",
        Duration::from_secs(10),
        "document.getElementById('transcriptSearchCount').textContent + ' ' + (document.activeElement && document.activeElement.id)",
    );
    harness::pause("the search to settle", Duration::from_millis(600));
    // From the end, as the reader stepping from the keyboard.
    eval(&tab, "(() => { const t = document.getElementById('transcript'); t.scrollTop = t.scrollHeight; const i = document.getElementById('transcriptSearchInput'); i.focus(); i.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true, cancelable: true })); return true; })()");
    let seen = "(() => { const m = document.querySelector('.virtual-window mark.search-mark.current'), t = document.getElementById('transcript'), p = document.querySelector('.shared-runtime').getBoundingClientRect(); if (!m) return 'none'; const r = m.getBoundingClientRect(); return JSON.stringify({ text: (m.closest('[data-block-index]').textContent.match(/needle \\w+/) || [''])[0], mark: [Math.round(r.top), Math.round(r.bottom)], panel: Math.round(p.top), under: r.bottom > p.top, end: t.scrollHeight - t.clientHeight - t.scrollTop <= 1, focused: document.activeElement === document.getElementById('transcriptSearchInput'), keyboardUp: document.getElementById('sessionView').classList.contains('keyboard-up'), visible: Math.round(visualViewport.height), inner: innerHeight }); })()";
    until(
        &tab,
        &format!("(() => {{ const g = {seen}; return g !== 'none' && JSON.parse(g).text === 'needle last'; }})()"),
        "Return to land on the last hit",
        Duration::from_secs(5),
        seen,
    );
    harness::pause("the step to settle", Duration::from_millis(400));
    let landed: serde_json::Value =
        serde_json::from_str(eval(&tab, seen).as_str().unwrap_or("{}")).unwrap_or_default();
    assert!(
        landed["end"] == true && landed["under"] == true && landed["keyboardUp"] == false,
        "premise: no software keyboard, the last hit at the view's end under the runtime panel: \
         {landed}"
    );
    assert_eq!(
        landed["focused"], true,
        "Return onto the last hit under the runtime panel, with no software keyboard up, took the \
         focus from the search field: {landed}"
    );
}
/// #s259 (found by the review of #s257): in a short window native mode's composer and its runtime
/// panel can reach the transcript's top, and then no match is ever in sight above them. Each step
/// fell back to the hit nearest the top, which is the one the step before had just landed, so it
/// landed that one again: the jump's own scroll, inside the intent window the jump itself opens,
/// had cleared the record of where it landed. Remembered, the landing still was not enough while
/// the step re-entered from the top, which starts at the first hit of the unit there: three
/// command outputs in one unit fell back to the first. From the top, each step must land the next
/// hit in order. (Red either way the browser reports the engine's own scroll write: where it fires
/// a scroll event the landing was forgotten, and where it does not the step fell back inside the
/// unit.)
#[test]
#[ignore = "requires release native Monitor and Chrome"]
fn native_search_steps_move_on_when_the_composer_covers_the_whole_column() {
    let _serial = serial();
    let root = base("native-covered-search");
    let stores = Stores::new(&root);
    let project = root.join("project");
    std::fs::create_dir_all(&project).unwrap();
    let mut items = vec![
        serde_json::json!({"type":"session_meta","payload":{"id":"native-covered","cwd":project,"originator":"codex_cli_rs"}}),
    ];
    // Turn 2's three commands are ONE unit with three hits, the shape that bounced between its first
    // two once the landing was remembered: a step re-entering from the top starts at the unit's
    // first record.
    for k in 0..6 {
        items.push(serde_json::json!({"timestamp":format!("2026-10-19T04:{k:02}:00Z"),"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":format!("question {k}")}]}}));
        let answer = if k == 2 {
            for j in 0..3 {
                items.push(serde_json::json!({"timestamp":format!("2026-10-19T04:{k:02}:0{}Z", 1 + 2 * j),"type":"response_item","payload":{"type":"function_call","name":"exec_command","call_id":format!("call-{j}"),"arguments":format!("{{\"cmd\":\"cat part-{j}.txt\"}}")}}));
                items.push(serde_json::json!({"timestamp":format!("2026-10-19T04:{k:02}:0{}Z", 2 + 2 * j),"type":"response_item","payload":{"type":"function_call_output","call_id":format!("call-{j}"),"output":format!("output {j} holds the needle.")}}));
            }
            "the commands ran.".to_string()
        } else {
            format!("answer {k} holds the needle.\n\nIt goes on for a second paragraph.\n\nAnd a third.")
        };
        items.push(serde_json::json!({"timestamp":format!("2026-10-19T04:{k:02}:09Z"),"type":"response_item","payload":{"type":"message","role":"assistant","content":[{"type":"output_text","text":answer}]}}));
    }
    let history = items
        .iter()
        .map(|value| value.to_string() + "\n")
        .collect::<String>();
    let rollout = stores.codex_session("native-covered", &history);
    let native = native::NativeServer::start(&project, &root.join("state-19845"), &rollout);
    let endpoint = native.endpoint.clone();
    let args = vec![
        "--codex-server-url",
        endpoint.as_str(),
        "--codex-allowed-root",
        project.to_str().unwrap(),
    ];
    let monitor = Monitor::spawn_with_args(
        Kind::V1,
        19845,
        &root,
        Some(&stores),
        true,
        &[
            ("HOME", root.to_str().unwrap()),
            (
                "CODEX_NATIVE_BINARY",
                "/nonexistent/native-fixture-must-not-launch-codex",
            ),
        ],
        &args,
    );
    let (_browser, tab) = chrome_tab();
    harness::resize(&tab, 1280.0, 900.0);
    monitor.pair(&tab);
    monitor.open(&tab, "/?ui=app");
    wait(
        &tab,
        "!!document.getElementById('codexNativeButton') && innerWidth >= 1200",
    );
    click(&tab, "#filterBtn");
    click(&tab, "[data-filter-reset]");
    click(&tab, "#filterBtn");
    click(&tab, "#writeSwitch");
    wait(&tab, "!document.getElementById('codexNativeButton').hidden");
    click(&tab, "#codexNativeButton");
    wait(
        &tab,
        "document.getElementById('nativeEnable')?.getAttribute('aria-checked') === 'false'",
    );
    click(&tab, "#nativeEnable");
    wait(
        &tab,
        "document.getElementById('codexNativeButton')?.dataset.nativeEnabled === 'true'",
    );
    wait(
        &tab,
        "!!document.querySelector('[data-session=rollout-native-covered]')",
    );
    tab.press_key("Escape").unwrap();
    click(&tab, "[data-session=rollout-native-covered]");
    wait(&tab, "document.body.dataset.sharedCodex === 'true' && document.getElementById('composer').classList.contains('production-show') && document.getElementById('transcript').innerText.includes('answer 5')");
    eval(
        &tab,
        "(() => { const i = document.getElementById('composeInput'); i.value = 'draft line 1\\ndraft line 2\\ndraft line 3\\ndraft line 4\\ndraft line 5'; i.dispatchEvent(new Event('input', { bubbles: true })); return true; })()",
    );
    queue_row(&tab, 240);
    harness::resize(&tab, 1280.0, 380.0);
    // The premise: the topmost cover reaches the transcript's top, so nothing is in sight above it. Both
    // covers have to be there: how much of this window is page depends on the browser (237 px on the
    // build box, 293 on GitHub), and on the shorter page the composer covers the column without the panel.
    let cover = "(() => { const t = document.getElementById('transcript').getBoundingClientRect(); const tops = [document.getElementById('composer'), document.querySelector('.shared-runtime')].filter(e => e && getComputedStyle(e).display !== 'none' && e.getBoundingClientRect().height > 0).map(e => Math.round(e.getBoundingClientRect().top)); return JSON.stringify({ col: [Math.round(t.top), Math.round(t.bottom)], tops, h: innerHeight }); })()";
    until(
        &tab,
        &format!("(() => {{ const g = JSON.parse({cover}); return g.h <= 380 && g.tops.length === 2 && Math.min(...g.tops) <= g.col[0]; }})()"),
        "the composer and its runtime panel to reach the transcript's top",
        Duration::from_secs(5),
        cover,
    );
    eval(&tab, "(() => { const b = document.getElementById('transcriptSearchInput'); b.value = 'needle'; b.dispatchEvent(new Event('input', { bubbles: true })); return true; })()");
    wait(
        &tab,
        "!!document.querySelector('.virtual-window mark.search-mark.current')",
    );
    harness::pause("the search to settle", Duration::from_millis(600));
    // From the top, so the first step lands the first hit and the rest follow in order.
    harness::scroll_by(&tab, harness::Surface::AppShell, -100_000);
    harness::pause("the move to the top to settle", Duration::from_millis(500));
    let landed = "(() => { const m = document.querySelector('.virtual-window mark.search-mark.current'); return m ? ((m.parentElement.textContent.match(/(answer|output) \\d/) || ['?'])[0]) : 'none'; })()";
    let mut seen = Vec::new();
    for _ in 0..6 {
        click(&tab, "#findNext");
        // Past the jump's own scroll event and the intent window it opened.
        harness::pause("the step's landing to settle", Duration::from_millis(500));
        seen.push(eval(&tab, landed).as_str().unwrap_or("?").to_string());
    }
    assert_eq!(
        seen,
        ["answer 0", "answer 1", "output 0", "output 1", "output 2", "answer 3"],
        "each step lands the next hit, in order ({})",
        eval(&tab, cover)
    );
}
#[test]
#[ignore = "requires release native Monitor and Chrome"]
fn native_desktop_lifecycle() {
    run(false, false, 19841);
}
#[test]
#[ignore = "requires release native Monitor and Chrome"]
fn native_phone_lifecycle() {
    run(true, false, 19842);
}

#[test]
#[ignore = "requires release native Monitor"]
fn native_cli_configuration_does_not_implicitly_pair() {
    let _serial = serial();
    let root = base("native-no-implicit-pair");
    let stores = Stores::new(&root);
    let native = native::NativeServer::start(
        &root,
        &root.join("state-19843"),
        &root.join("rollout-native-owned.jsonl"),
    );
    let monitor = Monitor::spawn_with_args(
        Kind::V1,
        19843,
        &root,
        Some(&stores),
        false,
        &[("HOME", root.to_str().unwrap())],
        &["--codex-server-url", &native.endpoint],
    );
    assert!(monitor.token().is_none());
    assert!(native.calls.lock().unwrap().is_empty());
    assert!(!monitor.state.join("codex-gateway.sqlite3").exists());
}

#[test]
#[ignore = "requires release native Monitor and Chrome"]
fn native_unix_desktop_lifecycle() {
    run(false, true, 19849);
}
#[test]
#[ignore = "requires release native Monitor and Chrome"]
fn native_unix_phone_lifecycle() {
    run(true, true, 19850);
}

#[test]
#[ignore = "requires release native Monitor and Chrome"]
fn native_phone_landscape_lifecycle() {
    run_sized(true, false, 844, 390, 19851);
}
#[test]
#[ignore = "requires release native Monitor and Chrome"]
fn native_wide_phone_unix_lifecycle() {
    run_sized(true, true, 926, 428, 19852);
}

/// #s771: a receipt store already past the warning line when native mode comes on is said at once,
/// from the reading the activation itself made: the status carries it, the Write row's native control
/// wears the mark, the menu says it under the server's status, and the notice sits above native
/// mode's compose field, where the writes it is about are made.
#[test]
#[ignore = "requires release native Monitor and Chrome"]
fn native_mode_warns_of_a_nearly_full_receipt_store() {
    receipt_warning(None, 19846);
}

/// #s771 review: on a phone held upright the notice sits in native mode's composer too, whole,
/// with the field and its send on the screen, and so does the longer "not checked" notice. A
/// squeezing keyboard and input-only mode hide it, and nothing else does (#s897).
#[test]
#[ignore = "requires release native Monitor and Chrome"]
fn native_phone_warns_of_a_nearly_full_receipt_store() {
    receipt_warning(Some((390, 844)), 19847);
}

/// #s771 third review: held sideways below the wide phone's column, the list (and with it the mark
/// on the Write row's native control and its menu) is a drawer shut while the reader writes, and
/// native mode's composer starts folded: the folded composer keeps the notice as one line above
/// its field, plain when not checked and cut by an ellipsis when long (#s897), and the whole notice
/// shows once the composer opens. The menu, a short box there, opens with its line in sight.
#[test]
#[ignore = "requires release native Monitor and Chrome"]
fn native_phone_sideways_warns_of_a_nearly_full_receipt_store() {
    receipt_warning(Some((874, 402)), 19848);
}

/// The case names its port (#s1074): a port chosen inside a helper is one the port scan cannot
/// tell apart from one every caller shares.
fn receipt_warning(size: Option<(u32, u32)>, port: u16) {
    let _serial = serial();
    let mobile = size.is_some();
    let sideways = size.is_some_and(|(width, height)| width > height);
    let root = base(match (mobile, sideways) {
        (false, _) => "native-receipts",
        (true, false) => "native-phone-receipts",
        (true, true) => "native-sideways-receipts",
    });
    let stores = Stores::new(&root);
    let project = root.join("project");
    std::fs::create_dir_all(&project).unwrap();
    let history = [
        serde_json::json!({"type":"session_meta","payload":{"id":"native-receipts","cwd":project,"originator":"codex_cli_rs"}}),
        serde_json::json!({"timestamp":"2026-10-19T04:00:00Z","type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"a question"}]}}),
        serde_json::json!({"timestamp":"2026-10-19T04:00:01Z","type":"response_item","payload":{"type":"message","role":"assistant","content":[{"type":"output_text","text":"the answer holds."}]}}),
    ]
    .iter()
    .map(|value| value.to_string() + "\n")
    .collect::<String>();
    let rollout = stores.codex_session("native-receipts", &history);
    let native =
        native::NativeServer::start(&project, &root.join(format!("state-{port}")), &rollout);
    let endpoint = native.endpoint.clone();
    let args = vec![
        "--codex-server-url",
        endpoint.as_str(),
        "--codex-allowed-root",
        project.to_str().unwrap(),
    ];
    let monitor = Monitor::spawn_with_args(
        Kind::V1,
        port,
        &root,
        Some(&stores),
        true,
        &[
            ("HOME", root.to_str().unwrap()),
            (
                "CODEX_NATIVE_BINARY",
                "/nonexistent/native-fixture-must-not-launch-codex",
            ),
        ],
        &args,
    );
    // The store as an earlier run left it: 90,000 retired action ids, the warning line. The gateway
    // opens it at activation and lays the rest of its tables out around this one.
    std::fs::create_dir_all(&monitor.state).unwrap();
    let store = rusqlite::Connection::open(monitor.state.join("codex-gateway.sqlite3")).unwrap();
    store
        .execute_batch(
            "CREATE TABLE retired_actions (action_id TEXT PRIMARY KEY, fingerprint TEXT NOT NULL);
            WITH RECURSIVE n(k) AS (SELECT 1 UNION ALL SELECT k+1 FROM n WHERE k<90000)
            INSERT INTO retired_actions SELECT 'old-' || k, 'hash' FROM n;",
        )
        .unwrap();
    drop(store);
    let (_browser, tab) = chrome_tab();
    if let Some((width, height)) = size {
        phone(&tab, width, height);
        harness::safe_area(
            &tab,
            if sideways {
                harness::SIDEWAYS_INSETS
            } else {
                harness::PORTRAIT_INSETS
            },
        );
    } else {
        harness::resize(&tab, 1280.0, 900.0);
    }
    monitor.pair(&tab);
    monitor.open(&tab, "/?ui=app");
    wait(
        &tab,
        if mobile {
            "!!document.getElementById('codexNativeButton')"
        } else {
            "!!document.getElementById('codexNativeButton') && innerWidth >= 1200"
        },
    );
    click(&tab, "#filterBtn");
    click(&tab, "[data-filter-reset]");
    click(&tab, "#filterBtn");
    click(&tab, "#writeSwitch");
    wait(&tab, "!document.getElementById('codexNativeButton').hidden");
    assert_eq!(
        probe(
            &tab,
            "'receiptNotice' in document.getElementById('codexNativeButton').dataset"
        ),
        false,
        "native mode off says nothing of the store"
    );
    click(&tab, "#codexNativeButton");
    wait(
        &tab,
        "document.getElementById('nativeEnable')?.getAttribute('aria-checked') === 'false'",
    );
    click(&tab, "#nativeEnable");
    wait(
        &tab,
        "document.getElementById('codexNativeButton')?.dataset.nativeEnabled === 'true'",
    );
    // The status the page reads carries the activation's reading.
    let status_usage = || -> serde_json::Value {
        serde_json::from_str(
            eval(
                &tab,
                "fetch('/api/codex/status').then(r => r.json()).then(s => JSON.stringify(s.receiptUsage))",
            )
            .as_str()
            .unwrap_or("null"),
        )
        .unwrap()
    };
    let usage = status_usage();
    assert_eq!(usage["ok"], true, "{usage}");
    assert_eq!(usage["actionIdentities"], 90000, "{usage}");
    assert_eq!(usage["shouldWarn"], true, "{usage}");
    wait(
        &tab,
        "document.getElementById('codexNativeButton').dataset.receiptNotice === 'full'",
    );
    let title = probe(&tab, "document.getElementById('codexNativeButton').title");
    assert!(
        title
            .as_str()
            .unwrap()
            .starts_with("Receipt store nearly full."),
        "{title}"
    );
    wait(
        &tab,
        "/90,000 of 100,000 write records\\.[\\s\\S]*whoever runs this Monitor/.test(document.getElementById('nativeServerStatus')?.innerText || '')",
    );
    // The mark on the control is drawn, and the menu's line is on the screen.
    let marks = probe(
        &tab,
        "(() => { const b = document.getElementById('codexNativeButton'), dot = getComputedStyle(b, '::after'), line = document.querySelector('#nativeServerStatus .production-receipt-notice'); return JSON.stringify({ dot: dot.content !== 'none' && dot.backgroundColor !== 'rgba(0, 0, 0, 0)' && parseFloat(dot.width) > 0, line: !!line && line.checkVisibility() && line.getBoundingClientRect().height > 0 }); })()",
    );
    let marks: serde_json::Value = serde_json::from_str(marks.as_str().unwrap()).unwrap();
    assert_eq!(
        marks,
        serde_json::json!({"dot": true, "line": true}),
        "the mark and the menu's line warn"
    );
    // #s897: the menu's line sits right under the server's heading and says its facts without
    // pointing at the menu it is in. Opened again, its title and facts are inside the menu's box and
    // on the screen at once, with nothing scrolled: held sideways the menu is a short box that
    // scrolls, and at the section's end the line opened below its edge.
    tab.press_key("Escape").unwrap();
    wait(
        &tab,
        "!document.querySelector('.production-native-menu')?.matches(':popover-open')",
    );
    click(&tab, "#codexNativeButton");
    let opened = "(() => { const menu = document.querySelector('.production-native-menu'), line = document.querySelector('#nativeServerStatus .production-receipt-notice'); if (!menu || !menu.matches(':popover-open') || !line) return 'none'; const m = menu.getBoundingClientRect(), inside = e => { const r = e.getBoundingClientRect(); return r.height > 0 && r.top >= Math.max(0, m.top) - 0.5 && r.bottom <= Math.min(innerHeight, m.bottom) + 0.5; }; return JSON.stringify({ after: line.previousElementSibling?.className, scrolled: menu.scrollTop, title: inside(line.children[0]), facts: inside(line.children[1]), text: line.children[1].textContent }); })()";
    until(
        &tab,
        &format!("(() => {{ const g = {opened}; if (g === 'none') return false; const s = JSON.parse(g); return s.after === 'production-server-heading' && s.scrolled === 0 && s.title && s.facts; }})()"),
        "the reopened menu to show its receipt line under the heading, title and facts on the screen",
        Duration::from_secs(10),
        opened,
    );
    let seen: serde_json::Value =
        serde_json::from_str(probe(&tab, opened).as_str().unwrap()).unwrap();
    assert_eq!(seen["text"], "90,000 of 100,000 write records.", "{seen}");
    tab.press_key("Escape").unwrap();
    wait(
        &tab,
        "!!document.querySelector('[data-session=rollout-native-receipts]')",
    );
    click(&tab, "[data-session=rollout-native-receipts]");
    wait(&tab, "document.body.dataset.sharedCodex === 'true' && document.getElementById('composer').classList.contains('production-show')");
    if sideways {
        // Below the wide phone's column the list is a drawer, shut once a session is chosen, so the
        // control's mark and its menu are out of sight while the reader writes. The folded composer
        // keeps the notice as one line, its title alone, above a field still in reach, and grows by
        // no more than that line.
        wait(
            &tab,
            "document.getElementById('app').classList.contains('mobile-detail') && document.getElementById('composer').dataset.sharedCollapsed === 'true' && !!document.getElementById('nativeReceiptNotice')",
        );
        let folded = "(() => { const n = document.getElementById('nativeReceiptNotice'), c = document.getElementById('composer'), i = document.getElementById('composeInput'); const r = n.getBoundingClientRect(), b = c.getBoundingClientRect(), f = i.getBoundingClientRect(); const x = f.left + f.width / 2, y = f.top + f.height / 2; return JSON.stringify({ shown: n.checkVisibility() && r.height > 0, line: r.height <= 24, title: n.innerText, whole: r.top >= Math.max(0, b.top) - 0.5 && r.bottom <= Math.min(innerHeight, b.bottom) + 0.5 && r.left >= Math.max(0, b.left) - 0.5 && r.right <= Math.min(innerWidth, b.right) + 0.5, field: f.height >= 20 && f.top >= r.bottom - 0.5 && f.bottom <= innerHeight + 0.5 && document.elementFromPoint(x, y) === i, composer: Math.round(b.height) }); })()";
        until(
            &tab,
            &format!("(() => {{ const g = JSON.parse({folded}); return g.shown && g.line && g.whole && g.field; }})()"),
            "the folded composer to keep the notice as one line above its field",
            Duration::from_secs(10),
            folded,
        );
        let seen: serde_json::Value =
            serde_json::from_str(probe(&tab, folded).as_str().unwrap()).unwrap();
        assert_eq!(seen["title"], "Receipt store nearly full", "{seen}");
        eval(
            &tab,
            "document.getElementById('nativeReceiptNotice').style.display = 'none'",
        );
        eval(&tab, harness::TWO_FRAMES);
        let without = eval(
            &tab,
            "(() => { const h = document.getElementById('composer').getBoundingClientRect().height; document.getElementById('nativeReceiptNotice').style.display = ''; return h; })()",
        );
        let grown = seen["composer"].as_f64().unwrap() - without.as_f64().unwrap();
        assert!(
            (0.0..=26.0).contains(&grown),
            "the notice adds one line to the folded composer, {grown}px: {seen}"
        );
        // #s897: the fold's other two looks, drawn by the page's own module in the notice's place
        // and the real one put back: the plain "not checked" title, and the longest title, which
        // stays one line, cut short by an ellipsis, where the field is narrow.
        let looks = eval(
            &tab,
            "import('/monitor-ui/native-menu.js').then(m => { const real = document.getElementById('nativeReceiptNotice'); const paint = n => { const s = getComputedStyle(n), t = getComputedStyle(n.firstElementChild); return { kind: n.dataset.kind, title: n.innerText, height: n.getBoundingClientRect().height, ink: t.color, fill: s.backgroundColor, cut: n.scrollWidth > n.clientWidth, overflow: s.textOverflow, wrap: s.whiteSpace }; }; const look = (usage, width) => { const n = m.receiptNoticeNode(document, m.receiptNotice(usage)); n.id = 'nativeReceiptNotice'; if (width) n.style.maxWidth = width; real.replaceWith(n); const seen = paint(n); n.replaceWith(real); return seen; }; return JSON.stringify({ full: paint(real), plain: look({ ok: false, error: 'database is locked', shouldWarn: false }), long: look({ ok: false, error: 'database is locked', shouldWarn: true, lastReadAtMs: 1 }, '120px') }); })",
        );
        let looks: serde_json::Value = serde_json::from_str(looks.as_str().unwrap()).unwrap();
        let (full, plain, long) = (&looks["full"], &looks["plain"], &looks["long"]);
        assert_eq!(plain["kind"], "unread", "{looks}");
        assert_eq!(plain["title"], "Receipt store not checked", "{looks}");
        assert!(
            plain["height"].as_f64().unwrap() <= 24.0
                && plain["ink"] != full["ink"]
                && plain["fill"] != full["fill"],
            "the folded 'not checked' line is one plain line, not the nearly-full amber: {looks}"
        );
        assert_eq!(
            long["title"], "Receipt store nearly full, not checked now",
            "{looks}"
        );
        assert!(
            long["height"].as_f64().unwrap() <= 24.0
                && long["cut"] == true
                && long["overflow"] == "ellipsis"
                && long["wrap"] == "nowrap",
            "the longest title stays one line, cut short by an ellipsis: {looks}"
        );
        assert_eq!(
            probe(
                &tab,
                "document.querySelectorAll('#nativeReceiptNotice').length === 1 && document.getElementById('nativeReceiptNotice').dataset.kind === 'full'"
            ),
            true,
            "the real notice is back in its place"
        );
        tap(&tab, "#composeInput");
        wait(
            &tab,
            "document.getElementById('composer').dataset.sharedCollapsed === 'false'",
        );
    }
    // Shown means drawn inside the composer and on the screen, whole: not cut by either.
    let notice = "(() => { const n = document.getElementById('nativeReceiptNotice'), c = document.getElementById('composer'), i = document.getElementById('composeInput'), s = document.getElementById('sendBtn'); if (!n) return 'none'; const r = n.getBoundingClientRect(), b = c.getBoundingClientRect(), f = i.getBoundingClientRect(), g = s.getBoundingClientRect(); const onScreen = e => e.height > 0 && e.top >= -0.5 && e.bottom <= innerHeight + 0.5; return JSON.stringify({ inside: c.contains(n), shown: n.checkVisibility() && r.height > 0, field: onScreen(f) && f.height >= 20, send: onScreen(g), whole: r.top >= Math.max(0, b.top) - 0.5 && r.bottom <= Math.min(innerHeight, b.bottom) + 0.5 && r.left >= Math.max(0, b.left) - 0.5 && r.right <= Math.min(innerWidth, b.right) + 0.5, height: Math.round(r.height), kind: n.dataset.kind, text: n.innerText, tip: n.title }); })()";
    until(
        &tab,
        &format!("(() => {{ const g = {notice}; return g !== 'none' && JSON.parse(g).inside && JSON.parse(g).shown && JSON.parse(g).field && JSON.parse(g).send; }})()"),
        "the receipt notice to show inside native mode's composer",
        Duration::from_secs(10),
        notice,
    );
    let seen: serde_json::Value =
        serde_json::from_str(probe(&tab, notice).as_str().unwrap()).unwrap();
    assert_eq!(seen["kind"], "full", "{seen}");
    let text = seen["text"].as_str().unwrap();
    assert!(
        text.contains("Writes stop when full; see the Write menu"),
        "{text}"
    );
    assert!(
        seen["whole"] == true,
        "the notice is drawn whole, inside the composer and the screen: {seen}"
    );
    assert!(
        seen["tip"]
            .as_str()
            .unwrap()
            .contains("whoever runs this Monitor"),
        "{seen}"
    );
    if mobile {
        assert!(
            seen["height"].as_u64().unwrap() <= 90,
            "a short notice on a phone: {seen}"
        );
        // The longest notice, a warning the last read could not renew, drawn where the notice
        // is by the page's own module, is as short.
        let unread = eval(
            &tab,
            "import('/monitor-ui/native-menu.js').then(m => { const n = m.receiptNoticeNode(document, m.receiptNotice({ ok: false, error: 'database is locked', shouldWarn: true, lastReadAtMs: 1 })); document.getElementById('nativeReceiptNotice').after(n); const h = n.getBoundingClientRect().height, text = n.innerText; n.remove(); return JSON.stringify({ h, text }); })",
        );
        let unread: serde_json::Value = serde_json::from_str(unread.as_str().unwrap()).unwrap();
        assert!(
            unread["text"].as_str().unwrap().contains("not checked")
                && unread["h"].as_f64().unwrap() > 0.0
                && unread["h"].as_f64().unwrap() <= 90.0,
            "a short 'not checked' notice on a phone: {unread}"
        );
        // #s897: a squeezing keyboard and input-only mode still hide the notice. With the field
        // focused the visual viewport is shortened step by step, as a keyboard and Safari's bars
        // shorten it: wherever the composer is squeezed (the keyboard up and the composer
        // constrained, or input-only, which hides it with or without the keyboard) the notice is
        // not drawn, and anywhere else it is. The steps must meet all three states, or the check
        // proves nothing.
        tap(&tab, "#composeInput");
        wait(
            &tab,
            "document.activeElement === document.getElementById('composeInput')",
        );
        let state = "(() => { const c = document.getElementById('composer'), n = document.getElementById('nativeReceiptNotice'); return JSON.stringify({ keyboard: document.getElementById('sessionView').classList.contains('keyboard-up'), constrained: c.dataset.sharedConstrained === 'true', inputOnly: c.dataset.sharedInputOnly === 'true', shown: !!n && n.checkVisibility() && n.getBoundingClientRect().height > 0, height: visualViewport.height }); })()";
        let (mut open, mut squeezed, mut input_only) = (false, false, false);
        for share in [
            0.85, 0.7, 0.55, 0.45, 0.38, 0.32, 0.26, 0.2, 0.14, 0.08, 0.0,
        ] {
            eval(
                &tab,
                &format!("(() => {{ const h = Math.max(16, Math.round(innerHeight * {share})); Object.defineProperty(visualViewport, 'height', {{ configurable: true, get: () => h }}); visualViewport.dispatchEvent(new Event('resize')); return true; }})()"),
            );
            eval(&tab, harness::TWO_FRAMES);
            eval(&tab, harness::TWO_FRAMES);
            let at: serde_json::Value =
                serde_json::from_str(probe(&tab, state).as_str().unwrap()).unwrap();
            let squeeze =
                at["inputOnly"] == true || (at["keyboard"] == true && at["constrained"] == true);
            assert_eq!(
                at["shown"] == true,
                !squeeze,
                "the notice shows exactly where the composer is not squeezed: {at}"
            );
            open |= at["keyboard"] == true && !squeeze;
            squeezed |=
                at["keyboard"] == true && at["constrained"] == true && at["inputOnly"] == false;
            input_only |= at["inputOnly"] == true;
        }
        assert!(
            open && squeezed && input_only,
            "the steps met the keyboard up with room, a squeeze and input-only: {open} {squeezed} {input_only}"
        );
        eval(
            &tab,
            "(() => { delete visualViewport.height; document.activeElement.blur(); visualViewport.dispatchEvent(new Event('resize')); return true; })()",
        );
        wait(&tab, "(() => { const n = document.getElementById('nativeReceiptNotice'); return !document.getElementById('sessionView').classList.contains('keyboard-up') && !!n && n.checkVisibility(); })()");
        // The rest of the case is the server's and runs on the desktop.
        return;
    }

    // The status route serves the reading it kept and never reads the store itself: rows added
    // behind its back do not show in it. Only a native write the gateway answers reads the store
    // again. The Monitor's own minute clock also reads it, so a reading that moved between the
    // baseline and the two status reads is that clock, and the step starts over.
    let added = |from: u32| {
        let store =
            rusqlite::Connection::open(monitor.state.join("codex-gateway.sqlite3")).unwrap();
        store.busy_timeout(Duration::from_secs(5)).unwrap();
        store
            .execute(
                "WITH RECURSIVE n(k) AS (SELECT ?1 UNION ALL SELECT k+1 FROM n WHERE k<?1+4)
                INSERT INTO retired_actions SELECT 'later-' || k, 'hash' FROM n",
                [from],
            )
            .unwrap();
        store
            .query_row(
                "SELECT (SELECT count(*) FROM actions)+(SELECT count(*) FROM retired_actions)",
                [],
                |row| row.get::<_, i64>(0),
            )
            .unwrap()
    };
    let mut held = None;
    for attempt in 0..3 {
        let before = status_usage();
        let total = added(attempt * 5);
        let (a, b) = (status_usage(), status_usage());
        if a["observedAtMs"] == before["observedAtMs"]
            && b["observedAtMs"] == before["observedAtMs"]
        {
            held = Some((before, a, b, total));
            break;
        }
    }
    let (before, a, b, total) = held.expect(
        "the status's reading moved in each of three tries: the status route read the store",
    );
    assert_eq!(a["actionIdentities"], before["actionIdentities"], "{a}");
    assert_eq!(b["actionIdentities"], before["actionIdentities"], "{b}");
    assert_ne!(
        before["actionIdentities"],
        serde_json::json!(total),
        "rows were added behind the status route's back"
    );
    let sent_at = eval(&tab, "Date.now()").as_f64().unwrap();
    // Any native write the gateway answers, here one it refuses for its empty body.
    let code = eval(
        &tab,
        "fetch('/api/codex/open', { method: 'POST', credentials: 'same-origin', headers: { 'Content-Type': 'application/json' }, body: '{}' }).then(r => r.status)",
    );
    assert_ne!(
        code,
        serde_json::json!(404),
        "the gateway answered the write"
    );
    let after = status_usage();
    assert_eq!(
        after["actionIdentities"],
        serde_json::json!(total),
        "the write read the store again: {after}"
    );
    assert!(
        after["observedAtMs"].as_f64().unwrap() >= sent_at - 1.0,
        "{after}"
    );
}
