# The LS372's protocol

Linshang publishes no protocol. This one was read out of their Windows software, [ColorHazeMeter v2.53](https://www.linshangtech.com/support/download/25620372), without running it, and used with a meter of firmware 4.15. `crates/linshang-ls372/src/protocol.rs` implements it.

## USB: HID reports

The meter is the USB HID device `2047:0301`, "STM32 Human interface". Reports are 64 bytes long in both directions:

| Byte | Content |
|---|---|
| 0 | `0x3F`, the report ID |
| 1 | n, the number of frame bytes that follow, at most 62 |
| 2 … | n frame bytes, then zeros |

A longer frame continues in the next report.

## Bluetooth LE

The meter advertises as `LS372` and six digits, with service `0xFFF0`, also while it is connected over USB. It needs no pairing. The frames are the same as over USB, without the report packaging: write a command to characteristic `0xFFF1` without response, and the reply comes as notifications of the same characteristic, in several pieces. The service also has `0xFFF2` (read, notify) and `0xFFF3` (write without response), whose use is unknown.

One value differs: over Bluetooth, the meter sends the hue × 100, over USB × 10. Nothing in the frame tells.

Identity, firmware version and measurement work. The meter refuses to send the spectrum. A press of its button sends a measurement, as it does over USB.

## Frames

A frame starts with `0xAB` and a function code. It ends with a CRC16/Modbus of everything before it (initial value `0xFFFF`, polynomial `0xA001`), low byte first. All numbers are little-endian.

| Command | Frame without CRC | Reply length |
|---|---|---|
| Identity | `AB 20`, sub 5, count 18 | 26 |
| Firmware version | `AB 20`, sub 12, count 2 | 10 |
| Spectrum of the last measurement | `AB 20`, sub 73, count 62 | 70 |
| Battery | `AB 20`, sub 11, count 2 | 10 |
| Error code | `AB 20`, sub 14, count 2 | 10 |
| Calibrate | `AB 20`, sub 46, count 2 | 10 |
| Measure | `AB 44`, address 0, count 54 | 64 |
| Read memory | `AB 40`, address, count | count + 10 |

Sub and count are 16 bits wide, the address 32 bits. The whole measure frame is `AB 44 00 00 00 00 36 00 18 64`. Although it looks like a memory read, it takes a measurement.

The meter answers only when asked, with one exception: a press of its own button takes a measurement and sends the same reply as the measure command.

## Replies

Lengths include the CRC. Offsets count from the frame's first byte.

| Reply | Offset | Content |
|---|---|---|
| Identity | 8 | serial number, 32 bits |
| Firmware version | 6 | version × 100, 16 bits |
| Battery | 6 | volts × 10, 16 bits; the vendor's app shows 4.1 V as 100 % and 3.7 V as 0 % |
| Error code | 6 | 16 bits, 0 if all is well |
| Calibrate | 6 | 16 bits, 0 if it succeeded |
| Spectrum | 6 | 31 × 16 bits: reflectance in % × 100, 400 to 700 nm in steps of 10 nm |
| Measurement | 8 | 6 × 16 bits signed: L\*, a\*, b\*, L\*, u\*, v\*, each × 100 |
| | 20 | 6 × 16 bits unsigned: L\* × 100, C\* × 100, h × 10 (Bluetooth: × 100), Y × 100, x × 10000, y × 10000 |
| | 36 | sRGB, 3 × 8 bits |
| Memory | 8 | the bytes; erased memory reads `FF` |

Every reply repeats the command's function and its sub or address and count, so a program can tell which command it answers. The other bytes are not decoded.

## Saved readings

The meter's save button stores readings in its memory. It works only while USB is unplugged; measurements over USB are not stored. Found by comparing the memory before and after saving and deleting, on one meter with up to two readings.

| Address | Content |
|---|---|
| `0x1000` | 34 bytes: at offset 28 the number of entries, at 30 the CRC over all entries (without the names), at 32 the CRC of the block; each 16 bits. All `FF` if nothing was ever saved |
| `0x130000` or `0x180000` | 24 bytes per entry: L\*, a\*, b\*, each × 100, 16 bits signed, then zeros |
| `0x136000` or `0x186000` | 16 bytes per entry: the name, filled up with zeros |

The entries are in one of the two areas; the other one is erased (`FF`). After deleting one of two readings, the remaining one was in the other area. The right area is the one whose entries match the CRC. After deleting all readings, the number is 0, and the CRC of the entries keeps its old value.

Function `0x70` writes to the memory. This library uses it only for the settings below: the memory around them holds what looks like the meter's calibration.

## Settings

| Address | Content |
|---|---|
| `0x2A` | language: 0 Chinese, 1 English, 3 Turkish; then a zero byte and the CRC of both |
| `0x2E` | Auto Off: 1 on or 0 off; then the minutes, at most 30, and the CRC of both |

Found by changing them in the meter's menu. A new value does not always show in the memory at once.

To change one, write its two bytes and their CRC with function `0x70`: address (32 bits), length (16 bits, 4 here), the bytes with their CRC, then the CRC of the frame. The reply repeats the first 8 bytes. This sets Auto Off to 1 minute:

```
AB 70 2E 00 00 00 04 00 01 01 C1 E0 C9 E6
AB 70 2E 00 00 00 04 00 7E 89
```

On a real meter, this changed nothing else in the memory from `0x0000` to `0x10FF`; the menu showed the new value, and the meter switched itself off after a minute. Setting the language to Turkish and back to English worked the same way.

## Calibration

| Address | Content |
|---|---|
| `0x100` | the last white calibration: 16 × 16 bits unsigned, then the CRC of these 32 bytes |

Found by calibrating a meter three times from its menu: each time, only this block changed in the 45 KB of memory that were compared. The numbers of the three calibrations differed by at most 0.1 %.

The command `AB 20 2E 00 02 00 90 4F` calibrates, too. The vendor's Android app LScolor 1.6.2 sends it. Tried once, over Bluetooth, with the meter on its white cap: the answer `AB 20 2E 00 02 00 00 00 2D F4` came after 1.3 s, and again only this block changed. The commands for battery and error code are from the same app.

On its white cap, the meter showed the same colour before and after each calibration, although the numbers changed by up to 0.6 %. So the cap does not show whether readings have shifted.

The numbers are probably what the sensor reads on the white tile, one number per channel, by which the meter divides later measurements; this is a guess. No command is known that reads the sensor's raw values. This library does not write here.

A reset from the menu changed nothing in the same memory: settings, calibration and saved readings stayed.

## Late replies over USB

If nobody reads the USB port, replies stay in the meter, for example those of its button. They then come out with the next commands, one report per command, and all later replies are late by as many reports. A measurement can then be an old one, although its CRC is right. Two presses of the button with no program connected were enough to cause it; plugging in the cable again cured it. To notice it, send two different commands and check that each reply repeats its own command.

The meter refuses a command as in Modbus: `AB`, the function code with its top bit set, an error code and the CRC, 5 bytes in all. Its answer to the spectrum command over Bluetooth is `AB A0 04 79 E3`.
