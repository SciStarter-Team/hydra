use anyhow::Error;
use async_nats::service::Request;
use common::{
    message::{
        email::{BounceEvent, ComplaintEvent, OpenEvent, UnsubscribeEvent},
        user::BouncedEmail,
    },
    service::{request, send},
    shared::db,
    timestring::TimeString,
};

use crate::withholding::{self, Addressee, Suppression};

/// Handle bounce event
/// Adds email to do_not_send, tells the user service the address is no longer
/// a confirmed one, and updates sending metrics
#[tracing::instrument(skip_all)]
pub async fn handle_bounce(req: &Request) -> Result<(), Error> {
    let mut event: BounceEvent = flexbuffers::from_slice(&req.message.payload)?;
    let suppressed_at = TimeString::now();

    // Look up sending_id from ses_message_id if not already provided
    if event.sending_id.is_none() && event.ses_message_id.is_some() {
        let ses_msg_id = event.ses_message_id.as_ref().unwrap();
        if let Some(row) = sqlx::query!(
            r#"SELECT sending_id FROM send_history WHERE ses_message_id = ? LIMIT 1"#,
            ses_msg_id
        )
        .fetch_optional(db())
        .await?
        {
            event.sending_id = row.sending_id.parse().ok();
        }
    }

    // Add to do_not_send list
    withholding::suppress(
        db(),
        &event.email_address,
        Suppression::Bounce,
        &suppressed_at,
    )
    .await?;

    // An address that bounces is not one its owner is reading, whatever was
    // confirmed in the past. Not fatal: the suppression above already stops
    // the mail, and this only keeps the account's standing honest.
    if let Err(e) = send(
        "user.emails.bounced",
        BouncedEmail {
            email: event.email_address.clone(),
        },
    )
    .await
    {
        tracing::error!(email = %event.email_address, "Failed to report bounce to user service: {e:?}");
    }

    // Update sending metrics if sending_id is provided
    if let Some(sending_id) = event.sending_id {
        let sending_id_str = sending_id.to_string();
        sqlx::query!(
            r#"UPDATE sendings SET messages_bounced = messages_bounced + 1 WHERE sending_id = ?"#,
            sending_id_str
        )
        .execute(db())
        .await?;
    }

    tracing::info!(
        email = %event.email_address,
        bounce_type = %event.bounce_type,
        "Bounce processed"
    );

    // Log the bounce event
    if let Some(sending_id) = event.sending_id {
        let _ = common::service::log_email_event(
            None,
            "bounce",
            sending_id,
            &event.email_address,
            event.user_id,
            Some(event.bounce_type),
        )
        .await;
    }

    Ok(())
}

/// Handle complaint event
/// Adds email to do_not_send and updates sending metrics
#[tracing::instrument(skip_all)]
pub async fn handle_complaint(req: &Request) -> Result<(), Error> {
    let mut event: ComplaintEvent = flexbuffers::from_slice(&req.message.payload)?;
    let suppressed_at = TimeString::now();

    // Look up sending_id from ses_message_id if not already provided
    if event.sending_id.is_none() && event.ses_message_id.is_some() {
        let ses_msg_id = event.ses_message_id.as_ref().unwrap();
        if let Some(row) = sqlx::query!(
            r#"SELECT sending_id FROM send_history WHERE ses_message_id = ? LIMIT 1"#,
            ses_msg_id
        )
        .fetch_optional(db())
        .await?
        {
            event.sending_id = row.sending_id.parse().ok();
        }
    }

    // Add to do_not_send list
    withholding::suppress(
        db(),
        &event.email_address,
        Suppression::Complaint,
        &suppressed_at,
    )
    .await?;

    // Update sending metrics if sending_id is provided
    if let Some(sending_id) = event.sending_id {
        let sending_id_str = sending_id.to_string();
        sqlx::query!(
            r#"UPDATE sendings SET complaints = complaints + 1 WHERE sending_id = ?"#,
            sending_id_str
        )
        .execute(db())
        .await?;
    }

    tracing::warn!(
        email = %event.email_address,
        complaint_type = ?event.complaint_type,
        "Complaint processed"
    );

    // Log the complaint event
    if let Some(sending_id) = event.sending_id {
        let _ = common::service::log_email_event(
            None,
            "complaint",
            sending_id,
            &event.email_address,
            event.user_id,
            event.complaint_type,
        )
        .await;
    }

    Ok(())
}

/// Unsubscribe whoever an unsubscribe link was for: a user opts out of email
/// altogether, as on orrery, and an address that the sending named directly
/// goes on `do_not_send`.
///
/// The sending the link came from counts an unsubscribe only when this was
/// what stopped its mail reaching them: they were being reached until now, and
/// this call made the change. Following a link twice, or the footer link and
/// then the one-click header, counts once. Nothing marks which message was
/// unsubscribed from; see the migration creating `email_deliveries` for why.
#[tracing::instrument(skip_all)]
pub async fn handle_unsubscribe(req: &Request) -> Result<(), Error> {
    let event: UnsubscribeEvent = flexbuffers::from_slice(&req.message.payload)?;
    let addressee = match event.user_id {
        Some(user_id) => Addressee::User(user_id),
        None => Addressee::Address(event.email_address.clone()),
    };

    // Not knowing whether they were being reached only costs the count, which
    // must never stand in the way of the unsubscribe.
    let before = withholding::delivery(&addressee)
        .await
        .inspect_err(|e| {
            tracing::warn!(addressee = ?addressee, error = %e, "Could not tell whether the unsubscriber was being reached");
        })
        .ok();
    let reached = before
        .as_ref()
        .is_some_and(|delivery| delivery.withheld.is_none());

    let stopped = match &addressee {
        Addressee::User(user_id) => request::<bool>("user.profile.stop_emails", *user_id).await?,
        Addressee::Address(address) => {
            withholding::suppress(db(), address, Suppression::Unsubscribe, &TimeString::now())
                .await?
        }
    };

    tracing::info!(
        addressee = ?addressee,
        sending_id = ?event.sending_id,
        stopped,
        "Unsubscribe processed"
    );

    let Some(sending_id) = event.sending_id else {
        return Ok(());
    };

    if reached && stopped {
        let sending_id = sending_id.to_string();

        if let Err(e) = sqlx::query!(
            r#"UPDATE sendings SET unsubscribes = unsubscribes + 1 WHERE sending_id = ?"#,
            sending_id
        )
        .execute(db())
        .await
        {
            tracing::error!(sending_id = %sending_id, error = %e, "Failed to count an unsubscribe");
        }
    }

    let _ = common::service::log_email_event(
        None,
        "unsubscribe",
        sending_id,
        before.map_or(event.email_address, |delivery| delivery.email_address),
        event.user_id,
        None::<String>,
    )
    .await;

    Ok(())
}

/// Handle open event (tracking pixel)
#[tracing::instrument(skip_all)]
pub async fn handle_open(req: &Request) -> Result<(), Error> {
    let event: OpenEvent = flexbuffers::from_slice(&req.message.payload)?;

    crate::opens::note_open(db(), &event.token, &event.user_agent).await?;

    tracing::debug!(token = %event.token, "Open tracked");

    Ok(())
}
