use awake_core::macos::xpc::{
    self, ContextBlock, XPC_CONNECTION_MACH_SERVICE_LISTENER, _xpc_type_connection,
    _xpc_type_dictionary, _xpc_type_error, xpc_connection_t, xpc_object_t,
};
use awake_core::policy::{GuardAction, GuardState, Power};
use awake_core::{SERVICE_NAME, monotonic_secs};
use std::ffi::{CString, c_void};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

const MARKER_PATH: &str = "/private/var/db/com.yashwanth.awake.guard.lease";

trait SystemBackend: Send {
    fn pm(&mut self, args: &[&str]) -> Option<String>;
    fn read_power(&self) -> Power;
    fn now(&self) -> f64;
}

struct RealBackend;

impl SystemBackend for RealBackend {
    fn pm(&mut self, args: &[&str]) -> Option<String> {
        let mut child = Command::new("/usr/bin/pmset")
            .args(args)
            .env_clear()
            .env("PATH", "/usr/bin:/bin:/usr/sbin:/sbin")
            .env("LC_ALL", "C")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;

        let deadline = Instant::now() + Duration::from_secs(4);
        loop {
            match child.try_wait() {
                Ok(Some(status)) => {
                    if !status.success() {
                        return None;
                    }
                    let mut out = String::new();
                    if let Some(mut stdout) = child.stdout.take() {
                        use std::io::Read;
                        let _ = stdout.read_to_string(&mut out);
                    }
                    return Some(out);
                }
                Ok(None) => {
                    if Instant::now() >= deadline {
                        let _ = child.kill();
                        let _ = child.wait();
                        return None;
                    }
                    thread::sleep(Duration::from_millis(20));
                }
                Err(_) => return None,
            }
        }
    }

    fn read_power(&self) -> Power {
        awake_core::macos::read_power()
    }

    fn now(&self) -> f64 {
        monotonic_secs()
    }
}

struct Controller<B: SystemBackend> {
    backend: B,
    marker: PathBuf,
    state: GuardState,
    floor: i32,
}

impl<B: SystemBackend> Controller<B> {
    fn new(backend: B, marker: PathBuf) -> Self {
        let restoring = marker.exists();
        Self {
            backend,
            marker,
            state: GuardState {
                owner: None,
                until: 0.0,
                restoring,
            },
            floor: 5,
        }
    }

    fn status(&mut self) -> Option<bool> {
        let output = self.backend.pm(&["-g"])?;
        for line in output.lines() {
            let parts: Vec<&str> = line.split_whitespace().collect();
            if parts.len() == 2 && parts[0] == "SleepDisabled" {
                return match parts[1] {
                    "1" => Some(true),
                    "0" => Some(false),
                    _ => None,
                };
            }
        }
        None
    }

    fn restore(&mut self) -> String {
        if self.state.owner.is_none() && !self.state.restoring {
            return String::new();
        }
        self.state.restoring = true;
        if self.status() != Some(false) {
            if self.backend.pm(&["-a", "disablesleep", "0"]).is_none()
                || self.status() != Some(false)
            {
                return "Trying again to restore normal sleep…".into();
            }
        }
        if fs::remove_file(&self.marker).is_err() && self.marker.exists() {
            return "Couldn’t remove the sleep recovery file.".into();
        }
        self.state = GuardState::default();
        String::new()
    }

    fn hold(&mut self, id: u64, seconds: f64, limit: i32) -> String {
        if !seconds.is_finite()
            || seconds <= 0.0
            || !Power::CUTOFFS.contains(&limit)
            || self.backend.read_power().low(limit)
        {
            return "Battery protection active".into();
        }
        let current = self.status();
        match self.state.request(id, current) {
            GuardAction::Enable => {
                let written = OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&self.marker)
                    .and_then(|mut f| f.write_all(b"Awake v1"));
                if written.is_err() {
                    return "Couldn’t save the sleep recovery file. Keep the lid open.".into();
                }
                self.state.restoring = true;
                if self.backend.pm(&["-a", "disablesleep", "1"]).is_none()
                    || self.status() != Some(true)
                {
                    let _ = self.restore();
                    return "macOS didn’t confirm closed-lid mode. Keep the lid open.".into();
                }
                self.state.restoring = false;
            }
            GuardAction::Renew => {}
            GuardAction::Restore => {
                let _ = self.restore();
                return "Sleep settings changed outside Awake. Keep the lid open.".into();
            }
            _ => return "Can’t enable closed-lid mode. Check for other sleep apps.".into(),
        }
        self.floor = limit;
        let now = self.backend.now();
        self.state.grant(id, now, seconds);
        String::new()
    }

    fn release_if_owner(&mut self, id: u64) -> String {
        if self.state.owner == Some(id) {
            self.restore()
        } else {
            String::new()
        }
    }

    fn check(&self) -> String {
        if self.state.restoring {
            "Restoring normal sleep".into()
        } else {
            "Ready".into()
        }
    }

    fn watchdog(&mut self) {
        let now = self.backend.now();
        let unsafe_state =
            self.state.owner.is_some() && self.backend.read_power().low(self.floor);
        if self.state.tick(now, unsafe_state) == GuardAction::Restore {
            let _ = self.restore();
        }
    }
}

static CONTROLLER: OnceLock<Arc<Mutex<Controller<RealBackend>>>> = OnceLock::new();
static NEXT_PEER_ID: AtomicU64 = AtomicU64::new(1);
static SHUTDOWN_FLAG: AtomicBool = AtomicBool::new(false);

struct PeerCtx {
    id: u64,
    conn: xpc_connection_t,
}

extern "C" fn peer_finalizer(ctx: *mut c_void) {
    if !ctx.is_null() {
        let peer = unsafe { Box::from_raw(ctx as *mut PeerCtx) };
        if let Some(ctrl) = CONTROLLER.get() {
            if let Ok(mut guard) = ctrl.lock() {
                let _ = guard.release_if_owner(peer.id);
            }
        }
    }
}

extern "C" fn peer_event_handler(block: *mut ContextBlock, event: xpc_object_t) {
    unsafe {
        let peer_ptr = (*block).ctx as *const PeerCtx;
        if peer_ptr.is_null() {
            return;
        }
        let peer_id = (*peer_ptr).id;
        let peer_conn = (*peer_ptr).conn;

        if xpc::is_type(event, &_xpc_type_error as *const c_void) {
            if let Some(ctrl) = CONTROLLER.get() {
                if let Ok(mut guard) = ctrl.lock() {
                    let _ = guard.release_if_owner(peer_id);
                }
            }
            return;
        }
        if !xpc::is_type(event, &_xpc_type_dictionary as *const c_void) {
            return;
        }

        let op = xpc::dict_get_str(event, "op").unwrap_or_default();
        let result = if let Some(ctrl) = CONTROLLER.get() {
            if let Ok(mut guard) = ctrl.lock() {
                match op.as_str() {
                    "check" => guard.check(),
                    "hold" => {
                        let k_sec = CString::new("seconds").unwrap();
                        let k_floor = CString::new("floor").unwrap();
                        let seconds = xpc::xpc_dictionary_get_double(event, k_sec.as_ptr());
                        let floor = xpc::xpc_dictionary_get_int64(event, k_floor.as_ptr()) as i32;
                        guard.hold(peer_id, seconds, floor)
                    }
                    "release" => guard.release_if_owner(peer_id),
                    _ => "Unknown operation".into(),
                }
            } else {
                "Internal lock error".into()
            }
        } else {
            "Daemon not ready".into()
        };

        let reply = xpc::xpc_dictionary_create_reply(event);
        if !reply.is_null() {
            xpc::dict_set_str(reply, "result", &result);
            xpc::xpc_connection_send_message(peer_conn, reply);
            xpc::xpc_release(reply);
        }
    }
}

fn console_uid() -> Option<libc::uid_t> {
    let mut st: libc::stat = unsafe { std::mem::zeroed() };
    let path = CString::new("/dev/console").unwrap();
    if unsafe { libc::stat(path.as_ptr(), &mut st) } == 0 && st.st_uid != 0 {
        Some(st.st_uid)
    } else {
        None
    }
}

extern "C" fn listener_event_handler(_block: *mut ContextBlock, event: xpc_object_t) {
    unsafe {
        if !xpc::is_type(event, &_xpc_type_connection as *const c_void) {
            return;
        }
        let peer_conn = event as xpc_connection_t;
        let peer_uid = xpc::xpc_connection_get_euid(peer_conn);
        if console_uid() != Some(peer_uid) {
            xpc::xpc_connection_cancel(peer_conn);
            return;
        }
        let id = NEXT_PEER_ID.fetch_add(1, Ordering::Relaxed);
        let peer_ctx = Box::into_raw(Box::new(PeerCtx { id, conn: peer_conn }));
        xpc::xpc_connection_set_context(peer_conn, peer_ctx as *mut c_void);
        xpc::xpc_connection_set_finalizer_f(peer_conn, peer_finalizer);
        xpc::set_event_handler_with_ctx(peer_conn, peer_event_handler, peer_ctx as *mut c_void);
        xpc::xpc_connection_resume(peer_conn);
    }
}

extern "C" fn handle_sigterm(_sig: libc::c_int) {
    SHUTDOWN_FLAG.store(true, Ordering::SeqCst);
}

fn main() {
    if unsafe { libc::geteuid() } != 0 {
        std::process::exit(1);
    }

    let ctrl = Arc::new(Mutex::new(Controller::new(
        RealBackend,
        PathBuf::from(MARKER_PATH),
    )));
    let _ = CONTROLLER.set(Arc::clone(&ctrl));

    unsafe {
        libc::signal(libc::SIGTERM, handle_sigterm as *const () as usize);
    }

    // Watchdog & SIGTERM monitor thread (2s cadence)
    let wd_ctrl = Arc::clone(&ctrl);
    thread::spawn(move || loop {
        if SHUTDOWN_FLAG.load(Ordering::SeqCst) {
            if let Ok(mut guard) = wd_ctrl.lock() {
                let _ = guard.restore();
            }
            std::process::exit(0);
        }
        if let Ok(mut guard) = wd_ctrl.lock() {
            guard.watchdog();
        }
        thread::sleep(Duration::from_secs(2));
    });

    let queue_label = CString::new("Awake.guard").unwrap();
    let svc_name = CString::new(SERVICE_NAME).unwrap();

    unsafe {
        let queue = xpc::dispatch_queue_create(queue_label.as_ptr(), std::ptr::null());
        let listener = xpc::xpc_connection_create_mach_service(
            svc_name.as_ptr(),
            queue,
            XPC_CONNECTION_MACH_SERVICE_LISTENER,
        );
        if listener.is_null() {
            std::process::exit(1);
        }
        if let Some(req) = option_env!("AWAKE_CLIENT_REQUIREMENT") {
            if let Ok(c_req) = CString::new(req) {
                xpc::xpc_connection_set_peer_code_signing_requirement(listener, c_req.as_ptr());
            }
        }
        xpc::set_event_handler_with_ctx(listener, listener_event_handler, std::ptr::null_mut());
        xpc::xpc_connection_resume(listener);
        xpc::dispatch_main();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct FakeBackend {
        simulated: bool,
        unreadable: bool,
        can_enable: bool,
        can_restore: bool,
        battery: Power,
        now_val: f64,
    }

    impl SystemBackend for FakeBackend {
        fn pm(&mut self, args: &[&str]) -> Option<String> {
            if args == ["-g"] {
                if self.unreadable {
                    return None;
                }
                return Some(format!(
                    " SleepDisabled  {}",
                    if self.simulated { "1" } else { "0" }
                ));
            }
            if args == ["-a", "disablesleep", "0"] && self.can_restore {
                self.simulated = false;
                return Some(String::new());
            }
            if args == ["-a", "disablesleep", "1"] && self.can_enable {
                self.simulated = true;
                return Some(String::new());
            }
            None
        }

        fn read_power(&self) -> Power {
            self.battery
        }

        fn now(&self) -> f64 {
            self.now_val
        }
    }

    #[test]
    fn guard_controller_state_machine() {
        let marker = std::env::temp_dir().join(format!("awake-test-{}", std::process::id()));
        let _ = fs::remove_file(&marker);
        let backend = FakeBackend {
            simulated: true,
            unreadable: false,
            can_enable: true,
            can_restore: true,
            battery: Power { ac: true, percent: Some(100) },
            now_val: 100.0,
        };
        let mut c = Controller::new(backend, marker.clone());
        let id = 1u64;

        // Already disabled externally -> refuse
        assert!(!c.hold(id, 35.0, 20).is_empty() && c.backend.simulated);
        assert!(c.restore().is_empty() && c.backend.simulated);

        c.backend.simulated = false;
        c.backend.unreadable = true;
        assert!(!c.hold(id, 35.0, 20).is_empty() && !c.backend.simulated);

        c.backend.unreadable = false;
        c.backend.can_enable = false;
        assert!(!c.hold(id, 35.0, 20).is_empty() && !c.backend.simulated);

        c.backend.can_enable = true;
        assert!(c.hold(id, 100.0, 20).is_empty() && c.backend.simulated);
        assert!(c.state.until <= c.backend.now_val + 35.0);
        assert!(c.hold(id, 15.0, 20).is_empty() && c.state.until <= c.backend.now_val + 15.0);
        // Different peer refused
        assert!(!c.hold(2, 35.0, 20).is_empty());

        // Watchdog expires lease
        c.state.until = 0.0;
        c.watchdog();
        assert!(!c.backend.simulated && c.state.owner.is_none());

        // Battery drops below floor -> restore retries when pmset fails
        assert!(c.hold(id, 35.0, 20).is_empty());
        c.backend.battery = Power { ac: false, percent: Some(20) };
        c.backend.can_restore = false;
        c.watchdog();
        assert!(c.state.restoring && c.backend.simulated);
        c.backend.can_restore = true;
        c.watchdog();
        assert!(!c.state.restoring && !c.backend.simulated);

        // External change while owned -> restore
        c.backend.battery = Power { ac: false, percent: Some(60) };
        assert!(c.hold(id, 35.0, 20).is_empty());
        c.backend.simulated = false;
        assert!(!c.hold(id, 35.0, 20).is_empty() && !c.backend.simulated && c.state.owner.is_none());

        // Non-owner release is no-op; owner release restores
        assert!(c.hold(id, 35.0, 20).is_empty());
        assert!(c.release_if_owner(999).is_empty() && c.backend.simulated);
        assert!(c.release_if_owner(id).is_empty() && !c.backend.simulated);
        assert!(!marker.exists());

        // Crash recovery from leftover marker
        assert!(c.hold(id, 35.0, 20).is_empty());
        assert!(marker.exists());
        c.state = GuardState::default();
        c.state.restoring = marker.exists();
        c.watchdog();
        assert!(!c.backend.simulated && !c.state.restoring && !marker.exists());
    }
}
