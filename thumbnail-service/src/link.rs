//! Pictures that pages link to on other sites ([`picture_link`]), fetched
//! here so that a visitor's browser only ever talks to SciStarter.
//!
//! Only an address the frontend signed is served, so the service fetches
//! what the site chose to show and never what a stranger names. What it
//! fetches was still typed by whoever wrote the page, though, so a link is
//! followed only to the public internet: never to an address on this
//! machine or its network, checked for every host it is sent to, and
//! connected to at the very address that was checked.

use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Error, anyhow, bail};
use image::ImageFormat;
use picture_link::Signer;
use poem::http::{StatusCode, header};
use poem::web::{Data, Path, Query};
use poem::{Response, handler};
use sha2::{Digest, Sha256};
use url::Url;

use super::{CACHE_CONTROL, CACHE_DIR, ThumbnailParams, resize_image, save_to_cache};

/// The largest picture fetched.
const MAX_BYTES: usize = 10 * 1024 * 1024;

/// How many redirects a link is followed through.
const MAX_REDIRECTS: usize = 3;

/// How long fetching a picture may take, all told.
const TIMEOUT: Duration = Duration::from_secs(10);

/// How long a link that couldn't be fetched is left alone before it's tried
/// again, so that a page linking to a dead picture doesn't have every one of
/// its views wait on it.
const RETRY_AFTER: Duration = Duration::from_secs(60 * 60);

/// The links that couldn't be fetched, by cache name, with when.
static FAILED: LazyLock<Mutex<HashMap<String, Instant>>> = LazyLock::new(Default::default);

#[handler]
pub async fn link(
    Path((tag, encoded)): Path<(String, String)>,
    Query(params): Query<ThumbnailParams>,
    signer: Data<&Signer>,
) -> Response {
    let Some(url) = signer.verify(&tag, &encoded) else {
        return not_found();
    };
    let name = format!("{:x}", Sha256::digest(url.as_str()));
    let cached = cache_path(&name, &params);
    if let Ok(data) = tokio::fs::read(&cached).await
        && let Some(format) = picture_format(&data)
    {
        return picture(format, data, "hit");
    }
    if failed_lately(&name) {
        return not_found();
    }

    let fetched = match fetch(url.clone()).await {
        Ok(bytes) => bytes,
        Err(e) => {
            eprintln!("Failed to fetch {url}: {e}");
            FAILED.lock().unwrap().insert(name, Instant::now());
            return not_found();
        }
    };
    let Some(format) = picture_format(&fetched) else {
        eprintln!("Not a picture: {url}");
        FAILED.lock().unwrap().insert(name, Instant::now());
        return not_found();
    };

    let data = if params.w.is_none() && params.h.is_none() {
        fetched
    } else {
        match resize_image(&fetched, &params, format) {
            Ok(data) => data,
            Err(e) => {
                eprintln!("Failed to resize {url}: {e}, serving original");
                return picture(format, fetched, "miss");
            }
        }
    };
    if let Err(e) = save_to_cache(&cached, &data).await {
        eprintln!("Warning: failed to cache {}: {e}", cached.display());
    }
    picture(format, data, "miss")
}

fn not_found() -> Response {
    Response::builder()
        .status(StatusCode::NOT_FOUND)
        .body("Not found")
}

fn picture(format: ImageFormat, data: Vec<u8>, cache: &'static str) -> Response {
    Response::builder()
        .status(StatusCode::OK)
        .content_type(format.to_mime_type())
        .header(header::CACHE_CONTROL, CACHE_CONTROL)
        .header("X-Cache", cache)
        .body(data)
}

/// Where the picture `name` is cached at the size `params` asks for.
fn cache_path(name: &str, params: &ThumbnailParams) -> PathBuf {
    let size = match (params.w, params.h) {
        (None, None) => "original".to_string(),
        (w, h) => format!(
            "w{}_h{}",
            w.map_or("auto".to_string(), |w| w.to_string()),
            h.map_or("auto".to_string(), |h| h.to_string())
        ),
    };
    PathBuf::from(CACHE_DIR)
        .join("-link")
        .join(format!("{name}_{size}"))
}

/// Whether fetching the picture `name` failed within [`RETRY_AFTER`]. Older
/// failures are forgotten.
fn failed_lately(name: &str) -> bool {
    let mut failed = FAILED.lock().unwrap();
    failed.retain(|_, when| when.elapsed() < RETRY_AFTER);
    failed.contains_key(name)
}

/// What kind of picture `data` is, if it's one a page can show.
fn picture_format(data: &[u8]) -> Option<ImageFormat> {
    let format = image::guess_format(data).ok()?;
    matches!(
        format,
        ImageFormat::Jpeg | ImageFormat::Png | ImageFormat::Gif | ImageFormat::WebP
    )
    .then_some(format)
}

/// The picture at `url`, followed through redirects, each to the public
/// internet only.
async fn fetch(mut url: Url) -> Result<Vec<u8>, Error> {
    let deadline = Instant::now() + TIMEOUT;
    for _ in 0..=MAX_REDIRECTS {
        let address = public_address(&url).await?;
        let host = url
            .host_str()
            .ok_or_else(|| anyhow!("no host"))?
            .to_string();
        let left = deadline.saturating_duration_since(Instant::now());
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .resolve(&host, address)
            .timeout(left)
            .build()?;
        let mut response = client.get(url.clone()).send().await?;

        if response.status().is_redirection() {
            let location = response
                .headers()
                .get(header::LOCATION)
                .and_then(|location| location.to_str().ok())
                .ok_or_else(|| anyhow!("redirect without a location"))?;
            url = url.join(location)?;
            continue;
        }
        if !response.status().is_success() {
            bail!("upstream returned {}", response.status());
        }
        if response
            .content_length()
            .is_some_and(|n| n > MAX_BYTES as u64)
        {
            bail!("larger than {MAX_BYTES} bytes");
        }
        let mut body = Vec::new();
        while let Some(chunk) = response.chunk().await? {
            body.extend_from_slice(&chunk);
            if body.len() > MAX_BYTES {
                bail!("larger than {MAX_BYTES} bytes");
            }
        }
        return Ok(body);
    }
    bail!("more than {MAX_REDIRECTS} redirects")
}

/// The address to reach `url` at, if it's a web address on the public
/// internet, at the usual port. A name is looked up, and refused if any of
/// its addresses isn't public, so that a name can't be pointed somewhere
/// private for one lookup and somewhere public for the next.
async fn public_address(url: &Url) -> Result<SocketAddr, Error> {
    let port = match (url.scheme(), url.port()) {
        ("http", None | Some(80)) => 80,
        ("https", None | Some(443)) => 443,
        _ => bail!("not a web address at its usual port"),
    };
    let addresses: Vec<SocketAddr> = match url.host() {
        Some(url::Host::Ipv4(ip)) => vec![SocketAddr::new(IpAddr::V4(ip), port)],
        Some(url::Host::Ipv6(ip)) => vec![SocketAddr::new(IpAddr::V6(ip), port)],
        Some(url::Host::Domain(name)) => tokio::net::lookup_host((name, port)).await?.collect(),
        None => bail!("no host"),
    };
    if addresses.is_empty() {
        bail!("no address");
    }
    if let Some(private) = addresses.iter().find(|address| !is_public(address.ip())) {
        bail!("{} isn't on the public internet", private.ip());
    }
    Ok(addresses[0])
}

/// Whether `ip` is an address on the public internet.
fn is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => is_public_v4(ip),
        IpAddr::V6(ip) => is_public_v6(ip),
    }
}

fn is_public_v4(ip: Ipv4Addr) -> bool {
    let [a, b, c, _] = ip.octets();
    !(ip.is_unspecified()
        || ip.is_loopback()
        || ip.is_private()
        || ip.is_link_local()
        || ip.is_broadcast()
        || ip.is_documentation()
        || ip.is_multicast()
        || a == 0
        || (a == 100 && (64..128).contains(&b))
        || (a == 192 && b == 0 && c == 0)
        || (a == 198 && (18..20).contains(&b))
        || a >= 240)
}

fn is_public_v6(ip: Ipv6Addr) -> bool {
    if let Some(v4) = ip.to_ipv4_mapped() {
        return is_public_v4(v4);
    }
    let segments = ip.segments();
    // NAT64 (64:ff9b::/96) reaches the IPv4 address in its last 32 bits.
    if segments[..6] == [0x64, 0xff9b, 0, 0, 0, 0] {
        let [.., hi, lo] = segments;
        return is_public_v4(Ipv4Addr::from((u32::from(hi) << 16) | u32::from(lo)));
    }
    !(ip.is_unspecified()
        || ip.is_loopback()
        || ip.is_multicast()
        || ip.is_unique_local()
        || ip.is_unicast_link_local()
        || (segments[0] == 0x2001 && segments[1] == 0xdb8)
        || segments[..4] == [0x100, 0, 0, 0]
        || segments[..6] == [0, 0, 0, 0, 0, 0])
}

#[cfg(test)]
mod tests {
    use assert2::check;

    use super::*;

    #[test]
    fn only_public_addresses_are_public() {
        for private in [
            "127.0.0.1",
            "10.1.2.3",
            "172.16.0.1",
            "192.168.1.1",
            "169.254.169.254",
            "100.64.0.1",
            "0.0.0.0",
            "255.255.255.255",
            "198.18.0.1",
            "::1",
            "::",
            "fc00::1",
            "fe80::1",
            "::ffff:127.0.0.1",
            "64:ff9b::a00:1",
            "2001:db8::1",
            "::7f00:1",
        ] {
            check!(!is_public(private.parse().unwrap()), "{private}");
        }
        for public in [
            "93.184.216.34",
            "1.1.1.1",
            "2606:4700::1111",
            "64:ff9b::101:101",
        ] {
            check!(is_public(public.parse().unwrap()), "{public}");
        }
    }

    #[tokio::test]
    async fn a_link_reaches_only_the_public_internet_at_the_usual_port() {
        for refused in [
            "http://127.0.0.1/a.png",
            "http://[::1]/a.png",
            "http://localhost/a.png",
            "https://93.184.216.34:8443/a.png",
            "ftp://93.184.216.34/a.png",
        ] {
            check!(
                public_address(&Url::parse(refused).unwrap()).await.is_err(),
                "{refused}"
            );
        }
        check!(
            public_address(&Url::parse("https://93.184.216.34/a.png").unwrap())
                .await
                .is_ok()
        );
    }

    #[test]
    fn only_pictures_a_page_shows_are_served() {
        check!(picture_format(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR") == Some(ImageFormat::Png));
        check!(picture_format(b"<html><body>Not here</body></html>") == None);
    }

    #[test]
    fn each_size_is_cached_apart() {
        let at = |w, h| cache_path("abc", &ThumbnailParams { w, h });
        check!(at(None, None).ends_with("-link/abc_original"));
        check!(at(Some(300), None).ends_with("-link/abc_w300_hauto"));
        check!(at(Some(300), Some(200)) != at(Some(300), None));
    }
}
