//! `fincast convert`: the full pipeline, one item at a time, in play order.

use std::path::{Path, PathBuf};
use std::time::Duration;

use fincast_core::ordering::{ArrangeOptions, Order, arrange};
use fincast_core::pipeline::{DeviceNamer, Id3v23Tagger};
use fincast_core::{
    AudioProfile, BackendKind, Collection, CollectionKind, DrmStatus, Error, Item, Manifest,
    ManifestItem, Namer, Plan, Result, Sink, Tagger, TrackTags, TranscodeRequest, Transcoder,
    Unsupported, naming,
};

use futures_util::StreamExt;

use crate::args::ConvertArgs;
use crate::config::Config;
use crate::context::{
    COOKIES_PREFIX, Session, arrange_options, collect_urls, now_unix, take_followed,
};
use crate::outcome::Outcome;
use crate::pick;
use crate::progress::Progress;
use crate::record::{RecordSetup, TRACKS_PREFIX, Tracks};
use crate::sink::{DirSink, open_folder, save_manifest};

/// How many episodes of a podcast `--pick` lists when neither `--limit` nor
/// `--since` says: the latest ones.
const PICK_LATEST: usize = 10;

/// Settings that apply to every URL of one run.
struct Job<'a> {
    session: &'a Session,
    transcoder: &'a dyn Transcoder,
    sink: &'a dyn Sink,
    namer: &'a dyn Namer,
    tagger: &'a dyn Tagger,
    output: &'a Path,
    profile: Option<AudioProfile>,
    normalize: bool,
    split_minutes: Option<u32>,
    collection: Option<&'a str>,
    force: bool,
    progress: &'a Progress,
}

pub async fn run(mut args: ConvertArgs, config: &Config) -> anyhow::Result<Outcome> {
    take_followed(&mut args.select)?;
    let urls = collect_urls(&args.select)?;
    let options = arrange_options(&args.select)?;
    let profile = match (args.profile, &config.profile) {
        (Some(profile), _) => Some(profile.into()),
        (None, Some(name)) => Some(name.parse::<AudioProfile>()?),
        (None, None) => None,
    };
    if args.normalize && profile == Some(AudioProfile::Source) {
        anyhow::bail!(
            "--normalize re-encodes the audio, which the source profile avoids; pick --profile speech or music"
        );
    }
    if args.pick {
        pick::ready()?;
    }
    let output = args.output.clone().unwrap_or_else(|| config.output_dir());
    let progress = Progress::new();
    let recording = RecordSetup {
        silence: Duration::from_secs(u64::from(args.record.silence)),
        max_length: Duration::from_secs(u64::from(args.record.max_minutes) * 60),
        listen: args.record.listen,
        browser: args
            .record
            .browser
            .clone()
            .or_else(|| config.browser.clone()),
        keep_profile: args.record.keep_profile,
        tracks: args.record.tracks,
        track_gap: Duration::from_secs_f32(args.record.track_gap),
        progress: progress.clone(),
    };
    let session = match Session::new(config, &args.select, Some(recording)) {
        Ok(session) => session,
        Err(error) => {
            progress.finish();
            return Err(error);
        }
    };
    let transcoder = session.tools.ffmpeg_in(session.work.path());
    let sink = DirSink::new(&output);
    let job = Job {
        session: &session,
        transcoder: &transcoder,
        sink: &sink,
        namer: &DeviceNamer,
        tagger: &Id3v23Tagger,
        output: &output,
        profile,
        normalize: args.normalize,
        split_minutes: args.split,
        collection: args.collection.as_deref(),
        force: args.force,
        progress: &progress,
    };

    let mut outcome = Outcome::default();
    let (mut converted, mut already) = (0u32, 0u32);
    let mut tally = |result: Result<(u32, u32)>, url: &str, outcome: &mut Outcome| match result {
        Ok((new, skipped)) => {
            converted += new;
            already += skipped;
        }
        Err(error) => {
            progress.line(format!("FAILED  {url}: {error}"));
            outcome.fail(url.to_owned(), error);
        }
    };
    if args.pick {
        // Everything is looked up first, so that the list holds every show.
        let picked = match job.pick(&urls, &options, &mut outcome).await {
            Ok(picked) => picked,
            Err(error) => {
                progress.finish();
                return Err(error);
            }
        };
        let Some(picked) = picked else {
            progress.finish();
            println!("Nothing picked, nothing downloaded.");
            return Ok(outcome);
        };
        for (url, plan) in picked {
            let result = job.convert_plan(plan, &mut outcome).await;
            if let Some(stop) = result.as_ref().err().and_then(|e| session.stop_for(e)) {
                progress.finish();
                return Err(stop);
            }
            tally(result, &url, &mut outcome);
        }
    } else {
        for url in &urls {
            progress.status(format!("resolving {url}"));
            let resolved = session.resolve(url).await;
            for note in session.take_notes() {
                progress.line(note);
            }
            let mut plan = match resolved {
                Ok(plan) => plan,
                Err(error) => {
                    if let Some(stop) = session.stop_for(&error) {
                        progress.finish();
                        return Err(stop);
                    }
                    progress.line(format!("FAILED  {url}: {error}"));
                    outcome.fail(url.clone(), error);
                    continue;
                }
            };
            for warning in arrange(&mut plan, &options) {
                progress.line(format!("warning: {}: {warning}", plan.collection.title));
            }
            let result = match session.track_recorder() {
                // The page is recorded as it plays on; every song is converted
                // when it is over.
                Some(recorder) => {
                    progress.line(format!("{url}: recording song after song"));
                    match recorder.start_tracks(&plan, url) {
                        Ok(tracks) => job.convert_tracks(tracks, url, &mut outcome).await,
                        Err(error) => Err(error),
                    }
                }
                None => job.convert_plan(plan, &mut outcome).await,
            };
            if let Some(stop) = result.as_ref().err().and_then(|e| session.stop_for(e)) {
                progress.finish();
                return Err(stop);
            }
            tally(result, url, &mut outcome);
        }
    }
    progress.finish();

    let failed = outcome.failures.len();
    println!(
        "Converted {converted}, already there {already}, failed {failed}. Output: {}",
        output.display()
    );
    if failed > 0 {
        println!("Failures:");
        for (what, error) in &outcome.failures {
            println!("  {what}: {error}");
        }
    }
    Ok(outcome)
}

/// The folder of one collection, opened for adding to it.
struct Folder {
    collection: Collection,
    name: String,
    path: PathBuf,
    manifest: Manifest,
    request: TranscodeRequest,
}

impl Job<'_> {
    /// `--pick`: looks up every link, lists what is not in the output folder
    /// yet and lets the user choose. Returns the plans cut down to what was
    /// chosen, or `None` when the user left the list without choosing.
    async fn pick(
        &self,
        urls: &[String],
        options: &ArrangeOptions,
        outcome: &mut Outcome,
    ) -> anyhow::Result<Option<Vec<(String, Plan)>>> {
        // A link, its plan, and the plan's items in the order they are listed.
        let mut listed: Vec<(String, Plan, Vec<usize>)> = Vec::new();
        let (mut already, mut shortened) = (0usize, false);
        // Several links are looked up at the same time; the list keeps the
        // order the links were given in.
        let total = urls.len();
        let waiting = |done: usize| {
            self.progress.status(format!(
                "looking up what there is to pick from: {done} of {total} links done"
            ));
        };
        waiting(0);
        let mut lookups = std::pin::pin!(self.session.resolve_all(urls, waiting));
        while let Some((url, result)) = lookups.next().await {
            for note in self.session.take_notes() {
                self.progress.line(note);
            }
            let mut plan = match result {
                Ok(plan) => plan,
                Err(error) => {
                    if let Some(stop) = self.session.stop_for(&error) {
                        return Err(stop);
                    }
                    self.progress.line(format!("FAILED  {url}: {error}"));
                    outcome.fail(url.clone(), error);
                    continue;
                }
            };
            let is_feed = plan.collection.kind == CollectionKind::Feed;
            let mut options = *options;
            if is_feed && options.limit.is_none() && options.since.is_none() {
                options.limit = Some(PICK_LATEST);
                shortened |= plan.items.len() > PICK_LATEST;
            }
            for warning in arrange(&mut plan, &options) {
                self.progress
                    .line(format!("warning: {}: {warning}", plan.collection.title));
            }
            if !self.force {
                let folder = self.open(plan.collection.clone())?;
                let before = plan.items.len();
                plan.items
                    .retain(|item| !folder.manifest.contains(&item.id));
                already += before - plan.items.len();
            }
            if plan.items.is_empty() {
                continue;
            }
            // A podcast is listed with its latest episode on top, whatever
            // order the files get.
            let mut order: Vec<usize> = (0..plan.items.len()).collect();
            if is_feed && options.order != Some(Order::Newest) {
                order.reverse();
            }
            listed.push((url.clone(), plan, order));
        }
        if shortened {
            self.progress.line(format!(
                "Listing the {PICK_LATEST} latest episodes of each podcast; --limit or --since list more or fewer."
            ));
        }
        match already {
            0 => {}
            1 => self
                .progress
                .line("1 episode is in the output folder already and is not listed.".to_owned()),
            _ => self.progress.line(format!(
                "{already} episodes are in the output folder already and are not listed."
            )),
        }
        if listed.is_empty() {
            self.progress
                .line("There is nothing new to pick from.".to_owned());
            return Ok(Some(Vec::new()));
        }

        let groups = listed
            .iter()
            .map(|(_, plan, order)| pick::Group {
                title: plan.collection.title.clone(),
                episodes: order
                    .iter()
                    .map(|&position| {
                        let item = &plan.items[position];
                        pick::Episode {
                            title: item.title.clone(),
                            date: item.published_date().map(|date| date.to_string()),
                            seconds: item.duration_secs,
                            description: item.description.clone(),
                            picked: false,
                        }
                    })
                    .collect(),
            })
            .collect();
        let Some(picked) = self
            .progress
            .pause(|| pick::choose(groups, pick::EPISODES))?
        else {
            return Ok(None);
        };

        let total: usize = listed.iter().map(|(_, plan, _)| plan.items.len()).sum();
        let mut plans = Vec::new();
        for ((url, mut plan, order), picked) in listed.into_iter().zip(picked) {
            let mut keep = vec![false; plan.items.len()];
            for (position, on) in order.into_iter().zip(picked) {
                keep[position] = on;
            }
            let mut keep = keep.into_iter();
            plan.items.retain(|_| keep.next().unwrap_or(false));
            if !plan.items.is_empty() {
                plans.push((url, plan));
            }
        }
        let chosen: usize = plans.iter().map(|(_, plan)| plan.items.len()).sum();
        if chosen == 0 {
            return Ok(None);
        }
        self.progress
            .line(format!("Picked {chosen} of the {total} listed."));
        Ok(Some(plans))
    }

    /// Opens the folder `collection` goes to, creating it when it is new.
    fn open(&self, mut collection: Collection) -> Result<Folder> {
        if let Some(name) = self.collection {
            collection.id = format!("custom:{}", name.trim().to_lowercase());
            collection.title = name.trim().to_owned();
            collection.author = None;
        }
        let profile = self
            .profile
            .unwrap_or_else(|| AudioProfile::default_for(collection.source));
        let (name, manifest) = open_folder(self.output, &collection, self.namer)?;
        Ok(Folder {
            path: self.output.join(&name),
            collection,
            name,
            manifest,
            request: TranscodeRequest {
                profile,
                normalize: self.normalize,
                split_minutes: self.split_minutes,
            },
        })
    }

    /// Converts every new item of one plan. Returns (converted, already there).
    async fn convert_plan(&self, plan: Plan, outcome: &mut Outcome) -> Result<(u32, u32)> {
        let Plan {
            collection, items, ..
        } = plan;
        let mut folder = self.open(collection)?;
        let pending: Vec<&Item> = items
            .iter()
            .filter(|item| self.force || !folder.manifest.contains(&item.id))
            .collect();
        let already = (items.len() - pending.len()) as u32;
        outcome.succeeded += already;

        let brand_new = pending
            .iter()
            .filter(|item| !folder.manifest.contains(&item.id))
            .count() as u32;
        let total = folder.manifest.last_index() + brand_new;
        self.progress.line(format!(
            "{}: {} to convert, {already} already there (profile {})",
            folder.name,
            pending.len(),
            folder.request.profile
        ));
        if items.is_empty() {
            self.progress
                .line("  nothing to convert: the source lists no items".to_owned());
        }

        let newest_before = folder.manifest.newest_published();
        let mut warned_out_of_order = false;
        let mut converted = 0;
        for (position, item) in pending.iter().enumerate() {
            let label = format!("[{}/{}]", position + 1, pending.len());
            let is_feed = folder.collection.kind == CollectionKind::Feed;
            let older_than_existing = matches!((newest_before, item.published), (Some(newest), Some(published)) if published < newest);
            if is_feed
                && older_than_existing
                && !folder.manifest.contains(&item.id)
                && !warned_out_of_order
            {
                warned_out_of_order = true;
                self.progress.line(
                    "  warning: adding items older than ones already in this folder; they are numbered \
                     after them. Convert into a fresh output folder for strict order"
                        .to_owned(),
                );
            }
            if self
                .add(&mut folder, item, &label, Some(total), outcome)
                .await?
            {
                converted += 1;
            }
        }
        Ok((converted, already))
    }

    /// Converts the songs of a page that is being recorded (`--tracks`),
    /// each as soon as it is over, while the recording goes on. Returns
    /// (converted, already there).
    async fn convert_tracks(
        &self,
        mut tracks: Tracks,
        url: &str,
        outcome: &mut Outcome,
    ) -> Result<(u32, u32)> {
        // The folder is made when there is a first song to put into it.
        let mut folder = None;
        let (mut converted, mut already) = (0u32, 0u32);
        let mut number = 0u32;
        while let Some(song) = tracks.next_song() {
            number += 1;
            let folder = match &mut folder {
                Some(folder) => folder,
                empty => {
                    let opened = self.open(tracks.collection().clone())?;
                    self.progress.line(format!(
                        "{}: every song is added when it is over (profile {})",
                        opened.name, opened.request.profile
                    ));
                    empty.insert(opened)
                }
            };
            if !self.force && folder.manifest.contains(&song.id) {
                self.progress
                    .line(format!("  [{number}] already there  {}", song.title));
                tracks.discard(&song);
                already += 1;
                outcome.succeeded += 1;
                continue;
            }
            // How many songs there will be is not known while they play.
            if self
                .add(folder, &song, &format!("[{number}]"), None, outcome)
                .await?
            {
                converted += 1;
            }
        }
        match tracks.finish() {
            Ok(lines) => {
                for line in lines {
                    self.progress.line(line);
                }
            }
            // The songs that were complete before it failed are kept.
            Err(error) => {
                self.progress.line(format!("FAILED  {url}: {error}"));
                outcome.fail(url.to_owned(), error);
            }
        }
        Ok((converted, already))
    }

    /// Converts one item into `folder` and notes it there. Returns whether
    /// that worked; a failure is noted in `outcome`. `total` is the number
    /// of items the folder will have, when that is known.
    async fn add(
        &self,
        folder: &mut Folder,
        item: &Item,
        label: &str,
        total: Option<u32>,
        outcome: &mut Outcome,
    ) -> Result<bool> {
        let previous = folder
            .manifest
            .items
            .iter()
            .find(|existing| existing.id == item.id)
            .cloned();
        // Number 0 marks an item whose files were removed from the folder:
        // converted again (--force), it goes to the end.
        let index = previous
            .as_ref()
            .filter(|existing| existing.index > 0)
            .map_or_else(
                || folder.manifest.last_index() + 1,
                |existing| existing.index,
            );

        self.progress.status(format!("{label} {}", item.title));
        let added = match self.convert_item(item, folder, index, total).await {
            Ok((files, backend)) => {
                if let Some(previous) = previous {
                    // --force: drop files from the earlier run that were not overwritten.
                    // The names come from the folder's manifest, a file anyone
                    // could have edited: only plain file names are followed.
                    for stale in previous
                        .files
                        .iter()
                        .filter(|file| !files.contains(file) && crate::sync::safe_name(file))
                    {
                        let _ = std::fs::remove_file(folder.path.join(stale));
                    }
                }
                for file in &files {
                    self.progress
                        .line(format!("  {label} ok      {file}  ({backend})"));
                }
                folder.manifest.record(ManifestItem {
                    id: item.id.clone(),
                    index,
                    title: item.title.clone(),
                    files,
                    published: item.published,
                    source_url: Some(item.source_url().to_owned()),
                    backend,
                    converted_at: Some(now_unix()),
                });
                // Save after every item so an interrupted run resumes where it stopped.
                save_manifest(&folder.path, &folder.manifest)?;
                outcome.succeeded += 1;
                true
            }
            // Without the tool the next item fails the same way.
            Err(error) if error.stops_the_run() => {
                self.clear_scratch();
                return Err(error);
            }
            Err(error) => {
                self.progress
                    .line(format!("  {label} FAILED  {}: {error}", item.title));
                outcome.fail(item.title.clone(), error);
                false
            }
        };
        self.clear_scratch();
        Ok(added)
    }

    async fn convert_item(
        &self,
        item: &Item,
        folder: &Folder,
        index: u32,
        total: Option<u32>,
    ) -> Result<(Vec<String>, BackendKind)> {
        if item.drm == DrmStatus::Protected {
            return Err(Unsupported::Drm(
                "this item is DRM-protected. fincast never circumvents DRM, so it can't be converted".to_owned(),
            )
            .into());
        }
        let (media, backend) = self.session.router.acquire(item).await?;
        let parts = self.transcoder.transcode(&media, &folder.request).await?;
        let part_total = parts.len() as u32;
        let collection = &folder.collection;
        let width = naming::index_width(total.unwrap_or(index).max(index));
        let artist = item
            .author
            .clone()
            .or_else(|| collection.author.clone())
            .unwrap_or_else(|| collection.title.clone());

        let mut files = Vec::with_capacity(parts.len());
        for (number, part) in (1u32..).zip(&parts) {
            let part_of = (part_total > 1).then_some((number, part_total));
            let title = match part_of {
                Some((number, total)) => format!("{} (part {number} of {total})", item.title),
                None => item.title.clone(),
            };
            let tags = TrackTags {
                title,
                artist: Some(artist.clone()),
                album: Some(collection.title.clone()),
                track: Some(index),
                total_tracks: total.map(|total| total.max(index)),
                date: item.published_date(),
                source_url: Some(item.source_url().to_owned()),
                cover: None,
            };
            let file = self.namer.file(index, width, &item.title, part_of);
            let tag = self.tagger.encode(&tags)?;
            self.sink.store(&folder.name, &file, &tag, part).await?;
            files.push(file);
        }
        if files.is_empty() {
            return Err(Error::Tool("the transcoder produced no audio".to_owned()));
        }
        Ok((files, backend))
    }

    /// Removes downloads and intermediate files of the item just handled.
    fn clear_scratch(&self) {
        let Ok(entries) = std::fs::read_dir(self.session.work.path()) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name();
            let name = name.to_string_lossy();
            // Cookies are needed by yt-dlp for the next item, and the songs
            // of a recording wait in their folder for their turn.
            // And the note that this run is using the folder stays.
            if name.starts_with(COOKIES_PREFIX)
                || name.starts_with(TRACKS_PREFIX)
                || name == crate::clean::IN_USE
            {
                continue;
            }
            let _ = if path.is_dir() {
                std::fs::remove_dir_all(&path)
            } else {
                std::fs::remove_file(&path)
            };
        }
    }
}
