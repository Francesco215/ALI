/*
 * Reboot into the UF2 bootloader when the USB host sets the serial port's
 * baud rate to 1200 and then, within a second, to 2400.
 *
 * Two steps, not the Arduino-style "1200 baud touch": Linux remembers a
 * serial port's last baud rate and may send it again when some other
 * program opens the port later. A lone remembered rate, whichever it is,
 * never reboots the keyboard.
 *
 * Added to local builds by zmk-keymap-studio (ZMK_EXTRA_MODULES).
 */

#include <zephyr/device.h>
#include <zephyr/devicetree.h>
#include <zephyr/drivers/uart/cdc_acm.h>
#include <zephyr/init.h>
#include <zephyr/kernel.h>
#include <zephyr/sys/reboot.h>

/* As ZMK's RST_UF2 (&bootloader): the Adafruit nRF52 bootloader stays in
 * UF2 mode after a reboot with this value in GPREGRET. */
#define KEYMAP_STUDIO_RST_UF2 0x57
#define ARM_RATE 1200
#define FIRE_RATE 2400
#define ARM_WINDOW_MS 1000

#if DT_HAS_CHOSEN(zmk_studio_rpc_uart) &&                                       \
    DT_NODE_HAS_COMPAT(DT_CHOSEN(zmk_studio_rpc_uart), zephyr_cdc_acm_uart)
#define RESTART_UART DT_CHOSEN(zmk_studio_rpc_uart)
#elif DT_HAS_COMPAT_STATUS_OKAY(zephyr_cdc_acm_uart)
#define RESTART_UART DT_COMPAT_GET_ANY_STATUS_OKAY(zephyr_cdc_acm_uart)
#endif

#ifdef RESTART_UART

static int64_t armed_at = -1;

static void reboot_handler(struct k_work *work) { sys_reboot(KEYMAP_STUDIO_RST_UF2); }

static K_WORK_DELAYABLE_DEFINE(reboot_work, reboot_handler);

static void rate_changed(const struct device *dev, uint32_t rate) {
    int64_t now = k_uptime_get();
    if (rate == ARM_RATE) {
        armed_at = now;
        return;
    }
    bool fire = rate == FIRE_RATE && armed_at >= 0 && now - armed_at <= ARM_WINDOW_MS;
    armed_at = -1;
    if (fire) {
        /* Let the SET_LINE_CODING request complete first. */
        k_work_reschedule(&reboot_work, K_MSEC(100));
    }
}

static int usb_restart_init(void) {
    const struct device *dev = DEVICE_DT_GET(RESTART_UART);
    if (!device_is_ready(dev)) {
        return -ENODEV;
    }
    return cdc_acm_dte_rate_callback_set(dev, rate_changed);
}

SYS_INIT(usb_restart_init, APPLICATION, CONFIG_APPLICATION_INIT_PRIORITY);

#endif /* RESTART_UART */
