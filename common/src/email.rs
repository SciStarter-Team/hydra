//! Email addresses as a shared concern.

use ulid::Ulid;

use crate::{
    message::{
        email::EmailRecipient,
        user::{UserEmailInfo, UserEmailInfoRequest},
    },
    service::request,
};

/// Whether `address` is plausibly a deliverable email address.
///
/// This is a structural check, not RFC 5322: it rejects the shapes that are
/// certainly wrong -- empty, no `@`, an empty local or domain part, a domain
/// with no dot, whitespace -- and accepts everything else. Whether an address
/// actually receives mail can only be settled by sending to it.
///
/// Every service that stores an address validates with this, so that a client
/// which skips its own checks cannot write something unusable. An empty address
/// in particular is worse than useless: it cannot be named in a URL, so the
/// record it creates cannot be addressed afterwards.
pub fn valid(address: &str) -> bool {
    let address = address.trim();

    if address.contains(char::is_whitespace) || address.matches('@').count() != 1 {
        return false;
    }

    let mut parts = address.splitn(2, '@');
    match (parts.next(), parts.next()) {
        (Some(local), Some(domain)) => {
            !local.is_empty()
                && !domain.is_empty()
                && domain.contains('.')
                && !domain.starts_with('.')
                && !domain.ends_with('.')
        }
        _ => false,
    }
}

/// The email addresses someone wrote in a contact field, in order.
///
/// The fields are free text, and some hold several addresses, separated by
/// commas or semicolons, or something that isn't one ("N/A"). A piece that
/// isn't an address as it stands is left out rather than guessed at. Mirrors
/// orrery's `addresses_in`.
pub fn addresses_in(text: &str) -> Vec<String> {
    text.split([',', ';'])
        .map(str::trim)
        .filter(|piece| valid(piece))
        .map(str::to_string)
        .collect()
}

/// The addresses of the general inbox. Its accounts stand in as the creator
/// of every page nobody else holds, so project notices meant for a page's
/// creator often name one. Mail to the .com address is forwarded to the .org.
const INFO_ADDRESSES: [&str; 2] = ["info@scistarter.org", "info@scistarter.com"];

/// Where staff read mail about projects.
pub const PROJECTS_ADDRESS: &str = "projects@scistarter.org";

fn is_info_inbox(address: &str) -> bool {
    let address = address.trim();

    INFO_ADDRESSES
        .iter()
        .any(|info| address.eq_ignore_ascii_case(info))
}

/// Where a project notice addressed to `address` is delivered: the projects
/// inbox in place of the general one, and anywhere else as addressed.
/// Mirrors orrery's `project_notice_address`.
pub fn project_notice_address(address: &str) -> &str {
    if is_info_inbox(address) {
        PROJECTS_ADDRESS
    } else {
        address
    }
}

/// How a project notice reaches the account `user_id`: as the account, or at
/// the projects inbox when the account is the general inbox's. The emailer
/// checks that an account is verified and accepting mail; the projects inbox
/// is a staff mailbox and is written to directly.
///
/// When the account cannot be looked up, it is reached as an account, as it
/// would be for any other notice, rather than the notice being lost.
pub async fn project_notice_account(user_id: Ulid) -> EmailRecipient {
    match request::<UserEmailInfo>("user.info.email_info", UserEmailInfoRequest { user_id }).await {
        Ok(info) if is_info_inbox(&info.primary_email) => {
            EmailRecipient::Email(PROJECTS_ADDRESS.to_string())
        }
        Ok(_) => EmailRecipient::UserId(user_id),
        Err(err) => {
            tracing::warn!(
                %user_id,
                error = %err,
                "Could not look up the account a project notice is for; reaching it as an account"
            );
            EmailRecipient::UserId(user_id)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_address_in_a_contact_field_is_found() {
        assert_eq!(addresses_in(" one@example.org "), ["one@example.org"]);
        assert_eq!(
            addresses_in("one@example.org; two@example.org,three@example.org;"),
            ["one@example.org", "two@example.org", "three@example.org"]
        );
    }

    #[test]
    fn what_is_not_an_address_is_left_out() {
        for text in ["", "N/A", "jana newman@example.org", ";,"] {
            assert_eq!(addresses_in(text), Vec::<String>::new(), "text: {text:?}");
        }
        assert_eq!(addresses_in("N/A, two@example.org"), ["two@example.org"]);
    }

    #[test]
    fn a_project_notice_for_the_general_inbox_goes_to_the_projects_inbox() {
        for address in [
            "info@scistarter.org",
            "Info@SciStarter.org",
            " info@scistarter.org ",
            "info@scistarter.com",
            "Info@SciStarter.com",
        ] {
            assert_eq!(
                project_notice_address(address),
                PROJECTS_ADDRESS,
                "address: {address:?}"
            );
        }

        for address in ["ada@example.invalid", PROJECTS_ADDRESS] {
            assert_eq!(project_notice_address(address), address);
        }
    }

    #[test]
    fn ordinary_addresses_are_accepted() {
        assert!(valid("someone@example.com"));
        assert!(valid("first.last+tag@sub.example.co.uk"));
        assert!(valid("  padded@example.com  "));
    }

    /// The case that prompted this: an empty address was stored, and the record
    /// could not then be named in a URL to delete it.
    #[test]
    fn an_empty_address_is_rejected() {
        assert!(!valid(""));
        assert!(!valid("   "));
    }

    #[test]
    fn structurally_broken_addresses_are_rejected() {
        assert!(!valid("no-at-sign"));
        assert!(!valid("@example.com"));
        assert!(!valid("someone@"));
        assert!(!valid("someone@nodot"));
        assert!(!valid("someone@.example.com"));
        assert!(!valid("someone@example.com."));
        assert!(!valid("two@at@example.com"));
        assert!(!valid("has space@example.com"));
    }
}
