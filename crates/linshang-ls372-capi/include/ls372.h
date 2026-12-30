/* SPDX-License-Identifier: MIT
 * linshang-ls372: read the Linshang LS372 colorimeter over USB or Bluetooth.
 *
 *     ls372_meter *meter;
 *     ls372_reading r;
 *     if (ls372_open(NULL, &meter) || ls372_measure(meter, &r))
 *         fprintf(stderr, "%s\n", ls372_last_error());
 *     else
 *         printf("L %.2f a %.2f b %.2f\n", r.lab[0], r.lab[1], r.lab[2]);
 *     ls372_close(meter);
 *
 * Threads may share a meter, except for ls372_close; their commands run one
 * after another. Only one program should use a meter at a time.
 */
#ifndef LS372_H
#define LS372_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/* Values in a spectrum: 400 to 700 nm in steps of 10 nm. */
#define LS372_SPECTRUM_LEN 31

/* Every function that can fail returns one of these; 0 is success. On failure
 * the outputs are left alone, except that ls372_open sets *meter to NULL. */
typedef enum ls372_status {
    LS372_OK = 0,
    LS372_ERR_ARGUMENT = 1,  /* NULL where it is not allowed, not UTF-8, or no valid value */
    LS372_ERR_NOT_FOUND = 2, /* no meter is connected */
    LS372_ERR_OPEN = 3,      /* the device could not be opened */
    LS372_ERR_IO = 4,        /* reading or writing failed */
    LS372_ERR_TIMEOUT = 5,   /* the meter did not answer in time */
    LS372_ERR_REPLY = 6,     /* the answer was damaged */
    LS372_ERR_REFUSED = 7,   /* the meter refused the command */
    LS372_ERR_OUT_OF_STEP = 8, /* its answers lag behind; plug in the USB cable again */
    /* The connection ended: Bluetooth or the meter was switched off, it went out
     * of reach, or the USB cable was unplugged. Close the meter and open it again
     * to go on. Outside Linux, USB gives LS372_ERR_IO instead. */
    LS372_ERR_DISCONNECTED = 9,
    LS372_ERR_CALIBRATION = 10 /* the calibration failed; is the white cap clean and closed? */
} ls372_status;

typedef struct ls372_meter ls372_meter;

/* One measurement, as the meter computes it: D50, 2 degree observer. */
typedef struct ls372_reading {
    double lab[3];  /* L*, a*, b* */
    double luv[3];  /* L*, u*, v* */
    double lch[3];  /* L*, C*, h in degrees */
    double xyz[3];  /* X, Y, Z in percent, calculated from yxy */
    double yxy[3];  /* Y in percent, x, y */
    uint8_t rgb[3]; /* sRGB */
} ls372_reading;

/* Opens the meter at path, or the first one found on USB if path is NULL. On
 * Linux, "ble" opens the first meter in Bluetooth reach and "ble:NAME" the one
 * of that name; there, the meter refuses to send the spectrum. */
ls372_status ls372_open(const char *path, ls372_meter **meter);

/* Closes the meter, and ends the calls of its button function as
 * ls372_on_button does. NULL is allowed. */
void ls372_close(ls372_meter *meter);

ls372_status ls372_serial(ls372_meter *meter, uint32_t *serial);

/* The firmware version, for example 4.15. */
ls372_status ls372_firmware(ls372_meter *meter, double *version);

/* The battery's voltage: about 4.1 when full and 3.7 when empty. */
ls372_status ls372_battery(ls372_meter *meter, double *volts);

/* The meter's own error code; 0 means that all is well. */
ls372_status ls372_error_code(ls372_meter *meter, uint32_t *code);

/* Calibrates the meter to white. It must stand on its closed white cap: on
 * anything else, all later readings are wrong until the next proper
 * calibration. The library can't check that. Later readings may differ slightly
 * from earlier ones. */
ls372_status ls372_calibrate(ls372_meter *meter);

/* Takes a measurement. */
ls372_status ls372_measure(ls372_meter *meter, ls372_reading *reading);

/* Reflectances in percent of the last measurement; measures nothing itself. */
ls372_status ls372_spectrum(ls372_meter *meter, double percent[LS372_SPECTRUM_LEN]);

/* Settings made in the meter's own menu. */
typedef struct ls372_settings {
    int32_t language;         /* 0 Chinese, 1 English, 3 Turkish */
    int32_t auto_off;         /* 1 if the meter switches itself off, else 0 */
    int32_t auto_off_minutes; /* after how many minutes */
} ls372_settings;

/* Reads the settings; it changes nothing. */
ls372_status ls372_read_settings(ls372_meter *meter, ls372_settings *settings);

/* Sets the language of the meter's menu, by its number above. */
ls372_status ls372_set_language(ls372_meter *meter, int32_t language);

/* Makes the meter switch itself off after 1 to 30 minutes without use; 0 turns
 * that off. */
ls372_status ls372_set_auto_off(ls372_meter *meter, int32_t minutes);

/* A reading saved on the meter itself. */
typedef struct ls372_history_entry {
    char name[52]; /* UTF-8, ends with a zero */
    double lab[3]; /* L*, a*, b* */
} ls372_history_entry;

/* Reads the readings saved on the meter itself, oldest first. Stores at most
 * capacity of them in entries, and the number that the meter has in *count.
 * entries may be NULL if capacity is 0. */
ls372_status ls372_history(ls372_meter *meter, ls372_history_entry *entries, size_t capacity, size_t *count);

/* Gets each measurement taken with the meter's own button, or the error that
 * ended the connection: then reading is NULL, and no more calls follow. The
 * reading is only valid during the call. */
typedef void (*ls372_button_function)(ls372_status status, const ls372_reading *reading, void *user);

/* Calls function with each press of the button, as soon as the meter sends it.
 * It replaces an earlier one; NULL ends the calls, after a running one. user is
 * passed on.
 *
 * The function runs in a thread of its own, which on Linux sleeps until the
 * meter's USB interrupt or Bluetooth notification wakes it. It may use the
 * meter, but not close it. Presses that come meanwhile, or while a command
 * runs, follow afterwards. Only during ls372_measure a press can't be told from
 * the answer. */
ls372_status ls372_on_button(ls372_meter *meter, ls372_button_function function, void *user);

/* Waits for a measurement taken with the meter's own button. This is an error
 * while ls372_on_button has a function. A negative
 * timeout waits forever. A press since the last command counts too. */
ls372_status ls372_wait_button(ls372_meter *meter, int32_t timeout_ms, ls372_reading *reading);

/* Drops earlier button presses. Without a button function, every command does
 * this first. */
ls372_status ls372_discard_pending(ls372_meter *meter);

/* Text of this thread's last failure, "" if there was none. Valid until this
 * thread's next failure. */
const char *ls372_last_error(void);

/* The library's version, for example "0.1.0". */
const char *ls372_version(void);

#ifdef __cplusplus
}
#endif

#endif
