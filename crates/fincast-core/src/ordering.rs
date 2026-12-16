//! Ordering, `--since` and `--limit` rules applied to a resolved plan.

use crate::date::Date;
use crate::model::{CollectionKind, Plan};

/// Play order for chronological collections.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Order {
    /// Oldest episode gets number 1 (default for feeds).
    #[default]
    Oldest,
    /// Newest episode gets number 1.
    Newest,
}

/// Options for [`arrange`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ArrangeOptions {
    /// Explicit `--order`; `None` means the collection's default.
    pub order: Option<Order>,
    /// Keep at most this many items.
    pub limit: Option<usize>,
    /// Drop items published before this date.
    pub since: Option<Date>,
}

/// Puts a plan's items into play order and applies the filters.
///
/// * Feeds (podcasts, channel uploads) are sorted by publication date. When
///   dates are missing the listing is taken to be newest-first, which is what
///   feeds and channel pages do. `limit` keeps the **most recent** items.
/// * Playlists keep their own order; `limit` keeps the **first** items.
///
/// Returns warnings for the user (things that could not be honoured).
pub fn arrange(plan: &mut Plan, options: &ArrangeOptions) -> Vec<String> {
    let mut warnings = Vec::new();
    let is_feed = plan.collection.kind == CollectionKind::Feed;

    if is_feed {
        let all_dated = plan.items.iter().all(|item| item.published.is_some());
        // Newest-first listing → oldest first.
        plan.items.reverse();
        if all_dated {
            // Stable: items published at the same instant keep feed order.
            plan.items.sort_by_key(|item| item.published);
        } else if plan.items.len() > 1 {
            warnings.push(
                "some items have no publication date; assuming the source lists newest first"
                    .to_owned(),
            );
        }
    } else if options.order.is_some() && plan.collection.kind == CollectionKind::Playlist {
        warnings
            .push("--order is ignored for playlists; they keep the playlist's order".to_owned());
    }

    if let Some(since) = options.since {
        let cutoff = since.to_unix();
        let undated = plan
            .items
            .iter()
            .filter(|item| item.published.is_none())
            .count();
        if undated > 0 {
            warnings.push(format!(
                "--since could not be applied to {undated} item(s) without a publication date; they are kept"
            ));
        }
        plan.items
            .retain(|item| item.published.is_none_or(|published| published >= cutoff));
    }

    if let Some(limit) = options.limit {
        if is_feed {
            let excess = plan.items.len().saturating_sub(limit);
            plan.items.drain(..excess);
        } else {
            plan.items.truncate(limit);
        }
    }

    if is_feed && options.order == Some(Order::Newest) {
        plan.items.reverse();
    }
    warnings
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{BackendKind, Collection, DrmStatus, Item, SourceKind};

    fn plan(kind: CollectionKind, items: &[(&str, Option<i64>)]) -> Plan {
        Plan {
            collection: Collection {
                id: "c".into(),
                title: "C".into(),
                author: None,
                kind,
                source: SourceKind::Other,
                url: "https://example.org".into(),
            },
            items: items
                .iter()
                .map(|(id, published)| Item {
                    id: (*id).into(),
                    title: (*id).into(),
                    author: None,
                    published: *published,
                    duration_secs: None,
                    description: None,
                    media_url: format!("https://example.org/{id}"),
                    page_url: None,
                    drm: DrmStatus::Unknown,
                })
                .collect(),
            backend: BackendKind::YtDlp,
        }
    }

    fn ids(plan: &Plan) -> Vec<&str> {
        plan.items.iter().map(|item| item.id.as_str()).collect()
    }

    const DAY: i64 = 86_400;

    /// A feed as published: newest first.
    fn feed() -> Plan {
        plan(
            CollectionKind::Feed,
            &[
                ("e5", Some(5 * DAY)),
                ("e4", Some(4 * DAY)),
                ("e3", Some(3 * DAY)),
                ("e2", Some(2 * DAY)),
                ("e1", Some(DAY)),
            ],
        )
    }

    #[test]
    fn feeds_default_to_oldest_first() {
        let mut plan = feed();
        assert!(arrange(&mut plan, &ArrangeOptions::default()).is_empty());
        assert_eq!(ids(&plan), ["e1", "e2", "e3", "e4", "e5"]);
    }

    #[test]
    fn feeds_are_sorted_even_when_listed_oddly() {
        let mut plan = plan(
            CollectionKind::Feed,
            &[("b", Some(2 * DAY)), ("c", Some(3 * DAY)), ("a", Some(DAY))],
        );
        arrange(&mut plan, &ArrangeOptions::default());
        assert_eq!(ids(&plan), ["a", "b", "c"]);
    }

    #[test]
    fn same_timestamp_keeps_feed_order_reversed() {
        let mut plan = plan(
            CollectionKind::Feed,
            &[("part2", Some(DAY)), ("part1", Some(DAY)), ("old", Some(0))],
        );
        arrange(&mut plan, &ArrangeOptions::default());
        assert_eq!(ids(&plan), ["old", "part1", "part2"]);
    }

    #[test]
    fn limit_keeps_the_most_recent_of_a_feed() {
        let mut plan = feed();
        arrange(
            &mut plan,
            &ArrangeOptions {
                limit: Some(2),
                ..Default::default()
            },
        );
        assert_eq!(ids(&plan), ["e4", "e5"]);
    }

    #[test]
    fn newest_order_reverses_after_limiting() {
        let mut plan = feed();
        let options = ArrangeOptions {
            order: Some(Order::Newest),
            limit: Some(3),
            since: None,
        };
        arrange(&mut plan, &options);
        assert_eq!(ids(&plan), ["e5", "e4", "e3"]);
    }

    #[test]
    fn since_filters_by_date_inclusive() {
        let mut plan = feed();
        let since = Date::from_unix(3 * DAY);
        arrange(
            &mut plan,
            &ArrangeOptions {
                since: Some(since),
                ..Default::default()
            },
        );
        assert_eq!(ids(&plan), ["e3", "e4", "e5"]);
    }

    #[test]
    fn undated_feed_is_reversed_with_a_warning() {
        let mut plan = plan(
            CollectionKind::Feed,
            &[("new", None), ("mid", None), ("old", None)],
        );
        let warnings = arrange(&mut plan, &ArrangeOptions::default());
        assert_eq!(ids(&plan), ["old", "mid", "new"]);
        assert_eq!(warnings.len(), 1);
    }

    #[test]
    fn since_keeps_undated_items_and_warns() {
        let mut plan = plan(
            CollectionKind::Playlist,
            &[("dated-old", Some(0)), ("undated", None)],
        );
        let since = Date::from_unix(10 * DAY);
        let warnings = arrange(
            &mut plan,
            &ArrangeOptions {
                since: Some(since),
                ..Default::default()
            },
        );
        assert_eq!(ids(&plan), ["undated"]);
        assert!(warnings[0].contains("--since"));
    }

    #[test]
    fn playlists_keep_their_order_and_limit_from_the_top() {
        let mut plan = plan(
            CollectionKind::Playlist,
            &[
                ("third", Some(3 * DAY)),
                ("first", Some(DAY)),
                ("second", Some(2 * DAY)),
            ],
        );
        let options = ArrangeOptions {
            order: Some(Order::Newest),
            limit: Some(2),
            since: None,
        };
        let warnings = arrange(&mut plan, &options);
        assert_eq!(ids(&plan), ["third", "first"]);
        assert!(warnings[0].contains("playlists"));
    }

    #[test]
    fn limit_larger_than_plan_is_fine() {
        let mut plan = feed();
        arrange(
            &mut plan,
            &ArrangeOptions {
                limit: Some(99),
                ..Default::default()
            },
        );
        assert_eq!(plan.items.len(), 5);
    }
}
