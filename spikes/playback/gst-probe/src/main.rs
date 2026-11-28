//! Spike probe: does the GStreamer Rust stack build against this host's
//! installed GStreamer? Deliberately tiny; only proves or disproves whether
//! `gstreamer-rs` can be linked here. Nothing in production depends on it.
//!
//! API references (checked, not invented):
//!   gstreamer::init()          -> Result<(), Error>
//!   gstreamer::version_string()-> GString

fn main() {
    if let Err(err) = gstreamer::init() {
        eprintln!("PROBE: gst_init failed: {err}");
        std::process::exit(1);
    }
    println!(
        "PROBE: gstreamer initialised, version = {}",
        gstreamer::version_string()
    );
}
