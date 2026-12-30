use std::ops::{Deref, DerefMut};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use crate::link::Link;
use crate::{Error, HistoryEntry, Language, Reading, Result, Settings, Spectrum, Transport, list};

/// Without a file descriptor to sleep on: how long the button's thread keeps
/// the meter to itself at a time, and so the longest it delays a command.
const SLICE: Duration = Duration::from_millis(50);

/// An open LS372.
///
/// Threads may share it; their commands run one after another. But only one
/// program should use a meter at a time: the operating system hands every
/// reply to all programs that have it open.
pub struct Meter {
    shared: Arc<Shared>,
    /// Whether this is the user's meter, not the one a button function gets.
    owner: bool,
}

struct Shared {
    link: Mutex<Link>,
    /// Commands waiting for `link`; the button's thread lets them go first.
    waiting: AtomicUsize,
    button: Mutex<Option<Button>>,
    /// What the button's thread sleeps on.
    #[cfg(target_os = "linux")]
    events: Option<crate::event::Events>,
}

/// The connection, during a command.
struct Turn<'a> {
    link: MutexGuard<'a, Link>,
    shared: &'a Shared,
}

impl Deref for Turn<'_> {
    type Target = Link;
    fn deref(&self) -> &Link {
        &self.link
    }
}

impl DerefMut for Turn<'_> {
    fn deref_mut(&mut self) -> &mut Link {
        &mut self.link
    }
}

impl Drop for Turn<'_> {
    fn drop(&mut self) {
        // A press that this command has received wakes nobody by itself.
        if self.link.keeps_presses() && self.link.has_leftovers() {
            self.shared.wake();
        }
    }
}

/// The thread that calls the button function.
struct Button {
    stop: Arc<AtomicBool>,
    thread: JoinHandle<()>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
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
        Link::open_path(path).map(Self::with_link)
    }

    /// Talks to a meter over any [`Transport`].
    pub fn with_transport(transport: impl Transport + 'static) -> Self {
        Self::with_link(Link::with_transport(transport))
    }

    fn with_link(link: Link) -> Self {
        let shared = Shared {
            #[cfg(target_os = "linux")]
            events: link.event_fd().and_then(|fd| crate::event::Events::new(fd).ok()),
            link: Mutex::new(link),
            waiting: AtomicUsize::new(0),
            button: Mutex::new(None),
        };
        Meter { shared: Arc::new(shared), owner: true }
    }

    /// The connection, once no other thread uses it.
    fn link(&self) -> Turn<'_> {
        self.shared.waiting.fetch_add(1, Ordering::SeqCst);
        let link = lock(&self.shared.link);
        self.shared.waiting.fetch_sub(1, Ordering::SeqCst);
        Turn { link, shared: &self.shared }
    }

    /// The serial number.
    pub fn serial(&self) -> Result<u32> {
        self.link().serial()
    }

    /// The firmware version, for example 4.15.
    pub fn firmware(&self) -> Result<f64> {
        self.link().firmware()
    }

    /// The battery's voltage: about 4.1 when full and 3.7 when empty.
    pub fn battery(&self) -> Result<f64> {
        self.link().battery()
    }

    /// The meter's own error code; 0 means that all is well.
    pub fn error_code(&self) -> Result<u16> {
        self.link().error_code()
    }

    /// Calibrates the meter to white. **It must stand on its closed white cap:**
    /// on anything else, all later readings are wrong until the next proper
    /// calibration. The library can't check that.
    ///
    /// Later readings may differ slightly from earlier ones. It takes about a
    /// second.
    pub fn calibrate(&self) -> Result<()> {
        self.link().calibrate()
    }

    /// Takes a measurement. The lamp flashes; it takes about a second.
    pub fn measure(&self) -> Result<Reading> {
        self.link().measure()
    }

    /// The spectrum of the last measurement, whether taken by
    /// [`measure`](Self::measure) or with the button. It measures nothing itself.
    pub fn spectrum(&self) -> Result<Spectrum> {
        self.link().spectrum()
    }

    /// The language and Auto Off, as set in the meter's menu. Changes nothing.
    ///
    /// The meter may store a change made in its menu a little later.
    pub fn settings(&self) -> Result<Settings> {
        self.link().settings()
    }

    /// Sets the language of the meter's menu. [`Language::Other`] is an error.
    pub fn set_language(&self, language: Language) -> Result<()> {
        self.link().set_language(language)
    }

    /// Makes the meter switch itself off after 1 to 30 minutes without use, or
    /// never with `None`. The meter then keeps the minutes for its menu.
    pub fn set_auto_off(&self, minutes: Option<u8>) -> Result<()> {
        self.link().set_auto_off(minutes)
    }

    /// The readings saved on the meter itself, oldest first.
    ///
    /// The meter offers saving only while it is unplugged. It keeps L\*, a\*
    /// and b\*, but no spectrum. Measurements from the computer aren't saved.
    pub fn history(&self) -> Result<Vec<HistoryEntry>> {
        self.link().history()
    }

    /// Calls `function` with each measurement taken with the meter's own
    /// button, as soon as the meter sends it. It replaces an earlier function.
    ///
    /// The function runs in a thread of its own, which on Linux sleeps until
    /// the meter's USB interrupt or Bluetooth notification wakes it. It may use the meter it is
    /// given, for example for the [`spectrum`](Self::spectrum). Presses that
    /// come meanwhile, or while a command runs, follow afterwards. Only during
    /// [`measure`](Self::measure) a press can't be told from the answer.
    ///
    /// If the connection fails, the function gets the error, such as
    /// [`Error::Disconnected`], and no more calls.
    /// Dropping the meter ends the calls as [`stop_button`](Self::stop_button)
    /// does.
    ///
    /// ```no_run
    /// let meter = linshang_ls372::Meter::open()?;
    /// meter.on_button(|meter, reading| match reading {
    ///     Ok(reading) => println!("{:?} {:?}", reading.lab, meter.spectrum()),
    ///     Err(e) => eprintln!("{e}"),
    /// });
    /// // The program goes on, and may use the meter.
    /// # Ok::<(), linshang_ls372::Error>(())
    /// ```
    pub fn on_button(&self, mut function: impl FnMut(&Meter, Result<Reading>) + Send + 'static) {
        let mut button = lock(&self.shared.button);
        let old = button.take();
        if let Some(old) = &old {
            old.stop.store(true, Ordering::SeqCst);
            self.shared.wake();
        }
        self.link().keep_presses(true);
        let stop = Arc::new(AtomicBool::new(false));
        let (stopped, meter) = (stop.clone(), Meter { shared: self.shared.clone(), owner: false });
        let thread = thread::spawn(move || {
            while let Some(press) = meter.shared.wait_press(&stopped) {
                let failed = press.is_err();
                function(&meter, press);
                if failed {
                    break;
                }
            }
        });
        *button = Some(Button { stop, thread });
        drop(button); // the old function may be using it
        old.into_iter().for_each(Button::join);
    }

    /// Ends the calls of the [`on_button`](Self::on_button) function. Waits
    /// for a running call, unless that is where it is called from.
    pub fn stop_button(&self) {
        let button = lock(&self.shared.button).take();
        if let Some(button) = button {
            button.stop.store(true, Ordering::SeqCst);
            self.link().keep_presses(false);
            self.shared.wake();
            button.join();
        }
    }

    /// Waits for a measurement taken with the meter's own button; `None`
    /// waits forever. A press since the last command counts too: call
    /// [`discard_pending`](Self::discard_pending) first to ignore those.
    ///
    /// No other thread can use the meter meanwhile;
    /// [`on_button`](Self::on_button) has no such limit. While that has a
    /// function, this is an error.
    pub fn wait_button(&self, timeout: Option<Duration>) -> Result<Reading> {
        let mut link = self.link();
        if link.keeps_presses() {
            return Err(Error::Invalid("the button already calls a function".into()));
        }
        link.wait_button(timeout)
    }

    /// Drops whatever the meter has sent and nobody has read, such as earlier
    /// button presses. Without an [`on_button`](Self::on_button) function,
    /// every command does this first.
    pub fn discard_pending(&self) -> Result<()> {
        self.link().discard_pending()
    }
}

impl Drop for Meter {
    fn drop(&mut self) {
        if self.owner {
            self.stop_button();
        }
    }
}

impl Shared {
    fn wake(&self) {
        #[cfg(target_os = "linux")]
        self.events.iter().for_each(crate::event::Events::wake);
    }

    /// Sleeps until there may be something to receive, if this connection can
    /// tell. Returns how long to wait when receiving it.
    fn sleep(&self) -> Result<Duration> {
        #[cfg(target_os = "linux")]
        if let Some(events) = &self.events {
            events.wait().map_err(|e| Error::Io(e.to_string()))?;
            return Ok(Duration::ZERO);
        }
        while self.waiting.load(Ordering::SeqCst) > 0 {
            thread::sleep(Duration::from_millis(1));
        }
        Ok(SLICE)
    }

    /// The next press or error; `None` if the function is not wanted any more.
    fn wait_press(&self, stop: &AtomicBool) -> Option<Result<Reading>> {
        // First look at what has arrived before, or during the last call.
        let mut timeout = Ok(Duration::ZERO);
        loop {
            let mut link = lock(&self.link);
            if stop.load(Ordering::SeqCst) {
                return None;
            }
            match timeout.and_then(|t| link.next_press(t)).transpose() {
                None => {
                    drop(link);
                    timeout = self.sleep();
                }
                Some(Err(e)) => {
                    link.keep_presses(false);
                    return Some(Err(e));
                }
                press => return press,
            }
        }
    }
}

impl Button {
    fn join(self) {
        if self.thread.thread().id() != thread::current().id() {
            let _ = self.thread.join(); // a panic was reported when it happened
        }
    }
}

#[cfg(all(test, feature = "sim"))]
mod tests {
    use std::sync::mpsc::{Receiver, channel};

    use super::*;
    use crate::protocol;
    use crate::sim::{PATH, Sim};

    const SOON: Duration = Duration::from_secs(5);

    /// A simulated meter that presses its button only when told to.
    struct Pressed(Sim, Receiver<bool>);

    impl Transport for Pressed {
        fn send(&mut self, frame: &[u8]) -> Result<()> {
            self.0.send(frame)
        }
        fn recv(&mut self, timeout: Duration) -> Result<Vec<u8>> {
            match self.1.try_recv() {
                Ok(true) => self.0.send(&protocol::measure().frame)?,
                Ok(false) => return Err(Error::Io("unplugged".into())),
                Err(_) => {}
            }
            // Short enough for the simulated meter not to press by itself.
            let piece = self.0.recv(Duration::ZERO)?;
            if piece.is_empty() {
                thread::sleep(timeout.min(Duration::from_millis(5)));
            }
            Ok(piece)
        }
    }

    #[test]
    fn calls_a_function_that_uses_the_meter() {
        let meter = Meter::open_path(PATH).unwrap();
        let (tx, rx) = channel();
        meter.on_button(move |m, r| tx.send((r.unwrap().lab.l, m.spectrum().unwrap()[0])).unwrap());
        assert_eq!(rx.recv_timeout(SOON).unwrap(), (62.19, 26.2));
        assert_eq!(rx.recv_timeout(SOON).unwrap(), (26.36, 14.46));
        assert!(matches!(meter.wait_button(None), Err(Error::Invalid(_))));
        meter.stop_button();
        rx.try_iter().for_each(drop);
        assert!(rx.recv().is_err()); // the function is gone
        assert!(meter.wait_button(Some(SOON)).is_ok());
    }

    #[test]
    fn no_press_gets_lost_during_commands() {
        let (press, presses) = channel();
        let meter = Meter::with_transport(Pressed(Sim::default(), presses));
        let (tx, rx) = channel();
        meter.on_button(move |_, r| tx.send(r.unwrap().lab.l).unwrap());
        for _ in 0..20 {
            press.send(true).unwrap();
            assert_eq!(meter.serial().unwrap(), 12_345_678);
        }
        let seen: Vec<_> = (0..20).map(|_| rx.recv_timeout(SOON).unwrap()).collect();
        assert_eq!(seen, [62.19, 26.36].repeat(10));
        drop(meter);
        assert!(rx.recv().is_err());
    }

    /// Frames over a socket, as over Bluetooth: something to sleep on.
    #[cfg(target_os = "linux")]
    struct Socket(std::os::unix::net::UnixDatagram, Arc<AtomicUsize>);

    #[cfg(target_os = "linux")]
    impl Transport for Socket {
        fn send(&mut self, frame: &[u8]) -> Result<()> {
            self.0.send(frame).map(drop).map_err(|e| Error::Io(e.to_string()))
        }
        fn recv(&mut self, timeout: Duration) -> Result<Vec<u8>> {
            self.1.fetch_add(1, Ordering::SeqCst);
            self.0.set_read_timeout(Some(timeout.max(Duration::from_millis(1)))).unwrap();
            let mut piece = [0; 128];
            match self.0.recv(&mut piece) {
                Ok(0) => Err(Error::Io("gone".into())),
                Ok(n) => Ok(piece[..n].to_vec()),
                Err(_) => Ok(Vec::new()),
            }
        }
        fn event_fd(&self) -> Option<std::os::fd::OwnedFd> {
            Some(self.0.try_clone().unwrap().into())
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn sleeps_until_the_meter_sends_something() {
        let (here, there) = std::os::unix::net::UnixDatagram::pair().unwrap();
        let received = Arc::new(AtomicUsize::new(0));
        let meter = Meter::with_transport(Socket(here, received.clone()));
        let (tx, rx) = channel();
        meter.on_button(move |_, r| tx.send(r.is_ok()).unwrap());

        let mut sim = Sim::default();
        let mut frame = |command: &[u8]| {
            sim.send(command).unwrap();
            sim.recv(Duration::ZERO).unwrap()
        };
        let press = frame(&protocol::measure().frame);
        thread::sleep(Duration::from_millis(100));
        let before = received.load(Ordering::SeqCst);
        thread::sleep(Duration::from_millis(500));
        assert_eq!(received.load(Ordering::SeqCst), before, "it looks although nothing came");

        there.send(&press[..20]).unwrap(); // in two pieces
        thread::sleep(Duration::from_millis(20));
        there.send(&press[20..]).unwrap();
        assert!(rx.recv_timeout(SOON).unwrap());

        // Presses just before the answer to a command, and in one piece with it.
        let answer = frame(&protocol::identity().frame);
        let meter_side = thread::spawn(move || {
            let mut command = [0; 64];
            for _ in 0..20 {
                there.recv(&mut command).unwrap();
                there.send(&press).unwrap();
                there.send(&[&answer[..], &press].concat()).unwrap();
            }
            there
        });
        for _ in 0..20 {
            assert_eq!(meter.serial().unwrap(), 12_345_678);
        }
        (0..40).for_each(|i| assert!(rx.recv_timeout(SOON).is_ok(), "press {i}"));

        let there = meter_side.join().unwrap();
        there.send(&[]).unwrap(); // an empty piece: the connection is gone
        assert!(!rx.recv_timeout(SOON).unwrap());
        assert!(rx.recv().is_err());
    }

    #[test]
    fn an_error_is_the_last_call() {
        let (press, presses) = channel();
        let meter = Meter::with_transport(Pressed(Sim::default(), presses));
        let (tx, rx) = channel();
        meter.on_button(move |_, r| tx.send(r.is_ok()).unwrap());
        press.send(true).unwrap();
        press.send(false).unwrap();
        assert_eq!(rx.iter().collect::<Vec<_>>(), [true, false]);
        press.send(true).unwrap();
        assert!(meter.wait_button(Some(SOON)).is_ok());
    }

    #[test]
    fn a_function_can_stop_or_replace_itself() {
        let meter = Meter::open_path(PATH).unwrap();
        let (tx, rx) = channel();
        meter.on_button(move |m, _| {
            let tx = tx.clone();
            m.on_button(move |m, _| {
                tx.send(()).unwrap();
                m.stop_button();
            });
        });
        rx.recv_timeout(SOON).unwrap();
        assert!(rx.recv().is_err());
        assert_eq!(meter.firmware().unwrap(), 4.15);
    }
}
