//! The Bluetooth LE connection, through BlueZ's D-Bus interface.
//!
//! The meter advertises as "LS372..." with service 0xFFF0. Frames go to and
//! come from characteristic 0xFFF1, without the packaging they have on USB.
//! No pairing is needed.

use std::collections::HashMap;
use std::io::{ErrorKind, Read};
use std::os::fd::OwnedFd;
use std::os::unix::net::UnixStream;
use std::thread::sleep;
use std::time::{Duration, Instant};

use zbus::blocking::Connection;
use zbus::zvariant::{DynamicType, OwnedObjectPath, OwnedValue, Value};

use crate::{Error, Result, Transport};

const SERVICE: &str = "0000fff0-0000-1000-8000-00805f9b34fb";
const CHANNEL: &str = "0000fff1-0000-1000-8000-00805f9b34fb";
const ADAPTER: &str = "org.bluez.Adapter1";
const DEVICE: &str = "org.bluez.Device1";
const CHARACTERISTIC: &str = "org.bluez.GattCharacteristic1";
/// Fits into the smallest Bluetooth LE packet.
const PACKET_LEN: usize = 20;

type Properties = HashMap<String, OwnedValue>;
type Objects = HashMap<OwnedObjectPath, HashMap<String, Properties>>;
type Options = HashMap<&'static str, Value<'static>>;

fn open_error(e: impl std::fmt::Display) -> Error {
    Error::Open(format!("Bluetooth: {e}"))
}

fn text<'a>(p: &'a Properties, key: &str) -> &'a str {
    p.get(key).and_then(|v| v.downcast_ref().ok()).unwrap_or_default()
}

fn flag(p: &Properties, key: &str) -> bool {
    p.get(key).and_then(|v| v.downcast_ref().ok()).unwrap_or(false)
}

/// Calls `ready` until it returns something, at most for `limit`.
fn wait<T>(limit: Duration, mut ready: impl FnMut() -> Result<Option<T>>) -> Result<Option<T>> {
    let end = Instant::now() + limit;
    loop {
        let found = ready()?;
        if found.is_some() || Instant::now() >= end {
            return Ok(found);
        }
        sleep(Duration::from_millis(100));
    }
}

/// BlueZ on the system bus.
struct Bluez(Connection);

impl Bluez {
    fn call(
        &self,
        path: &str,
        interface: &str,
        method: &str,
        args: &(impl serde::Serialize + DynamicType),
    ) -> Result<zbus::Message> {
        self.0
            .call_method(Some("org.bluez"), path, Some(interface), method, args)
            .map_err(|e| open_error(format!("{method}: {e}")))
    }

    /// Like `call`, but waits while BlueZ is still busy, for example with the
    /// disconnect of the program that used the meter just before.
    fn call_when_ready(&self, path: &str, interface: &str, method: &str) -> Result<()> {
        let done = wait(Duration::from_secs(10), || {
            match self.0.call_method(Some("org.bluez"), path, Some(interface), method, &()) {
                Ok(_) => Ok(Some(())),
                Err(zbus::Error::MethodError(name, ..)) if name.as_str() == "org.bluez.Error.InProgress" => {
                    Ok(None)
                }
                Err(e) => Err(open_error(format!("{method}: {e}"))),
            }
        })?;
        done.ok_or_else(|| open_error(format!("{method}: BlueZ stays busy")))
    }

    fn objects(&self) -> Result<Objects> {
        self.call("/", "org.freedesktop.DBus.ObjectManager", "GetManagedObjects", &())?
            .body()
            .deserialize()
            .map_err(open_error)
    }

    /// Scans until the meter shows up.
    fn find(&self, name: Option<&str>) -> Result<String> {
        let objects = self.objects()?;
        let adapter = objects
            .iter()
            .find(|(_, i)| i.contains_key(ADAPTER))
            .map(|(path, _)| path.to_string())
            .ok_or_else(|| open_error("no adapter"))?;
        let filter = Options::from([("Transport", Value::from("le"))]);
        self.call(&adapter, ADAPTER, "SetDiscoveryFilter", &(filter,))?;
        self.call_when_ready(&adapter, ADAPTER, "StartDiscovery")?;
        let found = wait(Duration::from_secs(15), || {
            let objects = self.objects()?;
            let meter = objects.iter().find(|(_, i)| i.get(DEVICE).is_some_and(|d| is_meter(d, name)));
            Ok(meter.map(|(path, _)| path.to_string()))
        });
        let _ = self.call(&adapter, ADAPTER, "StopDiscovery", &());
        found?.ok_or_else(|| {
            open_error(
                "no meter in reach; is it switched on, and not connected to a phone or another program?",
            )
        })
    }

    /// The path of the characteristic that carries the frames.
    fn channel(&self, device: &str) -> Result<Option<String>> {
        let objects = self.objects()?;
        let resolved = objects
            .iter()
            .any(|(p, i)| p.as_str() == device && i.get(DEVICE).is_some_and(|d| flag(d, "ServicesResolved")));
        if !resolved {
            return Ok(None);
        }
        let inside = format!("{device}/");
        objects
            .iter()
            .find(|(p, i)| {
                p.as_str().starts_with(&inside)
                    && i.get(CHARACTERISTIC).is_some_and(|c| text(c, "UUID") == CHANNEL)
            })
            .map(|(p, _)| Some(p.to_string()))
            .ok_or_else(|| open_error("the meter lacks characteristic FFF1"))
    }
}

fn is_meter(d: &Properties, name: Option<&str>) -> bool {
    let named = match name {
        Some(n) => text(d, "Name") == n,
        None => text(d, "Name").starts_with("LS372"),
    };
    let services: Vec<String> =
        d.get("UUIDs").and_then(|v| v.try_clone().ok()).and_then(|v| v.try_into().ok()).unwrap_or_default();
    // BlueZ remembers devices; only those in reach have a signal strength.
    named && services.iter().any(|s| s == SERVICE) && (d.contains_key("RSSI") || flag(d, "Connected"))
}

/// Disconnects from the meter when dropped, so that others can use it.
struct Link {
    bluez: Bluez,
    device: String,
}

impl Drop for Link {
    fn drop(&mut self) {
        let _ = self.bluez.call(&self.device, DEVICE, "Disconnect", &());
    }
}

/// A meter connected over Bluetooth.
pub(crate) struct Ble {
    link: Link,
    channel: String,
    notifications: UnixStream,
}

impl Ble {
    pub(crate) fn open(name: Option<&str>) -> Result<Self> {
        let bus = zbus::blocking::connection::Builder::system()
            .and_then(|b| b.method_timeout(Duration::from_secs(30)).build())
            .map_err(open_error)?;
        let bluez = Bluez(bus);
        let device = bluez.find(name)?;
        let link = Link { bluez, device };
        link.bluez.call_when_ready(&link.device, DEVICE, "Connect")?;
        let channel = wait(Duration::from_secs(15), || link.bluez.channel(&link.device))?
            .ok_or_else(|| open_error("the meter does not list its services"))?;
        // BlueZ passes the notifications on over a socket, one per read; the
        // socket closes when the connection is lost.
        let reply = link.bluez.call(&channel, CHARACTERISTIC, "AcquireNotify", &(Options::new(),))?;
        let (fd, _mtu): (zbus::zvariant::OwnedFd, u16) = reply.body().deserialize().map_err(open_error)?;
        let notifications = UnixStream::from(OwnedFd::from(fd));
        notifications.set_nonblocking(false).map_err(open_error)?;
        Ok(Ble { link, channel, notifications })
    }
}

impl Transport for Ble {
    fn hue_scale(&self) -> f64 {
        100.0
    }

    fn send(&mut self, frame: &[u8]) -> Result<()> {
        for packet in frame.chunks(PACKET_LEN) {
            let options = Options::from([("type", Value::from("command"))]);
            let sent = self.link.bluez.0.call_method(
                Some("org.bluez"),
                self.channel.as_str(),
                Some(CHARACTERISTIC),
                "WriteValue",
                &(packet, options),
            );
            if let Err(e) = sent {
                // Perhaps because the connection ended just now.
                return Err(match self.recv(Duration::ZERO) {
                    Err(Error::Disconnected) => Error::Disconnected,
                    _ => Error::Io(format!("Bluetooth: {e}")),
                });
            }
        }
        Ok(())
    }

    fn event_fd(&self) -> Option<OwnedFd> {
        self.notifications.try_clone().ok().map(Into::into)
    }

    fn recv(&mut self, timeout: Duration) -> Result<Vec<u8>> {
        let io = |e: std::io::Error| Error::Io(format!("Bluetooth: {e}"));
        // A timeout of zero would mean none.
        self.notifications.set_read_timeout(Some(timeout.max(Duration::from_millis(1)))).map_err(io)?;
        let mut packet = [0; 512]; // the longest a characteristic can be
        match self.notifications.read(&mut packet) {
            Ok(0) => Err(Error::Disconnected),
            Ok(n) => Ok(packet[..n].to_vec()),
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted) => Ok(Vec::new()),
            Err(e) if e.kind() == ErrorKind::ConnectionReset => Err(Error::Disconnected),
            Err(e) => Err(io(e)),
        }
    }
}
