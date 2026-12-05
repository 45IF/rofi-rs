use crate::icons::{Icon, Icons};
use rofi_rs::{Catalog, file_search::FileMatch, results::Results};
use std::{
    ffi::{CString, c_char, c_void},
    io,
    ptr::NonNull,
};

type Object = *mut c_void;
const SCALE: i32 = 1024;
const TEXT: u32 = 0xe3e2e2ff;
const BORDER: u32 = 0xb9c9cfff;
const CORNERS: [[f64; 3]; 4] = [
    [1.0, 0.0, -0.5],
    [1.0, 1.0, 0.0],
    [0.0, 1.0, 0.5],
    [0.0, 0.0, 1.0],
];

#[repr(C)]
#[derive(Default)]
struct Rectangle {
    x: i32,
    y: i32,
    width: i32,
    height: i32,
}

unsafe extern "C" {
    fn cairo_image_surface_create_for_data(
        data: *mut u8,
        format: i32,
        width: i32,
        height: i32,
        stride: i32,
    ) -> Object;
    fn cairo_surface_status(surface: Object) -> i32;
    fn cairo_surface_flush(surface: Object);
    fn cairo_surface_destroy(surface: Object);
    fn cairo_create(surface: Object) -> Object;
    fn cairo_status(cr: Object) -> i32;
    fn cairo_destroy(cr: Object);
    fn cairo_translate(cr: Object, x: f64, y: f64);
    fn cairo_scale(cr: Object, sx: f64, sy: f64);
    fn cairo_set_operator(cr: Object, op: i32);
    fn cairo_set_source_rgba(cr: Object, r: f64, g: f64, b: f64, a: f64);
    fn cairo_set_source_surface(cr: Object, surface: Object, x: f64, y: f64);
    fn cairo_paint(cr: Object);
    fn cairo_new_sub_path(cr: Object);
    fn cairo_arc(cr: Object, x: f64, y: f64, radius: f64, a: f64, b: f64);
    fn cairo_close_path(cr: Object);
    fn cairo_fill(cr: Object);
    fn cairo_fill_preserve(cr: Object);
    fn cairo_stroke(cr: Object);
    fn cairo_set_line_width(cr: Object, width: f64);
    fn cairo_move_to(cr: Object, x: f64, y: f64);
    fn cairo_line_to(cr: Object, x: f64, y: f64);
    fn cairo_save(cr: Object);
    fn cairo_restore(cr: Object);
    fn pango_cairo_create_layout(cr: Object) -> Object;
    fn pango_cairo_show_layout(cr: Object, layout: Object);
    fn pango_font_description_from_string(text: *const c_char) -> Object;
    fn pango_font_description_free(font: Object);
    fn pango_layout_set_font_description(layout: Object, font: Object);
    fn pango_layout_set_width(layout: Object, width: i32);
    fn pango_layout_set_ellipsize(layout: Object, mode: i32);
    fn pango_layout_set_single_paragraph_mode(layout: Object, single: i32);
    fn pango_layout_set_text(layout: Object, text: *const c_char, length: i32);
    fn pango_layout_get_pixel_size(layout: Object, width: *mut i32, height: *mut i32);
    fn pango_layout_get_cursor_pos(
        layout: Object,
        index: i32,
        strong: *mut Rectangle,
        weak: *mut Rectangle,
    );
    fn g_object_unref(object: Object);
}

struct Row<'a> {
    name: &'a str,
    icon: Option<&'a str>,
    detail: Option<&'a str>,
}

struct Owned(NonNull<c_void>, unsafe extern "C" fn(Object));
impl Owned {
    fn new(pointer: Object, free: unsafe extern "C" fn(Object)) -> io::Result<Self> {
        NonNull::new(pointer)
            .map(|p| Self(p, free))
            .ok_or_else(|| io::Error::other("renderer allocation failed"))
    }
    fn ptr(&self) -> Object {
        self.0.as_ptr()
    }
}
impl Drop for Owned {
    fn drop(&mut self) {
        // SAFETY: the stored destructor corresponds to this unique owned C reference.
        unsafe { (self.1)(self.ptr()) };
    }
}

pub struct Painter {
    font: Owned,
    icons: Icons,
}

pub struct View<'a> {
    pub text: &'a str,
    pub cursor: Option<usize>,
    pub rows: Rows<'a>,
    pub hint: &'a str,
    pub prompt: Option<&'a str>,
    pub results: &'a Results,
    pub status: Option<&'a str>,
}

pub enum Rows<'a> {
    Applications(&'a Catalog),
    Files(&'a [FileMatch]),
    Menu(&'a [String]),
}

pub fn physical_size(logical: i32, scale: i32) -> i32 {
    (logical * scale + 60) / 120
}

impl Painter {
    pub fn new() -> io::Result<Self> {
        let family = rofi_rs::profile::benchmark_font();
        let desc = family.and_then(|font| CString::new(format!("{font} 12")).ok());
        let desc = desc.as_deref().unwrap_or(c"Iosevka 12");
        // SAFETY: the description is copied from a NUL-terminated string.
        let font = Owned::new(
            unsafe { pango_font_description_from_string(desc.as_ptr()) },
            pango_font_description_free,
        )?;
        Ok(Self {
            font,
            icons: Icons::default(),
        })
    }

    pub fn paint(
        &mut self,
        pixels: &mut [u8],
        width: i32,
        height: i32,
        scale: i32,
        view: View<'_>,
    ) -> io::Result<()> {
        let icon_size = ((26 * scale + 119) / 120).max(1);
        self.icons.set_size(icon_size);
        let physical_width = physical_size(width, scale);
        let physical_height = physical_size(height, scale);
        assert_eq!(
            pixels.len(),
            (physical_width * physical_height * 4) as usize
        );
        // SAFETY: pixels stays alive and exclusively writable until all objects
        // that reference it have been destroyed in reverse order at scope exit.
        unsafe {
            let surface = Owned::new(
                cairo_image_surface_create_for_data(
                    pixels.as_mut_ptr(),
                    0,
                    physical_width,
                    physical_height,
                    physical_width * 4,
                ),
                cairo_surface_destroy,
            )?;
            let context = Owned::new(cairo_create(surface.ptr()), cairo_destroy)?;
            let cr = context.ptr();
            if cairo_surface_status(surface.ptr()) != 0 || cairo_status(cr) != 0 {
                return Err(io::Error::other("could not create Cairo image"));
            }
            cairo_set_operator(cr, 0); // CLEAR, including the rounded corners.
            cairo_paint(cr);
            cairo_set_operator(cr, 2); // OVER
            cairo_scale(
                cr,
                f64::from(physical_width) / f64::from(width),
                f64::from(physical_height) / f64::from(height),
            );
            let w = f64::from(width);
            let h = f64::from(height);
            round_box(cr, [0.5, 0.5, w - 1.0, h - 1.0], 10.0, 0x0d0e0fe8, BORDER);
            round_box(cr, [11.5, 11.5, w - 23.0, 41.0], 8.0, 0x0d0e0fb0, BORDER);
            rofi_rs::profile::event("native-layout-start");
            let layout = Owned::new(pango_cairo_create_layout(cr), g_object_unref)?;
            let layout = layout.ptr();
            pango_layout_set_font_description(layout, self.font.ptr());
            pango_layout_set_ellipsize(layout, 3); // END
            pango_layout_set_single_paragraph_mode(layout, 1);
            let input = if view.text.is_empty() {
                view.hint
            } else {
                view.text
            };
            let mut input_x = 24;
            if let Some(prompt) = view.prompt.filter(|prompt| !prompt.is_empty()) {
                draw_text(cr, layout, prompt, 24.0, 32.0, width / 3, 0x919091ff);
                let mut prompt_width = 0;
                pango_layout_get_pixel_size(layout, &raw mut prompt_width, std::ptr::null_mut());
                input_x += prompt_width + 12;
            }
            draw_text(
                cr,
                layout,
                input,
                f64::from(input_x),
                32.0,
                width - input_x - 25,
                if view.text.is_empty() {
                    0x919091ff
                } else {
                    TEXT
                },
            );
            if let Some(cursor) = view.cursor {
                let mut rect = Rectangle::default();
                if !view.text.is_empty() {
                    pango_layout_get_cursor_pos(
                        layout,
                        cursor as i32,
                        &raw mut rect,
                        std::ptr::null_mut(),
                    );
                }
                let x = f64::from(input_x) + f64::from(rect.x) / f64::from(SCALE);
                color(cr, TEXT);
                cairo_move_to(cr, x, 22.0);
                cairo_line_to(cr, x, 42.0);
                cairo_set_line_width(cr, 1.0);
                cairo_stroke(cr);
            }
            rofi_rs::profile::event("native-header-ready");
            for slot in 0..view.results.page_rows() {
                let Some((row, selected)) = view.results.visible(slot) else {
                    break;
                };
                let y = 59.0 + slot as f64 * 42.0;
                if y + 36.0 > h {
                    break;
                }
                if selected {
                    round_box(cr, [11.5, y, w - 23.0, 36.0], 8.0, 0xbfc8cb33, BORDER);
                }
                match view.rows {
                    Rows::Applications(catalog) => {
                        let app = &catalog.apps()[row];
                        self.row(
                            cr,
                            layout,
                            Row {
                                name: &app.name,
                                icon: app.icon.as_deref(),
                                detail: None,
                            },
                            y,
                            width,
                        )?;
                    }
                    Rows::Files(files) => {
                        let file = &files[row];
                        let name = file
                            .path
                            .file_name()
                            .unwrap_or(file.path.as_os_str())
                            .to_string_lossy();
                        let parent = file.path.parent().map(|path| path.to_string_lossy());
                        self.row(
                            cr,
                            layout,
                            Row {
                                name: &name,
                                icon: Some(file.icon),
                                detail: parent.as_deref(),
                            },
                            y,
                            width,
                        )?;
                    }
                    Rows::Menu(rows) => {
                        draw_text(cr, layout, &rows[row], 24.0, y + 18.0, width - 48, TEXT)
                    }
                }
            }
            if let Some(message) = view.status {
                draw_text(
                    cr,
                    layout,
                    message,
                    24.0,
                    (h - 17.0).max(73.0),
                    width - 49,
                    0x919091ff,
                );
            }
            cairo_surface_flush(surface.ptr());
            if cairo_status(cr) != 0 || cairo_surface_status(surface.ptr()) != 0 {
                return Err(io::Error::other("Cairo failed to draw a frame"));
            }
        }
        Ok(())
    }

    fn row(
        &mut self,
        cr: Object,
        layout: Object,
        row: Row<'_>,
        y: f64,
        width: i32,
    ) -> io::Result<()> {
        let icon = row.icon.and_then(|name| self.icons.get(name));
        // SAFETY: the Cairo and Pango references are live in paint().
        unsafe {
            if let Some(icon) = icon {
                draw_icon(cr, icon, 23.0, y + 5.0)?;
            } else {
                round_box(cr, [26.0, y + 8.0, 20.0, 20.0], 4.0, 0x30363bff, 0x919091ff);
            }
            if let Some(detail) = row.detail {
                draw_text(cr, layout, row.name, 61.0, y + 10.0, width - 84, TEXT);
                draw_text(cr, layout, detail, 61.0, y + 26.0, width - 84, 0x919091ff);
            } else {
                draw_text(cr, layout, row.name, 61.0, y + 18.0, width - 84, TEXT);
            }
        }
        Ok(())
    }
}

unsafe fn color(cr: Object, rgba: u32) {
    let [r, g, b, a] = rgba.to_be_bytes().map(|n| f64::from(n) / 255.0);
    unsafe { cairo_set_source_rgba(cr, r, g, b, a) };
}

unsafe fn round_box(cr: Object, [x, y, w, h]: [f64; 4], radius: f64, fill: u32, stroke: u32) {
    use std::f64::consts::PI;
    unsafe {
        cairo_new_sub_path(cr);
        for [right, bottom, angle] in CORNERS {
            let cx = x + radius + right * (w - 2.0 * radius);
            let cy = y + radius + bottom * (h - 2.0 * radius);
            cairo_arc(cr, cx, cy, radius, angle * PI, (angle + 0.5) * PI);
        }
        cairo_close_path(cr);
        color(cr, fill);
        if stroke == 0 {
            cairo_fill(cr);
        } else {
            cairo_fill_preserve(cr);
            color(cr, stroke);
            cairo_set_line_width(cr, 1.0);
            cairo_stroke(cr);
        }
    }
}

unsafe fn draw_text(
    cr: Object,
    layout: Object,
    text: &str,
    x: f64,
    center_y: f64,
    width: i32,
    rgba: u32,
) {
    unsafe {
        pango_layout_set_width(layout, width.max(1) * SCALE);
        pango_layout_set_text(layout, text.as_ptr().cast(), text.len() as i32);
        let mut height = 0;
        pango_layout_get_pixel_size(layout, std::ptr::null_mut(), &raw mut height);
        color(cr, rgba);
        cairo_move_to(cr, x, center_y - f64::from(height) / 2.0);
        pango_cairo_show_layout(cr, layout);
    }
}

unsafe fn draw_icon(cr: Object, icon: &mut Icon, x: f64, y: f64) -> io::Result<()> {
    unsafe {
        let surface = Owned::new(
            cairo_image_surface_create_for_data(
                icon.pixels.as_mut_ptr(),
                0,
                icon.width,
                icon.height,
                icon.width * 4,
            ),
            cairo_surface_destroy,
        )?;
        cairo_save(cr);
        let ratio = 26.0 / f64::from(icon.width.max(icon.height));
        cairo_translate(
            cr,
            x + (26.0 - f64::from(icon.width) * ratio) / 2.0,
            y + (26.0 - f64::from(icon.height) * ratio) / 2.0,
        );
        cairo_scale(cr, ratio, ratio);
        cairo_set_source_surface(cr, surface.ptr(), 0.0, 0.0);
        cairo_paint(cr);
        cairo_restore(cr);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use rofi_rs::CatalogSettings;

    #[test]
    fn displays_six_default_icon_bands_and_one_filtered_band() {
        let root =
            std::env::temp_dir().join(format!("rofi-native-render-test-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        for (index, (name, icon)) in [
            "Archive",
            "Browser",
            "Code Editor",
            "Documents",
            "Mail",
            "Terminal",
            "Zebra",
        ]
        .into_iter()
        .map(|name| {
            (
                name,
                if name == "Zebra" {
                    "selected"
                } else {
                    "normal"
                },
            )
        })
        .enumerate()
        {
            let entry = format!(
                "[Desktop Entry]\nType=Application\nName={name}\nExec=/usr/bin/true\nIcon={icon}\n"
            );
            std::fs::write(root.join(format!("item-{index}.desktop")), entry).unwrap();
        }
        let catalog = Catalog::load(&CatalogSettings {
            roots: vec![root.clone()],
            desktop: None,
            cache: root.clone(),
        });
        std::fs::remove_dir_all(&root).unwrap();
        let mut painter = Painter::new().unwrap();
        let green = 0xff01f999u32;
        let pink = 0xfffb00adu32;
        painter.icons.seed_marker("normal", green);
        painter.icons.seed_marker("selected", pink);
        let mut pixels = vec![0; 420 * 318 * 4];
        let mut results = Results::default();
        for (query, expected) in [("", (6, 0)), ("z", (0, 1))] {
            results.replace(catalog.rank(query));
            painter
                .paint(
                    &mut pixels,
                    420,
                    318,
                    120,
                    View {
                        text: query,
                        cursor: Some(query.len()),
                        rows: Rows::Applications(&catalog),
                        hint: "Cerca applicazioni",
                        prompt: None,
                        results: &results,
                        status: None,
                    },
                )
                .unwrap();
            let count = |color: u32| {
                let mut bands = 0;
                let mut previous = false;
                for row in pixels.chunks_exact(420 * 4) {
                    let marker = row
                        .chunks_exact(4)
                        .any(|pixel| pixel == color.to_ne_bytes());
                    if marker && !previous {
                        bands += 1;
                    }
                    previous = marker;
                }
                bands
            };
            assert_eq!((count(green), count(pink)), expected);
        }
    }
}
