# Third-party notices and licensing

The original rofi-rs code is distributed under the [MIT license](LICENSE). The upstream notices below apply to their respective components and derived work.

- Rofi reference adapters and the Rust ports of the Rofi catalog visibility rules and application matching/ranking preserve upstream attribution to Qball Cow, Sean Pringle, and Rofi contributors. The adapted C sources identify their origin. The MIT/X11 text is in [LICENSE.rofi](rust/reference/drun/LICENSE.rofi). [Upstream Rofi 2.1.2 COPYING](https://github.com/davatorium/rofi/blob/97784820a82b54651e4c15c85ef0de2292ff4022/COPYING)
- The native layer-shell protocol is based on the wlroots protocol by Drew DeVault. Its notice is in the [vendored XML](rust/native-wayland/protocols/wlr-layer-shell-unstable-v1.xml) and reproduced below.
- The GUI benchmark’s virtual keyboard wire declarations retain the upstream notices in the [vendored XML](benchmarks/gui/virtual-keyboard.xml). The Wayland scanner also consumes system XML for presentation-time, xdg-shell, text-input-v3, viewporter and fractional-scale-v1. Build those from the distribution package, which contains their permissive notices. [Wayland Protocols](https://gitlab.freedesktop.org/wayland/wayland-protocols/)
- The Rust release build uses `regex-syntax`, `libc` and `cfg-if` under MIT or Apache-2.0, and `libloading` under ISC. The lockfiles preserve exact dependency versions and checksums, including platform-specific and test dependencies. Dependencies are obtained separately by Cargo. The source candidate contains project source, vendored protocol declarations and attributed reference code.
- The Linux test dependency `tempfile` and its checked sources `bitflags`, `errno`, `fastrand`, `getrandom` and `once_cell` declare MIT or Apache-2.0. `rustix` and `linux-raw-sys` additionally offer Apache-2.0 with the LLVM exception. These dependencies are used for tests. The release archive omits their source and binaries.
- File mode invokes `plocate` as a separate user-installed process. The Arch package lists GPL-2.0 licensing. The `xdg-open` utility, terminal and system Rofi are also provided separately by the system.
- GTK and GLib are LGPL-2.1-or-later, Pango and GdkPixbuf are LGPL-2.0-or-later, Cairo is LGPL-2.1-only or MPL-1.1, and gtk4-layer-shell, Wayland and libxkbcommon carry permissive licenses. Distribution packages supply the dynamically linked libraries. Review the generated protocol code and all linked dependencies separately if preparing binary release assets.

## wlroots layer-shell notice

Copyright © 2017 Drew DeVault

Permission to use, copy, modify, distribute, and sell this
software and its documentation for any purpose is hereby granted
without fee, provided that the above copyright notice appear in
all copies and that both that copyright notice and this permission
notice appear in supporting documentation, and that the name of
the copyright holders not be used in advertising or publicity
pertaining to distribution of the software without specific,
written prior permission.  The copyright holders make no
representations about the suitability of this software for any
purpose.  It is provided "as is" without express or implied
warranty.

THE COPYRIGHT HOLDERS DISCLAIM ALL WARRANTIES WITH REGARD TO THIS
SOFTWARE, INCLUDING ALL IMPLIED WARRANTIES OF MERCHANTABILITY AND
FITNESS, IN NO EVENT SHALL THE COPYRIGHT HOLDERS BE LIABLE FOR ANY
SPECIAL, INDIRECT OR CONSEQUENTIAL DAMAGES OR ANY DAMAGES
WHATSOEVER RESULTING FROM LOSS OF USE, DATA OR PROFITS, WHETHER IN
AN ACTION OF CONTRACT, NEGLIGENCE OR OTHER TORTIOUS ACTION,
ARISING OUT OF OR IN CONNECTION WITH THE USE OR PERFORMANCE OF
THIS SOFTWARE.
