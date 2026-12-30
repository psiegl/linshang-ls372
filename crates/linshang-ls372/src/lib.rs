//! Read the Linshang LS372 colorimeter over USB or Bluetooth.
//!
//! ```no_run
//! let meter = linshang_ls372::Meter::open()?;
//! let reading = meter.measure()?;
//! println!("L {} a {} b {}", reading.lab.l, reading.lab.a, reading.lab.b);
//! for (i, percent) in meter.spectrum()?.iter().enumerate() {
//!     println!("{} nm: {percent} %", linshang_ls372::wavelength(i));
//! }
//! # Ok::<(), linshang_ls372::Error>(())
//! ```
//!
//! The meter measures with D50, the 2° observer, 45/0 geometry and a 4 mm
//! aperture.

#[cfg(target_os = "linux")]
mod ble;
mod error;
#[cfg(target_os = "linux")]
mod event;
mod link;
mod meter;
pub mod protocol;
#[cfg(feature = "sim")]
pub mod sim;
mod transport;

pub use error::{Error, Result};
pub use meter::Meter;
pub use transport::{DeviceInfo, Transport, list};

/// The meter's USB vendor ID.
pub const VENDOR_ID: u16 = 0x2047;
/// The meter's USB product ID.
pub const PRODUCT_ID: u16 = 0x0301;

/// Number of values in a [`Spectrum`].
pub const SPECTRUM_LEN: usize = 31;

/// Reflectance in percent, 400 to 700 nm in steps of 10 nm.
pub type Spectrum = [f64; SPECTRUM_LEN];

/// Wavelength in nm of the `index`-th value of a [`Spectrum`].
pub const fn wavelength(index: usize) -> usize {
    400 + 10 * index
}

/// One measurement, as the meter computes it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Reading {
    /// CIE L\*a\*b\*.
    pub lab: Lab,
    /// CIE L\*u\*v\*.
    pub luv: Luv,
    /// CIE L\*C\*h.
    pub lch: Lch,
    /// CIE xyY.
    pub yxy: Yxy,
    /// sRGB.
    pub rgb: [u8; 3],
}

impl Reading {
    /// CIE XYZ, calculated from [`yxy`](Self::yxy): the meter doesn't send it.
    /// All zero if the chromaticity y is zero.
    pub fn xyz(&self) -> Xyz {
        let Yxy { luminance, x, y } = self.yxy;
        if y == 0.0 {
            return Xyz { x: 0.0, y: 0.0, z: 0.0 };
        }
        Xyz { x: x * luminance / y, y: luminance, z: (1.0 - x - y) * luminance / y }
    }
}

/// A reading saved on the meter itself.
#[derive(Clone, Debug, PartialEq)]
pub struct HistoryEntry {
    /// Its name: the meter suggests the start, and the user can type the rest.
    pub name: String,
    /// CIE L\*a\*b\*, all that the meter keeps.
    pub lab: Lab,
}

/// Settings made in the meter's own menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Settings {
    /// Language of the menu.
    pub language: Language,
    /// Whether the meter switches itself off.
    pub auto_off: bool,
    /// After how many minutes; the meter keeps the number while `auto_off` is
    /// `false`, too.
    pub auto_off_minutes: u8,
}

/// Language of the meter's menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Language {
    /// Number 0
    Chinese,
    /// Number 1
    English,
    /// Number 3
    Turkish,
    /// Any other number
    Other(u8),
}

impl Language {
    /// The number that the meter stores.
    pub fn code(self) -> u8 {
        match self {
            Language::Chinese => 0,
            Language::English => 1,
            Language::Turkish => 3,
            Language::Other(code) => code,
        }
    }
}

impl From<u8> for Language {
    fn from(code: u8) -> Self {
        match code {
            0 => Language::Chinese,
            1 => Language::English,
            3 => Language::Turkish,
            _ => Language::Other(code),
        }
    }
}

/// Reads a name such as `english`, in any case.
impl std::str::FromStr for Language {
    type Err = Error;

    fn from_str(name: &str) -> Result<Self> {
        [Language::Chinese, Language::English, Language::Turkish]
            .into_iter()
            .find(|l| l.to_string().eq_ignore_ascii_case(name))
            .ok_or_else(|| Error::Invalid(format!("unknown language {name:?}")))
    }
}

impl std::fmt::Display for Language {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Language::Other(code) => write!(f, "unknown ({code})"),
            known => write!(f, "{known:?}"),
        }
    }
}

/// CIE XYZ in percent: a perfect white has Y = 100.
#[derive(Clone, Copy, Debug, PartialEq)]
#[allow(missing_docs)]
pub struct Xyz {
    pub x: f64,
    pub y: f64,
    pub z: f64,
}

/// CIE L\*a\*b\*.
#[derive(Clone, Copy, Debug, PartialEq)]
#[allow(missing_docs)]
pub struct Lab {
    pub l: f64,
    pub a: f64,
    pub b: f64,
}

/// CIE L\*u\*v\*.
#[derive(Clone, Copy, Debug, PartialEq)]
#[allow(missing_docs)]
pub struct Luv {
    pub l: f64,
    pub u: f64,
    pub v: f64,
}

/// CIE L\*C\*h; the hue `h` is in degrees.
#[derive(Clone, Copy, Debug, PartialEq)]
#[allow(missing_docs)]
pub struct Lch {
    pub l: f64,
    pub c: f64,
    pub h: f64,
}

/// CIE xyY.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Yxy {
    /// Y, in percent.
    pub luminance: f64,
    /// Chromaticity x.
    pub x: f64,
    /// Chromaticity y.
    pub y: f64,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reading(luminance: f64, x: f64, y: f64) -> Reading {
        Reading {
            lab: Lab { l: 0.0, a: 0.0, b: 0.0 },
            luv: Luv { l: 0.0, u: 0.0, v: 0.0 },
            lch: Lch { l: 0.0, c: 0.0, h: 0.0 },
            yxy: Yxy { luminance, x, y },
            rgb: [0; 3],
        }
    }

    #[test]
    fn xyz_of_the_d50_white() {
        let w = reading(100.0, 0.34567, 0.35850).xyz();
        assert!((w.x - 96.42).abs() < 0.01 && w.y == 100.0 && (w.z - 82.51).abs() < 0.02, "{w:?}");
    }

    #[test]
    fn xyz_without_light() {
        assert_eq!(reading(0.0, 0.0, 0.0).xyz(), Xyz { x: 0.0, y: 0.0, z: 0.0 });
    }
}
