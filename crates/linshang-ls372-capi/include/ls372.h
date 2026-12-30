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
 * A meter may move between threads, but only one thread may use it at a time.
 * Only one program should use a meter at a time.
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
    LS372_ERR_ARGUMENT = 1,  /* NULL where it is not allowed, or not UTF-8 */
    LS372_ERR_NOT_FOUND = 2, /* no meter is connected */
    LS372_ERR_OPEN = 3,      /* the device could not be opened */
    LS372_ERR_IO = 4,        /* reading or writing failed */
    LS372_ERR_TIMEOUT = 5,   /* the meter did not answer in time */
    LS372_ERR_REPLY = 6,     /* the answer was damaged */
    LS372_ERR_REFUSED = 7,   /* the meter refused the command */
    LS372_ERR_OUT_OF_STEP = 8 /* its answers lag behind; plug in the USB cable again */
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

/* Closes the meter. NULL is allowed. */
void ls372_close(ls372_meter *meter);

ls372_status ls372_serial(ls372_meter *meter, uint32_t *serial);

/* The firmware version, for example 4.15. */
ls372_status ls372_firmware(ls372_meter *meter, double *version);

/* Takes a measurement. */
ls372_status ls372_measure(ls372_meter *meter, ls372_reading *reading);

/* Reflectances in percent of the last measurement; measures nothing itself. */
ls372_status ls372_spectrum(ls372_meter *meter, double percent[LS372_SPECTRUM_LEN]);

/* A reading saved on the meter itself. */
typedef struct ls372_history_entry {
    char name[52]; /* UTF-8, ends with a zero */
    double lab[3]; /* L*, a*, b* */
} ls372_history_entry;

/* Reads the readings saved on the meter itself, oldest first. Stores at most
 * capacity of them in entries, and the number that the meter has in *count.
 * entries may be NULL if capacity is 0. */
ls372_status ls372_history(ls372_meter *meter, ls372_history_entry *entries, size_t capacity, size_t *count);

/* Waits for a measurement taken with the meter's own button. A negative
 * timeout waits forever. A press since the last command counts too. */
ls372_status ls372_wait_button(ls372_meter *meter, int32_t timeout_ms, ls372_reading *reading);

/* Drops earlier button presses. Every command does this first. */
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
