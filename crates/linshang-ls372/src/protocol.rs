//! The LS372's frames, without any I/O. See `docs/protocol.md`.

use crate::{
    Error, HistoryEntry, Lab, Language, Lch, Luv, Reading, Result, SPECTRUM_LEN, Settings, Spectrum, Yxy,
};

/// Size of a HID report, in both directions.
pub const REPORT_LEN: usize = 64;
/// Report ID of every report.
pub const REPORT_ID: u8 = 0x3F;
/// Most frame bytes one report carries.
pub const CHUNK_LEN: usize = REPORT_LEN - 2;

/// First byte of every frame.
pub const FRAME_START: u8 = 0xAB;
pub(crate) const FN_DYNAMIC: u8 = 0x20;
pub(crate) const FN_MEASURE: u8 = 0x44;
pub(crate) const FN_MEMORY: u8 = 0x40;
pub(crate) const FN_WRITE: u8 = 0x70;
pub(crate) const SUB_IDENTITY: u16 = 5;
pub(crate) const SUB_FIRMWARE: u16 = 12;
pub(crate) const SUB_SPECTRUM: u16 = 0x49;
pub(crate) const SUB_BATTERY: u16 = 11;
pub(crate) const SUB_ERROR_CODE: u16 = 14;
pub(crate) const SUB_CALIBRATE: u16 = 0x2E;

/// A command frame and the length of the reply it gets.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Command {
    /// The whole frame, CRC included.
    pub frame: Vec<u8>,
    /// Length of the reply frame, CRC included.
    pub reply_len: usize,
}

/// CRC16/Modbus: init 0xFFFF, reflected polynomial 0xA001.
pub fn crc16(data: &[u8]) -> u16 {
    data.iter().fold(0xFFFF, |crc, &byte| {
        (0..8).fold(crc ^ u16::from(byte), |c, _| if c & 1 == 1 { (c >> 1) ^ 0xA001 } else { c >> 1 })
    })
}

/// Appends the CRC, low byte first.
pub fn seal(mut body: Vec<u8>) -> Vec<u8> {
    let crc = crc16(&body);
    body.extend(crc.to_le_bytes());
    body
}

fn dynamic_read(sub: u16, count: u16, reply_len: usize) -> Command {
    let mut body = vec![FRAME_START, FN_DYNAMIC];
    body.extend(sub.to_le_bytes());
    body.extend(count.to_le_bytes());
    Command { frame: seal(body), reply_len }
}

/// Asks for the serial number.
pub fn identity() -> Command {
    dynamic_read(SUB_IDENTITY, 18, 26)
}

/// Asks for the firmware version.
pub fn firmware() -> Command {
    dynamic_read(SUB_FIRMWARE, 2, 10)
}

/// Asks for the battery's voltage.
pub fn battery() -> Command {
    dynamic_read(SUB_BATTERY, 2, 10)
}

/// Asks for the meter's error code.
pub fn error_code() -> Command {
    dynamic_read(SUB_ERROR_CODE, 2, 10)
}

/// Starts a white calibration, although it looks like a read.
pub fn calibrate() -> Command {
    dynamic_read(SUB_CALIBRATE, 2, 10)
}

/// Asks for the spectrum of the last measurement.
pub fn spectrum() -> Command {
    dynamic_read(SUB_SPECTRUM, 62, 70)
}

/// Longest piece of memory to ask for at once.
pub(crate) const MEMORY_CHUNK: usize = 128;
/// Where the settings are: language and Auto Off, each with its CRC.
pub(crate) const SETTINGS: (u32, usize) = (0x2A, 8);
/// Longest time until the meter switches itself off, as in its menu.
pub(crate) const AUTO_OFF_MAX: u8 = 30;
/// Where the history's counter is, with its CRC at the end.
pub(crate) const HISTORY_HEAD: (u32, usize) = (0x1000, 34);
/// The history is in one of these two areas; the meter changes to the other
/// one when a reading is deleted.
pub(crate) const HISTORY_AREAS: [u32; 2] = [0x13_0000, 0x18_0000];
/// Length of a reading in the history. They start where the area does.
pub(crate) const HISTORY_READING_LEN: usize = 24;
/// Where the names start in the area, and the length of each.
pub(crate) const HISTORY_NAMES: (u32, usize) = (0x6000, 16);
/// The readings end where the names start.
const HISTORY_MAX: usize = HISTORY_NAMES.0 as usize / HISTORY_READING_LEN;

/// Reads `len` bytes of the meter's memory.
pub fn memory(address: u32, len: u16) -> Command {
    let mut body = vec![FRAME_START, FN_MEMORY];
    body.extend(address.to_le_bytes());
    body.extend(len.to_le_bytes());
    Command { frame: seal(body), reply_len: usize::from(len) + 10 }
}

/// The bytes in the reply to [`memory`].
pub fn parse_memory(r: &[u8], len: usize) -> Result<&[u8]> {
    check(r, len + 10)?;
    Ok(&r[8..8 + len])
}

/// Writes two bytes and their CRC. Private, and only for the settings: the
/// memory around them holds the meter's calibration.
fn write_setting(address: u32, value: [u8; 2]) -> Command {
    let block = seal(value.to_vec());
    let mut body = vec![FRAME_START, FN_WRITE];
    body.extend(address.to_le_bytes());
    body.extend((block.len() as u16).to_le_bytes());
    body.extend(block);
    Command { frame: seal(body), reply_len: WRITE_REPLY_LEN }
}

/// Length of the reply to a write: it repeats address and length.
const WRITE_REPLY_LEN: usize = 10;

/// Sets the language. Only for one that the meter has.
pub fn set_language(language: Language) -> Result<Command> {
    if let Language::Other(code) = language {
        return Err(Error::Invalid(format!("unknown language {code}")));
    }
    Ok(write_setting(SETTINGS.0, [language.code(), 0]))
}

/// Sets Auto Off, with 1 to 30 minutes.
pub fn set_auto_off(on: bool, minutes: u8) -> Result<Command> {
    if !(1..=AUTO_OFF_MAX).contains(&minutes) {
        return Err(Error::Invalid(format!("Auto Off takes 1 to {AUTO_OFF_MAX} minutes, not {minutes}")));
    }
    Ok(write_setting(SETTINGS.0 + 4, [on.into(), minutes]))
}

/// The settings, from their place in the memory.
pub fn parse_settings(block: &[u8]) -> Result<Settings> {
    match *block {
        [language, 0, _, _, on @ (0 | 1), minutes, _, _]
            if crc16(&block[..4]) == 0 && crc16(&block[4..]) == 0 =>
        {
            Ok(Settings { language: language.into(), auto_off: on == 1, auto_off_minutes: minutes })
        }
        _ => Err(Error::BadReply(block.to_vec())),
    }
}

/// Number of saved readings and the CRC over all of them, from the history's
/// counter block.
pub fn parse_history_head(block: &[u8]) -> Result<(usize, u16)> {
    if block.iter().all(|&b| b == 0xFF) {
        return Ok((0, 0)); // erased memory: nothing was ever saved
    }
    let count = usize::from(u16_at(block, 0x1C));
    if crc16(block) == 0 && count <= HISTORY_MAX {
        Ok((count, u16_at(block, 0x1E)))
    } else {
        Err(Error::BadReply(block.to_vec()))
    }
}

/// A saved reading from its record and the record of its name.
pub fn parse_history_entry(reading: &[u8], name: &[u8]) -> HistoryEntry {
    let value = |i: usize| f64::from(u16_at(reading, 2 * i) as i16) / 100.0;
    let name = name.split(|&b| b == 0).next().unwrap_or_default();
    HistoryEntry {
        name: String::from_utf8_lossy(name).into_owned(),
        lab: Lab { l: value(0), a: value(1), b: value(2) },
    }
}

/// Takes a measurement: a read of 54 bytes at address 0.
pub fn measure() -> Command {
    let mut body = vec![FRAME_START, FN_MEASURE];
    body.extend(0u32.to_le_bytes());
    body.extend(54u16.to_le_bytes());
    Command { frame: seal(body), reply_len: MEASUREMENT_LEN }
}

/// Length of a measurement reply; the meter's button sends the same frame.
pub const MEASUREMENT_LEN: usize = 64;

/// Splits a frame into HID reports, padded with zeros.
pub fn to_reports(frame: &[u8]) -> impl Iterator<Item = [u8; REPORT_LEN]> + '_ {
    frame.chunks(CHUNK_LEN).map(|chunk| {
        let mut report = [0; REPORT_LEN];
        report[0] = REPORT_ID;
        report[1] = chunk.len() as u8; // at most CHUNK_LEN
        report[2..2 + chunk.len()].copy_from_slice(chunk);
        report
    })
}

/// The frame bytes a HID report carries.
pub fn from_report(report: &[u8]) -> Result<&[u8]> {
    report
        .get(1)
        .and_then(|&n| report.get(2..2 + usize::from(n)))
        .ok_or_else(|| Error::BadReply(report.to_vec()))
}

/// Checks a frame's length, start byte and CRC.
pub fn check(frame: &[u8], len: usize) -> Result<()> {
    let ok = frame.len() == len
        && len > 2
        && frame[0] == FRAME_START
        && crc16(&frame[..len - 2]).to_le_bytes() == frame[len - 2..];
    if ok { Ok(()) } else { Err(Error::BadReply(frame.to_vec())) }
}

/// The first frame in `rx`, or `None` if it isn't complete yet. Anything that
/// can't be the start of a frame is an error.
pub(crate) fn split_frame(rx: &mut Vec<u8>) -> Result<Option<Vec<u8>>> {
    let known = |sub| match sub {
        SUB_IDENTITY => Some(identity().reply_len),
        SUB_FIRMWARE | SUB_BATTERY | SUB_ERROR_CODE | SUB_CALIBRATE => Some(firmware().reply_len),
        SUB_SPECTRUM => Some(spectrum().reply_len),
        _ => None,
    };
    let len = match rx[..] {
        [] | [FRAME_START] => return Ok(None),
        [FRAME_START, f, ..] if f & 0x80 != 0 => Some(5),
        [FRAME_START, FN_MEASURE, ..] => Some(MEASUREMENT_LEN),
        [FRAME_START, FN_WRITE, ..] => Some(WRITE_REPLY_LEN),
        [FRAME_START, FN_DYNAMIC, a, b, ..] => known(u16::from_le_bytes([a, b])),
        [FRAME_START, FN_MEMORY, _, _, _, _, a, b, ..] => Some(usize::from(u16::from_le_bytes([a, b])) + 10),
        [FRAME_START, FN_DYNAMIC | FN_MEMORY, ..] => return Ok(None),
        _ => None,
    };
    match len {
        None => Err(Error::OutOfStep),
        Some(len) if rx.len() < len => Ok(None),
        Some(len) => {
            let rest = rx.split_off(len);
            Ok(Some(std::mem::replace(rx, rest)))
        }
    }
}

/// Whether `reply` answers `command`: it repeats what was asked for.
pub(crate) fn answers(reply: &[u8], command: &[u8]) -> bool {
    let asked = if command[1] == FN_DYNAMIC { 4 } else { 8 };
    reply.len() >= asked && reply[..asked] == command[..asked]
}

/// The error code, if this is the whole frame with which the meter refuses a
/// command: the command's function code with the top bit set, then the code.
pub fn refusal(frame: &[u8]) -> Option<u8> {
    (frame.len() == 5 && frame[1] & 0x80 != 0 && check(frame, 5).is_ok()).then(|| frame[2])
}

fn u16_at(r: &[u8], i: usize) -> u16 {
    u16::from_le_bytes([r[i], r[i + 1]])
}

/// Serial number in the reply to [`identity`].
pub fn parse_identity(r: &[u8]) -> Result<u32> {
    check(r, identity().reply_len)?;
    Ok(u32::from_le_bytes([r[8], r[9], r[10], r[11]]))
}

/// Firmware version, for example 4.15, in the reply to [`firmware`].
pub fn parse_firmware(r: &[u8]) -> Result<f64> {
    check(r, firmware().reply_len)?;
    Ok(f64::from(u16_at(r, 6)) / 100.0)
}

/// The number in the reply to [`battery`] (volts × 10), [`error_code`] or
/// [`calibrate`]; for the last two, 0 means that all is well.
pub fn parse_number(r: &[u8]) -> Result<u16> {
    check(r, battery().reply_len)?;
    Ok(u16_at(r, 6))
}

/// The reading in a reply to [`measure`] or in a frame sent by the button;
/// for `hue_scale` see [`Transport::hue_scale`](crate::Transport::hue_scale).
pub fn parse_measurement(r: &[u8], hue_scale: f64) -> Result<Reading> {
    check(r, MEASUREMENT_LEN)?;
    let signed = |i: usize, scale: f64| f64::from(u16_at(r, 8 + 2 * i) as i16) / scale;
    let unsigned = |i: usize, scale: f64| f64::from(u16_at(r, 8 + 2 * i)) / scale;
    Ok(Reading {
        lab: Lab { l: signed(0, 100.0), a: signed(1, 100.0), b: signed(2, 100.0) },
        luv: Luv { l: signed(3, 100.0), u: signed(4, 100.0), v: signed(5, 100.0) },
        lch: Lch { l: unsigned(6, 100.0), c: unsigned(7, 100.0), h: unsigned(8, hue_scale) },
        yxy: Yxy { luminance: unsigned(9, 100.0), x: unsigned(10, 10000.0), y: unsigned(11, 10000.0) },
        rgb: [r[36], r[37], r[38]],
    })
}

/// The reflectances in the reply to [`spectrum`].
pub fn parse_spectrum(r: &[u8]) -> Result<Spectrum> {
    check(r, spectrum().reply_len)?;
    let mut out = [0.0; SPECTRUM_LEN];
    for (i, v) in out.iter_mut().enumerate() {
        *v = f64::from(u16_at(r, 6 + 2 * i)) / 100.0;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crc_check_value() {
        assert_eq!(crc16(b"123456789"), 0x4B37); // CRC-16/MODBUS catalogue value
    }

    #[test]
    fn command_frames() {
        // The measure frame as the vendor's software sends it.
        assert_eq!(measure().frame, [0xAB, 0x44, 0, 0, 0, 0, 0x36, 0, 0x18, 0x64]);
        for (cmd, body) in [
            (identity(), [0xAB, 0x20, 5, 0, 18, 0]),
            (firmware(), [0xAB, 0x20, 12, 0, 2, 0]),
            (spectrum(), [0xAB, 0x20, 0x49, 0, 62, 0]),
        ] {
            assert_eq!(cmd.frame[..6], body);
            check(&cmd.frame, 8).unwrap();
        }
    }

    #[test]
    fn answers_of_a_real_meter() {
        assert_eq!(calibrate().frame, [0xAB, 0x20, 0x2E, 0, 2, 0, 0x90, 0x4F]);
        for (command, answer, number) in [
            (battery(), [0xAB, 0x20, 0x0B, 0, 2, 0, 0x29, 0, 0x35, 0x51], 41),
            (error_code(), [0xAB, 0x20, 0x0E, 0, 2, 0, 0, 0, 0x2A, 0x94], 0),
            (calibrate(), [0xAB, 0x20, 0x2E, 0, 2, 0, 0, 0, 0x2D, 0xF4], 0),
        ] {
            assert_eq!(split_frame(&mut answer.to_vec()).unwrap().unwrap(), answer);
            assert!(answers(&answer, &command.frame));
            assert_eq!(parse_number(&answer).unwrap(), number);
        }
    }

    #[test]
    fn reports_round_trip() {
        let frame: Vec<u8> = (0..70).collect();
        let reports: Vec<_> = to_reports(&frame).collect();
        assert_eq!(reports.len(), 2);
        assert_eq!(reports[1][..4], [REPORT_ID, 8, 62, 63]);
        let back: Vec<u8> = reports.iter().flat_map(|r| from_report(r).unwrap().to_vec()).collect();
        assert_eq!(back, frame);
    }

    #[test]
    fn settings_as_the_meter_stores_them() {
        // Read from a real meter; its menu showed the same.
        let on = [0x01, 0x00, 0x00, 0x20, 0x01, 0x0F, 0x40, 0x24];
        let expected = Settings { language: crate::Language::English, auto_off: true, auto_off_minutes: 15 };
        assert_eq!(parse_settings(&on).unwrap(), expected);
        let off = [0x03, 0x00, 0x01, 0x40, 0x00, 0x10, 0x00, 0x7C];
        let expected = Settings { language: crate::Language::Turkish, auto_off: false, auto_off_minutes: 16 };
        assert_eq!(parse_settings(&off).unwrap(), expected);
        for i in 0..8 {
            let mut bad = on;
            bad[i] ^= 1;
            assert!(parse_settings(&bad).is_err());
        }
        assert!(parse_settings(&[0xFF; 8]).is_err());
    }

    #[test]
    fn writing_settings() {
        // As sent to a real meter, which took it over.
        let one_minute = [0xAB, 0x70, 0x2E, 0, 0, 0, 4, 0, 0x01, 0x01, 0xC1, 0xE0, 0xC9, 0xE6];
        let command = set_auto_off(true, 1).unwrap();
        assert_eq!(command.frame, one_minute);
        // Its answer.
        let answer = [0xAB, 0x70, 0x2E, 0, 0, 0, 4, 0, 0x7E, 0x89];
        assert_eq!(split_frame(&mut answer.to_vec()).unwrap().unwrap(), answer);
        assert!(check(&answer, command.reply_len).is_ok() && answers(&answer, &command.frame));

        // The same bytes as the meter stores itself.
        assert_eq!(
            set_language(Language::Turkish).unwrap().frame[2..12],
            [0x2A, 0, 0, 0, 4, 0, 3, 0, 1, 0x40]
        );
        assert_eq!(set_auto_off(false, 16).unwrap().frame[8..12], [0x00, 0x10, 0x00, 0x7C]);

        for minutes in [0, 31, 255] {
            assert!(matches!(set_auto_off(true, minutes), Err(Error::Invalid(_))));
        }
        assert!(matches!(set_language(Language::Other(2)), Err(Error::Invalid(_))));
    }

    #[test]
    fn history_as_the_meter_stores_it() {
        // The counter block of a real meter after its first saved reading.
        let mut block = vec![0; 34];
        block[28..].copy_from_slice(&[0x01, 0x00, 0xE2, 0x3D, 0x89, 0x19]);
        let mut reading = [0; HISTORY_READING_LEN];
        reading[..6].copy_from_slice(&[0x51, 0x11, 0x4A, 0x04, 0x97, 0x02]);
        assert_eq!(parse_history_head(&block).unwrap(), (1, crc16(&reading)));
        assert_eq!(parse_history_head(&[0xFF; 34]).unwrap().0, 0);
        block[28] = 2;
        assert!(parse_history_head(&block).is_err());
        let entry = parse_history_entry(&reading, b"lab1test\0\0\0\0\0\0\0\0");
        assert_eq!(
            (entry.name.as_str(), entry.lab.l, entry.lab.a, entry.lab.b),
            ("lab1test", 44.33, 10.98, 6.63)
        );
        reading[2..4].copy_from_slice(&(-362i16).to_le_bytes());
        assert_eq!(parse_history_entry(&reading, &[0xFF; 16]).lab.a, -3.62);
    }

    #[test]
    fn malformed_input_is_refused() {
        assert!(from_report(&[]).is_err());
        assert!(from_report(&[REPORT_ID, 63, 0]).is_err());
        let good = seal(vec![FRAME_START; 8]);
        check(&good, 10).unwrap();
        for i in 0..good.len() {
            let mut bad = good.clone();
            bad[i] ^= 1;
            assert!(check(&bad, 10).is_err(), "byte {i}");
        }
        assert!(parse_identity(&good).is_err()); // valid frame, wrong length
        assert!(parse_measurement(&good, 10.0).is_err());
        assert!(parse_spectrum(&[]).is_err());
    }
}
