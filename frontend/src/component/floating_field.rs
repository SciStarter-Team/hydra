use std::borrow::Cow;

use sailfish::TemplateOnce;

/// A single-value form field whose label sits in its box's border (the
/// `.pill-field` rules in `components/add-form.css`).
///
/// Fields with behaviour of their own (the place type-ahead, the time-zone
/// picker, selects) write the same `.pill-field` markup by hand; this covers
/// the plain inputs, which are most of them.
#[derive(TemplateOnce)]
#[template(path = "site/floating_field.stpl.html")]
pub struct FloatingField {
    kind: FieldKind,
    name: String,
    label: String,
    value: String,
    id: Option<String>,
    required: bool,
    icon: Option<FieldIcon>,
    autocomplete: Option<&'static str>,
    description_id: Option<Cow<'static, str>>,
    /// The id of the message telling the field's problem, when it has one.
    problem: Option<String>,
    /// The problems told under the field, when it tells its own: it is then
    /// their holder (see [`FieldProblems`]).
    told: Option<FieldProblems>,
    limit: Option<usize>,
    hint: Option<&'static str>,
    /// What the form's answers must be for the field to be required, as
    /// the form's stylesheet names it (`data-required-when`), when it's
    /// required only for some answers.
    required_when: Option<&'static str>,
}

impl FloatingField {
    pub fn new(
        kind: FieldKind,
        name: impl Into<String>,
        label: impl Into<String>,
        value: impl Into<String>,
    ) -> Self {
        FloatingField {
            kind,
            name: name.into(),
            label: label.into(),
            value: value.into(),
            id: None,
            required: false,
            icon: None,
            autocomplete: None,
            description_id: None,
            problem: None,
            told: None,
            limit: None,
            hint: None,
            required_when: None,
        }
    }

    /// Give the control an id. Fields in rows that are cloned client-side
    /// leave it unset, since a clone would repeat it.
    pub fn id(mut self, id: impl Into<String>) -> Self {
        self.id = Some(id.into());
        self
    }

    pub fn required(mut self) -> Self {
        self.required = true;
        self
    }

    pub fn icon(mut self, icon: FieldIcon) -> Self {
        self.icon = Some(icon);
        self
    }

    /// The `autocomplete` token saying what the field asks for ("email",
    /// "tel", ...), so browsers and assistive software can fill it in.
    pub fn autocomplete(mut self, token: &'static str) -> Self {
        self.autocomplete = Some(token);
        self
    }

    /// The id of the element giving guidance about the field (a help line
    /// written beside it), which assistive software reads with the field.
    pub fn described_by(mut self, id: impl Into<Cow<'static, str>>) -> Self {
        self.description_id = Some(id.into());
        self
    }

    /// Hold the value to `limit` characters (`maxlength`, which counts as
    /// `value.length` does), counting down under the field's box the last
    /// characters it has left, as orrery's forms do (`count`,
    /// js/detail-form.js). Reaching the limit is never a problem with the
    /// field: only a value saved longer before there was one is told how far
    /// over it is, and refused if it's edited without being shortened.
    pub fn limit(mut self, limit: usize) -> Self {
        self.limit = Some(limit);
        self
    }

    /// Mark the field required while the form's answers meet `condition`,
    /// which the form's stylesheet names (`data-required-when`); the check
    /// says what it needs.
    pub fn required_when(mut self, condition: &'static str) -> Self {
        self.required_when = Some(condition);
        self
    }

    /// Show `hint` in the field while it's empty: what a value looks like,
    /// such as "https://" or "e.g., Philadelphia".
    pub fn hint(mut self, hint: &'static str) -> Self {
        self.hint = Some(hint);
        self
    }

    /// The control's id: its own, or, for a field with a limit, whose
    /// character count is named after it, one made from its name, as orrery's
    /// `id_for` makes it (`resources[3][name]` is `resources-3-name`).
    fn control_id(&self) -> Option<String> {
        self.id
            .clone()
            .or_else(|| self.limit.map(|_| id_for(&self.name)))
    }

    /// The ids of a limited field's character count, and of the notice of
    /// what a paste too long for it lost. A field without a limit has
    /// neither.
    fn counter_id(&self) -> Option<String> {
        self.limit?;
        Some(format!("{}-counter", self.control_id()?))
    }

    fn cut_id(&self) -> Option<String> {
        self.limit?;
        Some(format!("{}-cut", self.control_id()?))
    }

    /// Mark the field invalid when one of `errors` is about it, and tell
    /// under it the problems told under it.
    pub fn errors(mut self, errors: &FormErrors) -> Self {
        self.problem = errors.described_by(&self.name);
        self.told = Some(FieldProblems::under(errors, &self.name));
        self
    }

    /// Mark the field invalid when one of `errors` is about it, leaving
    /// its problems to be told by what holds it (a date/time row, say).
    pub fn marked_by(mut self, errors: &FormErrors) -> Self {
        self.problem = errors.described_by(&self.name);
        self
    }

    fn invalid(&self) -> bool {
        self.problem.is_some()
    }

    /// The ids the control's `aria-describedby` lists: its problem's message
    /// when it has one, then its guidance, then its character count and
    /// what a paste lost.
    fn description_ids(&self) -> String {
        self.problem
            .clone()
            .into_iter()
            .chain(self.description_id.as_deref().map(str::to_string))
            .chain(self.counter_id())
            .chain(self.cut_id())
            .collect::<Vec<_>>()
            .join(" ")
    }
}

/// An id made from a control's `name`, as orrery's forms make one: a
/// bracket opens a part (`-`), a closing one is dropped, and anything else
/// not a letter, digit, `_` or `-` is a `-`.
pub fn id_for(name: &str) -> String {
    name.chars()
        .filter(|c| *c != ']')
        .map(|c| match c {
            c if c.is_ascii_alphanumeric() || c == '_' || c == '-' => c,
            _ => '-',
        })
        .collect()
}

/// One thing wrong with a submitted form: a message for the visitor and, where
/// the problem is one control's, that control's `name`, with any others it
/// implicates (either of which would fix it). The message is shown in an
/// element of its own ([`FormError::id`]), which describes each control it is
/// about, and those controls are marked `aria-invalid`.
#[derive(Debug, Clone)]
pub struct FormError {
    pub message: String,
    field: Option<String>,
    also: Vec<String>,
    /// Whether the control is required and hasn't been filled in, rather than
    /// filled in wrong.
    missing: bool,
}

impl FormError {
    /// The id of a problem about the submission as a whole.
    const GENERAL_ID: &'static str = "form-problem";

    /// An error about the control named `field`.
    pub fn at(field: impl Into<String>, message: impl Into<String>) -> Self {
        FormError {
            message: message.into(),
            field: Some(field.into()),
            also: Vec::new(),
            missing: false,
        }
    }

    /// An error about the control named `field`, which is required and
    /// hasn't been filled in.
    pub fn missing(field: impl Into<String>, message: impl Into<String>) -> Self {
        FormError {
            missing: true,
            ..FormError::at(field, message)
        }
    }

    /// Whether the control it's about is required and hasn't been filled in.
    pub fn is_missing(&self) -> bool {
        self.missing
    }

    /// Implicate the control named `field` as well.
    pub fn also(mut self, field: impl Into<String>) -> Self {
        self.also.push(field.into());
        self
    }

    /// An error about the submission as a whole.
    pub fn general(message: impl Into<String>) -> Self {
        FormError {
            message: message.into(),
            field: None,
            also: Vec::new(),
            missing: false,
        }
    }

    /// Whether this error is about the control named `field`: the one it
    /// names, or another it implicates.
    pub fn is_about(&self, field: &str) -> bool {
        self.field.as_deref() == Some(field) || self.also.iter().any(|also| also == field)
    }

    /// The controls this error is about: the one it is told under, then
    /// those it implicates.
    pub fn controls(&self) -> impl Iterator<Item = &str> {
        self.field
            .iter()
            .chain(self.also.iter())
            .map(String::as_str)
    }

    /// Whether this error is about the submission as a whole, no control's.
    pub fn is_general(&self) -> bool {
        self.field.is_none()
    }

    /// The id of the element showing the message, which describes the
    /// controls it is about: named for the control it is told under, so that
    /// it stays the same while the form's rows are renumbered (`-problem`
    /// ends every one, which is how a page's script knows them).
    pub fn id(&self) -> String {
        match &self.field {
            Some(field) => format!("{field}-problem"),
            None => Self::GENERAL_ID.to_string(),
        }
    }

    /// Whether this error is told under the control named `field`.
    pub fn is_told_under(&self, field: &str) -> bool {
        self.field.as_deref() == Some(field)
    }
}

/// Everything wrong with a submitted form, in the order its checks find
/// them, which is the order of the page, as orrery's event form finds them.
/// Only a control's first problem is told: one fixed, the next shows.
#[derive(Debug, Clone, Default)]
pub struct FormErrors(Vec<FormError>);

impl FormErrors {
    pub fn new() -> Self {
        Self::default()
    }

    /// Tell `error`, unless the control it is told under has a problem told
    /// already.
    pub fn push(&mut self, error: FormError) {
        let told = error.field.as_deref().is_some_and(|field| {
            self.0
                .iter()
                .any(|told| told.field.as_deref() == Some(field))
        });
        if !told {
            self.0.push(error);
        }
    }

    /// Tell the control named `field` `message`.
    pub fn refuse(&mut self, field: &str, message: &str) {
        self.push(FormError::at(field, message));
    }

    /// Tell the control named `field`, which is required and hasn't been
    /// filled in, `message`.
    pub fn require(&mut self, field: &str, message: &str) {
        self.push(FormError::missing(field, message));
    }

    /// The value `checked` comes to, or `None` once what's wrong with it is
    /// told.
    pub fn take<T>(&mut self, checked: Result<T, FormError>) -> Option<T> {
        checked.map_err(|error| self.push(error)).ok()
    }

    /// Keep only the errors `keep` says to.
    pub fn retain(&mut self, keep: impl FnMut(&FormError) -> bool) {
        self.0.retain(keep);
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn iter(&self) -> std::slice::Iter<'_, FormError> {
        self.0.iter()
    }

    /// The problem the control named `field` is marked with: the first told
    /// under it or implicating it.
    pub fn about(&self, field: &str) -> Option<&FormError> {
        self.0.iter().find(|error| error.is_about(field))
    }

    /// The id of the message describing the control named `field`, when it
    /// has a problem.
    pub fn described_by(&self, field: &str) -> Option<String> {
        self.about(field).map(FormError::id)
    }

    /// Whether the control named `field` has a problem.
    pub fn is_about(&self, field: &str) -> bool {
        self.about(field).is_some()
    }

    /// The first problem told, as a form that shows one at a time shows it.
    pub fn first(&self) -> Option<&FormError> {
        self.0.first()
    }

    /// How many required fields haven't been filled in.
    pub fn missing(&self) -> usize {
        self.0.iter().filter(|error| error.is_missing()).count()
    }

    /// How many controls are marked: told a problem, or implicated in one.
    pub fn marked(&self) -> usize {
        let mut controls: Vec<&str> = Vec::new();
        for control in self.0.iter().flat_map(FormError::controls) {
            if !controls.contains(&control) {
                controls.push(control);
            }
        }
        controls.len()
    }

    /// The problems about the submission as a whole, no control's.
    pub fn general(&self) -> impl Iterator<Item = &FormError> {
        self.0.iter().filter(|error| error.is_general())
    }

    /// `Ok(())` when nothing is wrong, and otherwise everything that is.
    pub fn into_result(self) -> Result<(), FormErrors> {
        if self.is_empty() { Ok(()) } else { Err(self) }
    }
}

impl From<FormError> for FormErrors {
    fn from(error: FormError) -> Self {
        FormErrors(vec![error])
    }
}

impl From<Option<FormError>> for FormErrors {
    fn from(error: Option<FormError>) -> Self {
        FormErrors(error.into_iter().collect())
    }
}

impl<'a> IntoIterator for &'a FormErrors {
    type Item = &'a FormError;
    type IntoIter = std::slice::Iter<'a, FormError>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum FieldKind {
    Text,
    Email,
    Tel,
    Url,
    Date,
    Time,
    /// A number with a fraction, such as a price: text, typed on a touch
    /// screen's number keyboard.
    Decimal,
    TextArea {
        rows: u8,
    },
}

impl FieldKind {
    fn control(self) -> Control {
        match self {
            FieldKind::Text | FieldKind::Decimal => Control::Input("text"),
            FieldKind::Email => Control::Input("email"),
            FieldKind::Tel => Control::Input("tel"),
            FieldKind::Url => Control::Input("url"),
            FieldKind::Date => Control::Input("date"),
            FieldKind::Time => Control::Input("time"),
            FieldKind::TextArea { rows } => Control::TextArea { rows },
        }
    }

    /// The keyboard a touch screen offers for it, when it's a number's.
    fn input_mode(self) -> Option<&'static str> {
        match self {
            FieldKind::Decimal => Some("decimal"),
            _ => None,
        }
    }
}

/// The element a field renders as: an `<input>` of the given type, or a
/// `<textarea>`.
#[derive(Clone, Copy)]
enum Control {
    Input(&'static str),
    TextArea { rows: u8 },
}

/// The leading icon drawn inside a field's box.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum FieldIcon {
    Calendar,
    Clock,
}

/// Where a field's problems are told: under it, in the element that holds
/// it and its message (`data-problem-holder`), which the page's script finds
/// from the field's control and tells the field's problems in as the person
/// goes (`data-problems`, js/detail-form.js). Each problem is in the element
/// describing the controls it's about ([`FormError::id`]), naming them
/// (`data-for`). Empty, it shows nothing, but is still where problems go.
#[derive(Debug, Clone, Default, TemplateOnce)]
#[template(path = "site/field_problems.stpl.html")]
pub struct FieldProblems {
    errors: Vec<FormError>,
}

impl FieldProblems {
    /// The problems of `errors` told under the control named `field`.
    pub fn under(errors: &FormErrors, field: &str) -> Self {
        Self::under_any(errors, |told| told == field)
    }

    /// The problems of `errors` told under any control `holds` says this
    /// holds: a date/time row holds its dates', times' and zone's.
    pub fn under_any(errors: &FormErrors, holds: impl Fn(&str) -> bool) -> Self {
        FieldProblems {
            errors: errors
                .iter()
                .filter(|error| error.field.as_deref().is_some_and(&holds))
                .cloned()
                .collect(),
        }
    }

    /// Every problem of `errors` that's a control's, as a form tells them as
    /// the person goes: its script puts each under its field.
    pub fn every(errors: &FormErrors) -> Self {
        Self::under_any(errors, |_| true)
    }

    fn data_for(error: &FormError) -> String {
        error.controls().collect::<Vec<_>>().join(" ")
    }
}

/// Above the button that submits a form, what stopped the last submission:
/// how many fields are still marked with a problem, which the page's script
/// counts down as they're put right (`data-one`, `data-many`, with `{n}` for
/// the number), and any problem with the submission as a whole, such as a
/// failed save. Nothing when there's neither. A refused submission takes the
/// person to its first problem; this is what they find when they come back to
/// submit again.
///
/// Held unshown (`data-unheard`), what the page's script says in their place
/// when a submission gets no answer at all: the connection dropped, or an
/// error came back instead of the form. Something new may have been added
/// all the same, so it isn't to be submitted again blindly. The words are
/// orrery's (`unheard`, src/detail/form/fields.rs there).
#[derive(TemplateOnce)]
#[template(path = "site/submit_problem.stpl.html")]
pub struct SubmitProblem {
    marked: usize,
    general: Vec<String>,
    one: String,
    many: String,
    unheard: String,
}

impl SubmitProblem {
    /// What stopped the submission of a form for a `noun` ("event",
    /// "project"), `editing` something saved or adding something new,
    /// refused with `errors`.
    pub fn of(errors: &FormErrors, noun: &str, editing: bool) -> Self {
        let again = if editing { "save" } else { "submit" };
        let unheard = if editing {
            String::from(
                "We couldn’t confirm that your changes were saved. Try saving again in a moment.",
            )
        } else {
            format!(
                "We couldn’t confirm that your {noun} was submitted. Check for it on your dashboard before you submit it again."
            )
        };
        SubmitProblem {
            marked: errors.marked(),
            general: errors
                .general()
                .map(|error| error.message.clone())
                .collect(),
            one: format!("Fix the field marked in red above, then {again} again."),
            many: format!("Fix the {{n}} fields marked in red above, then {again} again."),
            unheard,
        }
    }

    /// The id of the problem with the submission as a whole.
    fn general_id(&self) -> &'static str {
        FormError::GENERAL_ID
    }

    /// What's said of the fields still marked, as the page's script says it.
    fn fields_to_fix(&self) -> String {
        match self.marked {
            1 => self.one.clone(),
            n => self.many.replace("{n}", &n.to_string()),
        }
    }
}

/// By the button that submits a form, how much is left to do before it can be,
/// and a way to what that is. It's empty until the page's script has asked
/// (the form's `data-check`), and the answer fills it in.
#[derive(Debug, Default, TemplateOnce)]
#[template(path = "site/left_to_do.stpl.html")]
pub struct LeftToDo {
    /// How many required fields haven't been filled in.
    missing: usize,
    /// How many have been filled in wrong.
    wrong: usize,
}

impl LeftToDo {
    /// What `errors` leave to do.
    pub fn of(errors: &FormErrors) -> Self {
        let missing = errors.missing();
        LeftToDo {
            missing,
            wrong: errors.iter().filter(|error| !error.is_general()).count() - missing,
        }
    }

    fn words(&self) -> String {
        let missing = match self.missing {
            0 => None,
            1 => Some("1 required field left to fill in".to_string()),
            n => Some(format!("{n} required fields left to fill in")),
        };
        let wrong = match self.wrong {
            0 => None,
            1 => Some("1 field to fix".to_string()),
            n => Some(format!("{n} fields to fix")),
        };
        let parts: Vec<String> = missing.into_iter().chain(wrong).collect();
        if parts.is_empty() {
            String::new()
        } else {
            format!("{}.", parts.join(", and "))
        }
    }
}

/// What a form's script is answered as the person goes: everything wrong with
/// the form's fields, each problem for the script to tell under its field once
/// the person has visited it, and how much is left to do.
#[derive(TemplateOnce)]
#[template(path = "site/check_answer.stpl.html")]
pub struct CheckAnswer {
    problems: FieldProblems,
    left: LeftToDo,
}

impl CheckAnswer {
    /// The answer about a form with `errors`.
    pub fn new(errors: &FormErrors) -> Self {
        CheckAnswer {
            problems: FieldProblems::every(errors),
            left: LeftToDo::of(errors),
        }
    }
}

/// A refused change's problems, told in a form that changes one part of a
/// page, each in the element that describes its controls.
#[derive(TemplateOnce)]
#[template(path = "site/form_error_messages.stpl.html")]
pub struct FormErrorMessages<'a> {
    pub errors: &'a FormErrors,
}

#[cfg(test)]
mod tests {
    use assert2::check;

    use super::*;

    /// A field the form's error is about is marked invalid and described by
    /// the error message ahead of its own guidance; other fields are not.
    #[test]
    fn error_marks_only_its_field() {
        let error = FormError::at("name", "Please enter a name.");

        let named = FloatingField::new(FieldKind::Text, "name", "Name", "")
            .described_by("name-help")
            .errors(&FormErrors::from(error.clone()))
            .render_once()
            .unwrap();
        assert!(named.contains(r#"aria-invalid="true""#));
        assert!(named.contains(r#"aria-describedby="name-problem name-help""#));

        let other = FloatingField::new(FieldKind::Text, "description", "Details", "")
            .errors(&FormErrors::from(error.clone()))
            .render_once()
            .unwrap();
        assert!(!other.contains("aria-invalid"));
        assert!(!other.contains("aria-describedby"));
    }

    #[test]
    fn a_limited_field_is_held_to_its_limit_and_counts_in_its_box() {
        let field = |value: &str| {
            FloatingField::new(FieldKind::Text, "name", "Name", value)
                .id("event-name")
                .described_by("name-help")
                .limit(5)
                .render_once()
                .unwrap()
        };

        let html = field("Café");
        check!(html.contains(r#"maxlength="5" data-limit="5""#));
        check!(html.contains(r#"aria-describedby="name-help event-name-counter event-name-cut""#));
        // The script keeps the count, in the box after the control.
        let counter = html
            .find(r#"<span id="event-name-counter" class="pill-counter"></span>"#)
            .unwrap();
        check!(counter > html.find("</label>").unwrap());
        check!(counter < html.find("event-name-counter-said").unwrap());
        check!(html.contains(
            r#"<span id="event-name-counter-said" class="sr-only" aria-live="polite"></span>"#
        ));
        check!(html.contains(r#"<p id="event-name-cut" class="pill-cut"></p>"#));
        check!(!html.contains("hx-on:input"));

        // A row's field, with no id of its own, is named for its control.
        let html = FloatingField::new(FieldKind::Text, "resources[3][name]", "Name", "")
            .limit(255)
            .render_once()
            .unwrap();
        check!(html.contains(r#"id="resources-3-name""#));
        check!(html.contains(r#"id="resources-3-name-counter""#));
    }

    #[test]
    fn a_field_without_a_limit_has_no_count() {
        let html = FloatingField::new(FieldKind::Text, "name", "Name", "")
            .id("event-name")
            .described_by("name-help")
            .render_once()
            .unwrap();
        check!(!html.contains("pill-counter"));
        check!(!html.contains("pill-cut"));
        check!(html.contains(r#"aria-describedby="name-help""#));
    }

    #[test]
    fn an_answer_dependent_asterisk_names_its_condition() {
        let html = FloatingField::new(FieldKind::Url, "url", "Event webpage", "")
            .required_when("webpage")
            .render_once()
            .unwrap();
        check!(html.contains(
            r#"<span class="pill-required" aria-hidden="true" data-required-when="webpage"> *</span>"#
        ));
        check!(!html.contains(" required"));
    }

    #[test]
    fn a_decimal_asks_for_the_number_keyboard() {
        let html = FloatingField::new(FieldKind::Decimal, "total_expense", "Cost", "")
            .render_once()
            .unwrap();
        check!(html.contains(r#"type="text""#));
        check!(html.contains(r#"inputmode="decimal""#));
    }

    #[test]
    fn general_errors_mark_no_field() {
        let error = FormError::general("Something went wrong.");
        let field = FloatingField::new(FieldKind::Text, "name", "Name", "")
            .errors(&FormErrors::from(error.clone()))
            .render_once()
            .unwrap();
        assert!(!field.contains("aria-invalid"));
    }

    /// Every problem is told, in the order found, but only a control's
    /// first; a control another implicates is marked with that one.
    #[test]
    fn a_control_has_its_first_problem_told() {
        let mut errors = FormErrors::new();
        errors.push(FormError::at("name", "Please enter a name."));
        errors.push(FormError::at("how_to_join", "Please explain how.").also("url"));
        errors.push(FormError::at("name", "Please shorten the name."));
        errors.push(FormError::at("url", "Please check the webpage."));

        let told = errors
            .iter()
            .map(|e| e.message.as_str())
            .collect::<Vec<_>>();
        check!(
            told == [
                "Please enter a name.",
                "Please explain how.",
                "Please check the webpage."
            ]
        );
        check!(errors.described_by("url") == Some("how_to_join-problem".to_string()));
        check!(errors.described_by("description") == None);
    }

    /// A field that tells its own problems holds them under its box, each
    /// in the element that describes its controls; one marked by a problem
    /// told elsewhere is only marked.
    #[test]
    fn a_field_tells_its_problems_under_it() {
        let errors = FormErrors::from(FormError::at("name", "Enter a name.").also("url"));

        let told = FloatingField::new(FieldKind::Text, "name", "Name", "")
            .errors(&errors)
            .render_once()
            .unwrap();
        check!(told.contains(r#"<div class="pill-slot" data-problem-holder>"#));
        check!(told.contains(
            r#"<div class="field-problems" data-problems><p id="name-problem" class="field-problem" data-for="name url">Enter a name.</p></div>"#
        ));

        // Implicated, it's marked, but the problem is told under `name`.
        let implicated = FloatingField::new(FieldKind::Url, "url", "Link", "")
            .errors(&errors)
            .render_once()
            .unwrap();
        check!(implicated.contains(r#"aria-describedby="name-problem""#));
        check!(implicated.contains(r#"<div class="field-problems" data-problems></div>"#));

        let marked = FloatingField::new(FieldKind::Text, "name", "Name", "")
            .marked_by(&errors)
            .render_once()
            .unwrap();
        check!(marked.contains(r#"aria-invalid="true""#));
        check!(!marked.contains("data-problem-holder"));
        check!(!marked.contains("Enter a name."));
    }

    /// Above the submit button: how many fields are marked, in words the
    /// page's script can say again as they're put right, and a failure of
    /// the submission as a whole.
    #[test]
    fn the_submit_button_is_told_how_many_fields_are_left_to_fix() {
        let line = |errors: &FormErrors, editing: bool| {
            SubmitProblem::of(errors, "event", editing)
                .render_once()
                .unwrap()
        };
        let mut errors = FormErrors::new();
        // Only what's held for an unanswered submission, unshown.
        let none = line(&errors, false);
        check!(none.trim().starts_with("<template data-unheard>"));
        check!(none.trim().ends_with("</template>"));
        check!(none.matches("data-submit-problem").count() == 1);

        errors.push(FormError::at("name", "Enter a name for your event."));
        let one = line(&errors, false);
        check!(one.contains(">Fix the field marked in red above, then submit again.</p>"));
        check!(
            one.contains(
                r#"data-many="Fix the {n} fields marked in red above, then submit again.""#
            )
        );

        // A problem shared with another field marks both.
        errors.push(FormError::at("how_to_join", "Explain how people join.").also("url"));
        check!(errors.marked() == 3);
        check!(
            line(&errors, true)
                .contains(">Fix the 3 fields marked in red above, then save again.</p>")
        );

        let failed = line(
            &FormErrors::from(FormError::general("The save failed.")),
            false,
        );
        check!(failed.contains(r#"<p id="form-problem" class="field-problem submit-problem" tabindex="-1" data-submit-problem>The save failed.</p>"#));
        check!(!failed.contains("data-many"));
    }

    #[test]
    fn an_unanswered_submission_isnt_simply_sent_again() {
        let errors = FormErrors::new();
        let adding = SubmitProblem::of(&errors, "project", false)
            .render_once()
            .unwrap();
        check!(adding.contains(
            "We couldn’t confirm that your project was submitted. Check for it on your dashboard before you submit it again."
        ));

        let editing = SubmitProblem::of(&errors, "project", true)
            .render_once()
            .unwrap();
        check!(editing.contains(
            "We couldn’t confirm that your changes were saved. Try saving again in a moment."
        ));
    }

    /// The answer tells every field's problem, and says how many required
    /// fields are left unfilled and how many are filled in wrong.
    #[test]
    fn the_answer_tells_every_problem_and_counts_whats_left() {
        let mut errors = FormErrors::new();
        let answer = |errors: &FormErrors| CheckAnswer::new(errors).render_once().unwrap();
        let says = |words: &str| format!("data-left-to-do>{words}</p>");
        check!(answer(&errors).contains(&says("")));

        errors.push(FormError::missing("name", "Enter a name.").also("handle"));
        check!(answer(&errors).contains(&says("1 required field left to fill in.")));

        errors.push(FormError::at("url", "Check the link."));
        let both = answer(&errors);
        check!(both.contains(&says(
            "1 required field left to fill in, and 1 field to fix."
        )));
        check!(both.contains(r#"data-for="name handle">Enter a name.</p>"#));
        check!(both.contains(r#"data-for="url">Check the link.</p>"#));

        errors.push(FormError::missing("description", "Describe it."));
        errors.push(FormError::at("cost", "Shorten the price."));
        check!(answer(&errors).contains(&says(
            "2 required fields left to fill in, and 2 fields to fix."
        )));

        // A problem with the submission as a whole is no field to fix.
        let general = FormErrors::from(FormError::general("The save failed."));
        check!(answer(&general).contains(&says("")));

        let wrong = FormErrors::from(FormError::at("url", "Check the link."));
        check!(answer(&wrong).contains(&says("1 field to fix.")));

        // The form starts with nothing said.
        let start = LeftToDo::default().render_once().unwrap();
        check!(start.contains(&says("")));
        check!(start.contains("data-show-problems hidden"));
    }

    /// The problems a form tells as the person goes: each a control's, for
    /// the page's script to put under its field.
    #[test]
    fn every_problem_of_a_control_is_told_as_the_person_goes() {
        let mut errors = FormErrors::from(FormError::at("how_to_join", "Explain how.").also("url"));
        errors.push(FormError::general("Something went wrong."));
        let told = FieldProblems::every(&errors).render_once().unwrap();
        check!(told.contains(r#"<p id="how_to_join-problem" class="field-problem" data-for="how_to_join url">Explain how.</p>"#));
        check!(!told.contains("Something went wrong."));
    }
}
