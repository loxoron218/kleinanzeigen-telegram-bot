//! Application orchestration for crawling and notification.
//!
//! Crawling collects advertisements first while notification handles delivery with retries.

use std::{
    collections::{HashSet, VecDeque},
    error::Error,
    fmt::{Display, Formatter, Result as FmtResult},
    time::Duration,
};

use {
    reqwest::{Client, Error as ReqwestError},
    tokio::time::sleep,
};

use crate::{
    ad::Ad,
    config::{Config, ConfigError},
    kleinanzeigen::{ScrapeError, scrape_page},
    seen::{SeenError, load, prune, save},
    telegram::{TelegramError, send_photo, send_text},
};

/// Browser user agent avoiding bot blocks.
const USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, \
                          like Gecko) Chrome/91.0.4472.124 Safari/537.36";

/// Delay between search page requests.
const CRAWL_DELAY_SECS: u64 = 1;

/// Delay between Telegram notifications.
const NOTIFY_DELAY_SECS: u64 = 2;

/// Maximum delivery attempts per message.
const DELIVERY_ATTEMPTS: [u32; 3] = [0_u32, 1_u32, 2_u32];

/// Error type for application orchestration.
#[derive(Debug)]
pub enum AppError {
    /// Configuration loading failed.
    Config(ConfigError),
    /// Scraping failed.
    Scrape(ScrapeError),
    /// Telegram delivery failed.
    Telegram(TelegramError),
    /// Persistence failed.
    Seen(SeenError),
    /// HTTP client building failed.
    Http(ReqwestError),
}

impl Display for AppError {
    /// Formats the error for reporting.
    fn fmt(&self, f: &mut Formatter<'_>) -> FmtResult {
        match self {
            Self::Config(error) => write!(f, "Configuration loading failed: {error}"),
            Self::Scrape(error) => write!(f, "Scraping failed: {error}"),
            Self::Telegram(error) => write!(f, "Telegram delivery failed: {error}"),
            Self::Seen(error) => write!(f, "Persistence failed: {error}"),
            Self::Http(error) => write!(f, "HTTP client building failed: {error}"),
        }
    }
}

impl Error for AppError {
    /// Returns the underlying orchestration cause.
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Config(error) => Some(error),
            Self::Scrape(error) => Some(error),
            Self::Telegram(error) => Some(error),
            Self::Seen(error) => Some(error),
            Self::Http(error) => Some(error),
        }
    }

    /// Deprecated description hook; kept for the denied missing-method lint.
    fn description(&self) -> &'static str {
        "app error"
    }

    /// Deprecated cause hook; forwards to `source`.
    fn cause(&self) -> Option<&dyn Error> {
        self.source()
    }
}

impl From<ConfigError> for AppError {
    /// Wraps a configuration failure.
    fn from(error: ConfigError) -> Self {
        Self::Config(error)
    }
}

impl From<ScrapeError> for AppError {
    /// Wraps a scraping failure.
    fn from(error: ScrapeError) -> Self {
        Self::Scrape(error)
    }
}

impl From<TelegramError> for AppError {
    /// Wraps a Telegram failure.
    fn from(error: TelegramError) -> Self {
        Self::Telegram(error)
    }
}

impl From<SeenError> for AppError {
    /// Wraps a persistence failure.
    fn from(error: SeenError) -> Self {
        Self::Seen(error)
    }
}

impl From<ReqwestError> for AppError {
    /// Wraps an HTTP client failure.
    fn from(error: ReqwestError) -> Self {
        Self::Http(error)
    }
}

/// Runs one full scan and notification cycle.
///
/// # Arguments
///
/// * `config` - Runtime configuration with credentials and tuning.
///
/// # Returns
///
/// * `Result<(), AppError>` - Success or a descriptive error.
///
/// # Errors
///
/// * `AppError` - Client building, crawling, or persistence failed.
pub async fn run(config: &Config) -> Result<(), AppError> {
    let client = build_client()?;
    let mut seen_queue = load(&config.seen_file);
    let is_first_run = seen_queue.is_empty();
    println!("Loaded seen advertisements: {}", seen_queue.len());
    let seen_set: HashSet<String> = seen_queue.iter().cloned().collect();
    let all_ads = crawl_all(&client, config, &seen_set).await?;
    let (processed, sent) = notify_new(
        &client,
        config,
        &all_ads,
        &mut seen_queue,
        &seen_set,
        is_first_run,
    )
    .await;
    if processed > 0 {
        prune(&mut seen_queue, config.max_seen);
        println!("Pruned seen advertisements: {}", seen_queue.len());
        save(&config.seen_file, &seen_queue)?;
    }
    println!("Scan completed: processed={processed} sent={sent}");
    Ok(())
}

/// Builds an HTTP client with a browser user agent.
///
/// # Returns
///
/// * `Result<Client, AppError>` - Configured client or a descriptive error.
///
/// # Errors
///
/// * `AppError` - HTTP client building failed.
fn build_client() -> Result<Client, AppError> {
    Ok(Client::builder().user_agent(USER_AGENT).build()?)
}

/// Crawls search pages until empty, seen, or limited.
///
/// # Arguments
///
/// * `client` - HTTP client used for requests.
/// * `config` - Runtime configuration with URLs and limits.
/// * `seen` - Identifiers already notified about.
///
/// # Returns
///
/// * `Result<Vec<Ad>, AppError>` - Collected advertisements in crawl order.
///
/// # Errors
///
/// * `AppError` - Scraping a search page failed.
async fn crawl_all(
    client: &Client,
    config: &Config,
    seen: &HashSet<String>,
) -> Result<Vec<Ad>, AppError> {
    let mut collected: Vec<Ad> = Vec::new();
    for page in 1..=config.max_pages {
        let url = config.page_url(page);
        let current = scrape_page(client, &url).await?;
        if current.is_empty() {
            println!("No advertisements found, stopping crawl at page {page}");
            break;
        }
        let found_seen = current.iter().any(|ad| seen.contains(&ad.id));
        collected.extend(current);
        if found_seen {
            println!("Seen advertisement found, stopping crawl at page {page}");
            break;
        }
        sleep(Duration::from_secs(CRAWL_DELAY_SECS)).await;
    }
    Ok(collected)
}

/// Notifies about new advertisements with first run limiting.
///
/// # Arguments
///
/// * `client` - HTTP client used for Telegram calls.
/// * `config` - Runtime configuration with limits.
/// * `ads` - Collected advertisements in crawl order.
/// * `seen_queue` - Mutable queue receiving successfully sent identifiers.
/// * `seen` - Identifiers already notified about.
/// * `is_first_run` - Whether this is the very first run.
///
/// # Returns
///
/// * `(usize, usize)` - Processed new advertisements and successfully sent count.
async fn notify_new(
    client: &Client,
    config: &Config,
    ads: &[Ad],
    seen_queue: &mut VecDeque<String>,
    seen: &HashSet<String>,
    is_first_run: bool,
) -> (usize, usize) {
    let mut processed: usize = 0;
    let mut sent: usize = 0;
    for ad in ads {
        if is_first_run && sent >= config.first_run_limit {
            break;
        }
        if seen.contains(&ad.id) {
            continue;
        }
        processed = processed.saturating_add(1);
        if handle_one(client, config, ad).await {
            seen_queue.push_back(ad.id.clone());
            sent = sent.saturating_add(1);
        }
        sleep(Duration::from_secs(NOTIFY_DELAY_SECS)).await;
    }
    (processed, sent)
}

/// Handles one advertisement delivery with fallback.
///
/// # Arguments
///
/// * `client` - HTTP client used for Telegram calls.
/// * `config` - Runtime configuration with credentials.
/// * `ad` - Advertisement to notify about.
///
/// # Returns
///
/// * `bool` - True when delivery succeeded.
async fn handle_one(client: &Client, config: &Config, ad: &Ad) -> bool {
    println!("New advertisement found: {} {}", ad.id, ad.title);
    let caption = caption_for(ad);
    if let Some(image_url) = ad.image_url.as_ref() {
        if deliver_photo(client, config, image_url, &caption).await {
            return true;
        }
        let id = &ad.id;
        eprintln!("WARN: Photo delivery unavailable for {id}; trying text fallback");
    }
    deliver_text(client, config, &caption).await
}

/// Builds an HTML caption for one advertisement.
///
/// # Arguments
///
/// * `ad` - Advertisement to describe.
///
/// # Returns
///
/// * `String` - HTML caption with title and link.
fn caption_for(ad: &Ad) -> String {
    format!(
        "<b>Neuer kostenloser Artikel gefunden!</b>\n<b>Titel:</b> {}\n<a href='{}'>Anzeige \
         ansehen</a>",
        ad.title, ad.link
    )
}

/// Delivers one photo message with rate limit retries.
///
/// # Arguments
///
/// * `client` - HTTP client used for Telegram calls.
/// * `config` - Runtime configuration with credentials.
/// * `image_url` - Public image URL sent as photo.
/// * `caption` - HTML formatted caption text.
///
/// # Returns
///
/// * `bool` - True when delivery succeeded.
async fn deliver_photo(client: &Client, config: &Config, image_url: &str, caption: &str) -> bool {
    deliver_with_retry("Photo", || send_photo(client, config, image_url, caption)).await
}

/// Delivers one text message with rate limit retries.
///
/// # Arguments
///
/// * `client` - HTTP client used for Telegram calls.
/// * `config` - Runtime configuration with credentials.
/// * `message` - HTML formatted message text.
///
/// # Returns
///
/// * `bool` - True when delivery succeeded.
async fn deliver_text(client: &Client, config: &Config, message: &str) -> bool {
    deliver_with_retry("Text", || send_text(client, config, message)).await
}

/// Delivers one message with rate limit retries.
///
/// # Arguments
///
/// * `kind` - Human readable message kind for log lines.
/// * `send` - Delivery operation returning an optional retry delay.
///
/// # Returns
///
/// * `bool` - True when delivery succeeded.
///
/// # Errors
///
/// * `TelegramError` - Inner delivery failures collapse into a `false` return.
async fn deliver_with_retry<F, Fut>(kind: &str, mut send: F) -> bool
where
    F: FnMut() -> Fut + Send,
    Fut: Future<Output = Result<Option<u64>, TelegramError>> + Send,
{
    for _ in DELIVERY_ATTEMPTS {
        match send().await {
            Ok(None) => return true,
            Ok(Some(retry_after)) => {
                println!("{kind} rate limited, waiting {retry_after}s");
                sleep(Duration::from_secs(retry_after)).await;
            }
            Err(error) => {
                eprintln!("ERROR: {kind} delivery failed: {error}");
                return false;
            }
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use crate::{ad::Ad, app::caption_for};

    #[test]
    fn builds_caption() {
        let ad = Ad {
            id: String::from("7"),
            title: String::from("Tisch"),
            link: String::from("https://www.kleinanzeigen.de/s-anzeige/7"),
            image_url: None,
        };
        let caption = caption_for(&ad);
        assert!(caption.contains("Tisch"), "caption must contain the title.");
        assert!(
            caption.contains("https://www.kleinanzeigen.de/s-anzeige/7"),
            "caption must contain the link.",
        );
    }
}
