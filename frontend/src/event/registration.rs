//! How people sign up for an event, as orrery's event form asks it: whether
//! they must register ("Registration required?"), and where they register or
//! get tickets. An event saved before the question was asked has no answer,
//! and keeps its link alone. When registration opens is kept as it was saved
//! (through the API, or from orrery), but no longer asked or shown, as orrery
//! no longer asks or shows it.
//!
//! They're one value to change, since one that requires registration says
//! where.

use anyhow::Error;
use common::{shared::db, timestring::TimeString};
use ulid::Ulid;

/// The answer to "Registration required?".
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum Registration {
    #[serde(rename = "required")]
    Required,
    /// Nobody registers.
    #[serde(rename = "none")]
    NotNeeded,
    #[serde(rename = "optional")]
    Optional,
}

impl Registration {
    /// The answers, in the order the forms offer them.
    pub const ALL: [Registration; 3] = [
        Registration::Required,
        Registration::NotNeeded,
        Registration::Optional,
    ];

    /// The answer as it is stored and submitted.
    pub fn as_str(self) -> &'static str {
        match self {
            Registration::Required => "required",
            Registration::NotNeeded => "none",
            Registration::Optional => "optional",
        }
    }

    /// The answer `value` names, or `None` for no answer or one that isn't
    /// known.
    pub fn parse(value: &str) -> Option<Registration> {
        Registration::ALL
            .into_iter()
            .find(|answer| answer.as_str() == value.trim())
    }

    /// The answer as the forms offer it, to "Registration required?".
    pub fn label(self) -> &'static str {
        match self {
            Registration::Required => "Yes",
            Registration::NotNeeded => "No",
            Registration::Optional => "Optional",
        }
    }

    /// What the event page says of the answer.
    pub fn status(self) -> &'static str {
        match self {
            Registration::Required => "Registration required",
            Registration::NotNeeded => "No registration needed",
            Registration::Optional => "Registration optional",
        }
    }

    /// Whether an event answering `answer` is asked where people register:
    /// when they must or may.
    pub fn asks_link(answer: Option<Registration>) -> bool {
        matches!(
            answer,
            Some(Registration::Required | Registration::Optional)
        )
    }

    /// `answer` as its column stores it: empty for none.
    pub fn stored(answer: Option<Registration>) -> &'static str {
        answer.map_or("", Registration::as_str)
    }
}

/// How people sign up for an event.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct EventRegistration {
    /// `None` for an event that was never asked.
    pub registration: Option<Registration>,
    /// Where people register or get tickets. Asked only of an event people
    /// register for, but kept by any that has one.
    pub ticket_url: String,
    /// When registration opens, as it was saved; neither asked nor shown.
    pub ticketing_begins: Option<TimeString>,
}

impl EventRegistration {
    /// Whether the event page has anything to say of it.
    pub fn is_shown(&self) -> bool {
        self.registration.is_some() || !self.ticket_url.trim().is_empty()
    }

    /// The registration of the event `event_id`, as it is saved.
    pub async fn read(event_id: Ulid) -> Result<Self, Error> {
        let id = event_id.to_string();
        let row = sqlx::query!(
            "SELECT registration, ticket_url, ticketing_begins FROM events WHERE event_id = ?",
            id
        )
        .fetch_one(db())
        .await?;
        Ok(EventRegistration {
            registration: Registration::parse(&row.registration),
            ticket_url: row.ticket_url,
            ticketing_begins: row
                .ticketing_begins
                .map(TimeString::try_from)
                .transpose()
                .map_err(|e| anyhow::anyhow!("Invalid ticketing_begins TimeString: {e}"))?,
        })
    }

    /// Save this as the registration of the event `event_id`.
    pub async fn save(&self, event_id: Ulid) -> Result<(), Error> {
        let id = event_id.to_string();
        let registration = Registration::stored(self.registration);
        let ticketing_begins = self.ticketing_begins.as_deref();
        sqlx::query!(
            "UPDATE events SET registration = ?, ticket_url = ?, ticketing_begins = ? WHERE event_id = ?",
            registration,
            self.ticket_url,
            ticketing_begins,
            id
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
    fn answers_read_as_they_are_stored() {
        for answer in Registration::ALL {
            check!(Registration::parse(Registration::stored(Some(answer))) == Some(answer));
        }
        check!(Registration::parse("") == None);
    }
}
