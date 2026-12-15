use ulid::Ulid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, sqlx::Type, serde::Serialize, serde::Deserialize)]
pub enum ContactRole {
    Manager,
    ContactPerson,
    Technical,
    Notification,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Contact {
    pub contact_id: Ulid,
    pub role: ContactRole,
    pub name: Option<String>,
    pub affiliation: Option<String>,
    /// Empty when the contact is reached only through `url`.
    pub email: String,
    pub phone: Option<String>,
    pub address: Option<String>,

    /// A contact form or page through which staff can reach the contact,
    /// beside or instead of `email`. Absent from peers that predate it.
    #[serde(default)]
    pub url: Option<String>,
}

impl Contact {
    fn new(role: ContactRole) -> Contact {
        Contact {
            contact_id: Ulid::new(),
            role,
            name: None,
            affiliation: None,
            email: String::new(),
            phone: None,
            address: None,
            url: None,
        }
    }
}

/// Why a contact's email and contact form link, given as entered, can't be
/// saved: staff need at least one of them, and each that is given has to be
/// usable. Orrery's event forms refuse the same.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unreachable {
    /// Neither was given.
    Neither,
    /// The email isn't plausibly anyone's address; see [`plausible_email`].
    Email,
    /// The link isn't a whole http(s) address.
    Url,
}

impl Unreachable {
    /// Refuse an `email` and `url` (both already trimmed) that leave staff
    /// no way to reach the contact.
    pub fn check(email: &str, url: &str) -> Result<(), Unreachable> {
        if email.is_empty() && url.is_empty() {
            Err(Unreachable::Neither)
        } else if !email.is_empty() && !plausible_email(email) {
            Err(Unreachable::Email)
        } else if !url.is_empty() && !crate::web_address::is_web_address(url) {
            Err(Unreachable::Url)
        } else {
            Ok(())
        }
    }

    pub fn message(self) -> &'static str {
        match self {
            Unreachable::Neither => "Add the contact person's email, or a link to a contact form.",
            Unreachable::Email => "Enter a whole email address, such as name@example.org.",
            Unreachable::Url => {
                "Enter the contact form\u{2019}s whole address, such as https://example.org/contact."
            }
        }
    }
}

/// Whether `email` could be someone's address: one `@`, something before it,
/// and after it a domain of two or more dot-separated labels, with no
/// whitespace anywhere. A browser's `type="email"` field lets `test@test`
/// through, and orrery's admin then refuses the record; orrery's add forms
/// refuse what this does.
pub fn plausible_email(email: &str) -> bool {
    if email.chars().any(char::is_whitespace) {
        return false;
    }
    let Some((local, domain)) = email.split_once('@') else {
        return false;
    };
    !local.is_empty()
        && !domain.contains('@')
        && domain.split('.').count() >= 2
        && domain.split('.').all(|label| !label.is_empty())
}

// orrery describes a project's contacts with flat fields ([`FlatContacts`]):
// the contact person (`contact_*`), `contact_is_manager`, the manager the
// form asks for when the contact person isn't the manager
// (`additional_contact_*`), an older manager the form no longer shows
// (`manager_*`), and the technical and notification addresses. Here they are
// a list. The first ContactPerson is orrery's contact person, and the
// Manager is the project manager: a copy of the contact person under
// `contact_is_manager`. The functions below edit the list as orrery's
// importers and API edit the flat fields.

/// Whether the project's manager is its contact person (orrery's
/// `contact_is_manager`).
pub fn manager_is_contact_person(contacts: &[Contact]) -> bool {
    let Some(contact) = contacts
        .iter()
        .find(|c| c.role == ContactRole::ContactPerson)
        .filter(|c| !c.email.is_empty())
    else {
        return false;
    };

    contacts
        .iter()
        .any(|c| c.role == ContactRole::Manager && c.email == contact.email)
}

/// Edit the project's contact person, adding one if there is none. A manager
/// who is the contact person is edited alike, so stays the contact person.
pub fn edit_contact_person(contacts: &mut Box<[Contact]>, edit: impl Fn(&mut Contact)) {
    let mut held = contacts.to_vec();
    let shared = manager_is_contact_person(&held);

    match held
        .iter()
        .position(|c| c.role == ContactRole::ContactPerson)
    {
        Some(at) => edit(&mut held[at]),
        None => {
            let mut contact = Contact::new(ContactRole::ContactPerson);
            edit(&mut contact);
            held.insert(0, contact);
        }
    }

    if shared {
        let contact = held
            .iter()
            .find(|c| c.role == ContactRole::ContactPerson)
            .cloned();
        if let (Some(contact), Some(manager)) = (
            contact,
            held.iter_mut().find(|c| c.role == ContactRole::Manager),
        ) {
            *manager = Contact {
                contact_id: manager.contact_id,
                role: ContactRole::Manager,
                ..contact
            };
        }
    }

    *contacts = held.into_boxed_slice();
}

/// Edit the project's own manager, adding one if there is none. A manager who
/// is the contact person is left alone, as orrery leaves `manager_*` unused
/// while `contact_is_manager` holds.
pub fn edit_manager(contacts: &mut Box<[Contact]>, edit: impl Fn(&mut Contact)) {
    if manager_is_contact_person(contacts) {
        return;
    }

    let mut held = contacts.to_vec();

    match held.iter_mut().find(|c| c.role == ContactRole::Manager) {
        Some(manager) => edit(manager),
        None => {
            let mut manager = Contact::new(ContactRole::Manager);
            edit(&mut manager);
            held.push(manager);
        }
    }

    *contacts = held.into_boxed_slice();
}

/// Leave the project with no manager of its own. A manager who is the contact
/// person stays, as for [`edit_manager`].
pub fn remove_manager(contacts: &mut Box<[Contact]>) {
    if manager_is_contact_person(contacts) {
        return;
    }

    let held: Vec<Contact> = contacts
        .iter()
        .filter(|c| c.role != ContactRole::Manager)
        .cloned()
        .collect();

    *contacts = held.into_boxed_slice();
}

/// One of orrery's flat contacts: `contact_*`, `additional_contact_*` or
/// `manager_*`. Blank text is none.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FlatPerson {
    pub name: String,
    pub affiliation: String,
    pub email: String,
    pub phone: String,
    pub address: String,

    /// The contact form link hydra keeps beside the email, which orrery's
    /// flat fields don't have; kept through a round trip.
    pub url: Option<String>,
}

impl FlatPerson {
    fn of(contact: &Contact) -> Self {
        FlatPerson {
            name: contact.name.clone().unwrap_or_default(),
            affiliation: contact.affiliation.clone().unwrap_or_default(),
            email: contact.email.clone(),
            phone: contact.phone.clone().unwrap_or_default(),
            address: contact.address.clone().unwrap_or_default(),
            url: contact.url.clone(),
        }
    }

    fn is_empty(&self) -> bool {
        [
            &self.name,
            &self.affiliation,
            &self.email,
            &self.phone,
            &self.address,
        ]
        .iter()
        .all(|part| part.trim().is_empty())
            && self.url.as_deref().is_none_or(|url| url.trim().is_empty())
    }

    fn as_contact(&self, role: ContactRole, contact_id: Ulid) -> Contact {
        let some = |text: &str| Some(text.to_string()).filter(|text| !text.is_empty());
        Contact {
            contact_id,
            role,
            name: some(&self.name),
            affiliation: some(&self.affiliation),
            email: self.email.clone(),
            phone: some(&self.phone),
            address: some(&self.address),
            url: self.url.clone().filter(|url| !url.is_empty()),
        }
    }
}

/// A project's contacts as orrery's flat fields hold them. The one rule for
/// turning them into hydra's list is [`FlatContacts::to_contacts`], which
/// the sync and the API both use.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FlatContacts {
    /// `contact_*`.
    pub contact: FlatPerson,

    /// `contact_is_manager`: the contact person is the project manager.
    pub contact_is_manager: bool,

    /// `additional_contact_*`: the project manager, when the contact person
    /// isn't.
    pub additional: FlatPerson,

    /// `manager_*`: an older manager the form no longer shows (PPSR Core's
    /// `ProjectCoordinator`), the project manager only when there's no
    /// `additional`.
    pub manager: FlatPerson,

    /// `technical_contact_email`.
    pub technical_email: String,

    /// `notification_email`.
    pub notification_email: String,
}

impl FlatContacts {
    /// The flat fields `contacts` stands for. The project manager is read
    /// back as `additional`, unless it's the contact person; a project
    /// listing a second contact person and no manager of its own, as the
    /// sync once listed `additional_contact_*`, has that person read so.
    pub fn of(contacts: &[Contact]) -> Self {
        let mut people = contacts
            .iter()
            .filter(|c| c.role == ContactRole::ContactPerson);
        let contact = people.next();
        let second = people.next();
        let contact_is_manager = manager_is_contact_person(contacts);
        let manager = contacts.iter().find(|c| c.role == ContactRole::Manager);
        let additional = match (contact_is_manager, manager) {
            (true, _) => None,
            (false, Some(manager)) => Some(manager),
            (false, None) => second,
        };
        let email_of = |role| {
            contacts
                .iter()
                .find(|c| c.role == role)
                .map(|c| c.email.clone())
                .unwrap_or_default()
        };

        FlatContacts {
            contact: contact.map(FlatPerson::of).unwrap_or_default(),
            contact_is_manager,
            additional: additional.map(FlatPerson::of).unwrap_or_default(),
            manager: FlatPerson::default(),
            technical_email: email_of(ContactRole::Technical),
            notification_email: email_of(ContactRole::Notification),
        }
    }

    /// The list the flat fields stand for: the contact person; the project
    /// manager, who is the contact person under `contact_is_manager`, or
    /// else `additional`, or failing that `manager`; and the technical and
    /// notification addresses. Each keeps the id of the contact of its role
    /// in `previous`.
    pub fn to_contacts(&self, previous: &[Contact]) -> Box<[Contact]> {
        let id_of = |role| {
            previous
                .iter()
                .find(|c| c.role == role)
                .map_or_else(Ulid::new, |c| c.contact_id)
        };
        let mut contacts = Vec::with_capacity(4);

        if !self.contact.is_empty() {
            contacts.push(self.contact.as_contact(
                ContactRole::ContactPerson,
                id_of(ContactRole::ContactPerson),
            ));
        }

        let manager = if self.contact_is_manager {
            Some(&self.contact).filter(|contact| !contact.is_empty())
        } else if !self.additional.is_empty() {
            Some(&self.additional)
        } else {
            Some(&self.manager).filter(|manager| !manager.is_empty())
        };
        if let Some(manager) = manager {
            contacts.push(manager.as_contact(ContactRole::Manager, id_of(ContactRole::Manager)));
        }

        for (role, email) in [
            (ContactRole::Technical, &self.technical_email),
            (ContactRole::Notification, &self.notification_email),
        ] {
            if !email.trim().is_empty() {
                let only_email = FlatPerson {
                    email: email.clone(),
                    ..FlatPerson::default()
                };
                contacts.push(only_email.as_contact(role, id_of(role)));
            }
        }

        contacts.into_boxed_slice()
    }
}

/// The address of the project's contact person (orrery's `contact_email`),
/// read without loading the whole project. Empty when it has none. The rows
/// are stored in list order, so the first is the contact person.
pub async fn contact_person_email(project_id: Ulid) -> Result<String, anyhow::Error> {
    contact_email(common::shared::db(), project_id, ContactRole::ContactPerson).await
}

/// The address of the project's contact of the role `role`, the first if it
/// has several, as it was written. Empty when it has none.
pub async fn contact_email(
    pool: &sqlx::SqlitePool,
    project_id: Ulid,
    role: ContactRole,
) -> Result<String, anyhow::Error> {
    let project_id = project_id.to_string();

    let email = sqlx::query_scalar!(
        r#"SELECT email FROM project_contacts
           WHERE project_id = ? AND role = ?
           ORDER BY rowid LIMIT 1"#,
        project_id,
        role,
    )
    .fetch_optional(pool)
    .await?;

    Ok(email.unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;
    use assert2::check;

    #[test]
    fn staff_reach_a_contact_by_email_or_contact_form_link() {
        check!(Unreachable::check("", "") == Err(Unreachable::Neither));
        check!(Unreachable::check("name@example.org", "") == Ok(()));
        check!(Unreachable::check("", "https://example.org/contact") == Ok(()));
        check!(Unreachable::check("name@example.org", "https://example.org/contact") == Ok(()));
    }

    #[test]
    fn whatever_is_given_has_to_be_usable() {
        check!(
            Unreachable::check("test@test", "https://example.org/contact")
                == Err(Unreachable::Email)
        );
        check!(
            Unreachable::check("name@example.org", "example.org/contact") == Err(Unreachable::Url)
        );
        check!(Unreachable::check("", "mailto:name@example.org") == Err(Unreachable::Url));
    }

    fn contact(role: ContactRole, email: &str) -> Contact {
        Contact {
            email: email.to_string(),
            ..Contact::new(role)
        }
    }

    fn person(email: &str) -> FlatPerson {
        FlatPerson {
            name: email.split('@').next().unwrap().to_string(),
            email: email.to_string(),
            ..FlatPerson::default()
        }
    }

    fn roles(contacts: &[Contact]) -> Vec<(ContactRole, &str)> {
        contacts
            .iter()
            .map(|c| (c.role, c.email.as_str()))
            .collect()
    }

    #[test]
    fn the_additional_contact_is_the_manager_unless_the_contact_person_is() {
        let flat = FlatContacts {
            contact: person("contact@example.org"),
            additional: person("additional@example.org"),
            manager: person("coordinator@example.org"),
            notification_email: "notify@example.org".into(),
            ..FlatContacts::default()
        };
        check!(
            roles(&flat.to_contacts(&[]))
                == [
                    (ContactRole::ContactPerson, "contact@example.org"),
                    (ContactRole::Manager, "additional@example.org"),
                    (ContactRole::Notification, "notify@example.org"),
                ]
        );

        let shared = FlatContacts {
            contact_is_manager: true,
            ..flat.clone()
        };
        check!(
            roles(&shared.to_contacts(&[]))[..2]
                == [
                    (ContactRole::ContactPerson, "contact@example.org"),
                    (ContactRole::Manager, "contact@example.org"),
                ]
        );
    }

    #[test]
    fn the_older_manager_fills_in_only_for_a_missing_additional_contact() {
        let flat = FlatContacts {
            contact: person("contact@example.org"),
            manager: person("coordinator@example.org"),
            ..FlatContacts::default()
        };
        check!(
            roles(&flat.to_contacts(&[]))
                == [
                    (ContactRole::ContactPerson, "contact@example.org"),
                    (ContactRole::Manager, "coordinator@example.org"),
                ]
        );
    }

    #[test]
    fn flat_contacts_survive_a_round_trip_keeping_their_ids() {
        let flat = FlatContacts {
            contact: person("contact@example.org"),
            additional: person("additional@example.org"),
            technical_email: "tech@example.org".into(),
            ..FlatContacts::default()
        };
        let contacts = flat.to_contacts(&[]);
        check!(FlatContacts::of(&contacts) == flat);
        let again = FlatContacts::of(&contacts).to_contacts(&contacts);
        check!(again == contacts);
    }

    #[test]
    fn a_second_contact_person_from_the_old_sync_reads_as_the_manager() {
        let contacts = [
            contact(ContactRole::ContactPerson, "contact@example.org"),
            contact(ContactRole::ContactPerson, "additional@example.org"),
        ];
        let flat = FlatContacts::of(&contacts);
        check!(flat.additional.email == "additional@example.org");
        check!(!flat.contact_is_manager);
    }

    fn shared() -> Box<[Contact]> {
        Box::new([
            contact(ContactRole::ContactPerson, "contact@example.org"),
            contact(ContactRole::Manager, "contact@example.org"),
        ])
    }

    #[test]
    fn a_plausible_email_has_one_at_and_a_dotted_domain() {
        check!(plausible_email("name@example.org"));
        check!(plausible_email("first.last+tag@mail.example.co.uk"));
        check!(!plausible_email("test@test"));
        check!(!plausible_email("@example.org"));
        check!(!plausible_email("name@"));
        check!(!plausible_email("name@@example.org"));
        check!(!plausible_email("a@b@example.org"));
        check!(!plausible_email("name@example..org"));
        check!(!plausible_email("name@.example.org"));
        check!(!plausible_email("name@example.org."));
        check!(!plausible_email("na me@example.org"));
        check!(!plausible_email("name.example.org"));
    }

    #[test]
    fn a_manager_with_the_contacts_address_is_the_contact() {
        check!(manager_is_contact_person(&shared()));
        check!(!manager_is_contact_person(&[
            contact(ContactRole::ContactPerson, "contact@example.org"),
            contact(ContactRole::Manager, "manager@example.org"),
        ]));
        check!(!manager_is_contact_person(&[
            contact(ContactRole::ContactPerson, ""),
            contact(ContactRole::Manager, ""),
        ]));
    }

    #[test]
    fn editing_the_contact_edits_a_manager_who_is_the_contact() {
        let mut contacts = shared();

        edit_contact_person(&mut contacts, |c| c.email = "new@example.org".to_string());

        check!(contacts[0].email == "new@example.org");
        check!(contacts[1].email == "new@example.org");
        check!(contacts[1].role == ContactRole::Manager);
    }

    #[test]
    fn editing_the_contact_adds_one_when_there_is_none() {
        let mut contacts: Box<[Contact]> =
            Box::new([contact(ContactRole::Manager, "manager@example.org")]);

        edit_contact_person(&mut contacts, |c| c.name = Some("Ada".to_string()));

        check!(contacts.len() == 2);
        check!(contacts[0].role == ContactRole::ContactPerson);
        check!(contacts[1].email == "manager@example.org");
    }

    #[test]
    fn a_manager_is_edited_or_added() {
        let mut contacts: Box<[Contact]> =
            Box::new([contact(ContactRole::Manager, "old@example.org")]);
        edit_manager(&mut contacts, |m| m.email = "new@example.org".to_string());
        check!(contacts.len() == 1);
        check!(contacts[0].email == "new@example.org");

        let mut contacts: Box<[Contact]> =
            Box::new([contact(ContactRole::ContactPerson, "contact@example.org")]);
        edit_manager(&mut contacts, |m| m.email = "new@example.org".to_string());
        check!(contacts.len() == 2);
        check!(contacts[1].role == ContactRole::Manager);
    }

    #[test]
    fn a_manager_who_is_the_contact_is_left_alone() {
        let mut edited = shared();
        edit_manager(&mut edited, |m| m.email = "new@example.org".to_string());
        check!(edited[1].email == "contact@example.org");

        let mut removed = shared();
        remove_manager(&mut removed);
        check!(removed.len() == 2);
    }

    #[test]
    fn removing_the_manager_keeps_the_contact() {
        let mut contacts: Box<[Contact]> = Box::new([
            contact(ContactRole::ContactPerson, "contact@example.org"),
            contact(ContactRole::Manager, "manager@example.org"),
        ]);

        remove_manager(&mut contacts);

        check!(contacts.len() == 1);
        check!(contacts[0].role == ContactRole::ContactPerson);
    }
}
