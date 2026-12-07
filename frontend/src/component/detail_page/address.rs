//! A postal address, as an event's venue and a project done at one place
//! write it, on their pages, their cards and their Markdown, as orrery's
//! `detail::address` writes it.

/// Where something is held or done: each part empty when it wasn't given.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Address {
    /// The place's own name, such as a venue's.
    pub name: String,
    pub street: String,
    pub city: String,
    pub state: String,
    pub zip: String,
    pub country: String,
}

impl Address {
    /// A line to each part given: the name, the street, the town with its
    /// state and postal code, and the country.
    pub fn lines(&self) -> Vec<String> {
        [
            self.name.clone(),
            self.street.clone(),
            self.locality(),
            self.country.clone(),
        ]
        .into_iter()
        .filter(|line| !line.is_empty())
        .collect()
    }

    /// The town, state and postal code, on one line as an address writes
    /// them: "Calverton, New York 11933".
    pub fn locality(&self) -> String {
        let region = joined([self.state.as_str(), self.zip.as_str()], " ");
        joined([self.city.as_str(), region.as_str()], ", ")
    }
}

/// The parts that aren't empty, joined with `separator`.
fn joined<'a>(parts: impl IntoIterator<Item = &'a str>, separator: &str) -> String {
    parts
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(separator)
}

#[cfg(test)]
mod tests {
    use assert2::check;

    use super::*;

    #[test]
    fn an_address_is_written_a_line_to_each_part_given() {
        let mut address = Address {
            name: "Wildwood State Park".into(),
            street: "1368 Sound Avenue".into(),
            city: "Calverton".into(),
            state: "New York".into(),
            zip: "11933".into(),
            country: "United States".into(),
        };
        check!(address.locality() == "Calverton, New York 11933");
        check!(
            address.lines()
                == vec![
                    "Wildwood State Park",
                    "1368 Sound Avenue",
                    "Calverton, New York 11933",
                    "United States",
                ]
        );

        address.street.clear();
        address.state.clear();
        check!(address.locality() == "Calverton, 11933");
        check!(address.lines() == vec!["Wildwood State Park", "Calverton, 11933", "United States"]);
        check!(Address::default().lines().is_empty());
    }
}
