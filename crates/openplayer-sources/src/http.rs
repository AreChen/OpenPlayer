use super::{Error, Result, Stream};
use reqwest::{
    Method,
    blocking::{Client, RequestBuilder, Response},
    header::{AUTHORIZATION, CONTENT_TYPE, HeaderValue},
    redirect::Policy,
};
use serde_json::Value;
use std::{io::Read, time::Duration};
use url::Url;

pub const MAX_RESPONSE: u64 = 16 * 1024 * 1024;

pub struct Http {
    client: Client,
    pub base: Url,
    authorization: Option<HeaderValue>,
}

pub fn valid_url(url: &Url) -> bool {
    matches!(url.scheme(), "http" | "https")
        && url.host().is_some()
        && url.username().is_empty()
        && url.password().is_none()
        && url.fragment().is_none()
}

pub fn endpoint(value: &str) -> Result<Url> {
    let mut base = Url::parse(value.trim()).map_err(|_| Error::InvalidInput)?;
    if !valid_url(&base) || base.query().is_some() || value.contains(['\\', '\r', '\n']) {
        return Err(Error::InvalidInput);
    }
    if !base.path().ends_with('/') {
        base.path_segments_mut()
            .map_err(|_| Error::InvalidInput)?
            .push("");
    }
    Ok(base)
}

impl Http {
    pub fn new(value: &str) -> Result<Self> {
        let base = endpoint(value)?;
        let mut builder = Client::builder();
        if matches!(base.host(), Some(url::Host::Ipv4(ip)) if ip.is_loopback())
            || matches!(base.host(), Some(url::Host::Ipv6(ip)) if ip.is_loopback())
        {
            builder = builder.no_proxy();
        }
        let client = builder
            .connect_timeout(Duration::from_secs(6))
            .timeout(Duration::from_secs(20))
            .redirect(Policy::none())
            .build()
            .map_err(|_| Error::Offline)?;
        Ok(Self {
            client,
            base,
            authorization: None,
        })
    }

    pub fn authorize(&mut self, value: &str) -> Result<()> {
        let mut auth = HeaderValue::from_str(value).map_err(|_| Error::InvalidInput)?;
        auth.set_sensitive(true);
        self.authorization = Some(auth);
        Ok(())
    }

    /// Only relative paths built from validated segments, never URLs provided by a server.
    pub fn url(&self, path: &str) -> Result<Url> {
        let mut url = self.base.clone();
        if !path.is_empty() {
            let mut segments = url.path_segments_mut().map_err(|_| Error::InvalidInput)?;
            segments.pop_if_empty();
            for part in path.split('/') {
                segment(part)?;
                segments.push(part);
            }
        }
        Ok(url)
    }

    pub fn request(&self, method: Method, url: Url) -> Result<RequestBuilder> {
        self.check_origin(&url)?;
        let mut builder = self.client.request(method, url);
        if let Some(header) = &self.authorization {
            builder = builder.header(AUTHORIZATION, header.clone());
        }
        Ok(builder)
    }

    pub fn get(&self, path: &str) -> Result<RequestBuilder> {
        self.request(Method::GET, self.url(path)?)
    }

    pub fn post(&self, path: &str, data: Value) -> Result<RequestBuilder> {
        Ok(self
            .request(Method::POST, self.url(path)?)?
            .header(CONTENT_TYPE, "application/json")
            .body(data.to_string()))
    }

    pub fn stream(&self, url: Url) -> Result<Stream> {
        self.check_origin(&url)?;
        let mut headers = vec![];
        if let Some(value) = &self.authorization {
            headers.push((
                "Authorization".to_string(),
                value.to_str().map_err(|_| Error::InvalidInput)?.to_owned(),
            ));
        }
        Ok(Stream {
            url: url.to_string(),
            headers,
        })
    }

    fn check_origin(&self, url: &Url) -> Result<()> {
        if !valid_url(url)
            || url.origin() != self.base.origin()
            || !url.path().starts_with(self.base.path())
        {
            return Err(Error::InvalidResponse);
        }
        Ok(())
    }
}

pub fn segment(value: &str) -> Result<&str> {
    if matches!(value, "" | "." | "..")
        || value.contains(['/', '\\'])
        || value.chars().any(char::is_control)
    {
        return Err(Error::InvalidInput);
    }
    Ok(value)
}

pub fn status(code: u16) -> Error {
    match code {
        401 => Error::Unauthorized,
        403 => Error::Forbidden,
        404 | 410 => Error::Missing,
        408 | 504 => Error::Timeout,
        _ => Error::Http(code),
    }
}

pub fn send(request: RequestBuilder) -> Result<Response> {
    let res = request.send().map_err(|err| {
        if err.is_timeout() {
            Error::Timeout
        } else if err.is_builder() {
            Error::InvalidInput
        } else {
            Error::Offline
        }
    })?;
    if !res.status().is_success() {
        return Err(status(res.status().as_u16()));
    }
    Ok(res)
}

pub fn read(response: Response, max_bytes: u64) -> Result<Vec<u8>> {
    if response.content_length().is_some_and(|len| len > max_bytes) {
        return Err(Error::TooLarge);
    }
    let mut data = Vec::new();
    response
        .take(max_bytes + 1)
        .read_to_end(&mut data)
        .map_err(|_| Error::Offline)?;
    if data.len() as u64 > max_bytes {
        return Err(Error::TooLarge);
    }
    Ok(data)
}

pub fn json(request: RequestBuilder) -> Result<Value> {
    serde_json::from_slice(&read(send(request)?, MAX_RESPONSE)?).map_err(|_| Error::InvalidResponse)
}

/// Permit raster bytes only. Neither data URLs nor executable image formats are returned.
pub fn image(request: RequestBuilder) -> Result<Vec<u8>> {
    let bytes = read(send(request)?, 8 * 1024 * 1024)?;
    if bytes.starts_with(b"\xff\xd8\xff")
        || bytes.starts_with(b"\x89PNG\r\n\x1a\n")
        || (bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP"))
    {
        return Ok(bytes);
    }
    Err(Error::InvalidResponse)
}

pub fn string(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

pub fn number(value: &Value) -> Option<u32> {
    value.as_u64().and_then(|v| v.try_into().ok())
}
