#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Point {
    pub x: f64,
    pub y: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl Rect {
    pub fn min_x(self) -> f64 {
        self.x
    }
    pub fn max_x(self) -> f64 {
        self.x + self.width
    }
    pub fn max_y(self) -> f64 {
        self.y + self.height
    }
    pub fn mid_x(self) -> f64 {
        self.x + self.width / 2.0
    }
}

pub struct MenuBarHit;

impl MenuBarHit {
    pub fn contains(point: Point, screen: Rect, height: f64) -> bool {
        point.x >= screen.min_x()
            && point.x < screen.max_x()
            && point.y <= screen.max_y()
            && point.y > screen.max_y() - height
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(i32)]
pub enum DurationChoice {
    Forever = 0,
    Half = 30,
    Hour = 60,
    Two = 120,
    Four = 240,
    Eight = 480,
    Twelve = 720,
}

impl DurationChoice {
    pub const ALL: [DurationChoice; 7] = [
        Self::Forever,
        Self::Half,
        Self::Hour,
        Self::Two,
        Self::Four,
        Self::Eight,
        Self::Twelve,
    ];

    pub fn from_raw(raw: i32) -> Option<Self> {
        match raw {
            0 => Some(Self::Forever),
            30 => Some(Self::Half),
            60 => Some(Self::Hour),
            120 => Some(Self::Two),
            240 => Some(Self::Four),
            480 => Some(Self::Eight),
            720 => Some(Self::Twelve),
            _ => None,
        }
    }

    pub fn raw_value(self) -> i32 {
        self as i32
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Forever => "Indefinitely",
            Self::Half => "30m",
            Self::Hour => "1h",
            Self::Two => "2h",
            Self::Four => "4h",
            Self::Eight => "8h",
            Self::Twelve => "12h",
        }
    }

    pub fn cli_name(self) -> &'static str {
        match self {
            Self::Forever => "forever",
            _ => self.title(),
        }
    }

    pub fn segment_label(self) -> &'static str {
        match self {
            Self::Forever => "∞",
            _ => self.title(),
        }
    }

    pub fn tooltip(self) -> &'static str {
        match self {
            Self::Forever => "Indefinitely",
            Self::Half => "30 minutes",
            Self::Hour => "1 hour",
            Self::Two => "2 hours",
            Self::Four => "4 hours",
            Self::Eight => "8 hours",
            Self::Twelve => "12 hours",
        }
    }

    pub fn from_cli(s: &str) -> Option<Self> {
        for choice in Self::ALL {
            if choice.title().eq_ignore_ascii_case(s)
                || (choice == Self::Forever && s == "forever")
            {
                return Some(choice);
            }
        }
        None
    }

    pub fn index(self) -> usize {
        Self::ALL.iter().position(|&c| c == self).unwrap_or(0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Power {
    pub ac: bool,
    pub percent: Option<i32>,
}

impl Power {
    pub const CUTOFFS: [i32; 6] = [5, 10, 15, 20, 25, 30];

    pub fn cutoff_for(saved: i32) -> i32 {
        Self::CUTOFFS
            .iter()
            .copied()
            .find(|&c| c >= saved)
            .unwrap_or(30)
    }

    pub fn low(self, limit: i32) -> bool {
        !self.ac && self.percent.unwrap_or(0) <= limit.max(5)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionOrigin {
    Manual,
    Plugged,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Session {
    pub duration: DurationChoice,
    pub origin: SessionOrigin,
    /// Unix timestamp in seconds, or `None` for indefinite.
    pub end: Option<f64>,
}

impl Session {
    pub fn new(duration: DurationChoice, origin: SessionOrigin, now: f64) -> Self {
        let end = if duration == DurationChoice::Forever {
            None
        } else {
            Some(now + f64::from(duration.raw_value() * 60))
        };
        Self {
            duration,
            origin,
            end,
        }
    }

    pub fn retimed(self, choice: DurationChoice, now: f64) -> Self {
        Self::new(choice, self.origin, now)
    }

    pub fn stop_conditions(self) -> Vec<&'static str> {
        let mut limits = vec!["batteryCutoff"];
        if self.end.is_some() {
            limits.push("timer");
        }
        if self.origin == SessionOrigin::Plugged {
            limits.push("unplug");
        }
        limits
    }

    pub fn stop_reason(self, power: Power, limit: i32, now: f64) -> Option<&'static str> {
        if let Some(end) = self.end {
            if now >= end {
                return Some("Timer finished");
            }
        }
        if power.low(limit) {
            return Some(if power.percent.is_none() {
                "Battery level unavailable"
            } else {
                "Battery limit reached"
            });
        }
        if self.origin == SessionOrigin::Plugged && !power.ac {
            return Some("Power disconnected");
        }
        None
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuardAction {
    Enable,
    Renew,
    Refuse,
    Restore,
    None,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct GuardState {
    pub owner: Option<u64>,
    pub until: f64,
    pub restoring: bool,
}

impl GuardState {
    pub fn request(&self, id: u64, current: Option<bool>) -> GuardAction {
        if self.restoring {
            return GuardAction::Refuse;
        }
        let Some(current) = current else {
            return GuardAction::Refuse;
        };
        if let Some(owner) = self.owner {
            if owner == id {
                if current {
                    GuardAction::Renew
                } else {
                    GuardAction::Restore
                }
            } else {
                GuardAction::Refuse
            }
        } else if current {
            GuardAction::Refuse
        } else {
            GuardAction::Enable
        }
    }

    pub fn tick(&self, now: f64, unsafe_state: bool) -> GuardAction {
        if self.restoring || (self.owner.is_some() && (unsafe_state || now >= self.until)) {
            GuardAction::Restore
        } else {
            GuardAction::None
        }
    }

    pub fn grant(&mut self, id: u64, now: f64, seconds: f64) {
        self.owner = Some(id);
        self.until = now + seconds.clamp(0.0, 35.0);
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct LeaseTiming {
    pub refresh_queued: bool,
    awaiting_refresh: bool,
    sent_at: f64,
    confirmed_at: Option<f64>,
    valid_until: f64,
}

impl LeaseTiming {
    pub fn changed(&mut self) {
        self.refresh_queued = true;
        self.awaiting_refresh = true;
    }

    pub fn sent(&mut self, now: f64) {
        self.refresh_queued = false;
        self.sent_at = now;
    }

    pub fn confirmed(&mut self, now: f64, seconds: f64) {
        self.confirmed_at = Some(now);
        self.valid_until = self.sent_at + seconds.min(35.0);
        self.awaiting_refresh = self.refresh_queued;
    }

    pub fn confirmation_age(&self, now: f64) -> Option<f64> {
        self.confirmed_at.map(|c| (now - c).max(0.0))
    }

    pub fn overdue(&self, now: f64) -> bool {
        now - self.sent_at > 9.0
    }

    pub fn due(&self, now: f64) -> bool {
        self.refresh_queued || self.confirmed_at.map_or(true, |c| now - c >= 10.0)
    }

    pub fn current(&self, now: f64) -> bool {
        !self.awaiting_refresh
            && now < self.valid_until
            && self.confirmed_at.is_some_and(|c| now - c < 25.0)
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct PendingDisplaySleep {
    pending: bool,
}

impl PendingDisplaySleep {
    pub fn update(&mut self, closed: bool, enabled: bool, just_closed: bool) {
        if !closed || !enabled {
            self.pending = false;
        } else if just_closed {
            self.pending = true;
        }
    }

    pub fn consume(&mut self, verified: bool) -> bool {
        if !self.pending || !verified {
            return false;
        }
        self.pending = false;
        true
    }
}

pub struct DisplayPolicy;

impl DisplayPolicy {
    pub const FRAMES: i32 = 12;
    pub const ARGUMENTS: [&'static str; 1] = ["displaysleepnow"];

    pub fn note(keep: bool, external: bool) -> &'static str {
        if external {
            if keep {
                "Keeps external displays awake with the lid closed. Your Mac may stay unlocked."
            } else {
                "External displays follow macOS display sleep settings."
            }
        } else if keep {
            "Dims screen to 0% on lid close. Your Mac may stay unlocked."
        } else {
            "Requests display sleep on lid close."
        }
    }

    pub fn brightness(initial: f32, step: i32) -> f32 {
        let t = (step as f32) / (Self::FRAMES as f32);
        initial * (1.0 - t * t * (3.0 - 2.0 * t))
    }

    pub fn hold(active: bool, lid_mode: bool, keep: bool, closed: bool) -> bool {
        active && lid_mode && keep && closed
    }

    pub fn initial_display(saved: bool, legacy_action: Option<&str>) -> bool {
        saved && !matches!(legacy_action, Some("sleepDisplay") | Some("lockScreen"))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AgentSetting {
    ClosedMode,
    Display,
    Cutoff,
    Automatic,
    Login,
    Hide,
    Updates,
}

impl AgentSetting {
    pub const ALL: [AgentSetting; 7] = [
        Self::ClosedMode,
        Self::Display,
        Self::Cutoff,
        Self::Automatic,
        Self::Login,
        Self::Hide,
        Self::Updates,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::ClosedMode => "closed-mode",
            Self::Display => "display-sleep-prevention",
            Self::Cutoff => "battery-cutoff",
            Self::Automatic => "start-on-power",
            Self::Login => "launch-at-login",
            Self::Hide => "hide-when-inactive",
            Self::Updates => "auto-update-checks",
        }
    }

    pub fn from_str(s: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|k| k.as_str() == s)
    }

    pub fn values(self) -> &'static [&'static str] {
        match self {
            Self::Cutoff => &["5", "10", "15", "20", "25", "30"],
            _ => &["on", "off"],
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ControlCommand {
    Config,
    UpdateCheck,
    Set(AgentSetting, String),
    Duration(DurationChoice),
    StartOpen(DurationChoice),
    Status,
    Stop,
    Display(bool),
    Start(DurationChoice),
    Ensure(DurationChoice),
}

impl ControlCommand {
    pub fn may_launch_app(&self) -> bool {
        matches!(self, Self::Start(_) | Self::Ensure(_))
    }

    pub fn needs_confirmation(&self, closed_mode: bool, active: bool) -> bool {
        match self {
            Self::Start(_) | Self::Ensure(_) => true,
            Self::Duration(_) | Self::Set(AgentSetting::Cutoff, _) => closed_mode && active,
            Self::Set(AgentSetting::Automatic, v) if v == "on" => closed_mode && active,
            _ => false,
        }
    }

    pub fn parse(args: &[&str]) -> Option<Self> {
        if args == ["config"] {
            return Some(Self::Config);
        }
        if args == ["update", "check"] {
            return Some(Self::UpdateCheck);
        }
        if args.len() == 4 && args[0] == "config" && args[1] == "set" {
            let key = AgentSetting::from_str(args[2])?;
            if key.values().contains(&args[3]) {
                return Some(Self::Set(key, args[3].to_string()));
            }
            return None;
        }
        if args.len() == 2 && args[0] == "display" && matches!(args[1], "on" | "off") {
            return Some(Self::Display(args[1] == "on"));
        }
        if args == ["status"] {
            return Some(Self::Status);
        }
        if args == ["stop"] {
            return Some(Self::Stop);
        }
        let open_only = args.len() == 3 && args[0] == "start" && args[2] == "--lid-open";
        let valid_pair = args.len() == 2 && matches!(args[0], "start" | "ensure" | "duration");
        if !open_only && !valid_pair {
            return None;
        }
        let d = DurationChoice::from_cli(args[1])?;
        if open_only {
            Some(Self::StartOpen(d))
        } else if args[0] == "duration" {
            Some(Self::Duration(d))
        } else if args[0] == "start" {
            Some(Self::Start(d))
        } else {
            Some(Self::Ensure(d))
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThermalPressure {
    Nominal,
    Fair,
    Serious,
    Critical,
    Unknown,
}

impl ThermalPressure {
    pub fn from_ns_raw(raw: isize) -> Self {
        match raw {
            0 => Self::Nominal,
            1 => Self::Fair,
            2 => Self::Serious,
            3 => Self::Critical,
            _ => Self::Unknown,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Nominal => "nominal",
            Self::Fair => "fair",
            Self::Serious => "serious",
            Self::Critical => "critical",
            Self::Unknown => "unknown",
        }
    }

    pub fn elevated(self) -> bool {
        matches!(self, Self::Serious | Self::Critical)
    }
}

pub struct LidReadiness;

impl LidReadiness {
    pub fn guidance(code: &str) -> &'static str {
        match code {
            "LID_MODE_OFF" => "When idle, run awake config set closed-mode on with permission.",
            "LID_UNKNOWN" => "Check the lid sensor with the lid fully open.",
            "ALREADY_CLOSED" => "The lid is already closed. Check protection with awake status.",
            "BATTERY_UNKNOWN" | "BATTERY_CUTOFF" => "Connect power before closing the lid.",
            "NO_SESSION" => {
                "Start a session in Awake or use awake ensure with an authorized duration."
            }
            "EXPIRED" => "The timer ended. Check whether another session is needed.",
            "UNPLUGGED" => "Reconnect power for the automatic session.",
            "LEASE_UNCONFIRMED" => "Wait for helper confirmation and retry awake preflight.",
            "SLEEP_OVERRIDE_UNCONFIRMED" => {
                "Check for other sleep utilities and retry awake preflight."
            }
            "AMPHETAMINE_RUNNING" => "Quit Amphetamine before using closed-lid mode.",
            "THERMAL_PRESSURE" => {
                "Reduce the workload and let your Mac cool on a ventilated surface."
            }
            _ => "Check awake status.",
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn blockers(
        session: Option<Session>,
        closed_mode: bool,
        lease_current: bool,
        disabled: Option<bool>,
        closed: Option<bool>,
        power: Power,
        cutoff: i32,
        now: f64,
        amphetamine_running: bool,
        thermal: ThermalPressure,
    ) -> Vec<&'static str> {
        let mut reasons = Vec::new();
        if thermal.elevated() {
            reasons.push("THERMAL_PRESSURE");
        }
        if closed_mode && amphetamine_running {
            reasons.push("AMPHETAMINE_RUNNING");
        }
        if !closed_mode {
            reasons.push("LID_MODE_OFF");
        }
        if closed.is_none() {
            reasons.push("LID_UNKNOWN");
        }
        if closed == Some(true) {
            reasons.push("ALREADY_CLOSED");
        }
        if power.low(cutoff) {
            reasons.push(if power.percent.is_none() {
                "BATTERY_UNKNOWN"
            } else {
                "BATTERY_CUTOFF"
            });
        }
        let Some(session) = session else {
            reasons.push("NO_SESSION");
            return reasons;
        };
        if let Some(end) = session.end {
            if end <= now {
                reasons.push("EXPIRED");
            }
        }
        if session.origin == SessionOrigin::Plugged && !power.ac {
            reasons.push("UNPLUGGED");
        }
        if closed_mode {
            if !lease_current {
                reasons.push("LEASE_UNCONFIRMED");
            }
            if disabled != Some(true) {
                reasons.push("SLEEP_OVERRIDE_UNCONFIRMED");
            }
        }
        reasons
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn port_of_original_checks_swift() {
        let now_for_lid = 1_700_000_000.0;
        let blockers = |session: Option<Session>,
                        mode: bool,
                        lease: bool,
                        disabled: Option<bool>,
                        lid: Option<bool>,
                        ac: bool,
                        percent: Option<i32>,
                        conflict: bool,
                        thermal: ThermalPressure| {
            LidReadiness::blockers(
                session,
                mode,
                lease,
                disabled,
                lid,
                Power { ac, percent },
                20,
                now_for_lid,
                conflict,
                thermal,
            )
        };
        let default_sess = Some(Session::new(
            DurationChoice::Hour,
            SessionOrigin::Manual,
            now_for_lid,
        ));
        assert!(blockers(default_sess, true, true, Some(true), Some(false), false, Some(80), false, ThermalPressure::Nominal).is_empty());
        assert_eq!(
            blockers(None, true, true, Some(true), Some(false), false, Some(80), true, ThermalPressure::Nominal),
            vec!["AMPHETAMINE_RUNNING", "NO_SESSION"]
        );
        assert_eq!(
            blockers(default_sess, true, true, Some(true), Some(false), false, Some(80), true, ThermalPressure::Nominal),
            vec!["AMPHETAMINE_RUNNING"]
        );
        assert_eq!(
            blockers(default_sess, false, true, Some(true), Some(false), false, Some(80), true, ThermalPressure::Nominal),
            vec!["LID_MODE_OFF"]
        );
        assert!(blockers(default_sess, true, true, Some(true), Some(false), false, Some(80), false, ThermalPressure::Fair).is_empty());
        for t in [ThermalPressure::Serious, ThermalPressure::Critical] {
            assert_eq!(
                blockers(default_sess, true, true, Some(true), Some(false), false, Some(80), false, t),
                vec!["THERMAL_PRESSURE"]
            );
        }
        let all_issues = blockers(None, true, true, Some(true), Some(false), false, Some(10), true, ThermalPressure::Serious);
        assert_eq!(all_issues.len(), 4);
        assert!(all_issues.iter().all(|c| LidReadiness::guidance(c) != "Check awake status."));

        let mut hb = LeaseTiming::default();
        assert_eq!(hb.confirmation_age(1.0), None);
        hb.sent(10.0);
        hb.confirmed(11.0, 35.0);
        assert_eq!(hb.confirmation_age(19.0), Some(8.0));
        assert!(!hb.current(40.0) && hb.confirmation_age(40.0) == Some(29.0));

        let untimed = Session::new(DurationChoice::Forever, SessionOrigin::Manual, now_for_lid);
        assert_eq!(untimed.stop_conditions(), vec!["batteryCutoff"]);
        assert_eq!(
            untimed.retimed(DurationChoice::Hour, now_for_lid).stop_conditions(),
            vec!["batteryCutoff", "timer"]
        );
        assert_eq!(
            Session::new(DurationChoice::Forever, SessionOrigin::Plugged, now_for_lid).stop_conditions(),
            vec!["batteryCutoff", "unplug"]
        );

        assert_eq!(blockers(None, true, true, Some(true), Some(false), false, Some(80), false, ThermalPressure::Nominal), vec!["NO_SESSION"]);
        assert_eq!(blockers(default_sess, false, true, Some(true), Some(false), false, Some(80), false, ThermalPressure::Nominal), vec!["LID_MODE_OFF"]);
        assert_eq!(blockers(default_sess, true, false, Some(true), Some(false), false, Some(80), false, ThermalPressure::Nominal), vec!["LEASE_UNCONFIRMED"]);
        assert_eq!(blockers(default_sess, true, true, None, Some(false), false, Some(80), false, ThermalPressure::Nominal), vec!["SLEEP_OVERRIDE_UNCONFIRMED"]);
        assert_eq!(blockers(default_sess, true, true, Some(false), Some(false), false, Some(80), false, ThermalPressure::Nominal), vec!["SLEEP_OVERRIDE_UNCONFIRMED"]);
        assert_eq!(blockers(default_sess, true, true, Some(true), None, false, Some(80), false, ThermalPressure::Nominal), vec!["LID_UNKNOWN"]);
        assert_eq!(blockers(default_sess, true, true, Some(true), Some(true), false, Some(80), false, ThermalPressure::Nominal), vec!["ALREADY_CLOSED"]);
        assert_eq!(blockers(default_sess, true, true, Some(true), Some(false), false, None, false, ThermalPressure::Nominal), vec!["BATTERY_UNKNOWN"]);
        assert_eq!(blockers(default_sess, true, true, Some(true), Some(false), false, Some(20), false, ThermalPressure::Nominal), vec!["BATTERY_CUTOFF"]);
        assert!(blockers(default_sess, true, true, Some(true), Some(false), true, Some(10), false, ThermalPressure::Nominal).is_empty());
        assert_eq!(
            blockers(Some(Session::new(DurationChoice::Forever, SessionOrigin::Plugged, now_for_lid)), true, true, Some(true), Some(false), false, Some(80), false, ThermalPressure::Nominal),
            vec!["UNPLUGGED"]
        );
        assert_eq!(
            blockers(Some(Session::new(DurationChoice::Hour, SessionOrigin::Manual, now_for_lid - 3600.0)), true, true, Some(true), Some(false), false, Some(80), false, ThermalPressure::Nominal),
            vec!["EXPIRED"]
        );

        for screen in [
            Rect { x: 0.0, y: 0.0, width: 1470.0, height: 956.0 },
            Rect { x: -1920.0, y: -240.0, width: 1920.0, height: 1080.0 },
            Rect { x: 0.0, y: 956.0, width: 1440.0, height: 900.0 },
        ] {
            let hit = |x: f64, down: f64| {
                MenuBarHit::contains(Point { x, y: screen.max_y() - down }, screen, 33.0)
            };
            assert!(hit(screen.min_x(), 0.0));
            assert!(hit(screen.mid_x(), 0.0));
            assert!(hit(screen.mid_x(), 0.5));
            assert!(hit(screen.max_x() - 0.5, 32.5));
            assert!(!hit(screen.mid_x(), -0.5));
            assert!(!hit(screen.mid_x(), 33.0));
            assert!(!hit(screen.mid_x(), 100.0));
            assert!(!hit(screen.min_x() - 1.0, 0.0));
            assert!(!hit(screen.max_x(), 0.0));
        }

        let mut timing = LeaseTiming::default();
        assert!(!timing.current(0.0));
        timing.sent(0.0);
        assert!(!timing.overdue(9.0) && timing.overdue(10.0));
        timing.confirmed(1.0, 4.0);
        assert!(timing.current(3.0) && !timing.current(4.0));
        assert!(!timing.due(3.0));
        timing.changed();
        assert!(timing.due(3.0) && !timing.current(3.0));
        timing.sent(3.0);
        timing.changed();
        timing.confirmed(4.0, 5.0);
        assert!(timing.refresh_queued && !timing.current(4.0));
        timing.sent(4.0);
        timing.confirmed(5.0, 35.0);
        assert!(timing.current(5.0) && !timing.refresh_queued);
        assert!(!timing.due(14.0) && timing.due(15.0));
        assert!(!timing.current(30.0));

        for flags in 0..16 {
            let mut sleep = PendingDisplaySleep::default();
            let closed = flags & 1 != 0;
            let enabled = flags & 2 != 0;
            let just_closed = flags & 4 != 0;
            let verified = flags & 8 != 0;
            sleep.update(closed, enabled, just_closed);
            assert_eq!(sleep.consume(verified), flags == 15);
            sleep.update(closed, enabled, false);
            assert_eq!(sleep.consume(true), flags == 7);
            assert!(!sleep.consume(true));
        }

        for initial in [0.0f32, 0.01, 0.5, 1.0] {
            let mut last = initial;
            for frame in 1..=DisplayPolicy::FRAMES {
                let next = DisplayPolicy::brightness(initial, frame);
                assert!(next >= 0.0 && next <= last);
                last = next;
            }
            assert_eq!(last, 0.0);
        }

        assert_eq!(ControlCommand::parse(&["start", "15m"]), None);
        assert_eq!(ControlCommand::parse(&["start", "12h"]), Some(ControlCommand::Start(DurationChoice::Twelve)));
        assert_eq!(ControlCommand::parse(&["ensure", "forever"]), Some(ControlCommand::Ensure(DurationChoice::Forever)));
        assert_eq!(ControlCommand::parse(&["stop", "12h"]), None);
        assert_eq!(ControlCommand::parse(&["status"]), Some(ControlCommand::Status));
        assert_eq!(ControlCommand::parse(&["display", "on"]), Some(ControlCommand::Display(true)));
        assert_eq!(ControlCommand::parse(&["dim", "off"]), None);
    }
}
