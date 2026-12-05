//! Opt-in monotonic events for the external Wayland benchmark.

use std::sync::OnceLock;

fn fd() -> Option<libc::c_int> {
    static FD: OnceLock<Option<libc::c_int>> = OnceLock::new();
    *FD.get_or_init(|| {
        std::env::var("ROFI_RS_PROFILE_FD")
            .ok()?
            .parse::<libc::c_int>()
            .ok()
            .filter(|fd| *fd >= 3)
    })
}

pub fn enabled() -> bool {
    fd().is_some()
}

/// A concrete Fontconfig family for an equivalent-font, opt-in GUI comparison.
pub fn benchmark_font() -> Option<String> {
    std::env::var("ROFI_RS_BENCH_FONT").ok().filter(|font| {
        !font.is_empty()
            && font.len() <= 80
            && font
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b' ' || b == b'-')
    })
}

pub fn event(stage: &str) {
    let Some(fd) = fd() else {
        return;
    };
    let mut time = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: time is writable and the benchmark uses the same Linux clock.
    if unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut time) } != 0 {
        return;
    }
    let ns = u128::try_from(time.tv_sec).unwrap_or_default() * 1_000_000_000
        + u128::try_from(time.tv_nsec).unwrap_or_default();
    let cpu_ns = |clock| {
        let mut sample = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        // SAFETY: sample is writable for the requested process or thread clock.
        unsafe { libc::clock_gettime(clock, &mut sample) };
        sample.tv_sec as u128 * 1_000_000_000 + sample.tv_nsec as u128
    };
    let process = cpu_ns(libc::CLOCK_PROCESS_CPUTIME_ID);
    let thread = cpu_ns(libc::CLOCK_THREAD_CPUTIME_ID);
    let line = format!("STAGE {stage} {ns} {process} {thread}\n");
    // SAFETY: the benchmark owns the inherited writable descriptor. A line fits in PIPE_BUF.
    unsafe { libc::write(fd, line.as_ptr().cast(), line.len()) };
}
