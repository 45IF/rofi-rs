/* Protocol adapters generated from public Wayland XML. Application state, buffer
 * leasing, layout, rendering and launch decisions live in Rust. */
#define _GNU_SOURCE
#include <errno.h>
#include <poll.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <sys/stat.h>
#include <unistd.h>
#include <wayland-client.h>
#include <pango/pango.h>
#include <xkbcommon/xkbcommon.h>
#include <xkbcommon/xkbcommon-compose.h>
#include "layer-shell-client.h"
#include "viewporter-client.h"
#include "fractional-scale-client.h"
#include "presentation-time-client.h"
#include "text-input-client.h"

#define EVENTS 128
#define BUFFERS 3

enum event_kind { CONFIGURE = 1, CLOSE, SCALE, PRESS, INSERT, RELEASE, FOCUS,
                  IME_COMMIT, IME_DELETE, IME_PREEDIT, PRESENTED, DISCARDED, PRESENTATION_CLOCK, REPEAT_INFO, REPEAT_START, REPEAT_STOP, REPEAT_RESET };
struct event { uint32_t kind, a, b; uint64_t ns; char *text; };
struct native;
struct buffer { struct native *owner; struct wl_buffer *wl; uint32_t slot; };
struct feedback { struct native *owner; struct wp_presentation_feedback *object; struct feedback *next; uint32_t serial; };
struct output {
    struct native *owner;
    struct wl_output *object;
    struct output *next;
    uint32_t name, scale, pending_scale;
    bool entered;
};
struct native {
    struct wl_display *display;
    struct wl_registry *registry;
    struct wl_compositor *compositor;
    struct wl_shm *shm;
    struct wl_seat *seat;
    struct wl_keyboard *keyboard;
    struct zwlr_layer_shell_v1 *shell;
    struct zwlr_layer_surface_v1 *layer;
    struct wl_surface *surface;
    struct wp_presentation *presentation;
    struct wp_viewporter *viewporter;
    struct wp_viewport *viewport;
    struct wp_fractional_scale_manager_v1 *fractional_manager;
    struct wp_fractional_scale_v1 *fractional;
    uint32_t seat_name;
    bool fractional_preferred, surface_preferred;
    struct output *outputs;
    struct zwp_text_input_manager_v3 *text_manager;
    struct zwp_text_input_v3 *text_input;
    struct xkb_context *xkb;
    struct xkb_state *keys;
    struct xkb_compose_state *compose;
    struct event events[EVENTS];
    struct buffer slots[BUFFERS];
    struct feedback *feedback;
    char *ime_commit, *ime_preedit, *surrounding;
    int32_t cursor, preedit_cursor;
    uint32_t text_serial;
    uint32_t ime_before, ime_after;
    unsigned read, count;
    bool failed, focused, text_focused, text_dirty, text_external, text_deferred, preedit_pending, preedit_visible, measure, configure_pending;
    uint32_t configure_serial;
};

static void enqueue(struct native *n, struct event e) {
    if (n->count == EVENTS) {
        free(e.text);
        n->failed = true;
        return;
    }
    n->events[(n->read + n->count++) % EVENTS] = e;
}

static void send_text(struct native *n, uint32_t kind, const char *text) {
    char *copy = strdup(text ? text : "");
    if (!copy) n->failed = true;
    else enqueue(n, (struct event){.kind = kind, .text = copy});
}

int native_next(struct native *n, struct event *out) {
    if (n->failed) return -1;
    if (!n->count) return 0;
    *out = n->events[n->read];
    n->read = (n->read + 1) % EVENTS;
    n->count--;
    return 1;
}

static void keymap(void *data, struct wl_keyboard *kbd, uint32_t format, int fd, uint32_t size) {
    (void)kbd;
    struct native *n = data;
    enqueue(n, (struct event){.kind = REPEAT_RESET});
    if (n->compose) xkb_compose_state_reset(n->compose);
    struct xkb_state *state = NULL;
    struct stat status;
    if (format == WL_KEYBOARD_KEYMAP_FORMAT_XKB_V1 && size > 1 && size <= 16 * 1024 * 1024 &&
        fstat(fd, &status) == 0 && S_ISREG(status.st_mode) && status.st_size >= size) {
        char *map = mmap(NULL, size, PROT_READ, MAP_PRIVATE, fd, 0);
        if (map != MAP_FAILED) {
            struct xkb_keymap *keymap = xkb_keymap_new_from_buffer(n->xkb, map, size - (map[size - 1] == '\0'),
                                                                XKB_KEYMAP_FORMAT_TEXT_V1, XKB_KEYMAP_COMPILE_NO_FLAGS);
            if (keymap) {
                state = xkb_state_new(keymap);
                xkb_keymap_unref(keymap);
            }
            munmap(map, size);
        }
    }
    if (state || format == WL_KEYBOARD_KEYMAP_FORMAT_NO_KEYMAP) {
        xkb_state_unref(n->keys);
        n->keys = state;
    } else {
        fprintf(stderr, "rofi-rs-native: compositor supplied an invalid keyboard map\n");
    }
    close(fd);
}

static void key_enter(void *data, struct wl_keyboard *kbd, uint32_t serial, struct wl_surface *surface, struct wl_array *keys) {
    (void)kbd; (void)serial; (void)keys;
    struct native *n = data;
    if (surface != n->surface) return;
    n->focused = true;
    enqueue(n, (struct event){.kind = FOCUS, .a = 1});
}

static void key_leave(void *data, struct wl_keyboard *kbd, uint32_t serial, struct wl_surface *surface) {
    (void)kbd; (void)serial;
    struct native *n = data;
    if (surface != n->surface) return;
    n->focused = false;
    if (n->compose) xkb_compose_state_reset(n->compose);
    enqueue(n, (struct event){.kind = FOCUS});
}

static bool command_key(xkb_keysym_t sym) {
    switch (sym) {
        case XKB_KEY_Escape: case XKB_KEY_Return: case XKB_KEY_KP_Enter:
        case XKB_KEY_BackSpace: case XKB_KEY_Up: case XKB_KEY_Down:
        case XKB_KEY_KP_Up: case XKB_KEY_KP_Down: case XKB_KEY_Page_Up:
        case XKB_KEY_Page_Down: case XKB_KEY_KP_Page_Up: case XKB_KEY_KP_Page_Down:
        case XKB_KEY_Left: case XKB_KEY_Right: case XKB_KEY_KP_Left: case XKB_KEY_KP_Right:
        case XKB_KEY_Home: case XKB_KEY_End:
            return true;
        default: return false;
    }
}

static bool keypress(struct native *n, uint32_t raw, bool repeated) {
    if (!n->focused || !n->keys || raw > UINT32_MAX - 8) return false;
    xkb_keycode_t code = raw + 8;
    xkb_keysym_t sym = xkb_state_key_get_one_sym(n->keys, code);
    bool repeatable = xkb_keymap_key_repeats(xkb_state_get_keymap(n->keys), code);
    if (command_key(sym)) {
        if (sym == XKB_KEY_Escape || sym == XKB_KEY_Return || sym == XKB_KEY_KP_Enter) {
            if (!repeated && (sym == XKB_KEY_Escape || !n->preedit_visible))
                enqueue(n, (struct event){.kind = PRESS, .a = sym, .b =
                    xkb_state_mod_name_is_active(n->keys, XKB_MOD_NAME_SHIFT, XKB_STATE_MODS_EFFECTIVE) > 0});
            return false;
        }
        if (n->preedit_visible) return false;
        if (n->compose && xkb_compose_state_get_status(n->compose) == XKB_COMPOSE_COMPOSING && sym == XKB_KEY_BackSpace) {
            xkb_compose_state_reset(n->compose);
            return false;
        }
        enqueue(n, (struct event){.kind = PRESS, .a = sym});
        return repeatable;
    }
    if (n->preedit_visible || xkb_state_mod_name_is_active(n->keys, XKB_MOD_NAME_CTRL, XKB_STATE_MODS_EFFECTIVE) > 0) return false;
    char text[128];
    int length;
    if (!repeated && n->compose && xkb_compose_state_feed(n->compose, sym) == XKB_COMPOSE_FEED_ACCEPTED) {
        switch (xkb_compose_state_get_status(n->compose)) {
            case XKB_COMPOSE_COMPOSING: return false;
            case XKB_COMPOSE_COMPOSED:
                length = xkb_compose_state_get_utf8(n->compose, text, sizeof(text));
                xkb_compose_state_reset(n->compose);
                if (length > 0 && (size_t)length < sizeof(text)) send_text(n, INSERT, text);
                return false;
            case XKB_COMPOSE_CANCELLED: xkb_compose_state_reset(n->compose); return false;
            default: break;
        }
    }
    length = xkb_state_key_get_utf8(n->keys, code, text, sizeof(text));
    if (length <= 0 || (size_t)length >= sizeof(text)) return false;
    send_text(n, INSERT, text);
    return repeatable;
}

void native_repeat(struct native *n, uint32_t raw) {
    if (!keypress(n, raw, true)) enqueue(n, (struct event){.kind = REPEAT_STOP, .a = raw});
}

static void key(void *data, struct wl_keyboard *kbd, uint32_t serial, uint32_t time, uint32_t raw, uint32_t state) {
    (void)kbd; (void)serial; (void)time;
    struct native *n = data;
    if (state == WL_KEYBOARD_KEY_STATE_RELEASED) {
        enqueue(n, (struct event){.kind = REPEAT_STOP, .a = raw});
    } else if (state == WL_KEYBOARD_KEY_STATE_PRESSED && keypress(n, raw, false)) {
        enqueue(n, (struct event){.kind = REPEAT_START, .a = raw});
    }
}

static void modifiers(void *data, struct wl_keyboard *kbd, uint32_t serial, uint32_t depressed, uint32_t latched, uint32_t locked, uint32_t group) {
    (void)kbd; (void)serial;
    struct native *n = data;
    if (n->keys) xkb_state_update_mask(n->keys, depressed, latched, locked, 0, 0, group);
}

static void repeat_info(void *data, struct wl_keyboard *kbd, int32_t rate, int32_t delay) {
    (void)kbd;
    enqueue(data, (struct event){.kind = REPEAT_INFO, .a = rate > 0 ? (uint32_t)rate : 0,
                                  .b = delay > 0 ? (uint32_t)delay : 0});
}

static const struct wl_keyboard_listener key_listener = { keymap, key_enter, key_leave, key, modifiers, repeat_info };

static void seat_caps(void *data, struct wl_seat *seat, uint32_t caps) {
    struct native *n = data;
    if ((caps & WL_SEAT_CAPABILITY_KEYBOARD) && !n->keyboard) {
        n->keyboard = wl_seat_get_keyboard(seat);
        if (n->keyboard) wl_keyboard_add_listener(n->keyboard, &key_listener, n);
        else n->failed = true;
    } else if (!(caps & WL_SEAT_CAPABILITY_KEYBOARD) && n->keyboard) {
        if (wl_keyboard_get_version(n->keyboard) >= WL_KEYBOARD_RELEASE_SINCE_VERSION)
            wl_keyboard_release(n->keyboard);
        else wl_keyboard_destroy(n->keyboard);
        n->keyboard = NULL;
        xkb_state_unref(n->keys);
        n->keys = NULL;
        if (n->compose) xkb_compose_state_reset(n->compose);
        n->focused = false;
        enqueue(n, (struct event){.kind = FOCUS});
    }
}

static void seat_name(void *data, struct wl_seat *seat, const char *name) { (void)data; (void)seat; (void)name; }
static const struct wl_seat_listener seat_listener = {seat_caps, seat_name};

void native_flush_text(struct native *n) {
    if (!n->text_focused || n->text_deferred || !n->text_dirty) return;
    const char *text = n->surrounding ? n->surrounding : "";
    zwp_text_input_v3_set_surrounding_text(n->text_input, text, n->cursor, n->cursor);
    if (n->text_external)
        zwp_text_input_v3_set_text_change_cause(n->text_input, ZWP_TEXT_INPUT_V3_CHANGE_CAUSE_OTHER);
    zwp_text_input_v3_set_cursor_rectangle(n->text_input, 24, 21, 1, 21);
    zwp_text_input_v3_commit(n->text_input);
    n->text_serial++;
    n->text_dirty = n->text_external = false;
}

int native_set_text(struct native *n, const char *text, int32_t cursor, int external_edit) {
    if (!n->text_input) return 0;
    char *new_text = strdup(text);
    if (!new_text) return -1;
    free(n->surrounding);
    n->surrounding = new_text;
    n->cursor = cursor;
    n->text_external |= external_edit != 0;
    n->text_dirty = true;
    return 0;
}

static void text_enter(void *data, struct zwp_text_input_v3 *text, struct wl_surface *surface) {
    struct native *n = data;
    if (surface != n->surface) return;
    n->text_focused = true;
    n->text_deferred = false;
    n->text_dirty = true;
    zwp_text_input_v3_enable(text);
    zwp_text_input_v3_set_content_type(text, ZWP_TEXT_INPUT_V3_CONTENT_HINT_NONE, ZWP_TEXT_INPUT_V3_CONTENT_PURPOSE_NORMAL);
    native_flush_text(n);
}

static void text_leave(void *data, struct zwp_text_input_v3 *text, struct wl_surface *surface) {
    (void)text;
    struct native *n = data;
    if (surface != n->surface) return;
    n->text_focused = false;
    n->text_deferred = false;
    free(n->ime_commit);
    free(n->ime_preedit);
    n->ime_commit = n->ime_preedit = NULL;
    n->ime_before = n->ime_after = 0;
    n->preedit_pending = false;
    n->preedit_visible = false;
    send_text(n, IME_PREEDIT, "");
}

static void text_preedit(void *data, struct zwp_text_input_v3 *text, const char *value, int32_t begin, int32_t end) {
    (void)text; (void)end;
    struct native *n = data;
    free(n->ime_preedit);
    n->ime_preedit = strdup(value ? value : "");
    if (!n->ime_preedit) n->failed = true;
    n->preedit_cursor = begin;
    n->preedit_pending = true;
}

static void text_commit(void *data, struct zwp_text_input_v3 *text, const char *value) {
    (void)text;
    struct native *n = data;
    free(n->ime_commit);
    n->ime_commit = value ? strdup(value) : NULL;
    if (value && !n->ime_commit) n->failed = true;
}

static void text_delete(void *data, struct zwp_text_input_v3 *text, uint32_t before, uint32_t after) {
    (void)text;
    struct native *n = data;
    n->ime_before = before;
    n->ime_after = after;
}

static void text_done(void *data, struct zwp_text_input_v3 *text, uint32_t serial) {
    (void)text;
    struct native *n = data;
    if (n->text_focused) {
        if (n->ime_before || n->ime_after) enqueue(n, (struct event){.kind = IME_DELETE, .a = n->ime_before, .b = n->ime_after});
        if (n->ime_commit) send_text(n, IME_COMMIT, n->ime_commit);
        n->text_deferred = serial != n->text_serial;
        if (n->preedit_pending || n->preedit_visible) {
            char *preedit = n->ime_preedit ? n->ime_preedit : strdup("");
            n->ime_preedit = NULL;
            n->preedit_visible = preedit && preedit[0];
            if (!preedit) n->failed = true;
            else enqueue(n, (struct event){.kind = IME_PREEDIT, .a = (uint32_t)n->preedit_cursor, .text = preedit});
        }
    }
    free(n->ime_commit);
    free(n->ime_preedit);
    n->ime_commit = n->ime_preedit = NULL;
    n->ime_before = n->ime_after = 0;
    n->preedit_pending = false;
}

static const struct zwp_text_input_v3_listener text_listener = {
    .enter = text_enter, .leave = text_leave, .preedit_string = text_preedit,
    .commit_string = text_commit, .delete_surrounding_text = text_delete, .done = text_done,
};

static void presentation_clock(void *data, struct wp_presentation *presentation, uint32_t id) {
    (void)presentation;
    enqueue(data, (struct event){.kind = PRESENTATION_CLOCK, .a = id});
}
static const struct wp_presentation_listener clock_listener = {.clock_id = presentation_clock};

static void legacy_scale(struct native *n) {
    if (!n->surface || n->fractional_preferred || n->surface_preferred ||
        wl_surface_get_version(n->surface) < WL_SURFACE_SET_BUFFER_SCALE_SINCE_VERSION) return;
    uint32_t scale = 1;
    for (struct output *o = n->outputs; o; o = o->next)
        if (o->entered && o->scale > scale) scale = o->scale;
    enqueue(n, (struct event){.kind = SCALE, .a = scale * 120});
}

static void output_geometry(void *data, struct wl_output *object, int32_t x, int32_t y,
                            int32_t width, int32_t height, int32_t subpixel, const char *make,
                            const char *model, int32_t transform) {
    (void)data; (void)object; (void)x; (void)y; (void)width; (void)height; (void)subpixel;
    (void)make; (void)model; (void)transform;
}
static void output_mode(void *data, struct wl_output *object, uint32_t flags,
                        int32_t width, int32_t height, int32_t refresh) {
    (void)data; (void)object; (void)flags; (void)width; (void)height; (void)refresh;
}
static void output_done(void *data, struct wl_output *object) {
    (void)object;
    struct output *o = data;
    o->scale = o->pending_scale;
    if (o->entered) legacy_scale(o->owner);
}
static void output_scale(void *data, struct wl_output *object, int32_t factor) {
    (void)object;
    struct output *o = data;
    if (factor > 0 && (uint32_t)factor <= UINT32_MAX / 120) o->pending_scale = (uint32_t)factor;
}
static const struct wl_output_listener output_listener = {
    .geometry = output_geometry, .mode = output_mode, .done = output_done, .scale = output_scale,
};

static uint32_t limit(uint32_t version, uint32_t max) { return version < max ? version : max; }
static void global(void *data, struct wl_registry *registry, uint32_t name, const char *iface, uint32_t version) {
    struct native *n = data;
    if (!strcmp(iface, "wl_compositor") && !n->compositor)
        n->compositor = wl_registry_bind(registry, name, &wl_compositor_interface, limit(version, 6));
    else if (!strcmp(iface, "wl_shm") && !n->shm)
        n->shm = wl_registry_bind(registry, name, &wl_shm_interface, 1);
    else if (!strcmp(iface, "wl_output") && version >= 2 &&
             (!n->compositor || wl_compositor_get_version(n->compositor) < 6)) {
        struct output *o = calloc(1, sizeof(*o));
        if (!o) { n->failed = true; return; }
        o->object = wl_registry_bind(registry, name, &wl_output_interface, 2);
        if (!o->object) { free(o); n->failed = true; return; }
        o->owner = n;
        o->name = name;
        o->scale = o->pending_scale = 1;
        o->next = n->outputs;
        n->outputs = o;
        wl_output_add_listener(o->object, &output_listener, o);
    } else if (!strcmp(iface, "wl_seat") && !n->seat) {
        n->seat = wl_registry_bind(registry, name, &wl_seat_interface, limit(version, 8));
        n->seat_name = name;
        if (n->seat) wl_seat_add_listener(n->seat, &seat_listener, n);
        else n->failed = true;
    } else if (!strcmp(iface, "zwlr_layer_shell_v1") && !n->shell)
        n->shell = wl_registry_bind(registry, name, &zwlr_layer_shell_v1_interface, limit(version, 4));
    else if (n->measure && !strcmp(iface, "wp_presentation") && !n->presentation) {
        n->presentation = wl_registry_bind(registry, name, &wp_presentation_interface, 1);
        if (n->presentation) wp_presentation_add_listener(n->presentation, &clock_listener, n);
    } else if (!strcmp(iface, "wp_viewporter") && !n->viewporter)
        n->viewporter = wl_registry_bind(registry, name, &wp_viewporter_interface, 1);
    else if (!strcmp(iface, "wp_fractional_scale_manager_v1") && !n->fractional_manager)
        n->fractional_manager = wl_registry_bind(registry, name, &wp_fractional_scale_manager_v1_interface, 1);
    else if (!strcmp(iface, "zwp_text_input_manager_v3") && !n->text_manager)
        n->text_manager = wl_registry_bind(registry, name, &zwp_text_input_manager_v3_interface, 1);
}

static void global_remove(void *data, struct wl_registry *registry, uint32_t name) {
    (void)registry;
    struct native *n = data;
    if (n->seat && name == n->seat_name) enqueue(n, (struct event){.kind = CLOSE});
    for (struct output **p = &n->outputs; *p; p = &(*p)->next) {
        struct output *o = *p;
        if (o->name != name) continue;
        *p = o->next;
        wl_output_destroy(o->object);
        if (o->entered) legacy_scale(n);
        free(o);
        break;
    }
}
static const struct wl_registry_listener registry_listener = {global, global_remove};

static void configure(void *data, struct zwlr_layer_surface_v1 *surface, uint32_t serial, uint32_t width, uint32_t height) {
    (void)surface;
    struct native *n = data;
    n->configure_pending = true;
    n->configure_serial = serial;
    enqueue(data, (struct event){.kind = CONFIGURE, .a = width, .b = height});
}
static void closed(void *data, struct zwlr_layer_surface_v1 *surface) {
    (void)surface;
    enqueue(data, (struct event){.kind = CLOSE});
}
static const struct zwlr_layer_surface_v1_listener layer_listener = {configure, closed};

static void surface_output(struct native *n, struct wl_output *object, bool entered) {
    for (struct output *o = n->outputs; o; o = o->next) {
        if (o->object != object) continue;
        o->entered = entered;
        legacy_scale(n);
        break;
    }
}
static void surface_enter(void *data, struct wl_surface *surface, struct wl_output *output) {
    (void)surface;
    surface_output(data, output, true);
}
static void surface_leave(void *data, struct wl_surface *surface, struct wl_output *output) {
    (void)surface;
    surface_output(data, output, false);
}
static void surface_scale(void *data, struct wl_surface *surface, int32_t scale) {
    (void)surface;
    struct native *n = data;
    if (scale <= 0 || (uint32_t)scale > UINT32_MAX / 120) return;
    n->surface_preferred = true;
    if (!n->fractional_preferred) enqueue(n, (struct event){.kind = SCALE, .a = (uint32_t)scale * 120});
}
static void surface_transform(void *data, struct wl_surface *surface, uint32_t transform) { (void)data; (void)surface; (void)transform; }
static const struct wl_surface_listener surface_listener = {surface_enter, surface_leave, surface_scale, surface_transform};

static void fractional_scale(void *data, struct wp_fractional_scale_v1 *object, uint32_t scale) {
    (void)object;
    struct native *n = data;
    n->fractional_preferred = true;
    enqueue(n, (struct event){.kind = SCALE, .a = scale});
}
static const struct wp_fractional_scale_v1_listener fractional_listener = {.preferred_scale = fractional_scale};

struct native *native_new(int measure) {
    struct native *n = calloc(1, sizeof(*n));
    if (!n) return NULL;
    n->measure = measure;
    n->display = wl_display_connect(NULL);
    if (!n->display) { free(n); return NULL; }
    n->xkb = xkb_context_new(XKB_CONTEXT_NO_FLAGS);
    if (!n->xkb) { wl_display_disconnect(n->display); free(n); errno = ENOMEM; return NULL; }
    n->registry = wl_display_get_registry(n->display);
    if (!n->registry) {
        xkb_context_unref(n->xkb);
        wl_display_disconnect(n->display);
        free(n);
        errno = ENOMEM;
        return NULL;
    }
    wl_registry_add_listener(n->registry, &registry_listener, n);
    return n;
}

void native_compose(struct native *n, const char *locale) {
    struct xkb_compose_table *table = xkb_compose_table_new_from_locale(n->xkb, locale, XKB_COMPOSE_COMPILE_NO_FLAGS);
    if (table) {
        n->compose = xkb_compose_state_new(table, XKB_COMPOSE_STATE_NO_FLAGS);
        xkb_compose_table_unref(table);
    }
}

int native_discover(struct native *n) {
    if (wl_display_roundtrip(n->display) < 0) return -1;
    if (!n->compositor || !n->shell || !n->shm || !n->seat) return -2;
    if (n->failed) { errno = ENOMEM; return -1; }
    return 0;
}

int native_open(struct native *n, uint32_t width, uint32_t height) {
    n->surface = wl_compositor_create_surface(n->compositor);
    if (!n->surface) return -1;
    wl_surface_add_listener(n->surface, &surface_listener, n);
    n->layer = zwlr_layer_shell_v1_get_layer_surface(n->shell, n->surface, NULL, ZWLR_LAYER_SHELL_V1_LAYER_OVERLAY, "rofi");
    if (!n->layer) return -1;
    zwlr_layer_surface_v1_add_listener(n->layer, &layer_listener, n);
    if (n->viewporter && n->fractional_manager) {
        n->viewport = wp_viewporter_get_viewport(n->viewporter, n->surface);
        n->fractional = wp_fractional_scale_manager_v1_get_fractional_scale(n->fractional_manager, n->surface);
        if (!n->viewport || !n->fractional) return -1;
        wp_fractional_scale_v1_add_listener(n->fractional, &fractional_listener, n);
    }
    zwlr_layer_surface_v1_set_size(n->layer, width, height);
    zwlr_layer_surface_v1_set_exclusive_zone(n->layer, -1);
    zwlr_layer_surface_v1_set_keyboard_interactivity(n->layer, ZWLR_LAYER_SURFACE_V1_KEYBOARD_INTERACTIVITY_EXCLUSIVE);
    if (n->text_manager) {
        n->text_input = zwp_text_input_manager_v3_get_text_input(n->text_manager, n->seat);
        if (!n->text_input) return -1;
        zwp_text_input_v3_add_listener(n->text_input, &text_listener, n);
    }
    wl_surface_commit(n->surface);
    if (wl_display_flush(n->display) < 0 && errno != EAGAIN) return -1;
    return 0;
}

static void buffer_release(void *data, struct wl_buffer *wl) {
    (void)wl;
    struct buffer *buffer = data;
    enqueue(buffer->owner, (struct event){.kind = RELEASE, .a = buffer->slot});
}
static const struct wl_buffer_listener buffer_listener = {.release = buffer_release};

int native_buffer(struct native *n, uint32_t slot, int fd, int bytes, int width, int height, int stride) {
    if (slot >= BUFFERS) return -1;
    struct buffer *buffer = &n->slots[slot];
    struct wl_shm_pool *pool = wl_shm_create_pool(n->shm, fd, bytes);
    if (!pool) return -1;
    struct wl_buffer *wl = wl_shm_pool_create_buffer(pool, 0, width, height, stride, WL_SHM_FORMAT_ARGB8888);
    wl_shm_pool_destroy(pool);
    if (!wl) return -1;
    if (buffer->wl) wl_buffer_destroy(buffer->wl);
    *buffer = (struct buffer){n, wl, slot};
    wl_buffer_add_listener(wl, &buffer_listener, buffer);
    return 0;
}

static void finish_feedback(struct feedback *f) {
    for (struct feedback **p = &f->owner->feedback; *p; p = &(*p)->next) {
        if (*p == f) { *p = f->next; break; }
    }
    wp_presentation_feedback_destroy(f->object);
    free(f);
}
static void sync_output(void *data, struct wp_presentation_feedback *feedback, struct wl_output *output) {
    (void)data; (void)feedback; (void)output;
}
static void presented(void *data, struct wp_presentation_feedback *feedback, uint32_t hi, uint32_t lo, uint32_t ns,
                      uint32_t refresh, uint32_t seq_hi, uint32_t seq_lo, uint32_t flags) {
    (void)feedback; (void)refresh; (void)seq_hi; (void)seq_lo;
    struct feedback *f = data;
    uint64_t time = (((uint64_t)hi << 32) | lo) * 1000000000 + ns;
    enqueue(f->owner, (struct event){.kind = PRESENTED, .a = f->serial, .b = flags, .ns = time});
    finish_feedback(f);
}
static void discarded(void *data, struct wp_presentation_feedback *feedback) {
    (void)feedback;
    struct feedback *f = data;
    enqueue(f->owner, (struct event){.kind = DISCARDED, .a = f->serial});
    finish_feedback(f);
}
static const struct wp_presentation_feedback_listener feedback_listener = {sync_output,presented,discarded};

void native_commit(struct native *n, uint32_t slot, int scale, int width, int height, uint32_t serial) {
    if (n->configure_pending) {
        zwlr_layer_surface_v1_ack_configure(n->layer, n->configure_serial);
        n->configure_pending = false;
    }
    int buffer_scale = n->viewport ? 1 : scale / 120;
    if (wl_surface_get_version(n->surface) >= WL_SURFACE_SET_BUFFER_SCALE_SINCE_VERSION)
        wl_surface_set_buffer_scale(n->surface, buffer_scale);
    if (n->viewport) wp_viewport_set_destination(n->viewport, width, height);
    wl_surface_attach(n->surface, n->slots[slot].wl, 0, 0);
    if (wl_surface_get_version(n->surface) >= WL_SURFACE_DAMAGE_BUFFER_SINCE_VERSION)
        wl_surface_damage_buffer(n->surface, 0, 0, (width * scale + 60) / 120, (height * scale + 60) / 120);
    else wl_surface_damage(n->surface, 0, 0, width, height);
    if (n->presentation) {
        struct feedback *f = malloc(sizeof(*f));
        if (f) {
            *f = (struct feedback){ n, wp_presentation_feedback(n->presentation, n->surface), n->feedback, serial };
            if (f->object) {
                n->feedback = f;
                wp_presentation_feedback_add_listener(f->object, &feedback_listener, f);
            } else free(f);
        }
    }
    wl_surface_commit(n->surface);
}

int native_dispatch(struct native *n, int wake, int timeout) {
    if (wl_display_prepare_read(n->display) < 0)
        return wl_display_dispatch_pending(n->display);
    struct pollfd fds[] = {{wl_display_get_fd(n->display), POLLIN, 0}, {wake, POLLIN, 0}};
    for (;;) {
        int flushed = wl_display_flush(n->display);
        if (flushed < 0 && errno != EAGAIN) {
            wl_display_cancel_read(n->display);
            return -1;
        }
        fds[0].events = POLLIN | (flushed < 0 ? POLLOUT : 0);
        int ready = poll(fds, 2, timeout);
        if (ready <= 0) {
            wl_display_cancel_read(n->display);
            return ready;
        }
        if (fds[0].revents & (POLLIN | POLLHUP | POLLERR)) {
            if (wl_display_read_events(n->display) < 0) return -1;
            return wl_display_dispatch_pending(n->display);
        }
        if (fds[0].revents & POLLNVAL) {
            wl_display_cancel_read(n->display);
            errno = EBADF;
            return -1;
        }
        if (fds[1].revents || timeout >= 0) {
            wl_display_cancel_read(n->display);
            return 0;
        }
    }
}

int native_cursor_step(const char *text, int bytes, int cursor, int direction) {
    if ((direction < 0 && cursor == 0) || (direction > 0 && cursor == bytes)) return cursor;
    long count = g_utf8_strlen(text, bytes);
    int position = (int)g_utf8_pointer_to_offset(text, text + cursor);
    PangoLogAttr attrs[count + 1];
    pango_get_log_attrs(text, bytes, -1, pango_language_get_default(), attrs, (int)count + 1);
    do { position += direction; } while (position > 0 && position < count && !attrs[position].is_cursor_position);
    return (int)(g_utf8_offset_to_pointer(text, position) - text);
}

void native_close(struct native *n) {
    /* Disconnect tears down the corresponding server resources. Destroy local
       proxies first to drop their event references before freeing user data. */
    while (n->feedback) finish_feedback(n->feedback);
    for (unsigned i = 0; i < BUFFERS; i++) if (n->slots[i].wl) wl_buffer_destroy(n->slots[i].wl);
    if (n->text_input) zwp_text_input_v3_destroy(n->text_input);
    if (n->fractional) wp_fractional_scale_v1_destroy(n->fractional);
    if (n->viewport) wp_viewport_destroy(n->viewport);
    if (n->fractional_manager) wp_fractional_scale_manager_v1_destroy(n->fractional_manager);
    if (n->viewporter) wp_viewporter_destroy(n->viewporter);
    if (n->layer) zwlr_layer_surface_v1_destroy(n->layer);
    if (n->surface) wl_surface_destroy(n->surface);
    if (n->keyboard) wl_keyboard_destroy(n->keyboard);
    if (n->seat) wl_seat_destroy(n->seat);
    if (n->shm) wl_shm_destroy(n->shm);
    if (n->compositor) wl_compositor_destroy(n->compositor);
    if (n->shell) wl_proxy_destroy((struct wl_proxy *)n->shell);
    if (n->text_manager) zwp_text_input_manager_v3_destroy(n->text_manager);
    if (n->presentation) wp_presentation_destroy(n->presentation);
    while (n->outputs) {
        struct output *o = n->outputs;
        n->outputs = o->next;
        wl_output_destroy(o->object);
        free(o);
    }
    wl_registry_destroy(n->registry);
    wl_display_disconnect(n->display);
    xkb_state_unref(n->keys);
    xkb_compose_state_unref(n->compose);
    xkb_context_unref(n->xkb);
    for (unsigned i = 0; i < n->count; i++) free(n->events[(n->read + i) % EVENTS].text);
    free(n->ime_commit);
    free(n->ime_preedit);
    free(n->surrounding);
    free(n);
}
