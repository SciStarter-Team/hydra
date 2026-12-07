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
    /// The guidance on the image under a [`ImageLayout::Cover`] field's
    /// cover, where the form says more than [`COVER_HELP`].
    pub help: Option<&'static str>,
}

impl ImageField {
    /// The guidance on the image under a cover.
    fn help(&self) -> &'static str {
        self.help.unwrap_or(COVER_HELP)
    }
}

/// What a [`ImageLayout::Cover`] field says of the image, unless its form
/// says more.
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
}
