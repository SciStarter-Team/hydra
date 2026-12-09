//! The order a list's values are offered in, by the forms and the finders,
//! as orrery's `detail::form::order` has it. Most lists have no order of
//! their own, and are offered by name, so a value is found where it's
//! looked for; a list whose order means something (ages, from youngest)
//! keeps the order it's stored in.

/// How a list's values are offered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Order {
    /// As stored, for a list whose order means something.
    Stored,

    /// By name, any catch-all ("Other", "Other/none") after the rest.
    ByName,
}

impl Order {
    /// Puts `values`, which are in their stored order, in this order, each
    /// value's words being `name`'s.
    pub fn arrange<T>(self, values: &mut [T], name: impl Fn(&T) -> &str) {
        if self == Order::ByName {
            values.sort_by_cached_key(|value| {
                let name = name(value);
                (is_catch_all(name), name.to_lowercase())
            });
        }
    }
}

/// Whether a value is a list's catch-all: its first word is "Other".
fn is_catch_all(name: &str) -> bool {
    name.split(|c: char| !c.is_alphanumeric())
        .find(|word| !word.is_empty())
        .is_some_and(|word| word.eq_ignore_ascii_case("other"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use assert2::check;

    fn arranged(order: Order, names: &[&'static str]) -> Vec<&'static str> {
        let mut names = names.to_vec();
        order.arrange(&mut names, |name| name);
        names
    }

    #[test]
    fn by_name_puts_the_catch_alls_last() {
        check!(
            arranged(
                Order::ByName,
                &[
                    "Other/none",
                    "NASA",
                    "bureau",
                    "Other executive branch agency",
                    "Otters",
                    "Civic : policy",
                    "Other : regulation",
                ]
            ) == [
                "bureau",
                "Civic : policy",
                "NASA",
                "Otters",
                "Other : regulation",
                "Other executive branch agency",
                "Other/none",
            ]
        );
    }

    #[test]
    fn stored_keeps_the_stored_order() {
        let ages = ["Ages 6–9", "Ages 10–12", "Ages 65+"];
        check!(arranged(Order::Stored, &ages) == ages);
    }
}
