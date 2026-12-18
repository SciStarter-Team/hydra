//! Whether a message reaches the person it is addressed to.
//!
//! The queue asks before sending each message. An unsubscribe asks before
//! taking effect, so that a sending counts an unsubscribe only when it was
//! what stopped that sending's mail reaching someone. Both ask here, so that
//! the two cannot come to disagree about who was being reached.

use anyhow::Error;
use common::{
    message::user::{UserEmailInfo, UserEmailInfoRequest},
    service::request,
    shared::db,
    timestring::TimeString,
};
use sqlx::SqlitePool;
use ulid::Ulid;

/// Who a message is addressed to, as its queue row names them and as its
/// unsubscribe link does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Addressee {
    /// A user, whose address and wishes are looked up at the time.
    User(Ulid),

    /// An address that the sending named directly.
    Address(String),
}

impl Addressee {
    /// From a queue row's `target_type` and `target_value`.
    pub fn of_target(target_type: &str, target_value: &str) -> Result<Self, Error> {
        match target_type {
            "user_id" => Ok(Addressee::User(target_value.parse()?)),
            "email" => Ok(Addressee::Address(target_value.to_string())),
            other => anyhow::bail!("Invalid target_type: {other}"),
        }
    }
}

/// Why a message is not sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Withheld {
    /// The user has not confirmed their address.
    Unverified,

    /// The user has asked not to be sent email.
    OptedOut,

    /// The user is an agent account, which belongs to no person.
    Agent,

    /// The address can never be delivered to.
    Invalid,

    /// The address is on `do_not_send` because its owner unsubscribed.
    Unsubscribed,

    /// The address is on `do_not_send` because it bounced.
    Bounced,

    /// The address is on `do_not_send` because its owner complained.
    Complained,
}

impl Withheld {
    /// As `send_history.skip_reason` records it.
    pub fn skip_reason(self) -> &'static str {
        match self {
            Withheld::Unverified => "unverified",
            Withheld::OptedOut => "opted_out",
            Withheld::Agent => "agent",
            Withheld::Invalid => "invalid",
            Withheld::Unsubscribed => Suppression::Unsubscribe.as_str(),
            Withheld::Bounced => Suppression::Bounce.as_str(),
            Withheld::Complained => Suppression::Complaint.as_str(),
        }
    }
}

/// Why an address is on `do_not_send`, as its `reason` column says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Suppression {
    Unsubscribe,
    Bounce,
    Complaint,
}

impl Suppression {
    pub fn as_str(self) -> &'static str {
        match self {
            Suppression::Unsubscribe => "unsubscribe",
            Suppression::Bounce => "bounce",
            Suppression::Complaint => "complaint",
        }
    }

    /// A reason this does not know is taken as an unsubscribe, the mildest
    /// of the three.
    fn of_reason(reason: &str) -> Self {
        match reason {
            "bounce" => Suppression::Bounce,
            "complaint" => Suppression::Complaint,
            _ => Suppression::Unsubscribe,
        }
    }

    fn withheld(self) -> Withheld {
        match self {
            Suppression::Unsubscribe => Withheld::Unsubscribed,
            Suppression::Bounce => Withheld::Bounced,
            Suppression::Complaint => Withheld::Complained,
        }
    }
}

/// Where a message to an addressee would go, and whether it is withheld.
#[derive(Debug)]
pub struct Delivery {
    pub email_address: String,
    pub user_id: Option<Ulid>,
    pub withheld: Option<Withheld>,
}

/// Where a message to `addressee` would go now, and whether it is withheld.
/// A user's own wishes are checked before their address, so that a user who
/// opted out is reported as having done so whatever their address's state.
pub async fn delivery(addressee: &Addressee) -> Result<Delivery, Error> {
    let (email_address, user_id) = match addressee {
        Addressee::Address(address) => (address.clone(), None),
        Addressee::User(user_id) => {
            let user = request::<UserEmailInfo>(
                "user.info.email_info",
                UserEmailInfoRequest { user_id: *user_id },
            )
            .await
            .inspect_err(|e| {
                tracing::error!(
                    user_id = %user_id,
                    endpoint = "user.info.email_info",
                    error = %e,
                    "Failed to call user-service endpoint"
                );
            })?;

            let withheld = if user.is_agent {
                Some(Withheld::Agent)
            } else if !user.verified {
                Some(Withheld::Unverified)
            } else if !user.accept_emails {
                Some(Withheld::OptedOut)
            } else {
                None
            };

            if withheld.is_some() {
                return Ok(Delivery {
                    email_address: user.primary_email,
                    user_id: Some(*user_id),
                    withheld,
                });
            }

            (user.primary_email, Some(*user_id))
        }
    };

    let withheld = address_withheld(db(), &email_address).await?;

    Ok(Delivery {
        email_address,
        user_id,
        withheld,
    })
}

/// Whether mail to an address is withheld whoever it is for.
async fn address_withheld(pool: &SqlitePool, address: &str) -> Result<Option<Withheld>, Error> {
    if !is_valid_email_format(address) {
        return Ok(Some(Withheld::Invalid));
    }

    let reason = sqlx::query_scalar!(
        r#"SELECT reason FROM do_not_send WHERE email_address = ?"#,
        address
    )
    .fetch_optional(pool)
    .await?;

    Ok(reason.map(|reason| Suppression::of_reason(&reason).withheld()))
}

/// Put an address on `do_not_send`. Answers whether this call was what put it
/// there: an address already on it keeps the reason and time it has.
pub async fn suppress(
    pool: &SqlitePool,
    address: &str,
    suppression: Suppression,
    at: &TimeString,
) -> Result<bool, Error> {
    let reason = suppression.as_str();

    let added = sqlx::query!(
        r#"INSERT OR IGNORE INTO do_not_send (email_address, reason, suppressed_at)
           VALUES (?, ?, ?)"#,
        address,
        reason,
        at
    )
    .execute(pool)
    .await?
    .rows_affected();

    Ok(added == 1)
}

/// Reject addresses whose domain has no TLD component (e.g. `user@clever`,
/// `user@broward`). Flanker-style parsers accept single-label hostnames as
/// technically valid, but they can never be delivered.
fn is_valid_email_format(email: &str) -> bool {
    match email.split_once('@') {
        Some((local, domain)) => !local.is_empty() && domain.contains('.'),
        None => false,
    }
}

#[cfg(test)]
mod tests {
    use assert2::check;

    use super::*;

    async fn pool() -> SqlitePool {
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .expect("pool");

        sqlx::migrate!("./migrations")
            .run(&pool)
            .await
            .expect("migrations");

        pool
    }

    #[test]
    fn a_queue_row_names_its_addressee() {
        let user_id = Ulid::new();

        check!(
            Addressee::of_target("user_id", &user_id.to_string()).unwrap()
                == Addressee::User(user_id)
        );
        check!(
            Addressee::of_target("email", "someone@example.invalid").unwrap()
                == Addressee::Address("someone@example.invalid".to_string())
        );
        check!(Addressee::of_target("user_id", "not a ulid").is_err());
        check!(Addressee::of_target("fax", "555-0100").is_err());
    }

    #[test]
    fn an_address_without_a_top_level_domain_is_invalid() {
        check!(is_valid_email_format("someone@example.invalid"));
        check!(!is_valid_email_format("someone@clever"));
        check!(!is_valid_email_format("@example.invalid"));
        check!(!is_valid_email_format("someone"));
    }

    #[tokio::test]
    async fn an_address_is_withheld_for_why_it_was_suppressed() {
        let pool = pool().await;
        let now = TimeString::now();

        check!(address_withheld(&pool, "a@example.invalid").await.unwrap() == None);
        check!(address_withheld(&pool, "a@clever").await.unwrap() == Some(Withheld::Invalid));

        for (address, suppression, withheld) in [
            (
                "a@example.invalid",
                Suppression::Unsubscribe,
                Withheld::Unsubscribed,
            ),
            ("b@example.invalid", Suppression::Bounce, Withheld::Bounced),
            (
                "c@example.invalid",
                Suppression::Complaint,
                Withheld::Complained,
            ),
        ] {
            suppress(&pool, address, suppression, &now).await.unwrap();
            check!(address_withheld(&pool, address).await.unwrap() == Some(withheld));
        }
    }

    #[tokio::test]
    async fn suppressing_says_whether_it_was_what_suppressed() {
        let pool = pool().await;
        let now = TimeString::now();

        check!(
            suppress(&pool, "a@example.invalid", Suppression::Bounce, &now)
                .await
                .unwrap()
        );
        check!(
            !suppress(&pool, "a@example.invalid", Suppression::Unsubscribe, &now)
                .await
                .unwrap()
        );

        // The first reason stands.
        check!(
            address_withheld(&pool, "a@example.invalid").await.unwrap() == Some(Withheld::Bounced)
        );
    }

    #[test]
    fn skip_reasons_match_the_suppression_reasons() {
        check!(Withheld::Unsubscribed.skip_reason() == "unsubscribe");
        check!(Withheld::Bounced.skip_reason() == "bounce");
        check!(Withheld::Complained.skip_reason() == "complaint");
    }
}
