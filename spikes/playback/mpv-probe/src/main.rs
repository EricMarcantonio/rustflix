//! Spike probe: does a libmpv-backed engine build and initialise on this host?
//!
//! This is deliberately tiny. Its only job is to prove or disprove, with a
//! recorded command, whether the `libmpv2` dependency can be linked and a
//! libmpv handle created here. Nothing in production depends on it.

fn main() {
    let mpv = match libmpv2::Mpv::new() {
        Ok(mpv) => mpv,
        Err(err) => {
            eprintln!("PROBE: libmpv init failed: {err}");
            std::process::exit(1);
        }
    };

    let version = mpv
        .get_property::<String>("mpv-version")
        .unwrap_or_else(|_| "unknown".to_string());
    println!("PROBE: libmpv initialised, mpv-version = {version}");
}
