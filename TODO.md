# TODO

## Ideas

None of these is known to be possible: the commands have to be found first. Writing elsewhere in the meter's memory (function `0x70`) can damage its calibration, so read and compare before trying any write.

- [ ] Trigger a calibration. `docs/protocol.md` describes where the meter stores its result.
- [ ] Trigger power off. Until then, `ls372 settings --auto-off 1` switches the meter off after a minute without use.
