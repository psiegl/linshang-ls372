"""Read the Linshang LS372 colorimeter over USB."""

from ._linshang_ls372 import WAVELENGTHS, Meter, MeterError, Reading, __version__, list_meters

__all__ = ["WAVELENGTHS", "Meter", "MeterError", "Reading", "__version__", "list_meters"]
