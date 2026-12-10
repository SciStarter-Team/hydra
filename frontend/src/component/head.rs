use sailfish::TemplateOnce;

#[derive(Debug, TemplateOnce)]
#[template(path = "site/head.stpl.html")]
pub struct Head {
    enable_webawesome: bool,
    enable_sse: bool,
    enable_quill: bool,
    enable_maplibre: bool,
    enable_region_editor: bool,
    enable_combobox: bool,
    enable_related_picker: bool,
    enable_slick: bool,
    enable_jquery: bool,
    enable_geosearch: bool,
    enable_event_form: bool,
    enable_project_form: bool,
    enable_image_upload: bool,
}

impl Default for Head {
    fn default() -> Self {
        Head {
            enable_webawesome: true,
            enable_sse: false,
            enable_quill: false,
            enable_maplibre: false,
            enable_region_editor: false,
            enable_combobox: false,
            enable_related_picker: false,
            enable_slick: false,
            enable_jquery: false,
            enable_geosearch: false,
            enable_event_form: false,
            enable_project_form: false,
            enable_image_upload: false,
        }
    }
}

impl Head {
    #[tracing::instrument]
    pub fn with_webawesome(mut self) -> Self {
        self.enable_webawesome = true;
        self
    }

    #[tracing::instrument]
    pub fn with_sse(mut self) -> Self {
        self.enable_sse = true;
        self
    }

    #[tracing::instrument]
    pub fn with_quill(mut self) -> Self {
        self.enable_quill = true;
        self
    }

    #[tracing::instrument]
    pub fn with_maplibre(mut self) -> Self {
        self.enable_maplibre = true;
        self
    }

    /// Enable the reusable map-based region editor. Implies (and builds on)
    /// `with_maplibre`, since the editor is driven by MapLibre, and
    /// `with_combobox`, which its search is.
    #[tracing::instrument]
    pub fn with_region_editor(mut self) -> Self {
        self.enable_region_editor = true;
        self.with_maplibre().with_combobox()
    }

    /// Enable the script behind every search whose options the server sends
    /// (js/combobox.js).
    #[tracing::instrument]
    pub fn with_combobox(mut self) -> Self {
        self.enable_combobox = true;
        self
    }

    #[tracing::instrument]
    pub fn without_region_editor(mut self) -> Self {
        self.enable_region_editor = false;
        self
    }

    #[tracing::instrument]
    pub fn with_slick(mut self) -> Self {
        self.enable_slick = true;
        self.with_jquery()
    }

    #[tracing::instrument]
    pub fn with_jquery(mut self) -> Self {
        self.enable_jquery = true;
        self
    }

    #[tracing::instrument]
    pub fn without_webawesome(mut self) -> Self {
        self.enable_webawesome = false;
        self
    }

    #[tracing::instrument]
    pub fn without_sse(mut self) -> Self {
        self.enable_sse = false;
        self
    }

    #[tracing::instrument]
    pub fn without_quill(mut self) -> Self {
        self.enable_quill = false;
        self
    }

    #[tracing::instrument]
    pub fn without_maplibre(mut self) -> Self {
        self.enable_maplibre = false;
        self
    }

    #[tracing::instrument]
    pub fn without_slick(mut self) -> Self {
        self.enable_slick = false;
        self
    }

    #[tracing::instrument]
    pub fn with_geosearch(mut self) -> Self {
        self.enable_geosearch = true;
        self
    }

    #[tracing::instrument]
    pub fn without_jquery(mut self) -> Self {
        self.enable_jquery = false;
        self.without_slick()
    }

    /// Enable the scripts that drive the event form, wherever it is: adding
    /// an event, editing one, and in the admin.
    #[tracing::instrument]
    pub fn with_event_form(mut self) -> Self {
        self.enable_event_form = true;
        // Where an event is held is picked on a map, as an area or a place;
        // the projects and the larger event it's linked to are found by
        // searches.
        self.with_region_editor()
            .with_image_upload()
            .with_related_picker()
    }

    /// Enable the scripts that drive the project form, adding a project and
    /// editing one.
    #[tracing::instrument]
    pub fn with_project_form(mut self) -> Self {
        self.enable_project_form = true;
        // Where a project is done is drawn on a map, as an area; related
        // projects are found by searches.
        self.with_region_editor()
            .with_image_upload()
            .with_related_picker()
    }

    /// Enable the script that picks the projects or events a form links to
    /// (`crate::add::related::RelatedPicker`), each found by a combobox.
    #[tracing::instrument]
    pub fn with_related_picker(mut self) -> Self {
        self.enable_related_picker = true;
        self.with_combobox()
    }

    /// Enable the script that shrinks a picture chosen for an image field
    /// (`crate::component::image_field::ImageField`) before it's uploaded,
    /// wherever a page has one.
    #[tracing::instrument]
    pub fn with_image_upload(mut self) -> Self {
        self.enable_image_upload = true;
        self
    }

    #[tracing::instrument]
    pub fn without_geosearch(mut self) -> Self {
        self.enable_geosearch = false;
        self
    }
}

#[cfg(test)]
mod tests {
    use assert2::check;

    use super::*;

    #[test]
    fn the_event_forms_scripts_come_once_and_only_when_asked() {
        let scripts = [
            "date-rows.js",
            "location-picker.js",
            "event-answers.js",
            "native-picker.js",
            "tags-input.js",
            "quiet-disclosure.js",
            "detail-form.js",
            "event-form.js",
            "image-upload.js",
            "combobox.js",
            "related-picker.js",
            "mapbox-gl-draw.js",
            "mapbox-gl-draw.css",
            "region-editor.js",
        ];

        let html = Head::default().with_event_form().render_once().unwrap();
        for script in scripts {
            check!(html.matches(script).count() == 1, "{script}");
        }

        let html = Head::default().render_once().unwrap();
        for script in scripts {
            check!(!html.contains(script), "{script}");
        }
    }

    #[test]
    fn the_project_forms_scripts_come_once_and_only_when_asked() {
        let scripts = [
            "location-picker.js",
            "tags-input.js",
            "quiet-disclosure.js",
            "detail-form.js",
            "project-form.js",
            "image-upload.js",
            "combobox.js",
            "related-picker.js",
            "mapbox-gl-draw.js",
            "mapbox-gl-draw.css",
            "region-editor.js",
        ];

        let html = Head::default().with_project_form().render_once().unwrap();
        for script in scripts {
            check!(html.matches(script).count() == 1, "{script}");
        }
        check!(!html.contains("event-form.js"));

        let html = Head::default().render_once().unwrap();
        for script in scripts {
            check!(!html.contains(script), "{script}");
        }
    }
}
