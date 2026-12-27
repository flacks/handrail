// Fallback for Linux UVC drivers caching the saturation control. Read only the
// published 156-byte LeapUVC calibration, then restore the sharpness selector.
// stdout carries the calibration record only on matching forward/reverse reads.
#include <libusb.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

static volatile sig_atomic_t stopping;
static void stop(int sig) { stopping = sig; }

static int get(libusb_device_handle *h, int control) {
    unsigned char data[4] = {0};
    int n = libusb_control_transfer(h, 0xa1, 0x81, control << 8, 5 << 8,
                                    data, sizeof data, 500);
    if (n < 1) return -1;
    return data[0];
}

static int select_value(libusb_device_handle *h, unsigned char value) {
    unsigned char data[4] = {value, 0, 0, 0};
    return libusb_control_transfer(h, 0x21, 1, 8 << 8, 5 << 8,
                                   data, sizeof data, 500) == sizeof data;
}

static int read_pass(libusb_device_handle *h, unsigned char *data, int reverse) {
    for (int i = 0; i < 156 && !stopping; ++i) {
        int index = reverse ? 155-i : i;
        if (!select_value(h, 100+index)) return 0;
        usleep(4000);
        int value = get(h, 7);
        if (value < 0) return 0;
        data[index] = value;
    }
    return !stopping;
}

int main(int argc, char **argv) {
    if (argc != 3) {
        fprintf(stderr, "Usage: read_calibration BUS DEVICE\n");
        return 2;
    }
    signal(SIGINT, stop);
    signal(SIGTERM, stop);
    signal(SIGHUP, stop);
    unsigned char first[156], second[156];
    libusb_context *ctx = NULL;
    if (libusb_init(&ctx) != 0) return 2;
    libusb_device_handle *h = libusb_open_device_with_vid_pid(ctx, 0xf182, 3);
    int ok = 0;
    if (!h || libusb_get_bus_number(libusb_get_device(h)) != atoi(argv[1]) ||
        libusb_get_device_address(libusb_get_device(h)) != atoi(argv[2])) {
        fprintf(stderr, "Expected one accessible Leap at the specified USB address\n");
        goto done;
    }
    if (libusb_set_auto_detach_kernel_driver(h, 1) || libusb_claim_interface(h, 0)) {
        fprintf(stderr, "Cannot claim Leap control interface\n");
        goto done;
    }
    int original = get(h, 8);
    if (original >= 0) {
        ok = read_pass(h, first, 0) && read_pass(h, second, 1)
            && !memcmp(first, second, sizeof first);
        if (!select_value(h, original)) {
            fprintf(stderr, "Cannot restore original selector\n");
            ok = 0;
        }
    }
    if (libusb_release_interface(h, 0)) {
        fprintf(stderr, "Error releasing Leap control interface\n");
        ok = 0;
    }
done:
    if (h) libusb_close(h);
    libusb_exit(ctx);
    if (!ok) {
        fprintf(stderr, "Calibration unavailable or inconsistent\n");
        return 1;
    }
    return fwrite(first, 1, sizeof first, stdout) == sizeof first ? 0 : 1;
}
