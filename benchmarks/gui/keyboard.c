#define _GNU_SOURCE
#include <errno.h>
#include <inttypes.h>
#include <linux/input-event-codes.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <time.h>
#include <unistd.h>
#include <wayland-client.h>
#include <xkbcommon/xkbcommon.h>
#include "virtual-keyboard-client.h"

struct seat_state {
    struct wl_seat *seat;
    struct zwp_virtual_keyboard_manager_v1 *manager;
    unsigned seats;
};

static void global(void *data, struct wl_registry *registry, uint32_t name, const char *interface, uint32_t version) {
    (void)version;
    struct seat_state *state = data;
    if (!strcmp(interface, "wl_seat")) {
        state->seats++;
        if (state->seats == 1) state->seat = wl_registry_bind(registry, name, &wl_seat_interface, 1);
    } else if (!strcmp(interface, "zwp_virtual_keyboard_manager_v1")) {
        state->manager = wl_registry_bind(registry, name, &zwp_virtual_keyboard_manager_v1_interface, 1);
    }
}
static void remove_global(void *data, struct wl_registry *r, uint32_t name) {
    (void)data; (void)r; (void)name;
}
static const struct wl_registry_listener registry_listener = {.global = global, .global_remove = remove_global};

static uint64_t monotonic(void) {
    struct timespec time;
    if (clock_gettime(CLOCK_MONOTONIC, &time)) return 0;
    return (uint64_t)time.tv_sec * 1000000000 + time.tv_nsec;
}

int main(void) {
    struct wl_display *display = wl_display_connect(NULL);
    if (!display) { perror("wayland virtual keyboard connection"); return 2; }
    struct wl_registry *registry = wl_display_get_registry(display);
    struct seat_state state = {0};
    wl_registry_add_listener(registry, &registry_listener, &state);
    if (wl_display_roundtrip(display) < 0 || state.seats != 1 || !state.manager) {
        fputs("Benchmark requires one Wayland seat and zwp_virtual_keyboard_manager_v1\n", stderr);
        wl_display_disconnect(display);
        return 2;
    }
    struct zwp_virtual_keyboard_v1 *keyboard = zwp_virtual_keyboard_manager_v1_create_virtual_keyboard(state.manager, state.seat);
    struct xkb_context *context = xkb_context_new(XKB_CONTEXT_NO_FLAGS);
    const struct xkb_rule_names rules = {.rules = "evdev", .model = "pc105", .layout = "us"};
    struct xkb_keymap *keymap = context ? xkb_keymap_new_from_names(context, &rules, XKB_KEYMAP_COMPILE_NO_FLAGS) : NULL;
    if (!keymap) return 2;
    char *text = xkb_keymap_get_as_string(keymap, XKB_KEYMAP_FORMAT_TEXT_V1);
    if (!text) return 2;
    size_t bytes = strlen(text) + 1;
    int fd = memfd_create("rofi-benchmark-keymap", MFD_CLOEXEC);
    if (fd < 0 || write(fd, text, bytes) != (ssize_t)bytes) return 2;
    zwp_virtual_keyboard_v1_keymap(keyboard, WL_KEYBOARD_KEYMAP_FORMAT_XKB_V1, fd, (uint32_t)bytes);
    close(fd);
    free(text);
    xkb_keymap_unref(keymap);
    xkb_context_unref(context);
    if (wl_display_roundtrip(display) < 0) return 2;
    printf("READY %u %u %u\n", KEY_Z, KEY_BACKSPACE, KEY_ENTER);
    fflush(stdout);
    char line[64];
    while (fgets(line, sizeof(line), stdin)) {
        uint32_t sequence;
        char command, extra;
        if (sscanf(line, "%" SCNu32 " %c %c", &sequence, &command, &extra) != 2) {
            fputs("Invalid virtual keyboard command\n", stderr);
            return 2;
        }
        if (command == 's') {
            if (wl_display_roundtrip(display) < 0) { perror("virtual keyboard sync"); return 2; }
            printf("SYNC %" PRIu32 "\n", sequence);
            fflush(stdout);
            continue;
        }
        uint32_t code;
        switch (command) {
            case 'z': code = KEY_Z; break;
            case 'b': code = KEY_BACKSPACE; break;
            case 'e': code = KEY_ENTER; break;
            default: return 2;
        }
        uint64_t issued = monotonic();
        uint32_t ms = (uint32_t)(issued / 1000000);
        zwp_virtual_keyboard_v1_key(keyboard, ms, code, WL_KEYBOARD_KEY_STATE_PRESSED);
        zwp_virtual_keyboard_v1_key(keyboard, ms, code, WL_KEYBOARD_KEY_STATE_RELEASED);
        if (wl_display_flush(display) < 0) { perror("virtual key flush"); return 2; }
        printf("SENT %" PRIu32 " %u %" PRIu32 " %" PRIu64 "\n", sequence, code, ms, issued);
        fflush(stdout);
    }
    zwp_virtual_keyboard_v1_destroy(keyboard);
    wl_display_flush(display);
    wl_display_disconnect(display);
    return 0;
}
