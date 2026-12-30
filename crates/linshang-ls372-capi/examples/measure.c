/* Measures once and prints Lab and the spectrum. See the README for how to
 * build it. Usage: measure [PATH] */
#include <ls372.h>
#include <stdio.h>

int main(int argc, char **argv)
{
    ls372_meter *meter;
    ls372_reading r;
    double percent[LS372_SPECTRUM_LEN];
    int status = 0;

    if (ls372_open(argc > 1 ? argv[1] : NULL, &meter) || ls372_measure(meter, &r) ||
        ls372_spectrum(meter, percent)) {
        fprintf(stderr, "%s\n", ls372_last_error());
        status = 1;
    } else {
        printf("L %.2f  a %.2f  b %.2f\n", r.lab[0], r.lab[1], r.lab[2]);
        for (int i = 0; i < LS372_SPECTRUM_LEN; i++)
            printf("%d nm  %.2f %%\n", 400 + 10 * i, percent[i]);
    }
    ls372_close(meter);
    return status;
}
