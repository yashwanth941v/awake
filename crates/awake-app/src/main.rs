mod model;
mod panel;

use crate::model::AwakeModel;
use crate::panel::{AwakeSwitch, PANEL_WIDTH, PanelViews, reduce_motion_enabled};
use awake_core::control_name;
use awake_core::macos::{ControlPortServer, run_panel_dimmer_worker};
use awake_core::policy::{DurationChoice, MenuBarHit, Point, Rect, SessionOrigin};
use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, Message, define_class, msg_send, sel};
use objc2_app_kit::{
    NSAnimationContext, NSApplication, NSApplicationActivationPolicy, NSApplicationDelegate,
    NSEvent, NSEventMask, NSFontWeightMedium, NSImage, NSImageSymbolConfiguration, NSPopUpButton,
    NSPopover, NSPopoverBehavior, NSPopoverDelegate, NSScreen, NSSegmentedControl, NSStatusBar,
    NSStatusItem, NSWorkspace,
};
use objc2_core_foundation::CGSize;
use objc2_foundation::{
    NSNotification, NSObject, NSObjectProtocol, NSRectEdge, NSRunLoop, NSRunLoopCommonModes,
    NSString, NSTimer,
};
use std::cell::RefCell;
use std::ptr::NonNull;

struct AppState {
    model: AwakeModel,
    popover: Retained<NSPopover>,
    status_item: Option<Retained<NSStatusItem>>,
    panel: Option<PanelViews>,
    _control_port: Option<ControlPortServer>,
    global_monitor: Option<Retained<AnyObject>>,
    local_monitor: Option<Retained<AnyObject>>,
    anim_timer: Option<Retained<NSTimer>>,
    tick_counter: u32,
    hide_countdown: Option<u32>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = RefCell<Option<AppState>>]
    struct AwakeAppDelegate;

    unsafe impl NSObjectProtocol for AwakeAppDelegate {}

    unsafe impl NSApplicationDelegate for AwakeAppDelegate {
        #[unsafe(method(applicationDidFinishLaunching:))]
        fn did_finish_launching(&self, _notification: &NSNotification) {
            self.setup();
        }

        #[unsafe(method(applicationShouldHandleReopen:hasVisibleWindows:))]
        fn should_handle_reopen(&self, _sender: &NSApplication, _flag: bool) -> bool {
            self.reveal_menu();
            true
        }

        #[unsafe(method(applicationWillTerminate:))]
        fn will_terminate(&self, _notification: &NSNotification) {
            if let Some(ref mut st) = *self.ivars().borrow_mut() {
                st.model.stop("Stopped");
            }
        }
    }

    unsafe impl NSPopoverDelegate for AwakeAppDelegate {
        #[unsafe(method(popoverDidClose:))]
        fn popover_did_close(&self, _notification: &NSNotification) {
            self.on_popover_closed();
        }
    }

    impl AwakeAppDelegate {
        #[unsafe(method(statusItemClicked:))]
        fn status_item_clicked(&self, _sender: Option<&AnyObject>) {
            let is_shown = self
                .ivars()
                .borrow()
                .as_ref()
                .is_some_and(|st| st.popover.isShown());
            if is_shown {
                if let Some(ref st) = *self.ivars().borrow() {
                    unsafe { st.popover.performClose(None) };
                }
            } else {
                self.show_menu();
            }
        }

        #[unsafe(method(onTimer:))]
        fn on_timer(&self, _timer: &NSTimer) {
            self.on_tick();
        }

        #[unsafe(method(onAnimTick:))]
        fn on_anim_tick(&self, _timer: &NSTimer) {
            let mut stop_timer = true;
            if let Some(ref st) = *self.ivars().borrow() {
                if let Some(ref panel) = st.panel {
                    stop_timer = !panel.tick_animations();
                }
            }
            if stop_timer {
                if let Some(ref mut st) = *self.ivars().borrow_mut() {
                    if let Some(t) = st.anim_timer.take() {
                        t.invalidate();
                    }
                }
            }
        }

        #[unsafe(method(toggleSession:))]
        fn toggle_session(&self, _sender: Option<&AnyObject>) {
            self.mutate_and_sync(|m| {
                if m.active() {
                    m.stop("Stopped");
                } else {
                    m.start(SessionOrigin::Manual, None);
                }
            });
        }

        #[unsafe(method(durationChanged:))]
        fn duration_changed(&self, sender: &NSSegmentedControl) {
            let idx = sender.selectedSegment() as usize;
            if let Some(&choice) = DurationChoice::ALL.get(idx) {
                self.mutate_and_sync(|m| m.set_selected_duration(choice));
            }
        }

        #[unsafe(method(closedModeToggled:))]
        fn closed_mode_toggled(&self, sender: &AwakeSwitch) {
            let on = sender.is_on();
            self.mutate_and_sync(|m| m.set_closed_mode(on));
        }

        #[unsafe(method(keepDisplayToggled:))]
        fn keep_display_toggled(&self, sender: &AwakeSwitch) {
            let on = sender.is_on();
            self.mutate_and_sync(|m| m.set_keep_display(on));
        }

        #[unsafe(method(retryHelper:))]
        fn retry_helper(&self, _sender: Option<&AnyObject>) {
            self.mutate_and_sync(|m| m.probe());
        }

        #[unsafe(method(loginToggled:))]
        fn login_toggled(&self, sender: &AwakeSwitch) {
            let on = sender.is_on();
            self.mutate_and_sync(|m| m.set_login(on));
        }

        #[unsafe(method(autoToggled:))]
        fn auto_toggled(&self, sender: &AwakeSwitch) {
            let on = sender.is_on();
            self.mutate_and_sync(|m| m.set_automatic(on));
        }

        #[unsafe(method(cutoffChanged:))]
        fn cutoff_changed(&self, sender: &NSPopUpButton) {
            if let Some(item) = sender.selectedItem() {
                let val = item.tag() as i32;
                self.mutate_and_sync(|m| m.set_cutoff(val));
            }
        }

        #[unsafe(method(hideToggled:))]
        fn hide_toggled(&self, sender: &AwakeSwitch) {
            let on = sender.is_on();
            self.mutate_and_sync(|m| m.set_hide(on));
        }

        #[unsafe(method(accentToggled:))]
        fn accent_toggled(&self, sender: &AwakeSwitch) {
            let use_system = sender.is_on();
            self.mutate_and_sync(|m| m.set_use_awake_accent(!use_system));
        }

        #[unsafe(method(autoUpdatesToggled:))]
        fn auto_updates_toggled(&self, sender: &AwakeSwitch) {
            let on = sender.is_on();
            self.mutate_and_sync(|m| m.set_monthly_updates(on));
        }

        #[unsafe(method(checkUpdates:))]
        fn check_updates(&self, _sender: Option<&AnyObject>) {
            self.mutate_and_sync(|m| m.check_for_updates(true));
        }

        #[unsafe(method(installUpdate:))]
        fn install_update(&self, _sender: Option<&AnyObject>) {
            self.mutate_and_sync(|m| m.open_update_download());
        }

        #[unsafe(method(toggleSettings:))]
        fn toggle_settings(&self, _sender: Option<&AnyObject>) {
            self.mutate_and_sync(|m| m.show_details = !m.show_details);
        }

        #[unsafe(method(quitApp:))]
        fn quit_app(&self, _sender: Option<&AnyObject>) {
            let mtm = MainThreadMarker::from(self);
            NSApplication::sharedApplication(mtm).terminate(None);
        }
    }
);

impl AwakeAppDelegate {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(RefCell::new(None));
        unsafe { msg_send![super(this), init] }
    }

    fn setup(&self) {
        let mtm = MainThreadMarker::from(self);
        let popover = NSPopover::new(mtm);
        popover.setBehavior(NSPopoverBehavior::Transient);
        popover.setContentSize(CGSize::new(PANEL_WIDTH, 240.0));
        popover.setDelegate(Some(objc2::runtime::ProtocolObject::from_ref(self)));

        let mut model = AwakeModel::new();
        model.launch();

        // Register CFMessagePort control server for `awake` CLI
        let delegate_ptr = self as *const AwakeAppDelegate as usize;
        let control_port = ControlPortServer::listen(&control_name(), move |cmd| {
            let delegate = unsafe { &*(delegate_ptr as *const AwakeAppDelegate) };
            let mut reply = b"{}".to_vec();
            if let Some(ref mut st) = *delegate.ivars().borrow_mut() {
                reply = st.model.control(cmd);
                if let Some(ref panel) = st.panel {
                    panel.sync(&st.model);
                    st.popover.setContentSize(panel.fitting_size());
                }
            }
            delegate.refresh_status_item();
            reply
        });

        if control_port.is_none() {
            model.info =
                "Agents can’t reach Awake. Check whether another copy is running.".into();
        }

        *self.ivars().borrow_mut() = Some(AppState {
            model,
            popover,
            status_item: None,
            panel: None,
            _control_port: control_port,
            global_monitor: None,
            local_monitor: None,
            anim_timer: None,
            tick_counter: 0,
            hide_countdown: None,
        });

        self.refresh_status_item();

        // Fast 200ms timer drains async events immediately; runs full model.tick() every 2.0s (10 ticks)
        let timer = unsafe {
            NSTimer::timerWithTimeInterval_target_selector_userInfo_repeats(
                0.2,
                self,
                sel!(onTimer:),
                None,
                true,
            )
        };
        unsafe {
            NSRunLoop::mainRunLoop().addTimer_forMode(&timer, NSRunLoopCommonModes);
        }
    }

    fn resize_popover(popover: &NSPopover, size: CGSize, animated: bool) {
        let current = popover.contentSize();
        if (current.width - size.width).abs() < 0.5 && (current.height - size.height).abs() < 0.5 {
            return;
        }
        if animated && !reduce_motion_enabled() {
            let pop = popover.retain();
            let block = RcBlock::new(move |ctx: NonNull<NSAnimationContext>| {
                let ctx = unsafe { ctx.as_ref() };
                ctx.setDuration(0.34);
                ctx.setAllowsImplicitAnimation(true);
                unsafe {
                    let animator: Retained<NSPopover> = msg_send![&*pop, animator];
                    animator.setContentSize(size);
                }
            });
            NSAnimationContext::runAnimationGroup_completionHandler(&block, None);
        } else {
            popover.setContentSize(size);
        }
    }

    fn ensure_anim_timer(&self) {
        let mut guard = self.ivars().borrow_mut();
        let Some(ref mut st) = *guard else { return };
        if st.anim_timer.is_some() {
            return;
        }
        let timer = unsafe {
            NSTimer::timerWithTimeInterval_target_selector_userInfo_repeats(
                1.0 / 60.0,
                self,
                sel!(onAnimTick:),
                None,
                true,
            )
        };
        unsafe {
            NSRunLoop::mainRunLoop().addTimer_forMode(&timer, NSRunLoopCommonModes);
        }
        st.anim_timer = Some(timer);
    }

    fn mutate_and_sync<F: FnOnce(&mut AwakeModel)>(&self, f: F) {
        let mut needs_anim = false;
        if let Some(ref mut st) = *self.ivars().borrow_mut() {
            f(&mut st.model);
            if let Some(ref panel) = st.panel {
                panel.sync(&st.model);
                Self::resize_popover(&st.popover, panel.fitting_size(), true);
                needs_anim = panel.tick_animations();
            }
        }
        if needs_anim {
            self.ensure_anim_timer();
        }
        self.refresh_status_item();
    }

    fn on_tick(&self) {
        let mut needs_ui = false;
        let mut hide_now = false;
        if let Some(ref mut st) = *self.ivars().borrow_mut() {
            if st.model.drain_events() {
                needs_ui = true;
            }
            st.tick_counter = st.tick_counter.wrapping_add(1);
            if st.tick_counter % 10 == 0 {
                st.model.tick(false);
                needs_ui = true;
            }
            if let Some(rem) = st.hide_countdown {
                if rem == 0 {
                    st.hide_countdown = None;
                    if !st.popover.isShown() && st.model.should_hide_icon() {
                        hide_now = true;
                    }
                } else {
                    st.hide_countdown = Some(rem - 1);
                }
            }
            if needs_ui {
                if let Some(ref panel) = st.panel {
                    panel.sync(&st.model);
                    st.popover.setContentSize(panel.fitting_size());
                }
            }
        }
        if hide_now {
            if let Some(ref mut st) = *self.ivars().borrow_mut() {
                if let Some(item) = st.status_item.take() {
                    NSStatusBar::systemStatusBar().removeStatusItem(&item);
                }
            }
        } else if needs_ui {
            self.refresh_status_item();
        }
    }

    fn refresh_status_item(&self) {
        let mut guard = self.ivars().borrow_mut();
        let Some(ref mut st) = *guard else { return };

        let visible = !st.model.should_hide_icon();
        if visible || st.popover.isShown() {
            st.hide_countdown = None;
        } else if st.hide_countdown.is_none() {
            // 30s at 200ms per tick = 150 ticks
            st.hide_countdown = Some(150);
        }

        if st.status_item.is_none() {
            // NSSquareStatusItemLength == -2.0
            let item = NSStatusBar::systemStatusBar().statusItemWithLength(-2.0);
            st.status_item = Some(item);
        }

        let mtm = MainThreadMarker::from(self);
        if let Some(ref item) = st.status_item {
            if let Some(button) = item.button(mtm) {
                unsafe {
                    button.setTarget(Some(self));
                    button.setAction(Some(sel!(statusItemClicked:)));
                    let _: isize = msg_send![&*button, sendActionOn: NSEventMask::LeftMouseDown];
                }
                let sym_name = if st.model.active() {
                    "AwakeLaptopActive"
                } else {
                    "AwakeLaptopIdle"
                };
                let image = NSImage::imageNamed(&NSString::from_str(sym_name))
                    .and_then(|img| {
                        let cfg = NSImageSymbolConfiguration::configurationWithPointSize_weight(
                            14.0,
                            unsafe { NSFontWeightMedium },
                        );
                        img.imageWithSymbolConfiguration(&cfg).or(Some(img))
                    })
                    .or_else(|| {
                        let fallback = if st.model.active() {
                            "laptopcomputer.and.arrow.down"
                        } else {
                            "laptopcomputer"
                        };
                        NSImage::imageWithSystemSymbolName_accessibilityDescription(
                            &NSString::from_str(fallback),
                            Some(&NSString::from_str("Awake")),
                        )
                    });
                if let Some(ref img) = image {
                    img.setTemplate(true);
                }
                button.setImage(image.as_deref());
                button.setToolTip(Some(&NSString::from_str("Awake · CLI: awake status")));
            }
        }
    }

    fn show_menu(&self) {
        let mtm = MainThreadMarker::from(self);
        let mut guard = self.ivars().borrow_mut();
        let Some(ref mut st) = *guard else { return };
        if st.popover.isShown() {
            return;
        }
        let Some(button) = st.status_item.as_ref().and_then(|i| i.button(mtm)) else {
            return;
        };
        st.hide_countdown = None;
        st.model.opened();

        let panel = PanelViews::build(mtm, self);
        panel.sync(&st.model);
        let size = panel.fitting_size();
        st.popover.setContentViewController(Some(&panel.controller));
        st.popover.setContentSize(size);
        let reduce_motion = NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion();
        st.popover.setAnimates(!reduce_motion);
        st.popover
            .showRelativeToRect_ofView_preferredEdge(button.bounds(), &button, NSRectEdge::MinY);

        if let Some(win) = panel.controller.view().window() {
            win.makeKeyWindow();
        }
        st.panel = Some(panel);

        if st.global_monitor.is_none() {
            let delegate_ptr = self as *const AwakeAppDelegate as usize;
            let mask = NSEventMask::LeftMouseDown
                | NSEventMask::RightMouseDown
                | NSEventMask::OtherMouseDown;
            let block = RcBlock::new(move |_event: NonNull<NSEvent>| {
                let delegate = unsafe { &*(delegate_ptr as *const AwakeAppDelegate) };
                if let Some(ref st) = *delegate.ivars().borrow() {
                    if st.popover.isShown() {
                        unsafe { st.popover.performClose(None) };
                    }
                }
            });
            st.global_monitor =
                NSEvent::addGlobalMonitorForEventsMatchingMask_handler(mask, &block);

            let delegate_ptr2 = self as *const AwakeAppDelegate as usize;
            let local_block = RcBlock::new(move |event: NonNull<NSEvent>| -> *mut NSEvent {
                let delegate = unsafe { &*(delegate_ptr2 as *const AwakeAppDelegate) };
                let ev = unsafe { event.as_ref() };
                delegate.dismiss_in_menu_bar(ev);
                event.as_ptr()
            });
            st.local_monitor = unsafe {
                NSEvent::addLocalMonitorForEventsMatchingMask_handler(mask, &local_block)
            };
        }
    }

    fn dismiss_in_menu_bar(&self, event: &NSEvent) {
        let mtm = MainThreadMarker::from(self);
        let guard = self.ivars().borrow();
        let Some(ref st) = *guard else { return };
        if !st.popover.isShown() {
            return;
        }
        let ev_win = event.window(mtm);
        let btn_win = st
            .status_item
            .as_ref()
            .and_then(|i| i.button(mtm))
            .and_then(|b| b.window());
        let pop_win = st
            .popover
            .contentViewController()
            .and_then(|vc| vc.view().window());
        if ev_win == btn_win || ev_win == pop_win {
            return;
        }
        let pt_in_win = event.locationInWindow();
        let screen_pt = if let Some(ref w) = ev_win {
            let r = w.convertRectToScreen(objc2_core_foundation::CGRect::new(
                pt_in_win,
                CGSize::new(0.0, 0.0),
            ));
            Point {
                x: r.origin.x,
                y: r.origin.y,
            }
        } else {
            Point {
                x: pt_in_win.x,
                y: pt_in_win.y,
            }
        };
        let thickness = NSStatusBar::systemStatusBar().thickness();
        let screens = NSScreen::screens(mtm);
        for i in 0..screens.count() {
            let screen = screens.objectAtIndex(i);
            let f = screen.frame();
            let vf = screen.visibleFrame();
            let h = thickness
                .max(screen.safeAreaInsets().top)
                .max((f.origin.y + f.size.height) - (vf.origin.y + vf.size.height));
            let rect = Rect {
                x: f.origin.x,
                y: f.origin.y,
                width: f.size.width,
                height: f.size.height,
            };
            if MenuBarHit::contains(screen_pt, rect, h) {
                unsafe { st.popover.performClose(None) };
                return;
            }
        }
    }

    fn on_popover_closed(&self) {
        {
            let mut guard = self.ivars().borrow_mut();
            let Some(ref mut st) = *guard else { return };
            if let Some(mon) = st.global_monitor.take() {
                unsafe {
                    NSEvent::removeMonitor(&mon);
                }
            }
            if let Some(mon) = st.local_monitor.take() {
                unsafe {
                    NSEvent::removeMonitor(&mon);
                }
            }
            if let Some(t) = st.anim_timer.take() {
                t.invalidate();
            }
            st.popover.setContentViewController(None);
            st.panel = None;
            st.model.show_details = false;
            st.model.manual_reveal = false;
        }
        self.refresh_status_item();
    }

    fn reveal_menu(&self) {
        if let Some(ref mut st) = *self.ivars().borrow_mut() {
            st.model.manual_reveal = true;
        }
        self.refresh_status_item();
        self.show_menu();
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.as_slice() == ["--dim-closed-panel"] {
        std::process::exit(run_panel_dimmer_worker());
    }
    if matches!(args.first().map(String::as_str), Some("--help" | "-h")) {
        println!(
            "Use /usr/local/bin/awake status for live state or /usr/local/bin/awake --help for commands."
        );
        return;
    }

    let mtm = MainThreadMarker::new().expect("Awake must run on the main thread");
    let app = NSApplication::sharedApplication(mtm);
    app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
    let delegate = AwakeAppDelegate::new(mtm);
    app.setDelegate(Some(objc2::runtime::ProtocolObject::from_ref(&*delegate)));
    app.run();
}
