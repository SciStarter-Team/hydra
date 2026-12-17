//! The countries a project is open in, as the project form asks for them
//! ([`CountryPicker`]): a chip for each one chosen, over a search that finds
//! more by name ([`country_search`]). There are too many countries to
//! scroll through, so they're found by name, any number of them.

use poem::{
    IntoResponse, Response, handler,
    http::StatusCode,
    web::{Html, Query},
};
use sailfish::TemplateOnce;

use crate::{
    component::floating_field::FormErrors, middleware::authorization::Authenticated,
    project::where_and_how::Country,
};

/// Where a picker's search asks for countries.
pub const SEARCH_PATH: &str = "/add/project/countries";

/// The field the countries are submitted as, `countries[]`, and their
/// problems told under.
pub const FIELD: &str = "countries";

/// The most countries a search offers at once.
const OFFERED: usize = 8;

/// The countries chosen, each removable, over the search that adds them, a
/// combobox (js/combobox.js) whose options [`country_search`] sends; what
/// picking one does is js/project-form.js's.
#[derive(TemplateOnce)]
#[template(path = "site/country_picker.stpl.html")]
pub struct CountryPicker {
    /// The countries chosen, by code and name; a code no country has is
    /// named by itself, so it can be seen and taken off.
    chosen: Vec<(String, String)>,
    errors: FormErrors,
}

impl CountryPicker {
    /// The picker holding `codes`, each named from `countries`, with the
    /// form's `errors`.
    pub fn of(codes: &[String], countries: &[Country], errors: &FormErrors) -> Self {
        let named = |code: &String| {
            countries
                .iter()
                .find(|country| &country.code == code)
                .map_or_else(|| code.clone(), |country| country.name.clone())
        };
        CountryPicker {
            chosen: codes
                .iter()
                .map(|code| (code.clone(), named(code)))
                .collect(),
            errors: errors.clone(),
        }
    }
}

/// What a search found, as the picker's options; and, out of band, how
/// many, said aloud. `found` is `None` when nothing was searched for.
#[derive(TemplateOnce)]
#[template(path = "site/country_results.stpl.html")]
struct CountryResults {
    found: Option<Vec<Country>>,
}

/// Of `countries`, those not among `chosen` with a word of their name
/// starting with `typed`, or whose code it is: those whose names start with
/// it first, then by name; the first few.
fn found(countries: Vec<Country>, typed: &str, chosen: &[String]) -> Vec<Country> {
    let typed = typed.trim().to_lowercase();
    let starts = |name: &str| name.to_lowercase().starts_with(&typed);
    let word = |name: &str| {
        name.to_lowercase()
            .split(|c: char| c.is_whitespace() || ",()-".contains(c))
            .any(|word| word.starts_with(&typed))
    };
    let mut found: Vec<Country> = countries
        .into_iter()
        .filter(|country| {
            !chosen.contains(&country.code)
                && (word(&country.name) || country.code.to_lowercase() == typed)
        })
        .collect();
    // Stable: the names' order stands among those alike.
    found.sort_by_key(|country| !starts(&country.name));
    found.truncate(OFFERED);
    found
}

/// GET `/add/project/countries?q=&countries[]=` -- the countries whose names
/// have a word starting with what's typed, but those already chosen: a
/// picker's options. Only for those signed in, who are the only ones the
/// form is shown to.
#[handler]
#[tracing::instrument]
pub async fn country_search(
    Authenticated(user_info): Authenticated,
    Query(pairs): Query<Vec<(String, String)>>,
) -> poem::Result<Response> {
    if user_info.is_none() {
        return Err(poem::Error::from_status(StatusCode::NOT_FOUND));
    }
    let typed = pairs
        .iter()
        .find(|(key, _)| key == "q")
        .map(|(_, value)| value.trim())
        .unwrap_or("");
    let chosen: Vec<String> = pairs
        .iter()
        .filter(|(key, _)| key == "countries[]")
        .map(|(_, code)| code.trim().to_ascii_uppercase())
        .collect();
    let found = if typed.is_empty() {
        None
    } else {
        Some(found(Country::all().await?, typed, &chosen))
    };
    Ok(Html(
        CountryResults { found }
            .render_once()
            .map_err(anyhow::Error::from)?,
    )
    .into_response())
}

#[cfg(test)]
mod tests {
    use assert2::check;

    use super::*;

    fn countries() -> Vec<Country> {
        [
            ("AU", "Australia"),
            ("AT", "Austria"),
            ("CA", "Canada"),
            ("GB", "United Kingdom"),
            ("US", "United States of America"),
            ("ZA", "South Africa"),
        ]
        .into_iter()
        .map(|(code, name)| Country {
            code: code.into(),
            name: name.into(),
        })
        .collect()
    }

    fn codes(found: Vec<Country>) -> Vec<String> {
        found.into_iter().map(|country| country.code).collect()
    }

    #[test]
    fn countries_are_found_by_a_word_of_their_names_or_their_code() {
        check!(codes(found(countries(), "aus", &[])) == vec!["AU", "AT"]);
        check!(codes(found(countries(), "austr", &[])) == vec!["AU", "AT"]);
        check!(codes(found(countries(), "austri", &[])) == vec!["AT"]);
        check!(codes(found(countries(), "a", &[])) == vec!["AU", "AT", "US", "ZA"]);
        check!(codes(found(countries(), "kingdom", &[])) == vec!["GB"]);
        check!(codes(found(countries(), "ca", &[])) == vec!["CA"]);
        check!(codes(found(countries(), "united", &["GB".into()])) == vec!["US"]);
    }
}
