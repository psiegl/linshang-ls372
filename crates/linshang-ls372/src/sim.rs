//! A simulated meter for tests without hardware: open the path `"sim"`.
//!
//! It answers with frames, so everything above the transport runs as with a real
//! meter. Measurements alternate between two readings that a real
//! LS372 took of an e-paper's white and blue; the serial number is made up.
//! Its history holds these two readings.
//! After 0.3 s of waiting it "presses its button".

use std::collections::VecDeque;
use std::time::Duration;

use crate::protocol::{self, FN_DYNAMIC, FN_MEASURE, FN_MEMORY, FN_WRITE, FRAME_START};
use crate::{Error, Result, Transport};

/// Path that opens the simulated meter.
pub const PATH: &str = "sim";
/// Path that opens one whose connection is lost after the first measurement.
pub const LOST_PATH: &str = "sim:lost";

struct Sample {
    values: [i32; 12],
    rgb: [u8; 3],
    spectrum: [u16; 31],
}

const SAMPLES: [Sample; 2] = [
    Sample {
        values: [6219, -362, -257, 6219, 274, 1256, 6219, 442, 2153, 3062, 3325, 3562],
        rgb: [142, 152, 155],
        spectrum: [
            2620, 2820, 3013, 3142, 3200, 3232, 3259, 3291, 3347, 3413, 3440, 3379, 3294, 3221, 3153, 3073,
            2992, 2939, 2937, 2944, 2896, 2838, 2810, 2811, 2840, 2912, 2982, 3044, 3076, 3088, 3081,
        ],
    },
    Sample {
        values: [2636, 19, -3735, 2636, -1370, -3508, 2636, 3734, 2702, 487, 2008, 2076],
        rgb: [3, 64, 120],
        spectrum: [
            1446, 1550, 1674, 1769, 1795, 1776, 1742, 1704, 1649, 1539, 1316, 1011, 764, 599, 477, 368, 273,
            233, 269, 302, 264, 199, 146, 150, 241, 425, 667, 911, 1097, 1219, 1279,
        ],
    },
];

/// The simulated meter.
pub struct Sim {
    outbox: VecDeque<Vec<u8>>,
    measured: usize,
    idle: Duration,
    settings: Vec<u8>,
    gets_lost: bool,
}

impl Default for Sim {
    fn default() -> Self {
        let settings = [protocol::seal(vec![1, 0]), protocol::seal(vec![1, 15])].concat();
        Sim { outbox: VecDeque::new(), measured: 0, idle: Duration::ZERO, settings, gets_lost: false }
    }
}

impl Sim {
    /// One whose connection is lost after the first measurement.
    pub fn lost_after_a_reading() -> Self {
        Sim { gets_lost: true, ..Sim::default() }
    }

    fn reply(&mut self, body: Vec<u8>) {
        self.outbox.push_back(protocol::seal(body));
    }

    fn measure(&mut self) {
        let s = &SAMPLES[self.measured % 2];
        self.measured += 1;
        let mut body = vec![0; protocol::MEASUREMENT_LEN - 2];
        body[..8].copy_from_slice(&protocol::measure().frame[..8]);
        for (i, v) in s.values.iter().enumerate() {
            body[8 + 2 * i..10 + 2 * i].copy_from_slice(&(*v as u16).to_le_bytes());
        }
        body[36..39].copy_from_slice(&s.rgb);
        self.reply(body);
    }

    fn memory(&mut self, request: &[u8]) {
        let start = u32::from_le_bytes([request[2], request[3], request[4], request[5]]) as usize;
        let len = usize::from(u16::from_le_bytes([request[6], request[7]]));
        let mut bytes = vec![0xFF; len];
        let mut put = |at: usize, data: &[u8]| {
            for (i, b) in data.iter().enumerate().filter(|(i, _)| (start..start + len).contains(&(at + i))) {
                bytes[at + i - start] = *b;
            }
        };
        put(protocol::SETTINGS.0 as usize, &self.settings);
        // In the second area, as after deleting a reading.
        let area = protocol::HISTORY_AREAS[1] as usize;
        let (names, name_len) = protocol::HISTORY_NAMES;
        let mut readings = Vec::new();
        for (i, (sample, name)) in SAMPLES.iter().zip(["lab1white", "lab1blue"]).enumerate() {
            readings.extend(sample.values[..3].iter().flat_map(|v| (*v as u16).to_le_bytes()));
            readings.resize((i + 1) * protocol::HISTORY_READING_LEN, 0);
            let mut record = name.as_bytes().to_vec();
            record.resize(name_len, 0);
            put(area + names as usize + i * name_len, &record);
        }
        put(area, &readings);
        let mut head = vec![0; protocol::HISTORY_HEAD.1 - 4];
        head[0x1C] = SAMPLES.len() as u8;
        head.extend(protocol::crc16(&readings).to_le_bytes());
        put(protocol::HISTORY_HEAD.0 as usize, &protocol::seal(head));
        self.reply([&request[..8], &bytes].concat());
    }

    fn write(&mut self, request: &[u8]) {
        let address = u32::from_le_bytes([request[2], request[3], request[4], request[5]]);
        let data = &request[8..request.len() - 2];
        let at = (address - protocol::SETTINGS.0) as usize; // anywhere else is a bug
        self.settings[at..at + data.len()].copy_from_slice(data);
        self.reply(request[..8].to_vec());
    }

    fn dynamic(&mut self, sub: u16) {
        let mut body = vec![FRAME_START, FN_DYNAMIC];
        body.extend(sub.to_le_bytes());
        body.extend([0, 0]);
        match sub {
            protocol::SUB_IDENTITY => {
                body.resize(24, 0);
                body[8..12].copy_from_slice(&12_345_678u32.to_le_bytes());
            }
            protocol::SUB_FIRMWARE => body.extend(415u16.to_le_bytes()),
            protocol::SUB_BATTERY => body.extend(41u16.to_le_bytes()),
            protocol::SUB_ERROR_CODE => body.extend([0, 0]),
            // The one whose connection gets lost can't calibrate either.
            protocol::SUB_CALIBRATE => body.extend([self.gets_lost.into(), 0]),
            protocol::SUB_SPECTRUM => {
                let last = &SAMPLES[self.measured.saturating_sub(1) % 2];
                body.extend(last.spectrum.iter().flat_map(|v| v.to_le_bytes()));
            }
            _ => return, // unknown: no answer
        }
        self.reply(body);
    }
}

impl Transport for Sim {
    fn send(&mut self, frame: &[u8]) -> Result<()> {
        self.idle = Duration::ZERO;
        protocol::check(frame, frame.len())?;
        match frame[1] {
            FN_MEASURE => self.measure(),
            FN_MEMORY => self.memory(frame),
            FN_WRITE => self.write(frame),
            FN_DYNAMIC => self.dynamic(u16::from_le_bytes([frame[2], frame[3]])),
            _ => {}
        }
        Ok(())
    }

    fn recv(&mut self, timeout: Duration) -> Result<Vec<u8>> {
        if self.outbox.is_empty() {
            if self.gets_lost && self.measured > 0 {
                return Err(Error::Disconnected);
            }
            let nap = timeout.min(Duration::from_millis(300).saturating_sub(self.idle));
            std::thread::sleep(nap);
            self.idle += nap;
            if self.idle < Duration::from_millis(300) {
                return Ok(Vec::new());
            }
            self.idle = Duration::ZERO;
            self.measure();
        }
        Ok(self.outbox.pop_front().unwrap_or_default())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Meter;

    #[test]
    fn whole_session() {
        let m = Meter::open_path(PATH).unwrap();
        assert_eq!(m.serial().unwrap(), 12_345_678);
        assert_eq!(m.firmware().unwrap(), 4.15);
        assert_eq!((m.battery().unwrap(), m.error_code().unwrap()), (4.1, 0));
        m.calibrate().unwrap();
        let white = m.measure().unwrap();
        assert_eq!((white.lab.l, white.lab.a, white.lab.b), (62.19, -3.62, -2.57));
        assert_eq!((white.lch.c, white.lch.h), (4.42, 215.3));
        assert_eq!((white.yxy.luminance, white.yxy.x, white.yxy.y), (30.62, 0.3325, 0.3562));
        assert_eq!(white.rgb, [142, 152, 155]);
        assert_eq!(m.spectrum().unwrap()[0], 26.2);
        let blue = m.measure().unwrap();
        assert_eq!((blue.luv.l, blue.luv.u, blue.luv.v), (26.36, -13.7, -35.08));
        assert_eq!(m.spectrum().unwrap()[30], 12.79);
    }

    #[test]
    fn settings() {
        use crate::Language::{English, Turkish};
        let m = Meter::open_path(PATH).unwrap();
        let now = |change: &dyn Fn(&Meter) -> Result<()>| {
            change(&m).unwrap();
            let s = m.settings().unwrap();
            (s.language, s.auto_off, s.auto_off_minutes)
        };
        assert_eq!(now(&|_| Ok(())), (English, true, 15));
        assert_eq!(now(&|m| m.set_language(Turkish)), (Turkish, true, 15));
        assert_eq!(now(&|m| m.set_auto_off(None)), (Turkish, false, 15));
        assert_eq!(now(&|m| m.set_auto_off(Some(30))), (Turkish, true, 30));
    }

    #[test]
    fn lost_connection() {
        let m = Meter::open_path(LOST_PATH).unwrap();
        assert!(matches!(m.calibrate(), Err(Error::Calibration(1))));
        assert_eq!(m.measure().unwrap().lab.l, 62.19);
        assert!(matches!(m.wait_button(None), Err(Error::Disconnected)));
        assert!(matches!(m.serial(), Err(Error::Disconnected)));

        let m = Meter::open_path(LOST_PATH).unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        m.on_button(move |_, r| tx.send(r.map(|r| r.lab.l)).unwrap());
        assert_eq!(rx.recv().unwrap().unwrap(), 62.19);
        assert!(matches!(rx.recv().unwrap(), Err(Error::Disconnected)));
        assert!(rx.recv().is_err()); // no more calls
    }

    #[test]
    fn history() {
        let entries = Meter::open_path(PATH).unwrap().history().unwrap();
        let seen: Vec<_> = entries.iter().map(|e| (e.name.as_str(), e.lab.l, e.lab.b)).collect();
        assert_eq!(seen, [("lab1white", 62.19, -2.57), ("lab1blue", 26.36, -37.35)]);
    }

    #[test]
    fn button() {
        let m = Meter::open_path(PATH).unwrap();
        assert!(matches!(m.wait_button(Some(Duration::from_millis(50))), Err(Error::Timeout)));
        assert_eq!(m.wait_button(None).unwrap().lab.l, 62.19);
    }
}
