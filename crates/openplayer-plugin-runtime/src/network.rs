//! Text-only, bounded requests to the URL in a user-facing field.
use anyhow::{Result, ensure};
use reqwest::{Client, Url, redirect::Policy};
use std::{
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

pub fn http_url(input: &str) -> Result<Url> {
    let input = input.trim();
    ensure!(
        input.len() <= 4096 && !input.chars().any(char::is_control),
        "Invalid URL"
    );
    let url = Url::parse(input)?;
    ensure!(
        matches!(url.scheme(), "http" | "https")
            && url.host().is_some()
            && url.username().is_empty()
            && url.password().is_none(),
        "Expected HTTP(S) URL without embedded credentials"
    );
    Ok(url)
}

pub fn fetch_text(input: &str, cancelled: &AtomicBool) -> Result<String> {
    let url = http_url(input)?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    runtime.block_on(async {
        let read = async {
            let client = Client::builder()
                .timeout(Duration::from_secs(15))
                .redirect(Policy::none())
                .build()?;
            let mut response = client
                .get(url)
                .send()
                .await
                .map_err(reqwest::Error::without_url)?;
            ensure!(response.status().is_success(), "HTTP {}", response.status());
            let mut data = Vec::new();
            while let Some(chunk) = response
                .chunk()
                .await
                .map_err(reqwest::Error::without_url)?
            {
                ensure!(
                    data.len() + chunk.len() <= 512 * 1024,
                    "Response exceeds 512 KiB"
                );
                data.extend_from_slice(&chunk);
            }
            Ok(String::from_utf8(data)?)
        };
        let mut read = std::pin::pin!(read);
        loop {
            ensure!(!cancelled.load(Ordering::Relaxed), "Request cancelled");
            if let Ok(result) = tokio::time::timeout(Duration::from_millis(50), &mut read).await {
                return result;
            }
        }
    })
}

#[test]
fn network_scope_and_cancellation() {
    for url in [
        "file:///etc/passwd",
        "data:text/plain,x",
        "https://user:pass@example.com",
        "http://bad\naddress",
    ] {
        assert!(http_url(url).is_err());
    }
    assert!(
        fetch_text("https://example.com", &AtomicBool::new(true))
            .unwrap_err()
            .to_string()
            .contains("cancelled")
    );
}
