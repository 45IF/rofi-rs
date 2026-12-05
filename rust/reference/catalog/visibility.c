/*
 * Adapter for Rofi 2.1.1, source/modes/drun.c, read_desktop_file.
 * Rofi Copyright 2013-2023 Qball Cow, MIT/X11 (../drun/LICENSE.rofi).
 */
#include <glib.h>

static gboolean has(GKeyFile *file, const char *key) {
    return g_key_file_has_key(file, "Desktop Entry", key, NULL);
}

static gboolean flag(GKeyFile *file, const char *key) {
    return g_key_file_get_boolean(file, "Desktop Entry", key, NULL);
}

static gboolean matches(GKeyFile *file, const char *key, gchar **desktops) {
    gchar **names = g_key_file_get_string_list(file, "Desktop Entry", key, NULL, NULL);
    gboolean match = FALSE;
    if (names) {
        for (gchar **desktop = desktops; *desktop && !match; desktop++)
            match = g_strv_contains((const gchar *const *)names, *desktop);
    }
    g_strfreev(names);
    return match;
}

static int classify(GKeyFile *file, const char *desktop) {
    if (!has(file, "Name"))
        return 0;
    gchar *type = g_key_file_get_string(file, "Desktop Entry", "Type", NULL);
    int kind = 0;
    if (g_strcmp0(type, "Application") == 0)
        kind = 1;
    else if (g_strcmp0(type, "Service") == 0)
        kind = 2;
    else if (g_strcmp0(type, "Link") == 0)
        kind = 3;
    g_free(type);
    if (kind == 0)
        return 0;
    if (flag(file, "Hidden"))
        return -1;
    if (desktop) {
        gchar **desktops = g_strsplit(desktop, ":", -1);
        gboolean show = (!has(file, "OnlyShowIn") ||
                         matches(file, "OnlyShowIn", desktops)) &&
                        !matches(file, "NotShowIn", desktops);
        g_strfreev(desktops);
        if (!show)
            return -1;
    }
    if (flag(file, "NoDisplay"))
        return -1;
    if (!has(file, kind == 3 ? "URL" : "Exec"))
        return 0;
    if (has(file, "TryExec")) {
        gchar *value = g_key_file_get_string(file, "Desktop Entry", "TryExec", NULL);
        gchar *program = NULL;
        gboolean executable = value &&
            (g_path_is_absolute(value) ? g_file_test(value, G_FILE_TEST_IS_EXECUTABLE)
                                       : (program = g_find_program_in_path(value)) != NULL);
        g_free(program);
        g_free(value);
        if (!executable)
            return 0;
    }
    return kind;
}

int catalog_visibility(const char *contents, const char *desktop) {
    if (!contents)
        return 0;
    GKeyFile *file = g_key_file_new();
    int kind = g_key_file_load_from_data(file, contents, -1, 0, NULL)
        ? classify(file, desktop)
        : 0;
    g_key_file_unref(file);
    return kind;
}
