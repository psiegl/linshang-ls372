# linshang-ls372

Read the Linshang LS372 colorimeter over USB or Bluetooth from Python.

```python
import linshang_ls372

with linshang_ls372.Meter() as meter:
    reading = meter.measure()
    print(reading.lab, reading.rgb)
    print(dict(zip(linshang_ls372.WAVELENGTHS, meter.spectrum())))
```

On Linux, `linshang_ls372.Meter("ble")` connects over Bluetooth. There, the meter refuses to send the spectrum.

`python/linshang_ls372/_linshang_ls372.pyi` lists the whole API.
