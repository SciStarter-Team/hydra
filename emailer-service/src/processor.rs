use anyhow::Error;
use aws_sdk_sesv2::Client as SesClient;
use common::{
    message::user::{UserEmailInfo, UserEmailInfoRequest},
    service::request,
    shared::db,
    timestring::TimeString,
};
use std::time::Duration;
use ulid::Ulid;

use crate::{
    datasets::DATASET_REGISTRY,
    format::{add_footer_to_plain_text, html_to_markdown, wrap_html_layout},
    opens,
    ratelimit::{mark_sent, wait_until_can_send},
    sends::send_email_queued,
    ses::{SendFailure, from_email, send_email},
    template::{Merged, merge_template},
    triggers::resolve_trigger_recipients,
};

/// Why a send was skipped. Each variant corresponds to a per-reason counter
/// column on the `sendings` table; `messages_skipped` tracks the grand total.
#[derive(Debug, Clone, Copy)]
enum SkipReason {
    Unsubscribed,
    Bounced,
    Complained,
    Unverified,
    OptedOut,
    Invalid,
    Failed,
    NotPrimary,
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

/// How long the queue waits after SES defers a message, before it sends
/// anything again.
const HOLD_OFF: Duration = Duration::from_secs(15 * 60);

/// How long a message SES keeps deferring stays in the queue before it is
/// given up.
const GIVE_UP_AFTER: jiff::SignedDuration = jiff::SignedDuration::from_hours(7 * 24);

/// What taking the next message from the queue came to.
#[derive(Debug, PartialEq)]
enum QueueStep {
    /// There was none.
    Empty,

    /// It was sent, skipped or given up, and is out of the queue.
    Handled,

    /// SES will take it later, so it stays in the queue, and nothing more is
    /// sent until `HOLD_OFF` has passed.
    Deferred,
}

/// Background task to process the email queue
pub async fn run_queue_processor(ses_client: SesClient) {
    loop {
        match process_next_email(&ses_client).await {
            Ok(QueueStep::Handled) => {}
            Ok(QueueStep::Empty) => {
                // No emails in queue, wait before checking again
                tokio::time::sleep(Duration::from_secs(5)).await;
            }
            Ok(QueueStep::Deferred) => {
                tracing::warn!(
                    hold_off_secs = HOLD_OFF.as_secs(),
                    "SES deferred a message, holding off sending"
                );
                tokio::time::sleep(HOLD_OFF).await;
            }
            Err(e) => {
                tracing::error!("Error processing email: {:?}", e);
                tokio::time::sleep(Duration::from_secs(10)).await;
            }
        }
    }
}

/// Background task to process scheduled sends
pub async fn run_scheduled_processor() {
    loop {
        match process_scheduled_sends().await {
            Ok(processed) => {
                if !processed {
                    // No scheduled sends due, wait before checking again
                    tokio::time::sleep(Duration::from_secs(30)).await;
                } else {
                    // Process next one immediately
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
            }
            Err(e) => {
                tracing::error!("Error processing scheduled sends: {:?}", e);
                tokio::time::sleep(Duration::from_secs(60)).await;
            }
        }
    }
}

/// Process the next email in the queue
async fn process_next_email(ses_client: &SesClient) -> Result<QueueStep, Error> {
    // Fetch next pending email from queue: a message addressed to one person
    // ahead of a mailing to a set, and the oldest first among equals (a
    // queue_id is a ULID, so it sorts by when the message was queued).
    let queue_item = sqlx::query!(
        r#"SELECT queue_id, sending_id, target_type, target_value, data_sets, template_html, subject, additional_data, reply_to, retry_count, no_unsubscribe, queued_at
           FROM send_queue
           WHERE status = 'pending'
           ORDER BY priority DESC, queue_id
           LIMIT 1"#
    )
    .fetch_optional(db())
    .await?;

    let Some(item) = queue_item else {
        return Ok(QueueStep::Empty);
    };

    let queue_id = item.queue_id.as_deref().unwrap_or("unknown");
    let retry_count = item.retry_count;

    tracing::info!(
        queue_id = %queue_id,
        sending_id = %item.sending_id,
        target_type = %item.target_type,
        target_value = %item.target_value,
        retry_count = retry_count,
        "Processing email from queue"
    );

    // Mark as processing
    sqlx::query!(
        r#"UPDATE send_queue SET status = 'processing' WHERE queue_id = ?"#,
        queue_id
    )
    .execute(db())
    .await?;

    // Process the email, handling errors with retry logic
    let result = async {
        // Resolve email address. For user_id targets, enforce the user's
        // verified and accept_emails flags before doing anything else.
        let (email_address, user_id_opt) = match item.target_type.as_str() {
            "email" => {
                tracing::debug!(email = %item.target_value, "Target is email address");
                (item.target_value.clone(), None)
            }
            "user_id" => {
                let user_id = item.target_value.parse::<Ulid>()?;
                tracing::debug!(user_id = %user_id, "Fetching user email info from user-service");
                tracing::debug!("Calling NATS endpoint: user.info.email_info");
                let user_info = request::<UserEmailInfo>(
                    "user.info.email_info",
                    UserEmailInfoRequest { user_id },
                )
                .await
                .map_err(|e| {
                    tracing::error!(
                        user_id = %user_id,
                        endpoint = "user.info.email_info",
                        error = %e,
                        "Failed to call user-service endpoint"
                    );
                    e
                })?;

                let queue_id = item
                    .queue_id
                    .as_deref()
                    .ok_or_else(|| anyhow::anyhow!("queue_id is NULL"))?;

                if !user_info.verified {
                    tracing::info!(
                        user_id = %user_id,
                        email = %user_info.primary_email,
                        sending_id = %item.sending_id,
                        "User is not verified, skipping"
                    );
                    record_skip(
                        queue_id,
                        &item.sending_id,
                        &user_info.primary_email,
                        "unverified",
                    )
                    .await?;
                    delete_from_queue(queue_id).await?;
                    update_sending_skipped(&item.sending_id, SkipReason::Unverified).await?;
                    return Ok(QueueStep::Handled);
                }

                if !user_info.accept_emails {
                    tracing::info!(
                        user_id = %user_id,
                        email = %user_info.primary_email,
                        sending_id = %item.sending_id,
                        "User has opted out of emails, skipping"
                    );
                    record_skip(
                        queue_id,
                        &item.sending_id,
                        &user_info.primary_email,
                        "opted_out",
                    )
                    .await?;
                    delete_from_queue(queue_id).await?;
                    update_sending_skipped(&item.sending_id, SkipReason::OptedOut).await?;
                    return Ok(QueueStep::Handled);
                }

                tracing::debug!(
                    user_id = %user_id,
                    email = %user_info.primary_email,
                    "Resolved user to email address"
                );
                (user_info.primary_email, Some(user_id))
            }
            _ => anyhow::bail!("Invalid target_type: {}", item.target_type),
        };

        // Reject syntactically-valid-but-undeliverable addresses (no TLD, etc.)
        // before bothering SES with them.
        if !is_valid_email_format(&email_address) {
            tracing::warn!(
                email = %email_address,
                sending_id = %item.sending_id,
                "Email address has no deliverable domain, skipping"
            );
            let queue_id = item
                .queue_id
                .as_deref()
                .ok_or_else(|| anyhow::anyhow!("queue_id is NULL"))?;
            record_skip(queue_id, &item.sending_id, &email_address, "invalid").await?;
            delete_from_queue(queue_id).await?;
            update_sending_skipped(&item.sending_id, SkipReason::Invalid).await?;
            return Ok(QueueStep::Handled);
        }

        // Check do_not_send table and break out the skip by suppression reason.
        let blocked = sqlx::query!(
            r#"SELECT reason FROM do_not_send WHERE email_address = ?"#,
            email_address
        )
        .fetch_optional(db())
        .await?;

        if let Some(row) = blocked {
            let skip_reason = match row.reason.as_str() {
                "unsubscribe" => SkipReason::Unsubscribed,
                "bounce" => SkipReason::Bounced,
                "complaint" => SkipReason::Complained,
                _ => SkipReason::Unsubscribed,
            };
            tracing::warn!(
                email = %email_address,
                sending_id = %item.sending_id,
                reason = %row.reason,
                "Email address is on do-not-send list, skipping"
            );
            let queue_id = item
                .queue_id
                .as_deref()
                .ok_or_else(|| anyhow::anyhow!("queue_id is NULL"))?;
            record_skip(queue_id, &item.sending_id, &email_address, &row.reason).await?;
            delete_from_queue(queue_id).await?;
            update_sending_skipped(&item.sending_id, skip_reason).await?;
            return Ok(QueueStep::Handled);
        }

        // Load data sets and collect merge fields
        let data_set_names: Vec<String> = serde_json::from_str(&item.data_sets)?;
        let mut all_field_names = Vec::new();
        let mut all_field_values = Vec::new();

        tracing::debug!(
            datasets = ?data_set_names,
            has_user_id = user_id_opt.is_some(),
            "Loading datasets for merge fields"
        );

        if let Some(uid) = user_id_opt {
            for dataset_name in &data_set_names {
                if let Some(dataset) = DATASET_REGISTRY.get(dataset_name) {
                    let (field_names, field_values) = dataset.get_values(uid).await?;
                    tracing::debug!(
                        dataset = %dataset_name,
                        field_count = field_names.len(),
                        "Loaded dataset values"
                    );
                    all_field_names.extend(field_names);
                    all_field_values.extend(field_values);
                } else {
                    tracing::warn!("Unknown dataset: {}", dataset_name);
                }
            }
        }

        // Add additional custom merge fields.
        //
        // Upper-cased on the way in, because that is the one spelling a merge
        // field has in a template: the datasets above supply upper-case names,
        // and the orrery import rewrites `{project_name}` to `{{PROJECT_NAME}}`.
        // Every caller passing per-send values spells them lower-case, so
        // matching them up here is what makes those values arrive at all --
        // done once, rather than trusted to every present and future call site.
        let additional_data: Vec<(String, String)> = serde_json::from_str(&item.additional_data)?;
        let (add_names, add_values): (Vec<String>, Vec<String>) = additional_data
            .into_iter()
            .map(|(name, value)| (name.to_uppercase(), value))
            .unzip();
        all_field_names.extend(add_names);
        all_field_values.extend(add_values);

        // Add unsubscribe URL field
        // Use user_id if available, otherwise use email address for non-user recipients
        let unsubscribe_param = user_id_opt
            .map(|id| id.to_string())
            .unwrap_or_else(|| email_address.clone());
        let unsubscribe_path = format!(
            "/messaging/emailer/unsubscribe?a={}&b={}",
            item.sending_id, unsubscribe_param
        );

        // Nothing about the recipient goes into this URL or the record of it.
        let measure = sqlx::query!(
            r#"SELECT open_label, opens_by_sending FROM sendings WHERE sending_id = ?"#,
            item.sending_id
        )
        .fetch_one(db())
        .await?;
        let open_token = measure.open_label.as_ref().map(|_| opens::new_token());
        let open_path = opens::open_path(open_token.as_deref());

        let unsubscribe_url = format!("https://{}{}", env!("DOMAIN"), unsubscribe_path);
        all_field_names.push("UNSUBSCRIBE_URL".to_string());
        all_field_values.push(unsubscribe_url.clone());

        // Merge template
        let merged_html = merge_template(
            &item.template_html,
            &all_field_names,
            &all_field_values,
            Merged::Html,
        )?;

        // Merge subject
        let merged_subject = merge_template(&item.subject, &all_field_names, &all_field_values, Merged::Text)?;

        // An email its recipient cannot opt out of offers no way to
        // unsubscribe: not in the footer, and not in the headers below.
        let offer_unsubscribe = !item.no_unsubscribe;

        // Wrap in layout
        let final_html = wrap_html_layout(
            &merged_html,
            offer_unsubscribe.then_some(unsubscribe_path.as_str()),
            &open_path,
        );

        // Convert to plain text
        let plain_text = html_to_markdown(&merged_html);
        let final_text = add_footer_to_plain_text(
            &plain_text,
            offer_unsubscribe.then_some(unsubscribe_url.as_str()),
        );

        // Everything up to here runs whether or not this build is the
        // primary, so that a send exercises the whole path; only handing the
        // message to SES is withheld, since orrery is sending its own copy.
        if !common::primary::PRIMARY {
            tracing::info!(
                email = %email_address,
                subject = %merged_subject,
                sending_id = %item.sending_id,
                "Not the primary server, so not sending"
            );
            let queue_id = item
                .queue_id
                .as_deref()
                .ok_or_else(|| anyhow::anyhow!("queue_id is NULL"))?;
            record_skip(queue_id, &item.sending_id, &email_address, "not_primary").await?;
            delete_from_queue(queue_id).await?;
            update_sending_skipped(&item.sending_id, SkipReason::NotPrimary).await?;
            return Ok(QueueStep::Handled);
        }

        // Wait for rate limit and quota
        wait_until_can_send().await;

        tracing::info!(
            email = %email_address,
            subject = %merged_subject,
            sending_id = %item.sending_id,
            "Sending email via SES"
        );

        // Decode the optional Reply-To addresses (JSON array; NULL when unset).
        let reply_to: Vec<String> = match &item.reply_to {
            Some(json) => serde_json::from_str(json).unwrap_or_default(),
            None => Vec::new(),
        };

        // Send via SES
        let sending_ulid = item.sending_id.parse::<Ulid>()?;
        let ses_message_id = match send_email(
            ses_client,
            from_email(),
            &email_address,
            &merged_subject,
            &final_html,
            &final_text,
            &reply_to,
            sending_ulid,
            user_id_opt,
            offer_unsubscribe,
        )
        .await
        {
            Ok(msg_id) => {
                tracing::info!(
                    email = %email_address,
                    ses_message_id = %msg_id,
                    sending_id = %item.sending_id,
                    "SES accepted email"
                );
                msg_id
            }
            Err(SendFailure::Failed(e)) => {
                tracing::error!(
                    email = %email_address,
                    sending_id = %item.sending_id,
                    error = %e,
                    "SES rejected email"
                );
                return Err(e);
            }
            Err(SendFailure::Deferred(e)) => {
                let queue_id = item
                    .queue_id
                    .as_deref()
                    .ok_or_else(|| anyhow::anyhow!("queue_id is NULL"))?;
                let queued_at: jiff::Timestamp = item.queued_at.parse()?;
                return defer(queue_id, &item.sending_id, &email_address, queued_at, e).await;
            }
        };

        // Record success
        let queue_id = item
            .queue_id
            .as_deref()
            .ok_or_else(|| anyhow::anyhow!("queue_id is NULL"))?;
        record_sent(queue_id, &item.sending_id, &email_address, &ses_message_id).await?;

        // Costs one data point if it fails. Failing the message here would send
        // it again.
        if let (Some(token), Some(label)) = (&open_token, &measure.open_label) {
            let sending_id = measure.opens_by_sending.then_some(item.sending_id.as_str());

            if let Err(e) = opens::record_delivery(db(), token, label, sending_id).await {
                tracing::error!(
                    sending_id = %item.sending_id,
                    error = %e,
                    "Failed to count an email towards its open rate"
                );
            }
        }

        // Delete from queue
        delete_from_queue(queue_id).await?;

        // Update sending metrics
        update_sending_sent(&item.sending_id).await?;

        // Mark as sent for quota tracking
        mark_sent().await;

        tracing::info!(
            queue_id = %queue_id,
            email = %email_address,
            "Email sent successfully"
        );

        Ok(QueueStep::Handled)
    }
    .await;

    // Handle result with retry logic
    match result {
        Ok(step) => Ok(step),
        Err(e) => {
            tracing::error!(
                queue_id = %queue_id,
                error = %e,
                retry_count = retry_count,
                "Failed to process email"
            );

            const MAX_RETRIES: i64 = 3;
            let new_retry_count = retry_count + 1;

            if new_retry_count >= MAX_RETRIES {
                // Too many failures, mark as failed and remove from queue
                tracing::error!(
                    queue_id = %queue_id,
                    sending_id = %item.sending_id,
                    "Max retries reached, marking as failed"
                );

                record_skip(
                    queue_id,
                    &item.sending_id,
                    &item.target_value,
                    &format!("max_retries: {}", e),
                )
                .await?;
                delete_from_queue(queue_id).await?;
                update_sending_skipped(&item.sending_id, SkipReason::Failed).await?;
            } else {
                // Reset to pending with incremented retry count
                if let Err(reset_err) = sqlx::query!(
                    r#"UPDATE send_queue SET status = 'pending', retry_count = ? WHERE queue_id = ?"#,
                    new_retry_count,
                    queue_id
                )
                .execute(db())
                .await
                {
                    tracing::error!(
                        queue_id = %queue_id,
                        error = %reset_err,
                        "Failed to reset queue item back to pending"
                    );
                }
            }
            Err(e)
        }
    }
}

/// Leave a message SES deferred in the queue, without counting it as a
/// failed attempt, unless it has waited longer than `GIVE_UP_AFTER`, when it
/// is given up.
async fn defer(
    queue_id: &str,
    sending_id: &str,
    email_address: &str,
    queued_at: jiff::Timestamp,
    e: Error,
) -> Result<QueueStep, Error> {
    if jiff::Timestamp::now().duration_since(queued_at) > GIVE_UP_AFTER {
        tracing::error!(
            queue_id = %queue_id,
            sending_id = %sending_id,
            email = %email_address,
            error = %e,
            "SES deferred the email too long, giving up"
        );
        record_skip(
            queue_id,
            sending_id,
            email_address,
            &format!("deferred too long: {e}"),
        )
        .await?;
        delete_from_queue(queue_id).await?;
        update_sending_skipped(sending_id, SkipReason::Failed).await?;
        return Ok(QueueStep::Handled);
    }

    tracing::warn!(
        queue_id = %queue_id,
        sending_id = %sending_id,
        email = %email_address,
        error = %e,
        "SES deferred email, leaving it in the queue"
    );
    sqlx::query!(
        r#"UPDATE send_queue SET status = 'pending' WHERE queue_id = ?"#,
        queue_id
    )
    .execute(db())
    .await?;
    Ok(QueueStep::Deferred)
}

async fn record_sent(
    queue_id: &str,
    sending_id: &str,
    email_address: &str,
    ses_message_id: &str,
) -> Result<(), Error> {
    let history_id = Ulid::new().to_string();
    let sent_at = TimeString::now();

    sqlx::query!(
        r#"INSERT INTO send_history
           (history_id, queue_id, sending_id, email_address, sent_at, status, ses_message_id)
           VALUES (?, ?, ?, ?, ?, 'sent', ?)"#,
        history_id,
        queue_id,
        sending_id,
        email_address,
        sent_at,
        ses_message_id
    )
    .execute(db())
    .await?;

    Ok(())
}

async fn record_skip(
    queue_id: &str,
    sending_id: &str,
    email_address: &str,
    reason: &str,
) -> Result<(), Error> {
    let history_id = Ulid::new().to_string();

    sqlx::query!(
        r#"INSERT INTO send_history
           (history_id, queue_id, sending_id, email_address, sent_at, status, skip_reason)
           VALUES (?, ?, ?, ?, NULL, 'skipped', ?)"#,
        history_id,
        queue_id,
        sending_id,
        email_address,
        reason
    )
    .execute(db())
    .await?;

    Ok(())
}

async fn delete_from_queue(queue_id: &str) -> Result<(), Error> {
    sqlx::query!(r#"DELETE FROM send_queue WHERE queue_id = ?"#, queue_id)
        .execute(db())
        .await?;
    Ok(())
}

async fn update_sending_sent(sending_id: &str) -> Result<(), Error> {
    sqlx::query!(
        r#"UPDATE sendings SET messages_sent = messages_sent + 1 WHERE sending_id = ?"#,
        sending_id
    )
    .execute(db())
    .await?;
    Ok(())
}

async fn update_sending_skipped(sending_id: &str, reason: SkipReason) -> Result<(), Error> {
    match reason {
        SkipReason::Unsubscribed => {
            sqlx::query!(
                r#"UPDATE sendings
                   SET messages_skipped = messages_skipped + 1,
                       skipped_unsubscribed = skipped_unsubscribed + 1
                   WHERE sending_id = ?"#,
                sending_id
            )
            .execute(db())
            .await?;
        }
        SkipReason::Bounced => {
            sqlx::query!(
                r#"UPDATE sendings
                   SET messages_skipped = messages_skipped + 1,
                       skipped_bounced = skipped_bounced + 1
                   WHERE sending_id = ?"#,
                sending_id
            )
            .execute(db())
            .await?;
        }
        SkipReason::Complained => {
            sqlx::query!(
                r#"UPDATE sendings
                   SET messages_skipped = messages_skipped + 1,
                       skipped_complained = skipped_complained + 1
                   WHERE sending_id = ?"#,
                sending_id
            )
            .execute(db())
            .await?;
        }
        SkipReason::Unverified => {
            sqlx::query!(
                r#"UPDATE sendings
                   SET messages_skipped = messages_skipped + 1,
                       skipped_unverified = skipped_unverified + 1
                   WHERE sending_id = ?"#,
                sending_id
            )
            .execute(db())
            .await?;
        }
        SkipReason::OptedOut => {
            sqlx::query!(
                r#"UPDATE sendings
                   SET messages_skipped = messages_skipped + 1,
                       skipped_opted_out = skipped_opted_out + 1
                   WHERE sending_id = ?"#,
                sending_id
            )
            .execute(db())
            .await?;
        }
        SkipReason::Invalid => {
            sqlx::query!(
                r#"UPDATE sendings
                   SET messages_skipped = messages_skipped + 1,
                       skipped_invalid = skipped_invalid + 1
                   WHERE sending_id = ?"#,
                sending_id
            )
            .execute(db())
            .await?;
        }
        SkipReason::Failed => {
            sqlx::query!(
                r#"UPDATE sendings
                   SET messages_skipped = messages_skipped + 1,
                       send_failed = send_failed + 1
                   WHERE sending_id = ?"#,
                sending_id
            )
            .execute(db())
            .await?;
        }
        SkipReason::NotPrimary => {
            sqlx::query!(
                r#"UPDATE sendings
                   SET messages_skipped = messages_skipped + 1,
                       skipped_not_primary = skipped_not_primary + 1
                   WHERE sending_id = ?"#,
                sending_id
            )
            .execute(db())
            .await?;
        }
    }
    Ok(())
}

/// Process scheduled sends that are due
/// Returns Ok(true) if a send was processed, Ok(false) if no sends are due
async fn process_scheduled_sends() -> Result<bool, Error> {
    let now = TimeString::now();

    // Fetch next scheduled send that is due
    let scheduled = sqlx::query!(
        r#"SELECT scheduled_id, user_id, hook, template_html, subject, data_sets, additional_data, recipients, reply_to, no_unsubscribe, open_label
           FROM scheduled_sends
           WHERE scheduled_time <= ?
           ORDER BY scheduled_time ASC
           LIMIT 1"#,
        now
    )
    .fetch_optional(db())
    .await?;

    let Some(item) = scheduled else {
        return Ok(false); // No scheduled sends are due
    };

    // Who it goes to is whoever it was scheduled for: the recipients its
    // trigger was configured with, or the user it was scheduled about when
    // none were.
    let user_id = item.user_id.parse::<Ulid>()?;
    let recipients = resolve_trigger_recipients(&item.recipients, user_id, None);

    let data_sets: Vec<String> = serde_json::from_str(&item.data_sets)?;
    let additional_data: Vec<(String, String)> = serde_json::from_str(&item.additional_data)?;
    let reply_to: Option<Vec<String>> = item
        .reply_to
        .as_deref()
        .map(serde_json::from_str)
        .transpose()?;

    // Sent the way any other email is, and queued before the record of it
    // having been scheduled is deleted below.
    let sending_id = send_email_queued(
        item.template_html,
        item.subject,
        recipients,
        data_sets,
        Some(additional_data),
        reply_to,
        item.no_unsubscribe,
        item.open_label,
    )
    .await?;

    // Delete the scheduled send record
    sqlx::query!(
        r#"DELETE FROM scheduled_sends WHERE scheduled_id = ?"#,
        item.scheduled_id
    )
    .execute(db())
    .await?;

    tracing::info!(
        scheduled_id = %item.scheduled_id,
        user_id = %item.user_id,
        hook = %item.hook,
        sending_id = %sending_id,
        "Scheduled send queued for delivery"
    );

    Ok(true)
}
