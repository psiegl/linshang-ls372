/* Calls every function of ls372.h on the simulated meter. */
#define _DEFAULT_SOURCE
#include <ls372.h>
#include <stdio.h>
#include <string.h>
#include <unistd.h>

#define CHECK(x) do { if (!(x)) { fprintf(stderr, "line %d: %s (%s)\n", __LINE__, #x, ls372_last_error()); return 1; } } while (0)

struct presses {
    ls372_meter *meter;
    volatile int count;
    double l, first_percent;
};

static void pressed(ls372_status status, const ls372_reading *r, void *user)
{
    struct presses *p = user;
    double percent[LS372_SPECTRUM_LEN];
    if (status || !r || p->count || ls372_spectrum(p->meter, percent))
        return;
    p->l = r->lab[0];
    p->first_percent = percent[0];
    p->count = 1;
}

int main(void)
{
    ls372_meter *m = (ls372_meter *)1;
    ls372_reading r;
    double version = 0, percent[LS372_SPECTRUM_LEN + 1];
    uint32_t serial = 0;

    CHECK(strcmp(ls372_last_error(), "") == 0);
    CHECK(strlen(ls372_version()) >= 5);
    CHECK(ls372_open("/nonexistent", &m) == LS372_ERR_OPEN && !m);
    CHECK(strstr(ls372_last_error(), "cannot open"));
    CHECK(ls372_open("\xff", &m) == LS372_ERR_ARGUMENT);
    CHECK(ls372_open("sim", NULL) == LS372_ERR_ARGUMENT);
    CHECK(ls372_measure(NULL, &r) == LS372_ERR_ARGUMENT);

    CHECK(ls372_open("sim", &m) == LS372_OK && m);
    CHECK(ls372_measure(m, NULL) == LS372_ERR_ARGUMENT);
    CHECK(ls372_serial(m, &serial) == LS372_OK && serial == 12345678);
    CHECK(ls372_firmware(m, &version) == LS372_OK && version == 4.15);
    CHECK(ls372_battery(m, &version) == LS372_OK && version == 4.1);
    CHECK(ls372_error_code(m, &serial) == LS372_OK && serial == 0);
    CHECK(ls372_calibrate(m) == LS372_OK && ls372_calibrate(NULL) == LS372_ERR_ARGUMENT);
    CHECK(ls372_measure(m, &r) == LS372_OK);
    CHECK(r.lab[0] == 62.19 && r.lab[1] == -3.62 && r.lab[2] == -2.57);
    CHECK(r.luv[1] == 2.74 && r.lch[2] == 215.3);
    CHECK(r.xyz[0] > 28.58 && r.xyz[0] < 28.59 && r.xyz[1] == 30.62 && r.xyz[2] > 26.75 && r.xyz[2] < 26.77);
    CHECK(r.yxy[0] == 30.62 && r.yxy[2] == 0.3562);
    CHECK(r.rgb[0] == 142 && r.rgb[2] == 155);
    percent[LS372_SPECTRUM_LEN] = -1;
    CHECK(ls372_spectrum(m, percent) == LS372_OK);
    CHECK(percent[0] == 26.2 && percent[30] == 30.81 && percent[31] == -1);
    {
        ls372_settings s;
        CHECK(ls372_read_settings(m, &s) == LS372_OK && s.language == 1 && s.auto_off == 1 && s.auto_off_minutes == 15);
        CHECK(ls372_read_settings(m, NULL) == LS372_ERR_ARGUMENT);
        CHECK(ls372_set_language(m, 3) == LS372_OK && ls372_set_auto_off(m, 30) == LS372_OK);
        CHECK(ls372_read_settings(m, &s) == LS372_OK && s.language == 3 && s.auto_off == 1 && s.auto_off_minutes == 30);
        CHECK(ls372_set_auto_off(m, 0) == LS372_OK);
        CHECK(ls372_set_language(m, 2) == LS372_ERR_ARGUMENT && ls372_set_language(m, 257) == LS372_ERR_ARGUMENT);
        CHECK(ls372_set_auto_off(m, 31) == LS372_ERR_ARGUMENT && ls372_set_auto_off(m, -1) == LS372_ERR_ARGUMENT);
        CHECK(ls372_set_auto_off(NULL, 5) == LS372_ERR_ARGUMENT);
        CHECK(ls372_read_settings(m, &s) == LS372_OK && s.language == 3 && s.auto_off == 0 && s.auto_off_minutes == 30);
    }
    {
        ls372_history_entry e[2];
        size_t count = 0;
        CHECK(ls372_history(m, NULL, 0, &count) == LS372_OK && count == 2);
        CHECK(ls372_history(m, NULL, 1, &count) == LS372_ERR_ARGUMENT);
        strcpy(e[1].name, "untouched");
        count = 0;
        CHECK(ls372_history(m, e, 1, &count) == LS372_OK && count == 2);
        CHECK(strcmp(e[0].name, "lab1white") == 0 && e[0].lab[0] == 62.19 && strcmp(e[1].name, "untouched") == 0);
        CHECK(ls372_history(m, e, 2, &count) == LS372_OK && strcmp(e[1].name, "lab1blue") == 0 && e[1].lab[2] == -37.35);
    }
    CHECK(ls372_discard_pending(m) == LS372_OK);
    CHECK(ls372_wait_button(m, 10, &r) == LS372_ERR_TIMEOUT);
    CHECK(ls372_wait_button(m, -1, &r) == LS372_OK && r.lab[0] == 26.36);
    {
        struct presses p = {0};
        int tries = 0;
        p.meter = m;
        CHECK(ls372_on_button(NULL, pressed, &p) == LS372_ERR_ARGUMENT);
        CHECK(ls372_on_button(m, pressed, &p) == LS372_OK);
        CHECK(ls372_wait_button(m, 10, &r) == LS372_ERR_ARGUMENT);
        while (!p.count && tries++ < 500)
            CHECK(ls372_serial(m, &serial) == LS372_OK && usleep(400000) == 0);
        CHECK(ls372_on_button(m, NULL, NULL) == LS372_OK);
        CHECK(p.count == 1 && p.l == 62.19 && p.first_percent == 26.2);
        CHECK(ls372_on_button(m, pressed, &p) == LS372_OK); /* closing ends it */
    }
    ls372_close(m);
    CHECK(ls372_open("sim:lost", &m) == LS372_OK && ls372_calibrate(m) == LS372_ERR_CALIBRATION);
    CHECK(ls372_measure(m, &r) == LS372_OK);
    CHECK(ls372_wait_button(m, -1, &r) == LS372_ERR_DISCONNECTED && strstr(ls372_last_error(), "lost"));
    ls372_close(m);
    ls372_close(NULL);
    puts("ok");
    return 0;
}
