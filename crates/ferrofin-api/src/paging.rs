//! Paged result envelope and the "next page" helpers built on it.
//!
//! `BaseItemDtoQueryResult` reports `TotalRecordCount` and `StartIndex`, which is enough to
//! drive infinite scroll without re-deriving offsets in the UI:
//!
//! ```no_run
//! # use rustflix_ferrofin_api::{ItemsPage, ItemsQuery};
//! fn next(page: &ItemsPage, query: &ItemsQuery) -> Option<ItemsQuery> {
//!     page.next_page_query(query)
//! }
//! ```

use rustflix_domain::MediaItem;

use crate::endpoints::ItemsQuery;

/// One page of items plus the counters needed to ask for the following page.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ItemsPage {
    pub items: Vec<MediaItem>,
    /// `TotalRecordCount`; `None` when the server was asked not to count.
    pub total_record_count: Option<u32>,
    /// Index of the first item in `items`.
    pub start_index: u32,
    /// The `limit` that was requested, kept so the next page uses the same size.
    pub limit: Option<u32>,
}

impl ItemsPage {
    /// True when the server reports more items after this page.
    ///
    /// Returns `false` when the total is unknown: a caller that must not silently truncate
    /// should treat "unknown" as "keep going only while a full page came back", which is what
    /// [`Self::next_start_index`] does.
    pub fn has_more(&self) -> bool {
        match self.total_record_count {
            Some(total) => self.next_start_index().is_some_and(|next| next < total),
            None => false,
        }
    }

    /// Offset of the following page, or `None` when this page was short (or the total is
    /// reached), which means the caller has everything.
    pub fn next_start_index(&self) -> Option<u32> {
        let fetched = u32::try_from(self.items.len()).ok()?;
        if fetched == 0 {
            return None;
        }
        if let Some(limit) = self.limit {
            if fetched < limit {
                return None;
            }
        }
        let next = self.start_index.checked_add(fetched)?;
        if let Some(total) = self.total_record_count {
            if next >= total {
                return None;
            }
        }
        Some(next)
    }

    /// The query for the following page: the same filters, shifted offset.
    pub fn next_page_query(&self, query: &ItemsQuery) -> Option<ItemsQuery> {
        let start_index = self.next_start_index()?;
        Some(ItemsQuery {
            start_index: Some(start_index),
            limit: self.limit.or(query.limit),
            ..query.clone()
        })
    }

    /// True when nothing came back, so the UI can show an empty state instead of a blank row.
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }
}

#[cfg(test)]
mod tests {
    use rustflix_domain::MediaKind;

    use super::*;

    fn item(id: &str) -> MediaItem {
        MediaItem::new(id, id, MediaKind::Movie)
    }

    fn page(count: usize, start: u32, limit: u32, total: Option<u32>) -> ItemsPage {
        ItemsPage {
            items: (0..count).map(|i| item(&format!("i{i}"))).collect(),
            total_record_count: total,
            start_index: start,
            limit: Some(limit),
        }
    }

    #[test]
    fn next_page_is_derived_from_offset_and_total() {
        let first = page(20, 0, 20, Some(45));
        assert!(first.has_more());
        assert_eq!(first.next_start_index(), Some(20));
        assert_eq!(first.len(), 20);

        let second = page(20, 20, 20, Some(45));
        assert_eq!(second.next_start_index(), Some(40));

        let last = page(5, 40, 20, Some(45));
        assert!(!last.has_more());
        assert_eq!(last.next_start_index(), None);
    }

    #[test]
    fn short_page_and_empty_page_stop_paging() {
        assert_eq!(page(3, 0, 20, None).next_start_index(), None);
        assert_eq!(page(0, 40, 20, Some(100)).next_start_index(), None);
        assert_eq!(page(20, 0, 20, Some(20)).next_start_index(), None);
        assert!(page(0, 0, 20, Some(0)).is_empty());
    }

    #[test]
    fn full_page_with_unknown_total_keeps_going() {
        let unknown_total = page(20, 10, 20, None);
        assert_eq!(unknown_total.next_start_index(), Some(30));
        // "More" is only claimed when the server said so.
        assert!(!unknown_total.has_more());
    }

    #[test]
    fn next_page_query_keeps_filters_and_moves_the_offset() {
        let query = ItemsQuery::in_parent("lib").page(0, 20).search("dune");
        let next = page(20, 0, 20, Some(200))
            .next_page_query(&query)
            .expect("next page");
        assert_eq!(next.start_index, Some(20));
        assert_eq!(next.limit, Some(20));
        assert_eq!(next.parent_id, query.parent_id);
        assert_eq!(next.search_term, query.search_term);
        assert_eq!(next.recursive, query.recursive);
    }
}
