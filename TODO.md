# TODO

## Ideas

Not known to be possible: the command has to be found first. The vendor's Windows software and Android app have none. Writing elsewhere in the meter's memory (function `0x70`) can damage its calibration, so read and compare before trying any write.

- [ ] Trigger power off. Until then, `ls372 settings --auto-off 1` switches the meter off after a minute without use.
