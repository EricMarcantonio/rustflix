//! End-to-end auth workflow tests: real client, real mock server, real credential files.
//!
//! These cover the workflow the app depends on — sign in, persist, restore, sign out — plus the
//! failure paths that decide what the UI shows.

use std::fs;

use rustflix_auth::{AuthError, AuthService, CredentialStore, FileCredentialStore};
use rustflix_domain::ServerId;
use rustflix_ferrofin_api::testing::{MockResponse, MockServer};
use rustflix_ferrofin_api::{FerrofinClient, Password};
use serde_json::json;

fn client_for(server: &MockServer) -> FerrofinClient {
    FerrofinClient::new(server.base_url()).expect("client")
}

fn login_route(server: &MockServer) {
    server.route(
        "POST",
        "/Users/AuthenticateByName",
        MockResponse::json(
            200,
            json!({
                "AccessToken": "token-abc",
                "ServerId": "srv-1",
                "User": {"Id": "user-1", "Name": "alice"}
            }),
        ),
    );
}

#[tokio::test]
async fn login_persists_a_token_and_session_restores_it() {
    let server = MockServer::start().await;
    login_route(&server);
    let data_dir = tempfile::tempdir().expect("tempdir");
    let auth = AuthService::with_file_store(client_for(&server), data_dir.path());
    let profile = ServerId::new();

    // Nothing stored yet.
    assert!(auth.session(profile).await.expect("session").is_none());
    assert!(auth
        .authenticated_client(profile)
        .await
        .expect("client")
        .is_none());

    let session = auth
        .login(profile, "  alice  ", &Password::new("pw-secret"))
        .await
        .expect("login");
    assert_eq!(session.server_id, profile);
    assert_eq!(session.user_id.as_str(), "user-1");
    assert_eq!(session.user_name, "alice");
    assert_eq!(session.token.expose_secret(), "token-abc");
    assert!(session.created_at_unix > 1_600_000_000);
    assert!(!format!("{session:?}").contains("token-abc"));

    // The username was trimmed before being sent.
    let request = server.only_request();
    assert_eq!(request.json_body()["Username"], "alice");
    assert_eq!(request.json_body()["Pw"], "pw-secret");

    // The token is on disk in one owner-only file, and the password is nowhere on disk.
    let store = FileCredentialStore::new(data_dir.path());
    let path = store.credential_path(profile);
    assert!(path.exists());
    let raw = fs::read_to_string(&path).expect("credential file");
    assert!(raw.contains("token-abc"));
    assert!(
        !raw.contains("pw-secret"),
        "the password must never be stored"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(&path).expect("metadata").permissions().mode() & 0o777,
            0o600
        );
    }

    // A later launch restores the same session and can build an authenticated client.
    let restored = auth
        .require_session(profile)
        .await
        .expect("restored session");
    assert_eq!(restored.token.expose_secret(), "token-abc");
    assert_eq!(restored.user_id.as_str(), "user-1");
    let client = auth
        .authenticated_client(profile)
        .await
        .expect("client")
        .expect("authenticated client");
    assert!(client.has_token());

    // Signing out deletes the file and is reported as a change exactly once.
    assert!(auth.logout(profile).await.expect("logout"));
    assert!(!path.exists());
    assert!(auth.session(profile).await.expect("session").is_none());
    assert!(!auth.logout(profile).await.expect("second logout"));
    assert!(matches!(
        auth.require_session(profile).await,
        Err(AuthError::MissingCredential { .. })
    ));
}

#[tokio::test]
async fn a_rejected_login_stores_nothing() {
    let server = MockServer::start().await;
    server.route(
        "POST",
        "/Users/AuthenticateByName",
        MockResponse::text(401, "Error processing request."),
    );
    let data_dir = tempfile::tempdir().expect("tempdir");
    let auth = AuthService::with_file_store(client_for(&server), data_dir.path());
    let profile = ServerId::new();

    match auth.login(profile, "alice", &Password::new("wrong")).await {
        Err(AuthError::Api(err)) => {
            assert!(err.is_auth_failure());
            assert_eq!(
                err.user_message(),
                "Your session has expired. Sign in again."
            );
        }
        other => panic!("expected an auth failure, got {other:?}"),
    }
    assert!(auth.session(profile).await.expect("session").is_none());
    assert!(!FileCredentialStore::new(data_dir.path())
        .credential_path(profile)
        .exists());
}

#[tokio::test]
async fn empty_input_is_rejected_before_any_request() {
    let server = MockServer::start().await;
    let data_dir = tempfile::tempdir().expect("tempdir");
    let auth = AuthService::with_file_store(client_for(&server), data_dir.path());

    assert!(matches!(
        auth.login(ServerId::new(), "   ", &Password::new("pw"))
            .await,
        Err(AuthError::InvalidInput { field: "username" })
    ));
    assert!(matches!(
        auth.login(ServerId::new(), "alice", &Password::new(""))
            .await,
        Err(AuthError::InvalidInput { field: "password" })
    ));
    assert!(server.requests().is_empty(), "no request should be sent");
}

#[tokio::test]
async fn an_unreachable_server_is_reported_as_an_api_error() {
    let server = MockServer::start().await;
    server.route(
        "POST",
        "/Users/AuthenticateByName",
        MockResponse::text(503, "down"),
    );
    let data_dir = tempfile::tempdir().expect("tempdir");
    let auth = AuthService::with_file_store(client_for(&server), data_dir.path());

    match auth
        .login(ServerId::new(), "alice", &Password::new("pw"))
        .await
    {
        Err(AuthError::Api(err)) => {
            assert!(!err.is_auth_failure());
            assert!(err.is_retryable());
        }
        other => panic!("expected an Api error, got {other:?}"),
    }
}

#[cfg(unix)]
#[tokio::test]
async fn a_world_readable_credential_file_is_refused_by_the_service() {
    use std::os::unix::fs::PermissionsExt;

    let server = MockServer::start().await;
    login_route(&server);
    let data_dir = tempfile::tempdir().expect("tempdir");
    let auth = AuthService::with_file_store(client_for(&server), data_dir.path());
    let profile = ServerId::new();
    auth.login(profile, "alice", &Password::new("pw"))
        .await
        .expect("login");

    let path = FileCredentialStore::new(data_dir.path()).credential_path(profile);
    fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).expect("chmod");

    match auth.session(profile).await {
        Err(AuthError::InsecurePermissions { mode, .. }) => assert_eq!(mode, 0o644),
        other => panic!("expected InsecurePermissions, got {other:?}"),
    }
    assert!(auth
        .require_session(profile)
        .await
        .expect_err("must refuse")
        .user_message()
        .contains("Sign in again"));
}

#[tokio::test]
async fn a_store_failure_surfaces_as_an_error_not_a_silent_success() {
    struct FailingStore;

    impl CredentialStore for FailingStore {
        fn load(
            &self,
            _server_id: ServerId,
        ) -> Result<Option<rustflix_auth::StoredCredential>, AuthError> {
            Err(AuthError::Io {
                path: "/nope".into(),
                detail: "disk on fire".into(),
            })
        }

        fn save(&self, _credential: &rustflix_auth::StoredCredential) -> Result<(), AuthError> {
            Err(AuthError::Io {
                path: "/nope".into(),
                detail: "disk on fire".into(),
            })
        }

        fn remove(&self, _server_id: ServerId) -> Result<bool, AuthError> {
            Err(AuthError::Io {
                path: "/nope".into(),
                detail: "disk on fire".into(),
            })
        }
    }

    let server = MockServer::start().await;
    login_route(&server);
    let auth = AuthService::new(client_for(&server), std::sync::Arc::new(FailingStore));

    match auth
        .login(ServerId::new(), "alice", &Password::new("pw"))
        .await
    {
        Err(AuthError::Io { detail, .. }) => assert_eq!(detail, "disk on fire"),
        other => panic!("expected an I/O error, got {other:?}"),
    }
    assert!(matches!(
        auth.session(ServerId::new()).await,
        Err(AuthError::Io { .. })
    ));
    assert!(matches!(
        auth.logout(ServerId::new()).await,
        Err(AuthError::Io { .. })
    ));
}
