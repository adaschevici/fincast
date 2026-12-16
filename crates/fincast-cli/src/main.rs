//! `fincast`: podcasts, YouTube and LinkedIn videos to ordered, tagged MP3
//! folders for a Shokz OpenSwim Pro.

mod args;
mod clean;
mod completions;
mod config;
mod container;
mod context;
mod convert;
mod device;
mod doctor;
mod examples;
mod library;
mod login;
mod mp3;
mod outcome;
mod pick;
mod plan;
mod progress;
mod record;
mod shows;
mod sink;
mod sync;

use std::process::ExitCode;

use clap::Parser;

use crate::args::{Cli, Command};
use crate::outcome::{EXIT_ERROR, Outcome};

fn init_logging(verbose: u8) {
    let level = match verbose {
        0 => tracing::Level::WARN,
        1 => tracing::Level::INFO,
        _ => tracing::Level::DEBUG,
    };
    tracing_subscriber::fmt()
        .with_max_level(level)
        .with_writer(std::io::stderr)
        .with_target(false)
        .without_time()
        .init();
}

async fn run(cli: Cli) -> anyhow::Result<Outcome> {
    // These two only print: they work whatever state the configuration is in.
    match &cli.command {
        Command::Completions(args) => return completions::run(args),
        Command::Examples(args) => return Ok(examples::run(args)),
        _ => {}
    }
    let mut config = config::Config::load()?;
    if let Some(tools) = cli.tools {
        config.tools = Some(tools);
    }
    match cli.command {
        Command::Plan(args) => plan::run(args, &config).await,
        Command::Convert(args) => convert::run(args, &config).await,
        Command::Record(mut args) => {
            match args.select.backend {
                args::BackendArg::Auto | args::BackendArg::Record => {}
                _ => anyhow::bail!(
                    "`fincast record` always records; use `fincast convert` to pick another backend"
                ),
            }
            args.select.backend = args::BackendArg::Record;
            convert::run(args, &config).await
        }
        Command::Sync(args) => sync::run(args, &config),
        Command::List(args) => library::list(&args, &config),
        Command::Move(args) => library::move_to(&args, &config),
        Command::Rename(args) => library::rename(&args, &config),
        Command::Remove(args) => library::remove(&args, &config),
        Command::Shows(args) => shows::run(&args),
        Command::Doctor(args) => doctor::run(&args, &config).await,
        Command::UpdateYtdlp => doctor::update_ytdlp(&config).await,
        Command::Login(args) => login::run(&args, &config),
        Command::Logout(args) => login::logout(&args),
        Command::Clean(args) => clean::run(&args, &config),
        Command::Completions(args) => completions::run(&args),
        Command::Examples(args) => Ok(examples::run(&args)),
    }
}

fn main() -> ExitCode {
    // `COMPLETE=fish fincast`: print the completion script, or answer the
    // shell that asks what can come next, and leave. Otherwise nothing happens.
    completions::answer_the_shell();
    let cli = Cli::parse();
    init_logging(cli.verbose);
    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(err) => {
            eprintln!("error: could not start the async runtime: {err}");
            return ExitCode::from(EXIT_ERROR);
        }
    };
    match runtime.block_on(run(cli)) {
        Ok(outcome) => ExitCode::from(outcome.exit_code()),
        Err(err) => {
            eprintln!("error: {err:#}");
            ExitCode::from(EXIT_ERROR)
        }
    }
}
