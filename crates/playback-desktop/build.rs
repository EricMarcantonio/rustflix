//! Build glue for the optional `libmpv` feature.
//!
//! `libmpv2-sys` (the binding's FFI crate) emits `cargo:rustc-link-lib=mpv` but **no search
//! path**, so a Homebrew or `/usr/local` install cannot be found without help. This script adds
//! the search path (and an rpath, so test binaries can start) only when the feature is on. With
//! the default feature set this script does nothing at all and no media library is referenced.
//!
//! Override the location with `LIBMPV_LIB_DIR` — required for a non-Homebrew libmpv, and the hook
//! a packaging step would use once ADR-0012 is decided.

use std::path::Path;

/// Homebrew's library directories, Apple silicon first. A system-wide install lands in the first
/// one; Intel Homebrew and hand-built installs land in the second and third.
const CANDIDATES: &[&str] = &["/opt/homebrew/lib", "/usr/local/lib", "/opt/local/lib"];

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-env-changed=LIBMPV_LIB_DIR");

    if std::env::var_os("CARGO_FEATURE_LIBMPV").is_none() {
        // Feature off: no libmpv is linked, so nothing to search for. Keeping the script silent
        // here is what makes `cargo tree` and `otool -L` clean for the default build.
        return;
    }

    if let Some(dir) = std::env::var_os("LIBMPV_LIB_DIR") {
        let dir = Path::new(&dir);
        if !dir.is_dir() {
            println!(
                "cargo:warning=LIBMPV_LIB_DIR={} is not a directory",
                dir.display()
            );
        }
        link_search(dir);
        return;
    }

    match CANDIDATES.iter().find(|dir| Path::new(dir).is_dir()) {
        Some(dir) => link_search(Path::new(dir)),
        None => println!(
            "cargo:warning=no libmpv search directory found in {CANDIDATES:?}; \
             set LIBMPV_LIB_DIR or install libmpv (`brew install mpv`)"
        ),
    }
}

fn link_search(dir: &Path) {
    println!("cargo:rustc-link-search=native={}", dir.display());
    // Test binaries and `cargo run` are not installed into the prefix, so dyld has to be told
    // where the dylib lives. A shipped app will bundle it instead.
    println!("cargo:rustc-link-arg=-Wl,-rpath,{}", dir.display());
}
