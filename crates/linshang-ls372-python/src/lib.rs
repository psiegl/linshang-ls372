//! The native part of the Python package `linshang_ls372`.

use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use linshang_ls372::{Error, SPECTRUM_LEN, wavelength};
use pyo3::exceptions::{PyTimeoutError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::PyDict;

pyo3::create_exception!(
    linshang_ls372,
    MeterError,
    pyo3::exceptions::PyOSError,
    "The meter could not be used."
);

/// How often a wait checks for Ctrl-C.
const SLICE: Duration = Duration::from_millis(100);

fn to_py(e: Error) -> PyErr {
    match e {
        Error::Timeout => PyTimeoutError::new_err(e.to_string()),
        _ => MeterError::new_err(e.to_string()),
    }
}

/// Three colour values.
type Triple = (f64, f64, f64);

/// One measurement, as the meter computes it (D50, 2 degree observer).
#[pyclass(frozen, module = "linshang_ls372")]
struct Reading(linshang_ls372::Reading);

#[pymethods]
impl Reading {
    /// CIE (L*, a*, b*).
    #[getter]
    fn lab(&self) -> (f64, f64, f64) {
        (self.0.lab.l, self.0.lab.a, self.0.lab.b)
    }

    /// CIE (L*, u*, v*).
    #[getter]
    fn luv(&self) -> (f64, f64, f64) {
        (self.0.luv.l, self.0.luv.u, self.0.luv.v)
    }

    /// CIE (L*, C*, h), h in degrees.
    #[getter]
    fn lch(&self) -> (f64, f64, f64) {
        (self.0.lch.l, self.0.lch.c, self.0.lch.h)
    }

    /// CIE (X, Y, Z) in percent, calculated from `yxy`.
    #[getter]
    fn xyz(&self) -> (f64, f64, f64) {
        let xyz = self.0.xyz();
        (xyz.x, xyz.y, xyz.z)
    }

    /// CIE (Y, x, y), Y in percent.
    #[getter]
    fn yxy(&self) -> (f64, f64, f64) {
        (self.0.yxy.luminance, self.0.yxy.x, self.0.yxy.y)
    }

    /// sRGB, 0 to 255.
    #[getter]
    fn rgb(&self) -> (u8, u8, u8) {
        self.0.rgb.into()
    }

    /// All values under the names the command line uses in its JSON.
    fn to_dict<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyDict>> {
        let r = &self.0;
        let xyz = r.xyz();
        let d = PyDict::new(py);
        for (key, value) in [
            ("L", r.lab.l),
            ("a", r.lab.a),
            ("b", r.lab.b),
            ("luv_L", r.luv.l),
            ("u", r.luv.u),
            ("v", r.luv.v),
            ("lch_L", r.lch.l),
            ("C", r.lch.c),
            ("h", r.lch.h),
            ("X", xyz.x),
            ("Y", xyz.y),
            ("Z", xyz.z),
            ("x", r.yxy.x),
            ("y", r.yxy.y),
        ] {
            d.set_item(key, value)?;
        }
        d.set_item("rgb", r.rgb.map(u32::from).to_vec())?;
        Ok(d)
    }

    fn __repr__(&self) -> String {
        let (l, a, b) = self.lab();
        format!("Reading(lab=({l:.2}, {a:.2}, {b:.2}))")
    }
}

/// An open LS372: the one at `path`, or the first one found on USB. On Linux,
/// the path "ble" or "ble:NAME" connects over Bluetooth.
#[pyclass(frozen, module = "linshang_ls372")]
struct Meter(Mutex<Option<linshang_ls372::Meter>>);

impl Meter {
    /// Runs `f` on the open meter, without the GIL.
    fn with<T: Send>(
        &self,
        py: Python<'_>,
        f: impl FnOnce(&mut linshang_ls372::Meter) -> linshang_ls372::Result<T> + Send,
    ) -> PyResult<T> {
        py.detach(|| {
            let mut guard = self.0.lock().unwrap_or_else(PoisonError::into_inner);
            guard.as_mut().map(f)
        })
        .ok_or_else(|| PyValueError::new_err("the meter is closed"))?
        .map_err(to_py)
    }
}

#[pymethods]
impl Meter {
    #[new]
    #[pyo3(signature = (path=None))]
    fn new(py: Python<'_>, path: Option<String>) -> PyResult<Self> {
        let meter = py
            .detach(|| match path {
                Some(path) => linshang_ls372::Meter::open_path(&path),
                None => linshang_ls372::Meter::open(),
            })
            .map_err(to_py)?;
        Ok(Meter(Mutex::new(Some(meter))))
    }

    /// The serial number.
    fn serial(&self, py: Python<'_>) -> PyResult<u32> {
        self.with(py, linshang_ls372::Meter::serial)
    }

    /// The firmware version, for example 4.15.
    fn firmware(&self, py: Python<'_>) -> PyResult<f64> {
        self.with(py, linshang_ls372::Meter::firmware)
    }

    /// Take a measurement.
    fn measure(&self, py: Python<'_>) -> PyResult<Reading> {
        self.with(py, linshang_ls372::Meter::measure).map(Reading)
    }

    /// Reflectances in percent of the last measurement, at `WAVELENGTHS`.
    /// Measures nothing itself.
    fn spectrum(&self, py: Python<'_>) -> PyResult<Vec<f64>> {
        self.with(py, linshang_ls372::Meter::spectrum).map(|s| s.to_vec())
    }

    /// The readings saved on the meter itself, oldest first, as
    /// (name, (L*, a*, b*)).
    fn history(&self, py: Python<'_>) -> PyResult<Vec<(String, Triple)>> {
        let entries = self.with(py, linshang_ls372::Meter::history)?;
        Ok(entries.into_iter().map(|e| (e.name, (e.lab.l, e.lab.a, e.lab.b))).collect())
    }

    /// Wait for a measurement taken with the meter's own button, for at most
    /// `timeout` seconds. A press since the last command counts too.
    #[pyo3(signature = (timeout=None))]
    fn wait_button(&self, py: Python<'_>, timeout: Option<f64>) -> PyResult<Reading> {
        let limit = timeout
            .map(Duration::try_from_secs_f64)
            .transpose()
            .map_err(|e| PyValueError::new_err(e.to_string()))?;
        let start = Instant::now();
        loop {
            // In slices, so that Ctrl-C works. No partial frame gets lost.
            let left = limit.map(|l| l.saturating_sub(start.elapsed()));
            let slice = left.map_or(SLICE, |l| l.min(SLICE));
            let result = self.with(py, |m| match m.wait_button(Some(slice)) {
                Err(Error::Timeout) => Ok(None),
                other => other.map(Some),
            })?;
            py.check_signals()?;
            if let Some(reading) = result {
                return Ok(Reading(reading));
            }
            if limit.is_some_and(|l| start.elapsed() >= l) {
                return Err(to_py(Error::Timeout));
            }
        }
    }

    /// Drop earlier button presses. Every command does this first.
    fn discard_pending(&self, py: Python<'_>) -> PyResult<()> {
        self.with(py, linshang_ls372::Meter::discard_pending)
    }

    /// Close the meter. Closing twice is fine.
    fn close(&self, py: Python<'_>) {
        py.detach(|| *self.0.lock().unwrap_or_else(PoisonError::into_inner) = None);
    }

    fn __enter__(this: Py<Self>) -> Py<Self> {
        this
    }

    #[pyo3(signature = (*_args))]
    fn __exit__(&self, py: Python<'_>, _args: &Bound<'_, pyo3::types::PyTuple>) {
        self.close(py);
    }
}

/// The connected meters, as (path, product name), without opening them.
#[pyfunction]
fn list_meters(py: Python<'_>) -> PyResult<Vec<(String, String)>> {
    let found = py.detach(linshang_ls372::list).map_err(to_py)?;
    Ok(found.into_iter().map(|d| (d.path, d.product)).collect())
}

#[pymodule]
fn _linshang_ls372(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add("__version__", env!("CARGO_PKG_VERSION"))?;
    m.add("WAVELENGTHS", pyo3::types::PyTuple::new(m.py(), (0..SPECTRUM_LEN).map(wavelength))?)?;
    m.add("MeterError", m.py().get_type::<MeterError>())?;
    m.add_class::<Meter>()?;
    m.add_class::<Reading>()?;
    m.add_function(wrap_pyfunction!(list_meters, m)?)
}
