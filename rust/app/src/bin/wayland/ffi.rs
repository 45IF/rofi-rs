//! GTK's C ABI, isolated from the launcher's search and catalog code.

use std::ffi::{c_char, c_double, c_int, c_uint, c_ulong, c_void};

pub type Object = *mut c_void;

#[derive(Default)]
#[repr(C)]
pub struct Requisition {
    width: c_int,
    height: c_int,
}

pub const OVERLAY: c_int = 3;
pub const KEYBOARD_EXCLUSIVE: c_int = 1;
pub const HORIZONTAL: c_int = 0;
pub const VERTICAL: c_int = 1;
pub const IO_IN: c_uint = 1;
pub const PRIORITY_LOW: c_int = 300;
pub const PHASE_CAPTURE: c_int = 1;
pub const VERTICAL_DISCRETE: c_uint = 1 | (1 << 2);
pub const ELLIPSIZE_END: c_int = 3;
pub const STYLE_PRIORITY_APPLICATION: c_uint = 600;

#[link(name = "gtk4-layer-shell")]
// SAFETY: signatures match gtk4-layer-shell.h. This library precedes GTK in the linker inputs.
unsafe extern "C" {
    pub fn gtk_layer_is_supported() -> c_int;
    pub fn gtk_layer_init_for_window(window: Object);
    pub fn gtk_layer_set_namespace(window: Object, name: *const c_char);
    pub fn gtk_layer_set_layer(window: Object, layer: c_int);
    pub fn gtk_layer_set_exclusive_zone(window: Object, zone: c_int);
    pub fn gtk_layer_set_keyboard_mode(window: Object, mode: c_int);
    pub fn gtk_layer_set_respect_close(window: Object, respect: c_int);
}

#[link(name = "gtk-4")]
// SAFETY: declarations match the GTK4, GDK4 and Pango headers on Linux.
unsafe extern "C" {
    pub fn gdk_set_allowed_backends(backends: *const c_char);
    pub fn gtk_init_check() -> c_int;
    pub fn gtk_window_new() -> Object;
    pub fn gtk_window_set_child(window: Object, child: Object);
    pub fn gtk_window_set_focus(window: Object, focus: Object);
    pub fn gtk_window_set_decorated(window: Object, decorated: c_int);
    pub fn gtk_window_set_default_size(window: Object, width: c_int, height: c_int);
    pub fn gtk_window_set_resizable(window: Object, resizable: c_int);
    pub fn gtk_window_present(window: Object);
    pub fn gtk_window_destroy(window: Object);
    pub fn gtk_overlay_new() -> Object;
    pub fn gtk_overlay_set_child(overlay: Object, child: Object);
    pub fn gtk_overlay_add_overlay(overlay: Object, child: Object);
    pub fn gtk_overlay_set_measure_overlay(overlay: Object, child: Object, measure: c_int);
    pub fn gtk_overlay_set_clip_overlay(overlay: Object, child: Object, clip: c_int);
    pub fn gtk_box_new(orientation: c_int, spacing: c_int) -> Object;
    pub fn gtk_box_append(container: Object, child: Object);
    pub fn gtk_button_new() -> Object;
    pub fn gtk_button_set_child(button: Object, child: Object);
    pub fn gtk_entry_new() -> Object;
    pub fn gtk_entry_set_placeholder_text(entry: Object, text: *const c_char);
    pub fn gtk_editable_get_text(editable: Object) -> *const c_char;
    pub fn gtk_editable_set_text(editable: Object, text: *const c_char);
    pub fn gtk_label_new(text: *const c_char) -> Object;
    pub fn gtk_label_set_text(label: Object, text: *const c_char);
    pub fn gtk_label_set_xalign(label: Object, align: f32);
    pub fn gtk_label_set_single_line_mode(label: Object, single_line: c_int);
    pub fn gtk_label_set_ellipsize(label: Object, mode: c_int);
    pub fn gtk_label_set_max_width_chars(label: Object, width: c_int);
    pub fn gtk_image_new() -> Object;
    pub fn gtk_image_set_from_icon_name(image: Object, name: *const c_char);
    pub fn gtk_image_set_from_file(image: Object, path: *const c_char);
    pub fn gtk_image_get_paintable(image: Object) -> Object;
    pub fn gtk_image_set_from_paintable(image: Object, paintable: Object);
    pub fn gtk_image_set_pixel_size(image: Object, pixels: c_int);
    pub fn gtk_icon_theme_get_for_display(display: Object) -> Object;
    pub fn gtk_icon_theme_has_icon(theme: Object, name: *const c_char) -> c_int;
    pub fn gtk_widget_add_css_class(widget: Object, name: *const c_char);
    pub fn gtk_widget_remove_css_class(widget: Object, name: *const c_char);
    pub fn gtk_widget_add_controller(widget: Object, controller: Object);
    pub fn gtk_widget_get_display(widget: Object) -> Object;
    pub fn gtk_widget_get_frame_clock(widget: Object) -> Object;
    pub fn gtk_widget_get_visible(widget: Object) -> c_int;
    pub fn gtk_widget_set_visible(widget: Object, visible: c_int);
    pub fn gtk_widget_realize(widget: Object);
    pub fn gtk_widget_get_preferred_size(
        widget: Object,
        minimum: *mut Requisition,
        natural: *mut Requisition,
    );
    pub fn gtk_widget_set_size_request(widget: Object, width: c_int, height: c_int);
    pub fn gtk_widget_set_hexpand(widget: Object, expand: c_int);
    pub fn gtk_widget_set_vexpand(widget: Object, expand: c_int);
    pub fn gtk_widget_set_focusable(widget: Object, focusable: c_int);
    pub fn gtk_event_controller_key_new() -> Object;
    pub fn gtk_event_controller_scroll_new(flags: c_uint) -> Object;
    pub fn gtk_event_controller_set_propagation_phase(controller: Object, phase: c_int);
    pub fn gtk_css_provider_new() -> Object;
    pub fn gtk_css_provider_load_from_string(provider: Object, data: *const c_char);
    pub fn gtk_style_context_add_provider_for_display(
        display: Object,
        provider: Object,
        priority: c_uint,
    );
}

#[link(name = "gobject-2.0")]
// SAFETY: signal callbacks must match their concrete type and remain live while connected.
unsafe extern "C" {
    pub fn g_signal_connect_data(
        object: Object,
        signal: *const c_char,
        callback: unsafe extern "C" fn(),
        data: Object,
        destroy: Option<unsafe extern "C" fn(Object, Object)>,
        flags: c_uint,
    ) -> c_ulong;
    pub fn g_signal_handler_disconnect(object: Object, handler: c_ulong);
    pub fn g_object_ref(object: Object) -> Object;
    pub fn g_object_unref(object: Object);
}

#[link(name = "glib-2.0")]
// SAFETY: declarations match GLib's gmain.h.
unsafe extern "C" {
    pub fn g_main_loop_new(context: Object, running: c_int) -> Object;
    pub fn g_main_loop_run(main_loop: Object);
    pub fn g_main_loop_quit(main_loop: Object);
    pub fn g_main_loop_unref(main_loop: Object);
    pub fn g_unix_fd_add(
        fd: c_int,
        condition: c_uint,
        callback: extern "C" fn(c_int, c_uint, Object) -> c_int,
        data: Object,
    ) -> c_uint;
    pub fn g_timeout_add_full(
        priority: c_int,
        interval: c_uint,
        callback: extern "C" fn(Object) -> c_int,
        data: Object,
        destroy: Option<extern "C" fn(Object)>,
    ) -> c_uint;
    pub fn g_source_remove(source: c_uint) -> c_int;
}

pub type ActionSignal = extern "C" fn(Object, Object);
pub type CloseSignal = extern "C" fn(Object, Object) -> c_int;
pub type KeySignal = extern "C" fn(Object, c_uint, c_uint, c_uint, Object) -> c_int;
pub type ScrollSignal = extern "C" fn(Object, c_double, c_double, Object) -> c_int;
