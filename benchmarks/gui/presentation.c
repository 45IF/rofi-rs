/* Benchmark-only observation of the two launchers' own Wayland surfaces. */
#define _GNU_SOURCE
#include <dlfcn.h>
#include <errno.h>
#include <fcntl.h>
#include <inttypes.h>
#include <stdarg.h>
#include <stdbool.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <time.h>
#include <unistd.h>
#include <wayland-client.h>
#include "presentation-time-client.h"

struct mapping { int fd; size_t length; void *bytes; unsigned references; };
struct pool { struct wl_proxy *id; struct mapping *mapping; };
struct buffer {
    struct wl_proxy *id;
    struct mapping *mapping;
    int offset, width, height, stride;
    unsigned format;
};
struct frame { uint64_t serial; unsigned width, height, scale, marker; char output[64]; };
struct output_name { struct wl_output *proxy; char name[64]; };

static struct pool pools[64];
static struct buffer buffers[256];
static struct output_name outputs[32];
static struct wp_presentation *presentation;
static struct wl_surface *surface;
static struct wl_proxy *attached;
static bool awaiting_attach, observed;
static unsigned width, height, scale = 1, marker;
static int clock_id = -1;
static uint64_t serial;
static int out = -1;
static bool trace_phases;
static bool trace_counts;

uint64_t clock_ns(clockid_t id) {
    struct timespec time;
    if (clock_gettime(id, &time)) return 0;
    return (uint64_t)time.tv_sec * 1000000000 + time.tv_nsec;
}

static void emit(const char *format, ...) {
    if (out < 0) return;
    char line[256];
    va_list args;
    va_start(args, format);
    int size = vsnprintf(line, sizeof(line), format, args);
    va_end(args);
    if (size > 0 && (size_t)size < sizeof(line)) (void)write(out, line, (size_t)size);
}

static void stage(const char *name, uint64_t value) {
    if (trace_phases) emit("PHASE %s %" PRIu64 " %" PRIu64 " %" PRIu64 "\n", name, clock_ns(CLOCK_MONOTONIC), value,
                           clock_ns(CLOCK_PROCESS_CPUTIME_ID));
}

__attribute__((constructor)) static void init(void) {
    const char *fd = getenv("ROFI_GUI_BENCH_FD");
    if (!fd) return;
    out = atoi(fd);
    /* Keep it across the Rust frontend's exec into GTK. No writes by fixture children. */
    const char *role = getenv("ROFI_GUI_BENCH_ID");
    if (out < 3 || !role || fcntl(out, F_GETFD) < 0) out = -1;
    trace_phases = out >= 0 && getenv("ROFI_GUI_BENCH_TRACE") != NULL;
    trace_counts = out >= 0 && getenv("ROFI_GUI_BENCH_COUNTS") != NULL;
    stage("loader-constructor", 0);
}

static void presentation_clock(void *data, struct wp_presentation *p, uint32_t id) {
    (void)data; (void)p;
    clock_id = (int)id;
    emit("CLOCK %d\n", clock_id);
}

static const struct wp_presentation_listener clock_listener = {.clock_id = presentation_clock};

static void feedback_output(void *data, struct wp_presentation_feedback *f, struct wl_output *output) {
    (void)f;
    struct frame *frame = data;
    for (size_t i = 0; i < sizeof(outputs) / sizeof(*outputs); ++i) {
        if (outputs[i].proxy == output && outputs[i].name[0]) {
            memcpy(frame->output, outputs[i].name, sizeof(frame->output));
            break;
        }
    }
}

static void feedback_presented(void *data, struct wp_presentation_feedback *f,
                               uint32_t hi, uint32_t lo, uint32_t ns, uint32_t refresh,
                               uint32_t seq_hi, uint32_t seq_lo, uint32_t flags) {
    (void)seq_hi; (void)seq_lo;
    struct frame *frame = data;
    uint64_t timestamp = (((uint64_t)hi << 32) | lo) * 1000000000 + ns;
    emit("FRAME %" PRIu64 " %" PRIu64 " %u %u %u %u %u %u %" PRIu64 " %" PRIu64 " %s\n", frame->serial,
         timestamp, frame->marker, frame->width, frame->height, frame->scale, flags, refresh,
         clock_ns(CLOCK_PROCESS_CPUTIME_ID), clock_ns(CLOCK_MONOTONIC), frame->output[0] ? frame->output : "-");
    wp_presentation_feedback_destroy(f);
    free(frame);
}

static void feedback_discarded(void *data, struct wp_presentation_feedback *f) {
    struct frame *frame = data;
    emit("DISCARDED %" PRIu64 "\n", frame->serial);
    wp_presentation_feedback_destroy(f);
    free(frame);
}

static const struct wp_presentation_feedback_listener feedback_listener = {
    .sync_output = feedback_output, .presented = feedback_presented, .discarded = feedback_discarded,
};

static void release_mapping(struct mapping *mapping) {
    if (--mapping->references == 0) {
        munmap(mapping->bytes, mapping->length);
        close(mapping->fd);
        free(mapping);
    }
}

static void map_pool(struct wl_proxy *created, int fd, int length) {
    if (!created || length <= 0 || length > 128 * 1024 * 1024) return;
    for (size_t i = 0; i < sizeof(pools) / sizeof(*pools); ++i) {
        if (pools[i].id) continue;
        struct mapping *mapping = malloc(sizeof(*mapping));
        if (!mapping) return;
        int copy = fcntl(fd, F_DUPFD_CLOEXEC, 3);
        void *bytes = copy < 0 ? MAP_FAILED : mmap(NULL, (size_t)length, PROT_READ, MAP_SHARED, copy, 0);
        if (bytes == MAP_FAILED) {
            if (copy >= 0) close(copy);
            free(mapping);
            return;
        }
        *mapping = (struct mapping){ copy, (size_t)length, bytes, 1 };
        pools[i] = (struct pool){ created, mapping };
        return;
    }
}

static struct pool *find_pool(struct wl_proxy *id) {
    for (size_t i = 0; i < sizeof(pools) / sizeof(*pools); ++i)
        if (pools[i].id == id) return &pools[i];
    return NULL;
}

static struct buffer *find_buffer(struct wl_proxy *id) {
    if (!id) return NULL;
    for (size_t i = 0; i < sizeof(buffers) / sizeof(*buffers); ++i)
        if (buffers[i].id == id) return &buffers[i];
    return NULL;
}

static void add_buffer(struct wl_proxy *created, struct mapping *mapping, const union wl_argument *args) {
    if (!created) return;
    for (size_t i = 0; i < sizeof(buffers) / sizeof(*buffers); ++i) {
        if (buffers[i].id) continue;
        buffers[i] = (struct buffer){ created, mapping, args[1].i, args[2].i, args[3].i, args[4].i, args[5].u };
        mapping->references++;
        return;
    }
}

static void resize_pool(struct mapping *mapping, int length) {
    if (length <= 0 || length > 128 * 1024 * 1024) return;
    void *bytes = mmap(NULL, (size_t)length, PROT_READ, MAP_SHARED, mapping->fd, 0);
    if (bytes == MAP_FAILED) return;
    munmap(mapping->bytes, mapping->length);
    mapping->bytes = bytes;
    mapping->length = (size_t)length;
}

static unsigned inspect(const struct buffer *buf) {
    if (!buf) return 0;
    bool reverse = buf->format == WL_SHM_FORMAT_XBGR8888 || buf->format == WL_SHM_FORMAT_ABGR8888;
    bool opaque = buf->format == WL_SHM_FORMAT_XRGB8888 || buf->format == WL_SHM_FORMAT_XBGR8888;
    if ((!reverse && !opaque && buf->format != WL_SHM_FORMAT_ARGB8888)
        || buf->offset < 0 || buf->width <= 0 || buf->width > 4096 || buf->height <= 0
        || buf->height > 4096 || buf->stride < 4 * buf->width
        || (size_t)buf->offset + (size_t)buf->stride * (size_t)buf->height > buf->mapping->length)
        return 0;
    const unsigned char *start = (const unsigned char *)buf->mapping->bytes + buf->offset;
    unsigned normal = 0, selected = 0, visible = 0;
    unsigned normal_bands = 0, selected_bands = 0;
    int last_normal = -100, last_selected = -100;
    /* Sample every third pixel in each direction and require marker coverage. */
    for (int y = 0; y < buf->height; y += 3) {
        unsigned row_normal = 0, row_selected = 0;
        const unsigned char *row = start + (size_t)y * (size_t)buf->stride;
        for (int x = 0; x < buf->width; x += 3) {
            const unsigned char *p = row + 4 * x;
            if (!opaque && p[3] < 64) continue;
            visible++;
            unsigned red = p[reverse ? 0 : 2], blue = p[reverse ? 2 : 0];
            if (red <= 9 && p[1] >= 240 && blue >= 145 && blue <= 163) row_normal++;
            if (red >= 242 && p[1] <= 9 && blue >= 164 && blue <= 182) row_selected++;
        }
        normal += row_normal;
        selected += row_selected;
        if (trace_counts && row_normal >= 3) { normal_bands += y - last_normal > 6; last_normal = y; }
        if (trace_counts && row_selected >= 3) { selected_bands += y - last_selected > 6; last_selected = y; }
    }
    if (trace_counts) emit("COUNTS %" PRIu64 " %u %u\n", serial + 1, normal_bands, selected_bands);
    /* Drop this read-only mapping's resident pages after inspection. VmHWM can
       still include the briefly resident pages, which the report discloses. */
    (void)madvise(buf->mapping->bytes, buf->mapping->length, MADV_DONTNEED);
    return 8U | (visible >= 16) | ((normal >= 10) << 1) | ((selected >= 10) << 2);
}

static void commit_feedback(struct wl_proxy *proxy) {
    /* GTK4 normally attaches a new wl_buffer before each draw. Re-read a retained
       buffer only when an attach occurred, since the compositor can own it otherwise. */
    if (!observed || !awaiting_attach) return;
    awaiting_attach = false;
    if (!presentation) { emit("MISSED\n"); return; }
    struct buffer *buf = find_buffer(attached);
    stage("probe-pixels-start", serial + 1);
    marker = inspect(buf);
    stage("probe-pixels-end", serial + 1);
    width = buf ? (unsigned)buf->width : 0;
    height = buf ? (unsigned)buf->height : 0;
    struct frame *frame = malloc(sizeof(*frame));
    if (!frame) { emit("MISSED\n"); return; }
    *frame = (struct frame){ .serial = ++serial, .width = width, .height = height, .scale = scale, .marker = marker };
    struct wp_presentation *wrapper = wl_proxy_create_wrapper(presentation);
    if (!wrapper) { emit("MISSED\n"); free(frame); return; }
    wl_proxy_set_queue((struct wl_proxy *)wrapper, wl_proxy_get_queue(proxy));
    struct wp_presentation_feedback *feedback = wp_presentation_feedback(wrapper, surface);
    wl_proxy_wrapper_destroy(wrapper);
    if (!feedback) { emit("MISSED\n"); free(frame); return; }
    wp_presentation_feedback_add_listener(feedback, &feedback_listener, frame);
    stage("buffer-submit", frame->serial);
}

static const char *proxy_class(struct wl_proxy *proxy) {
    const struct wl_interface *iface = wl_proxy_get_interface(proxy);
    return iface ? iface->name : "";
}

struct wl_proxy *wl_proxy_marshal_array_flags(struct wl_proxy *proxy, uint32_t opcode,
                                              const struct wl_interface *interface, uint32_t version,
                                              uint32_t flags, union wl_argument *args) {
    static struct wl_proxy *(*next)(struct wl_proxy *, uint32_t, const struct wl_interface *,
                                    uint32_t, uint32_t, union wl_argument *);
    if (!next) next = dlsym(RTLD_NEXT, "wl_proxy_marshal_array_flags");
    if (!next) abort();
    if (out < 0) return next(proxy, opcode, interface, version, flags, args);
    const char *cls = proxy_class(proxy);
    if (!strcmp(cls, "zwlr_layer_shell_v1") && opcode == 0) {
        surface = (struct wl_surface *)args[1].o;
        observed = true;
        attached = NULL;
        scale = 1;
        emit("SURFACE %u\n", wl_proxy_get_id((struct wl_proxy *)surface));
        stage("layer-role-created", wl_proxy_get_id((struct wl_proxy *)surface));
    } else if (!strcmp(cls, "zwlr_layer_surface_v1") && !strcmp(wl_proxy_get_interface(proxy)->methods[opcode].name, "ack_configure")) {
        stage("layer-configure-ack", args[0].u);
    } else if (proxy == (struct wl_proxy *)surface && !strcmp(cls, "wl_surface")) {
        if (opcode == WL_SURFACE_ATTACH) {
            attached = (struct wl_proxy *)args[0].o;
            awaiting_attach = attached != NULL;
            stage("buffer-attach", attached ? serial + 1 : 0);
        } else if (opcode == WL_SURFACE_FRAME) {
            struct wl_proxy *callback = next(proxy, opcode, interface, version, flags, args);
            if (callback) stage("frame-callback-request", wl_proxy_get_id(callback));
            return callback;
        } else if (opcode == WL_SURFACE_SET_BUFFER_SCALE && args[0].i > 0) {
            scale = (unsigned)args[0].i;
        } else if (opcode == WL_SURFACE_COMMIT) {
            commit_feedback(proxy);
        } else if (opcode == WL_SURFACE_DESTROY) {
            surface = NULL;
        }
    } else if (!strcmp(cls, "wl_buffer") && opcode == WL_BUFFER_DESTROY) {
        struct buffer *buf = find_buffer(proxy);
        if (buf) {
            release_mapping(buf->mapping);
            *buf = (struct buffer){0};
        }
    } else if (!strcmp(cls, "wl_shm_pool")) {
        struct pool *pool = find_pool(proxy);
        if (pool) {
            if (opcode == WL_SHM_POOL_CREATE_BUFFER) {
                struct wl_proxy *created = next(proxy, opcode, interface, version, flags, args);
                add_buffer(created, pool->mapping, args);
                return created;
            }
            if (opcode == WL_SHM_POOL_RESIZE) resize_pool(pool->mapping, args[0].i);
            if (opcode == WL_SHM_POOL_DESTROY) {
                release_mapping(pool->mapping);
                *pool = (struct pool){0};
            }
        }
    } else if (!strcmp(cls, "wl_shm") && opcode == WL_SHM_CREATE_POOL) {
        struct wl_proxy *created = next(proxy, opcode, interface, version, flags, args);
        map_pool(created, args[1].h, args[2].i);
        return created;
    }
    return next(proxy, opcode, interface, version, flags, args);
}

struct wl_proxy *wl_proxy_marshal_flags(struct wl_proxy *proxy, uint32_t opcode,
                                        const struct wl_interface *interface, uint32_t version,
                                        uint32_t flags, ...) {
    /* Public interface metadata in libwayland-client 1.26. Forward through the
       array API so GTK4 layer-shell's own interposer still processes requests. */
    const struct wl_interface *source = wl_proxy_get_interface(proxy);
    const char *sig = source->methods[opcode].signature;
    union wl_argument args[20] = {0};
    unsigned count = 0;
    va_list values;
    va_start(values, flags);
    for (; *sig; ++sig) {
        if ((*sig >= '0' && *sig <= '9') || *sig == '?') continue;
        if (count == 20) abort();
        union wl_argument *value = &args[count++];
        switch (*sig) {
            case 'i': value->i = va_arg(values, int32_t); break;
            case 'u': value->u = va_arg(values, uint32_t); break;
            case 'f': value->f = va_arg(values, wl_fixed_t); break;
            case 's': value->s = va_arg(values, const char *); break;
            case 'o': case 'n': value->o = va_arg(values, struct wl_object *); break;
            case 'a': value->a = va_arg(values, struct wl_array *); break;
            case 'h': value->h = va_arg(values, int32_t); break;
            default: abort();
        }
    }
    va_end(values);
    return wl_proxy_marshal_array_flags(proxy, opcode, interface, version, flags, args);
}

/* Wrap the existing listener without replacing the application's user data. */
struct listener_entry { void *proxy; const void *original; };
static struct listener_entry listener_entries[32];

static const void *original_listener(void *proxy) {
    for (size_t i = 0; i < sizeof(listener_entries) / sizeof(*listener_entries); ++i)
        if (listener_entries[i].proxy == proxy) return listener_entries[i].original;
    return NULL;
}

static void output_geometry(void *data, struct wl_output *output, int32_t x, int32_t y, int32_t w, int32_t h,
                            int32_t subpixel, const char *make, const char *model, int32_t transform) {
    (void)data; (void)output; (void)x; (void)y; (void)w; (void)h; (void)subpixel;
    (void)make; (void)model; (void)transform;
}
static void output_mode(void *data, struct wl_output *output, uint32_t flags, int32_t w, int32_t h, int32_t refresh) {
    (void)data; (void)output; (void)flags; (void)w; (void)h; (void)refresh;
}
static void output_done(void *data, struct wl_output *output) { (void)data; (void)output; }
static void output_scale(void *data, struct wl_output *output, int32_t scale) { (void)data; (void)output; (void)scale; }
static void output_name(void *data, struct wl_output *output, const char *name) {
    (void)output;
    struct output_name *entry = data;
    if (strspn(name, "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_.") == strlen(name))
        snprintf(entry->name, sizeof(entry->name), "%s", name);
}
static void output_description(void *data, struct wl_output *output, const char *text) {
    (void)data; (void)output; (void)text;
}
static const struct wl_output_listener output_listener = {
    .geometry = output_geometry, .mode = output_mode, .done = output_done, .scale = output_scale,
    .name = output_name, .description = output_description,
};

static void registry_global(void *data, struct wl_registry *registry, uint32_t name, const char *iface, uint32_t version) {
    if (!presentation && !strcmp(iface, "wp_presentation")) {
        presentation = wl_registry_bind(registry, name, &wp_presentation_interface, 1);
        wp_presentation_add_listener(presentation, &clock_listener, NULL);
    } else if (version >= 4 && !strcmp(iface, "wl_output")) {
        for (size_t i = 0; i < sizeof(outputs) / sizeof(*outputs); ++i) {
            if (outputs[i].proxy) continue;
            outputs[i].proxy = wl_registry_bind(registry, name, &wl_output_interface, 4);
            wl_output_add_listener(outputs[i].proxy, &output_listener, &outputs[i]);
            break;
        }
    }
    const struct wl_registry_listener *original = original_listener(registry);
    original->global(data, registry, name, iface, version);
}

static void registry_remove(void *data, struct wl_registry *registry, uint32_t name) {
    const struct wl_registry_listener *original = original_listener(registry);
    if (original->global_remove) original->global_remove(data, registry, name);
}

static const struct wl_registry_listener registry_listener = {.global = registry_global, .global_remove = registry_remove};

#define FORWARD(event, args) do { \
    const struct wl_keyboard_listener *listener = original_listener(keyboard); \
    if (listener->event) listener->event args; \
} while (0)

static void keymap(void *data, struct wl_keyboard *keyboard, uint32_t format, int fd, uint32_t size) {
    FORWARD(keymap, (data, keyboard, format, fd, size));
}
static void enter(void *data, struct wl_keyboard *keyboard, uint32_t serial_id, struct wl_surface *target, struct wl_array *keys) {
    bool focused = surface && target == surface;
    emit("FOCUS %d %" PRIu64 " %u\n", focused, clock_ns(CLOCK_MONOTONIC), serial_id);
    if (focused && keys) {
        uint32_t *code;
        wl_array_for_each(code, keys) emit("HELD %u %u\n", *code, serial_id);
    }
    FORWARD(enter, (data, keyboard, serial_id, target, keys));
}
static void leave(void *data, struct wl_keyboard *keyboard, uint32_t serial_id, struct wl_surface *target) {
    if (target == surface) emit("FOCUS 0 %" PRIu64 " %u\n", clock_ns(CLOCK_MONOTONIC), serial_id);
    FORWARD(leave, (data, keyboard, serial_id, target));
}
static void key(void *data, struct wl_keyboard *keyboard, uint32_t serial_id, uint32_t time, uint32_t code, uint32_t state) {
    emit("KEY %u %u %u %u %" PRIu64 "\n", code, state, time, serial_id, clock_ns(CLOCK_MONOTONIC));
    FORWARD(key, (data, keyboard, serial_id, time, code, state));
}
static void mods(void *data, struct wl_keyboard *keyboard, uint32_t serial_id, uint32_t depressed, uint32_t latched, uint32_t locked, uint32_t group) {
    FORWARD(modifiers, (data, keyboard, serial_id, depressed, latched, locked, group));
}
static void repeat(void *data, struct wl_keyboard *keyboard, int32_t rate, int32_t delay) {
    FORWARD(repeat_info, (data, keyboard, rate, delay));
}

static void callback_done(void *data, struct wl_callback *callback, uint32_t timestamp) {
    const struct wl_callback_listener *original = original_listener(callback);
    stage("wayland-callback-done", wl_proxy_get_id((struct wl_proxy *)callback));
    for (size_t i = 0; i < sizeof(listener_entries) / sizeof(*listener_entries); ++i) {
        if (listener_entries[i].proxy == callback) { listener_entries[i] = (struct listener_entry){0}; break; }
    }
    original->done(data, callback, timestamp);
}
static const struct wl_callback_listener callback_listener = {.done = callback_done};

static const struct wl_keyboard_listener keyboard_listener = {
    .keymap = keymap, .enter = enter, .leave = leave, .key = key, .modifiers = mods, .repeat_info = repeat,
};

int wl_proxy_add_listener(struct wl_proxy *proxy, void (**implementation)(void), void *data) {
    static int (*next)(struct wl_proxy *, void (**)(void), void *);
    if (!next) next = dlsym(RTLD_NEXT, "wl_proxy_add_listener");
    if (!next) abort();
    if (out >= 0) {
        const char *cls = proxy_class(proxy);
        const void *wrapper = !strcmp(cls, "wl_registry") ? (const void *)&registry_listener
                            : !strcmp(cls, "wl_keyboard") ? (const void *)&keyboard_listener
                            : trace_phases && !strcmp(cls, "wl_callback") ? (const void *)&callback_listener : NULL;
        if (wrapper) {
            for (size_t i = 0; i < sizeof(listener_entries) / sizeof(*listener_entries); ++i) {
                if (listener_entries[i].proxy && listener_entries[i].proxy != proxy) continue;
                listener_entries[i] = (struct listener_entry){proxy, implementation};
                return next(proxy, (void (**)(void))wrapper, data);
            }
        }
    }
    return next(proxy, implementation, data);
}

void *pango_font_map_load_font(void *map, void *context, const void *description) {
    void *(*next)(void *, void *, const void *) = dlsym(RTLD_NEXT, "pango_font_map_load_font");
    if (!next) return NULL;
    stage("pango-font-load-start", 0);
    void *font = next(map, context, description);
    stage("pango-font-load-end", 0);
    return font;
}

struct wl_display *wl_display_connect(const char *name) {
    struct wl_display *(*next)(const char *) = dlsym(RTLD_NEXT, "wl_display_connect");
    if (!next) return NULL;
    stage("wayland-connect-start", 0);
    struct wl_display *display = next(name);
    stage("wayland-connect-end", 0);
    return display;
}
