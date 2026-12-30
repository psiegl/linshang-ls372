# Linshang LS372 for Linux

Command line and libraries for the Linshang Tech [LS372](https://www.linshangtech.com/product/ls372-portable-colorimeter.html) colorimeter, connected over USB or Bluetooth: the program `ls372`, a Rust library, a C API and a Python API.

```
$ ls372 measure
L*  62.19  a*  -3.62  b*  -2.57   C*   4.42  h 215.3°   Y  30.62  x 0.3325  y 0.3562   #8E989B
```

The meter computes the colours itself, for D50 and the 2° observer. It has 45/0 geometry and a 4 mm aperture, and its spectrum covers 400 to 700 nm in steps of 10 nm. The protocol is described in [docs/protocol.md](docs/protocol.md).

This is an independent project, not affiliated with Linshang. It is tested with a real meter on Linux, over USB and Bluetooth. Over USB, it may also work on Windows and macOS, but nobody has tried.

## Install

The [releases](https://github.com/psiegl/linshang-ls372/releases) have packages for Linux on x86-64 and 64-bit ARM (`aarch64`), such as the Raspberry Pi:

- `linshang-ls372-…-linux-….tar.gz` contains the program `ls372`, the C library and its header. Unpack it, and copy `ls372` to a folder on your `PATH`, for example with `sudo install ls372 /usr/local/bin`.
- `linshang_ls372-….whl` is the Python package: `pip install` followed by the file's name.

On Linux, give your user access to the meter, then plug it in again:

```
ls372 udev-rule | sudo tee /etc/udev/rules.d/70-ls372.rules
sudo udevadm control --reload
```

## Build

```
cargo build --release
```

needs Rust 1.85, a C compiler and Python 3.10 or newer, and builds everything into `target/release/`:

| Crate | Result |
|---|---|
| `crates/linshang-ls372` | the Rust library |
| `crates/linshang-ls372-cli` | the program `ls372` |
| `crates/linshang-ls372-capi` | `libls372.so` and `libls372.a`; the header is `crates/linshang-ls372-capi/include/ls372.h` |
| `crates/linshang-ls372-python` | `lib_linshang_ls372.so`, the native part of the Python package |

`cargo install --path crates/linshang-ls372-cli` installs the program.

## Command line

```
ls372 list                       connected meters
ls372 info                       serial number, firmware version, battery and status
ls372 measure -n 3 --spectrum    three measurements with their spectra
ls372 measure --show lab,rgb     only these values, in this order
ls372 wait -n 10                 ten measurements with the meter's own button
ls372 spectrum                   spectrum of the last measurement
ls372 history                    readings saved on the meter itself
ls372 settings                   language and Auto Off, as set on the meter
ls372 settings --auto-off 30     change them; also --auto-off off, --language english
ls372 calibrate                  calibrate to white, on the meter's white cap
```

`ls372 info` shows battery and status:

```
$ ls372 info
serial    12345678
firmware  4.15
battery   4.1 V
status    ok
```

The battery has about 4.1 V when full and 3.7 V when empty. The status is `ok`, or the meter's own error number.

`--show` takes any of `lab`, `luv`, `lch`, `xyz`, `yxy`, `rgb` and `spectrum`, for `measure` and `wait`. The meter sends all of them but XYZ, which is calculated from Y, x, y.

`--format json` prints one JSON object per measurement, `--format csv` a table. `--device` chooses between several meters.

`ls372 calibrate` does the same as the calibration in the meter's menu. The meter must stand on its white cap, clean and closed: on anything else, all later readings are wrong until the next proper calibration. The program asks first; `--yes` skips the question. Later readings can differ slightly from earlier ones, so don't calibrate in the middle of a series.

The meter saves a reading only with its own save button, which it shows only while the USB cable is unplugged. It keeps the name and L\*a\*b\*, but no spectrum. To keep readings on the computer, use for example `ls372 -f csv measure >> readings.csv`.

If you press the meter's button while the USB cable is plugged in and no program is using the meter, its answers can lag behind afterwards: each command gets the answer to an earlier one. `ls372` and the libraries notice that when they connect over USB, and refuse to go on. Unplug the cable and plug it in again.

### Bluetooth

On Linux, `--device ble` connects to the first meter in Bluetooth reach, and `--device ble:LS372000001` to the one of that name. It needs BlueZ, but no pairing and no udev rule. The same paths work in the Rust, C and Python APIs.

Over Bluetooth, the meter refuses to send its spectrum; everything else gives the same values as over USB. It accepts one connection at a time, so disconnect the phone app first. In your own programs, close the meter when you are done, or BlueZ keeps the connection.

### One program at a time

Let only one program use a meter at a time. Over USB, the operating system hands every reply to all programs that have the meter open, so a second one would take the first one's readings for its own.

## Libraries

The Rust, C and Python APIs can do the same as the program:

| `ls372` | Rust and Python, methods of `Meter` | C |
|---|---|---|
| `list` | function `list`, in Python `list_meters` | – |
| `info` | `serial`, `firmware`, `battery`, `error_code` | `ls372_serial`, `ls372_firmware`, `ls372_battery`, `ls372_error_code` |
| `measure` | `measure` | `ls372_measure` |
| `wait` | `wait_button`, `on_button` | `ls372_wait_button`, `ls372_on_button` |
| `spectrum` | `spectrum` | `ls372_spectrum` |
| `history` | `history` | `ls372_history` |
| `settings` | `settings`, `set_language`, `set_auto_off` | `ls372_read_settings`, `ls372_set_language`, `ls372_set_auto_off` |
| `calibrate` | `calibrate`, without asking first | `ls372_calibrate`, without asking first |

## Rust

```rust
let meter = linshang_ls372::Meter::open()?;
let reading = meter.measure()?;
println!("L {} a {} b {}", reading.lab.l, reading.lab.a, reading.lab.b);
let percent = meter.spectrum()?; // [f64; 31]

println!("{} V, error code {}", meter.battery()?, meter.error_code()?);
meter.set_auto_off(Some(30))?; // minutes; None for never
meter.calibrate()?; // only on the closed white cap
```

The meter sends the reading by itself when its button is pressed. Register a function to get it:

```rust
meter.on_button(|meter, reading| match reading {
    Ok(reading) => println!("{:?} {:?}", reading.lab, meter.spectrum()),
    Err(e) => eprintln!("{e}"),
});
```

The function runs in a thread of its own. On Linux, that thread sleeps until the USB interrupt or the Bluetooth notification arrives. The rest of the program can go on using the meter, and presses during its commands are not lost. The C function `ls372_on_button` and the Python method `on_button` work the same way.

If the connection ends, for example because Bluetooth or the meter is switched off or the cable is unplugged, the function gets the error `Disconnected` and no more calls, and commands fail with the same error. The library does not reconnect by itself: open the meter again. In C the error is `LS372_ERR_DISCONNECTED`, in Python `MeterDisconnected`, which goes to the `on_error` function of `on_button`.

Implement `linshang_ls372::Transport` to reach a meter some other way than over USB or Bluetooth.

## C

[`ls372.h`](crates/linshang-ls372-capi/include/ls372.h) documents the API; [`measure.c`](crates/linshang-ls372-capi/examples/measure.c) uses it:

```
cc -Icrates/linshang-ls372-capi/include crates/linshang-ls372-capi/examples/measure.c \
   -Ltarget/release -lls372 -Wl,-rpath,$PWD/target/release -o measure
```

## Python

`pip install ./crates/linshang-ls372-python` builds and installs the package.

```python
import linshang_ls372

with linshang_ls372.Meter() as meter:
    reading = meter.measure()
    print(reading.lab, reading.rgb)
    print(dict(zip(linshang_ls372.WAVELENGTHS, meter.spectrum())))
    print(meter.battery(), meter.error_code())      # volts; 0 if all is well
    meter.set_auto_off(30)                          # minutes; None for never
    meter.set_language("english")
    print(meter.settings(), meter.history())
    meter.calibrate()                               # only on the closed white cap

    reading = meter.wait_button(timeout=60)         # waits for one press of the button

    meter.on_button(lambda r: print(r.lab))         # calls a function at every press
    input("Press the meter's button, or Enter to end\n")
```

[`_linshang_ls372.pyi`](crates/linshang-ls372-python/python/linshang_ls372/_linshang_ls372.pyi) lists the whole API. With cargo alone, copy `target/release/lib_linshang_ls372.so` to `crates/linshang-ls372-python/python/linshang_ls372/_linshang_ls372.abi3.so` and put `crates/linshang-ls372-python/python` on `PYTHONPATH`.

## Test

The tests need no meter: the cargo feature `sim` adds a simulated one, which opens under the path `sim`. The Bluetooth tests run against a fake BlueZ and need `dbus-daemon`.

```
cargo test --workspace --all-features
pip install ./crates/linshang-ls372-python -C build-args="--features sim"
python crates/linshang-ls372-python/tests/test_linshang_ls372.py
```

## Plans

See [TODO.md](TODO.md).

## Licence

[MIT](LICENSE)
