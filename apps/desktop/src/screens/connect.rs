//! Connect screen: server address, credentials and the insecure-HTTP acknowledgement.

use dioxus::prelude::*;
use rustflix_domain::input::LayoutMode;

use crate::data::{ConnectRequest, Loadable};
use crate::focus::ids;
use crate::theme;

/// Whether a server address is plain HTTP and therefore needs an explicit acknowledgement.
///
/// Kept as a pure helper so the rule is testable and identical to
/// `rustflix_domain::ServerProfile::from_url_str`, which still has the final say on submit.
pub fn requires_insecure_ack(server_url: &str) -> bool {
    server_url
        .trim()
        .to_ascii_lowercase()
        .starts_with("http://")
}

/// Whether the form has the minimum needed to attempt a connection.
pub fn can_submit(server_url: &str, username: &str, password: &str, insecure_ack: bool) -> bool {
    let url = server_url.trim();
    if url.is_empty() || username.trim().is_empty() || password.is_empty() {
        return false;
    }
    !requires_insecure_ack(url) || insecure_ack
}

/// Hint shown under the form when the address needs an acknowledgement or a field is empty.
pub fn validation_hint(
    server_url: &str,
    username: &str,
    password: &str,
    insecure_ack: bool,
) -> Option<String> {
    if server_url.trim().is_empty() {
        return Some("Enter the address of your Jellyfin-compatible server.".to_owned());
    }
    if requires_insecure_ack(server_url) && !insecure_ack {
        return Some(
            "This address uses unencrypted HTTP. Confirm that you trust this network.".to_owned(),
        );
    }
    if username.trim().is_empty() {
        return Some("Enter your user name.".to_owned());
    }
    if password.is_empty() {
        return Some("Enter your password.".to_owned());
    }
    None
}

/// Server connection and sign-in form.
#[component]
pub fn connect(
    server_label: String,
    status: Loadable<()>,
    #[props(default)] focus_id: Option<String>,
    #[props(default)] layout: LayoutMode,
    on_submit: EventHandler<ConnectRequest>,
) -> Element {
    let mut server_url = use_signal(String::new);
    let mut username = use_signal(String::new);
    let mut password = use_signal(String::new);
    let mut insecure_ack = use_signal(|| false);

    let panel_style = format!(
        "display:flex;flex-direction:column;gap:{gap};padding:{padding};background:{surface};\
         border:1px solid {border};border-radius:{radius};max-width:{width}px;margin:{margin} auto;",
        gap = theme::space(3),
        padding = theme::scale_px(32, layout),
        surface = theme::SURFACE,
        border = theme::BORDER,
        radius = theme::RADIUS_LG,
        width = 520,
        margin = theme::space(8),
    );
    let heading_style = theme::text(theme::FS_TITLE, theme::FW_SEMIBOLD, theme::TEXT_PRIMARY);
    let subheading_style = theme::text(theme::FS_SMALL, theme::FW_REGULAR, theme::TEXT_SECONDARY);
    let label_style = theme::text(theme::FS_SMALL, theme::FW_MEDIUM, theme::TEXT_SECONDARY);
    let hint_style = theme::text(theme::FS_SMALL, theme::FW_REGULAR, theme::WARNING);
    let error_style = theme::text(theme::FS_SMALL, theme::FW_REGULAR, theme::DANGER);
    let busy_style = theme::text(theme::FS_SMALL, theme::FW_MEDIUM, theme::ACCENT);
    let ack_row_style = theme::inline_row();

    let focused = |name: &str| focus_id.as_deref() == Some(ids::action("connect", name).as_str());
    let server_field = theme::text_field(focused("server"));
    let username_field = theme::text_field(focused("username"));
    let password_field = theme::text_field(focused("password"));
    let ack_ring = theme::focus_ring(focused("insecure_ack"));
    let submit_style = format!(
        "{}{}",
        theme::primary_button(),
        theme::focus_ring(focused("submit"))
    );

    let busy = status.is_loading();
    let status_error = status.error_message().map(str::to_owned);
    let submit_label = if busy { "Connecting…" } else { "Connect" };
    let submit_disabled =
        busy || !can_submit(&server_url(), &username(), &password(), insecure_ack());

    let hint = validation_hint(&server_url(), &username(), &password(), insecure_ack());
    let hint_element = hint.map(|hint| {
        rsx! {
            span { style: "{hint_style}", "{hint}" }
        }
    });
    let error_element = status_error.map(|message| {
        rsx! {
            span { style: "{error_style}", role: "alert", "{message}" }
        }
    });
    let busy_element = busy.then(|| {
        let message = format!("Connecting to {server_label}…");
        rsx! {
            span { style: "{busy_style}", "{message}" }
        }
    });

    rsx! {
        div { style: "{panel_style}",
            h1 { style: "{heading_style}", "Connect to a server" }
            p { style: "{subheading_style}",
                "RustFlix talks to any Jellyfin-compatible server. Credentials go to the credential store, never to disk in plain text."
            }
            span { style: "{label_style}", "Server address" }
            input {
                style: "{server_field}",
                r#type: "text",
                "aria-label": "Server address",
                placeholder: "https://media.example.com",
                value: "{server_url}",
                oninput: move |event| server_url.set(event.value()),
            }
            span { style: "{label_style}", "User name" }
            input {
                style: "{username_field}",
                r#type: "text",
                "aria-label": "User name",
                value: "{username}",
                oninput: move |event| username.set(event.value()),
            }
            span { style: "{label_style}", "Password" }
            input {
                style: "{password_field}",
                r#type: "password",
                "aria-label": "Password",
                value: "{password}",
                oninput: move |event| password.set(event.value()),
            }
            label { style: "{ack_row_style}",
                input {
                    style: "{ack_ring}",
                    r#type: "checkbox",
                    checked: insecure_ack(),
                    onchange: move |_| insecure_ack.set(!insecure_ack()),
                }
                span { style: "{label_style}",
                    "I understand this server uses an unencrypted HTTP connection."
                }
            }
            {hint_element}
            {error_element}
            {busy_element}
            button {
                style: "{submit_style}",
                disabled: submit_disabled,
                onclick: move |_| {
                    on_submit.call(ConnectRequest {
                        server_url: server_url(),
                        username: username(),
                        password: password(),
                        insecure_ack: insecure_ack(),
                    });
                },
                "{submit_label}"
            }
            span { style: "{subheading_style}", "Signing in to: {server_label}" }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn insecure_http_needs_acknowledgement() {
        assert!(requires_insecure_ack("http://192.168.1.5:8096"));
        assert!(requires_insecure_ack("  HTTP://media.local  "));
        assert!(!requires_insecure_ack("https://media.example.com"));
        assert!(!requires_insecure_ack("media.example.com"));
    }

    #[test]
    fn submit_requires_fields_and_acknowledgement() {
        assert!(can_submit(
            "https://media.example.com",
            "ada",
            "secret",
            false
        ));
        assert!(!can_submit("http://media.local", "ada", "secret", false));
        assert!(can_submit("http://media.local", "ada", "secret", true));
        assert!(!can_submit("", "ada", "secret", true));
        assert!(!can_submit(
            "https://media.example.com",
            "  ",
            "secret",
            false
        ));
        assert!(!can_submit("https://media.example.com", "ada", "", false));
    }

    #[test]
    fn hints_prefer_the_first_blocking_problem() {
        assert!(validation_hint("", "ada", "secret", false)
            .unwrap()
            .contains("address"));
        assert!(
            validation_hint("http://media.local", "ada", "secret", false)
                .unwrap()
                .contains("unencrypted")
        );
        assert!(validation_hint("https://media.example.com", "ada", "secret", false).is_none());
    }
}
