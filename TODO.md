# TODO

## To check with the meter

- [ ] USB on Windows and macOS.

## Ideas

None of these is known to be possible: the commands have to be found first. Writing to the meter's memory (function `0x70`) can damage its settings or calibration, so read and compare before trying any write.

- [ ] Read and set the language. Found: address `0x2A` holds 0 for Chinese, 1 for English, 3 for Turkish, then a byte 0 and the CRC of both bytes. Setting it is untested.
- [ ] Trigger a calibration.
- [ ] Read and set Auto Off. Perhaps the two bytes at `0x2E`, with a CRC after them: they changed when settings were changed on the meter.
- [ ] Trigger a reset.
- [ ] Trigger power off.
