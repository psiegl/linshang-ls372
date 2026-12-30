use std::fmt;

/// `std::result::Result` with this crate's [`Error`].
pub type Result<T> = std::result::Result<T, Error>;

/// What can go wrong while talking to the meter.
#[derive(Debug)]
#[non_exhaustive]
pub enum Error {
    /// No meter is connected.
    NotFound,
    /// The device exists but could not be opened.
    Open(String),
    /// Reading from or writing to the device failed.
    Io(String),
    /// The connection ended: Bluetooth or the meter was switched off, the meter
    /// went out of reach, or the USB cable was unplugged. Every later command
    /// gives this too; open the meter again to go on. Outside Linux, USB gives
    /// [`Io`](Self::Io) instead.
    Disconnected,
    /// The meter did not answer in time.
    Timeout,
    /// The meter refused the command, with this error code. Over Bluetooth it
    /// refuses to send the spectrum.
    Refused(u8),
    /// The meter's answers lag behind the commands, so a reading could be an
    /// old one. Unplugging the USB cable and plugging it in again helps.
    OutOfStep,
    /// The meter can't be set to this value.
    Invalid(String),
    /// The calibration failed, with this code from the meter. Perhaps it is not
    /// on its white cap, or the cap is dirty.
    Calibration(u16),
    /// The meter confirmed a new setting, but still has another value.
    NotStored,
    /// The meter's answer has a wrong length, start byte or CRC.
    BadReply(Vec<u8>),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::NotFound => write!(f, "no LS372 found (USB 2047:0301)"),
            Error::Open(e) => write!(f, "cannot open the meter: {e}"),
            Error::Io(e) => write!(f, "connection error: {e}"),
            Error::Disconnected => write!(f, "the connection to the meter was lost"),
            Error::Timeout => write!(f, "the meter did not answer in time"),
            Error::Refused(code) => write!(f, "the meter refused the command (code {code})"),
            Error::OutOfStep => write!(
                f,
                "the meter's answers lag behind, so readings could be old ones; unplug the USB cable and plug it in again"
            ),
            Error::Invalid(e) => write!(f, "{e}"),
            Error::Calibration(code) => write!(
                f,
                "the calibration failed (code {code}); check that the white cap is clean and closed"
            ),
            Error::NotStored => write!(f, "the meter did not store the new setting"),
            Error::BadReply(bytes) => {
                write!(f, "bad reply from the meter:")?;
                bytes.iter().try_for_each(|b| write!(f, " {b:02x}"))
            }
        }
    }
}

impl std::error::Error for Error {}
