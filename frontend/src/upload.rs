use anyhow::Result;
use poem::{
    Body, Endpoint, IntoResponse, Response, Route, get, handler,
    http::{StatusCode, header::CONTENT_TYPE},
    post, put,
    web::{Form, Json, Multipart, Path, Query},
};
use serde::{Deserialize, Serialize};
use std::sync::{Arc, LazyLock};
use tokio::io::AsyncReadExt;
use tracing::error;
use ulid::Ulid;

use crate::admin::UploadSuccessResponse;
use crate::gourl::ProgramQuery;
use crate::middleware::authorization::Authenticated;
use common::service::log_activity;
use sailfish::TemplateOnce;

pub mod kind;
pub mod processing;
pub mod rehost;
pub mod storage;

use crate::middleware::error_pages::error_response;
use kind::{MAX_UPLOAD_BYTES, Refused, UploadKind, Wanted};
use storage::{FileAccess, FileMetadata, StorageManager};

type SharedStorage = Arc<StorageManager>;

pub static STORAGE: LazyLock<SharedStorage> = LazyLock::new(|| {
    Arc::new(StorageManager::new().expect("Failed to initialize storage manager"))
});

pub fn authenticated_routes() -> impl Endpoint {
    Route::new()
        .at("/tracked", post(upload_tracked_file))
        .at("/file", post(upload_untracked_file))
        .at("/files/:file_id", get(get_tracked_file))
        .at("/files/:file_id/friendly-url", put(set_friendly_url))
        .at("/files/:file_id/download-mode", put(set_download_mode))
}

pub fn anonymous_routes() -> impl Endpoint {
    Route::new().at("/:file_id", get(get_untracked_file))
}

/// The bytes a multipart `field` carries, refused ([`Refused`]) as soon as
/// they pass [`MAX_UPLOAD_BYTES`], rather than read in whole first.
async fn read_upload(field: poem::web::Field) -> Result<Vec<u8>, anyhow::Error> {
    let mut data = Vec::new();
    field
        .into_async_read()
        .take(MAX_UPLOAD_BYTES as u64 + 1)
        .read_to_end(&mut data)
        .await?;
    if data.len() > MAX_UPLOAD_BYTES {
        return Err(Refused::too_large().into());
    }
    Ok(data)
}

/// Keep the file a multipart `field` carries as an untracked upload, one
/// anyone may fetch, and give its path (`/-uploaded/<id>`). `uploaded_by`
/// is `None` for someone not signed in. An upload that isn't a kind of file
/// the site keeps, or not what it's `wanted` as, is refused with
/// [`Refused`], whose reason [`Refused::of`] finds.
///
/// Every form that takes an upload keeps it through here.
pub async fn store_untracked(
    field: poem::web::Field,
    uploaded_by: Option<Ulid>,
    wanted: Wanted,
) -> Result<String, anyhow::Error> {
    let upload = Upload::read(field).await?;
    store_untracked_upload(upload, uploaded_by, wanted).await
}

/// A file as a multipart field carried it, read in full.
pub struct Upload {
    pub original_filename: Option<String>,
    pub content_type: Option<String>,
    pub data: Vec<u8>,
}

impl Upload {
    /// The file `field` carries, refused ([`Refused`]) if it is too large.
    pub async fn read(field: poem::web::Field) -> Result<Upload, anyhow::Error> {
        let original_filename = field.file_name().map(str::to_string);
        let content_type = field.content_type().map(str::to_string);
        let data = read_upload(field).await?;
        Ok(Upload {
            original_filename,
            content_type,
            data,
        })
    }
}

/// Keep `upload` as an untracked upload, as [`store_untracked`] does.
pub async fn store_untracked_upload(
    upload: Upload,
    uploaded_by: Option<Ulid>,
    wanted: Wanted,
) -> Result<String, anyhow::Error> {
    let Upload {
        original_filename,
        content_type,
        data,
    } = upload;

    let metadata = FileMetadata {
        file_id: Ulid::new(),
        original_filename,
        content_type,
        size: data.len() as u64,
        uploaded_by,
        access: FileAccess::Untracked,
        variant: None,
        force_download: false,
    };

    STORAGE.upload_file(metadata, data, wanted).await
}

#[handler]
async fn upload_tracked_file(
    Authenticated(user_info): Authenticated,
    mut multipart: Multipart,
) -> Result<impl IntoResponse, poem::Error> {
    let user_info = user_info.ok_or_else(|| {
        poem::Error::from_string("Authentication required", StatusCode::UNAUTHORIZED)
    })?;
    // A tracked upload is a staff file behind a go link, which it may take
    // over, so only staff may make one, as only staff may change one.
    if !(user_info.is_staff || user_info.is_superuser) {
        return Err(poem::Error::from_string(
            "Only staff may upload files here",
            StatusCode::FORBIDDEN,
        ));
    }

    let mut file_data: Option<(String, Option<String>, Vec<u8>)> = None; // (filename, content_type, data)
    let mut slug: Option<String> = None;

    // Process all multipart fields
    while let Some(field) = multipart.next_field().await? {
        let name = field.name().map(|s| s.to_string());

        if let Some(field_name) = name {
            match field_name.as_str() {
                "file" => {
                    let filename = field.file_name().map(|s| s.to_string());
                    let content_type = field.content_type().map(|s| s.to_string());

                    let data = read_upload(field)
                        .await
                        .map_err(|e| upload_failure("Failed to read uploaded file", &e))?;

                    file_data = Some((
                        filename.unwrap_or_else(|| "unknown".to_string()),
                        content_type,
                        data,
                    ));
                }
                "slug" => {
                    let mut slug_data = Vec::new();
                    let mut reader = field.into_async_read();
                    reader.read_to_end(&mut slug_data).await.map_err(|e| {
                        error!("Failed to read slug field: {}", e);
                        poem::Error::from_string(
                            "Failed to read slug",
                            StatusCode::INTERNAL_SERVER_ERROR,
                        )
                    })?;
                    slug = Some(String::from_utf8(slug_data).map_err(|e| {
                        error!("Invalid slug encoding: {}", e);
                        poem::Error::from_string("Invalid slug", StatusCode::BAD_REQUEST)
                    })?);
                }
                _ => {} // Ignore unknown fields
            }
        }
    }

    // Validate required fields
    let (filename, content_type, data) = file_data
        .ok_or_else(|| poem::Error::from_string("No file provided", StatusCode::BAD_REQUEST))?;

    let slug =
        slug.ok_or_else(|| poem::Error::from_string("No slug provided", StatusCode::BAD_REQUEST))?;

    // Validate slug format
    if !slug.chars().all(|c| c.is_alphanumeric() || c == '-') || slug.is_empty() {
        return Err(poem::Error::from_string(
            "Slug must contain only alphanumeric characters and hyphens",
            StatusCode::BAD_REQUEST,
        ));
    }

    let file_id = Ulid::new();

    let metadata = FileMetadata {
        file_id,
        original_filename: Some(filename),
        content_type,
        size: data.len() as u64,
        uploaded_by: Some(user_info.user_id),
        access: FileAccess::Tracked,
        variant: None,         // Original upload, no variant
        force_download: false, // Default to letting browser decide
    };

    // Upload the file
    match STORAGE.upload_file(metadata, data, Wanted::Any).await {
        Ok(_file_path) => {
            // Create the go URL
            use crate::gourl::GoUrl;
            use crate::peering::LoadStorePeered;

            let go_url = GoUrl::new_file_url(slug.clone(), file_id);

            // Save the go URL to database
            match go_url.save_to_database().await {
                Ok(()) => {
                    // Get updated go URLs list for OOB update
                    let go_urls_list =
                        crate::admin::get_go_urls_with_file_info()
                            .await
                            .map_err(|e| {
                                error!("Failed to get go URLs: {}", e);
                                poem::Error::from_string(
                                    "Failed to get go URLs",
                                    StatusCode::INTERNAL_SERVER_ERROR,
                                )
                            })?;

                    let response = UploadSuccessResponse {
                        slug,
                        file_id,
                        go_urls_list,
                    };

                    let rendered = response.render_once().map_err(|e| {
                        error!("Failed to render upload success template: {}", e);
                        poem::Error::from_string(
                            "Failed to render response",
                            StatusCode::INTERNAL_SERVER_ERROR,
                        )
                    })?;

                    Ok(Response::builder()
                        .status(StatusCode::OK)
                        .content_type("text/html")
                        .body(rendered))
                }
                Err(e) => {
                    error!("Failed to create go URL for file {}: {}", file_id, e);
                    // File was uploaded but go URL creation failed
                    Ok(Response::builder()
                        .status(StatusCode::OK)
                        .content_type("text/html")
                        .body(format!(
                            r#"<div class="text-yellow-600 font-medium">
                                File uploaded successfully, but go URL creation failed.
                                <span class="text-sm text-gray-600">File ID: {} | Error: {}</span>
                            </div>"#,
                            file_id, e
                        )))
                }
            }
        }
        Err(e) => {
            error!("Failed to upload tracked file: {:#}", e);
            Err(upload_failure("Upload failed", &e))
        }
    }
}

/// The error answering an upload that failed: its reason, when it was
/// refused, or `what` went wrong otherwise.
fn upload_failure(what: &str, err: &anyhow::Error) -> poem::Error {
    match Refused::of(err) {
        Some(reason) => poem::Error::from_string(reason, StatusCode::BAD_REQUEST),
        None => poem::Error::from_string(what, StatusCode::INTERNAL_SERVER_ERROR),
    }
}

#[handler]
async fn upload_untracked_file(
    Authenticated(user_info): Authenticated,
    mut multipart: Multipart,
) -> Result<impl IntoResponse, poem::Error> {
    let user_info = user_info.ok_or_else(|| {
        poem::Error::from_string("Authentication required", StatusCode::UNAUTHORIZED)
    })?;

    while let Some(field) = multipart.next_field().await? {
        let name = field.name().map(|s| s.to_string());

        if name.as_deref() == Some("file") {
            return match store_untracked(field, Some(user_info.user_id), Wanted::Any).await {
                Ok(file_path) => {
                    let file_id = storage::untracked_file_id(&file_path)
                        .map(|file_id| file_id.to_string())
                        .unwrap_or_default();

                    Ok(Response::builder()
                        .status(StatusCode::OK)
                        .content_type("application/json")
                        .body(
                            serde_json::to_string(&serde_json::json!({
                                "file_id": file_id,
                                "file_path": file_path,
                                "status": "uploaded"
                            }))
                            .map_err(|e| {
                                poem::Error::from_string(
                                    e.to_string(),
                                    StatusCode::INTERNAL_SERVER_ERROR,
                                )
                            })?,
                        ))
                }
                Err(e) => {
                    error!("Failed to upload untracked file: {:#}", e);
                    Err(upload_failure("Upload failed", &e))
                }
            };
        }
    }

    Err(poem::Error::from_string(
        "No file provided",
        StatusCode::BAD_REQUEST,
    ))
}

#[handler]
async fn get_tracked_file(
    Authenticated(user_info): Authenticated,
    Path(file_id): Path<String>,
    Query(query): Query<ProgramQuery>,
) -> Result<impl IntoResponse, poem::Error> {
    let file_id: Ulid = file_id
        .parse()
        .map_err(|_| poem::Error::from_string("Invalid file ID", StatusCode::BAD_REQUEST))?;

    match STORAGE
        .get_file(file_id, user_info.as_ref().map(|u| u.user_id))
        .await
    {
        Ok((metadata, data)) => {
            // Log the file access
            if let Err(e) = log_activity(
                None,
                "file-view",
                user_info.as_ref().map(|u| u.user_id),
                Some(file_id),         // File ID goes in target field
                query.program.clone(), // Program ID goes in extra field
            )
            .await
            {
                error!("Failed to log file view: {}", e);
            }

            Ok(served(metadata, data))
        }
        Err(e) => {
            error!("Failed to retrieve tracked file {}: {}", file_id, e);
            Err(poem::Error::from_string(
                "File not found",
                StatusCode::NOT_FOUND,
            ))
        }
    }
}

/// A stored upload as it is served. It is shown in place, under its kind's
/// content type, only when that type is one of [`UploadKind`]'s and the kind
/// is one a browser may show ([`UploadKind::shown_inline`]), and the file
/// isn't set to download; anything else, a file stored before uploads were
/// held to those kinds included, is downloaded as bare bytes. The browser is
/// never let to sniff it into anything else.
fn served(metadata: FileMetadata, data: Vec<u8>) -> Response {
    let kind = metadata
        .content_type
        .as_deref()
        .and_then(UploadKind::of_content_type);
    let content_type = kind.map_or("application/octet-stream", UploadKind::content_type);
    let inline = kind.is_some_and(UploadKind::shown_inline) && !metadata.force_download;

    let mut response = Response::builder()
        .status(StatusCode::OK)
        .header("X-Content-Type-Options", "nosniff")
        .header(CONTENT_TYPE, content_type);

    if kind == Some(UploadKind::Svg) {
        response = response.header("Content-Security-Policy", svg_inline_csp());
    }

    if !inline {
        response = response.header(
            "Content-Disposition",
            match &metadata.original_filename {
                Some(filename) => format!("attachment; filename=\"{}\"", header_filename(filename)),
                None => "attachment".to_string(),
            },
        );
    }

    response.body(Body::from_bytes(data.into()))
}

/// `filename` as it may stand quoted in a header: without quotes,
/// backslashes, or anything that isn't printable ASCII.
fn header_filename(filename: &str) -> String {
    filename
        .chars()
        .map(|c| match c {
            '"' | '\\' => '_',
            c if c.is_ascii_graphic() || c == ' ' => c,
            _ => '_',
        })
        .collect()
}

/// A restrictive Content-Security-Policy for inline SVG responses. Even though
/// uploaded SVGs are sanitized, this independently prevents script execution and
/// any outbound loads if the SVG is opened as a top-level document: no scripts,
/// no plugins, and only inline styles / embedded `data:` images (which the
/// sanitizer permits) are allowed to render.
fn svg_inline_csp() -> &'static str {
    "default-src 'none'; img-src data:; style-src 'unsafe-inline'; sandbox"
}

#[handler]
async fn get_untracked_file(Path(file_id): Path<String>) -> Result<impl IntoResponse, poem::Error> {
    let file_id: Ulid = file_id
        .parse()
        .map_err(|_| poem::Error::from_string("Invalid file ID", StatusCode::BAD_REQUEST))?;

    match STORAGE.get_file(file_id, None).await {
        Ok((metadata, data)) => Ok(served(metadata, data)),
        Err(e) => {
            error!("Failed to retrieve untracked file {}: {}", file_id, e);
            Err(poem::Error::from_string(
                "File not found",
                StatusCode::NOT_FOUND,
            ))
        }
    }
}

#[derive(Serialize, Deserialize)]
struct SetFriendlyUrlRequest {
    friendly_url: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct SetDownloadModeRequest {
    force_download: bool,
    slug: String,
}

#[handler]
async fn set_friendly_url(
    Authenticated(user_info): Authenticated,
    Path(file_id): Path<String>,
    Json(request): Json<SetFriendlyUrlRequest>,
) -> Result<impl IntoResponse, poem::Error> {
    let user_info = user_info.ok_or_else(|| {
        poem::Error::from_string("Authentication required", StatusCode::UNAUTHORIZED)
    })?;

    let file_id: Ulid = file_id
        .parse()
        .map_err(|_| poem::Error::from_string("Invalid file ID", StatusCode::BAD_REQUEST))?;

    match STORAGE
        .set_friendly_url(file_id, request.friendly_url.clone(), &Some(user_info))
        .await
    {
        Ok(()) => Ok(Response::builder()
            .status(StatusCode::OK)
            .content_type("application/json")
            .body(
                serde_json::to_string(&serde_json::json!({
                    "status": "success",
                    "friendly_url": request.friendly_url
                }))
                .map_err(|e| {
                    poem::Error::from_string(e.to_string(), StatusCode::INTERNAL_SERVER_ERROR)
                })?,
            )),
        Err(e) => {
            error!("Failed to set friendly URL for file {}: {}", file_id, e);
            Err(poem::Error::from_string(
                e.to_string(),
                StatusCode::BAD_REQUEST,
            ))
        }
    }
}

#[handler]
async fn set_download_mode(
    Authenticated(user_info): Authenticated,
    Path(file_id): Path<String>,
    Form(request): Form<SetDownloadModeRequest>,
) -> Result<impl IntoResponse, poem::Error> {
    let user_info = user_info.ok_or_else(|| {
        poem::Error::from_string("Authentication required", StatusCode::UNAUTHORIZED)
    })?;

    let file_id: Ulid = file_id
        .parse()
        .map_err(|_| poem::Error::from_string("Invalid file ID", StatusCode::BAD_REQUEST))?;

    match STORAGE
        .set_download_mode(file_id, request.force_download, &Some(user_info))
        .await
    {
        Ok(()) => {
            // Use the slug from the form to get the go URL and render the updated row
            use crate::gourl::GoUrl;
            use crate::peering::LoadStorePeered;

            match GoUrl::slug_exists(&request.slug).await {
                Ok(false) => {
                    // Create new go URL since it doesn't exist
                    let go_url = GoUrl::new_file_url(request.slug.clone(), file_id);
                    if let Err(e) = go_url.store().await {
                        tracing::error!("Failed to create go URL: {}", e);
                        return Ok(error_response(
                            poem::http::StatusCode::INTERNAL_SERVER_ERROR,
                            "Failed to create go URL",
                        ));
                    }
                }
                Ok(true) => {
                    // Go URL already exists, we'll load it below to get the correct case
                }
                Err(e) => {
                    tracing::error!("Failed to check slug existence: {}", e);
                    return Ok(error_response(
                        poem::http::StatusCode::INTERNAL_SERVER_ERROR,
                        "Database error",
                    ));
                }
            }

            match GoUrl::load(request.slug.clone()).await {
                Ok(go_url) => {
                    // Get the updated file metadata
                    use crate::upload::storage::FileMetadata;

                    match FileMetadata::load(file_id).await {
                        Ok(file_metadata) => {
                            use crate::admin::{GoUrlRow, GoUrlWithFileInfo};
                            use sailfish::TemplateOnce;

                            let go_url_with_info = GoUrlWithFileInfo {
                                slug: go_url.slug,
                                url_type: go_url.url_type,
                                file_info: Some(file_metadata),
                            };

                            let row_template = GoUrlRow {
                                go_url: &go_url_with_info,
                                oob: false,
                                oob_swap: "outerHTML".to_string(),
                            };

                            match row_template.render_once() {
                                Ok(rendered) => Ok(Response::builder()
                                    .status(StatusCode::OK)
                                    .content_type("text/html")
                                    .body(rendered)),
                                Err(e) => {
                                    error!("Failed to render go URL row: {}", e);
                                    Err(poem::Error::from_string(
                                        "Failed to render updated row",
                                        StatusCode::INTERNAL_SERVER_ERROR,
                                    ))
                                }
                            }
                        }
                        Err(e) => {
                            error!("Failed to load file metadata for {}: {}", file_id, e);
                            Err(poem::Error::from_string(
                                "Failed to load file data",
                                StatusCode::INTERNAL_SERVER_ERROR,
                            ))
                        }
                    }
                }
                Err(e) => {
                    error!("Failed to load go URL {}: {}", request.slug, e);
                    Err(poem::Error::from_string(
                        "Go URL not found",
                        StatusCode::NOT_FOUND,
                    ))
                }
            }
        }
        Err(e) => {
            error!("Failed to set download mode for file {}: {}", file_id, e);
            Ok(Response::builder()
                .status(StatusCode::BAD_REQUEST)
                .content_type("text/html")
                .body(format!(r#"<div class="text-red-600">Error: {}</div>"#, e)))
        }
    }
}
