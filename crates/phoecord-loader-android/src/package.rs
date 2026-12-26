//! Which app we run in, before there is a `Context` to ask.

/// The package an app's process is named after: `com.discord`, or another one when it was patched to
/// stand beside the normal Discord. A second process has `:name` behind it.
pub fn package(cmdline: &[u8]) -> &str {
    let name = cmdline.split(|b| matches!(b, 0 | b':')).next();
    match name.and_then(|name| std::str::from_utf8(name).ok()) {
        Some(name) if name.contains('.') && !name.contains('/') => name,
        _ => "com.discord",
    }
}

#[cfg(test)]
mod tests {
    use super::package;

    #[test]
    fn the_log_goes_to_the_app_it_runs_in() {
        assert_eq!(package(b"com.discord\0\0\0"), "com.discord");
        assert_eq!(package(b"dev.phoecord.discord\0"), "dev.phoecord.discord");
        assert_eq!(package(b"com.discord:remote\0"), "com.discord");
        for unknown in [&b""[..], b"zygote64\0", b"/system/bin/app.x\0", b"\xff.a\0"] {
            assert_eq!(package(unknown), "com.discord");
        }
    }
}
