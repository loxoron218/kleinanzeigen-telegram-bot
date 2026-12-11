//! Kleinanzeigen Telegram bot binary entry point.
//!
//! The binary delegates scanning to the application layer.

pub mod ad;
pub mod app;
pub mod config;
pub mod kleinanzeigen;
pub mod seen;
pub mod telegram;

use std::{
    error::Error,
    fmt::{Display, Formatter, Result as FmtResult},
    process::ExitCode,
};

use tokio::main;

use crate::{
    app::{AppError, run},
    config::{Config, ConfigError},
};

/// Top-level error adding loading and run context.
#[derive(Debug)]
enum MainError {
    /// Configuration loading failed.
    Config(ConfigError),
    /// Bot run failed.
    Run(AppError),
}

impl Display for MainError {
    /// Formats the error for reporting.
    fn fmt(&self, f: &mut Formatter<'_>) -> FmtResult {
        match self {
            Self::Config(error) => write!(f, "Failed to load configuration: {error}"),
            Self::Run(error) => write!(f, "Bot run failed: {error}"),
        }
    }
}

impl Error for MainError {
    /// Returns the configuration or run cause.
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Config(error) => Some(error),
            Self::Run(error) => Some(error),
        }
    }

    /// Deprecated description hook; kept for the denied missing-method lint.
    fn description(&self) -> &'static str {
        "main error"
    }

    /// Deprecated cause hook; forwards to `source`.
    fn cause(&self) -> Option<&dyn Error> {
        self.source()
    }
}

impl From<ConfigError> for MainError {
    /// Wraps a configuration failure.
    fn from(error: ConfigError) -> Self {
        Self::Config(error)
    }
}

impl From<AppError> for MainError {
    /// Wraps an application failure.
    fn from(error: AppError) -> Self {
        Self::Run(error)
    }
}

/// Loads configuration and runs one scan.
///
/// # Returns
///
/// * `Result<(), MainError>` - Success or a contextual failure.
///
/// # Errors
///
/// * `MainError` - Configuration loading or the bot run failed.
async fn run_once() -> Result<(), MainError> {
    let config = Config::from_env()?;
    run(&config).await?;
    Ok(())
}

/// Reports the display and source chain on stderr.
///
/// # Arguments
///
/// * `error` - Top-level failure to report.
fn report_error(error: &(dyn Error + Send + Sync + 'static)) {
    eprintln!("ERROR: {error}");
    let mut source = error.source();
    while let Some(cause) = source {
        eprintln!("ERROR: caused by: {cause}");
        source = cause.source();
    }
}

/// Runs the bot scan once, reporting failures as an exit code.
///
/// Returns `SUCCESS` when the scan succeeds and `FAILURE` when the scan
/// fails after reporting the error chain on stderr.
///
/// # Returns
///
/// * `ExitCode` - Success or failure for the timer.
#[main]
async fn main() -> ExitCode {
    match run_once().await {
        Ok(()) => {
            println!("Bot run completed.");
            ExitCode::SUCCESS
        }
        Err(error) => {
            report_error(&error);
            ExitCode::FAILURE
        }
    }
}
