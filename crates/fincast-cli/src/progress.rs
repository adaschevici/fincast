//! Progress output: a spinner on a terminal, plain lines otherwise (so
//! the logs of a CI run stay readable).

use std::io::IsTerminal;
use std::time::Duration;

use indicatif::{ProgressBar, ProgressStyle};

/// Reports what is happening to one item. Copies share the one spinner.
#[derive(Clone)]
pub struct Progress {
    spinner: Option<ProgressBar>,
}

impl Progress {
    /// A reporter for stderr.
    pub fn new() -> Progress {
        let spinner = std::io::stderr().is_terminal().then(|| {
            let bar = ProgressBar::new_spinner();
            if let Ok(style) = ProgressStyle::with_template("{spinner} {msg}") {
                bar.set_style(style);
            }
            bar.enable_steady_tick(Duration::from_millis(120));
            bar
        });
        Progress { spinner }
    }

    /// Shows a transient status (only on a terminal).
    pub fn status(&self, message: String) {
        if let Some(spinner) = &self.spinner {
            spinner.set_message(message);
        }
    }

    /// Prints a permanent line.
    pub fn line(&self, message: String) {
        match &self.spinner {
            Some(spinner) => spinner.println(message),
            None => eprintln!("{message}"),
        }
    }

    /// Runs `work` with the spinner out of the way, for work that needs the
    /// terminal to itself.
    pub fn pause<T>(&self, work: impl FnOnce() -> T) -> T {
        match &self.spinner {
            Some(spinner) => spinner.suspend(work),
            None => work(),
        }
    }

    /// Removes the spinner.
    pub fn finish(&self) {
        if let Some(spinner) = &self.spinner {
            spinner.finish_and_clear();
        }
    }
}
