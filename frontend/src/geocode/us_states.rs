//! The United States as people type it into an address, as orrery's
//! `projects/us_states.py` reads it: which typed countries name the US, and
//! which typed states are its states.

/// The states, and the District of Columbia, by postal code and name, as
/// orrery's `STATES`. The postal code is the state's ISO 3166-2 code within
/// the US, which is how a geocoder names it.
const STATES: [(&str, &str); 51] = [
    ("AL", "Alabama"),
    ("AK", "Alaska"),
    ("AZ", "Arizona"),
    ("AR", "Arkansas"),
    ("CA", "California"),
    ("CO", "Colorado"),
    ("CT", "Connecticut"),
    ("DE", "Delaware"),
    ("FL", "Florida"),
    ("GA", "Georgia"),
    ("HI", "Hawaii"),
    ("ID", "Idaho"),
    ("IL", "Illinois"),
    ("IN", "Indiana"),
    ("IA", "Iowa"),
    ("KS", "Kansas"),
    ("KY", "Kentucky"),
    ("LA", "Louisiana"),
    ("ME", "Maine"),
    ("MD", "Maryland"),
    ("MA", "Massachusetts"),
    ("MI", "Michigan"),
    ("MN", "Minnesota"),
    ("MS", "Mississippi"),
    ("MO", "Missouri"),
    ("MT", "Montana"),
    ("NE", "Nebraska"),
    ("NV", "Nevada"),
    ("NH", "New Hampshire"),
    ("NJ", "New Jersey"),
    ("NM", "New Mexico"),
    ("NY", "New York"),
    ("NC", "North Carolina"),
    ("ND", "North Dakota"),
    ("OH", "Ohio"),
    ("OK", "Oklahoma"),
    ("OR", "Oregon"),
    ("PA", "Pennsylvania"),
    ("RI", "Rhode Island"),
    ("SC", "South Carolina"),
    ("SD", "South Dakota"),
    ("TN", "Tennessee"),
    ("TX", "Texas"),
    ("UT", "Utah"),
    ("VT", "Vermont"),
    ("VA", "Virginia"),
    ("WA", "Washington"),
    ("WV", "West Virginia"),
    ("WI", "Wisconsin"),
    ("WY", "Wyoming"),
    ("DC", "District of Columbia"),
];

/// The postal code of the state `text` is, when it is exactly a state's name
/// or code, ignoring case and spacing; `None` for anything else.
pub fn state_code(text: &str) -> Option<&'static str> {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    STATES
        .iter()
        .find(|(code, name)| text.eq_ignore_ascii_case(code) || text.eq_ignore_ascii_case(name))
        .map(|(code, _)| *code)
}

/// Whether a typed country names the United States, however it's spelled or
/// punctuated: "USA", "U.S. A.", "United States of America", and the
/// misspellings people type ("Unites States", "United States of Amerca").
pub fn names_united_states(text: &str) -> bool {
    let letters: String = text
        .chars()
        .filter(|c| c.is_alphabetic())
        .flat_map(char::to_lowercase)
        .collect();
    matches!(letters.as_str(), "us" | "usa" | "america")
        || (letters.starts_with("unit") && letters.contains("stat"))
}

#[cfg(test)]
mod tests {
    use assert2::check;

    use super::*;

    #[test]
    fn a_state_is_known_by_its_name_or_its_code() {
        check!(state_code("AZ") == Some("AZ"));
        check!(state_code(" new   jersey ") == Some("NJ"));
        check!(state_code("dc") == Some("DC"));
        check!(state_code("CA, OR, WA") == None);
        check!(state_code("Ontario") == None);
    }

    #[test]
    fn the_united_states_however_it_is_typed() {
        for typed in [
            "US",
            "U.S.A.",
            "U.S. A.",
            "usa",
            "United States of America",
            "Unites States",
            "United States of Amerca",
            "America",
        ] {
            check!(names_united_states(typed), "{typed}");
        }
        for typed in ["", "Canada", "United Kingdom", "Australia", "UK"] {
            check!(!names_united_states(typed), "{typed}");
        }
    }
}
