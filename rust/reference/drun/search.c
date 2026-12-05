/*
 * Headless adapter for Rofi 2.1.1's drun filter in the active Hyprland profile.
 * Upstream details: source/helper.c (prefix_regex, levenshtein),
 * source/modes/drun.c (drun_token_match) and source/view.c (filter_elements).
 * Rofi Copyright 2013-2023 Qball Cow, distributed under the MIT/X11 license.
 */
#include <glib.h>
#include <limits.h>
#include <string.h>

typedef struct {
    GRegex *regex;
    gboolean negate;
} Token;

static void free_token(gpointer data) {
    Token *token = data;
    g_regex_unref(token->regex);
    g_free(token);
}

static GPtrArray *prepare(const char *query) {
    GPtrArray *tokens = g_ptr_array_new_with_free_func(free_token);
    gchar **words = g_strsplit(query, " ", -1);
    for (gchar **word = words; *word; word++) {
        if (!**word)
            continue;
        Token *token = g_new(Token, 1);
        token->negate = **word == '-';
        gchar *escaped = g_regex_escape_string(*word + token->negate, -1);
        gchar *pattern = g_strconcat("\\b", escaped, NULL);
        token->regex = g_regex_new(pattern, G_REGEX_OPTIMIZE | G_REGEX_CASELESS, 0, NULL);
        g_ptr_array_add(tokens, token);
        g_free(pattern);
        g_free(escaped);
    }
    g_strfreev(words);
    return tokens;
}

static int distance(const char *query, const char *name) {
    glong width = g_utf8_strlen(query, -1);
    int column[width + 1];
    for (glong i = 0; i <= width; i++)
        column[i] = i;
    int row = 0;
    for (; *name; name = g_utf8_next_char(name)) {
        int diagonal = row++;
        column[0] = row;
        gunichar right = g_unichar_tolower(g_utf8_get_char(name));
        const char *left = query;
        for (glong i = 1; i <= width; i++, left = g_utf8_next_char(left)) {
            int old = column[i];
            int substitution = diagonal + (g_unichar_tolower(g_utf8_get_char(left)) != right);
            column[i] = MIN(MIN(old, column[i - 1]) + 1, substitution);
            diagonal = old;
        }
    }
    return column[width];
}

static int score(const GPtrArray *tokens, const char *query, const char *name,
                 gchar *const *fields) {
    for (guint i = 0; i < tokens->len; i++) {
        const Token *token = g_ptr_array_index(tokens, i);
        gboolean matches = g_regex_match(token->regex, name, 0, NULL);
        for (gchar *const *field = fields; !matches && *field; field++)
            matches = g_regex_match(token->regex, *field, 0, NULL);
        if (matches == token->negate)
            return -1;
    }
    return *query ? distance(query, name) : 0;
}

/* Fields after Name are serialized with ASCII Unit Separator. */
int drun_score(const char *query, const char *name, const char *fields) {
    if (!query || !name || !fields || !g_utf8_validate(query, -1, NULL) ||
        !g_utf8_validate(name, -1, NULL) || !g_utf8_validate(fields, -1, NULL))
        return -2;
    GPtrArray *tokens = prepare(query);
    gchar **parts = g_strsplit(fields, "\037", -1);
    int result = score(tokens, query, name, parts);
    g_strfreev(parts);
    g_ptr_array_unref(tokens);
    return result;
}
