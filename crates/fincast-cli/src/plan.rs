//! `fincast plan`: resolve URLs and show what `convert` would do.

use fincast_core::ordering::arrange;
use fincast_core::{AudioProfile, CollectionKind, Plan};
use futures_util::StreamExt;

use crate::args::PlanArgs;
use crate::config::Config;
use crate::context::{Session, arrange_options, collect_urls, take_followed};
use crate::outcome::Outcome;

pub async fn run(mut args: PlanArgs, config: &Config) -> anyhow::Result<Outcome> {
    take_followed(&mut args.select)?;
    let urls = collect_urls(&args.select)?;
    let options = arrange_options(&args.select)?;
    let session = Session::new(config, &args.select, None)?;

    let mut outcome = Outcome::default();
    let mut plans = Vec::new();
    // Several links are looked up at the same time; the results keep the
    // order the links were given in.
    let mut lookups = std::pin::pin!(session.resolve_all(&urls, |_| {}));
    while let Some((url, result)) = lookups.next().await {
        for note in session.take_notes() {
            eprintln!("{note}");
        }
        match result {
            Ok(mut plan) => {
                for warning in arrange(&mut plan, &options) {
                    eprintln!("warning: {}: {warning}", plan.collection.title);
                }
                outcome.succeeded += 1;
                plans.push(plan);
            }
            Err(error) => {
                if let Some(stop) = session.stop_for(&error) {
                    return Err(stop);
                }
                eprintln!("error: {url}: {error}");
                outcome.fail(url.clone(), error);
            }
        }
    }

    if args.json {
        println!("{}", serde_json::to_string_pretty(&plans)?);
    } else {
        for plan in &plans {
            print!("{}", render(plan));
        }
    }
    Ok(outcome)
}

fn kind_name(kind: CollectionKind) -> &'static str {
    match kind {
        CollectionKind::Feed => "feed, oldest first unless --order newest",
        CollectionKind::Playlist => "playlist order",
        CollectionKind::Single => "single item",
    }
}

/// `h:mm:ss` or `m:ss`.
pub fn format_duration(seconds: f64) -> String {
    let total = seconds.round().max(0.0) as u64;
    let (hours, minutes, secs) = (total / 3600, total % 3600 / 60, total % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{secs:02}")
    } else {
        format!("{minutes}:{secs:02}")
    }
}

fn render(plan: &Plan) -> String {
    let collection = &plan.collection;
    let mut text = format!(
        "{}\n  {} item(s), {}; resolved by {}; default profile {}\n",
        collection.title,
        plan.items.len(),
        kind_name(collection.kind),
        plan.backend,
        AudioProfile::default_for(collection.source),
    );
    if !plan.items.is_empty() {
        text.push_str("    #  Date        Length    Title\n");
    }
    for (position, item) in plan.items.iter().enumerate() {
        let date = item
            .published_date()
            .map(|date| date.to_string())
            .unwrap_or_else(|| "-".into());
        let length = item
            .duration_secs
            .map(format_duration)
            .unwrap_or_else(|| "-".into());
        text.push_str(&format!(
            "  {:>3}  {date:<10}  {length:>8}  {}\n",
            position + 1,
            item.title
        ));
    }
    text.push('\n');
    text
}

#[cfg(test)]
mod tests {
    use fincast_core::{BackendKind, Collection, DrmStatus, Item, SourceKind};

    use super::*;

    #[test]
    fn formats_durations() {
        let cases = [
            (0.0, "0:00"),
            (3.4, "0:03"),
            (59.6, "1:00"),
            (605.0, "10:05"),
            (3600.0, "1:00:00"),
            (9015.0, "2:30:15"),
        ];
        for (seconds, expected) in cases {
            assert_eq!(format_duration(seconds), expected);
        }
    }

    #[test]
    fn renders_a_table() {
        let plan = Plan {
            collection: Collection {
                id: "feed:x".into(),
                title: "The Show".into(),
                author: None,
                kind: CollectionKind::Feed,
                source: SourceKind::Other,
                url: "https://example.org/feed.xml".into(),
            },
            items: vec![Item {
                id: "a".into(),
                title: "Episode 1".into(),
                author: None,
                published: Some(1_704_088_800),
                duration_secs: Some(1805.0),
                description: None,
                media_url: "https://example.org/a.mp3".into(),
                page_url: None,
                drm: DrmStatus::Unknown,
            }],
            backend: BackendKind::YtDlp,
        };
        let text = render(&plan);
        assert!(text.starts_with("The Show\n  1 item(s), feed"), "{text}");
        assert!(
            text.contains("resolved by yt-dlp; default profile speech"),
            "{text}"
        );
        assert!(
            text.contains("    1  2024-01-01     30:05  Episode 1\n"),
            "{text}"
        );
    }
}
