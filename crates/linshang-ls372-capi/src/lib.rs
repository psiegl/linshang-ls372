//! C API of linshang-ls372. `include/ls372.h` documents it; keep both in step.

use std::cell::RefCell;
use std::ffi::{CStr, CString, c_char, c_void};
use std::ptr;
use std::time::Duration;

use linshang_ls372::{Error, HistoryEntry, Language, Meter, Reading, SPECTRUM_LEN, Settings};

/// `ls372_status`
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(missing_docs)]
pub enum Status {
    Ok = 0,
    Argument = 1,
    NotFound = 2,
    Open = 3,
    Io = 4,
    Timeout = 5,
    Reply = 6,
    Refused = 7,
    OutOfStep = 8,
    Disconnected = 9,
    Calibration = 10,
}

/// `ls372_reading`
#[repr(C)]
#[allow(missing_docs)]
pub struct CReading {
    pub lab: [f64; 3],
    pub luv: [f64; 3],
    pub lch: [f64; 3],
    pub xyz: [f64; 3],
    pub yxy: [f64; 3],
    pub rgb: [u8; 3],
}

impl From<Reading> for CReading {
    fn from(r: Reading) -> Self {
        let xyz = r.xyz();
        CReading {
            lab: [r.lab.l, r.lab.a, r.lab.b],
            luv: [r.luv.l, r.luv.u, r.luv.v],
            lch: [r.lch.l, r.lch.c, r.lch.h],
            xyz: [xyz.x, xyz.y, xyz.z],
            yxy: [r.yxy.luminance, r.yxy.x, r.yxy.y],
            rgb: r.rgb,
        }
    }
}

/// `ls372_settings`
#[repr(C)]
#[allow(missing_docs)]
pub struct CSettings {
    pub language: i32,
    pub auto_off: i32,
    pub auto_off_minutes: i32,
}

impl From<Settings> for CSettings {
    fn from(s: Settings) -> Self {
        CSettings {
            language: s.language.code().into(),
            auto_off: s.auto_off.into(),
            auto_off_minutes: s.auto_off_minutes.into(),
        }
    }
}

/// `ls372_history_entry`
#[repr(C)]
#[allow(missing_docs)]
pub struct CHistoryEntry {
    pub name: [u8; 52],
    pub lab: [f64; 3],
}

impl From<HistoryEntry> for CHistoryEntry {
    fn from(e: HistoryEntry) -> Self {
        // 16 bytes on the meter; each can become a replacement character of 3.
        let mut name = [0; 52];
        let len = e.name.len().min(name.len() - 1);
        name[..len].copy_from_slice(&e.name.as_bytes()[..len]);
        CHistoryEntry { name, lab: [e.lab.l, e.lab.a, e.lab.b] }
    }
}

thread_local! {
    static LAST_ERROR: RefCell<CString> = RefCell::default();
}

fn fail(status: Status, message: &str) -> Status {
    let message = CString::new(message.replace('\0', " ")).unwrap_or_default();
    LAST_ERROR.with(|e| *e.borrow_mut() = message);
    status
}

fn fail_with(e: &Error) -> Status {
    let status = match e {
        Error::NotFound => Status::NotFound,
        Error::Open(_) => Status::Open,
        Error::Timeout => Status::Timeout,
        Error::BadReply(_) => Status::Reply,
        Error::Refused(_) => Status::Refused,
        Error::OutOfStep => Status::OutOfStep,
        Error::Disconnected => Status::Disconnected,
        Error::Calibration(_) => Status::Calibration,
        Error::Invalid(_) => Status::Argument,
        _ => Status::Io,
    };
    fail(status, &e.to_string())
}

/// Runs `call` on the meter and stores its result in `out`.
///
/// # Safety
/// `meter` must be NULL or from `ls372_open`; `out` NULL or writable.
unsafe fn store<T, U: From<T>>(
    meter: *mut Meter,
    out: *mut U,
    call: impl FnOnce(&Meter) -> linshang_ls372::Result<T>,
) -> Status {
    // SAFETY: the caller promises a valid meter; threads may share it.
    let Some(meter) = (unsafe { meter.as_ref() }) else {
        return fail(Status::Argument, "meter is NULL");
    };
    if out.is_null() {
        return fail(Status::Argument, "output is NULL");
    }
    match call(meter) {
        Ok(v) => {
            // SAFETY: not NULL, and the caller promises it is writable.
            unsafe { out.write(v.into()) };
            Status::Ok
        }
        Err(e) => fail_with(&e),
    }
}

/// # Safety
/// `path` must be NULL or a C string, `meter` NULL or writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ls372_open(path: *const c_char, meter: *mut *mut Meter) -> Status {
    if meter.is_null() {
        return fail(Status::Argument, "meter is NULL");
    }
    // SAFETY: not NULL, and the caller promises it is writable.
    unsafe { meter.write(ptr::null_mut()) };
    let opened = if path.is_null() {
        Meter::open()
    } else {
        // SAFETY: the caller promises a C string.
        match unsafe { CStr::from_ptr(path) }.to_str() {
            Ok(path) => Meter::open_path(path),
            Err(_) => return fail(Status::Argument, "path is not UTF-8"),
        }
    };
    match opened {
        Ok(m) => {
            // SAFETY: as above.
            unsafe { meter.write(Box::into_raw(Box::new(m))) };
            Status::Ok
        }
        Err(e) => fail_with(&e),
    }
}

/// # Safety
/// `meter` must be NULL or from `ls372_open`, and not used afterwards.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ls372_close(meter: *mut Meter) {
    if !meter.is_null() {
        // SAFETY: `ls372_open` made it with `Box::into_raw`.
        drop(unsafe { Box::from_raw(meter) });
    }
}

/// # Safety
/// `meter` must be NULL or from `ls372_open`, `serial` NULL or writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ls372_serial(meter: *mut Meter, serial: *mut u32) -> Status {
    // SAFETY: passed on to the caller.
    unsafe { store(meter, serial, Meter::serial) }
}

/// # Safety
/// `meter` must be NULL or from `ls372_open`, `version` NULL or writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ls372_firmware(meter: *mut Meter, version: *mut f64) -> Status {
    // SAFETY: passed on to the caller.
    unsafe { store(meter, version, Meter::firmware) }
}

/// # Safety
/// `meter` must be NULL or from `ls372_open`, `volts` NULL or writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ls372_battery(meter: *mut Meter, volts: *mut f64) -> Status {
    // SAFETY: passed on to the caller.
    unsafe { store(meter, volts, Meter::battery) }
}

/// # Safety
/// `meter` must be NULL or from `ls372_open`, `code` NULL or writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ls372_error_code(meter: *mut Meter, code: *mut u32) -> Status {
    // SAFETY: passed on to the caller.
    unsafe { store(meter, code, Meter::error_code) }
}

/// # Safety
/// `meter` must be NULL or from `ls372_open`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ls372_calibrate(meter: *mut Meter) -> Status {
    let mut nothing = ();
    // SAFETY: passed on to the caller; `nothing` is writable.
    unsafe { store(meter, &mut nothing, Meter::calibrate) }
}

/// # Safety
/// `meter` must be NULL or from `ls372_open`, `reading` NULL or writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ls372_measure(meter: *mut Meter, reading: *mut CReading) -> Status {
    // SAFETY: passed on to the caller.
    unsafe { store(meter, reading, Meter::measure) }
}

/// # Safety
/// `meter` must be NULL or from `ls372_open`, `percent` NULL or room for 31
/// values.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ls372_spectrum(meter: *mut Meter, percent: *mut [f64; SPECTRUM_LEN]) -> Status {
    // SAFETY: passed on to the caller.
    unsafe { store(meter, percent, Meter::spectrum) }
}

/// # Safety
/// `meter` must be NULL or from `ls372_open`, `reading` NULL or writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ls372_wait_button(
    meter: *mut Meter,
    timeout_ms: i32,
    reading: *mut CReading,
) -> Status {
    let timeout = u64::try_from(timeout_ms).ok().map(Duration::from_millis);
    // SAFETY: passed on to the caller.
    unsafe { store(meter, reading, |m| m.wait_button(timeout)) }
}

/// `ls372_button_function`
pub type ButtonFunction = extern "C" fn(Status, *const CReading, *mut c_void);

/// The caller's pointer, on its way to the button's thread.
struct User(*mut c_void);

// SAFETY: only passed on; the header says that another thread gets it.
unsafe impl Send for User {}

impl User {
    fn get(&self) -> *mut c_void {
        self.0
    }
}

/// # Safety
/// `meter` must be NULL or from `ls372_open`, and `function` must be fine with
/// `user` in another thread.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ls372_on_button(
    meter: *mut Meter,
    function: Option<ButtonFunction>,
    user: *mut c_void,
) -> Status {
    let user = User(user);
    let set = |m: &Meter| {
        match function {
            None => m.stop_button(),
            Some(function) => m.on_button(move |_, press| match press {
                Ok(reading) => function(Status::Ok, &reading.into(), user.get()),
                Err(e) => function(fail_with(&e), ptr::null(), user.get()),
            }),
        }
        Ok(())
    };
    let mut nothing = ();
    // SAFETY: passed on to the caller; `nothing` is writable.
    unsafe { store(meter, &mut nothing, set) }
}

/// # Safety
/// `meter` must be NULL or from `ls372_open`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ls372_discard_pending(meter: *mut Meter) -> Status {
    let mut nothing = ();
    // SAFETY: passed on to the caller; `nothing` is writable.
    unsafe { store(meter, &mut nothing, Meter::discard_pending) }
}

/// # Safety
/// `meter` must be NULL or from `ls372_open`, `settings` NULL or writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ls372_read_settings(meter: *mut Meter, settings: *mut CSettings) -> Status {
    // SAFETY: passed on to the caller.
    unsafe { store(meter, settings, Meter::settings) }
}

/// # Safety
/// `meter` must be NULL or from `ls372_open`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ls372_set_language(meter: *mut Meter, language: i32) -> Status {
    let Ok(code) = u8::try_from(language) else {
        return fail(Status::Argument, &format!("unknown language {language}"));
    };
    let mut nothing = ();
    // SAFETY: passed on to the caller; `nothing` is writable.
    unsafe { store(meter, &mut nothing, |m| m.set_language(Language::from(code))) }
}

/// # Safety
/// `meter` must be NULL or from `ls372_open`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ls372_set_auto_off(meter: *mut Meter, minutes: i32) -> Status {
    let Ok(minutes) = u8::try_from(minutes) else {
        return fail(Status::Argument, &format!("Auto Off can't take {minutes} minutes"));
    };
    let mut nothing = ();
    // SAFETY: passed on to the caller; `nothing` is writable.
    unsafe { store(meter, &mut nothing, |m| m.set_auto_off((minutes > 0).then_some(minutes))) }
}

/// # Safety
/// `meter` must be NULL or from `ls372_open`, `count` NULL or writable, and
/// `entries` must have room for `capacity` entries.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ls372_history(
    meter: *mut Meter,
    entries: *mut CHistoryEntry,
    capacity: usize,
    count: *mut usize,
) -> Status {
    if entries.is_null() && capacity > 0 {
        return fail(Status::Argument, "entries is NULL");
    }
    let read = |m: &Meter| {
        let history = m.history()?;
        let total = history.len();
        for (i, entry) in history.into_iter().take(capacity).enumerate() {
            // SAFETY: not NULL if capacity > 0, and i < capacity.
            unsafe { entries.add(i).write(entry.into()) };
        }
        Ok(total)
    };
    // SAFETY: passed on to the caller.
    unsafe { store(meter, count, read) }
}

/// The text of this thread's last failure.
#[unsafe(no_mangle)]
pub extern "C" fn ls372_last_error() -> *const c_char {
    LAST_ERROR.with(|e| e.borrow().as_ptr())
}

/// The library's version.
#[unsafe(no_mangle)]
pub extern "C" fn ls372_version() -> *const c_char {
    concat!(env!("CARGO_PKG_VERSION"), "\0").as_ptr().cast()
}
