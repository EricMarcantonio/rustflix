//! Artwork URL construction (`GET /Items/{itemId}/Images/{imageType}/{imageIndex}`).
//!
//! The server serves images with no authentication requirement, and the `tag` query parameter
//! makes a URL immutable for a given version of the artwork, so the URLs built here are safe
//! to hand to an image cache, a Dioxus `<img>` source or a download queue. No token is ever
//! added to an image URL.

use url::Url;

use rustflix_domain::{ImageKind, ItemId};

use crate::endpoints;
use crate::error::ApiError;

/// One artwork request. `index` is only meaningful for kinds with multiple images
/// (`Backdrop`), where it selects which one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImageRequest {
    pub item_id: ItemId,
    pub kind: ImageKind,
    pub index: u32,
    pub tag: Option<String>,
    pub max_width: Option<u32>,
    pub max_height: Option<u32>,
    /// JPEG/WebP quality, `0..=100`.
    pub quality: Option<u8>,
    pub format: Option<String>,
}

impl ImageRequest {
    pub fn new(item_id: impl Into<ItemId>, kind: ImageKind) -> Self {
        Self {
            item_id: item_id.into(),
            kind,
            index: 0,
            tag: None,
            max_width: None,
            max_height: None,
            quality: None,
            format: None,
        }
    }

    pub fn primary(item_id: impl Into<ItemId>) -> Self {
        Self::new(item_id, ImageKind::Primary)
    }

    pub fn backdrop(item_id: impl Into<ItemId>, index: u32) -> Self {
        Self {
            index,
            ..Self::new(item_id, ImageKind::Backdrop)
        }
    }

    pub fn with_tag(mut self, tag: impl Into<String>) -> Self {
        self.tag = Some(tag.into());
        self
    }

    /// Caps one dimension; the server keeps the aspect ratio.
    pub fn max_width(mut self, width: u32) -> Self {
        self.max_width = Some(width);
        self
    }

    pub fn max_height(mut self, height: u32) -> Self {
        self.max_height = Some(height);
        self
    }

    /// `quality` is clamped to `0..=100`, the range the contract accepts; the server rejects
    /// anything above 100 rather than treating it as a hint.
    pub fn quality(mut self, quality: u8) -> Self {
        self.quality = Some(quality.min(100));
        self
    }

    pub fn format(mut self, format: impl Into<String>) -> Self {
        self.format = Some(format.into());
        self
    }
}

/// Builds the absolute image URL for `request` against the server `base`.
pub fn image_url(base: &Url, request: &ImageRequest) -> Result<Url, ApiError> {
    let index = request.index.to_string();
    let segments = [
        "Items",
        request.item_id.as_str(),
        "Images",
        request.kind.as_str(),
        index.as_str(),
    ];
    let url = endpoints::endpoint(base, &segments)?;
    let mut pairs: Vec<(String, String)> = Vec::new();
    if let Some(tag) = request.tag.as_deref().filter(|tag| !tag.is_empty()) {
        pairs.push(("tag".to_owned(), tag.to_owned()));
    }
    if let Some(max_width) = request.max_width {
        pairs.push(("maxWidth".to_owned(), max_width.to_string()));
    }
    if let Some(max_height) = request.max_height {
        pairs.push(("maxHeight".to_owned(), max_height.to_string()));
    }
    if let Some(quality) = request.quality {
        pairs.push(("quality".to_owned(), quality.to_string()));
    }
    if let Some(format) = request
        .format
        .as_deref()
        .filter(|format| !format.is_empty())
    {
        pairs.push(("format".to_owned(), format.to_owned()));
    }
    Ok(endpoints::with_pairs(url, &pairs))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::endpoints::normalize_base_url;

    fn base() -> Url {
        normalize_base_url("https://media.example.com").expect("base")
    }

    #[test]
    fn primary_image_url_is_plain_when_nothing_is_requested() {
        let url = image_url(&base(), &ImageRequest::primary("abc")).unwrap();
        assert_eq!(
            url.as_str(),
            "https://media.example.com/Items/abc/Images/Primary/0"
        );
    }

    #[test]
    fn query_parameters_are_appended_and_encoded() {
        let request = ImageRequest::backdrop("item id", 2)
            .with_tag("tag+/= with space")
            .max_width(640)
            .max_height(360)
            .quality(90)
            .format("webp");
        let url = image_url(&base(), &request).unwrap();
        assert_eq!(url.path(), "/Items/item%20id/Images/Backdrop/2");
        let pairs: Vec<(String, String)> = url
            .query_pairs()
            .map(|(k, v)| (k.into_owned(), v.into_owned()))
            .collect();
        assert_eq!(
            pairs,
            vec![
                ("tag".into(), "tag+/= with space".into()),
                ("maxWidth".into(), "640".into()),
                ("maxHeight".into(), "360".into()),
                ("quality".into(), "90".into()),
                ("format".into(), "webp".into()),
            ]
        );
        // Round-trips exactly, so an immutable tagged URL can drive the artwork cache.
        assert!(url.as_str().contains("tag=tag%2B%2F%3D+with+space"));
    }

    #[test]
    fn empty_optional_values_are_omitted_and_quality_is_clamped() {
        let request = ImageRequest::new("x", ImageKind::Logo)
            .with_tag("")
            .format("")
            .quality(250);
        assert_eq!(request.quality, Some(100));
        let url = image_url(&base(), &request).unwrap();
        assert_eq!(url.path(), "/Items/x/Images/Logo/0");
        assert_eq!(url.query(), Some("quality=100"));
    }

    #[test]
    fn image_urls_carry_no_credentials() {
        let url = image_url(&base(), &ImageRequest::primary("abc")).unwrap();
        assert!(!url.as_str().contains("api_key"));
        assert!(!url.as_str().contains("Token"));
    }
}
