mod link;

use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::Error;
use image::metadata::Orientation;
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader};
use object_store::ObjectStore;
use object_store::aws::AmazonS3Builder;
use object_store::path::Path as ObjectPath;
use picture_link::Signer;
use poem::http::{StatusCode, header};
use poem::listener::TcpListener;
#[cfg(not(debug_assertions))]
use poem::listener::{Listener, RustlsCertificate, RustlsConfig};
use poem::middleware::SetHeader;
use poem::web::{Data, Query, RealIp};
use poem::{Endpoint, EndpointExt, Route, Server, get, handler};
use serde::Deserialize;

const MEDIA_BASE: &str = "https://media.scistarter.org";
const CACHE_DIR: &str = "./cache";
const CACHE_CONTROL: &str = "public, max-age=2592000, immutable";

#[derive(Debug, Deserialize)]
struct ThumbnailParams {
    w: Option<u32>,
    h: Option<u32>,
}

/// Build the cache file path for a given request path and size.
///
/// The cache layout mirrors the upstream path structure with an added
/// size suffix before the extension. For example, a request for
/// `/images/photo.jpg?w=300` caches as `./cache/images/photo_w300.jpg`.
fn cache_path(request_path: &str, params: &ThumbnailParams) -> PathBuf {
    let clean = request_path.trim_start_matches('/');

    let size_suffix = match (params.w, params.h) {
        (Some(w), Some(h)) => format!("_{}x{}", w, h),
        (Some(w), None) => format!("_w{}", w),
        (None, Some(h)) => format!("_h{}", h),
        (None, None) => String::new(),
    };

    let path = Path::new(clean);
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("file");
    let ext = path.extension().and_then(|s| s.to_str()).unwrap_or("");

    let filename = if ext.is_empty() {
        format!("{}{}", stem, size_suffix)
    } else {
        format!("{}{}.{}", stem, size_suffix, ext)
    };

    let mut result = PathBuf::from(CACHE_DIR);
    if let Some(parent) = path.parent() {
        result.push(parent);
    }
    result.push(filename);
    result
}

/// Content type for supported image extensions.
fn content_type_for_ext(ext: &str) -> &str {
    match ext.to_ascii_lowercase().as_str() {
        "jpg" | "jpeg" => "image/jpeg",
        "png" => "image/png",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "bmp" => "image/bmp",
        "tiff" | "tif" => "image/tiff",
        "avif" => "image/avif",
        _ => "application/octet-stream",
    }
}

/// Map a file extension to an image::ImageFormat for encoding.
fn image_format_for_ext(ext: &str) -> Option<ImageFormat> {
    match ext.to_ascii_lowercase().as_str() {
        "jpg" | "jpeg" => Some(ImageFormat::Jpeg),
        "png" => Some(ImageFormat::Png),
        "gif" => Some(ImageFormat::Gif),
        "webp" => Some(ImageFormat::WebP),
        "bmp" => Some(ImageFormat::Bmp),
        "tiff" | "tif" => Some(ImageFormat::Tiff),
        "avif" => Some(ImageFormat::Avif),
        _ => None,
    }
}

const FAVICON: &[u8] = include_bytes!("../../frontend/static/favicon.ico");

#[handler]
async fn favicon() -> poem::Response {
    poem::Response::builder()
        .status(StatusCode::OK)
        .content_type("image/x-icon")
        .header("Cache-Control", CACHE_CONTROL)
        .body(FAVICON.to_vec())
}

#[handler]
async fn thumbnail(
    req: &poem::Request,
    Query(params): Query<ThumbnailParams>,
    RealIp(real_ip): RealIp,
    uploads: Data<&Arc<dyn ObjectStore>>,
) -> poem::Response {
    let request_path = req.uri().path();

    let ext = Path::new(request_path)
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_string();

    // Only serve resizable image formats
    let Some(output_format) = image_format_for_ext(&ext) else {
        return poem::Response::builder()
            .status(StatusCode::NOT_FOUND)
            .body("Not found");
    };
    let content_type = content_type_for_ext(&ext);

    // No resize requested — proxy the original image directly
    if params.w.is_none() && params.h.is_none() {
        return proxy_passthrough(request_path, content_type, &uploads).await;
    }

    // Check cache first
    let cached = cache_path(request_path, &params);
    if let Ok(data) = tokio::fs::read(&cached).await {
        return poem::Response::builder()
            .status(StatusCode::OK)
            .content_type(content_type)
            .header("Cache-Control", CACHE_CONTROL)
            .header("X-Cache", "hit")
            .body(data);
    }

    // Download the original — try uploads bucket first, then media.scistarter.org
    let bytes = match download_from_uploads(request_path, &uploads).await {
        Ok(b) => b,
        Err(_) => match download_from_media(request_path).await {
            Ok(b) => b,
            Err(e) => {
                eprintln!("Failed to download {}: {}", request_path, e);
                return poem::Response::builder()
                    .status(StatusCode::NOT_FOUND)
                    .body("Not found");
            }
        },
    };

    // Decode and resize
    let scaled = match resize_image(&bytes, &params, output_format) {
        Ok(data) => data,
        Err(e) => {
            eprintln!(
                "Failed to resize {} ({}): {} — serving original",
                request_path,
                real_ip.map_or("unknown".into(), |ip| ip.to_string()),
                e
            );
            return poem::Response::builder()
                .status(StatusCode::OK)
                .content_type(content_type)
                .header("Cache-Control", CACHE_CONTROL)
                .body(bytes);
        }
    };

    // Try to cache the result
    if let Err(e) = save_to_cache(&cached, &scaled).await {
        eprintln!("Warning: failed to cache {}: {}", cached.display(), e);
    }

    poem::Response::builder()
        .status(StatusCode::OK)
        .content_type(content_type)
        .header("Cache-Control", CACHE_CONTROL)
        .header("X-Cache", "miss")
        .body(scaled)
}

async fn proxy_passthrough(
    request_path: &str,
    content_type: &str,
    uploads: &Arc<dyn ObjectStore>,
) -> poem::Response {
    let bytes = match download_from_uploads(request_path, uploads).await {
        Ok(b) => b,
        Err(_) => match download_from_media(request_path).await {
            Ok(b) => b,
            Err(e) => {
                eprintln!("Failed to download {}: {}", request_path, e);
                return poem::Response::builder()
                    .status(StatusCode::NOT_FOUND)
                    .body("Not found");
            }
        },
    };

    poem::Response::builder()
        .status(StatusCode::OK)
        .content_type(content_type)
        .header("Cache-Control", CACHE_CONTROL)
        .body(bytes)
}

async fn download_from_uploads(
    request_path: &str,
    uploads: &Arc<dyn ObjectStore>,
) -> Result<Vec<u8>, Error> {
    let key = ObjectPath::from(request_path.trim_start_matches('/'));
    let result = uploads.get(&key).await?;
    Ok(result.bytes().await?.to_vec())
}

async fn download_from_media(request_path: &str) -> Result<Vec<u8>, Error> {
    let url = format!("{}{}", MEDIA_BASE, request_path);
    let response = reqwest::get(&url).await?;

    if !response.status().is_success() {
        anyhow::bail!("upstream returned {}", response.status());
    }

    Ok(response.bytes().await?.to_vec())
}

fn resize_image(
    data: &[u8],
    params: &ThumbnailParams,
    output_format: ImageFormat,
) -> Result<Vec<u8>, Error> {
    // Bound decoded image dimensions and allocation to prevent decompression
    // bombs: a small, highly-compressed input can otherwise decode to an
    // enormous bitmap and exhaust this service's memory.
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(20_000);
    limits.max_image_height = Some(20_000);
    limits.max_alloc = Some(256 * 1024 * 1024);

    let mut reader = ImageReader::new(Cursor::new(data)).with_guessed_format()?;
    reader.limits(limits);
    let mut decoder = reader.into_decoder()?;
    let orientation = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    let mut img = DynamicImage::from_decoder(decoder)?;
    img.apply_orientation(orientation);
    let (orig_w, orig_h) = (img.width(), img.height());

    let (target_w, target_h) = match (params.w, params.h) {
        (Some(w), Some(h)) => (w, h),
        (Some(w), None) => {
            let h = (w as f64 / orig_w as f64 * orig_h as f64).round() as u32;
            (w, h.max(1))
        }
        (None, Some(h)) => {
            let w = (h as f64 / orig_h as f64 * orig_w as f64).round() as u32;
            (w.max(1), h)
        }
        (None, None) => unreachable!(),
    };

    // Don't upscale
    let (target_w, target_h) = if target_w >= orig_w && target_h >= orig_h {
        (orig_w, orig_h)
    } else {
        (target_w, target_h)
    };

    let resized = img.resize(target_w, target_h, image::imageops::FilterType::Lanczos3);

    let mut buf = Cursor::new(Vec::new());
    resized.write_to(&mut buf, output_format)?;
    Ok(buf.into_inner())
}

async fn save_to_cache(path: &Path, data: &[u8]) -> Result<(), Error> {
    if let Some(parent) = path.parent() {
        tokio::fs::create_dir_all(parent).await?;
    }
    match tokio::fs::write(path, data).await {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::StorageFull => {
            eprintln!("Warning: not enough disk space to cache {}", path.display());
            Ok(())
        }
        Err(e) => Err(e.into()),
    }
}

/// The service's routes: thumbnails read from `uploads` first, and pictures
/// on other sites at the links `signer` signs.
fn app(uploads: Arc<dyn ObjectStore>, signer: Signer) -> impl Endpoint {
    Route::new()
        .at("/favicon.ico", get(favicon))
        .at(
            format!("{}/:tag/:encoded", picture_link::PREFIX),
            get(link::link),
        )
        .at("/*path", get(thumbnail))
        .data(uploads)
        .data(signer)
        // The pictures are public, and pages on other sites (the share
        // widget on a WordPress page above all) fetch them by script, as
        // media.scistarter.org lets them.
        .with(SetHeader::new().overriding(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*"))
}

#[tokio::main]
async fn main() -> Result<(), Error> {
    let default_addr = if cfg!(debug_assertions) {
        "0.0.0.0:3080"
    } else {
        "0.0.0.0:443"
    };
    let listen_on = std::env::var("LISTEN_ON").unwrap_or_else(|_| default_addr.to_string());

    let uploads: Arc<dyn ObjectStore> = Arc::new(
        AmazonS3Builder::new()
            .with_endpoint(env!("OBJECT_STORAGE_HOST"))
            .with_access_key_id(env!("OBJECT_STORAGE_KEY"))
            .with_secret_access_key(env!("OBJECT_STORAGE_SECRET"))
            .with_bucket_name("uploads")
            .with_region("us-east-1")
            .build()?,
    );

    let app = app(
        uploads,
        Signer::new(env!("OBJECT_STORAGE_SECRET").as_bytes()),
    );

    #[cfg(not(debug_assertions))]
    {
        let config = RustlsConfig::new().fallback(
            RustlsCertificate::new()
                .cert(env!("TLS_CERT"))
                .key(env!("TLS_KEY")),
        );

        eprintln!("thumbnail-service listening on {} (TLS)", listen_on);

        Server::new(TcpListener::bind(listen_on).rustls(config))
            .run(app)
            .await?;
    }

    #[cfg(debug_assertions)]
    {
        eprintln!("thumbnail-service listening on {}", listen_on);

        Server::new(TcpListener::bind(listen_on)).run(app).await?;
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use assert2::check;
    use object_store::memory::InMemory;
    use poem::test::TestClient;

    use super::*;

    /// Any site's scripts may fetch what the service serves, a refusal
    /// included.
    #[tokio::test]
    async fn any_site_may_fetch_by_script() {
        let client = TestClient::new(app(Arc::new(InMemory::new()), Signer::new(b"secret")));
        for path in ["/favicon.ico", "/not-a-picture.txt"] {
            let response = client
                .get(path)
                .header("Origin", "https://example.org")
                .send()
                .await;
            check!(
                response
                    .0
                    .headers()
                    .get(header::ACCESS_CONTROL_ALLOW_ORIGIN)
                    .map(|v| v.to_str().unwrap())
                    == Some("*"),
                "{path}"
            );
        }
    }

    /// A picture link is fetched only when the site signed it, and only from
    /// the public internet: one pointing here is refused, signed or not.
    #[tokio::test]
    async fn a_picture_link_needs_the_sites_signature_and_a_public_host() {
        let signer = Signer::new(b"secret");
        let client = TestClient::new(app(Arc::new(InMemory::new()), signer.clone()));
        let here = url::Url::parse("http://127.0.0.1:3080/favicon.ico").unwrap();

        let forged = Signer::new(b"guess").path(&here);
        client
            .get(&forged)
            .send()
            .await
            .assert_status(StatusCode::NOT_FOUND);

        let signed = signer.path(&here);
        client
            .get(&signed)
            .send()
            .await
            .assert_status(StatusCode::NOT_FOUND);
    }
}
