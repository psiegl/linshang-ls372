use std::time::Duration;

use hidapi::HidApi;

use crate::protocol::{self, REPORT_LEN};
use crate::{Error, PRODUCT_ID, Result, VENDOR_ID};

/// Carries frames to and from a meter. Implement it to reach a meter some
/// other way than over USB or Bluetooth, or to test without one.
pub trait Transport: Send {
    /// Sends one frame.
    fn send(&mut self, frame: &[u8]) -> Result<()>;

    /// Waits up to `timeout` for the next piece of a frame. An empty piece
    /// means that none came (it may come early).
    fn recv(&mut self, timeout: Duration) -> Result<Vec<u8>>;

    /// What the meter multiplies the hue by on this connection: 10 over USB,
    /// 100 over Bluetooth. Nothing in the frame tells.
    fn hue_scale(&self) -> f64 {
        10.0
    }

    /// A copy of the file descriptor that becomes readable when the meter
    /// sends something. With it, waiting for the button takes no processor
    /// time; without it, [`recv`](Self::recv) is called 20 times a second.
    #[cfg(target_os = "linux")]
    fn event_fd(&self) -> Option<std::os::fd::OwnedFd> {
        None
    }
}

/// A connected meter, as found by [`list`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceInfo {
    /// Path for [`Meter::open_path`](crate::Meter::open_path), for example `/dev/hidraw3`.
    pub path: String,
    /// The USB product name.
    pub product: String,
}

/// Lists the meters connected over USB, without opening them.
pub fn list() -> Result<Vec<DeviceInfo>> {
    let api = HidApi::new().map_err(|e| Error::Io(e.to_string()))?;
    let mut found: Vec<_> = api
        .device_list()
        .filter(|d| d.vendor_id() == VENDOR_ID && d.product_id() == PRODUCT_ID)
        .map(|d| DeviceInfo {
            path: d.path().to_string_lossy().into_owned(),
            product: d.product_string().unwrap_or_default().to_owned(),
        })
        .collect();
    found.sort_by(|a, b| a.path.cmp(&b.path));
    found.dedup();
    Ok(found)
}

#[cfg(not(target_os = "linux"))]
pub(crate) use other::Usb;

/// The USB connection, over the kernel's hidraw driver. hidapi would do, but
/// it does not give away its file descriptor.
#[cfg(target_os = "linux")]
pub(crate) struct Usb(std::fs::File);

#[cfg(target_os = "linux")]
impl Usb {
    pub(crate) fn open(path: &str) -> Result<Self> {
        let file = std::fs::File::options().read(true).write(true).open(path);
        file.map(Usb).map_err(|e| Error::Open(format!("{path}: {e}")))
    }
}

/// The hidraw driver fails with EIO when it reads from a device that is gone,
/// and with ENODEV when it writes to one.
#[cfg(target_os = "linux")]
fn usb_error(e: &std::io::Error) -> Error {
    use rustix::io::Errno;
    match Errno::from_io_error(e) {
        Some(Errno::IO | Errno::NODEV) => Error::Disconnected,
        _ => Error::Io(e.to_string()),
    }
}

#[cfg(target_os = "linux")]
impl Transport for Usb {
    fn send(&mut self, frame: &[u8]) -> Result<()> {
        use std::io::Write;
        // The driver takes a report whole or not at all.
        protocol::to_reports(frame)
            .try_for_each(|report| self.0.write_all(&report))
            .map_err(|e| usb_error(&e))
    }

    fn recv(&mut self, timeout: Duration) -> Result<Vec<u8>> {
        use std::io::Read;
        if !crate::event::readable(&[&self.0], Some(timeout)).map_err(|e| Error::Io(e.to_string()))? {
            return Ok(Vec::new());
        }
        let mut report = [0; REPORT_LEN];
        match self.0.read(&mut report) {
            Ok(n) => protocol::from_report(&report[..n]).map(<[u8]>::to_vec),
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => Ok(Vec::new()),
            Err(e) => Err(usb_error(&e)),
        }
    }

    fn event_fd(&self) -> Option<std::os::fd::OwnedFd> {
        self.0.try_clone().ok().map(Into::into)
    }
}

/// USB over the HID driver of any other system.
#[cfg(not(target_os = "linux"))]
mod other {
    use std::ffi::CString;

    use hidapi::{HidDevice, HidError};

    use super::*;

    pub(crate) struct Usb(HidDevice);

    impl Usb {
        pub(crate) fn open(path: &str) -> Result<Self> {
            let open = |e: &dyn std::fmt::Display| Error::Open(e.to_string());
            let cpath = CString::new(path).map_err(|e| open(&e))?;
            let api = HidApi::new().map_err(|e| open(&e))?;
            api.open_path(&cpath).map(Usb).map_err(|e| open(&e))
        }
    }

    impl Transport for Usb {
        fn send(&mut self, frame: &[u8]) -> Result<()> {
            for report in protocol::to_reports(frame) {
                match self.0.write(&report) {
                    // Windows may report a longer, padded length.
                    Ok(n) if n >= REPORT_LEN => {}
                    Ok(n) => return Err(Error::Io(format!("sent only {n} of {REPORT_LEN} bytes"))),
                    Err(e) => return Err(Error::Io(e.to_string())),
                }
            }
            Ok(())
        }

        fn recv(&mut self, timeout: Duration) -> Result<Vec<u8>> {
            // Round up, so that a short rest does not become a busy loop.
            let ms = timeout.as_nanos().div_ceil(1_000_000).min(i32::MAX as u128) as i32;
            let mut report = [0; REPORT_LEN];
            match self.0.read_timeout(&mut report, ms) {
                Ok(0) => Ok(Vec::new()),
                Ok(n) => protocol::from_report(&report[..n]).map(<[u8]>::to_vec),
                // A signal handler ran; the caller waits on if time is left.
                Err(HidError::IoError { error }) if error.kind() == std::io::ErrorKind::Interrupted => {
                    Ok(Vec::new())
                }
                Err(e) => Err(Error::Io(e.to_string())),
            }
        }
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    #[test]
    fn an_unplugged_cable_is_a_lost_connection() {
        let error = |number| usb_error(&std::io::Error::from_raw_os_error(number));
        assert!(matches!(error(5), Error::Disconnected)); // EIO
        assert!(matches!(error(19), Error::Disconnected)); // ENODEV
        assert!(matches!(error(13), Error::Io(_))); // EACCES
    }
}
