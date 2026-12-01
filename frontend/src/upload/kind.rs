//! The kinds of file the site keeps when someone uploads one, and the one
//! place that decides whether an upload is one of them.
//!
//! Uploads are served from the site's own origin, so a file must never reach
//! a browser as anything able to run script there. An upload is kept only
//! when its name says it is one of [`UploadKind::ALL`] and its bytes agree,
//! and it is stored and served with its kind's content type, never the one
//! its uploader claimed. Serving goes through [`UploadKind::of_content_type`]
//! as well, so a file stored before these rules is downloaded, not shown.

use std::fmt;

/// The most an upload may hold, as orrery's `/core/upload` allows.
pub const MAX_UPLOAD_BYTES: usize = 20 * 1024 * 1024;

/// A kind of file the site keeps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UploadKind {
    Jpeg,
    Png,
    Gif,
    Webp,
    Avif,
    Heic,
    /// Kept only as the sanitizer rewrites it
    /// ([`super::processing::SvgSanitizer`]), and served under a CSP that
    /// forbids script.
    Svg,
    Pdf,
    Docx,
    Xlsx,
    Pptx,
    Doc,
    Xls,
    Ppt,
    Csv,
    Tsv,
    Txt,
}

/// What an upload is wanted as.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wanted {
    /// A picture: a project's or an event's image, a form's photo.
    Image,
    /// Any kind the site keeps.
    Any,
}

/// Why an upload wasn't kept, in words for whoever sent it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refused(pub String);

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Refused {}

impl Refused {
    /// The reason `err` gives, if it is an upload being refused.
    pub fn of(err: &anyhow::Error) -> Option<&str> {
        err.downcast_ref::<Refused>()
            .map(|refused| refused.0.as_str())
    }

    pub fn too_large() -> Self {
        Refused(format!(
            "That file is too large: files may be up to {} MB.",
            MAX_UPLOAD_BYTES / (1024 * 1024)
        ))
    }
}

const OLE: &[u8] = &[0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];
const ZIP: &[u8] = b"PK\x03\x04";

impl UploadKind {
    pub const ALL: [UploadKind; 17] = [
        UploadKind::Jpeg,
        UploadKind::Png,
        UploadKind::Gif,
        UploadKind::Webp,
        UploadKind::Avif,
        UploadKind::Heic,
        UploadKind::Svg,
        UploadKind::Pdf,
        UploadKind::Docx,
        UploadKind::Xlsx,
        UploadKind::Pptx,
        UploadKind::Doc,
        UploadKind::Xls,
        UploadKind::Ppt,
        UploadKind::Csv,
        UploadKind::Tsv,
        UploadKind::Txt,
    ];

    /// The extensions a name of this kind ends in, lowercased.
    fn extensions(self) -> &'static [&'static str] {
        match self {
            UploadKind::Jpeg => &["jpg", "jpeg", "jfif"],
            UploadKind::Png => &["png"],
            UploadKind::Gif => &["gif"],
            UploadKind::Webp => &["webp"],
            UploadKind::Avif => &["avif"],
            UploadKind::Heic => &["heic", "heif"],
            UploadKind::Svg => &["svg"],
            UploadKind::Pdf => &["pdf"],
            UploadKind::Docx => &["docx"],
            UploadKind::Xlsx => &["xlsx"],
            UploadKind::Pptx => &["pptx"],
            UploadKind::Doc => &["doc"],
            UploadKind::Xls => &["xls"],
            UploadKind::Ppt => &["ppt"],
            UploadKind::Csv => &["csv"],
            UploadKind::Tsv => &["tsv"],
            UploadKind::Txt => &["txt"],
        }
    }

    /// The extension a file of this kind is named with when it came without
    /// a name.
    pub fn extension(self) -> &'static str {
        self.extensions()[0]
    }

    /// The content type a file of this kind is stored and served with.
    pub fn content_type(self) -> &'static str {
        match self {
            UploadKind::Jpeg => "image/jpeg",
            UploadKind::Png => "image/png",
            UploadKind::Gif => "image/gif",
            UploadKind::Webp => "image/webp",
            UploadKind::Avif => "image/avif",
            UploadKind::Heic => "image/heic",
            UploadKind::Svg => "image/svg+xml",
            UploadKind::Pdf => "application/pdf",
            UploadKind::Docx => {
                "application/vnd.openxmlformats-officedocument.wordprocessingml.document"
            }
            UploadKind::Xlsx => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
            UploadKind::Pptx => {
                "application/vnd.openxmlformats-officedocument.presentationml.presentation"
            }
            UploadKind::Doc => "application/msword",
            UploadKind::Xls => "application/vnd.ms-excel",
            UploadKind::Ppt => "application/vnd.ms-powerpoint",
            UploadKind::Csv => "text/csv; charset=utf-8",
            UploadKind::Tsv => "text/tab-separated-values; charset=utf-8",
            UploadKind::Txt => "text/plain; charset=utf-8",
        }
    }

    pub fn is_image(self) -> bool {
        matches!(
            self,
            UploadKind::Jpeg
                | UploadKind::Png
                | UploadKind::Gif
                | UploadKind::Webp
                | UploadKind::Avif
                | UploadKind::Heic
                | UploadKind::Svg
        )
    }

    /// Whether a browser may show it in place rather than download it.
    pub fn shown_inline(self) -> bool {
        self.is_image() || matches!(self, UploadKind::Pdf | UploadKind::Txt)
    }

    /// The kind stored under `content_type`, if any is.
    pub fn of_content_type(content_type: &str) -> Option<UploadKind> {
        let essence = |ct: &str| {
            ct.split(';')
                .next()
                .unwrap_or("")
                .trim()
                .to_ascii_lowercase()
        };
        let wanted = essence(content_type);
        UploadKind::ALL
            .into_iter()
            .find(|kind| essence(kind.content_type()) == wanted)
    }

    /// The kind a file named `name` says it is.
    pub fn of_name(name: &str) -> Option<UploadKind> {
        let extension = std::path::Path::new(name.trim())
            .extension()?
            .to_str()?
            .to_ascii_lowercase();
        UploadKind::ALL
            .into_iter()
            .find(|kind| kind.extensions().contains(&extension.as_str()))
    }

    /// The kind `data` unmistakably is, by its signature alone, for a file
    /// that came without a name saying.
    pub fn of_signature(data: &[u8]) -> Option<UploadKind> {
        [
            UploadKind::Jpeg,
            UploadKind::Png,
            UploadKind::Gif,
            UploadKind::Webp,
            UploadKind::Avif,
            UploadKind::Heic,
            UploadKind::Pdf,
        ]
        .into_iter()
        .find(|kind| kind.holds(data))
    }

    /// Whether `data` is a file of this kind, as far as its first bytes tell.
    fn holds(self, data: &[u8]) -> bool {
        let brand = || (data.len() >= 12 && &data[4..8] == b"ftyp").then(|| &data[8..12]);
        match self {
            UploadKind::Jpeg => data.starts_with(&[0xFF, 0xD8, 0xFF]),
            UploadKind::Png => data.starts_with(b"\x89PNG\r\n\x1a\n"),
            UploadKind::Gif => data.starts_with(b"GIF87a") || data.starts_with(b"GIF89a"),
            UploadKind::Webp => {
                data.len() >= 12 && data.starts_with(b"RIFF") && &data[8..12] == b"WEBP"
            }
            UploadKind::Avif => brand().is_some_and(|brand| matches!(brand, b"avif" | b"avis")),
            UploadKind::Heic => brand().is_some_and(|brand| {
                matches!(
                    brand,
                    b"heic" | b"heix" | b"hevc" | b"hevx" | b"heim" | b"heis" | b"mif1" | b"msf1"
                )
            }),
            UploadKind::Svg => text(data).is_some_and(|text| text.contains("<svg")),
            UploadKind::Pdf => data.starts_with(b"%PDF-"),
            UploadKind::Docx | UploadKind::Xlsx | UploadKind::Pptx => data.starts_with(ZIP),
            UploadKind::Doc | UploadKind::Xls | UploadKind::Ppt => data.starts_with(OLE),
            UploadKind::Csv | UploadKind::Tsv | UploadKind::Txt => text(data)
                .is_some_and(|text| !text.contains('\0') && !text.trim_start().starts_with('<')),
        }
    }

    /// The kind an upload named `name`, holding `data`, is kept as, when it
    /// is one the site keeps and what it was `wanted` as.
    pub fn admit(name: Option<&str>, data: &[u8], wanted: Wanted) -> Result<UploadKind, Refused> {
        if data.len() > MAX_UPLOAD_BYTES {
            return Err(Refused::too_large());
        }
        if data.is_empty() {
            return Err(Refused("That file is empty.".to_string()));
        }

        let named = name.filter(|name| !name.trim().is_empty());
        let kind = match named {
            Some(name) => UploadKind::of_name(name).ok_or_else(|| {
                Refused(
                    "That kind of file can't be uploaded. Pictures (JPEG, PNG, GIF, WebP, AVIF, \
                     HEIC, SVG), PDFs, Word, Excel and PowerPoint files, and CSV, TSV and plain \
                     text files can."
                        .to_string(),
                )
            })?,
            None => UploadKind::of_signature(data)
                .ok_or_else(|| Refused("That file's kind can't be told.".to_string()))?,
        };

        if wanted == Wanted::Image && !kind.is_image() {
            return Err(Refused(
                "That isn't a picture. Choose one instead.".to_string(),
            ));
        }
        if !kind.holds(data) {
            return Err(Refused(
                "That file isn't what its name says it is.".to_string(),
            ));
        }
        Ok(kind)
    }
}

/// `data` as text, if it is UTF-8 (after any byte-order mark).
fn text(data: &[u8]) -> Option<&str> {
    let data = data.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(data);
    std::str::from_utf8(data).ok()
}

#[cfg(test)]
mod tests {
    use assert2::check;

    use super::*;

    const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR";

    #[test]
    fn a_file_is_kept_as_the_kind_its_name_and_bytes_agree_on() {
        check!(UploadKind::admit(Some("a.PNG"), PNG, Wanted::Image) == Ok(UploadKind::Png));
        check!(UploadKind::admit(Some("notes.txt"), b"hello", Wanted::Any) == Ok(UploadKind::Txt));
        check!(
            UploadKind::admit(Some("r.pdf"), b"%PDF-1.7 ...", Wanted::Any) == Ok(UploadKind::Pdf)
        );
    }

    #[test]
    fn a_name_that_lies_about_its_bytes_is_refused() {
        let page =
            br#"<html xmlns="http://www.w3.org/1999/xhtml"><script>alert(1)</script></html>"#;
        check!(UploadKind::admit(Some("a.png"), page, Wanted::Image).is_err());
        check!(UploadKind::admit(Some("a.txt"), page, Wanted::Any).is_err());
        check!(UploadKind::admit(Some("a.csv"), b"  <b>x</b>", Wanted::Any).is_err());
        check!(UploadKind::admit(Some("a.docx"), PNG, Wanted::Any).is_err());
    }

    #[test]
    fn kinds_the_site_doesnt_keep_are_refused() {
        for name in ["a.html", "a.xml", "a.js", "a.exe", "a", "a.png.html"] {
            check!(
                UploadKind::admit(Some(name), b"x", Wanted::Any).is_err(),
                "{name}"
            );
        }
    }

    #[test]
    fn an_image_is_refused_where_a_picture_is_wanted_only_if_it_isnt_one() {
        check!(UploadKind::admit(Some("r.pdf"), b"%PDF-1.7", Wanted::Image).is_err());
    }

    #[test]
    fn a_nameless_file_is_known_by_its_signature() {
        check!(UploadKind::admit(None, PNG, Wanted::Image) == Ok(UploadKind::Png));
        check!(UploadKind::admit(None, b"hello", Wanted::Any).is_err());
    }

    #[test]
    fn too_much_is_refused() {
        let data = vec![b'a'; MAX_UPLOAD_BYTES + 1];
        check!(UploadKind::admit(Some("a.txt"), &data, Wanted::Any) == Err(Refused::too_large()));
    }

    #[test]
    fn only_the_kinds_own_types_are_known_when_served() {
        check!(UploadKind::of_content_type("IMAGE/PNG") == Some(UploadKind::Png));
        check!(UploadKind::of_content_type("text/plain") == Some(UploadKind::Txt));
        check!(UploadKind::of_content_type("image/x+xml") == None);
        check!(UploadKind::of_content_type("text/html; charset=utf-8") == None);
    }
}
