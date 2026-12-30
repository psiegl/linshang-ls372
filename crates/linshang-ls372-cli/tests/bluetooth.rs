//! Runs the program against a fake BlueZ on a private D-Bus, with the
//! simulated meter behind it.
#![cfg(target_os = "linux")]

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::process::{Child, Command, Output, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use linshang_ls372::Transport;
use linshang_ls372::sim::Sim;
use nix::sys::socket::{AddressFamily, SockFlag, SockType, socketpair};
use zbus::zvariant::{OwnedFd, OwnedObjectPath, OwnedValue, Value};

const ADAPTER: &str = "/org/bluez/hci0";
const NAMES: [&str; 2] = ["LS372000001", "LS372000002"];

type Properties = HashMap<String, OwnedValue>;
type Objects = HashMap<OwnedObjectPath, HashMap<String, Properties>>;

#[derive(Default)]
struct State {
    calls: Vec<String>,
    connected: Option<usize>,
    sim: Sim,
    socket: Option<UnixStream>,
    /// Press the meter's button once it is connected.
    press: bool,
    /// Lose the connection after the next answer.
    drop_link: bool,
    /// Answer that many calls of Connect with "in progress".
    busy: u32,
}

impl State {
    /// Sends the meter's answers to the program.
    fn pass_on(&mut self) {
        let Some(socket) = &mut self.socket else { return };
        if std::mem::take(&mut self.press) {
            // The button sends the same frame as the command.
            self.sim.send(&linshang_ls372::protocol::measure().frame).unwrap();
        }
        // Without waiting, or the simulated meter presses its button itself.
        let mut frame = self.sim.recv(Duration::ZERO).unwrap();
        if frame.len() == linshang_ls372::protocol::MEASUREMENT_LEN {
            // Over Bluetooth, the real meter sends the hue times 100, not 10.
            let hue = 10 * u16::from_le_bytes([frame[24], frame[25]]);
            frame[24..26].copy_from_slice(&hue.to_le_bytes());
            frame.truncate(frame.len() - 2);
            frame = linshang_ls372::protocol::seal(frame);
        }
        for packet in frame.chunks(20) {
            let _ = socket.write_all(packet);
        }
        if self.drop_link && !frame.is_empty() {
            self.socket = None;
        }
    }
}

type Shared = Arc<Mutex<State>>;

fn device(i: usize) -> String {
    format!("{ADAPTER}/dev_{i}")
}

fn value<'a>(v: impl Into<Value<'a>>) -> OwnedValue {
    v.into().try_to_owned().unwrap()
}

struct Manager(Shared);

#[zbus::interface(name = "org.freedesktop.DBus.ObjectManager")]
impl Manager {
    fn get_managed_objects(&self) -> Objects {
        let state = self.0.lock().unwrap();
        let scanning = state.calls.last().is_some_and(|c| c == "StartDiscovery");
        let mut objects = Objects::new();
        let mut add = |path: &str, interface: &str, p: Vec<(&str, OwnedValue)>| {
            let p = p.into_iter().map(|(k, v)| (k.to_owned(), v)).collect();
            objects.entry(path.try_into().unwrap()).or_default().insert(interface.into(), p);
        };
        add(ADAPTER, "org.bluez.Adapter1", vec![]);
        for (i, name) in NAMES.iter().enumerate() {
            let connected = state.connected == Some(i);
            let mut p = vec![
                ("Name", value(*name)),
                ("UUIDs", value(vec!["0000fff0-0000-1000-8000-00805f9b34fb"])),
                ("Connected", value(connected)),
                ("ServicesResolved", value(connected)),
            ];
            if scanning {
                p.push(("RSSI", value(-58i16)));
            }
            add(&device(i), "org.bluez.Device1", p);
            if connected {
                for (c, uuid) in ["0000fff1", "0000fff2"].iter().enumerate() {
                    let uuid = format!("{uuid}-0000-1000-8000-00805f9b34fb");
                    let path = format!("{}/service0001/char{c}", device(i));
                    add(&path, "org.bluez.GattCharacteristic1", vec![("UUID", value(uuid))]);
                }
            }
        }
        objects
    }
}

struct Adapter(Shared);

#[zbus::interface(name = "org.bluez.Adapter1")]
impl Adapter {
    fn set_discovery_filter(&self, filter: Properties) {
        assert_eq!(<&str>::try_from(&filter["Transport"]).unwrap(), "le");
    }
    fn start_discovery(&self) {
        self.0.lock().unwrap().calls.push("StartDiscovery".into());
    }
    fn stop_discovery(&self) {
        self.0.lock().unwrap().calls.push("StopDiscovery".into());
    }
}

#[derive(Debug, zbus::DBusError)]
#[zbus(prefix = "org.bluez.Error")]
enum BluezError {
    #[zbus(error)]
    ZBus(zbus::Error),
    InProgress(String),
}

struct Device(Shared, usize);

#[zbus::interface(name = "org.bluez.Device1")]
impl Device {
    fn connect(&self) -> Result<(), BluezError> {
        let mut state = self.0.lock().unwrap();
        if state.busy > 0 {
            state.busy -= 1;
            return Err(BluezError::InProgress("In Progress".into()));
        }
        state.connected = Some(self.1);
        state.calls.push(format!("Connect {}", self.1));
        Ok(())
    }
    fn disconnect(&self) {
        let mut state = self.0.lock().unwrap();
        (state.connected, state.socket) = (None, None);
        state.calls.push(format!("Disconnect {}", self.1));
    }
}

struct Channel(Shared);

#[zbus::interface(name = "org.bluez.GattCharacteristic1")]
impl Channel {
    fn acquire_notify(&self, _options: Properties) -> (OwnedFd, u16) {
        let flags = SockFlag::SOCK_NONBLOCK | SockFlag::SOCK_CLOEXEC; // as BlueZ does
        let (ours, theirs) = socketpair(AddressFamily::Unix, SockType::SeqPacket, None, flags).unwrap();
        self.0.lock().unwrap().socket = Some(ours.into());
        (theirs.into(), 23)
    }
    fn write_value(&self, frame: Vec<u8>, options: Properties) {
        assert_eq!(<&str>::try_from(&options["type"]).unwrap(), "command");
        assert!(frame.len() <= 20);
        let mut state = self.0.lock().unwrap();
        if frame[1..3] == [0x20, 0x49] {
            // What the real meter answers to the spectrum command.
            state.socket.as_mut().unwrap().write_all(&[0xAB, 0xA0, 0x04, 0x79, 0xE3]).unwrap();
        } else {
            state.sim.send(&frame).unwrap();
        }
    }
}

/// The bus, the fake BlueZ on it, and what happened there.
struct Fake {
    daemon: Child,
    address: String,
    state: Shared,
    _bus: zbus::blocking::Connection,
}

impl Drop for Fake {
    fn drop(&mut self) {
        let _ = self.daemon.kill();
        let _ = self.daemon.wait();
    }
}

impl Fake {
    fn new() -> Self {
        let mut daemon = Command::new("dbus-daemon")
            .args(["--session", "--nofork", "--print-address"])
            .stdout(Stdio::piped())
            .spawn()
            .expect("this test needs dbus-daemon");
        let mut address = String::new();
        BufReader::new(daemon.stdout.take().unwrap()).read_line(&mut address).unwrap();
        let address = address.trim().to_owned();
        let state = Shared::default();
        let mut bus = zbus::blocking::connection::Builder::address(address.as_str())
            .unwrap()
            .serve_at("/", Manager(state.clone()))
            .unwrap()
            .serve_at(ADAPTER, Adapter(state.clone()))
            .unwrap();
        for i in 0..NAMES.len() {
            let channel = format!("{}/service0001/char0", device(i));
            bus = bus
                .serve_at(device(i), Device(state.clone(), i))
                .unwrap()
                .serve_at(channel, Channel(state.clone()))
                .unwrap();
        }
        let bus = bus.name("org.bluez").unwrap().build().unwrap();
        let pump = Arc::downgrade(&state);
        std::thread::spawn(move || {
            while let Some(state) = pump.upgrade() {
                state.lock().unwrap().pass_on();
                drop(state);
                std::thread::sleep(Duration::from_millis(5));
            }
        });
        Fake { daemon, address, state, _bus: bus }
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_ls372"));
        c.args(args).env("DBUS_SYSTEM_BUS_ADDRESS", &self.address);
        c.stdout(Stdio::piped()).stderr(Stdio::piped());
        c
    }

    fn run(&self, args: &[&str]) -> Output {
        self.command(args).output().unwrap()
    }

    fn calls(&self) -> Vec<String> {
        self.state.lock().unwrap().calls.clone()
    }
}

#[test]
fn measures_and_disconnects() {
    let fake = Fake::new();
    let out = fake.run(&["-d", "ble:LS372000002", "measure", "-n", "2", "--show", "lab,lch"]);
    assert_eq!(String::from_utf8_lossy(&out.stderr), "");
    let lines = "L*  62.19  a*  -3.62  b*  -2.57   C*   4.42  h 215.3°\n\
                 L*  26.36  a*   0.19  b* -37.35   C*  37.34  h 270.2°\n";
    assert_eq!(String::from_utf8_lossy(&out.stdout), lines);
    assert_eq!(fake.calls(), ["StartDiscovery", "StopDiscovery", "Connect 1", "Disconnect 1"]);
}

#[test]
fn info_and_button() {
    let fake = Fake::new();
    fake.state.lock().unwrap().busy = 3;
    let out = fake.run(&["-d", "ble", "info"]);
    assert!(String::from_utf8_lossy(&out.stdout).starts_with("serial    12345678\nfirmware  4.15\n"));
    fake.state.lock().unwrap().press = true;
    let out = fake.run(&["-d", "ble", "wait", "--show", "rgb"]);
    assert_eq!(String::from_utf8_lossy(&out.stdout), "#8E989B\n");
}

#[test]
fn refused_spectrum() {
    let fake = Fake::new();
    let out = fake.run(&["-d", "ble", "spectrum"]);
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(String::from_utf8_lossy(&out.stderr), "ls372: the meter refused the command (code 4)\n");
    assert!(fake.calls().last().unwrap().starts_with("Disconnect"));
}

#[test]
fn lost_connection() {
    let fake = Fake::new();
    {
        let mut state = fake.state.lock().unwrap();
        (state.press, state.drop_link) = (true, true);
    }
    let out = fake.run(&["-d", "ble", "wait", "-n", "2", "--show", "rgb"]);
    assert_eq!(String::from_utf8_lossy(&out.stdout), "#8E989B\n");
    assert!(String::from_utf8_lossy(&out.stderr).contains("connection to the meter was lost"));
}

#[test]
fn ctrl_c_disconnects() {
    let fake = Fake::new();
    fake.state.lock().unwrap().press = true;
    let mut child = fake.command(&["-d", "ble", "wait", "-n", "1000"]).spawn().unwrap();
    let mut first = String::new();
    let mut stdout = BufReader::new(child.stdout.take().unwrap());
    stdout.read_line(&mut first).unwrap();
    assert!(first.starts_with("L*"));
    let pid = nix::unistd::Pid::from_raw(child.id() as i32);
    nix::sys::signal::kill(pid, nix::sys::signal::Signal::SIGINT).unwrap();
    assert_eq!(child.wait().unwrap().code(), Some(130));
    assert!(fake.calls().last().unwrap().starts_with("Disconnect"));
}
