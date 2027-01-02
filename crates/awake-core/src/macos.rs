#![allow(non_camel_case_types, non_upper_case_globals, clippy::missing_safety_doc)]

use crate::policy::{DisplayPolicy, Power};
use std::ffi::{CStr, CString, c_char, c_void};
use std::ptr;

type CFTypeRef = *const c_void;
type CFAllocatorRef = *const c_void;
type CFStringRef = *const c_void;
type CFArrayRef = *const c_void;
type CFDictionaryRef = *const c_void;
type CFDataRef = *const c_void;
type CFBooleanRef = *const c_void;
type CFNumberRef = *const c_void;
type CFIndex = isize;
type CFTimeInterval = f64;
type CFMessagePortRef = *mut c_void;
type CFRunLoopSourceRef = *mut c_void;
type CFRunLoopRef = *mut c_void;
type CFRunLoopMode = CFStringRef;

type mach_port_t = u32;
type io_object_t = u32;
type io_service_t = io_object_t;
type io_registry_entry_t = io_object_t;
type IOReturn = i32;
type IOPMAssertionID = u32;
type IOPMAssertionLevel = u32;
type CGDirectDisplayID = u32;
type CGError = i32;

const kCFStringEncodingUTF8: u32 = 0x0800_0100;
const kCFNumberIntType: isize = 9;
const kCFMessagePortSuccess: i32 = 0;
const kIOMainPortDefault: mach_port_t = 0;
const kIOReturnSuccess: IOReturn = 0;
const kIOPMAssertionLevelOn: IOPMAssertionLevel = 255;

#[repr(C)]
struct CFMessagePortContext {
    version: CFIndex,
    info: *mut c_void,
    retain: Option<extern "C" fn(*const c_void) -> *const c_void>,
    release: Option<extern "C" fn(*const c_void)>,
    copy_description: Option<extern "C" fn(*const c_void) -> CFStringRef>,
}

type CFMessagePortCallBack = extern "C" fn(
    local: CFMessagePortRef,
    msgid: i32,
    data: CFDataRef,
    info: *mut c_void,
) -> CFDataRef;

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    static kCFRunLoopDefaultMode: CFRunLoopMode;
    static kCFRunLoopCommonModes: CFRunLoopMode;

    fn CFRelease(cf: CFTypeRef);
    fn CFGetTypeID(cf: CFTypeRef) -> usize;
    fn CFBooleanGetTypeID() -> usize;
    fn CFBooleanGetValue(boolean: CFBooleanRef) -> u8;
    fn CFNumberGetTypeID() -> usize;
    fn CFNumberGetValue(number: CFNumberRef, the_type: isize, value_ptr: *mut c_void) -> u8;
    fn CFStringGetTypeID() -> usize;
    fn CFStringCreateWithCString(
        alloc: CFAllocatorRef,
        c_str: *const c_char,
        encoding: u32,
    ) -> CFStringRef;
    fn CFStringGetCString(
        the_string: CFStringRef,
        buffer: *mut c_char,
        buffer_size: CFIndex,
        encoding: u32,
    ) -> u8;
    fn CFArrayGetCount(the_array: CFArrayRef) -> CFIndex;
    fn CFArrayGetValueAtIndex(the_array: CFArrayRef, idx: CFIndex) -> *const c_void;
    fn CFDictionaryGetValue(the_dict: CFDictionaryRef, key: *const c_void) -> *const c_void;
    fn CFDataCreate(alloc: CFAllocatorRef, bytes: *const u8, length: CFIndex) -> CFDataRef;
    fn CFDataGetLength(the_data: CFDataRef) -> CFIndex;
    fn CFDataGetBytePtr(the_data: CFDataRef) -> *const u8;

    fn CFMessagePortCreateLocal(
        allocator: CFAllocatorRef,
        name: CFStringRef,
        callout: CFMessagePortCallBack,
        context: *mut CFMessagePortContext,
        should_free_info: *mut u8,
    ) -> CFMessagePortRef;
    fn CFMessagePortCreateRemote(allocator: CFAllocatorRef, name: CFStringRef) -> CFMessagePortRef;
    fn CFMessagePortSendRequest(
        remote: CFMessagePortRef,
        msgid: i32,
        data: CFDataRef,
        send_timeout: CFTimeInterval,
        rcv_timeout: CFTimeInterval,
        reply_mode: CFStringRef,
        return_data: *mut CFDataRef,
    ) -> i32;
    fn CFMessagePortCreateRunLoopSource(
        allocator: CFAllocatorRef,
        local: CFMessagePortRef,
        order: CFIndex,
    ) -> CFRunLoopSourceRef;
    fn CFMessagePortInvalidate(ms: CFMessagePortRef);
    fn CFRunLoopGetMain() -> CFRunLoopRef;
    fn CFRunLoopAddSource(rl: CFRunLoopRef, source: CFRunLoopSourceRef, mode: CFRunLoopMode);
}

#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    fn IOPSCopyPowerSourcesInfo() -> CFTypeRef;
    fn IOPSCopyPowerSourcesList(blob: CFTypeRef) -> CFArrayRef;
    fn IOPSGetProvidingPowerSourceType(snapshot: CFTypeRef) -> CFStringRef;
    fn IOPSGetPowerSourceDescription(blob: CFTypeRef, ps: CFTypeRef) -> CFDictionaryRef;

    fn IOServiceMatching(name: *const c_char) -> CFDictionaryRef;
    fn IOServiceGetMatchingService(
        main_port: mach_port_t,
        matching: CFDictionaryRef,
    ) -> io_service_t;
    fn IOObjectRelease(object: io_object_t) -> IOReturn;
    fn IORegistryEntryCreateCFProperty(
        entry: io_registry_entry_t,
        key: CFStringRef,
        allocator: CFAllocatorRef,
        options: u32,
    ) -> CFTypeRef;

    fn IOPMAssertionCreateWithName(
        assertion_type: CFStringRef,
        assertion_level: IOPMAssertionLevel,
        assertion_name: CFStringRef,
        assertion_id: *mut IOPMAssertionID,
    ) -> IOReturn;
    fn IOPMAssertionRelease(assertion_id: IOPMAssertionID) -> IOReturn;
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGGetOnlineDisplayList(
        max_displays: u32,
        online_displays: *mut CGDirectDisplayID,
        display_count: *mut u32,
    ) -> CGError;
    fn CGDisplayIsBuiltin(display: CGDirectDisplayID) -> u32;
    fn CGDisplayIsInMirrorSet(display: CGDirectDisplayID) -> u32;
    fn CGDisplayIsActive(display: CGDirectDisplayID) -> u32;
    fn CGDisplayIsAsleep(display: CGDirectDisplayID) -> u32;
}

fn cf_str(s: &str) -> CFStringRef {
    let c = CString::new(s).unwrap();
    unsafe { CFStringCreateWithCString(ptr::null(), c.as_ptr(), kCFStringEncodingUTF8) }
}

unsafe fn cf_string_to_rust(s: CFStringRef) -> Option<String> {
    if s.is_null() || unsafe { CFGetTypeID(s) != CFStringGetTypeID() } {
        return None;
    }
    let mut buf = [0u8; 256];
    let ok = unsafe {
        CFStringGetCString(
            s,
            buf.as_mut_ptr() as *mut c_char,
            buf.len() as CFIndex,
            kCFStringEncodingUTF8,
        )
    };
    if ok == 0 {
        return None;
    }
    let cstr = unsafe { CStr::from_ptr(buf.as_ptr() as *const c_char) };
    cstr.to_str().ok().map(|s| s.to_string())
}

pub fn read_power() -> Power {
    unsafe {
        let info = IOPSCopyPowerSourcesInfo();
        if info.is_null() {
            return Power {
                ac: false,
                percent: None,
            };
        }
        let list = IOPSCopyPowerSourcesList(info);
        if list.is_null() {
            CFRelease(info);
            return Power {
                ac: false,
                percent: None,
            };
        }
        let ac = cf_string_to_rust(IOPSGetProvidingPowerSourceType(info)).as_deref()
            == Some("AC Power");

        let type_key = cf_str("Type");
        let cap_key = cf_str("Current Capacity");
        let count = CFArrayGetCount(list);
        let mut percent = None;
        for i in 0..count {
            let source = CFArrayGetValueAtIndex(list, i);
            let desc = IOPSGetPowerSourceDescription(info, source);
            if desc.is_null() {
                continue;
            }
            let ps_type = CFDictionaryGetValue(desc, type_key);
            if cf_string_to_rust(ps_type).as_deref() != Some("InternalBattery") {
                continue;
            }
            let cap = CFDictionaryGetValue(desc, cap_key);
            if !cap.is_null() && CFGetTypeID(cap) == CFNumberGetTypeID() {
                let mut val: i32 = 0;
                if CFNumberGetValue(cap, kCFNumberIntType, (&mut val as *mut i32) as *mut c_void)
                    != 0
                {
                    percent = Some(val);
                    break;
                }
            }
        }
        CFRelease(type_key);
        CFRelease(cap_key);
        CFRelease(list);
        CFRelease(info);
        Power { ac, percent }
    }
}

fn read_root_domain_bool(prop: &str) -> Option<bool> {
    unsafe {
        let cname = CString::new("IOPMrootDomain").unwrap();
        let matching = IOServiceMatching(cname.as_ptr());
        if matching.is_null() {
            return None;
        }
        let root = IOServiceGetMatchingService(kIOMainPortDefault, matching);
        if root == 0 {
            return None;
        }
        let key = cf_str(prop);
        let val = IORegistryEntryCreateCFProperty(root, key, ptr::null(), 0);
        CFRelease(key);
        IOObjectRelease(root);
        if val.is_null() {
            return None;
        }
        let result = if CFGetTypeID(val) == CFBooleanGetTypeID() {
            Some(CFBooleanGetValue(val) != 0)
        } else {
            None
        };
        CFRelease(val);
        result
    }
}

pub fn lid_closed() -> Option<bool> {
    read_root_domain_bool("AppleClamshellState")
}

pub fn sleep_disabled() -> Option<bool> {
    read_root_domain_bool("SleepDisabled")
}

pub struct SleepAssertion {
    id: IOPMAssertionID,
}

impl SleepAssertion {
    pub fn acquire_system(reason: &str) -> Option<Self> {
        Self::acquire("PreventUserIdleSystemSleep", reason)
    }

    pub fn acquire_display(reason: &str) -> Option<Self> {
        Self::acquire("PreventUserIdleDisplaySleep", reason)
    }

    fn acquire(assertion_type: &str, reason: &str) -> Option<Self> {
        unsafe {
            let ty = cf_str(assertion_type);
            let name = cf_str(reason);
            let mut id: IOPMAssertionID = 0;
            let rc = IOPMAssertionCreateWithName(ty, kIOPMAssertionLevelOn, name, &mut id);
            CFRelease(ty);
            CFRelease(name);
            if rc == kIOReturnSuccess {
                Some(Self { id })
            } else {
                None
            }
        }
    }

    pub fn release(mut self) -> bool {
        if self.id == 0 {
            return true;
        }
        let rc = unsafe { IOPMAssertionRelease(self.id) };
        if rc == kIOReturnSuccess {
            self.id = 0;
            true
        } else {
            false
        }
    }
}

impl Drop for SleepAssertion {
    fn drop(&mut self) {
        if self.id != 0 {
            unsafe {
                IOPMAssertionRelease(self.id);
            }
            self.id = 0;
        }
    }
}

pub struct DisplayHold {
    assertion: Option<SleepAssertion>,
}

impl DisplayHold {
    pub fn new() -> Self {
        Self { assertion: None }
    }

    pub fn held(&self) -> bool {
        self.assertion.is_some()
    }

    pub fn update(&mut self, wanted: bool) -> bool {
        if wanted == self.held() {
            return true;
        }
        if !wanted {
            if let Some(a) = self.assertion.take() {
                if !a.release() {
                    return false;
                }
            }
            return true;
        }
        if let Some(a) = SleepAssertion::acquire_display("Awake - GUI session") {
            self.assertion = Some(a);
            true
        } else {
            false
        }
    }
}

impl Default for DisplayHold {
    fn default() -> Self {
        Self::new()
    }
}

pub fn has_external_display() -> bool {
    let mut ids = [0u32; 32];
    let mut count = 0u32;
    let rc = unsafe { CGGetOnlineDisplayList(32, ids.as_mut_ptr(), &mut count) };
    if rc != 0 {
        return false;
    }
    ids[..count as usize]
        .iter()
        .any(|&id| unsafe { CGDisplayIsBuiltin(id) == 0 })
}

pub fn single_panel() -> Option<u32> {
    let mut ids = [0u32; 32];
    let mut count = 0u32;
    let rc = unsafe { CGGetOnlineDisplayList(32, ids.as_mut_ptr(), &mut count) };
    if rc != 0 || count != 1 {
        return None;
    }
    let id = ids[0];
    unsafe {
        if CGDisplayIsBuiltin(id) != 0
            && CGDisplayIsInMirrorSet(id) == 0
            && CGDisplayIsActive(id) != 0
            && CGDisplayIsAsleep(id) == 0
        {
            Some(id)
        } else {
            None
        }
    }
}

pub fn built_in_only() -> bool {
    single_panel().is_some()
}

pub fn request_display_sleep() -> bool {
    use std::process::{Command, Stdio};
    Command::new("/usr/bin/pmset")
        .args(DisplayPolicy::ARGUMENTS)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

/// Runs the `--dim-closed-panel` child worker process.
pub fn run_panel_dimmer_worker() -> i32 {
    unsafe {
        if libc::getuid() == 0 || lid_closed() != Some(true) || sleep_disabled() != Some(true) {
            return 2;
        }
        let Some(id) = single_panel() else { return 2 };
        let path = CString::new(
            "/System/Library/PrivateFrameworks/DisplayServices.framework/DisplayServices",
        )
        .unwrap();
        let lib = libc::dlopen(path.as_ptr(), libc::RTLD_LAZY);
        if lib.is_null() {
            return 2;
        }
        let get_sym = CString::new("DisplayServicesGetBrightness").unwrap();
        let set_sym = CString::new("DisplayServicesSetBrightness").unwrap();
        let reader = libc::dlsym(lib, get_sym.as_ptr());
        let writer = libc::dlsym(lib, set_sym.as_ptr());
        if reader.is_null() || writer.is_null() {
            return 2;
        }
        let get_fn: extern "C" fn(u32, *mut f32) -> i32 = std::mem::transmute(reader);
        let set_fn: extern "C" fn(u32, f32) -> i32 = std::mem::transmute(writer);

        let mut initial: f32 = 0.0;
        if get_fn(id, &mut initial) != 0 || !(0.0..=1.0).contains(&initial) {
            return 2;
        }
        if initial == 0.0 {
            return 0;
        }
        let mut pfd = libc::pollfd {
            fd: libc::STDIN_FILENO,
            events: libc::POLLIN,
            revents: 0,
        };
        for step in 1..=DisplayPolicy::FRAMES {
            if libc::poll(&mut pfd, 1, 0) != 0
                || libc::getppid() == 1
                || single_panel() != Some(id)
                || lid_closed() != Some(true)
            {
                return 3;
            }
            if set_fn(id, DisplayPolicy::brightness(initial, step)) != 0 {
                return 2;
            }
            libc::usleep(16_000);
        }
        libc::usleep(100_000);
        if lid_closed() != Some(true) || single_panel() != Some(id) {
            return 3;
        }
        let mut final_val: f32 = 0.0;
        if get_fn(id, &mut final_val) == 0 && (0.0..=0.01).contains(&final_val) {
            0
        } else {
            2
        }
    }
}

pub fn cf_message_port_exists(name: &str) -> bool {
    unsafe {
        let cf_name = cf_str(name);
        let port = CFMessagePortCreateRemote(ptr::null(), cf_name);
        CFRelease(cf_name);
        if port.is_null() {
            false
        } else {
            CFRelease(port);
            true
        }
    }
}

pub fn cf_message_port_send(
    name: &str,
    payload: &[u8],
    send_timeout: f64,
    recv_timeout: f64,
) -> Option<Vec<u8>> {
    unsafe {
        let cf_name = cf_str(name);
        let port = CFMessagePortCreateRemote(ptr::null(), cf_name);
        CFRelease(cf_name);
        if port.is_null() {
            return None;
        }
        let req = CFDataCreate(ptr::null(), payload.as_ptr(), payload.len() as CFIndex);
        let mut reply: CFDataRef = ptr::null();
        let code = CFMessagePortSendRequest(
            port,
            1,
            req,
            send_timeout,
            recv_timeout,
            kCFRunLoopDefaultMode,
            &mut reply,
        );
        CFRelease(req);
        CFRelease(port);
        if code != kCFMessagePortSuccess || reply.is_null() {
            return None;
        }
        let len = CFDataGetLength(reply) as usize;
        let ptr = CFDataGetBytePtr(reply);
        let bytes = if len > 0 && !ptr.is_null() {
            std::slice::from_raw_parts(ptr, len).to_vec()
        } else {
            Vec::new()
        };
        CFRelease(reply);
        Some(bytes)
    }
}

pub struct ControlPortServer {
    port: CFMessagePortRef,
    _callback_box: *mut Box<dyn Fn(&str) -> Vec<u8>>,
}

extern "C" fn control_port_trampoline(
    _local: CFMessagePortRef,
    _msgid: i32,
    data: CFDataRef,
    info: *mut c_void,
) -> CFDataRef {
    if info.is_null() || data.is_null() {
        return ptr::null();
    }
    unsafe {
        let len = CFDataGetLength(data);
        if !(0..100).contains(&len) {
            return ptr::null();
        }
        let bytes = std::slice::from_raw_parts(CFDataGetBytePtr(data), len as usize);
        let text = String::from_utf8_lossy(bytes);
        let cb = &*(info as *const Box<dyn Fn(&str) -> Vec<u8>>);
        let response = cb(&text);
        CFDataCreate(
            ptr::null(),
            response.as_ptr(),
            response.len() as CFIndex,
        )
    }
}

impl ControlPortServer {
    pub fn listen<F>(name: &str, handler: F) -> Option<Self>
    where
        F: Fn(&str) -> Vec<u8> + 'static,
    {
        let boxed: Box<Box<dyn Fn(&str) -> Vec<u8>>> = Box::new(Box::new(handler));
        let raw = Box::into_raw(boxed);
        unsafe {
            let mut ctx = CFMessagePortContext {
                version: 0,
                info: raw as *mut c_void,
                retain: None,
                release: None,
                copy_description: None,
            };
            let cf_name = cf_str(name);
            let port = CFMessagePortCreateLocal(
                ptr::null(),
                cf_name,
                control_port_trampoline,
                &mut ctx,
                ptr::null_mut(),
            );
            CFRelease(cf_name);
            if port.is_null() {
                drop(Box::from_raw(raw));
                return None;
            }
            let source = CFMessagePortCreateRunLoopSource(ptr::null(), port, 0);
            if source.is_null() {
                CFMessagePortInvalidate(port);
                CFRelease(port);
                drop(Box::from_raw(raw));
                return None;
            }
            CFRunLoopAddSource(CFRunLoopGetMain(), source, kCFRunLoopCommonModes);
            CFRelease(source);
            Some(Self {
                port,
                _callback_box: raw,
            })
        }
    }
}

impl Drop for ControlPortServer {
    fn drop(&mut self) {
        unsafe {
            if !self.port.is_null() {
                CFMessagePortInvalidate(self.port);
                CFRelease(self.port);
            }
            if !self._callback_box.is_null() {
                drop(Box::from_raw(self._callback_box));
            }
        }
    }
}

/// Minimal, zero-dependency `libxpc` bindings (part of macOS `libSystem`) for
/// App <-> Privileged Helper (`com.yashwanth.awake.guard`) communication.
pub mod xpc {
    use std::ffi::{CStr, CString, c_char, c_void};
    use std::ptr;

    pub type xpc_object_t = *mut c_void;
    pub type xpc_connection_t = xpc_object_t;
    pub type xpc_type_t = *const c_void;
    pub type dispatch_queue_t = *mut c_void;

    pub const XPC_CONNECTION_MACH_SERVICE_LISTENER: u64 = 1 << 0;
    pub const XPC_CONNECTION_MACH_SERVICE_PRIVILEGED: u64 = 1 << 1;

    unsafe extern "C" {
        pub static _xpc_type_connection: c_void;
        pub static _xpc_type_dictionary: c_void;
        pub static _xpc_type_error: c_void;

        pub fn xpc_get_type(object: xpc_object_t) -> xpc_type_t;
        pub fn xpc_release(object: xpc_object_t);
        pub fn xpc_retain(object: xpc_object_t) -> xpc_object_t;

        pub fn xpc_dictionary_create(
            keys: *const *const c_char,
            values: *const xpc_object_t,
            count: usize,
        ) -> xpc_object_t;
        pub fn xpc_dictionary_create_reply(original: xpc_object_t) -> xpc_object_t;
        pub fn xpc_dictionary_set_string(
            xdict: xpc_object_t,
            key: *const c_char,
            string: *const c_char,
        );
        pub fn xpc_dictionary_set_double(xdict: xpc_object_t, key: *const c_char, value: f64);
        pub fn xpc_dictionary_set_int64(xdict: xpc_object_t, key: *const c_char, value: i64);
        pub fn xpc_dictionary_get_string(
            xdict: xpc_object_t,
            key: *const c_char,
        ) -> *const c_char;
        pub fn xpc_dictionary_get_double(xdict: xpc_object_t, key: *const c_char) -> f64;
        pub fn xpc_dictionary_get_int64(xdict: xpc_object_t, key: *const c_char) -> i64;

        pub fn xpc_connection_create_mach_service(
            name: *const c_char,
            targetq: dispatch_queue_t,
            flags: u64,
        ) -> xpc_connection_t;
        pub fn xpc_connection_set_event_handler(
            connection: xpc_connection_t,
            handler: *const c_void,
        );
        pub fn xpc_connection_set_context(connection: xpc_connection_t, context: *mut c_void);
        pub fn xpc_connection_get_context(connection: xpc_connection_t) -> *mut c_void;
        pub fn xpc_connection_set_finalizer_f(
            connection: xpc_connection_t,
            finalizer: extern "C" fn(*mut c_void),
        );
        pub fn xpc_connection_resume(connection: xpc_connection_t);
        pub fn xpc_connection_cancel(connection: xpc_connection_t);
        pub fn xpc_connection_send_message(connection: xpc_connection_t, message: xpc_object_t);
        pub fn xpc_connection_send_message_with_reply_sync(
            connection: xpc_connection_t,
            message: xpc_object_t,
        ) -> xpc_object_t;
        pub fn xpc_connection_get_euid(connection: xpc_connection_t) -> libc::uid_t;
        pub fn xpc_connection_set_peer_code_signing_requirement(
            connection: xpc_connection_t,
            requirement: *const c_char,
        ) -> i32;

        pub static _NSConcreteStackBlock: c_void;
        pub static _NSConcreteGlobalBlock: c_void;

        pub fn dispatch_queue_create(
            label: *const c_char,
            attr: *const c_void,
        ) -> dispatch_queue_t;
        pub fn dispatch_main() -> !;
    }

    #[repr(C)]
    struct BlockDescriptor {
        reserved: usize,
        size: usize,
    }

    #[repr(C)]
    pub struct ContextBlock {
        isa: *const c_void,
        flags: i32,
        reserved: i32,
        invoke: extern "C" fn(*mut ContextBlock, xpc_object_t),
        descriptor: *const BlockDescriptor,
        pub ctx: *mut c_void,
    }

    static CTX_BLOCK_DESC: BlockDescriptor = BlockDescriptor {
        reserved: 0,
        size: std::mem::size_of::<ContextBlock>(),
    };

    /// Install an XPC event handler carrying an arbitrary pointer `ctx`.
    /// `xpc_connection_set_event_handler` calls `_Block_copy` internally, copying
    /// the stack block (including `ctx`) onto the heap.
    pub unsafe fn set_event_handler_with_ctx(
        conn: xpc_connection_t,
        invoke: extern "C" fn(*mut ContextBlock, xpc_object_t),
        ctx: *mut c_void,
    ) {
        let block = ContextBlock {
            isa: unsafe { &_NSConcreteStackBlock as *const c_void },
            flags: 0,
            reserved: 0,
            invoke,
            descriptor: &CTX_BLOCK_DESC,
            ctx,
        };
        unsafe {
            xpc_connection_set_event_handler(conn, (&block as *const ContextBlock) as *const c_void);
        }
    }

    pub unsafe fn is_type(obj: xpc_object_t, ty: *const c_void) -> bool {
        !obj.is_null() && unsafe { xpc_get_type(obj) == ty }
    }

    pub unsafe fn dict_get_str(dict: xpc_object_t, key: &str) -> Option<String> {
        let k = CString::new(key).ok()?;
        let p = unsafe { xpc_dictionary_get_string(dict, k.as_ptr()) };
        if p.is_null() {
            None
        } else {
            unsafe { CStr::from_ptr(p) }.to_str().ok().map(String::from)
        }
    }

    pub unsafe fn dict_set_str(dict: xpc_object_t, key: &str, val: &str) {
        if let (Ok(k), Ok(v)) = (CString::new(key), CString::new(val)) {
            unsafe { xpc_dictionary_set_string(dict, k.as_ptr(), v.as_ptr()) };
        }
    }

    /// Synchronous helper client connection over privileged Mach XPC service.
    pub struct GuardClient {
        conn: xpc_connection_t,
    }

    unsafe impl Send for GuardClient {}
    unsafe impl Sync for GuardClient {}

    extern "C" fn noop_handler(_block: *mut ContextBlock, _event: xpc_object_t) {}

    impl GuardClient {
        pub fn connect(service: &str) -> Option<Self> {
            let name = CString::new(service).ok()?;
            unsafe {
                let conn = xpc_connection_create_mach_service(
                    name.as_ptr(),
                    ptr::null_mut(),
                    XPC_CONNECTION_MACH_SERVICE_PRIVILEGED,
                );
                if conn.is_null() {
                    return None;
                }
                set_event_handler_with_ctx(conn, noop_handler, ptr::null_mut());
                xpc_connection_resume(conn);
                Some(Self { conn })
            }
        }

        pub fn check(&self) -> Result<String, ()> {
            unsafe {
                let req = xpc_dictionary_create(ptr::null(), ptr::null(), 0);
                dict_set_str(req, "op", "check");
                let reply = xpc_connection_send_message_with_reply_sync(self.conn, req);
                xpc_release(req);
                if !is_type(reply, &_xpc_type_dictionary as *const c_void) {
                    if !reply.is_null() {
                        xpc_release(reply);
                    }
                    return Err(());
                }
                let res = dict_get_str(reply, "result").unwrap_or_default();
                xpc_release(reply);
                Ok(res)
            }
        }

        pub fn hold(&self, seconds: f64, floor: i32) -> Result<String, ()> {
            unsafe {
                let req = xpc_dictionary_create(ptr::null(), ptr::null(), 0);
                dict_set_str(req, "op", "hold");
                let k_sec = CString::new("seconds").unwrap();
                let k_floor = CString::new("floor").unwrap();
                xpc_dictionary_set_double(req, k_sec.as_ptr(), seconds);
                xpc_dictionary_set_int64(req, k_floor.as_ptr(), i64::from(floor));
                let reply = xpc_connection_send_message_with_reply_sync(self.conn, req);
                xpc_release(req);
                if !is_type(reply, &_xpc_type_dictionary as *const c_void) {
                    if !reply.is_null() {
                        xpc_release(reply);
                    }
                    return Err(());
                }
                let res = dict_get_str(reply, "result").unwrap_or_default();
                xpc_release(reply);
                Ok(res)
            }
        }

        pub fn release_lease(&self) {
            unsafe {
                let req = xpc_dictionary_create(ptr::null(), ptr::null(), 0);
                dict_set_str(req, "op", "release");
                xpc_connection_send_message(self.conn, req);
                xpc_release(req);
            }
        }
    }

    impl Drop for GuardClient {
        fn drop(&mut self) {
            if !self.conn.is_null() {
                unsafe {
                    xpc_connection_cancel(self.conn);
                    xpc_release(self.conn);
                }
                self.conn = ptr::null_mut();
            }
        }
    }
}
