"""Tests on the simulated meter; the package must be built with --features sim."""

import _thread
import queue
import signal
import subprocess
import sys
import threading
import time
import unittest

import linshang_ls372


class SimulatedMeter(unittest.TestCase):
    def setUp(self):
        self.meter = linshang_ls372.Meter("sim")
        self.addCleanup(self.meter.close)

    def test_identity(self):
        self.assertEqual(self.meter.serial(), 12345678)
        self.assertEqual(self.meter.firmware(), 4.15)
        self.assertEqual((self.meter.battery(), self.meter.error_code()), (4.1, 0))

    def test_calibrate(self):
        self.assertIsNone(self.meter.calibrate())
        with linshang_ls372.Meter("sim:lost") as meter, self.assertRaisesRegex(OSError, "calibration failed"):
            meter.calibrate()

    def test_measure(self):
        r = self.meter.measure()
        self.assertEqual(r.lab, (62.19, -3.62, -2.57))
        self.assertEqual(r.luv, (62.19, 2.74, 12.56))
        self.assertEqual(r.lch, (62.19, 4.42, 215.3))
        for got, want in zip(r.xyz, (28.5827, 30.62, 26.7603), strict=True):
            self.assertAlmostEqual(got, want, places=3)
        self.assertEqual(r.yxy, (30.62, 0.3325, 0.3562))
        self.assertEqual(r.rgb, (142, 152, 155))
        self.assertEqual(repr(r), "Reading(lab=(62.19, -3.62, -2.57))")
        d = r.to_dict()
        self.assertEqual(list(d), "L a b luv_L u v lch_L C h X Y Z x y rgb".split())
        self.assertEqual((d["L"], d["y"], d["rgb"]), (62.19, 0.3562, [142, 152, 155]))

    def test_spectrum(self):
        self.meter.measure()
        s = dict(zip(linshang_ls372.WAVELENGTHS, self.meter.spectrum(), strict=True))
        self.assertEqual((len(s), s[400], s[700]), (31, 26.2, 30.81))

    def test_settings(self):
        self.assertEqual(self.meter.settings(), {"language": "English", "auto_off": True, "auto_off_minutes": 15})
        self.meter.set_language("turkish")
        self.meter.set_auto_off(30)
        self.assertEqual(self.meter.settings(), {"language": "Turkish", "auto_off": True, "auto_off_minutes": 30})
        self.meter.set_auto_off(None)
        self.assertFalse(self.meter.settings()["auto_off"])
        for minutes in (0, 31, 257, -1):
            with self.assertRaises(ValueError):
                self.meter.set_auto_off(minutes)
        with self.assertRaises(ValueError):
            self.meter.set_language("klingon")

    def test_history(self):
        self.assertEqual(
            self.meter.history(), [("lab1white", (62.19, -3.62, -2.57)), ("lab1blue", (26.36, 0.19, -37.35))]
        )

    def test_button(self):
        with self.assertRaises(TimeoutError):
            self.meter.wait_button(timeout=0.05)
        self.assertEqual(self.meter.wait_button().lab[0], 62.19)
        with self.assertRaises(ValueError):
            self.meter.wait_button(timeout=-1)

    def test_button_function(self):
        seen = queue.Queue()
        self.meter.on_button(lambda r: seen.put((r.lab[0], self.meter.spectrum()[0])))
        self.assertEqual([seen.get(timeout=5), seen.get(timeout=5)], [(62.19, 26.2), (26.36, 14.46)])
        with self.assertRaises(ValueError):
            self.meter.wait_button()
        self.meter.on_button(None)
        while not seen.empty():
            seen.get()
        time.sleep(0.5)
        self.assertTrue(seen.empty())

    def test_failing_button_function(self):
        seen = queue.Queue()
        old, sys.unraisablehook = sys.unraisablehook, lambda u: seen.put(u.exc_type)
        self.addCleanup(setattr, sys, "unraisablehook", old)
        self.meter.on_button(lambda r: 1 / 0)
        self.assertEqual([seen.get(timeout=5), seen.get(timeout=5)], [ZeroDivisionError] * 2)

    def test_button_function_may_close_the_meter(self):
        done = threading.Event()

        def close(_):
            self.meter.close()
            done.set()

        self.meter.on_button(close)
        self.assertTrue(done.wait(5))

    def test_exit_with_a_button_function(self):
        code = "import linshang_ls372 as l, time; m = l.Meter('sim'); m.on_button(print); time.sleep(0.5)"
        done = subprocess.run([sys.executable, "-c", code], capture_output=True, text=True, timeout=20)
        self.assertEqual((done.returncode, done.stdout, done.stderr), (0, "Reading(lab=(62.19, -3.62, -2.57))\n", ""))

    def test_ctrl_c_ends_a_wait(self):
        # Python skips its handler if it was started with SIGINT ignored.
        old = signal.signal(signal.SIGINT, signal.default_int_handler)
        self.addCleanup(signal.signal, signal.SIGINT, old)
        threading.Timer(0.1, _thread.interrupt_main).start()
        t0 = time.monotonic()
        with self.assertRaises(KeyboardInterrupt):
            self.meter.wait_button()
        self.assertLess(time.monotonic() - t0, 0.29)

    def test_closed(self):
        with self.meter as m:
            self.assertIs(m, self.meter)
        with self.assertRaises(ValueError):
            self.meter.measure()

    def test_lost_connection(self):
        with linshang_ls372.Meter("sim:lost") as meter:
            meter.measure()
            with self.assertRaises(linshang_ls372.MeterDisconnected):
                meter.wait_button()
        self.assertTrue(issubclass(linshang_ls372.MeterDisconnected, linshang_ls372.MeterError))
        seen = queue.Queue()
        with linshang_ls372.Meter("sim:lost") as meter:
            meter.on_button(seen.put, on_error=seen.put)
            self.assertEqual(seen.get(timeout=5).lab[0], 62.19)
            self.assertIsInstance(seen.get(timeout=5), linshang_ls372.MeterDisconnected)

    def test_missing_device(self):
        with self.assertRaises(linshang_ls372.MeterError):
            linshang_ls372.Meter("/nonexistent")
        self.assertTrue(issubclass(linshang_ls372.MeterError, OSError))


if __name__ == "__main__":
    unittest.main()
