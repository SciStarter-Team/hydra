//! The editors' image library: pictures content editors upload for their
//! assistants to put on pages.
//!
//! An assistant cannot be handed a file, and a page may only show pictures
//! SciStarter keeps ([`super::markup`]). So an editor uploads them here, and
//! names and describes each; the assistant lists the library (`list_images`)
//! and uses a picture's address, with its description as alt text.

use anyhow::{Error, anyhow};
use common::timestring::TimeString;
use serde::{Deserialize, Serialize};
use ulid::Ulid;

use crate::{
    db,
    peering::LoadStorePeered,
    upload::{self, Upload, kind::Wanted, storage::untracked_file_id},
};

/// The longest name or description a picture may have.
pub const MAX_TEXT_CHARS: usize = 300;

/// A picture in the library.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EditorImage {
    /// The id of its file, which it is served by.
    pub image_id: Ulid,
    /// Where it is served: `/-uploaded/<id>`.
    pub path: String,
    pub name: String,
    /// What it shows, for its alt text.
    pub alt: String,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub uploaded_by: Ulid,
    pub uploaded: TimeString,
    pub retired: bool,
}

impl EditorImage {
    /// Keep `upload`, a picture `user_id` gave, in the library.
    pub async fn upload(upload: Upload, user_id: Ulid) -> Result<EditorImage, Error> {
        let size = imagesize::blob_size(&upload.data).ok();
        let name = upload
            .original_filename
            .as_deref()
            .map(name_from_filename)
            .unwrap_or_default();

        let path = upload::store_untracked_upload(upload, Some(user_id), Wanted::Image).await?;
        let image_id =
            untracked_file_id(&path).ok_or_else(|| anyhow!("the upload has no id: {path}"))?;

        let image = EditorImage {
            image_id,
            path,
            name,
            alt: String::new(),
            width: size.and_then(|size| u32::try_from(size.width).ok()),
            height: size.and_then(|size| u32::try_from(size.height).ok()),
            uploaded_by: user_id,
            uploaded: TimeString::now(),
            retired: false,
        };
        image.store().await?;

        Ok(image)
    }

    /// The pictures in the library, newest first, whose name or description
    /// holds `search` (any case), if it is given.
    pub async fn listed(search: Option<&str>) -> Result<Vec<EditorImage>, Error> {
        let ids = sqlx::query_scalar!(
            r#"SELECT image_id FROM editor_images WHERE retired = 0 ORDER BY image_id DESC"#
        )
        .fetch_all(db())
        .await?;

        let search = search
            .map(|search| search.trim().to_lowercase())
            .filter(|search| !search.is_empty());

        let mut images = Vec::with_capacity(ids.len());
        for id in ids {
            let image = EditorImage::load(id.parse()?).await?;
            let found = search.as_ref().is_none_or(|search| {
                image.name.to_lowercase().contains(search)
                    || image.alt.to_lowercase().contains(search)
            });
            if found {
                images.push(image);
            }
        }

        Ok(images)
    }

    /// Its width and height, as an assistant is told them.
    pub fn size(&self) -> Option<String> {
        Some(format!("{}×{}", self.width?, self.height?))
    }
}

/// A picture's name, from the name of the file it was uploaded as:
/// `kit_shelf-2.jpg` is "kit shelf 2".
fn name_from_filename(filename: &str) -> String {
    let stem = filename.rsplit_once('.').map_or(filename, |(stem, _)| stem);
    stem.split(|c: char| c == '_' || c == '-' || c.is_whitespace())
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// Refuse a name or description too long to keep.
pub fn check_text(what: &str, text: &str) -> Result<(), String> {
    if text.chars().count() > MAX_TEXT_CHARS {
        Err(format!(
            "The {what} is longer than {MAX_TEXT_CHARS} characters."
        ))
    } else {
        Ok(())
    }
}

impl LoadStorePeered for EditorImage {
    type DatabaseKey = Ulid;

    const GROUP: &str = "editor_image";

    async fn read_from_database(image_id: Ulid) -> Result<Self, Error> {
        let id = image_id.to_string();
        let row = sqlx::query!(
            r#"SELECT path, name, alt, width, height, uploaded_by, uploaded,
                      retired AS "retired: bool"
               FROM editor_images WHERE image_id = ?"#,
            id
        )
        .fetch_one(db())
        .await?;

        Ok(EditorImage {
            image_id,
            path: row.path,
            name: row.name,
            alt: row.alt,
            width: row.width.and_then(|width| u32::try_from(width).ok()),
            height: row.height.and_then(|height| u32::try_from(height).ok()),
            uploaded_by: row.uploaded_by.parse()?,
            uploaded: TimeString::try_from(row.uploaded)?,
            retired: row.retired,
        })
    }

    async fn save_to_database(&self) -> Result<(), Error> {
        let image_id = self.image_id.to_string();
        let uploaded_by = self.uploaded_by.to_string();
        let width = self.width.map(i64::from);
        let height = self.height.map(i64::from);

        sqlx::query!(
            r#"INSERT INTO editor_images
                 (image_id, path, name, alt, width, height, uploaded_by, uploaded, retired)
               VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)
               ON CONFLICT (image_id) DO UPDATE SET
                 name = excluded.name,
                 alt = excluded.alt,
                 retired = excluded.retired"#,
            image_id,
            self.path,
            self.name,
            self.alt,
            width,
            height,
            uploaded_by,
            self.uploaded,
            self.retired,
        )
        .execute(db())
        .await?;

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use assert2::check;

    use super::*;

    #[test]
    fn a_name_is_made_from_the_filename() {
        check!(name_from_filename("kit_shelf-2.jpg") == "kit shelf 2");
        check!(name_from_filename("Volunteers at the pond.png") == "Volunteers at the pond");
        check!(name_from_filename("noextension") == "noextension");
    }

    #[test]
    fn long_text_is_refused() {
        check!(check_text("name", "Kits").is_ok());
        check!(check_text("description", &"x".repeat(MAX_TEXT_CHARS + 1)).is_err());
    }
}
