from collections.abc import Callable
from types import TracebackType
from typing import Any, final

__version__: str
WAVELENGTHS: tuple[int, ...]
"""Wavelengths in nm of the values of Meter.spectrum: 400, 410, ..., 700."""

class MeterError(OSError):
    """The meter could not be found, opened or read. Timeouts raise TimeoutError."""

class MeterDisconnected(MeterError):
    """The connection ended: Bluetooth or the meter was switched off, it went out
    of reach, or the USB cable was unplugged. Open the meter again to go on.

    Outside Linux, USB raises a plain MeterError instead.
    """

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
    def battery(self) -> float:
        """The battery's voltage: about 4.1 when full and 3.7 when empty."""
    def error_code(self) -> int:
        """The meter's own error code; 0 means that all is well."""
    def calibrate(self) -> None:
        """Calibrate the meter to white. It must stand on its closed white cap.

        On anything else, all later readings are wrong until the next proper
        calibration. The library can't check that. Later readings may differ
        slightly from earlier ones. Raises MeterError if the meter reports a
        failure.
        """
    def measure(self) -> Reading:
        """Take a measurement."""
    def spectrum(self) -> list[float]:
        """Reflectances in percent of the last measurement, at WAVELENGTHS.

        Over Bluetooth, the meter refuses to send it: MeterError.
        """
    def settings(self) -> dict[str, Any]:
        """The keys language, auto_off and auto_off_minutes, as set in the meter's menu."""
    def set_language(self, language: str) -> None:
        """Set the language of the meter's menu: "Chinese", "English" or "Turkish"."""
    def set_auto_off(self, minutes: int | None) -> None:
        """Switch off after 1 to 30 minutes without use, or never with None."""
    def history(self) -> list[tuple[str, tuple[float, float, float]]]:
        """The readings saved on the meter itself, oldest first: (name, (L*, a*, b*))."""
    def on_button(
        self,
        function: Callable[[Reading], object] | None,
        on_error: Callable[[Exception], object] | None = None,
    ) -> None:
        """Call `function` with each press of the meter's own button.

        It is called as soon as the meter sends the reading, in a thread of its
        own, and may use the meter. It replaces an earlier function; None ends
        the calls. If the connection fails, `on_error` gets the exception, and
        no more calls follow.
        """
    def wait_button(self, timeout: float | None = None) -> Reading:
        """Wait up to `timeout` seconds for a press of the meter's own button."""
    def discard_pending(self) -> None:
        """Drop earlier button presses. Without a button function, every command does this first."""
    def close(self) -> None: ...
    def __enter__(self) -> Meter: ...
    def __exit__(
        self, exc_type: type[BaseException] | None, exc: BaseException | None, tb: TracebackType | None
    ) -> None: ...

def list_meters() -> list[tuple[str, str]]:
    """The connected meters, as (path, product name), without opening them."""
