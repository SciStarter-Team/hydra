//! Re-hosting images that partners point us at.
//!
//! Imported projects name their image by URL. The image is fetched once and
//! kept among our untracked uploads, so the page does not depend on the
//! partner's server staying up, as orrery's `url_to_file` does. The URL comes
//! from outside, so it is fetched through [`crate::ssrf::guarded_get`].

use ulid::Ulid;

use super::{
    STORAGE,
    kind::{MAX_UPLOAD_BYTES, UploadKind, Wanted},
    storage::{FileAccess, FileMetadata},
};

/// Fetch a remote image and re-host it adjacent to our untracked uploads,
/// returning the hosted path (`/-uploaded/<id>`), attributed to
/// `uploaded_by`. Returns None on any fetch/upload failure so the caller can
/// report it.
pub async fn rehost_image_url(url: &str, uploaded_by: Ulid) -> Option<String> {
    let response = crate::ssrf::guarded_get(url).await.ok()?;
    if !response.status().is_success() {
        return None;
    }
    // Read no further than an upload may hold.
    let mut response = response;
    let mut data = Vec::new();
    while let Some(chunk) = response.chunk().await.ok()? {
        data.extend_from_slice(&chunk);
        if data.len() > MAX_UPLOAD_BYTES {
            return None;
        }
    }
    if data.is_empty() {
        return None;
    }

    let metadata = FileMetadata {
        file_id: Ulid::new(),
        original_filename: rehosted_filename(url, UploadKind::of_signature(&data)),
        content_type: None,
        size: data.len() as u64,
        uploaded_by: Some(uploaded_by),
        access: FileAccess::Untracked,
        variant: None,
        force_download: false,
    };
    STORAGE
        .upload_file(metadata, data, Wanted::Image)
        .await
        .ok()
}

/// The name a re-hosted image is stored under: the last segment of its URL,
/// as orrery's `url_to_file` names it. A URL doesn't say what it serves the
/// way a file's name does, so the image's `kind`, as its bytes tell, decides
/// the name's extension, which is also the stored object's, and lets the
/// thumbnail service resize it.
fn rehosted_filename(url: &str, kind: Option<UploadKind>) -> Option<String> {
    let url = url::Url::parse(url).ok()?;
    let name = url
        .path_segments()
        .and_then(|mut segments| segments.next_back())
        .filter(|name| !name.is_empty())
        .unwrap_or("image");
    let Some(kind) = kind else {
        return Some(name.to_string());
    };
    if UploadKind::of_name(name) == Some(kind) {
        return Some(name.to_string());
    }
    let stem = std::path::Path::new(name)
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("image");
    Some(format!("{stem}.{}", kind.extension()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rehosted_images_are_named_after_their_url() {
        assert_eq!(
            rehosted_filename(
                "https://example.org/a/b/photo.JPG?size=big",
                Some(UploadKind::Jpeg)
            ),
            Some("photo.JPG".to_string())
        );
    }

    #[test]
    fn the_bytes_decide_the_extension() {
        assert_eq!(
            rehosted_filename("https://cdn.example.org/img/12345", Some(UploadKind::Png)),
            Some("12345.png".to_string())
        );
        assert_eq!(
            rehosted_filename("https://cdn.example.org/", Some(UploadKind::Webp)),
            Some("image.webp".to_string())
        );
        assert_eq!(
            rehosted_filename("https://cdn.example.org/show.php", Some(UploadKind::Jpeg)),
            Some("show.jpg".to_string())
        );
        assert_eq!(
            rehosted_filename("https://cdn.example.org/doc", None),
            Some("doc".to_string())
        );
    }
}
