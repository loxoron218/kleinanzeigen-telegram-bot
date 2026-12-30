//! Persistence for already notified advertisement identifiers.
//!
//! A queue preserves insertion order while a set built by callers provides fast lookups.

use std::{
    collections::VecDeque,
    error::Error,
    fmt::{Display, Formatter, Result as FmtResult},
    fs::{read_to_string, write},
    io::Error as IoError,
};

use serde_json::{Error as JsonError, from_str, to_string_pretty};

/// Error type for seen advertisement persistence.
#[derive(Debug)]
pub enum SeenError {
    /// Stored identifiers could not be serialized.
    Encode(JsonError),
    /// Stored identifiers could not be written.
    Write(IoError),
}

impl Display for SeenError {
    /// Formats the error for reporting.
    fn fmt(&self, f: &mut Formatter<'_>) -> FmtResult {
        match self {
            Self::Encode(error) => write!(f, "Stored identifiers could not be serialized: {error}"),
            Self::Write(error) => write!(f, "Stored identifiers could not be written: {error}"),
        }
    }
}

impl Error for SeenError {
    /// Returns the serialization or write cause.
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Encode(error) => Some(error),
            Self::Write(error) => Some(error),
        }
    }

    /// Deprecated description hook; kept for the denied missing-method lint.
    fn description(&self) -> &'static str {
        "seen persistence error"
    }

    /// Deprecated cause hook; forwards to `source`.
    fn cause(&self) -> Option<&dyn Error> {
        self.source()
    }
}

impl From<JsonError> for SeenError {
    /// Wraps a serialization failure.
    fn from(error: JsonError) -> Self {
        Self::Encode(error)
    }
}

impl From<IoError> for SeenError {
    /// Wraps a file write failure.
    fn from(error: IoError) -> Self {
        Self::Write(error)
    }
}

/// Loads seen advertisement identifiers.
///
/// # Arguments
///
/// * `path` - JSON file path with stored identifiers.
///
/// # Returns
///
/// * `VecDeque<String>` - Stored identifiers or an empty queue on any failure.
#[must_use]
pub fn load(path: &str) -> VecDeque<String> {
    match read_to_string(path) {
        Ok(content) => match from_str(&content) {
            Ok(queue) => queue,
            Err(error) => {
                eprintln!("ERROR: Failed to parse seen ads file {path}: {error}");
                VecDeque::new()
            }
        },
        Err(error) => {
            eprintln!("ERROR: Failed to read seen ads file {path}: {error}");
            VecDeque::new()
        }
    }
}

/// Saves seen advertisement identifiers.
///
/// # Arguments
///
/// * `path` - JSON file path receiving stored identifiers.
/// * `ids` - Queue of seen identifiers in insertion order.
///
/// # Returns
///
/// * `Result<(), SeenError>` - Success or a descriptive persistence error.
///
/// # Errors
///
/// * `SeenError` - Serialization or file writing failed.
pub fn save(path: &str, ids: &VecDeque<String>) -> Result<(), SeenError> {
    let content = to_string_pretty(ids)?;
    Ok(write(path, content)?)
}

/// Prunes the oldest identifiers beyond the configured limit.
///
/// # Arguments
///
/// * `ids` - Queue of seen identifiers in insertion order.
/// * `max` - Maximum retained identifiers.
pub fn prune(ids: &mut VecDeque<String>, max: usize) {
    while ids.len() > max {
        if ids.pop_front().is_none() {
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{
        collections::VecDeque,
        env::temp_dir,
        fs::{create_dir_all, remove_dir_all},
    };

    use crate::seen::{load, prune, save};

    #[test]
    fn round_trip() {
        let dir = temp_dir().join("kleinanzeigen-test-dir");
        drop(remove_dir_all(&dir));
        let created = create_dir_all(&dir);
        assert!(created.is_ok(), "temp directory must be created.");
        let path = dir.join("seen.json");
        let path = path.to_str();
        assert!(path.is_some(), "temp path must be valid UTF-8.");
        let Some(path) = path else { return };
        let mut ids: VecDeque<String> = VecDeque::new();
        ids.push_back(String::from("42"));
        let saved = save(path, &ids);
        assert!(saved.is_ok(), "saving must succeed.");
        let loaded = load(path);
        assert_eq!(
            loaded, ids,
            "persistence round trip must preserve identifiers.",
        );
        drop(remove_dir_all(&dir));
    }

    #[test]
    fn keeps_newest() {
        let mut ids: VecDeque<String> = VecDeque::new();
        ids.push_back(String::from("1"));
        ids.push_back(String::from("2"));
        ids.push_back(String::from("3"));
        prune(&mut ids, 2);
        assert_eq!(ids.len(), 2, "pruning must retain two identifiers.");
        assert_eq!(
            ids.back().map(String::as_str),
            Some("3"),
            "pruning must retain the newest identifier.",
        );
    }
}
