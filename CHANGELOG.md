# Changes

## 0.1.0

First release: the program `ls372`, a Rust library, a C API and a Python API for the Linshang LS372 colorimeter, over USB and Bluetooth.

- Measure in L\*a\*b\*, L\*u\*v\*, L\*C\*h, XYZ, Yxy and sRGB, with the spectrum from 400 to 700 nm (over USB).
- Call a function when the meter's button is pressed.
- Read the readings saved on the meter.
- Show the battery and status; read and set the language and Auto Off.
- Calibrate the meter to white.

Tested on Linux with one meter, firmware 4.15.

The packages are for Linux with glibc 2.35 or newer (Ubuntu 22.04, Debian 12), on x86-64 and 64-bit ARM such as the Raspberry Pi:

- `linshang-ls372-…-linux-….tar.gz`: the program, the C library with its header, and the udev rule
- `….whl`: the Python package, for Python 3.10 or newer
