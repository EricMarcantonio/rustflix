//! Live-server integration tests.
//!
//! These are **not** part of the default suite: they need a running Jellyfin-compatible server
//! (primary target: Ferrofin) and real credentials.
//!
//! ```bash
//! export RUSTFLIX_LIVE_SERVER=http://127.0.0.1:8096
//! export RUSTFLIX_LIVE_USER=demo
//! export RUSTFLIX_LIVE_PASSWORD=demo
//! CARGO_BUILD_JOBS=2 cargo test -p rustflix-app-core --test live_server -- --ignored --nocapture
//! ```
//!
//! Record the outcome in `docs/STATUS.md`; an unrun test proves nothing.

use rustflix_app_core::{AppCore, AppPaths, ConnectRequest, PAGE_SIZE};
use rustflix_domain::{EngineCapabilities, MediaKind};

fn live_env() -> Option<(String, String, String)> {
    let server = std::env::var("RUSTFLIX_LIVE_SERVER").ok()?;
    let user = std::env::var("RUSTFLIX_LIVE_USER").ok()?;
    let password = std::env::var("RUSTFLIX_LIVE_PASSWORD").ok()?;
    Some((server, user, password))
}

#[tokio::test]
#[ignore = "requires RUSTFLIX_LIVE_SERVER, RUSTFLIX_LIVE_USER and RUSTFLIX_LIVE_PASSWORD"]
async fn connect_browse_and_prepare_playback_against_a_live_server() {
    let Some((server, user, password)) = live_env() else {
        eprintln!("live server environment is not set; nothing verified");
        return;
    };
    let dir = tempfile::tempdir().expect("tempdir");
    let core = AppCore::open(AppPaths::from_root(dir.path().join("app")))
        .await
        .expect("open app data");

    let connected = core
        .connect(ConnectRequest::new(server, user, password).allow_insecure_http(true))
        .await
        .expect("connect to the live server");
    eprintln!(
        "connected to {} {} as {}",
        connected.info.name, connected.info.version, connected.user_name
    );

    let libraries = core.libraries().await.expect("list libraries");
    eprintln!("{} libraries", libraries.len());

    if let Some(library) = libraries
        .iter()
        .find(|library| library.collection_type.as_deref() == Some("movies"))
    {
        let page = core
            .library_items(
                &rustflix_domain::LibraryId::new(library.id.as_str()),
                Some(MediaKind::Movie),
                None,
                0,
            )
            .await
            .expect("list movies");
        eprintln!("{} movies in {}", page.items.len(), library.name);

        if let Some(movie) = page.items.first() {
            let prepared = core
                .prepare_playback(&movie.id, &EngineCapabilities::default())
                .await;
            match prepared {
                Ok(prepared) => eprintln!(
                    "playback plan for {:?}: {:?} (source {})",
                    movie.name, prepared.mode, prepared.media_source_id
                ),
                Err(err) => eprintln!(
                    "no engine-compatible plan for {:?} (expected without a real engine): {}",
                    movie.name,
                    err.user_message()
                ),
            }
        }
    } else {
        eprintln!("no movies library found; library browsing not exercised");
    }

    let home = core.home().await.expect("home sections");
    eprintln!("home: {} populated sections", home.populated());
    const { assert!(PAGE_SIZE > 0) };
}
