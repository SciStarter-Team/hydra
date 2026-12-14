//! Resized copies of images, from the thumbnail service
//! (`thumbnail-service/`, served at [`THUMBNAIL_HOST`]).
//!
//! The service answers a path by fetching it from our uploads bucket, or
//! failing that from `media.scistarter.org`, and resizing it to fit the `w`×`h`
//! box without upscaling. It needs the path to end in an image extension. So
//! it can thumbnail two kinds of image:
//!
//! - orrery's uploads, linked from `media.scistarter.org` or the
//!   `orrery-media` bucket behind it, whose URL path is the path it needs;
//! - our own untracked uploads, which are linked as `/-uploaded/<id>` but
//!   stored under [`FileMetadata::object_key`], so the path comes from the
//!   file's metadata.
//!
//! A picture linked from another site ([`picture_link`]) is served by the
//! service too, at a signed address, so that showing it never has the
//! visitor's browser fetch it from that site: [`shown`] gives that address
//! for a picture shown at whatever size it comes, and [`thumbnail_url`] for a
//! resized one.
//!
//! Anything else is left as it is. Tracked uploads are never thumbnailed:
//! they are served only to their owner, and a thumbnail link would not be.

use std::sync::LazyLock;

use picture_link::Signer;

use crate::peering::LoadStorePeered;
use crate::upload::storage::{FileAccess, FileMetadata, untracked_file_id};

const THUMBNAIL_HOST: &str = "https://thumbnail.scistarter.org";

/// Hosts serving the files the thumbnail service reads from
/// `media.scistarter.org`, which fronts the `orrery-media` bucket.
const MEDIA_HOSTS: &[&str] = &["media.scistarter.org", "orrery-media.s3.amazonaws.com"];

/// Signs the links to other sites' pictures that the service fetches, with
/// the secret it shares.
static SIGNER: LazyLock<Signer> =
    LazyLock::new(|| Signer::new(env!("OBJECT_STORAGE_SECRET").as_bytes()));

/// The extensions the service will resize.
const EXTENSIONS: &[&str] = &[
    "jpg", "jpeg", "png", "gif", "webp", "bmp", "tif", "tiff", "avif",
];

/// `image` resized to fit `width`×`height`, or `image` unchanged when the
/// thumbnail service cannot serve it.
///
/// Ask for twice the displayed size, so the result stays sharp on high
/// density screens.
pub async fn thumbnail_url(image: &str, width: u32, height: u32) -> String {
    let path = match untracked_file_id(image) {
        Some(file_id) => FileMetadata::load(file_id)
            .await
            .ok()
            .and_then(|metadata| upload_path(&metadata)),
        None => media_path(image),
    };
    match path {
        Some(path) => format!("{THUMBNAIL_HOST}/{path}?w={width}&h={height}"),
        None => match elsewhere(image) {
            Some(path) => format!("{THUMBNAIL_HOST}{path}?w={width}&h={height}"),
            None => image.to_string(),
        },
    }
}

/// Where `image` is shown from, at the size it comes: through the service if
/// it's a picture on another site, else as it is.
pub fn shown(image: &str) -> String {
    match elsewhere(image) {
        Some(path) => format!("{THUMBNAIL_HOST}{path}"),
        None => image.to_string(),
    }
}

/// The service's signed path for `image`, if it's a link to a picture on a
/// site that isn't SciStarter's.
fn elsewhere(image: &str) -> Option<String> {
    let link = picture_link::web_link(image)?;
    (!is_our_host(link.host_str()?)).then(|| SIGNER.path(&link))
}

/// Whether `host` is one of SciStarter's own, or one serving its files.
pub fn is_our_host(host: &str) -> bool {
    host == "scistarter.org" || host.ends_with(".scistarter.org") || MEDIA_HOSTS.contains(&host)
}

/// The service path for one of our uploads, if it is a public image.
fn upload_path(metadata: &FileMetadata) -> Option<String> {
    if !matches!(metadata.access, FileAccess::Untracked) {
        return None;
    }
    let key = metadata.object_key();
    has_image_extension(&key).then_some(key)
}

/// The service path for an orrery image, if `image` is one.
fn media_path(image: &str) -> Option<String> {
    let url = url::Url::parse(image).ok()?;
    let servable = matches!(url.scheme(), "http" | "https")
        && url
            .host_str()
            .is_some_and(|host| MEDIA_HOSTS.contains(&host))
        && has_image_extension(url.path());
    servable.then(|| url.path().trim_start_matches('/').to_string())
}

fn has_image_extension(path: &str) -> bool {
    path.rsplit_once('.')
        .is_some_and(|(_, ext)| EXTENSIONS.contains(&ext.to_ascii_lowercase().as_str()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn upload(name: Option<&str>, access: FileAccess) -> FileMetadata {
        FileMetadata {
            file_id: "01M3AC977GY2W0R6FF0SHAWXFE".parse().unwrap(),
            original_filename: name.map(str::to_string),
            content_type: None,
            size: 0,
            uploaded_by: None,
            access,
            variant: None,
            force_download: false,
        }
    }

    #[test]
    fn orrery_media_is_thumbnailed_by_its_path() {
        assert_eq!(
            media_path("https://orrery-media.s3.amazonaws.com/user/2019-05/DE585DD4.jpeg"),
            Some("user/2019-05/DE585DD4.jpeg".to_string())
        );
        assert_eq!(
            media_path("https://media.scistarter.org/user/a%20b.PNG?x=1"),
            Some("user/a%20b.PNG".to_string())
        );
    }

    #[test]
    fn other_urls_are_not_media() {
        for image in [
            "https://example.org/me.jpg",
            "https://media.scistarter.org/foundations/index.html",
            "https://media.scistarter.org/user/no-extension",
            "/-uploaded/01M3AC977GY2W0R6FF0SHAWXFE",
            "not a url",
        ] {
            assert_eq!(media_path(image), None, "{image}");
        }
    }

    #[test]
    fn another_sites_picture_is_shown_through_the_service() {
        let shown = shown(" https://example.org/owl.jpg ");
        let path = shown
            .strip_prefix(THUMBNAIL_HOST)
            .and_then(|path| path.strip_prefix(picture_link::PREFIX))
            .unwrap();
        let (tag, encoded) = path[1..].split_once('/').unwrap();

        assert_eq!(
            SIGNER.verify(tag, encoded).map(String::from),
            Some("https://example.org/owl.jpg".to_string())
        );
    }

    #[test]
    fn our_own_pictures_are_shown_as_they_are() {
        for image in [
            "https://media.scistarter.org/user/a.png",
            "https://orrery-media.s3.amazonaws.com/user/a.png",
            "https://scistarter.org/-static/img/logo-robot.png",
            "https://next.scistarter.org/-uploaded/01M3AC977GY2W0R6FF0SHAWXFE",
            "/-uploaded/01M3AC977GY2W0R6FF0SHAWXFE",
            "",
        ] {
            assert_eq!(shown(image), image, "{image}");
        }
    }

    #[tokio::test]
    async fn another_sites_picture_is_resized_by_the_service() {
        let url = thumbnail_url("https://example.org/owl.jpg", 600, 400).await;

        assert!(url.starts_with(&format!("{THUMBNAIL_HOST}{}/", picture_link::PREFIX)));
        assert!(url.ends_with("?w=600&h=400"));
    }

    #[test]
    fn public_image_uploads_are_thumbnailed_by_their_object_key() {
        assert_eq!(
            upload_path(&upload(Some("IMG 2026.jpg"), FileAccess::Untracked)),
            Some("IMG_2026/01M3AC977GY2W0R6FF0SHAWXFE.jpg".to_string())
        );
    }

    #[test]
    fn private_or_non_image_uploads_are_not() {
        assert_eq!(
            upload_path(&upload(Some("a.jpg"), FileAccess::Tracked)),
            None
        );
        assert_eq!(
            upload_path(&upload(Some("a.pdf"), FileAccess::Untracked)),
            None
        );
        assert_eq!(upload_path(&upload(None, FileAccess::Untracked)), None);
    }

    #[test]
    fn untracked_paths_name_their_file() {
        assert_eq!(
            untracked_file_id("/-uploaded/01M3AC977GY2W0R6FF0SHAWXFE"),
            "01M3AC977GY2W0R6FF0SHAWXFE".parse().ok()
        );
        assert_eq!(
            untracked_file_id("/-uploadedx/01M3AC977GY2W0R6FF0SHAWXFE"),
            None
        );
        assert_eq!(untracked_file_id("/-uploaded/not-a-ulid"), None);
    }
}
