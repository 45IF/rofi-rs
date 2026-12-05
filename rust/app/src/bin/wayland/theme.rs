use std::{env, fs, path::PathBuf};

const COLORS: [(&str, &str, &str); 6] = [
    ("bg", "rofi_rs_bg", "#0d0e0fe8"),
    ("border-color", "rofi_rs_border", "#b9c9cf"),
    ("bg-hover", "rofi_rs_hover", "#292a2a"),
    ("fg", "rofi_rs_fg", "#e3e2e2"),
    ("fg-muted", "rofi_rs_muted", "#919091"),
    ("accent-soft", "rofi_rs_selected", "#bfc8cb33"),
];

pub fn stylesheet() -> String {
    let root = env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")));
    let theme = root.and_then(|path| fs::read_to_string(path.join("rofi/colors.rasi")).ok());
    let mut css = with_palette(theme.as_deref().unwrap_or_default());
    if let Some(font) = rofi_rs::profile::benchmark_font() {
        css.push_str(&format!(".rofi_rs-panel {{ font-family: \"{font}\"; }}\n"));
    }
    css
}

fn with_palette(theme: &str) -> String {
    let mut css = String::new();
    for (key, name, fallback) in COLORS {
        let color = theme
            .lines()
            .find_map(|line| {
                let (property, value) = line.trim().split_once(':')?;
                if property.trim() != key {
                    return None;
                }
                let (value, _) = value.split_once(';')?;
                let hex = value.trim().strip_prefix('#')?;
                (matches!(hex.len(), 6 | 8) && hex.bytes().all(|byte| byte.is_ascii_hexdigit()))
                    .then_some(value.trim())
            })
            .unwrap_or(fallback);
        css.push_str(&format!("@define-color {name} {color};\n"));
    }
    css.push_str(include_str!("panel.css"));
    css
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_rofi_hex_colors_and_rejects_other_css() {
        let css = with_palette("bg: #0d0e0f70;\nfg: rgb(100, 0, 0);\naccent-soft: #12G456;");
        assert!(css.contains("@define-color rofi_rs_bg #0d0e0f70;"));
        assert!(css.contains("@define-color rofi_rs_fg #e3e2e2;"));
        assert!(css.contains("@define-color rofi_rs_selected #bfc8cb33;"));
        assert!(!css.contains("rgb(100"));
    }
}
