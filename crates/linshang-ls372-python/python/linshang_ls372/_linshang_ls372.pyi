from types import TracebackType
from typing import Any, final

__version__: str
WAVELENGTHS: tuple[int, ...]
"""Wavelengths in nm of the values of Meter.spectrum: 400, 410, ..., 700."""

class MeterError(OSError):
    """The meter could not be found, opened or read. Timeouts raise TimeoutError."""

@final
class Reading:
    """One measurement, as the meter computes it (D50, 2 degree observer)."""
    @property
    def lab(self) -> tuple[float, float, float]: ...
    @property
    def luv(self) -> tuple[float, float, float]: ...
    @property
    def lch(self) -> tuple[float, float, float]:
        """(L*, C*, h), h in degrees."""
    @property
    def xyz(self) -> tuple[float, float, float]:
        """(X, Y, Z) in percent, calculated from yxy."""
    @property
    def yxy(self) -> tuple[float, float, float]:
        """(Y, x, y), Y in percent."""
    @property
    def rgb(self) -> tuple[int, int, int]: ...
    def to_dict(self) -> dict[str, Any]:
        """All values under the names the command line uses in its JSON."""

@final
class Meter:
    """An open LS372: the one at `path`, or the first one found on USB.

    On Linux, the path "ble" opens the first meter in Bluetooth reach and
    "ble:NAME" the one of that name.
    """
    def __init__(self, path: str | None = None) -> None: ...
    def serial(self) -> int: ...
    def firmware(self) -> float: ...
    def measure(self) -> Reading:
        """Take a measurement."""
    def spectrum(self) -> list[float]:
        """Reflectances in percent of the last measurement, at WAVELENGTHS.

        Over Bluetooth, the meter refuses to send it: MeterError.
        """
    def history(self) -> list[tuple[str, tuple[float, float, float]]]:
        """The readings saved on the meter itself, oldest first: (name, (L*, a*, b*))."""
    def wait_button(self, timeout: float | None = None) -> Reading:
        """Wait up to `timeout` seconds for a press of the meter's own button."""
    def discard_pending(self) -> None:
        """Drop earlier button presses. Every command does this first."""
    def close(self) -> None: ...
    def __enter__(self) -> Meter: ...
    def __exit__(
        self, exc_type: type[BaseException] | None, exc: BaseException | None, tb: TracebackType | None
    ) -> None: ...

def list_meters() -> list[tuple[str, str]]:
    """The connected meters, as (path, product name), without opening them."""
