use awake_core::json::Value;
use awake_core::macos::xpc::GuardClient;
use awake_core::macos::{
    DisplayHold, SleepAssertion, built_in_only, has_external_display, lid_closed, read_power,
    request_display_sleep, sleep_disabled,
};
use awake_core::policy::{
    AgentSetting, ControlCommand, DisplayPolicy, DurationChoice, LeaseTiming, LidReadiness,
    PendingDisplaySleep, Power, Session, SessionOrigin, ThermalPressure,
};
use awake_core::updates::AwakeRelease;
use awake_core::{
    APP_VERSION, SERVICE_NAME, format_iso8601_utc, format_local_short_time, monotonic_secs,
    unix_now_secs,
};
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, ProtocolObject};
use objc2::msg_send;
use objc2_app_kit::{NSRunningApplication, NSWorkspace};
use objc2_foundation::{
    NSActivityOptions, NSBundle, NSObjectProtocol, NSProcessInfo, NSString, NSURL, NSUserDefaults,
};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;

#[link(name = "ServiceManagement", kind = "framework")]
unsafe extern "C" {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoginStatus {
    NotRegistered,
    Enabled,
    RequiresApproval,
    NotFound,
}

fn sm_app_service_status() -> LoginStatus {
    unsafe {
        let Some(cls) = AnyClass::get(c"SMAppService") else {
            return LoginStatus::NotFound;
        };
        let main_app: *mut AnyObject = msg_send![cls, mainAppService];
        if main_app.is_null() {
            return LoginStatus::NotFound;
        }
        let raw: isize = msg_send![main_app, status];
        match raw {
            0 => LoginStatus::NotRegistered,
            1 => LoginStatus::Enabled,
            2 => LoginStatus::RequiresApproval,
            _ => LoginStatus::NotFound,
        }
    }
}

fn sm_app_service_set(enabled: bool) -> Result<(), String> {
    unsafe {
        let Some(cls) = AnyClass::get(c"SMAppService") else {
            return Err("ServiceManagement unavailable.".into());
        };
        let main_app: *mut AnyObject = msg_send![cls, mainAppService];
        if main_app.is_null() {
            return Err("ServiceManagement unavailable.".into());
        }
        let mut err: *mut AnyObject = std::ptr::null_mut();
        let ok: bool = if enabled {
            msg_send![main_app, registerAndReturnError: &mut err]
        } else {
            msg_send![main_app, unregisterAndReturnError: &mut err]
        };
        if ok {
            Ok(())
        } else if !err.is_null() {
            let desc: *mut NSString = msg_send![err, localizedDescription];
            if !desc.is_null() {
                Err((*desc).to_string())
            } else {
                Err("Couldn’t update login item.".into())
            }
        } else {
            Err("Couldn’t update login item.".into())
        }
    }
}

pub enum AsyncEvent {
    ProbeResult {
        link_id: u64,
        result: Result<String, ()>,
    },
    HoldResult {
        req_id: u64,
        seconds: f64,
        result: Result<String, ()>,
    },
    DimDone(i32),
    DisplaySleepDone(bool),
    UpdateCheckDone {
        manual: bool,
        result: Result<Option<String>, ()>,
    },
}

struct PanelDimmer {
    child: Option<Child>,
    stdin: Option<ChildStdin>,
}

impl PanelDimmer {
    fn new() -> Self {
        Self {
            child: None,
            stdin: None,
        }
    }

    fn cancel(&mut self) {
        self.stdin = None;
        if let Some(mut child) = self.child.take() {
            let _ = child.try_wait();
        }
    }

    fn start(&mut self, tx: Sender<AsyncEvent>) {
        if self.child.is_some() {
            return;
        }
        let Ok(exe) = std::env::current_exe() else {
            let _ = tx.send(AsyncEvent::DimDone(2));
            return;
        };
        let Ok(mut child) = Command::new(exe)
            .arg("--dim-closed-panel")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        else {
            let _ = tx.send(AsyncEvent::DimDone(2));
            return;
        };
        let stdin = child.stdin.take();
        self.stdin = stdin;
        thread::spawn(move || {
            let code = child
                .wait()
                .ok()
                .and_then(|s| s.code())
                .unwrap_or(2);
            let _ = tx.send(AsyncEvent::DimDone(code));
        });
    }
}

pub struct AwakeModel {
    tx: Sender<AsyncEvent>,
    rx: Receiver<AsyncEvent>,

    link: Option<std::sync::Arc<GuardClient>>,
    link_id: u64,
    next_id: u64,

    system_assertion: Option<SleepAssertion>,
    activity: Option<Retained<ProtocolObject<dyn NSObjectProtocol>>>,
    display_hold: DisplayHold,
    dimmer: PanelDimmer,

    pub session: Option<Session>,
    pub started_by: String,
    pub last_stop_reason: Option<String>,
    pub thermal: ThermalPressure,
    last_ac: Option<bool>,
    was_closed: bool,
    request_id: Option<u64>,
    timing: LeaseTiming,
    pending_sleep: PendingDisplaySleep,

    pub verified: bool,
    startup_deadline: Option<f64>,
    pub showing_startup: bool,
    pub dim_status: &'static str,
    pub display_held: bool,
    pub requesting_display: bool,

    pub helper_ready: bool,
    pub info: String,
    pub power: Power,
    pub external_display: bool,
    pub show_details: bool,
    pub login: bool,
    pub manual_reveal: bool,

    // Persisted preferences
    pub duration: DurationChoice,
    pub closed_mode: bool,
    pub keep_display: bool,
    pub automatic: bool,
    pub cutoff: i32,
    pub hide: bool,
    pub use_awake_accent: bool,

    // Updates
    pub installed_version: String,
    pub monthly_updates: bool,
    pub available_version: Option<String>,
    pub checking_updates: bool,
    pub last_update_succeeded: Option<bool>,
    pub update_feedback: Option<String>,
    feedback_clear_at: Option<f64>,
    checking_label_at: Option<f64>,
    next_update_check: f64,
    manual_update_check: bool,
    pub install_error: Option<String>,
}

impl AwakeModel {
    pub fn new() -> Self {
        let (tx, rx) = mpsc::channel();
        let prefs = NSUserDefaults::standardUserDefaults();

        let duration_raw = prefs.integerForKey(&NSString::from_str("duration")) as i32;
        let has_duration = prefs.objectForKey(&NSString::from_str("duration")).is_some();
        let duration = if has_duration {
            DurationChoice::from_raw(duration_raw).unwrap_or(DurationChoice::Half)
        } else {
            DurationChoice::Forever
        };

        let closed_mode = if prefs.objectForKey(&NSString::from_str("lid")).is_some() {
            prefs.boolForKey(&NSString::from_str("lid"))
        } else {
            true
        };

        let saved_keep = prefs.boolForKey(&NSString::from_str("keepDisplay"));
        let legacy_action = prefs
            .stringForKey(&NSString::from_str("lidAction"))
            .map(|s| s.to_string());
        let keep_display =
            DisplayPolicy::initial_display(saved_keep, legacy_action.as_deref());
        if legacy_action.is_some() {
            prefs.setBool_forKey(keep_display, &NSString::from_str("keepDisplay"));
            prefs.removeObjectForKey(&NSString::from_str("lidAction"));
        }

        let automatic = prefs.boolForKey(&NSString::from_str("auto"));
        let cutoff = if prefs.objectForKey(&NSString::from_str("limit")).is_some() {
            Power::cutoff_for(prefs.integerForKey(&NSString::from_str("limit")) as i32)
        } else {
            20
        };
        let hide = prefs.boolForKey(&NSString::from_str("hide"));
        let use_awake_accent =
            if prefs.objectForKey(&NSString::from_str("useAwakeAccent")).is_some() {
                prefs.boolForKey(&NSString::from_str("useAwakeAccent"))
            } else {
                true
            };
        let monthly_updates =
            if prefs.objectForKey(&NSString::from_str("checkMonthly")).is_some() {
                prefs.boolForKey(&NSString::from_str("checkMonthly"))
            } else {
                true
            };

        let installed_version = Self::bundle_version();
        let cached_avail = prefs
            .stringForKey(&NSString::from_str("availableVersion"))
            .map(|s| s.to_string());
        let available_version = cached_avail.filter(|c| {
            matches!(
                (
                    AwakeRelease::components(c),
                    AwakeRelease::components(&installed_version)
                ),
                (Some(cand), Some(curr)) if cand > curr
            )
        });

        let next_update_check = prefs.doubleForKey(&NSString::from_str("nextUpdateCheckTs"));

        Self {
            tx,
            rx,
            link: None,
            link_id: 0,
            next_id: 1,
            system_assertion: None,
            activity: None,
            display_hold: DisplayHold::new(),
            dimmer: PanelDimmer::new(),
            session: None,
            started_by: "menu".into(),
            last_stop_reason: None,
            thermal: Self::read_thermal(),
            last_ac: None,
            was_closed: lid_closed().unwrap_or(false),
            request_id: None,
            timing: LeaseTiming::default(),
            pending_sleep: PendingDisplaySleep::default(),
            verified: false,
            startup_deadline: None,
            showing_startup: false,
            dim_status: "idle",
            display_held: false,
            requesting_display: false,
            helper_ready: false,
            info: String::new(),
            power: read_power(),
            external_display: has_external_display(),
            show_details: false,
            login: sm_app_service_status() == LoginStatus::Enabled,
            manual_reveal: false,
            duration,
            closed_mode,
            keep_display,
            automatic,
            cutoff,
            hide,
            use_awake_accent,
            installed_version,
            monthly_updates,
            available_version,
            checking_updates: false,
            last_update_succeeded: None,
            update_feedback: None,
            feedback_clear_at: None,
            checking_label_at: None,
            next_update_check,
            manual_update_check: false,
            install_error: None,
        }
    }

    fn bundle_version() -> String {
        let bundle = NSBundle::mainBundle();
        if let Some(dict) = bundle.infoDictionary() {
            if let Some(val) = dict.objectForKey(&NSString::from_str("CFBundleShortVersionString"))
            {
                if let Ok(s) = val.downcast::<NSString>() {
                    return s.to_string();
                }
            }
        }
        APP_VERSION.to_string()
    }

    fn read_thermal() -> ThermalPressure {
        let raw = NSProcessInfo::processInfo().thermalState().0;
        ThermalPressure::from_ns_raw(raw)
    }

    fn amphetamine_running() -> bool {
        let apps = NSRunningApplication::runningApplicationsWithBundleIdentifier(
            &NSString::from_str("com.if.Amphetamine"),
        );
        !apps.is_empty()
    }

    fn next_token(&mut self) -> u64 {
        self.next_id += 1;
        self.next_id
    }

    pub fn active(&self) -> bool {
        self.session.is_some()
    }

    pub fn needs_power(&self) -> bool {
        self.power.low(self.cutoff)
    }

    pub fn selected_duration(&self) -> DurationChoice {
        self.session.map(|s| s.duration).unwrap_or(self.duration)
    }

    pub fn should_hide_icon(&self) -> bool {
        self.hide && !self.active() && !self.manual_reveal && self.info.is_empty()
    }

    pub fn title(&self) -> &'static str {
        if !self.active() {
            return "Awake";
        }
        if !self.closed_mode {
            return "Keep the lid open";
        }
        if self.verified {
            return "Closed-lid mode on";
        }
        if self.showing_startup {
            "Keep lid open"
        } else {
            "Awake"
        }
    }

    pub fn subtitle(&self) -> String {
        if let Some(session) = self.session {
            if !self.closed_mode || self.verified || self.showing_startup {
                let end = match session.end {
                    Some(ts) => format!("Until {}", format_local_short_time(ts)),
                    None => "Indefinitely".to_string(),
                };
                if session.origin == SessionOrigin::Manual && session.end.is_none() && !self.power.ac
                {
                    return format!("Stops at {}%", self.cutoff);
                }
                if session.origin != SessionOrigin::Plugged {
                    return end;
                }
                return if session.end.is_none() {
                    "While plugged in".to_string()
                } else {
                    format!("{end} or until unplugged")
                };
            }
        }
        if self.needs_power() {
            return "Plug in to start a session".to_string();
        }
        if self.power.ac {
            "Connected to power".to_string()
        } else if let Some(p) = self.power.percent {
            format!("Battery · {p}%")
        } else {
            "Ready".to_string()
        }
    }

    pub fn launch(&mut self) {
        self.login = sm_app_service_status() == LoginStatus::Enabled;
        self.was_closed = lid_closed().unwrap_or(false);
        self.tick(false);
        self.maybe_schedule_update_check();
    }

    pub fn opened(&mut self) {
        self.power = read_power();
        self.external_display = has_external_display();
        self.login = sm_app_service_status() == LoginStatus::Enabled;
        if !self.active() && self.closed_mode {
            self.probe();
        }
    }

    pub fn set_selected_duration(&mut self, choice: DurationChoice) {
        if choice == self.selected_duration() {
            return;
        }
        self.duration = choice;
        NSUserDefaults::standardUserDefaults()
            .setInteger_forKey(choice.raw_value() as isize, &NSString::from_str("duration"));
        if let Some(running) = self.session {
            self.session = Some(running.retimed(choice, unix_now_secs()));
            self.tick(true);
        }
    }

    pub fn set_closed_mode(&mut self, on: bool) {
        self.closed_mode = on;
        NSUserDefaults::standardUserDefaults()
            .setBool_forKey(on, &NSString::from_str("lid"));
        if on {
            self.probe();
        }
    }

    pub fn set_keep_display(&mut self, on: bool) {
        self.keep_display = on;
        NSUserDefaults::standardUserDefaults()
            .setBool_forKey(on, &NSString::from_str("keepDisplay"));
        self.pending_sleep
            .update(self.was_closed, self.sleep_on_close(), false);
        self.reconcile_display();
    }

    pub fn set_automatic(&mut self, on: bool) {
        self.automatic = on;
        NSUserDefaults::standardUserDefaults()
            .setBool_forKey(on, &NSString::from_str("auto"));
        if on {
            self.last_ac = Some(false);
            self.tick(false);
        } else if self.session.is_some_and(|s| s.origin == SessionOrigin::Plugged) {
            self.stop("Automatic start turned off");
        }
    }

    pub fn set_cutoff(&mut self, value: i32) {
        let clamped = Power::cutoff_for(value);
        self.cutoff = clamped;
        NSUserDefaults::standardUserDefaults()
            .setInteger_forKey(clamped as isize, &NSString::from_str("limit"));
        self.tick(true);
    }

    pub fn set_hide(&mut self, on: bool) {
        self.hide = on;
        NSUserDefaults::standardUserDefaults()
            .setBool_forKey(on, &NSString::from_str("hide"));
    }

    pub fn set_use_awake_accent(&mut self, on: bool) {
        self.use_awake_accent = on;
        NSUserDefaults::standardUserDefaults()
            .setBool_forKey(on, &NSString::from_str("useAwakeAccent"));
    }

    pub fn set_monthly_updates(&mut self, on: bool) {
        self.monthly_updates = on;
        NSUserDefaults::standardUserDefaults()
            .setBool_forKey(on, &NSString::from_str("checkMonthly"));
        self.maybe_schedule_update_check();
    }

    pub fn set_login(&mut self, on: bool) {
        match sm_app_service_set(on) {
            Ok(()) => {
                self.info = if sm_app_service_status() == LoginStatus::RequiresApproval {
                    "Allow Awake in System Settings → Login Items & Extensions.".into()
                } else {
                    String::new()
                };
            }
            Err(e) => {
                self.info = e;
            }
        }
        self.login = sm_app_service_status() == LoginStatus::Enabled;
    }

    pub fn open_update_download(&mut self) {
        if self.active() || lid_closed() != Some(false) {
            self.install_error =
                Some("Open the lid and stop the session before updating.".into());
            return;
        }
        self.install_error = None;
        if let Some(ref ver) = self.available_version {
            if let Some(url_str) = AwakeRelease::package_url(ver) {
                if let Some(url) = NSURL::URLWithString(&NSString::from_str(&url_str)) {
                    NSWorkspace::sharedWorkspace().openURL(&url);
                }
            }
        }
    }

    pub fn check_for_updates(&mut self, manual: bool) {
        if manual {
            self.install_error = None;
            if !self.manual_update_check {
                self.manual_update_check = true;
                self.checking_label_at = Some(monotonic_secs() + 0.45);
                self.feedback_clear_at = None;
            }
        }
        if self.checking_updates {
            return;
        }
        self.checking_updates = true;
        let installed = self.installed_version.clone();
        let tx = self.tx.clone();
        thread::spawn(move || {
            let result = AwakeRelease::fetch_sync(&installed);
            let _ = tx.send(AsyncEvent::UpdateCheckDone { manual, result });
        });
    }

    fn maybe_schedule_update_check(&mut self) {
        if !self.monthly_updates {
            return;
        }
        let now = unix_now_secs();
        if self.next_update_check <= now {
            self.check_for_updates(false);
        }
    }

    fn wants_display(&self) -> bool {
        DisplayPolicy::hold(
            self.active(),
            self.closed_mode,
            self.keep_display,
            self.was_closed,
        )
    }

    fn sleep_on_close(&self) -> bool {
        self.closed_mode && !self.keep_display
    }

    fn reconcile_display(&mut self) {
        let wanted = self.wants_display();
        if !wanted {
            self.dimmer.cancel();
            if matches!(self.dim_status, "pending" | "fading") {
                self.dim_status = "cancelled";
            }
        }
        if !self.display_hold.update(wanted) {
            self.info = if wanted {
                "Couldn’t keep the screen on while idle.".into()
            } else {
                "The screen may stay on while idle.".into()
            };
        }
        self.display_held = self.display_hold.held();
    }

    fn dim_if_ready(&mut self) {
        if self.dim_status != "pending"
            || !self.wants_display()
            || !self.display_held
            || !self.verified
        {
            return;
        }
        if lid_closed() != Some(true) || sleep_disabled() != Some(true) || !built_in_only() {
            self.dim_status = "skipped";
            return;
        }
        self.dim_status = "fading";
        self.dimmer.start(self.tx.clone());
    }

    fn sleep_display_on_lid_close(&mut self) {
        if !self.pending_sleep.consume(self.verified) || self.requesting_display {
            return;
        }
        if !self.active()
            || !self.sleep_on_close()
            || !self.verified
            || self.display_held
            || lid_closed() != Some(true)
            || !built_in_only()
        {
            return;
        }
        self.requesting_display = true;
        let tx = self.tx.clone();
        thread::spawn(move || {
            let ok = request_display_sleep();
            let _ = tx.send(AsyncEvent::DisplaySleepDone(ok));
        });
    }

    pub fn drain_events(&mut self) -> bool {
        let mut changed = false;
        let now_mono = monotonic_secs();

        if let Some(deadline) = self.startup_deadline {
            if now_mono >= deadline && self.active() && !self.verified {
                self.startup_deadline = None;
                self.showing_startup = true;
                changed = true;
            }
        }
        if let Some(t) = self.checking_label_at {
            if now_mono >= t && self.checking_updates {
                self.checking_label_at = None;
                self.update_feedback = Some("Checking…".into());
                changed = true;
            }
        }
        if let Some(t) = self.feedback_clear_at {
            if now_mono >= t {
                self.feedback_clear_at = None;
                self.update_feedback = None;
                changed = true;
            }
        }

        while let Ok(ev) = self.rx.try_recv() {
            changed = true;
            match ev {
                AsyncEvent::ProbeResult { link_id, result } => {
                    if self.link_id != link_id {
                        continue;
                    }
                    match result {
                        Ok(status) => {
                            self.helper_ready = status == "Ready";
                            if !self.helper_ready {
                                self.info = status;
                            }
                        }
                        Err(()) => {
                            self.helper_ready = false;
                            if !self.active() {
                                self.link = None;
                            }
                        }
                    }
                }
                AsyncEvent::HoldResult {
                    req_id,
                    seconds,
                    result,
                } => {
                    if self.request_id != Some(req_id) {
                        continue;
                    }
                    self.request_id = None;
                    match result {
                        Ok(msg) if msg.is_empty() => {
                            self.timing.confirmed(monotonic_secs(), seconds);
                            if self.timing.refresh_queued {
                                self.renew();
                                continue;
                            }
                            self.verified = true;
                            self.startup_deadline = None;
                            self.showing_startup = false;
                            self.helper_ready = true;
                            self.dim_if_ready();
                            self.sleep_display_on_lid_close();
                        }
                        Ok(msg) => {
                            self.fail(&msg);
                        }
                        Err(()) => {
                            self.helper_ready = false;
                            self.fail(
                                "Keep the lid open. Run the Awake installer to reinstall the helper.",
                            );
                        }
                    }
                }
                AsyncEvent::DimDone(code) => {
                    self.dimmer.cancel();
                    self.dim_status = match code {
                        0 => "confirmed",
                        3 => "cancelled",
                        _ => "unconfirmed",
                    };
                    if code != 0 && code != 3 {
                        self.info = "Couldn’t confirm zero brightness.".into();
                    }
                }
                AsyncEvent::DisplaySleepDone(ok) => {
                    self.requesting_display = false;
                    if !ok {
                        self.info = "Couldn’t turn off the screen. Lock your Mac before leaving it unattended.".into();
                    }
                }
                AsyncEvent::UpdateCheckDone { manual, result } => {
                    self.checking_updates = false;
                    self.checking_label_at = None;
                    let prefs = NSUserDefaults::standardUserDefaults();
                    let success = match result {
                        Ok(avail) => {
                            self.available_version = avail.clone();
                            match avail {
                                Some(ref v) => unsafe {
                                    prefs.setObject_forKey(
                                        Some(&NSString::from_str(v)),
                                        &NSString::from_str("availableVersion"),
                                    )
                                },
                                None => prefs.removeObjectForKey(&NSString::from_str(
                                    "availableVersion",
                                )),
                            }
                            true
                        }
                        Err(()) => false,
                    };
                    self.last_update_succeeded = Some(success);
                    if manual || self.manual_update_check {
                        self.update_feedback = if success {
                            if self.available_version.is_none() {
                                Some("You’re up to date".into())
                            } else {
                                None
                            }
                        } else {
                            Some("Check failed. Try again.".into())
                        };
                        if self.update_feedback.is_some() {
                            self.feedback_clear_at = Some(monotonic_secs() + 3.0);
                        }
                    }
                    self.manual_update_check = false;
                    let delay = if success { 30.0 * 86400.0 } else { 86400.0 };
                    self.next_update_check = unix_now_secs() + delay;
                    prefs.setDouble_forKey(
                        self.next_update_check,
                        &NSString::from_str("nextUpdateCheckTs"),
                    );
                }
            }
        }
        changed
    }

    pub fn tick(&mut self, force: bool) {
        let now_unix = unix_now_secs();
        self.thermal = Self::read_thermal();
        let current = read_power();
        self.power = current;
        let plug = current.ac && self.last_ac != Some(true);
        self.last_ac = Some(current.ac);

        let closed = lid_closed().unwrap_or(self.was_closed);
        let just_closed = closed && !self.was_closed;
        self.was_closed = closed;

        if self.automatic && plug && !self.active() {
            self.start(SessionOrigin::Plugged, None);
        }

        let Some(session) = self.session else {
            self.maybe_schedule_update_check();
            return;
        };

        if let Some(reason) = session.stop_reason(current, self.cutoff, now_unix) {
            self.stop(reason);
            return;
        }

        self.reconcile_display();
        if just_closed && self.wants_display() {
            self.dim_status = "pending";
        }
        self.dim_if_ready();
        self.pending_sleep
            .update(closed, self.sleep_on_close(), just_closed);
        self.sleep_display_on_lid_close();

        if !self.closed_mode {
            return;
        }
        if force {
            self.timing.changed();
        }
        let up = monotonic_secs();
        if self.request_id.is_some() && self.timing.overdue(up) {
            self.fail("The helper didn’t respond. Keep the lid open and try again.");
        } else if self.request_id.is_none() && (just_closed || self.timing.due(up)) {
            self.renew();
        }
    }

    pub fn start(&mut self, origin: SessionOrigin, requested: Option<DurationChoice>) {
        if self.active() {
            return;
        }
        self.info.clear();
        self.dim_status = "idle";
        self.power = read_power();
        if self.needs_power() {
            return;
        }
        if self.closed_mode && Self::amphetamine_running() {
            self.fail(LidReadiness::guidance("AMPHETAMINE_RUNNING"));
            return;
        }
        let Some(assertion) = SleepAssertion::acquire_system("Awake · Agent session") else {
            self.fail("Couldn’t keep your Mac running while idle.");
            return;
        };
        self.system_assertion = Some(assertion);
        self.activity = Some(NSProcessInfo::processInfo().beginActivityWithOptions_reason(
            NSActivityOptions::UserInitiatedAllowingIdleSystemSleep,
            &NSString::from_str("Monitor Awake lid protection and battery cutoff"),
        ));
        self.started_by = if origin == SessionOrigin::Plugged {
            "automatic".into()
        } else if requested.is_none() {
            "menu".into()
        } else {
            "cli".into()
        };
        let dur = if origin == SessionOrigin::Plugged {
            DurationChoice::Forever
        } else {
            requested.unwrap_or(self.duration)
        };
        self.session = Some(Session::new(dur, origin, unix_now_secs()));
        self.reconcile_display();
        if self.closed_mode {
            self.startup_deadline = Some(monotonic_secs() + 0.4);
            self.showing_startup = false;
            self.renew();
        }
    }

    pub fn stop(&mut self, reason: &str) {
        if self.active() {
            self.last_stop_reason = Some(reason.to_string());
        }
        self.startup_deadline = None;
        self.showing_startup = false;
        self.session = None;
        self.timing = LeaseTiming::default();
        self.pending_sleep = PendingDisplaySleep::default();
        self.verified = false;
        self.reconcile_display();
        self.request_id = None;
        if let Some(act) = self.activity.take() {
            unsafe {
                NSProcessInfo::processInfo().endActivity(&act);
            }
        }
        self.system_assertion = None;
        if let Some(link) = self.link.take() {
            link.release_lease();
        }
    }

    fn fail(&mut self, reason: &str) {
        self.info = reason.to_string();
        self.stop(reason);
    }

    fn ensure_connection(&mut self) -> Option<(u64, std::sync::Arc<GuardClient>)> {
        if let Some(ref link) = self.link {
            return Some((self.link_id, std::sync::Arc::clone(link)));
        }
        let client = std::sync::Arc::new(GuardClient::connect(SERVICE_NAME)?);
        let id = self.next_token();
        self.link_id = id;
        self.link = Some(std::sync::Arc::clone(&client));
        Some((id, client))
    }

    pub fn probe(&mut self) {
        let Some((link_id, client)) = self.ensure_connection() else {
            self.helper_ready = false;
            return;
        };
        let tx = self.tx.clone();
        thread::spawn(move || {
            let result = client.check();
            let _ = tx.send(AsyncEvent::ProbeResult { link_id, result });
        });
    }

    fn renew(&mut self) {
        let Some(session) = self.session else {
            return;
        };
        let Some((_link_id, client)) = self.ensure_connection() else {
            self.helper_ready = false;
            self.fail("Keep the lid open. Run the Awake installer to reinstall the helper.");
            return;
        };
        let req_id = self.next_token();
        self.request_id = Some(req_id);
        self.timing.sent(monotonic_secs());
        let seconds = session
            .end
            .map(|e| (e - unix_now_secs()).min(35.0))
            .unwrap_or(35.0);
        let floor = self.cutoff;
        let tx = self.tx.clone();
        thread::spawn(move || {
            let result = client.hold(seconds, floor);
            let _ = tx.send(AsyncEvent::HoldResult {
                req_id,
                seconds,
                result,
            });
        });
    }

    fn agent_config(&self) -> Value {
        let mut map = Value::obj();
        map.insert(AgentSetting::ClosedMode.as_str().into(), self.closed_mode.into());
        map.insert(AgentSetting::Display.as_str().into(), self.keep_display.into());
        map.insert(AgentSetting::Cutoff.as_str().into(), self.cutoff.into());
        map.insert(AgentSetting::Automatic.as_str().into(), self.automatic.into());
        map.insert(
            AgentSetting::Login.as_str().into(),
            (sm_app_service_status() == LoginStatus::Enabled).into(),
        );
        map.insert(AgentSetting::Hide.as_str().into(), self.hide.into());
        map.insert(AgentSetting::Updates.as_str().into(), self.monthly_updates.into());
        Value::Object(map)
    }

    fn configure(&mut self, key: AgentSetting, value: &str) -> Option<String> {
        let enabled = value == "on";
        match key {
            AgentSetting::ClosedMode => {
                if enabled == self.closed_mode {
                    return None;
                }
                if self.active() {
                    return Some("Change closed-lid mode only when idle.".into());
                }
                self.set_closed_mode(enabled);
            }
            AgentSetting::Display => {
                if self.requesting_display {
                    return Some("Wait for the current display action to finish.".into());
                }
                self.set_keep_display(enabled);
                if self.display_held != self.wants_display() {
                    return Some(self.info.clone());
                }
            }
            AgentSetting::Cutoff => {
                let Ok(limit) = value.parse::<i32>() else {
                    return Some("Invalid cutoff.".into());
                };
                if !Power::CUTOFFS.contains(&limit) {
                    return Some("Invalid cutoff.".into());
                }
                if limit != self.cutoff {
                    if self.active() && read_power().low(limit) {
                        return Some(
                            "That cutoff would stop the shared session. Stop it first with permission."
                                .into(),
                        );
                    }
                    self.set_cutoff(limit);
                }
            }
            AgentSetting::Automatic => {
                if self.automatic != enabled {
                    if !enabled
                        && self.session.is_some_and(|s| s.origin == SessionOrigin::Plugged)
                    {
                        return Some(
                            "Disabling automatic start would stop this session. Stop it first with permission."
                                .into(),
                        );
                    }
                    self.set_automatic(enabled);
                    if enabled && self.power.ac && !self.active() {
                        return Some(format!(
                            "Automatic start was saved, but the session didn’t start. {}",
                            self.info
                        ));
                    }
                }
            }
            AgentSetting::Login => {
                let state = sm_app_service_status();
                if enabled && state == LoginStatus::RequiresApproval {
                    return Some(
                        "Allow Awake in System Settings → Login Items & Extensions.".into(),
                    );
                }
                if (enabled && state != LoginStatus::Enabled)
                    || (!enabled && state != LoginStatus::NotRegistered)
                {
                    self.set_login(enabled);
                    if !self.info.is_empty() {
                        return Some(self.info.clone());
                    }
                    if self.login != enabled {
                        return Some("macOS didn’t confirm the login item change.".into());
                    }
                }
            }
            AgentSetting::Hide => self.set_hide(enabled),
            AgentSetting::Updates => {
                if self.monthly_updates != enabled {
                    self.set_monthly_updates(enabled);
                }
            }
        }
        None
    }

    pub fn control(&mut self, raw: &str) -> Vec<u8> {
        let args: Vec<&str> = raw.split(' ').collect();
        let mut action = "status";
        let mut error: Option<String> = None;
        let command = ControlCommand::parse(&args);

        match command {
            Some(ControlCommand::Status) => {}
            Some(ControlCommand::Config) => action = "config",
            Some(ControlCommand::Set(key, ref val)) => {
                action = "configure";
                error = self.configure(key, val);
            }
            Some(ControlCommand::Display(enabled)) => {
                action = "display";
                error = self.configure(AgentSetting::Display, if enabled { "on" } else { "off" });
            }
            Some(ControlCommand::UpdateCheck) => {
                action = "update-check";
                self.check_for_updates(false);
            }
            Some(ControlCommand::Duration(choice)) => {
                if let Some(running) = self.session {
                    let now = unix_now_secs();
                    if let Some(reason) = running.stop_reason(read_power(), self.cutoff, now) {
                        self.stop(reason);
                        error = Some(reason.into());
                    } else {
                        self.session = Some(running.retimed(choice, now));
                        self.duration = choice;
                        NSUserDefaults::standardUserDefaults().setInteger_forKey(
                            choice.raw_value() as isize,
                            &NSString::from_str("duration"),
                        );
                        self.tick(true);
                        action = "retimed";
                        if !self.active() {
                            error = Some(
                                self.last_stop_reason
                                    .clone()
                                    .unwrap_or_else(|| "Session ended.".into()),
                            );
                        }
                    }
                } else {
                    error = Some("No active session. Use awake start.".into());
                }
            }
            Some(ControlCommand::StartOpen(choice)) => {
                if self.active() {
                    error = Some("A session is already running.".into());
                } else if self.closed_mode || lid_closed() != Some(false) {
                    error = Some("Open the lid and run awake config set closed-mode off first.".into());
                } else {
                    self.start(SessionOrigin::Manual, Some(choice));
                    if self.active() {
                        action = "started";
                    } else {
                        error = Some(if self.needs_power() {
                            "Plug in to start a session.".into()
                        } else {
                            self.info.clone()
                        });
                    }
                }
            }
            Some(ControlCommand::Stop) => {
                if self.active() {
                    self.stop("Stopped");
                    action = "stopped";
                } else {
                    action = "idle";
                }
            }
            Some(ControlCommand::Start(d)) | Some(ControlCommand::Ensure(d)) => {
                if !self.closed_mode {
                    error = Some(LidReadiness::guidance("LID_MODE_OFF").into());
                } else if !self.active() {
                    self.start(SessionOrigin::Manual, Some(d));
                    if self.active() {
                        action = "started";
                    } else {
                        error = Some(if self.needs_power() {
                            "Plug in to start a session.".into()
                        } else {
                            self.info.clone()
                        });
                    }
                } else if args.first().copied() == Some("start") {
                    error = Some(
                        "A session is running. Use awake ensure <duration> to extend it.".into(),
                    );
                } else if self
                    .session
                    .is_some_and(|s| s.origin == SessionOrigin::Plugged)
                {
                    error = Some(
                        "Unplugging ends this automatic session. It can’t be extended with awake ensure."
                            .into(),
                    );
                } else {
                    let candidate = Session::new(d, SessionOrigin::Manual, unix_now_secs());
                    let extend = match (self.session.and_then(|s| s.end), candidate.end) {
                        (Some(_end), None) => true,
                        (Some(end), Some(cand_end)) if cand_end > end => true,
                        _ => false,
                    };
                    if extend {
                        self.session = Some(candidate);
                        self.tick(true);
                        action = "extended";
                    } else {
                        action = "unchanged";
                    }
                }
            }
            None => error = Some("Unknown command. Run awake --help.".into()),
        }

        let disabled = sleep_disabled();
        let current_power = read_power();
        let closed = lid_closed();
        let now_mono = monotonic_secs();
        let pressure = Self::read_thermal();
        let conflict = Self::amphetamine_running();
        let lease_current = self.verified && self.timing.current(now_mono);
        let protected =
            self.active() && self.closed_mode && lease_current && disabled == Some(true);
        let blockers = LidReadiness::blockers(
            self.session,
            self.closed_mode,
            lease_current,
            disabled,
            closed,
            current_power,
            self.cutoff,
            unix_now_secs(),
            conflict,
            pressure,
        );
        let next_steps: Vec<Value> = blockers
            .iter()
            .map(|c| Value::Str(LidReadiness::guidance(c).into()))
            .collect();

        let mut map = Value::obj();
        map.insert("ok".into(), error.is_none().into());
        map.insert("action".into(), action.into());
        map.insert("active".into(), self.active().into());
        map.insert("protected".into(), protected.into());
        map.insert("closedMode".into(), self.closed_mode.into());
        map.insert("batteryCutoff".into(), self.cutoff.into());
        map.insert("lidClosed".into(), closed.into());
        map.insert("readyToCloseLid".into(), blockers.is_empty().into());
        map.insert(
            "blockers".into(),
            Value::Array(blockers.into_iter().map(|s| Value::Str(s.into())).collect()),
        );
        map.insert("nextSteps".into(), Value::Array(next_steps));
        map.insert("thermalState".into(), pressure.as_str().into());
        map.insert("amphetamineRunning".into(), conflict.into());
        map.insert(
            "helperConfirmationAgeSeconds".into(),
            self.timing
                .confirmation_age(now_mono)
                .map(|a| a as i64)
                .into(),
        );
        map.insert("externalPower".into(), current_power.ac.into());
        map.insert("batteryPercent".into(), current_power.percent.into());
        map.insert("sleepDisabled".into(), disabled.into());
        map.insert(
            "lidAction".into(),
            if self.sleep_on_close() {
                "sleepDisplay"
            } else {
                "nothing"
            }
            .into(),
        );
        map.insert("lockOnClose".into(), false.into());
        map.insert("displaySleepOnClose".into(), self.sleep_on_close().into());
        map.insert("keepDisplayAwake".into(), self.keep_display.into());
        map.insert("displayAssertion".into(), self.display_held.into());
        map.insert(
            "dimOnClose".into(),
            (self.closed_mode && self.keep_display).into(),
        );
        map.insert("lastDimStatus".into(), self.dim_status.into());

        if matches!(
            command,
            Some(ControlCommand::Config | ControlCommand::Set(_, _) | ControlCommand::Display(_))
        ) {
            map.insert("config".into(), self.agent_config());
            map.insert(
                "loginApprovalRequired".into(),
                (sm_app_service_status() == LoginStatus::RequiresApproval).into(),
            );
        }

        map.insert("checkingForUpdates".into(), self.checking_updates.into());
        map.insert(
            "lastUpdateCheckSucceeded".into(),
            self.last_update_succeeded.into(),
        );
        map.insert(
            "availableVersion".into(),
            self.available_version.clone().into(),
        );
        map.insert(
            "installedVersion".into(),
            self.installed_version.clone().into(),
        );

        if let Some(session) = self.session {
            map.insert("startedBy".into(), self.started_by.clone().into());
            map.insert(
                "stopConditions".into(),
                Value::Array(
                    session
                        .stop_conditions()
                        .into_iter()
                        .map(|s| Value::Str(s.into()))
                        .collect(),
                ),
            );
            map.insert(
                "endsAt".into(),
                session.end.map(format_iso8601_utc).into(),
            );
            map.insert(
                "origin".into(),
                if session.origin == SessionOrigin::Plugged {
                    "plugged"
                } else {
                    "manual"
                }
                .into(),
            );
        }
        if !self.active() {
            if let Some(ref reason) = self.last_stop_reason {
                map.insert("lastStopReason".into(), reason.clone().into());
            }
        }
        if let Some(err) = error {
            map.insert("error".into(), err.into());
        } else if !self.info.is_empty() {
            map.insert("message".into(), self.info.clone().into());
        }
        Value::Object(map).to_json_string().into_bytes()
    }
}
