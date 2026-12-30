//! Kleinanzeigen Telegram bot binary entry point.
//!
//! The binary delegates scanning to the application layer.

pub mod ad;
pub mod app;
pub mod config;
pub mod kleinanzeigen;
pub mod seen;
pub mod telegram;

use std::{error::Error, process::ExitCode};

use tokio::main;

use crate::{
    app::{AppError, run},
    config::Config,
};

/// Loads configuration and runs one scan.
///
/// # Returns
///
/// * `Result<(), AppError>` - Success or a descriptive failure.
///
/// # Errors
///
/// * `AppError` - Configuration loading or the bot run failed.
async fn run_once() -> Result<(), AppError> {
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
