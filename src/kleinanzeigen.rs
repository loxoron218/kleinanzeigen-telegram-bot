//! Kleinanzeigen search page scraper.
//!
//! Selectors track the Astro plus Tailwind relaunch using article identifiers and title links.

use std::{
    error::Error,
    fmt::{Display, Formatter, Result as FmtResult},
};

use {
    reqwest::{Client, Error as ReqwestError},
    scraper::{ElementRef, Html, Selector, error::SelectorErrorKind},
};

use crate::ad::Ad;

/// CSS selector for advertisement containers.
const ARTICLE_SELECTOR: &str = "article[data-adid]";

/// CSS selector for the preferred title link inside headings.
const TITLE_LINK_SELECTOR: &str = "h3 a[href^=\"/s-anzeige/\"]";

/// CSS selector for any advertisement link as fallback.
const TITLE_LINK_FALLBACK: &str = "a[href^=\"/s-anzeige/\"]";

/// CSS selector for the preferred image container.
const IMAGE_SELECTOR: &str = "div[data-image-container] img";

/// CSS selector for any image as fallback.
const IMAGE_FALLBACK: &str = "img";

/// Prefix identifying internal advertisement links.
const AD_LINK_PREFIX: &str = "/s-anzeige/";

/// Host prefix used to build absolute advertisement links.
const AD_HOST: &str = "https://www.kleinanzeigen.de";

/// Query suffix requesting the high resolution image variant.
const IMAGE_RULE_SUFFIX: &str = "?rule=$_59.AUTO";

/// Error type for scraping operations.
#[derive(Debug)]
pub enum ScrapeError {
    /// HTTP request failed.
    Request {
        /// Exact page URL that was requested.
        url: String,
        /// Underlying transport failure.
        source: ReqwestError,
    },
    /// Response body could not be read.
    Body {
        /// Exact page URL whose body failed.
        url: String,
        /// Underlying body read failure.
        source: ReqwestError,
    },
    /// CSS selector is invalid.
    Selector {
        /// Selector pattern that failed to parse.
        pattern: String,
        /// Underlying selector parse failure.
        source: SelectorErrorKind,
    },
}

impl Display for ScrapeError {
    /// Formats the error for reporting.
    fn fmt(&self, f: &mut Formatter<'_>) -> FmtResult {
        match self {
            Self::Request { url, source } => {
                write!(f, "HTTP request failed for {url}: {source}")
            }
            Self::Body { url, source } => {
                write!(f, "Response body could not be read for {url}: {source}")
            }
            Self::Selector { pattern, source } => {
                write!(f, "CSS selector is invalid '{pattern}': {source}")
            }
        }
    }
}

impl Error for ScrapeError {
    /// Returns the underlying request, body, or selector cause.
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Request { source, .. } | Self::Body { source, .. } => Some(source),
            Self::Selector { source, .. } => Some(source),
        }
    }

    /// Deprecated description hook; kept for the denied missing-method lint.
    fn description(&self) -> &'static str {
        "scrape error"
    }

    /// Deprecated cause hook; forwards to `source`.
    fn cause(&self) -> Option<&dyn Error> {
        self.source()
    }
}

/// Scrapes one Kleinanzeigen page for listings.
///
/// # Arguments
///
/// * `client` - HTTP client used for the request.
/// * `url` - Exact page URL to scrape.
///
/// # Returns
///
/// * `Result<Vec<Ad>, ScrapeError>` - Ads found on the page or a descriptive error.
///
/// # Errors
///
/// * `ScrapeError` - Request, body, or selector failed.
pub async fn scrape_page(client: &Client, url: &str) -> Result<Vec<Ad>, ScrapeError> {
    let response = client
        .get(url)
        .send()
        .await
        .map_err(|source| ScrapeError::Request {
            url: url.to_owned(),
            source,
        })?;
    let body = response.text().await.map_err(|source| ScrapeError::Body {
        url: url.to_owned(),
        source,
    })?;
    parse_document(&body)
}

/// Parses a search document into advertisements.
///
/// # Arguments
///
/// * `html` - Raw HTML document text.
///
/// # Returns
///
/// * `Result<Vec<Ad>, ScrapeError>` - Parsed advertisements or a selector error.
///
/// # Errors
///
/// * `ScrapeError` - CSS selector is invalid.
fn parse_document(html: &str) -> Result<Vec<Ad>, ScrapeError> {
    let document = Html::parse_document(html);
    let article_selector = parse_selector(ARTICLE_SELECTOR)?;
    Ok(document
        .select(&article_selector)
        .filter_map(article_to_ad)
        .collect())
}

/// Parses a CSS selector string.
///
/// # Arguments
///
/// * `pattern` - Selector pattern text.
///
/// # Returns
///
/// * `Result<Selector, ScrapeError>` - Parsed selector or a descriptive error.
///
/// # Errors
///
/// * `ScrapeError` - CSS selector is invalid.
fn parse_selector(pattern: &str) -> Result<Selector, ScrapeError> {
    Selector::parse(pattern).map_err(|source| ScrapeError::Selector {
        pattern: pattern.to_owned(),
        source,
    })
}

/// Converts one article element into an advertisement.
///
/// # Arguments
///
/// * `article` - Article element reference from the document.
///
/// # Returns
///
/// * `Option<Ad>` - Advertisement when identifier and link resolve.
fn article_to_ad(article: ElementRef<'_>) -> Option<Ad> {
    let ad_id = article.value().attr("data-adid")?;
    let href = resolve_href(&article)?;
    if !href.starts_with(AD_LINK_PREFIX) {
        return None;
    }
    Some(Ad {
        id: ad_id.to_owned(),
        title: resolve_title(&article),
        link: format!("{AD_HOST}{href}"),
        image_url: resolve_image(&article),
    })
}

/// Resolves the advertisement link from title anchors or article fallback.
///
/// # Arguments
///
/// * `article` - Article element reference from the document.
///
/// # Returns
///
/// * `Option<String>` - Href value when present.
fn resolve_href(article: &ElementRef<'_>) -> Option<String> {
    select_with_fallback(article, TITLE_LINK_SELECTOR, TITLE_LINK_FALLBACK)
        .and_then(|element| element.value().attr("href").map(str::to_owned))
        .or_else(|| article.value().attr("data-href").map(str::to_owned))
}

/// Finds the preferred element with fallback.
///
/// # Arguments
///
/// * `article` - Article element reference from the document.
/// * `preferred_pattern` - Primary selector pattern.
/// * `fallback_pattern` - Fallback selector pattern.
///
/// # Returns
///
/// * `Option<ElementRef<'_>>` - First matching element when present.
fn select_with_fallback<'a>(
    article: &'a ElementRef<'a>,
    preferred_pattern: &str,
    fallback_pattern: &str,
) -> Option<ElementRef<'a>> {
    if let Ok(preferred) = parse_selector(preferred_pattern)
        && let Some(element) = article.select(&preferred).next()
    {
        return Some(element);
    }
    let Ok(fallback) = parse_selector(fallback_pattern) else {
        return None;
    };
    article.select(&fallback).next()
}

/// Resolves human readable title text.
///
/// # Arguments
///
/// * `article` - Article element reference from the document.
///
/// # Returns
///
/// * `String` - Trimmed title text or an empty string.
fn resolve_title(article: &ElementRef<'_>) -> String {
    select_with_fallback(article, TITLE_LINK_SELECTOR, TITLE_LINK_FALLBACK)
        .map(|element| element.text().collect::<String>().trim().to_owned())
        .filter(|title| !title.is_empty())
        .unwrap_or_default()
}

/// Resolves the best image URL for one article.
///
/// # Arguments
///
/// * `article` - Article element reference from the document.
///
/// # Returns
///
/// * `Option<String>` - Upgraded image URL when present.
fn resolve_image(article: &ElementRef<'_>) -> Option<String> {
    let img = select_with_fallback(article, IMAGE_SELECTOR, IMAGE_FALLBACK)?;
    best_source(&img).map(|src| upgrade_image_url(&src))
}

/// Picks the highest resolution candidate from srcset or src.
///
/// # Arguments
///
/// * `img` - Image element reference.
///
/// # Returns
///
/// * `Option<String>` - Raw image source when present.
fn best_source(img: &ElementRef<'_>) -> Option<String> {
    img.value()
        .attr("srcset")
        .and_then(|srcset| {
            srcset
                .split(',')
                .next_back()
                .and_then(|candidate| candidate.split_whitespace().next())
                .map(str::to_owned)
        })
        .or_else(|| img.value().attr("src").map(str::to_owned))
}

/// Upgrades an image URL to the high resolution variant.
///
/// # Arguments
///
/// * `src` - Raw image source URL.
///
/// # Returns
///
/// * `String` - Image URL with the high resolution rule applied.
fn upgrade_image_url(src: &str) -> String {
    src.split('?').next().map_or_else(
        || src.to_owned(),
        |base| format!("{base}{IMAGE_RULE_SUFFIX}"),
    )
}

#[cfg(test)]
mod tests {
    use std::error::Error;

    use scraper::Selector;

    use crate::kleinanzeigen::{parse_document, parse_selector, upgrade_image_url};

    #[test]
    fn parses_article_selector() {
        assert!(
            parse_selector("article[data-adid]").is_ok(),
            "article selector must parse.",
        );
    }

    #[test]
    fn upgrades_image_url() {
        let upgraded = upgrade_image_url("https://example.com/img.jpg?rule=old");
        assert_eq!(
            upgraded, "https://example.com/img.jpg?rule=$_59.AUTO",
            "image URL must use the high resolution rule.",
        );
    }

    #[test]
    fn rejects_invalid_selector_with_context() {
        let error = parse_selector("<failing selector>");
        assert!(error.is_err(), "invalid selector must fail.");
        let Err(error) = error else { return };
        let rendered = format!("{error}");
        assert!(
            rendered.contains("<failing selector>"),
            "selector error must contain the pattern.",
        );
        assert!(
            error.source().is_some(),
            "selector error must keep its cause."
        );
    }

    #[test]
    fn finds_article_identifier() {
        let ads = parse_document("<article data-adid=\"42\"></article>");
        assert!(ads.is_ok(), "parsing must succeed.");
        let Ok(ads) = ads else { return };
        assert!(ads.is_empty(), "article without link must be skipped.");
        let parsed = Selector::parse("article[data-adid]");
        assert!(parsed.is_ok(), "selector must parse.");
        let Ok(parsed) = parsed else { return };
        assert!(
            format!("{parsed:?}").contains("article"),
            "selector must parse article.",
        );
    }
}
