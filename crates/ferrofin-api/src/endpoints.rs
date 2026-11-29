//! URL and query construction for every endpoint the client uses.
//!
//! Keeping path building in one module means the exact paths can be unit tested without a
//! socket, and that each one is traceable to the OpenAPI contract recorded in `ENDPOINTS.md`.
//!
//! Two path styles are supported:
//!
//! * [`RouteStyle::Modern`] (default) — the paths the Jellyfin 10.11 / 12 OpenAPI contract
//!   declares (`/Items?userId=…`, `/UserViews?userId=…`, `/UserFavoriteItems/{id}`). These are
//!   the only paths Ferrofin implements.
//! * [`RouteStyle::Legacy`] — the Jellyfin 10.8-era user-scoped aliases
//!   (`/Users/{userId}/Items`). They are **not** part of the vendored contracts and a Ferrofin
//!   server answers `404` for them; they exist only so an old server can be targeted without
//!   patching the client. Do not use them against Ferrofin.

use url::Url;

use rustflix_domain::{ItemId, UserId};

use crate::error::ApiError;

/// Which path vocabulary the client speaks. See the module docs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RouteStyle {
    /// Jellyfin 10.11/12 contract paths (verified against the vendored OpenAPI spec).
    #[default]
    Modern,
    /// Jellyfin 10.8-era `/Users/{userId}/…` aliases. Unverified; Ferrofin returns `404`.
    Legacy,
}

/// Query parameter every user-scoped route sends (or, on the legacy paths, carries in the path
/// segment instead). Spelled once so a typo cannot produce a silently dropped filter.
const USER_ID_PARAM: &str = "userId";

/// Sort direction for `sortOrder`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SortOrder {
    Ascending,
    Descending,
}

impl SortOrder {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ascending => "Ascending",
            Self::Descending => "Descending",
        }
    }
}

/// Query parameters for `GET /Items`.
///
/// Every field is optional; `None`/empty means "do not send the parameter" so the server keeps
/// its own default.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ItemsQuery {
    pub parent_id: Option<ItemId>,
    /// `includeItemTypes`, e.g. `["Movie"]` or `["Episode"]`.
    pub include_item_types: Vec<String>,
    pub recursive: Option<bool>,
    /// `sortBy`, e.g. `["SortName"]` or `["DateCreated", "SortName"]`.
    pub sort_by: Vec<String>,
    pub sort_order: Option<SortOrder>,
    pub start_index: Option<u32>,
    pub limit: Option<u32>,
    /// Extra `fields`; `MediaSources`/`MediaStreams` are added automatically for detail calls.
    pub fields: Vec<String>,
    pub search_term: Option<String>,
    /// `filters`, e.g. `["IsUnplayed"]`, `["IsResumable"]`.
    pub filters: Vec<String>,
    pub is_favorite: Option<bool>,
    pub enable_user_data: Option<bool>,
}

impl ItemsQuery {
    pub fn new() -> Self {
        Self::default()
    }

    /// Items directly inside `parent_id` (not recursive).
    pub fn in_parent(parent_id: impl Into<ItemId>) -> Self {
        Self {
            parent_id: Some(parent_id.into()),
            recursive: Some(false),
            ..Self::default()
        }
    }

    /// One page of `limit` items starting at `start_index`.
    pub fn page(mut self, start_index: u32, limit: u32) -> Self {
        self.start_index = Some(start_index);
        self.limit = Some(limit);
        self
    }

    pub fn with_sort(mut self, by: &str, order: SortOrder) -> Self {
        self.sort_by = vec![by.to_owned()];
        self.sort_order = Some(order);
        self
    }

    pub fn search(mut self, term: impl Into<String>) -> Self {
        self.search_term = Some(term.into());
        self
    }

    pub fn of_types<I, S>(mut self, types: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.include_item_types = types.into_iter().map(Into::into).collect();
        self
    }

    pub fn with_filter(mut self, filter: &str) -> Self {
        self.filters.push(filter.to_owned());
        self
    }

    /// The `(key, value)` pairs sent to the server, in a stable order.
    pub fn to_pairs(&self, user_id: &UserId) -> Vec<(String, String)> {
        let mut pairs: Vec<(String, String)> =
            vec![(USER_ID_PARAM.to_owned(), user_id.to_string())];
        let mut push = |key: &str, value: String| pairs.push((key.to_owned(), value));
        if let Some(parent_id) = &self.parent_id {
            push("parentId", parent_id.to_string());
        }
        if !self.include_item_types.is_empty() {
            push("includeItemTypes", self.include_item_types.join(","));
        }
        if let Some(recursive) = self.recursive {
            push("recursive", bool_param(recursive));
        }
        if !self.sort_by.is_empty() {
            push("sortBy", self.sort_by.join(","));
        }
        if let Some(order) = self.sort_order {
            push("sortOrder", order.as_str().to_owned());
        }
        if let Some(start_index) = self.start_index {
            push("startIndex", start_index.to_string());
        }
        if let Some(limit) = self.limit {
            push("limit", limit.to_string());
        }
        if !self.fields.is_empty() {
            push("fields", self.fields.join(","));
        }
        if let Some(term) = self.search_term.as_deref().filter(|t| !t.is_empty()) {
            push("searchTerm", term.to_owned());
        }
        if !self.filters.is_empty() {
            push("filters", self.filters.join(","));
        }
        if let Some(favorite) = self.is_favorite {
            push("isFavorite", bool_param(favorite));
        }
        if let Some(enable_user_data) = self.enable_user_data {
            push("enableUserData", bool_param(enable_user_data));
        }
        pairs
    }
}

fn bool_param(value: bool) -> String {
    if value { "true" } else { "false" }.to_owned()
}

/// Drops the `userId` query pair, for the legacy routes that carry the user in the path
/// segment. Matching on the key (rather than slicing the pair list) keeps the call site honest
/// if a parameter is ever added in front of `userId`.
fn without_user_param(pairs: Vec<(String, String)>) -> Vec<(String, String)> {
    pairs
        .into_iter()
        .filter(|(key, _)| key != USER_ID_PARAM)
        .collect()
}

/// Parses and validates a user-supplied server address into an API root.
///
/// Accepts a bare `host:port/path` (assumed `http://`), rejects non-HTTP(S) schemes, embedded
/// credentials, queries and fragments, and always returns a URL whose path ends in `/` so that
/// [`endpoint`] can append segments without losing a prefix such as `/jellyfin/`.
pub fn normalize_base_url(raw: &str) -> Result<Url, ApiError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(ApiError::InvalidBaseUrl {
            reason: "the address is empty".to_owned(),
        });
    }
    let candidate = if trimmed.contains("://") {
        trimmed.to_owned()
    } else {
        format!("http://{trimmed}")
    };
    let mut url = Url::parse(&candidate).map_err(|err| ApiError::InvalidBaseUrl {
        reason: err.to_string(),
    })?;
    match url.scheme() {
        "http" | "https" => {}
        other => {
            return Err(ApiError::InvalidBaseUrl {
                reason: format!("unsupported scheme `{other}`"),
            })
        }
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(ApiError::InvalidBaseUrl {
            reason: "the address must not embed a username or password".to_owned(),
        });
    }
    if url.host_str().is_none() {
        return Err(ApiError::InvalidBaseUrl {
            reason: "the address has no host".to_owned(),
        });
    }
    if url.query().is_some() {
        return Err(ApiError::InvalidBaseUrl {
            reason: "the address must not contain a query string".to_owned(),
        });
    }
    if url.fragment().is_some() {
        return Err(ApiError::InvalidBaseUrl {
            reason: "the address must not contain a fragment".to_owned(),
        });
    }
    if !url.path().ends_with('/') {
        let path = format!("{}/", url.path());
        url.set_path(&path);
    }
    Ok(url)
}

/// Appends `segments` to the base URL's path, percent-encoding each one.
///
/// `path_segments_mut` encodes `/`, spaces and friends, so a server-supplied item id can never
/// escape its segment.
pub fn endpoint(base: &Url, segments: &[&str]) -> Result<Url, ApiError> {
    let mut url = base.clone();
    {
        let mut path = url
            .path_segments_mut()
            .map_err(|_| ApiError::InvalidBaseUrl {
                reason: "the address cannot be used as a base URL".to_owned(),
            })?;
        path.pop_if_empty();
        for segment in segments {
            path.push(segment);
        }
    }
    url.set_query(None);
    Ok(url)
}

/// Appends `pairs` as the query string. Leaves the URL untouched (no trailing `?`) when there
/// is nothing to add.
pub(crate) fn with_pairs(mut url: Url, pairs: &[(String, String)]) -> Url {
    if pairs.is_empty() {
        return url;
    }
    {
        let mut query = url.query_pairs_mut();
        for (key, value) in pairs {
            query.append_pair(key, value);
        }
    }
    url
}

/// `GET /System/Info/Public`.
pub fn system_info_public(base: &Url) -> Result<Url, ApiError> {
    endpoint(base, &["System", "Info", "Public"])
}

/// `GET /System/Ping`.
pub fn system_ping(base: &Url) -> Result<Url, ApiError> {
    endpoint(base, &["System", "Ping"])
}

/// `POST /Users/AuthenticateByName`.
pub fn authenticate_by_name(base: &Url) -> Result<Url, ApiError> {
    endpoint(base, &["Users", "AuthenticateByName"])
}

/// `GET /UserViews?userId=…` (modern) / `GET /Users/{userId}/Views` (legacy).
pub fn user_views(base: &Url, style: RouteStyle, user_id: &UserId) -> Result<Url, ApiError> {
    match style {
        RouteStyle::Modern => Ok(with_pairs(
            endpoint(base, &["UserViews"])?,
            &[(USER_ID_PARAM.to_owned(), user_id.to_string())],
        )),
        RouteStyle::Legacy => endpoint(base, &["Users", user_id.as_str(), "Views"]),
    }
}

/// `GET /Items?userId=…&…` (modern) / `GET /Users/{userId}/Items?…` (legacy).
pub fn items(
    base: &Url,
    style: RouteStyle,
    user_id: &UserId,
    query: &ItemsQuery,
) -> Result<Url, ApiError> {
    let pairs = query.to_pairs(user_id);
    match style {
        RouteStyle::Modern => Ok(with_pairs(endpoint(base, &["Items"])?, &pairs)),
        // The legacy form carries the user in the path; the `userId` pair is dropped so the
        // request shape matches what a 10.8 server expected.
        RouteStyle::Legacy => Ok(with_pairs(
            endpoint(base, &["Users", user_id.as_str(), "Items"])?,
            &without_user_param(pairs),
        )),
    }
}

/// `GET /Items/Latest` (modern) / `GET /Users/{userId}/Items/Latest` (legacy).
pub fn latest_items(
    base: &Url,
    style: RouteStyle,
    user_id: &UserId,
    parent_id: Option<&ItemId>,
    limit: Option<u32>,
) -> Result<Url, ApiError> {
    let mut pairs = vec![(USER_ID_PARAM.to_owned(), user_id.to_string())];
    if let Some(parent_id) = parent_id {
        pairs.push(("parentId".to_owned(), parent_id.to_string()));
    }
    if let Some(limit) = limit {
        pairs.push(("limit".to_owned(), limit.to_string()));
    }
    match style {
        RouteStyle::Modern => Ok(with_pairs(endpoint(base, &["Items", "Latest"])?, &pairs)),
        RouteStyle::Legacy => Ok(with_pairs(
            endpoint(base, &["Users", user_id.as_str(), "Items", "Latest"])?,
            &without_user_param(pairs),
        )),
    }
}

/// `GET /UserItems/Resume` (modern) / `GET /Users/{userId}/Items/Resume` (legacy).
pub fn resume_items(
    base: &Url,
    style: RouteStyle,
    user_id: &UserId,
    start_index: Option<u32>,
    limit: Option<u32>,
) -> Result<Url, ApiError> {
    let query = ItemsQuery {
        start_index,
        limit,
        ..ItemsQuery::default()
    };
    let pairs = query.to_pairs(user_id);
    match style {
        RouteStyle::Modern => Ok(with_pairs(
            endpoint(base, &["UserItems", "Resume"])?,
            &pairs,
        )),
        RouteStyle::Legacy => Ok(with_pairs(
            endpoint(base, &["Users", user_id.as_str(), "Items", "Resume"])?,
            &without_user_param(pairs),
        )),
    }
}

/// `GET /Items/{itemId}?userId=…` (modern) / `GET /Users/{userId}/Items/{itemId}` (legacy).
pub fn item_details(
    base: &Url,
    style: RouteStyle,
    user_id: &UserId,
    item_id: &ItemId,
) -> Result<Url, ApiError> {
    let pairs = [(USER_ID_PARAM.to_owned(), user_id.to_string())];
    match style {
        RouteStyle::Modern => Ok(with_pairs(
            endpoint(base, &["Items", item_id.as_str()])?,
            &pairs,
        )),
        RouteStyle::Legacy => endpoint(
            base,
            &["Users", user_id.as_str(), "Items", item_id.as_str()],
        ),
    }
}

/// `GET /Items/{itemId}/SpecialFeatures?userId=…`.
///
/// The legacy style keeps the modern path here: the 10.8 alias for special features was never
/// part of a stable contract, and every server that serves the legacy item paths also serves
/// this one.
pub fn special_features(base: &Url, user_id: &UserId, item_id: &ItemId) -> Result<Url, ApiError> {
    Ok(with_pairs(
        endpoint(base, &["Items", item_id.as_str(), "SpecialFeatures"])?,
        &[(USER_ID_PARAM.to_owned(), user_id.to_string())],
    ))
}

/// `POST|DELETE /UserFavoriteItems/{itemId}?userId=…` (modern) /
/// `POST|DELETE /Users/{userId}/FavoriteItems/{itemId}` (legacy).
pub fn favorite_item(
    base: &Url,
    style: RouteStyle,
    user_id: &UserId,
    item_id: &ItemId,
) -> Result<Url, ApiError> {
    let pairs = [(USER_ID_PARAM.to_owned(), user_id.to_string())];
    match style {
        RouteStyle::Modern => Ok(with_pairs(
            endpoint(base, &["UserFavoriteItems", item_id.as_str()])?,
            &pairs,
        )),
        RouteStyle::Legacy => endpoint(
            base,
            &["Users", user_id.as_str(), "FavoriteItems", item_id.as_str()],
        ),
    }
}

/// `POST|DELETE /UserPlayedItems/{itemId}?userId=…` (modern) /
/// `POST|DELETE /Users/{userId}/PlayedItems/{itemId}` (legacy).
pub fn played_item(
    base: &Url,
    style: RouteStyle,
    user_id: &UserId,
    item_id: &ItemId,
) -> Result<Url, ApiError> {
    let pairs = [(USER_ID_PARAM.to_owned(), user_id.to_string())];
    match style {
        RouteStyle::Modern => Ok(with_pairs(
            endpoint(base, &["UserPlayedItems", item_id.as_str()])?,
            &pairs,
        )),
        RouteStyle::Legacy => endpoint(
            base,
            &["Users", user_id.as_str(), "PlayedItems", item_id.as_str()],
        ),
    }
}

/// `POST /Items/{itemId}/PlaybackInfo`.
pub fn playback_info(base: &Url, item_id: &ItemId) -> Result<Url, ApiError> {
    endpoint(base, &["Items", item_id.as_str(), "PlaybackInfo"])
}

/// `POST /Sessions/Playing`.
pub fn sessions_playing(base: &Url) -> Result<Url, ApiError> {
    endpoint(base, &["Sessions", "Playing"])
}

/// `POST /Sessions/Playing/Progress`.
pub fn sessions_progress(base: &Url) -> Result<Url, ApiError> {
    endpoint(base, &["Sessions", "Playing", "Progress"])
}

/// `POST /Sessions/Playing/Stopped`.
pub fn sessions_stopped(base: &Url) -> Result<Url, ApiError> {
    endpoint(base, &["Sessions", "Playing", "Stopped"])
}

/// `GET /Items/{itemId}/Download`.
pub fn download(base: &Url, item_id: &ItemId) -> Result<Url, ApiError> {
    endpoint(base, &["Items", item_id.as_str(), "Download"])
}

/// `GET /Videos/{itemId}/stream` with the supplied `(key, value)` pairs.
pub fn video_stream(
    base: &Url,
    item_id: &ItemId,
    pairs: &[(String, String)],
) -> Result<Url, ApiError> {
    Ok(with_pairs(
        endpoint(base, &["Videos", item_id.as_str(), "stream"])?,
        pairs,
    ))
}

/// `GET /Videos/{itemId}/stream.{container}` with the supplied `(key, value)` pairs.
pub fn video_stream_container(
    base: &Url,
    item_id: &ItemId,
    container: &str,
    pairs: &[(String, String)],
) -> Result<Url, ApiError> {
    let segment = format!("stream.{container}");
    Ok(with_pairs(
        endpoint(base, &["Videos", item_id.as_str(), &segment])?,
        pairs,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base() -> Url {
        normalize_base_url("https://media.example.com/jellyfin").expect("base url")
    }

    fn user() -> UserId {
        UserId::new("user-1")
    }

    fn query_pairs(url: &Url) -> Vec<(String, String)> {
        url.query_pairs()
            .map(|(k, v)| (k.into_owned(), v.into_owned()))
            .collect()
    }

    #[test]
    fn base_url_validation() {
        assert_eq!(
            normalize_base_url("https://media.example.com")
                .unwrap()
                .as_str(),
            "https://media.example.com/"
        );
        assert_eq!(
            normalize_base_url("  media.example.com:8096/jellyfin  ")
                .unwrap()
                .as_str(),
            "http://media.example.com:8096/jellyfin/"
        );
        assert!(matches!(
            normalize_base_url("ftp://media.example.com"),
            Err(ApiError::InvalidBaseUrl { .. })
        ));
        assert!(matches!(
            normalize_base_url("https://user:pw@media.example.com"),
            Err(ApiError::InvalidBaseUrl { .. })
        ));
        assert!(matches!(
            normalize_base_url("https://media.example.com/?api_key=x"),
            Err(ApiError::InvalidBaseUrl { .. })
        ));
        assert!(matches!(
            normalize_base_url("https://media.example.com/#frag"),
            Err(ApiError::InvalidBaseUrl { .. })
        ));
        assert!(matches!(
            normalize_base_url("   "),
            Err(ApiError::InvalidBaseUrl { .. })
        ));
    }

    #[test]
    fn endpoints_keep_the_base_path_prefix() {
        assert_eq!(
            system_info_public(&base()).unwrap().as_str(),
            "https://media.example.com/jellyfin/System/Info/Public"
        );
        assert_eq!(
            system_ping(&base()).unwrap().as_str(),
            "https://media.example.com/jellyfin/System/Ping"
        );
        assert_eq!(
            authenticate_by_name(&base()).unwrap().as_str(),
            "https://media.example.com/jellyfin/Users/AuthenticateByName"
        );
    }

    #[test]
    fn path_segments_are_percent_encoded() {
        let url = item_details(
            &base(),
            RouteStyle::Modern,
            &user(),
            &ItemId::new("weird/id with space"),
        )
        .unwrap();
        assert_eq!(url.path(), "/jellyfin/Items/weird%2Fid%20with%20space");
        assert_eq!(query_pairs(&url), vec![("userId".into(), "user-1".into())]);
    }

    #[test]
    fn modern_and_legacy_item_paths() {
        let query = ItemsQuery {
            parent_id: Some(ItemId::new("lib-1")),
            include_item_types: vec!["Movie".into()],
            recursive: Some(true),
            ..ItemsQuery::default()
        };
        let modern = items(&base(), RouteStyle::Modern, &user(), &query).unwrap();
        assert_eq!(modern.path(), "/jellyfin/Items");
        assert_eq!(
            query_pairs(&modern),
            vec![
                ("userId".into(), "user-1".into()),
                ("parentId".into(), "lib-1".into()),
                ("includeItemTypes".into(), "Movie".into()),
                ("recursive".into(), "true".into()),
            ]
        );

        let legacy = items(&base(), RouteStyle::Legacy, &user(), &query).unwrap();
        assert_eq!(legacy.path(), "/jellyfin/Users/user-1/Items");
        assert!(!query_pairs(&legacy).iter().any(|(k, _)| k == "userId"));

        assert_eq!(
            user_views(&base(), RouteStyle::Modern, &user())
                .unwrap()
                .path(),
            "/jellyfin/UserViews"
        );
        assert_eq!(
            user_views(&base(), RouteStyle::Legacy, &user())
                .unwrap()
                .path(),
            "/jellyfin/Users/user-1/Views"
        );
        assert_eq!(
            latest_items(&base(), RouteStyle::Modern, &user(), None, Some(20))
                .unwrap()
                .path(),
            "/jellyfin/Items/Latest"
        );
        assert_eq!(
            latest_items(&base(), RouteStyle::Legacy, &user(), None, Some(20))
                .unwrap()
                .path(),
            "/jellyfin/Users/user-1/Items/Latest"
        );
        assert_eq!(
            resume_items(&base(), RouteStyle::Modern, &user(), Some(5), Some(10))
                .unwrap()
                .path(),
            "/jellyfin/UserItems/Resume"
        );
        assert_eq!(
            resume_items(&base(), RouteStyle::Legacy, &user(), Some(5), Some(10))
                .unwrap()
                .path(),
            "/jellyfin/Users/user-1/Items/Resume"
        );
        assert_eq!(
            favorite_item(&base(), RouteStyle::Modern, &user(), &ItemId::new("i"))
                .unwrap()
                .path(),
            "/jellyfin/UserFavoriteItems/i"
        );
        assert_eq!(
            favorite_item(&base(), RouteStyle::Legacy, &user(), &ItemId::new("i"))
                .unwrap()
                .path(),
            "/jellyfin/Users/user-1/FavoriteItems/i"
        );
        assert_eq!(
            played_item(&base(), RouteStyle::Modern, &user(), &ItemId::new("i"))
                .unwrap()
                .path(),
            "/jellyfin/UserPlayedItems/i"
        );
        assert_eq!(
            played_item(&base(), RouteStyle::Legacy, &user(), &ItemId::new("i"))
                .unwrap()
                .path(),
            "/jellyfin/Users/user-1/PlayedItems/i"
        );
        assert_eq!(
            special_features(&base(), &user(), &ItemId::new("i"))
                .unwrap()
                .path(),
            "/jellyfin/Items/i/SpecialFeatures"
        );
    }

    #[test]
    fn items_query_serialises_every_supported_parameter() {
        let query = ItemsQuery {
            parent_id: Some(ItemId::new("folder")),
            include_item_types: vec!["Episode".into(), "Movie".into()],
            recursive: Some(false),
            sort_by: vec!["DateCreated".into(), "SortName".into()],
            sort_order: Some(SortOrder::Descending),
            start_index: Some(40),
            limit: Some(20),
            fields: vec!["Overview".into(), "MediaSources".into()],
            search_term: Some("dune part two".into()),
            filters: vec!["IsUnplayed".into(), "IsFavorite".into()],
            is_favorite: Some(true),
            enable_user_data: Some(true),
        };
        let url = items(&base(), RouteStyle::Modern, &user(), &query).unwrap();
        assert_eq!(
            query_pairs(&url),
            vec![
                ("userId".into(), "user-1".into()),
                ("parentId".into(), "folder".into()),
                ("includeItemTypes".into(), "Episode,Movie".into()),
                ("recursive".into(), "false".into()),
                ("sortBy".into(), "DateCreated,SortName".into()),
                ("sortOrder".into(), "Descending".into()),
                ("startIndex".into(), "40".into()),
                ("limit".into(), "20".into()),
                ("fields".into(), "Overview,MediaSources".into()),
                ("searchTerm".into(), "dune part two".into()),
                ("filters".into(), "IsUnplayed,IsFavorite".into()),
                ("isFavorite".into(), "true".into()),
                ("enableUserData".into(), "true".into()),
            ]
        );
        // Spaces in a search term are encoded, not sent raw.
        assert!(url.as_str().contains("searchTerm=dune+part+two"));
    }

    #[test]
    fn empty_query_sends_only_the_user() {
        let url = items(&base(), RouteStyle::Modern, &user(), &ItemsQuery::default()).unwrap();
        assert_eq!(query_pairs(&url), vec![("userId".into(), "user-1".into())]);
    }

    #[test]
    fn query_helpers_compose() {
        let query = ItemsQuery::in_parent("lib")
            .page(20, 40)
            .with_sort("SortName", SortOrder::Ascending)
            .search("andor")
            .of_types(["Series"])
            .with_filter("IsUnplayed");
        assert_eq!(query.parent_id.as_ref().map(AsRef::as_ref), Some("lib"));
        assert_eq!(query.recursive, Some(false));
        assert_eq!(query.start_index, Some(20));
        assert_eq!(query.limit, Some(40));
        assert_eq!(query.sort_by, vec!["SortName".to_owned()]);
        assert_eq!(query.search_term.as_deref(), Some("andor"));
        assert_eq!(query.include_item_types, vec!["Series".to_owned()]);
        assert_eq!(query.filters, vec!["IsUnplayed".to_owned()]);
    }

    #[test]
    fn session_and_transport_paths() {
        let item = ItemId::new("item-9");
        assert_eq!(
            playback_info(&base(), &item).unwrap().path(),
            "/jellyfin/Items/item-9/PlaybackInfo"
        );
        assert_eq!(
            sessions_playing(&base()).unwrap().path(),
            "/jellyfin/Sessions/Playing"
        );
        assert_eq!(
            sessions_progress(&base()).unwrap().path(),
            "/jellyfin/Sessions/Playing/Progress"
        );
        assert_eq!(
            sessions_stopped(&base()).unwrap().path(),
            "/jellyfin/Sessions/Playing/Stopped"
        );
        assert_eq!(
            download(&base(), &item).unwrap().path(),
            "/jellyfin/Items/item-9/Download"
        );
        let stream = video_stream(&base(), &item, &[("static".into(), "true".into())]).unwrap();
        assert_eq!(stream.path(), "/jellyfin/Videos/item-9/stream");
        assert!(stream.as_str().ends_with("?static=true"));
        let container = video_stream_container(
            &base(),
            &item,
            "mkv",
            &[("mediaSourceId".into(), "src".into())],
        )
        .unwrap();
        assert_eq!(container.path(), "/jellyfin/Videos/item-9/stream.mkv");
    }
}
