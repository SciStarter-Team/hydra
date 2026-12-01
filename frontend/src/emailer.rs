use anyhow::Error;
use common::{
    message::{
        email::{BounceEvent, ComplaintEvent, OpenEvent, UnsubscribeEvent},
        user::{UserByEmailRequest, UserByEmailResponse},
    },
    service::{request, send},
    ulid::AsUlid,
};
use poem::{
    Body, Endpoint, Response, Route, get, handler,
    http::StatusCode,
    post,
    web::{Json, Query},
};
use serde::Deserialize;
use ulid::Ulid;

use crate::{
    Static,
    component::{Component, Head, StandardLayout},
};

pub fn routes() -> impl Endpoint {
    Route::new()
        .at("/bounce", post(handle_bounce))
        .at("/complaint", post(handle_complaint))
        .at(
            "/unsubscribe",
            get(show_unsubscribe).post(process_unsubscribe),
        )
        .at("/open", get(track_open))
}

/// Served at [`MESSAGING_UNSUBSCRIBE`], where orrery's footer links point.
pub fn messaging_unsubscribe() -> impl Endpoint {
    get(show_messaging_unsubscribe).post(process_messaging_unsubscribe)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct SnsNotification {
    #[serde(rename = "Type")]
    #[allow(dead_code)]
    notification_type: String,
    message: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SesBounceNotification {
    bounce: SesBounce,
    mail: SesMail,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SesBounce {
    bounce_type: SesBounceType,
    bounced_recipients: Vec<SesBouncedRecipient>,
}

impl SesBounce {
    /// The recipients whose addresses will never take mail, which are the
    /// ones a bounce suppresses: all of them for a permanent bounce, and
    /// none for any other. Orrery's `handle_bounce` keeps the same rule.
    fn suppressed_recipients(&self) -> &[SesBouncedRecipient] {
        match self.bounce_type {
            SesBounceType::Permanent => &self.bounced_recipients,
            SesBounceType::Transient | SesBounceType::Undetermined | SesBounceType::Other => &[],
        }
    }
}

/// What SES says of a bounce. Only a permanent bounce says anything about
/// the address: a transient one is a full mailbox or a server that asked to
/// be tried later, and an undetermined one is a bounce SES could not read.
#[derive(Debug, Deserialize)]
enum SesBounceType {
    Permanent,
    Transient,
    Undetermined,
    /// A kind SES has added since, which is not taken to be permanent.
    #[serde(other)]
    Other,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SesBouncedRecipient {
    email_address: String,
    #[allow(dead_code)]
    status: Option<String>,
    diagnostic_code: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SesComplaintNotification {
    complaint: SesComplaint,
    mail: SesMail,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SesComplaint {
    complained_recipients: Vec<SesComplainedRecipient>,
    complaint_feedback_type: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SesComplainedRecipient {
    email_address: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SesMail {
    message_id: String,
    #[allow(dead_code)]
    tags: Option<std::collections::HashMap<String, Vec<String>>>,
}

// ============================================================================
// Handlers
// ============================================================================

/// Handle AWS SES bounce notifications via SNS webhook
#[handler]
#[tracing::instrument(skip(notification))]
async fn handle_bounce(Json(notification): Json<SnsNotification>) -> Response {
    tracing::info!("Received bounce notification");

    // Parse the SNS message JSON
    let bounce_msg: Result<SesBounceNotification, _> = serde_json::from_str(&notification.message);

    match bounce_msg {
        Ok(bounce) => {
            let suppressed = bounce.bounce.suppressed_recipients();
            if suppressed.is_empty() {
                tracing::info!(
                    bounce_type = ?bounce.bounce.bounce_type,
                    ses_message_id = %bounce.mail.message_id,
                    "Bounce is not permanent, so no address is suppressed"
                );
            }

            for recipient in suppressed {
                // Only attributes the event in the email log, so not knowing
                // whose address it is costs nothing more.
                let user_id = user_with_address(&recipient.email_address)
                    .await
                    .unwrap_or_default();

                let bounce_event = BounceEvent {
                    sending_id: None, // Will be looked up by emailer-service
                    ses_message_id: Some(bounce.mail.message_id.clone()),
                    user_id,
                    email_address: recipient.email_address.clone(),
                    bounce_type: "Permanent".to_string(),
                    details: recipient
                        .diagnostic_code
                        .clone()
                        .unwrap_or_else(|| "No details".to_string()),
                };

                if let Err(e) = send("emailer.event.bounce", bounce_event).await {
                    tracing::error!("Failed to send bounce event: {:?}", e);
                }
            }

            Response::builder().status(StatusCode::OK).body("OK")
        }
        Err(e) => {
            tracing::error!("Failed to parse bounce notification: {:?}", e);
            Response::builder()
                .status(StatusCode::BAD_REQUEST)
                .body("Bad Request")
        }
    }
}

/// Handle AWS SES complaint notifications via SNS webhook
#[handler]
#[tracing::instrument(skip(notification))]
async fn handle_complaint(Json(notification): Json<SnsNotification>) -> Response {
    tracing::info!("Received complaint notification");

    // Parse the SNS message JSON
    let complaint_msg: Result<SesComplaintNotification, _> =
        serde_json::from_str(&notification.message);

    match complaint_msg {
        Ok(complaint) => {
            for recipient in &complaint.complaint.complained_recipients {
                // Only attributes the event in the email log, so not knowing
                // whose address it is costs nothing more.
                let user_id = user_with_address(&recipient.email_address)
                    .await
                    .unwrap_or_default();

                let complaint_event = ComplaintEvent {
                    sending_id: None, // Will be looked up by emailer-service
                    ses_message_id: Some(complaint.mail.message_id.clone()),
                    user_id,
                    email_address: recipient.email_address.clone(),
                    complaint_type: complaint.complaint.complaint_feedback_type.clone(),
                };

                if let Err(e) = send("emailer.event.complaint", complaint_event).await {
                    tracing::error!("Failed to send complaint event: {:?}", e);
                }
            }

            Response::builder().status(StatusCode::OK).body("OK")
        }
        Err(e) => {
            tracing::error!("Failed to parse complaint notification: {:?}", e);
            Response::builder()
                .status(StatusCode::BAD_REQUEST)
                .body("Bad Request")
        }
    }
}

// ============================================================================
// Unsubscribing
// ============================================================================

/// Who an unsubscribe link is for.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Unsubscriber {
    /// A user, who opts out of email altogether.
    User(Ulid),

    /// An address that a sending named directly, which goes on the emailer's
    /// `do_not_send` list.
    Address(String),

    /// Whoever an address belongs to: its user if it is one's primary
    /// address, and otherwise the address alone. Orrery's footer links name
    /// people this way, and an address cannot be looked up until the
    /// unsubscribe is confirmed.
    OwnerOf(String),
}

impl Unsubscriber {
    /// The address the link names, if it names one, to show the person
    /// unsubscribing.
    fn address(&self) -> Option<&str> {
        match self {
            Unsubscriber::User(_) => None,
            Unsubscriber::Address(address) | Unsubscriber::OwnerOf(address) => Some(address),
        }
    }

    /// Settle whoever an address belongs to.
    async fn resolve(self) -> Result<Self, Error> {
        let Unsubscriber::OwnerOf(address) = self else {
            return Ok(self);
        };

        Ok(match user_with_address(&address).await? {
            Some(user_id) => Unsubscriber::User(user_id),
            None => Unsubscriber::Address(address),
        })
    }
}

/// The user whose primary address this is, if any.
async fn user_with_address(address: &str) -> Result<Option<Ulid>, Error> {
    let owner = request::<UserByEmailResponse>(
        "user.search.by_email",
        UserByEmailRequest {
            email: address.to_string(),
        },
    )
    .await?;

    Ok(owner.user_id.map(|user_id| user_id.as_ulid()).transpose()?)
}

/// What an unsubscribe link asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
enum UnsubscribeLink {
    /// To stop mail reaching someone. `sending_id` is the hydra sending the
    /// link came in, which counts the unsubscribe.
    Unsubscribe {
        sending_id: Option<Ulid>,
        unsubscriber: Unsubscriber,
    },

    /// Nothing this can act on.
    Broken,
}

/// The parameters of `/messaging/emailer/unsubscribe`, which both hydra's
/// links and orrery's one-click `List-Unsubscribe` header point to. Anything
/// else in the URL is ignored: orrery's links also carry `s`, its own sending's
/// id, which means nothing here.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct EmailerUnsubscribeParams {
    /// Hydra: the sending's id.
    a: Option<String>,

    /// Hydra: the recipient's user id, or the address the sending named.
    b: Option<String>,

    /// Orrery: the recipient's user id.
    x: Option<String>,
}

impl From<EmailerUnsubscribeParams> for UnsubscribeLink {
    fn from(params: EmailerUnsubscribeParams) -> Self {
        let (sending_id, unsubscriber) = match (params.b, params.x) {
            (Some(b), _) if b.contains('@') => (params.a, Unsubscriber::Address(b)),
            (Some(b), _) => match b.parse() {
                Ok(user_id) => (params.a, Unsubscriber::User(user_id)),
                Err(_) => return UnsubscribeLink::Broken,
            },
            (None, Some(x)) => match x.parse() {
                Ok(user_id) => (None, Unsubscriber::User(user_id)),
                Err(_) => return UnsubscribeLink::Broken,
            },
            (None, None) => return UnsubscribeLink::Broken,
        };

        UnsubscribeLink::Unsubscribe {
            sending_id: sending_id.and_then(|id| id.parse().ok()),
            unsubscriber,
        }
    }
}

/// The parameters of `/messaging/unsubscribe`, which orrery's footer links
/// point to. Orrery's own `confirm` step and the `s` it adds are ignored.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct MessagingUnsubscribeParams {
    email: Option<String>,

    /// Absent (or orrery's "None") for all email, and otherwise what to
    /// unsubscribe from: a mailing list's slug, or a member's message box id.
    x: Option<String>,
}

impl From<MessagingUnsubscribeParams> for UnsubscribeLink {
    fn from(params: MessagingUnsubscribeParams) -> Self {
        let Some(address) = params.email.filter(|email| !email.is_empty()) else {
            return UnsubscribeLink::Broken;
        };

        let unsubscriber = match params.x.as_deref() {
            None | Some("") | Some("None") => Unsubscriber::OwnerOf(address),
            // A member's message box id. Hydra has no way to stop one member's
            // messages, and takes this as the owner opting out of email, which
            // a user can undo from their own settings. Orrery tells a box id
            // from a list slug by whether a box has that id; a numeric slug
            // taken as a box id here is only ever given the milder outcome.
            Some(x) if x.parse::<u64>().is_ok() => Unsubscriber::OwnerOf(address),
            // A mailing list's slug. Hydra has no mailing lists, and takes this
            // as an unsubscribe of the address, the same as the unsubscribe
            // sync does with orrery's list unsubscribes.
            Some(_) => Unsubscriber::Address(address),
        };

        UnsubscribeLink::Unsubscribe {
            sending_id: None,
            unsubscriber,
        }
    }
}

/// Where unsubscribing stands, which decides what the page says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum UnsubscribeStage {
    Confirm,
    Done,
    Broken,
    Failed,
}

#[derive(sailfish::TemplateOnce)]
#[template(path = "emailer/unsubscribe_content.stpl.html")]
struct UnsubscribeContent {
    stage: UnsubscribeStage,
    address: Option<String>,
}

#[derive(sailfish::TemplateOnce)]
#[template(path = "emailer/unsubscribe.stpl.html")]
struct UnsubscribePage {
    head: <Head as Component>::Prepared,
    layout: <StandardLayout<UnsubscribeContent> as Component>::Prepared,
}

async fn unsubscribe_page(
    path: &str,
    stage: UnsubscribeStage,
    address: Option<String>,
) -> Result<Response, Error> {
    let status = match stage {
        UnsubscribeStage::Confirm | UnsubscribeStage::Done => StatusCode::OK,
        UnsubscribeStage::Broken => StatusCode::BAD_REQUEST,
        UnsubscribeStage::Failed => StatusCode::INTERNAL_SERVER_ERROR,
    };

    let mut response = UnsubscribePage {
        head: Head::default().prepare(None).await?,
        layout: StandardLayout::new(path, UnsubscribeContent { stage, address })
            .prepare(None)
            .await?,
    }
    .into_response(None)
    .await?;

    response.set_status(status);

    Ok(response)
}

/// The page a link opens, which asks the person to confirm. Confirming posts
/// back to the same URL, so the link's parameters go with it. Nothing changes
/// on a GET, so that a mail scanner following links unsubscribes no one.
async fn confirm_unsubscribe(path: &str, link: UnsubscribeLink) -> Result<Response, Error> {
    match link {
        UnsubscribeLink::Unsubscribe { unsubscriber, .. } => {
            let address = unsubscriber.address().map(str::to_string);
            unsubscribe_page(path, UnsubscribeStage::Confirm, address).await
        }
        UnsubscribeLink::Broken => unsubscribe_page(path, UnsubscribeStage::Broken, None).await,
    }
}

/// Carry out a confirmed unsubscribe, or an RFC 8058 one-click one.
async fn carry_out_unsubscribe(path: &str, link: UnsubscribeLink) -> Result<Response, Error> {
    let (sending_id, unsubscriber) = match link {
        UnsubscribeLink::Unsubscribe {
            sending_id,
            unsubscriber,
        } => (sending_id, unsubscriber),
        UnsubscribeLink::Broken => {
            return unsubscribe_page(path, UnsubscribeStage::Broken, None).await;
        }
    };

    let address = unsubscriber.address().map(str::to_string);

    let outcome = async {
        let event = match unsubscriber.resolve().await? {
            Unsubscriber::User(user_id) => UnsubscribeEvent {
                sending_id,
                user_id: Some(user_id),
                email_address: String::new(),
            },
            Unsubscriber::Address(address) | Unsubscriber::OwnerOf(address) => UnsubscribeEvent {
                sending_id,
                user_id: None,
                email_address: address,
            },
        };

        request::<()>("emailer.event.unsubscribe", event).await
    }
    .await;

    match outcome {
        Ok(()) => unsubscribe_page(path, UnsubscribeStage::Done, address).await,
        Err(e) => {
            tracing::error!(error = %e, "Failed to unsubscribe");
            unsubscribe_page(path, UnsubscribeStage::Failed, address).await
        }
    }
}

const EMAILER_UNSUBSCRIBE: &str = "/messaging/emailer/unsubscribe";

#[handler]
#[tracing::instrument]
async fn show_unsubscribe(
    Query(params): Query<EmailerUnsubscribeParams>,
) -> Result<Response, Error> {
    confirm_unsubscribe(EMAILER_UNSUBSCRIBE, params.into()).await
}

#[handler]
#[tracing::instrument]
async fn process_unsubscribe(
    Query(params): Query<EmailerUnsubscribeParams>,
) -> Result<Response, Error> {
    carry_out_unsubscribe(EMAILER_UNSUBSCRIBE, params.into()).await
}

pub const MESSAGING_UNSUBSCRIBE: &str = "/messaging/unsubscribe";

/// The page orrery's footer links open; see [`MessagingUnsubscribeParams`].
#[handler]
#[tracing::instrument]
async fn show_messaging_unsubscribe(
    Query(params): Query<MessagingUnsubscribeParams>,
) -> Result<Response, Error> {
    confirm_unsubscribe(MESSAGING_UNSUBSCRIBE, params.into()).await
}

#[handler]
#[tracing::instrument]
async fn process_messaging_unsubscribe(
    Query(params): Query<MessagingUnsubscribeParams>,
) -> Result<Response, Error> {
    carry_out_unsubscribe(MESSAGING_UNSUBSCRIBE, params.into()).await
}

/// Open tracking query parameters.
///
/// Optional because the logo has to load whatever the URL holds. Mail sent
/// without a token holds none, and mail sent by orrery holds tokens of its own,
/// which go on being opened after the cutover and match nothing here.
#[derive(Debug, Deserialize)]
struct OpenParams {
    #[serde(default)]
    x: String, // the message's own token
}

/// Email open tracking pixel (GET)
/// Returns the SciStarter logo PNG. no-store asks image proxies and clients to
/// come back on a later open.
#[handler]
#[tracing::instrument(skip_all)]
async fn track_open(Query(params): Query<OpenParams>, req: &poem::Request) -> Response {
    if !params.x.is_empty() {
        let open_event = OpenEvent {
            token: params.x,
            user_agent: req.header("User-Agent").unwrap_or_default().to_string(),
        };

        if let Err(e) = send("emailer.event.open", open_event).await {
            tracing::error!("Failed to send open event: {:?}", e);
        }
    }

    // Return PNG logo regardless of event success

    let Some(logo) = Static::get("img/logo/png/logo-email@2x.png") else {
        tracing::error!("Logo file not found in embedded assets");
        return Response::builder()
            .content_type("image/png")
            .body(Body::empty());
    };

    Response::builder()
        .content_type("image/png")
        .header("Cache-Control", "no-store")
        .body(logo.data.into_owned())
}

#[cfg(test)]
mod tests {
    use assert2::check;
    use poem::test::TestClient;

    use super::*;

    fn app() -> impl Endpoint {
        Route::new().at("/open", get(track_open))
    }

    async fn assert_serves_the_logo(url: &str) {
        let response = TestClient::new(app()).get(url).send().await;

        response.assert_status_is_ok();
        response.assert_content_type("image/png");
        response.assert_header("Cache-Control", "no-store");
    }

    #[tokio::test]
    async fn the_logo_loads_for_a_message_that_is_not_measured() {
        assert_serves_the_logo("/open").await;
    }

    /// Nothing but a message's own token is read from the URL, so anything
    /// else there gets the logo and counts nothing.
    #[tokio::test]
    async fn the_logo_loads_whatever_else_the_url_holds() {
        assert_serves_the_logo("/open?a=123&b=someone@example.invalid").await;
    }

    fn emailer_link(query: &[(&str, &str)]) -> UnsubscribeLink {
        let query = serde_urlencoded::to_string(query).expect("query");
        serde_urlencoded::from_str::<EmailerUnsubscribeParams>(&query)
            .expect("parameters")
            .into()
    }

    fn messaging_link(query: &[(&str, &str)]) -> UnsubscribeLink {
        let query = serde_urlencoded::to_string(query).expect("query");
        serde_urlencoded::from_str::<MessagingUnsubscribeParams>(&query)
            .expect("parameters")
            .into()
    }

    #[test]
    fn a_hydra_link_names_its_sending_and_recipient() {
        let (sending_id, user_id) = (Ulid::new(), Ulid::new());

        check!(
            emailer_link(&[("a", &sending_id.to_string()), ("b", &user_id.to_string())])
                == UnsubscribeLink::Unsubscribe {
                    sending_id: Some(sending_id),
                    unsubscriber: Unsubscriber::User(user_id),
                }
        );
        check!(
            emailer_link(&[
                ("a", &sending_id.to_string()),
                ("b", "someone@example.invalid")
            ]) == UnsubscribeLink::Unsubscribe {
                sending_id: Some(sending_id),
                unsubscriber: Unsubscriber::Address("someone@example.invalid".to_string()),
            }
        );
    }

    /// Orrery's `List-Unsubscribe` header names only the user, and carries
    /// orrery's own sending id, which counts nothing here.
    #[test]
    fn an_orrery_one_click_link_unsubscribes_its_user() {
        let user_id = Ulid::new();

        check!(
            emailer_link(&[("x", &user_id.to_string()), ("s", "1234"), ("t", "abc")])
                == UnsubscribeLink::Unsubscribe {
                    sending_id: None,
                    unsubscriber: Unsubscriber::User(user_id),
                }
        );
    }

    #[test]
    fn a_link_naming_no_one_is_broken() {
        check!(emailer_link(&[]) == UnsubscribeLink::Broken);
        check!(emailer_link(&[("a", "01JAAAAAAAAAAAAAAAAAAAAAAA")]) == UnsubscribeLink::Broken);
        check!(emailer_link(&[("b", "neither")]) == UnsubscribeLink::Broken);
        check!(emailer_link(&[("x", "neither")]) == UnsubscribeLink::Broken);
        check!(messaging_link(&[("x", "newsletter")]) == UnsubscribeLink::Broken);
        check!(messaging_link(&[("email", "")]) == UnsubscribeLink::Broken);
    }

    /// An unreadable sending id costs the count, not the unsubscribe.
    #[test]
    fn a_hydra_link_with_a_damaged_sending_still_unsubscribes() {
        check!(
            emailer_link(&[("a", "damaged"), ("b", "someone@example.invalid")])
                == UnsubscribeLink::Unsubscribe {
                    sending_id: None,
                    unsubscriber: Unsubscriber::Address("someone@example.invalid".to_string()),
                }
        );
    }

    #[test]
    fn an_orrery_link_for_all_email_or_from_a_member_is_for_the_address_owner() {
        for x in [None, Some(""), Some("None"), Some("42")] {
            let mut query = vec![("email", "someone@example.invalid"), ("s", "1234")];
            query.extend(x.map(|x| ("x", x)));

            check!(
                messaging_link(&query)
                    == UnsubscribeLink::Unsubscribe {
                        sending_id: None,
                        unsubscriber: Unsubscriber::OwnerOf("someone@example.invalid".to_string()),
                    }
            );
        }
    }

    /// As the unsubscribe sync takes orrery's list unsubscribes.
    #[test]
    fn an_orrery_list_link_unsubscribes_the_address() {
        check!(
            messaging_link(&[("email", "someone@example.invalid"), ("x", "newsletter")])
                == UnsubscribeLink::Unsubscribe {
                    sending_id: None,
                    unsubscriber: Unsubscriber::Address("someone@example.invalid".to_string()),
                }
        );
    }

    /// The address comes from the URL, so anyone can put markup there.
    #[test]
    fn the_page_escapes_the_address_it_shows() {
        use sailfish::TemplateOnce;

        for stage in [UnsubscribeStage::Confirm, UnsubscribeStage::Done] {
            let page = UnsubscribeContent {
                stage,
                address: Some("<script>alert(1)</script>@example.invalid".to_string()),
            }
            .render_once()
            .expect("page");

            check!(!page.contains("<script>"));
            check!(page.contains("&lt;script&gt;"));
        }
    }

    /// The `Message` of SES's bounce notification, as SNS delivers it.
    fn bounce(bounce_type: &str) -> SesBounceNotification {
        serde_json::from_value(serde_json::json!({
            "notificationType": "Bounce",
            "bounce": {
                "bounceType": bounce_type,
                "bounceSubType": "General",
                "bouncedRecipients": [
                    {"emailAddress": "one@example.invalid", "status": "5.1.1", "diagnosticCode": "smtp; 550"},
                    {"emailAddress": "two@example.invalid"}
                ],
                "timestamp": "2026-11-18T00:00:00.000Z",
                "feedbackId": "feedback"
            },
            "mail": {"messageId": "message", "source": "from@example.invalid", "destination": ["one@example.invalid"]}
        }))
        .expect("an SES bounce notification")
    }

    #[test]
    fn a_permanent_bounce_suppresses_every_bounced_recipient() {
        let notification = bounce("Permanent");
        let addresses: Vec<&str> = notification
            .bounce
            .suppressed_recipients()
            .iter()
            .map(|recipient| recipient.email_address.as_str())
            .collect();
        check!(addresses == ["one@example.invalid", "two@example.invalid"]);
    }

    #[test]
    fn no_other_bounce_suppresses_anyone() {
        for bounce_type in ["Transient", "Undetermined", "SomethingNew"] {
            check!(
                bounce(bounce_type)
                    .bounce
                    .suppressed_recipients()
                    .is_empty()
            );
        }
    }
}
