use awake_core::json::{self, Value};
use awake_core::macos::{cf_message_port_exists, cf_message_port_send};
use awake_core::policy::{AgentSetting, ControlCommand, DurationChoice};
use awake_core::{APP_VERSION, control_name};
use std::process::{Command, exit};
use std::thread;
use std::time::Duration;

fn output(val: Value, code: i32) -> ! {
    println!("{}", val.to_json_string());
    exit(code);
}

fn fail(reason: &str, code: i32, kind: &str) -> ! {
    let error_code = match code {
        64 => "INVALID_ARGUMENTS",
        69 => "APP_UNREACHABLE",
        _ => kind,
    };
    let mut m = Value::obj();
    m.insert("ok".into(), Value::Bool(false));
    m.insert("error".into(), Value::Str(reason.to_string()));
    m.insert("errorCode".into(), Value::Str(error_code.to_string()));
    output(Value::Object(m), code);
}

fn schema_value() -> Value {
    let mut commands = Value::obj();
    for (k, v) in [
        ("config", "Read operational settings without launching Awake."),
        ("config set <key> <value>", "Persist one authorized setting. See settings. Closed-mode changes require idle. Start-on-power can start a session immediately."),
        ("duration <duration>", "Reset shared timer from now and save preset. May shorten a session. Unplug and battery limits still apply."),
        ("start <duration> --lid-open", "Requires a running app, open lid and closed-mode off. Does not protect lid closure."),
        ("update check", "Check GitHub and return availableVersion or null. Does not install."),
        ("status", "Read live state. Does not launch Awake."),
        ("preflight", "Read status and fail unless readyToCloseLid. Does not renew protection."),
        ("start <duration>", "Start only if idle. Requires closed-lid mode."),
        ("ensure <duration>", "Start or extend from now. Never poll this. Automatic sessions cannot extend."),
        ("display on|off", "Save the closed-lid display preference with permission. On prevents idle display sleep and tries to dim a lone built-in panel."),
        ("stop", "Shared session. Requires authorization. May sleep immediately if closed."),
        ("version", "CLI version"),
        ("schema", "Command contract"),
    ] {
        commands.insert(k.into(), Value::Str(v.into()));
    }

    let mut settings = Value::obj();
    for key in AgentSetting::ALL {
        let vals: Vec<Value> = key.values().iter().map(|s| Value::Str((*s).into())).collect();
        settings.insert(key.as_str().into(), Value::Array(vals));
    }

    let durations: Vec<Value> = DurationChoice::ALL
        .iter()
        .map(|d| Value::Str(d.cli_name().into()))
        .collect();

    let mut fields = Value::obj();
    for (k, v) in [
        ("config", "Operational settings keyed by CLI names. Booleans except numeric battery-cutoff."),
        ("loginApprovalRequired", "bool: macOS approval pending for launch at login."),
        ("installedVersion", "App version"),
        ("availableVersion", "Cached stable update version or null"),
        ("checkingForUpdates", "bool: update check in progress"),
        ("lastUpdateCheckSucceeded", "bool or null before first check this launch"),
        ("ok", "bool: command succeeded"),
        ("active", "bool: session exists"),
        ("origin", "manual (UI or CLI) or plugged (automatic). Absent when idle."),
        ("endsAt", "ISO 8601 or null for no timer. Battery cutoff still applies."),
        ("startedBy", "menu, cli or automatic. The session is shared across callers."),
        ("stopConditions", "Active session limits: batteryCutoff, timer and/or unplug."),
        ("lastStopReason", "Most recent stop in this app run, when idle."),
        ("helperConfirmationAgeSeconds", "Whole seconds since last successful hold, or null."),
        ("thermalState", "nominal, fair, serious, critical or unknown. Serious and critical block preflight."),
        ("amphetamineRunning", "bool: app detected, not evidence of an active override."),
        ("nextSteps", "string[]: guidance in blockers order."),
        ("sleepDisabled", "bool or null: system override, regardless of owner"),
        ("protected", "bool: active closed-lid session with recent helper confirmation and live override"),
        ("readyToCloseLid", "bool: protected, lid open, power and timer valid. No guarantee of GUI access."),
        ("blockers", "string[]: current reasons closure is not ready"),
        ("batteryPercent", "int or null"),
        ("batteryCutoff", "int percent"),
        ("externalPower", "bool"),
        ("lidClosed", "bool or null"),
        ("closedMode", "bool: closed-lid preference"),
        ("lidAction", "sleepDisplay or nothing. Locking follows macOS settings."),
        ("keepDisplayAwake", "bool: saved preference"),
        ("displayAssertion", "bool: actual display hold"),
        ("lastDimStatus", "idle, pending, fading, confirmed, skipped, cancelled or unconfirmed"),
    ] {
        fields.insert(k.into(), Value::Str(v.into()));
    }

    let mut exit_codes = Value::obj();
    exit_codes.insert("0".into(), "success".into());
    exit_codes.insert("1".into(), "failed or blocked".into());
    exit_codes.insert("64".into(), "usage".into());
    exit_codes.insert("69".into(), "app unreachable".into());

    let mut root = Value::obj();
    root.insert("ok".into(), true.into());
    root.insert("version".into(), APP_VERSION.into());
    root.insert("schemaVersion".into(), 2i64.into());
    root.insert(
        "launchesApp".into(),
        Value::Array(vec!["start <duration>".into(), "ensure <duration>".into()]),
    );
    root.insert("commands".into(), Value::Object(commands));
    root.insert("settings".into(), Value::Object(settings));
    root.insert("durations".into(), Value::Array(durations));
    root.insert("fields".into(), Value::Object(fields));
    root.insert("exitCodes".into(), Value::Object(exit_codes));
    Value::Object(root)
}

fn main() {
    let raw: Vec<String> = std::env::args().skip(1).collect();
    let has_json = raw.iter().any(|a| a == "--json");
    let args: Vec<&str> = raw
        .iter()
        .filter(|a| a.as_str() != "--json")
        .map(String::as_str)
        .collect();

    let help = matches!(args.as_slice(), ["--help"] | ["help"] | ["-h"]);
    if matches!(args.as_slice(), ["version"] | ["--version"]) {
        let mut m = Value::obj();
        m.insert("ok".into(), true.into());
        m.insert("version".into(), APP_VERSION.into());
        output(Value::Object(m), 0);
    }

    if args.as_slice() == ["schema"] || (help && has_json) {
        output(schema_value(), 0);
    }

    if help {
        println!(
            "awake config                   Read settings as JSON
awake config set <key> <value> Save a setting with permission
awake duration 30m             Reset active timer from now, even if shorter
awake start 2h --lid-open      Start with closed-mode off and lid open
awake update check             Check for updates without installing
On/off settings: closed-mode, display-sleep-prevention, start-on-power,
                 launch-at-login, hide-when-inactive, auto-update-checks
battery-cutoff: 5, 10, 15, 20, 25, 30
awake status                   Check session and closed-lid status
awake preflight                Check lid readiness without starting or extending
awake schema | version         JSON contract or CLI version
awake start 12h                Start a closed-lid session if none is running
awake ensure 12h               Start or extend a session to at least 12 hours
awake display on|off           Set display sleep prevention with the lid closed
awake stop                     End the shared session
Only closed-lid start and ensure can launch Awake. Other live commands require it to be running.
Durations: 30m 1h 2h 4h 8h 12h forever
Display on tries to dim a lone built-in screen to 0% at lid close. Raise brightness manually on reopen.
Forever removes the timer. The battery cutoff still applies.
Before closing the lid, require awake preflight to succeed.
All agents share one session. Only stop it with permission. Your Mac may sleep if the lid is closed."
        );
        return;
    }

    let preflight = args.as_slice() == ["preflight"];
    let request: Vec<&str> = if preflight { vec!["status"] } else { args };
    let Some(command) = ControlCommand::parse(&request) else {
        fail("Invalid arguments. Run awake --help.", 64, "INVALID_ARGUMENTS");
    };

    let name = control_name();
    if !cf_message_port_exists(&name) {
        if !command.may_launch_app() {
            fail(
                "Can’t reach Awake. Open the app, then run awake status.",
                69,
                "APP_UNREACHABLE",
            );
        }
        let status = Command::new("/usr/bin/open")
            .args(["-g", "/Applications/Awake.app"])
            .status();
        if status.is_err() {
            fail(
                "Couldn’t open /Applications/Awake.app. Check that Awake is installed.",
                1,
                "REQUEST_FAILED",
            );
        }
        let mut connected = false;
        for _ in 0..60 {
            thread::sleep(Duration::from_millis(100));
            if cf_message_port_exists(&name) {
                connected = true;
                break;
            }
        }
        if !connected {
            fail(
                "Can’t reach Awake. Run awake status in the same macOS login session as the app.",
                69,
                "APP_UNREACHABLE",
            );
        }
    }

    let send = |text: &str| -> Value {
        let Some(bytes) = cf_message_port_send(&name, text.as_bytes(), 2.0, 4.0) else {
            fail(
                "Awake did not respond. Run awake status before retrying.",
                1,
                "REQUEST_FAILED",
            );
        };
        let Ok(s) = std::str::from_utf8(&bytes) else {
            fail(
                "Awake did not respond. Run awake status before retrying.",
                1,
                "REQUEST_FAILED",
            );
        };
        match json::parse(s) {
            Ok(v) if v.as_object().is_some() => v,
            _ => fail(
                "Awake did not respond. Run awake status before retrying.",
                1,
                "REQUEST_FAILED",
            ),
        }
    };

    let mut result = send(&request.join(" "));
    let action = result.get("action").cloned();

    if command == ControlCommand::UpdateCheck && result.get("ok").and_then(Value::as_bool) == Some(true) {
        for _ in 0..100 {
            if result.get("checkingForUpdates").and_then(Value::as_bool) != Some(true) {
                break;
            }
            thread::sleep(Duration::from_millis(200));
            result = send("status");
        }
        if let Some(map) = result.as_object_mut() {
            if let Some(act) = &action {
                map.insert("action".into(), act.clone());
            }
            if map.get("checkingForUpdates").and_then(Value::as_bool) != Some(false)
                || map.get("lastUpdateCheckSucceeded").and_then(Value::as_bool) != Some(true)
            {
                map.insert("ok".into(), false.into());
                map.insert("errorCode".into(), "UPDATE_CHECK_FAILED".into());
                map.insert(
                    "error".into(),
                    "Couldn’t verify the latest release. Any cached offer may be stale.".into(),
                );
            }
        }
    }

    let ok_now = result.get("ok").and_then(Value::as_bool) == Some(true);
    let closed_mode = result.get("closedMode").and_then(Value::as_bool) == Some(true);
    let active = result.get("active").and_then(Value::as_bool) == Some(true);
    if ok_now && command.needs_confirmation(closed_mode, active) {
        let poll = if result.get("config").is_none() {
            "status"
        } else {
            "config"
        };
        for _ in 0..60 {
            if result.get("protected").and_then(Value::as_bool) == Some(true)
                || result.get("active").and_then(Value::as_bool) != Some(true)
            {
                break;
            }
            thread::sleep(Duration::from_millis(200));
            result = send(poll);
        }
        if let Some(map) = result.as_object_mut() {
            if let Some(act) = &action {
                map.insert("action".into(), act.clone());
            }
            if map.get("protected").and_then(Value::as_bool) != Some(true) {
                map.insert("ok".into(), false.into());
                map.entry("error".into()).or_insert_with(|| {
                    "Couldn’t confirm closed-lid mode. Keep the lid open.".into()
                });
            }
        }
    }

    if command == ControlCommand::Stop
        && result.get("action").and_then(Value::as_str) == Some("stopped")
        && result.get("closedMode").and_then(Value::as_bool) == Some(true)
    {
        for _ in 0..30 {
            if result.get("sleepDisabled").and_then(Value::as_bool) == Some(false) {
                break;
            }
            thread::sleep(Duration::from_millis(100));
            result = send("status");
        }
        if let Some(map) = result.as_object_mut() {
            if let Some(act) = &action {
                map.insert("action".into(), act.clone());
            }
            if map.get("sleepDisabled").and_then(Value::as_bool) != Some(false) {
                map.insert("ok".into(), false.into());
                map.insert(
                    "error".into(),
                    "Couldn’t confirm that normal sleep resumed. Run awake status and check sleepDisabled.".into(),
                );
            }
        }
    }

    if preflight {
        if let Some(map) = result.as_object_mut() {
            map.insert("action".into(), "preflight".into());
            if map.get("readyToCloseLid").and_then(Value::as_bool) != Some(true) {
                map.insert("ok".into(), false.into());
                map.insert("errorCode".into(), "NOT_READY".into());
                let first_step = map
                    .get("nextSteps")
                    .and_then(Value::as_array)
                    .and_then(|arr| arr.first())
                    .and_then(Value::as_str)
                    .unwrap_or("Check blockers and run awake status.")
                    .to_string();
                map.insert("error".into(), Value::Str(first_step));
            }
        }
    }

    let final_ok = result.get("ok").and_then(Value::as_bool) == Some(true);
    if !final_ok {
        if let Some(map) = result.as_object_mut() {
            map.entry("errorCode".into())
                .or_insert_with(|| "COMMAND_FAILED".into());
        }
    }
    output(result, if final_ok { 0 } else { 1 });
}
