use std::ffi::CString;
use std::time::Duration;

use hidapi::{HidApi, HidDevice, HidError};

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

/// The USB connection, over the operating system's HID driver.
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
