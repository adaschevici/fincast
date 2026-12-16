//! Command line definition.

use std::path::PathBuf;

use clap::{ArgAction, Args, Parser, Subcommand, ValueEnum, ValueHint};
use clap_complete::Shell;
use fincast_core::{AudioProfile, BackendChoice, Order};

use crate::config::ToolsMode;
use crate::examples;
use crate::login::Site;

/// Turn podcasts, YouTube and LinkedIn videos into ordered, tagged MP3
/// folders for a Shokz OpenSwim Pro.
///
/// For personal offline listening of content you have the right to access.
/// fincast never circumvents DRM and never works around sign-in or bot checks.
#[derive(Debug, Parser)]
#[command(
    name = "fincast",
    version,
    propagate_version = true,
    arg_required_else_help = true,
    after_help = examples::first_steps()
)]
pub struct Cli {
    /// More logging on stderr (-v: info, -vv: debug).
    #[arg(short, long, action = ArgAction::Count, global = true)]
    pub verbose: u8,

    /// Where yt-dlp, ffmpeg and Deno run: installed on this computer (`host`,
    /// the default), or inside a container image that fincast builds itself
    /// (`container`; needs Docker or Podman, nothing else).
    #[arg(
        long,
        value_enum,
        global = true,
        env = "FINCAST_TOOLS",
        value_name = "WHERE"
    )]
    pub tools: Option<ToolsMode>,

    #[command(subcommand)]
    pub command: Command,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Dry run: show what the URLs resolve to, in play order.
    #[command(after_help = examples::help("plan"))]
    Plan(PlanArgs),
    /// Download, convert to MP3, tag and name into an output folder.
    #[command(after_help = examples::help("convert"))]
    Convert(ConvertArgs),
    /// Play YouTube or LinkedIn videos in fincast's own browser and record
    /// them in real time, instead of downloading (macOS; no cookies involved).
    /// The same as `convert --backend record`.
    #[command(after_help = examples::help("record"))]
    Record(ConvertArgs),
    /// Make the device hold what the output folder holds, in play order.
    #[command(after_help = examples::help("sync"))]
    Sync(SyncArgs),
    /// Show the output folder in play order, and how the device compares.
    #[command(visible_alias = "ls", after_help = examples::help("list"))]
    List(ListArgs),
    /// Change the play order: move a folder or a file to a new position.
    #[command(name = "move", visible_alias = "mv", after_help = examples::help("move"))]
    Move(MoveArgs),
    /// Give a folder a new name (its number stays).
    #[command(after_help = examples::help("rename"))]
    Rename(RenameArgs),
    /// Delete folders or files from the output folder.
    #[command(visible_alias = "rm", after_help = examples::help("remove"))]
    Remove(RemoveArgs),
    /// List the shows you follow in Apple Podcasts, with their feed
    /// addresses (macOS: read from the Podcasts app's library on this Mac).
    #[command(after_help = examples::help("shows"))]
    Shows(ShowsArgs),
    /// Check yt-dlp, ffmpeg, the device and the configuration.
    #[command(after_help = examples::help("doctor"))]
    Doctor(DoctorArgs),
    /// Update yt-dlp: its own updater on this computer, or a rebuilt image with `--tools container`.
    #[command(after_help = examples::help("update-ytdlp"))]
    UpdateYtdlp,
    /// Log in to a site in a new, empty browser profile and keep that session's cookies for fincast.
    #[command(after_help = examples::help("login"))]
    Login(LoginArgs),
    /// Remove a login that `fincast login` saved.
    #[command(after_help = examples::help("logout"))]
    Logout(LogoutArgs),
    /// Remove what interrupted runs left behind: scratch folders with
    /// downloads, fragments and recordings, temporary browser profiles and
    /// half-written files. Finished MP3s and saved logins stay.
    #[command(after_help = examples::help("clean"))]
    Clean(CleanArgs),
    /// Print the script that switches on completion with the Tab key in
    /// your shell: commands, options and their values. The same as running
    /// fincast with `COMPLETE=SHELL` in the environment.
    #[command(after_help = examples::help("completions"))]
    Completions(CompletionsArgs),
    /// Show examples: for every command, or for the one you name.
    #[command(after_help = examples::help("examples"))]
    Examples(ExamplesArgs),
}

/// `--profile`
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum ProfileArg {
    /// MP3 CBR 64 kbps mono 44.1 kHz (default for podcasts, feeds, LinkedIn).
    Speech,
    /// MP3 CBR 160 kbps stereo 44.1 kHz (default for YouTube).
    Music,
    /// Keep MP3 input as it is and only retag; other formats use the music settings.
    Source,
}

impl From<ProfileArg> for AudioProfile {
    fn from(profile: ProfileArg) -> AudioProfile {
        match profile {
            ProfileArg::Speech => AudioProfile::Speech,
            ProfileArg::Music => AudioProfile::Music,
            ProfileArg::Source => AudioProfile::Source,
        }
    }
}

/// `--backend`
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum, Default)]
pub enum BackendArg {
    /// Native code where it exists, otherwise yt-dlp.
    #[default]
    Auto,
    /// Only fincast's own code (not available for any source yet).
    Native,
    /// Only yt-dlp.
    Ytdlp,
    /// Play the page in fincast's own browser and record its sound in real
    /// time (macOS; YouTube and LinkedIn). Never chosen automatically.
    Record,
}

impl From<BackendArg> for BackendChoice {
    fn from(backend: BackendArg) -> BackendChoice {
        match backend {
            BackendArg::Auto => BackendChoice::Auto,
            BackendArg::Native => BackendChoice::Native,
            BackendArg::Ytdlp => BackendChoice::Ytdlp,
            BackendArg::Record => BackendChoice::Record,
        }
    }
}

/// `--order`
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum OrderArg {
    /// Oldest episode first (default for podcasts and channels).
    Oldest,
    /// Newest episode first.
    Newest,
}

impl From<OrderArg> for Order {
    fn from(order: OrderArg) -> Order {
        match order {
            OrderArg::Oldest => Order::Oldest,
            OrderArg::Newest => Order::Newest,
        }
    }
}

/// Options shared by `plan` and `convert`: what to resolve and how to order it.
#[derive(Debug, Args)]
pub struct SelectArgs {
    /// Apple Podcasts, YouTube, LinkedIn or podcast RSS feed URLs.
    #[arg(value_name = "URL", value_hint = ValueHint::Url)]
    pub urls: Vec<String>,

    /// Also read URLs from a file: one per line, `#` starts a comment.
    #[arg(long, value_name = "FILE", value_hint = ValueHint::FilePath)]
    pub from_file: Option<PathBuf>,

    /// Also take every show you follow in Apple Podcasts (macOS; see
    /// `fincast shows`). Use it with --since or --limit, or every episode of
    /// every show is taken.
    #[arg(long)]
    pub followed: bool,

    /// Not an option: for a link of `--followed`, the address to try when
    /// the link cannot be read (the show's page at Apple).
    #[arg(skip)]
    pub alternates: Vec<(String, String)>,

    /// Which backend resolves and downloads.
    #[arg(long, value_enum, default_value_t)]
    pub backend: BackendArg,

    /// Play order for podcasts and channels. Playlists always keep their own order.
    #[arg(long, value_enum)]
    pub order: Option<OrderArg>,

    /// Keep at most N items: the most recent N of a podcast or channel, the first N of a playlist.
    #[arg(long, value_name = "N")]
    pub limit: Option<usize>,

    /// Only items published on or after this date (YYYY-MM-DD), or within the last N days (e.g. 7d).
    #[arg(long, value_name = "DATE")]
    pub since: Option<String>,

    /// Opt in to your own cookies (Netscape cookies.txt) for content your account can see.
    #[arg(
        long,
        value_name = "FILE",
        env = "FINCAST_COOKIES_FILE",
        hide_env_values = true,
        value_hint = ValueHint::FilePath
    )]
    pub cookies: Option<PathBuf>,

    /// Do not use the logins saved by `fincast login` for this run.
    #[arg(long)]
    pub no_login: bool,

    /// Recording only: the title of the one page given, so that nothing has
    /// to be read from the site before it plays.
    #[arg(long, value_name = "TITLE")]
    pub title: Option<String>,
}

/// Options that only matter when recording.
#[derive(Debug, Args)]
pub struct RecordArgs {
    /// Recording: this many seconds of silence end a recording.
    #[arg(long, value_name = "SECONDS", default_value_t = 30, value_parser = clap::value_parser!(u32).range(2..))]
    pub silence: u32,

    /// Recording: stop after this many minutes at the latest. With --tracks
    /// the song that is playing then is recorded to its end first (for a
    /// quarter of an hour more at most).
    #[arg(long, value_name = "MIN", default_value_t = 240, value_parser = clap::value_parser!(u32).range(1..=360))]
    pub max_minutes: u32,

    /// Recording: leave the video audible while it is recorded (by default
    /// the recording browser is silent on the speakers).
    #[arg(long)]
    pub listen: bool,

    /// Recording: the browser to play in, as for `fincast login`.
    #[arg(long, value_name = "NAME|PATH", add = crate::completions::browser())]
    pub browser: Option<String>,

    /// Recording: play in the browser profile fincast keeps on disk (sign in
    /// there once with `fincast login SITE --record`). Without this, every
    /// run gets a new, empty profile that is deleted when it ends, and you
    /// sign in inside the window when the page asks.
    #[arg(long)]
    pub keep_profile: bool,

    /// Recording: the page plays one song after another (a mix, a playlist
    /// left running). Record until it stops and make one file per song,
    /// each as soon as the song is over. In Firefox the songs get their
    /// titles; in other browsers they are numbered and cut at the silence
    /// between songs.
    #[arg(long)]
    pub tracks: bool,

    /// Recording with --tracks, when the browser does not show what is
    /// playing: a silence of this many seconds separates two songs.
    #[arg(long, value_name = "SECONDS", default_value_t = 1.0, value_parser = track_gap)]
    pub track_gap: f32,
}

fn track_gap(text: &str) -> Result<f32, String> {
    match text.parse::<f32>() {
        Ok(seconds) if (0.2..=30.0).contains(&seconds) => Ok(seconds),
        _ => Err("a number of seconds between 0.2 and 30".to_owned()),
    }
}

#[derive(Debug, Args)]
pub struct DoctorArgs {
    /// Also play a short test tone and check that fincast can record it
    /// (macOS asks for the permission the first time).
    #[arg(long)]
    pub record_test: bool,
}

#[derive(Debug, Args)]
pub struct LoginArgs {
    /// The site to log in to.
    #[arg(value_enum)]
    pub site: Site,

    /// The browser to open: firefox, chrome, chromium, brave, edge, or the
    /// path of a browser's program (default: `browser` from the config file,
    /// else the first of those that is installed).
    #[arg(long, value_name = "NAME|PATH", add = crate::completions::browser())]
    pub browser: Option<String>,

    /// Open this page instead of the site's usual login page (for when a
    /// site has moved it). Only the site's own cookies are kept either way.
    #[arg(long, value_name = "URL", value_hint = ValueHint::Url)]
    pub start_url: Option<String>,

    /// Log in inside a browser profile that fincast keeps on disk for
    /// `fincast record --keep-profile`. No cookies are copied out for yt-dlp.
    #[arg(long)]
    pub record: bool,
}

#[derive(Debug, Args)]
pub struct LogoutArgs {
    /// The site to forget (default: all of them, and the recording profile).
    #[arg(value_enum)]
    pub site: Option<Site>,

    /// Delete the browser profile kept for `fincast record`, with every
    /// login in it.
    #[arg(long)]
    pub recording: bool,
}

#[derive(Debug, Args)]
pub struct CleanArgs {
    /// The output directory to look for half-written files in (default: as
    /// for `convert`).
    #[arg(short, long, value_name = "DIR", value_hint = ValueHint::DirPath)]
    pub output: Option<PathBuf>,

    /// Show what would be removed without removing anything.
    #[arg(long)]
    pub dry_run: bool,

    /// Also remove what a fincast that is still running is working with.
    #[arg(long)]
    pub force: bool,

    /// Also sign out: remove the saved logins and the browser profile kept
    /// for recording, like `fincast logout`.
    #[arg(long)]
    pub logins: bool,
}

#[derive(Debug, Args)]
pub struct ShowsArgs {
    /// Also list the shows that are in the library without being followed.
    #[arg(long)]
    pub all: bool,

    /// Print the list as a file for `--from-file`: one link per line, the
    /// title above it. Save it, delete the shows you do not want, and
    /// convert from it.
    #[arg(long)]
    pub links: bool,

    /// Read this copy of the Podcasts app's library (its `MTLibrary.sqlite`)
    /// instead of the app's own file: for when you would rather copy the
    /// file yourself than let the terminal app read other apps' data.
    #[arg(long, value_name = "FILE", value_hint = ValueHint::FilePath)]
    pub library: Option<PathBuf>,
}

#[derive(Debug, Args)]
pub struct CompletionsArgs {
    /// The shell to print the script for. Load the script when the shell
    /// starts: the shell then asks fincast itself what can come next, so
    /// nothing has to be renewed after an update.
    #[arg(value_enum)]
    pub shell: Shell,
}

#[derive(Debug, Args)]
pub struct ExamplesArgs {
    /// Only the examples of this command.
    #[arg(value_name = "COMMAND", value_parser = examples::commands())]
    pub command: Option<String>,
}

#[derive(Debug, Args)]
pub struct PlanArgs {
    #[command(flatten)]
    pub select: SelectArgs,

    /// Print the plans as JSON.
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Args)]
pub struct ConvertArgs {
    #[command(flatten)]
    pub select: SelectArgs,

    /// Output directory (default: `output` from the config file, else ./fincast-out).
    #[arg(short, long, value_name = "DIR", value_hint = ValueHint::DirPath)]
    pub output: Option<PathBuf>,

    /// Output profile (default depends on the source).
    #[arg(long, value_enum)]
    pub profile: Option<ProfileArg>,

    /// Split long items into chunks of this many minutes.
    #[arg(long, value_name = "MIN", value_parser = clap::value_parser!(u32).range(1..))]
    pub split: Option<u32>,

    /// Loudness-normalize to about -16 LUFS (EBU R128) so items play at similar volume.
    #[arg(long)]
    pub normalize: bool,

    /// Put everything into one folder with this name instead of one folder per show or playlist.
    #[arg(long, value_name = "NAME")]
    pub collection: Option<String>,

    /// Convert items again even if the folder's manifest already lists them.
    #[arg(long)]
    pub force: bool,

    /// Choose the episodes in a list before anything is downloaded: grouped
    /// by show, with the description of the one the cursor is on. A podcast
    /// lists its 10 latest episodes unless --limit or --since say otherwise.
    #[arg(long, conflicts_with = "tracks")]
    pub pick: bool,

    #[command(flatten)]
    pub record: RecordArgs,
}

#[derive(Debug, Args)]
pub struct SyncArgs {
    /// The fincast output directory to copy from (default: the convert output directory).
    #[arg(long, value_name = "DIR", value_hint = ValueHint::DirPath)]
    pub from: Option<PathBuf>,

    /// The device's mount point, e.g. "/Volumes/SWIM PRO" (default: auto-detect).
    #[arg(long, value_name = "DIR", value_hint = ValueHint::DirPath)]
    pub to: Option<PathBuf>,

    /// Show what would be copied without touching the device.
    #[arg(long)]
    pub dry_run: bool,

    /// Start over: take everything fincast copied off the device and copy it
    /// again, also replacing same-named files it did not copy itself.
    #[arg(long)]
    pub rebuild: bool,

    /// Eject the device when the sync is done, so that it can be unplugged
    /// (macOS and Linux). `eject = true` in the config file does the same
    /// for every sync.
    #[arg(long, overrides_with = "no_eject")]
    pub eject: bool,

    /// Do not eject the device, whatever the config file says.
    #[arg(long)]
    pub no_eject: bool,

    /// Choose what goes on the device from a list of the collections and
    /// their files. What the device holds is ticked when the list opens;
    /// what is not ticked when you press Enter leaves the device.
    #[arg(long)]
    pub pick: bool,

    /// Empty the device first: delete every audio file on it, also what
    /// fincast did not copy there (it names those and asks), then write
    /// everything again in play order. `wipe = true` in the config file does
    /// the same for every sync.
    #[arg(long, overrides_with = "no_wipe")]
    pub wipe: bool,

    /// Do not empty the device, whatever the config file says.
    #[arg(long)]
    pub no_wipe: bool,

    /// With --wipe: delete without asking.
    #[arg(short, long)]
    pub yes: bool,
}

#[derive(Debug, Args)]
pub struct ListArgs {
    /// Show the files of this folder: its number in the list, or (part of) its name.
    #[arg(value_name = "FOLDER")]
    pub folder: Option<String>,

    /// The output directory (default: as for `convert`).
    #[arg(short, long, value_name = "DIR", value_hint = ValueHint::DirPath)]
    pub output: Option<PathBuf>,

    /// The device's mount point to compare with (default: auto-detect).
    #[arg(long, value_name = "DIR", value_hint = ValueHint::DirPath)]
    pub to: Option<PathBuf>,
}

#[derive(Debug, Args)]
pub struct MoveArgs {
    /// What to move: `FOLDER` or `FOLDER/FILE`, each a number from
    /// `fincast list` or (part of) a name.
    #[arg(value_name = "WHAT")]
    pub what: String,

    /// The position it should play at, counted from 1.
    #[arg(value_name = "POSITION", value_parser = clap::value_parser!(u32).range(1..))]
    pub position: u32,

    /// The output directory (default: as for `convert`).
    #[arg(short, long, value_name = "DIR", value_hint = ValueHint::DirPath)]
    pub output: Option<PathBuf>,
}

#[derive(Debug, Args)]
pub struct RenameArgs {
    /// The folder: its number in `fincast list`, or (part of) its name.
    #[arg(value_name = "FOLDER")]
    pub folder: String,

    /// The new name, without a number.
    #[arg(value_name = "NAME")]
    pub name: String,

    /// The output directory (default: as for `convert`).
    #[arg(short, long, value_name = "DIR", value_hint = ValueHint::DirPath)]
    pub output: Option<PathBuf>,
}

#[derive(Debug, Args)]
pub struct RemoveArgs {
    /// What to remove: `FOLDER` or `FOLDER/FILE`, each a number from
    /// `fincast list` or (part of) a name.
    #[arg(value_name = "WHAT", required = true)]
    pub what: Vec<String>,

    /// Do not ask before removing.
    #[arg(short, long)]
    pub yes: bool,

    /// The output directory (default: as for `convert`).
    #[arg(short, long, value_name = "DIR", value_hint = ValueHint::DirPath)]
    pub output: Option<PathBuf>,
}

#[cfg(test)]
mod tests {
    use clap::CommandFactory;

    use super::*;

    #[test]
    fn command_line_definition_is_consistent() {
        Cli::command().debug_assert();
    }

    #[test]
    fn parses_the_documented_surface() {
        let cli = Cli::try_parse_from([
            "fincast",
            "convert",
            "https://example.org/feed.xml",
            "-o",
            "out",
            "--profile",
            "speech",
            "--backend",
            "ytdlp",
            "--order",
            "newest",
            "--limit",
            "5",
            "--since",
            "2024-01-01",
            "--split",
            "15",
            "--normalize",
            "--cookies",
            "c.txt",
            "--collection",
            "Mix",
            "--force",
        ])
        .unwrap();
        let Command::Convert(args) = cli.command else {
            panic!("expected convert")
        };
        assert_eq!(args.select.urls, ["https://example.org/feed.xml"]);
        assert_eq!(args.profile, Some(ProfileArg::Speech));
        assert_eq!(args.select.backend, BackendArg::Ytdlp);
        assert_eq!(args.select.limit, Some(5));
        assert_eq!(args.split, Some(15));
        assert!(args.normalize && args.force);

        assert!(
            Cli::try_parse_from([
                "fincast",
                "sync",
                "--from",
                "out",
                "--to",
                "/Volumes/SWIM PRO"
            ])
            .is_ok()
        );
        assert!(Cli::try_parse_from(["fincast", "plan", "--json", "https://youtu.be/x"]).is_ok());
        assert!(Cli::try_parse_from(["fincast", "doctor"]).is_ok());
        assert!(Cli::try_parse_from(["fincast", "list"]).is_ok());
        assert!(Cli::try_parse_from(["fincast", "ls", "2", "-o", "out", "--to", "dev"]).is_ok());
        assert!(Cli::try_parse_from(["fincast", "move", "3", "1"]).is_ok());
        assert!(Cli::try_parse_from(["fincast", "mv", "design/2", "1", "-o", "out"]).is_ok());
        assert!(Cli::try_parse_from(["fincast", "move", "3", "0"]).is_err());
        assert!(Cli::try_parse_from(["fincast", "rename", "3", "Evening talks"]).is_ok());
        assert!(Cli::try_parse_from(["fincast", "remove", "3", "1/2", "--yes"]).is_ok());
        assert!(Cli::try_parse_from(["fincast", "rm"]).is_err());
        assert!(Cli::try_parse_from(["fincast", "login", "youtube"]).is_ok());
        assert!(
            Cli::try_parse_from(["fincast", "login", "linkedin", "--browser", "firefox"]).is_ok()
        );
        assert!(Cli::try_parse_from(["fincast", "login"]).is_err());
        assert!(Cli::try_parse_from(["fincast", "login", "spotify"]).is_err());
        assert!(Cli::try_parse_from(["fincast", "logout"]).is_ok());
        assert!(Cli::try_parse_from(["fincast", "plan", "u", "--no-login"]).is_ok());
        let cli = Cli::try_parse_from(["fincast", "doctor", "--tools", "container"]).unwrap();
        assert_eq!(cli.tools, Some(ToolsMode::Container));
        let cli = Cli::try_parse_from(["fincast", "--tools", "host", "doctor"]).unwrap();
        assert_eq!(cli.tools, Some(ToolsMode::Host));
        assert!(Cli::try_parse_from(["fincast", "doctor", "--record-test"]).is_ok());
        let cli = Cli::try_parse_from([
            "fincast",
            "record",
            "https://www.linkedin.com/events/1/",
            "--title",
            "Part 1",
            "--collection",
            "Design Talks",
            "--silence",
            "60",
            "--max-minutes",
            "90",
            "--listen",
            "--keep-profile",
            "--browser",
            "firefox",
        ])
        .unwrap();
        let Command::Record(args) = cli.command else {
            panic!("expected record")
        };
        assert_eq!(args.select.title.as_deref(), Some("Part 1"));
        assert_eq!((args.record.silence, args.record.max_minutes), (60, 90));
        assert!(args.record.listen && args.record.keep_profile);
        let cli = Cli::try_parse_from(["fincast", "convert", "u", "--backend", "record"]).unwrap();
        let Command::Convert(args) = cli.command else {
            panic!("expected convert")
        };
        assert_eq!(args.select.backend, BackendArg::Record);
        assert_eq!((args.record.silence, args.record.max_minutes), (30, 240));
        assert!(Cli::try_parse_from(["fincast", "record", "u", "--silence", "1"]).is_err());
        assert!(Cli::try_parse_from(["fincast", "login", "linkedin", "--record"]).is_ok());
        assert!(Cli::try_parse_from(["fincast", "logout", "--recording"]).is_ok());
        assert!(Cli::try_parse_from(["fincast", "convert", "u", "--split", "0"]).is_err());
        assert!(Cli::try_parse_from(["fincast", "convert", "u", "--profile", "flac"]).is_err());
    }
}
