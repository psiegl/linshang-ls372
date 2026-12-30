use std::time::{Duration, Instant};

use crate::protocol::{self, Command, MEASUREMENT_LEN};
use crate::transport::Usb;
use crate::{Error, HistoryEntry, Reading, Result, Spectrum, Transport, list};

/// An open LS372.
///
/// Only one program should use a meter at a time: the operating system hands
/// every reply to all programs that have it open.
pub struct Meter {
    transport: Box<dyn Transport>,
    /// Frame bytes received so far; a partial frame survives a timeout of
    /// `wait_button`, so waiting in short slices loses nothing.
    rx: Vec<u8>,
}

impl Meter {
    /// Opens the first meter found on USB.
    pub fn open() -> Result<Self> {
        let first = list()?.into_iter().next().ok_or(Error::NotFound)?;
        Self::open_path(&first.path)
    }

    /// Opens the meter at a path from [`list`](crate::list), or over
    /// Bluetooth (Linux only): `"ble"` takes the first meter in reach,
    /// `"ble:LS372000001"` the one of that name.
    ///
    /// Over Bluetooth, the meter refuses to send the spectrum.
    pub fn open_path(path: &str) -> Result<Self> {
        #[cfg(feature = "sim")]
        if path == crate::sim::PATH {
            return Ok(Self::with_transport(crate::sim::Sim::default()));
        }
        if path == "ble" || path.starts_with("ble:") {
            #[cfg(target_os = "linux")]
            return crate::ble::Ble::open(path.strip_prefix("ble:")).map(Self::with_transport);
            #[cfg(not(target_os = "linux"))]
            return Err(Error::Open("Bluetooth works only on Linux".into()));
        }
        let mut meter = Usb::open(path).map(Self::with_transport)?;
        meter.check_step()?;
        Ok(meter)
    }

    /// Talks to a meter over any [`Transport`].
    pub fn with_transport(transport: impl Transport + 'static) -> Self {
        Meter { transport: Box::new(transport), rx: Vec::new() }
    }

    /// The serial number.
    pub fn serial(&mut self) -> Result<u32> {
        protocol::parse_identity(&self.query(&protocol::identity(), Duration::from_secs(6))?)
    }

    /// The firmware version, for example 4.15.
    pub fn firmware(&mut self) -> Result<f64> {
        protocol::parse_firmware(&self.query(&protocol::firmware(), Duration::from_secs(6))?)
    }

    /// Takes a measurement. The lamp flashes; it takes about a second.
    pub fn measure(&mut self) -> Result<Reading> {
        let reply = self.query(&protocol::measure(), Duration::from_secs(10))?;
        protocol::parse_measurement(&reply, self.transport.hue_scale())
    }

    /// The spectrum of the last measurement, whether taken by
    /// [`measure`](Self::measure) or with the button. It measures nothing itself.
    pub fn spectrum(&mut self) -> Result<Spectrum> {
        protocol::parse_spectrum(&self.query(&protocol::spectrum(), Duration::from_secs(6))?)
    }

    /// The readings saved on the meter itself, oldest first.
    ///
    /// The meter offers saving only while it is unplugged. It keeps L\*, a\*
    /// and b\*, but no spectrum. Measurements from the computer aren't saved.
    pub fn history(&mut self) -> Result<Vec<HistoryEntry>> {
        let (address, len) = protocol::HISTORY_HEAD;
        let (count, crc) = protocol::parse_history_head(&self.memory(address, len)?)?;
        if count == 0 {
            return Ok(Vec::new());
        }
        let (names, name_len) = protocol::HISTORY_NAMES;
        let mut readings = Vec::new();
        for area in protocol::HISTORY_AREAS {
            readings = self.memory(area, count * protocol::HISTORY_READING_LEN)?;
            if protocol::crc16(&readings) == crc {
                let names = self.memory(area + names, count * name_len)?;
                let entries = readings.chunks(protocol::HISTORY_READING_LEN).zip(names.chunks(name_len));
                return Ok(entries
                    .map(|(reading, name)| protocol::parse_history_entry(reading, name))
                    .collect());
            }
        }
        Err(Error::BadReply(readings))
    }

    /// Waits for a measurement taken with the meter's own button; `None`
    /// waits forever. A press since the last command counts too: call
    /// [`discard_pending`](Self::discard_pending) first to ignore those.
    pub fn wait_button(&mut self, timeout: Option<Duration>) -> Result<Reading> {
        let frame = self.receive(MEASUREMENT_LEN, timeout)?;
        protocol::parse_measurement(&frame, self.transport.hue_scale())
    }

    /// Drops whatever the meter has sent and nobody has read, such as earlier
    /// button presses. Every command does this first.
    pub fn discard_pending(&mut self) -> Result<()> {
        self.rx.clear();
        while !self.transport.recv(Duration::from_millis(50))?.is_empty() {}
        Ok(())
    }

    fn memory(&mut self, address: u32, len: usize) -> Result<Vec<u8>> {
        let mut out = Vec::with_capacity(len);
        while out.len() < len {
            let n = (len - out.len()).min(protocol::MEMORY_CHUNK);
            let reply =
                self.query(&protocol::memory(address + out.len() as u32, n as u16), Duration::from_secs(6))?;
            out.extend_from_slice(protocol::parse_memory(&reply, n)?);
        }
        Ok(out)
    }

    /// Makes sure that each command gets its own answer.
    ///
    /// Over USB, the meter keeps answers that nobody fetches, for example of
    /// its button while no program has it open. They come out with the next
    /// commands, one at a time, and every later answer is late: `measure`
    /// would return an earlier measurement. Two different questions in a row
    /// show that; only plugging in the cable again cures it.
    fn check_step(&mut self) -> Result<()> {
        let mut ask = || {
            let second = Duration::from_secs(1);
            self.query(&protocol::identity(), second).and_then(|_| self.query(&protocol::firmware(), second))
        };
        // Twice, as a press of the button just now may disturb the first try.
        match ask().or_else(|_| ask()) {
            Ok(_) => Ok(()),
            Err(Error::Timeout | Error::BadReply(_)) => Err(Error::OutOfStep),
            Err(e) => Err(e),
        }
    }

    fn query(&mut self, cmd: &Command, timeout: Duration) -> Result<Vec<u8>> {
        self.discard_pending()?;
        self.transport.send(&cmd.frame)?;
        let reply = self.answer(cmd, timeout);
        if reply.is_err() {
            self.rx.clear(); // half a reply must not pass for a button press
        }
        reply
    }

    fn answer(&mut self, cmd: &Command, timeout: Duration) -> Result<Vec<u8>> {
        let deadline = Instant::now() + timeout;
        loop {
            while let Some(frame) = protocol::split_frame(&mut self.rx)? {
                if let Some(code) = protocol::refusal(&frame) {
                    return Err(Error::Refused(code));
                }
                protocol::check(&frame, frame.len())?;
                if protocol::answers(&frame, &cmd.frame) {
                    return Ok(frame);
                }
                if frame.len() != MEASUREMENT_LEN || frame[1] != protocol::FN_MEASURE {
                    return Err(Error::OutOfStep);
                }
                // Someone pressed the button meanwhile; the answer follows.
            }
            let piece = self.transport.recv(deadline.saturating_duration_since(Instant::now()))?;
            if piece.is_empty() && Instant::now() >= deadline {
                return Err(Error::Timeout);
            }
            self.rx.extend_from_slice(&piece);
        }
    }

    fn receive(&mut self, len: usize, timeout: Option<Duration>) -> Result<Vec<u8>> {
        // A timeout too long for the clock is as good as none.
        let deadline = timeout.and_then(|t| Instant::now().checked_add(t));
        while self.rx.len() < len {
            let left = match deadline {
                Some(d) => d.saturating_duration_since(Instant::now()),
                None => Duration::from_secs(60),
            };
            let piece = self.transport.recv(left).inspect_err(|_| self.rx.clear())?;
            self.rx.extend_from_slice(&piece);
            if piece.is_empty() && deadline.is_some_and(|d| Instant::now() >= d) {
                return Err(Error::Timeout);
            }
        }
        // Every frame starts a new piece, so nothing follows this one.
        let mut frame = std::mem::take(&mut self.rx);
        frame.truncate(len);
        Ok(frame)
    }
}

#[cfg(all(test, feature = "sim"))]
mod tests {
    use std::collections::VecDeque;

    use super::*;

    /// Plays back a script of pieces: an empty one is a recv that times out,
    /// `None` an error.
    struct Script(VecDeque<Option<Vec<u8>>>);

    impl Transport for Script {
        fn send(&mut self, _: &[u8]) -> Result<()> {
            Ok(())
        }
        fn recv(&mut self, timeout: Duration) -> Result<Vec<u8>> {
            let piece = self.0.pop_front().unwrap_or(Some(Vec::new()));
            if piece.as_ref().is_some_and(Vec::is_empty) {
                std::thread::sleep(timeout.min(Duration::from_millis(20)));
            }
            piece.ok_or(Error::Io("scripted".into()))
        }
    }

    type Pieces = Vec<Option<Vec<u8>>>;

    fn meter(script: Pieces) -> Meter {
        Meter::with_transport(Script(script.into()))
    }

    /// A frame in pieces of 20 bytes, as over Bluetooth.
    fn pieces(body: Vec<u8>) -> Pieces {
        protocol::seal(body).chunks(20).map(|c| Some(c.to_vec())).collect()
    }

    fn button(l: u8) -> Pieces {
        let mut body = vec![0; MEASUREMENT_LEN - 2];
        body[0] = protocol::FRAME_START;
        body[1] = protocol::FN_MEASURE;
        body[8] = l;
        pieces(body)
    }

    #[test]
    fn partial_frame_survives_a_timeout() {
        let mut parts = button(50);
        parts.insert(2, Some(Vec::new()));
        let mut m = meter(parts);
        let short = Some(Duration::from_millis(10));
        assert!(matches!(m.wait_button(short), Err(Error::Timeout)));
        assert_eq!(m.wait_button(short).unwrap().lab.l, 0.5);
    }

    #[test]
    fn two_presses_are_two_readings() {
        let mut m = meter([button(1), button(2)].concat());
        let t = Some(Duration::from_secs(1));
        assert_eq!(m.wait_button(t).unwrap().lab.l, 0.01);
        assert_eq!(m.wait_button(t).unwrap().lab.l, 0.02);
    }

    #[test]
    fn commands_drop_earlier_presses() {
        let mut m = meter([button(1), vec![Some(Vec::new())], pieces(FIRMWARE.into())].concat());
        assert_eq!(m.firmware().unwrap(), 4.15);
    }

    /// The meter's real answer, without CRC.
    const FIRMWARE: [u8; 8] = [0xAB, 0x20, 0x0C, 0x00, 0x02, 0x00, 0x9F, 0x01];

    #[test]
    fn a_press_during_a_command_is_skipped() {
        let mut m = meter([vec![Some(Vec::new())], button(1), pieces(FIRMWARE.into())].concat());
        assert_eq!(m.firmware().unwrap(), 4.15);
    }

    #[test]
    fn the_answer_to_another_command_is_an_error() {
        let mut m = meter([vec![Some(Vec::new())], pieces(FIRMWARE.into())].concat());
        assert!(matches!(m.serial(), Err(Error::OutOfStep)));
    }

    /// A meter whose answers come `0.len()` reports late.
    struct Late(VecDeque<Vec<u8>>, crate::sim::Sim, bool);

    impl Transport for Late {
        fn send(&mut self, frame: &[u8]) -> Result<()> {
            self.1.send(frame)?;
            let reply = self.1.recv(Duration::ZERO)?;
            self.0.extend(reply.chunks(protocol::CHUNK_LEN).map(<[u8]>::to_vec));
            self.2 = true;
            Ok(())
        }
        fn recv(&mut self, timeout: Duration) -> Result<Vec<u8>> {
            // One report per command, as the real meter did.
            if std::mem::take(&mut self.2) {
                return Ok(self.0.pop_front().unwrap_or_default());
            }
            std::thread::sleep(timeout.min(Duration::from_millis(20)));
            Ok(Vec::new())
        }
    }

    #[test]
    fn late_answers_are_noticed() {
        let press: Vec<Vec<u8>> = {
            let frame = button(1).into_iter().flatten().flatten().collect::<Vec<u8>>();
            frame.chunks(protocol::CHUNK_LEN).map(<[u8]>::to_vec).collect()
        };
        let sim = crate::sim::Sim::default;
        for late in [&press[..1], &press[1..], &press[..], &[press.clone(), press.clone()].concat()[..]] {
            let mut m = Meter::with_transport(Late(late.to_vec().into(), sim(), false));
            assert!(matches!(m.check_step(), Err(Error::OutOfStep)), "{} reports late", late.len());
        }
        let mut m = Meter::with_transport(Late(VecDeque::new(), sim(), false));
        m.check_step().unwrap();
    }

    #[test]
    fn an_error_does_not_poison_the_next_frame() {
        let mut script = button(1);
        script[1] = None; // the rest of the frame follows and is noise
        script.truncate(2);
        script.extend(button(7));
        let mut m = meter(script);
        assert!(matches!(m.wait_button(None), Err(Error::Io(_))));
        assert_eq!(m.wait_button(None).unwrap().lab.l, 0.07);
    }

    #[test]
    fn refusal_ends_a_command_at_once() {
        // The meter's answer to the spectrum command over Bluetooth.
        let mut m = meter(vec![Some(Vec::new()), Some(vec![0xAB, 0xA0, 0x04, 0x79, 0xE3])]);
        assert!(matches!(m.spectrum(), Err(Error::Refused(4))));
    }
}
