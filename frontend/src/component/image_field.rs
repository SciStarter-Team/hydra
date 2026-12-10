use sailfish::TemplateOnce;

/// An image URL field with a file-upload control and live preview.
///
/// The upload posts to `/add/upload-image`, which answers with out-of-band
/// swaps addressed to the `add-image`, `add-image-status` and
/// `add-image-preview` ids below. That endpoint and this markup are two halves
/// of one contract, so every form that offers an image upload renders it
/// through this widget rather than restating the ids, and the endpoint answers
/// with [`ImageUploadResult`], which renders the URL input through the same
/// [`ImageUrlInput`] the field does.
#[derive(TemplateOnce)]
#[template(path = "site/image_field.stpl.html")]
pub struct ImageField {
    /// Label for the URL input, e.g. "Image".
    pub label: String,
    pub value: String,
    /// Attribution for the image, where the form collects one. Forms that ask
    /// for a photo of the submitters themselves have no one to credit.
    pub credit: Option<String>,
    pub layout: ImageLayout,
    /// The field's own label, over a [`ImageLayout::Cover`] field's cover,
    /// where the form names the image ("Event cover image").
    pub heading: Option<&'static str>,
    /// Whether the form requires an image, which marks the heading.
    pub required: bool,
    /// The id of the message telling the image's problem, when it has one,
    /// which marks it.
    pub problem: Option<String>,
    /// The form's problems, in a form that tells each field's under it: the
    /// image's are then told under the image, which holds them, and its
    /// credit's under the credit.
    pub errors: Option<crate::component::floating_field::FormErrors>,
    /// Whether an image already online may be given by its link instead of
    /// an upload, in a [`ImageLayout::Cover`] field: an event's may, a
    /// project's not, as orrery's forms have them. Without it, the address
    /// is carried unseen.
    pub link: bool,
    /// The address the image is saved under, when it's saved.
    pub saved: Option<String>,
}

impl ImageField {
    /// Whether the image's source and credit, and any link, show when the
    /// form opens, as orrery's (`CoverImage`): once there's a credit; or,
    /// where a link is offered, a link typed in place of what's saved and
    /// not an upload, or a problem with the image, which the link may be.
    fn disclosed(&self) -> bool {
        let credited = self
            .credit
            .as_deref()
            .is_some_and(|credit| !credit.trim().is_empty());
        let value = self.value.trim();
        let typed = !value.is_empty()
            && Some(value) != self.saved.as_deref().map(str::trim)
            && crate::upload::storage::untracked_file_id(value).is_none();
        credited || (self.link && (typed || self.problem.is_some()))
    }
}

/// What a [`ImageLayout::Cover`] field says of the image, on the event and
/// project forms alike.
pub const COVER_HELP: &str = "A JPEG or PNG. A wide one at least 1200 pixels across looks best, since cards show only the middle of a tall one.";

/// The id of the guidance on the image under a [`ImageLayout::Cover`]
/// field's cover, which its upload control and link field are described by.
pub const IMAGE_HELP_ID: &str = "image-help";

/// How an [`ImageField`] presents itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ImageLayout {
    /// A labelled URL input with the upload control and a small preview
    /// beneath it, in the flow of the form.
    #[default]
    Inline,
    /// A banner-shaped upload area leading the form that shows the image
    /// itself once there is one, with guidance on the image (a JPEG or PNG,
    /// its size and shape) under it, and the URL and credit fields collapsed
    /// under that.
    Cover,
}

impl ImageLayout {
    /// The value the upload control sends back as `image_layout`, so the
    /// endpoint can answer with the URL input this layout renders.
    pub fn as_str(self) -> &'static str {
        match self {
            ImageLayout::Inline => "inline",
            ImageLayout::Cover => "cover",
        }
    }
}

impl std::str::FromStr for ImageLayout {
    type Err = anyhow::Error;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "inline" => Ok(ImageLayout::Inline),
            "cover" => Ok(ImageLayout::Cover),
            other => Err(anyhow::anyhow!("unknown image layout {other:?}")),
        }
    }
}

/// The image URL input itself: rendered in place by [`ImageField`], and
/// out-of-band by [`ImageUploadResult`] to set it to an uploaded file's URL.
#[derive(TemplateOnce)]
#[template(path = "site/image_url_input.stpl.html")]
pub struct ImageUrlInput<'a> {
    pub value: &'a str,
    pub layout: ImageLayout,
    pub oob: bool,
    /// The id of the message telling this input's problem, when it has one,
    /// which marks it `aria-invalid` and is what describes it first.
    pub problem: Option<&'a str>,
    /// Whether it's a field to type a link in, or the address carried
    /// unseen ([`ImageField::link`]).
    pub link: bool,
}

impl ImageUrlInput<'_> {
    /// The name the image's address is submitted under, and so the field a
    /// form's error about it names.
    pub const NAME: &'static str = "image";
}

/// The response to an upload: a status line for the upload control, plus
/// out-of-band updates of the URL input and the preview.
#[derive(TemplateOnce)]
#[template(path = "site/add_image_uploaded.stpl.html")]
pub struct ImageUploadResult {
    pub url: String,
    pub layout: ImageLayout,
    /// Whether the field offers a link ([`ImageField::link`]).
    pub link: bool,
}

#[cfg(test)]
mod tests {
    use assert2::check;
    use sailfish::TemplateOnce;

    use super::*;

    fn cover(link: bool, value: &str, saved: Option<&str>, credit: &str) -> ImageField {
        ImageField {
            label: "Image link (instead of uploading)".to_string(),
            value: value.to_string(),
            credit: Some(credit.to_string()),
            layout: ImageLayout::Cover,
            heading: Some("Cover image"),
            required: true,
            problem: None,
            errors: None,
            link,
            saved: saved.map(str::to_string),
        }
    }

    #[test]
    fn a_field_without_a_link_carries_the_address_unseen() {
        let html = cover(false, "/-uploaded/01M3AC977GY2W0R6FF0SHAWXFE", None, "")
            .render_once()
            .unwrap();

        check!(html.contains(r#"<input type="hidden" id="add-image" name="image" value="/-uploaded/01M3AC977GY2W0R6FF0SHAWXFE">"#));
        check!(!html.contains(r#"type="url""#));
        check!(!html.contains("Image link (instead of uploading)"));
        check!(html.contains(r#""image_link": "false""#));
        check!(html.contains("+ Image source and credit"));
    }

    #[test]
    fn the_credit_opens_once_there_is_something_to_see_in_it() {
        let saved = "https://example.org/a.jpg";
        // As saved, with no credit: closed.
        check!(!cover(true, saved, Some(saved), "").disclosed());
        // A credit opens it, link or not.
        check!(cover(false, saved, Some(saved), "Jo").disclosed());
        // A link typed in place of what's saved, where a link is offered.
        check!(cover(true, "https://example.org/b.jpg", Some(saved), "").disclosed());
        check!(!cover(false, "https://example.org/b.jpg", None, "").disclosed());
        // An upload is no link typed.
        check!(
            !cover(
                true,
                "/-uploaded/01M3AC977GY2W0R6FF0SHAWXFE",
                Some(saved),
                ""
            )
            .disclosed()
        );
        // A problem with the image may be the link's.
        let mut problem = cover(true, saved, Some(saved), "");
        problem.problem = Some("image-problem".to_string());
        check!(problem.disclosed());
    }

    #[test]
    fn a_picture_on_another_site_is_shown_through_the_thumbnail_service() {
        let html = cover(true, "https://example.org/a.jpg", None, "")
            .render_once()
            .unwrap();
        check!(!html.contains(r#"<img src="https://example.org/a.jpg""#));
        check!(html.contains(&format!(
            r#"<img src="{}""#,
            crate::component::html_escape(&crate::thumbnail::shown("https://example.org/a.jpg"))
        )));
    }
}
