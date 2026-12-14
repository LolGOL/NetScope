use super::{Error, Request, contract::*};
use reqwest::{Client, Response, Url, header};
use serde::de::DeserializeOwned;
use std::time::{Duration, SystemTime};

pub(super) const REFRESH: Duration = Duration::from_secs(15 * 60);
pub(super) const STALE: Duration = Duration::from_secs(30 * 60);
pub(super) const TIMEOUT: Duration = Duration::from_secs(16);
const HOST: &str = "https://api.stealthsurf.net";
const ANALYTICS_LIMIT: usize = 1024 * 1024;
const NETWORK_LIMIT: usize = 64 * 1024;

pub(super) fn client() -> Result<Client, Error> {
    Client::builder()
        .tls_backend_native()
        .https_only(true)
        .redirect(reqwest::redirect::Policy::none())
        .retry(reqwest::retry::never())
        .no_proxy()
        .no_gzip()
        .no_brotli()
        .no_deflate()
        .no_zstd()
        .connect_timeout(Duration::from_secs(12))
        .timeout(TIMEOUT)
        .build()
        .map_err(|_| Error::Transport)
}

fn url(request: &Request) -> Url {
    let mut url = Url::parse(&format!("{HOST}/public/radar/")).expect("fixed Radar base URL");
    let mut segments = url.path_segments_mut().expect("HTTPS path");
    segments.pop_if_empty();
    match request {
        Request::Network => {
            segments.push("network");
        }
        Request::Analytics(Scope::Summary { .. }) => {
            segments.push("summary");
        }
        Request::Analytics(Scope::Region { region, .. }) => {
            segments.push("region").push(region.as_str());
        }
        Request::Analytics(Scope::Isp { asn, .. }) => {
            segments.push("isp").push(&asn.to_string());
        }
    }
    drop(segments);

    if let Request::Analytics(scope) = request {
        let mut q = url.query_pairs_mut();
        match scope {
            Scope::Summary { window, country } => {
                q.append_pair("window", window.query());
                if let Some(country) = country {
                    q.append_pair("country", country.as_str());
                }
            }
            Scope::Region {
                window,
                net_type,
                asn,
                ..
            } => {
                q.append_pair("window", window.query())
                    .append_pair("net_type", net_type.query());
                if let Some(asn) = asn {
                    q.append_pair("asn", &asn.to_string());
                }
            }
            Scope::Isp {
                window,
                country,
                region,
                ..
            } => {
                q.append_pair("window", window.query());
                if let Some(country) = country {
                    q.append_pair("country", country.as_str());
                }
                if let Some(region) = region {
                    q.append_pair("region", region.as_str());
                }
            }
        }
    }
    url
}

pub(super) struct Reply {
    pub data: Data,
    pub received_at: SystemTime,
    pub server_date: Option<SystemTime>,
    pub policy: Policy,
    pub body_bytes: usize,
}

#[derive(Clone, Copy, Debug)]
pub(super) enum Policy {
    ViewOnly,
    Reusable {
        fresh_for: Duration,
        allow_stale: bool,
        allow_stale_capture: bool,
    },
}

pub(super) async fn fetch(client: &Client, request: &Request) -> Result<Reply, Error> {
    let response = client
        .get(url(request))
        .header(header::ACCEPT, "application/json")
        .header(header::ACCEPT_ENCODING, "identity")
        .send()
        .await
        .map_err(transport_error)?;
    read(response, request).await
}

pub(super) async fn read(mut response: Response, request: &Request) -> Result<Reply, Error> {
    let status = response.status().as_u16();
    if status != 200 {
        return Err(Error::Http {
            status,
            retry_after: retry_after(response.headers(), SystemTime::now()),
        });
    }

    let headers = response.headers();
    if !headers
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(';').next())
        .is_some_and(|media| media.trim().eq_ignore_ascii_case("application/json"))
        || headers
            .get_all(header::CONTENT_ENCODING)
            .iter()
            .any(|value| !value.as_bytes().eq_ignore_ascii_case(b"identity"))
    {
        return Err(Error::Contract);
    }

    // With identity encoding the streamed byte count is the decoded byte count.
    let limit = match request {
        Request::Network => NETWORK_LIMIT,
        Request::Analytics(_) => ANALYTICS_LIMIT,
    };
    if response
        .content_length()
        .is_some_and(|length| length > limit as u64)
    {
        return Err(Error::BodyLimit);
    }
    let started = tokio::time::Instant::now();
    let server_date = date(headers, header::DATE);
    let policy = cache_policy(headers, SystemTime::now());
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(transport_error)? {
        if chunk.len() > limit - bytes.len() {
            return Err(Error::BodyLimit);
        }
        bytes.extend_from_slice(&chunk);
    }
    let policy = match policy {
        Policy::Reusable {
            fresh_for,
            allow_stale,
            allow_stale_capture,
        } => Policy::Reusable {
            fresh_for: fresh_for.saturating_sub(started.elapsed()),
            allow_stale,
            allow_stale_capture,
        },
        Policy::ViewOnly => Policy::ViewOnly,
    };
    Ok(Reply {
        received_at: SystemTime::now(),
        server_date,
        policy: if matches!(request, Request::Network) {
            Policy::ViewOnly
        } else {
            policy
        },
        data: decode(request, &bytes)?,
        body_bytes: bytes.len(),
    })
}

fn transport_error(error: reqwest::Error) -> Error {
    if error.is_timeout() {
        Error::Timeout
    } else {
        Error::Transport
    }
}

fn date(headers: &header::HeaderMap, name: header::HeaderName) -> Option<SystemTime> {
    httpdate::parse_http_date(headers.get(name)?.to_str().ok()?).ok()
}

fn retry_after(headers: &header::HeaderMap, now: SystemTime) -> Option<Duration> {
    let value = headers.get(header::RETRY_AFTER)?.to_str().ok()?.trim();
    if !value.is_empty() && value.bytes().all(|byte| byte.is_ascii_digit()) {
        return Some(Duration::from_secs(value.parse().unwrap_or(u64::MAX)));
    }
    Some(
        httpdate::parse_http_date(value)
            .ok()?
            .duration_since(now)
            .unwrap_or_default(),
    )
}

fn cache_policy(headers: &header::HeaderMap, now: SystemTime) -> Policy {
    if headers.get_all(header::VARY).iter().any(|line| {
        line.to_str()
            .map_or(true, |line| line.split(',').any(|part| part.trim() == "*"))
    }) {
        return Policy::ViewOnly;
    }
    let mut max_age: Option<u64> = None;
    let mut allow_stale = true;
    for line in headers.get_all(header::CACHE_CONTROL) {
        let Ok(line) = line.to_str() else {
            return Policy::ViewOnly;
        };
        // Split only outside quoted values, including extension directives.
        let mut quoted = false;
        let mut escaped = false;
        for directive in line.split(|ch| {
            if escaped {
                escaped = false;
                return false;
            }
            if quoted && ch == '\\' {
                escaped = true;
            }
            if ch == '"' {
                quoted = !quoted;
            }
            ch == ',' && !quoted
        }) {
            let (name, value) = directive.split_once('=').unwrap_or((directive, ""));
            match name.trim().to_ascii_lowercase().as_str() {
                "no-store" | "no-cache" => return Policy::ViewOnly,
                "must-revalidate" => allow_stale = false,
                "max-age" => {
                    let Ok(value) = value.trim().trim_matches('"').parse::<u64>() else {
                        return Policy::ViewOnly;
                    };
                    if max_age.replace(value).is_some() {
                        return Policy::ViewOnly;
                    }
                }
                _ => {}
            }
        }
        if quoted {
            return Policy::ViewOnly;
        }
    }
    let server_date = date(headers, header::DATE);
    let age = headers
        .get(header::AGE)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<u64>().ok())
        .map(Duration::from_secs)
        .unwrap_or_default()
        .max(
            server_date
                .and_then(|date| now.duration_since(date).ok())
                .unwrap_or_default(),
        );
    let explicit_lifetime = max_age.map(Duration::from_secs).or_else(|| {
        date(headers, header::EXPIRES).map(|expires| {
            expires
                .duration_since(server_date.unwrap_or(now))
                .unwrap_or_default()
        })
    });
    Policy::Reusable {
        fresh_for: explicit_lifetime
            .unwrap_or(STALE)
            .saturating_sub(age)
            .min(STALE),
        allow_stale,
        allow_stale_capture: allow_stale && explicit_lifetime.is_none(),
    }
}

fn payload<T: DeserializeOwned>(bytes: &[u8]) -> Result<T, Error> {
    let envelope: Envelope<T> = serde_json::from_slice(bytes).map_err(|_| Error::Contract)?;
    if envelope.status && envelope.status_code == 200 {
        Ok(envelope.data)
    } else {
        Err(Error::Contract)
    }
}

fn filter_matches<T: PartialEq>(field: &Field<T>, requested: Option<&T>) -> bool {
    match (field, requested) {
        (Field::Missing, _) | (Field::Null, None) => true,
        (Field::Value(returned), Some(expected)) => returned == expected,
        _ => false,
    }
}

pub(super) fn decode(request: &Request, bytes: &[u8]) -> Result<Data, Error> {
    let (window, data) = match request {
        Request::Network => {
            let network: VisibleNetwork = payload(bytes)?;
            if matches!(network.asn, Field::Missing)
                && matches!(network.is_datacenter, Field::Missing)
                && matches!(network.country_code, Field::Missing)
            {
                return Err(Error::Contract);
            }
            return Ok(Data::VisibleNetwork(network));
        }
        Request::Analytics(Scope::Summary { window, country }) => {
            let result: Summary = payload(bytes)?;
            if !filter_matches(&result.country_code, country.as_ref()) {
                return Err(Error::Contract);
            }
            (*window, Data::Summary(result))
        }
        Request::Analytics(Scope::Region {
            window,
            region,
            asn,
            net_type,
        }) => {
            let result: Region = payload(bytes)?;
            let net_type = match net_type {
                NetworkFilter::All => NetworkType::All,
                NetworkFilter::Fixed => NetworkType::Fixed,
                NetworkFilter::Mobile => NetworkType::Mobile,
            };
            if &result.region.region_code != region
                || !filter_matches(&result.asn, asn.as_ref())
                || !filter_matches(&result.net_type, Some(&net_type))
            {
                return Err(Error::Contract);
            }
            (*window, Data::Region(result))
        }
        Request::Analytics(Scope::Isp {
            window,
            asn,
            country,
            region,
        }) => {
            let result: Isp = payload(bytes)?;
            if result.isp.asn != *asn
                || !filter_matches(&result.country_code, country.as_ref())
                || !filter_matches(&result.region_code, region.as_ref())
            {
                return Err(Error::Contract);
            }
            (*window, Data::Isp(result))
        }
    };
    if data.analytics().is_some_and(|value| value.window == window) {
        Ok(data)
    } else {
        Err(Error::Contract)
    }
}

#[cfg(test)]
mod tests;
