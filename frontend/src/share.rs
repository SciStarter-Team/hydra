//! Sharing a page to social networks.
//!
//! Every share control on the site is an ordinary link to the network's own
//! share dialog. Nothing is loaded from a network until the visitor follows
//! one of those links, so a page that offers sharing sets no third-party
//! cookies and tells no network who looked at it.
//!
//! A page shares itself through the share widget, `<scistarter-share>`
//! ([`script`]), which hydra's pages, orrery's pages and WordPress all
//! load; [`ShareControl`] is how a hydra page puts it in. The badge pages
//! offer their row of controls inline ([`ShareLinks`]), and the exchange
//! widgets keep their own markup; the URL builders here are where those
//! spell out a share link.

pub mod script;

use common::social::Network;
use jiff::Timestamp;
use sailfish::TemplateOnce;
use serde::Serialize;
use strum::IntoStaticStr;
use ulid::Ulid;

/// Facebook's share dialog for `url`. Facebook takes no suggested text.
pub fn facebook_url(url: &str) -> String {
    format!(
        "https://www.facebook.com/sharer/sharer.php?u={}",
        urlencoding::encode(url)
    )
}

/// X's compose dialog, prefilled with `text` and `url`.
pub fn twitter_url(url: &str, text: &str) -> String {
    format!(
        "https://twitter.com/intent/tweet?url={}&text={}",
        urlencoding::encode(url),
        urlencoding::encode(text)
    )
}

/// LinkedIn's share dialog for `url`. LinkedIn takes no suggested text.
pub fn linkedin_url(url: &str) -> String {
    format!(
        "https://www.linkedin.com/sharing/share-offsite/?url={}",
        urlencoding::encode(url)
    )
}

/// A `mailto:` link that opens the visitor's own mail program with a subject
/// and body filled in.
pub fn email_url(subject: &str, body: &str) -> String {
    format!(
        "mailto:?subject={}&body={}",
        urlencoding::encode(subject),
        urlencoding::encode(body)
    )
}

/// An email share's prefilled message.
pub struct EmailShare<'a> {
    pub subject: &'a str,
    /// The whole message, link included: a `mailto:` link has nowhere else
    /// to put one.
    pub body: &'a str,
}

/// The standard row of share controls.
#[derive(TemplateOnce)]
#[template(path = "component/share_links.stpl.html")]
pub struct ShareLinks<'a> {
    /// The absolute URL being shared.
    pub url: &'a str,
    /// The suggested post, for the networks that accept one, and the caption
    /// copied for Instagram.
    pub text: &'a str,
    /// Absolute URL of an image to hand to Instagram, or empty for none.
    pub image: &'a str,
    /// The entity being shared, whose share clicks are counted. `None` for a
    /// page that is not an entity.
    pub target_id: Option<&'a str>,
    /// Offers an email share when present.
    pub email: Option<EmailShare<'a>>,
    /// Centres the row, for a dialog; otherwise it starts at the leading edge
    /// like the text around it.
    pub centered: bool,
}

/// An organizer's accounts, as the share widget's `handles` attribute
/// takes them: the names on X and Instagram, without their "@", and the
/// addresses of Facebook and LinkedIn pages. Only what was entered, read
/// the way the pages link it ([`Network::link`]); never guessed.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Handles {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub x: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub instagram: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub facebook: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub linkedin: Option<String>,
}

impl Handles {
    /// The accounts named by the values as stored, each a handle or an
    /// address, whichever was typed.
    pub fn of(x: &str, instagram: &str, facebook: &str, linkedin: &str) -> Handles {
        let handle = |network: Network, value: &str| {
            network
                .link(value)
                .and_then(|account| account.handle)
                .map(|handle| handle.trim_start_matches('@').to_string())
        };
        let address =
            |network: Network, value: &str| network.link(value).map(|account| account.href);
        Handles {
            x: handle(Network::X, x),
            instagram: handle(Network::Instagram, instagram),
            facebook: address(Network::Facebook, facebook),
            linkedin: address(Network::Web, linkedin),
        }
    }

    pub fn is_empty(&self) -> bool {
        *self == Handles::default()
    }

    /// The attribute's value.
    pub fn json(&self) -> String {
        serde_json::to_string(self).expect("handles serialize")
    }
}

/// What the share widget shares, which its heading names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, IntoStaticStr)]
#[strum(serialize_all = "lowercase")]
pub enum ShareKind {
    Event,
    Project,
}

/// Where an event stands, which decides whether a post invites people to it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, IntoStaticStr)]
#[strum(serialize_all = "lowercase")]
pub enum EventState {
    Upcoming,
    Past,
    Cancelled,
}

/// The `v` a shared address carries: when the page last `changed`, in whole
/// seconds since the epoch, in base 36, as orrery's `share_version` writes
/// it. Facebook keeps what it read at an address for weeks, so every change
/// gives the page an address it hasn't read.
pub fn share_version(changed: Timestamp) -> String {
    const DIGITS: &[u8; 36] = b"0123456789abcdefghijklmnopqrstuvwxyz";

    let mut n = changed.as_second().max(0) as u64;
    let mut digits = Vec::new();
    loop {
        digits.push(DIGITS[(n % 36) as usize]);
        n /= 36;
        if n == 0 {
            break;
        }
    }
    digits.reverse();
    String::from_utf8(digits).expect("base 36 digits are ASCII")
}

/// `page`'s address to share, as it was when it last `changed`.
pub fn shared_url(page: &str, changed: Option<Timestamp>) -> String {
    match changed {
        Some(changed) => format!("{page}?v={}", share_version(changed)),
        None => page.to_string(),
    }
}

/// A detail page's Share control: the share widget, opened by the page's
/// own Share button. Clicks on it are counted against `target`
/// (js/social_share.js).
#[derive(TemplateOnce)]
#[template(path = "component/share_control.stpl.html")]
pub struct ShareControl<'a> {
    pub kind: ShareKind,
    /// The address to share ([`shared_url`]).
    pub url: String,
    pub name: &'a str,
    /// Plain text, of which a post takes the first sentence.
    pub description: String,
    /// Absolute address of its picture, or empty.
    pub image: &'a str,
    /// An upcoming event's next day ([`crate::event::session::Session::first_day_short`]).
    pub when: Option<String>,
    pub state: Option<EventState>,
    pub handles: Handles,
    pub target: Ulid,
}

#[cfg(test)]
mod tests {
    use assert2::check;

    use super::*;

    /// Every network is offered, Instagram's control hidden until the
    /// browser shows it can work there (js/social_share.js).
    #[test]
    fn every_network_is_offered_instagram_hidden_until_it_can_work() {
        let html = ShareLinks {
            url: "https://scistarter.org/projects/birds",
            text: "Birds",
            image: "https://example.org/birds.jpg",
            target_id: None,
            email: None,
            centered: false,
        }
        .render_once()
        .unwrap();
        check!(html.contains(r#"aria-label="Share on Instagram""#));
        check!(html.contains(r#"data-share-instagram hidden"#));
        // Instagram is handed the picture through the thumbnail service, as
        // another site's picture is shown (crate::thumbnail::shown).
        check!(html.contains(r#"data-share-image="https://thumbnail.scistarter.org/-link/"#));
        for network in ["Facebook", "X (Twitter)", "LinkedIn"] {
            check!(html.contains(&format!("Share on {network}")));
        }
    }

    /// The same values orrery's `share_version` test gives.
    #[test]
    fn the_version_is_the_change_time_in_base_36() {
        let at = |second| Timestamp::from_second(second).unwrap();
        check!(share_version(at(0)) == "0");
        check!(share_version(at(35)) == "z");
        check!(share_version(at(36)) == "10");
        check!(share_version(at(1_791_375_382)) == "tmje3a");
        check!(
            shared_url("https://scistarter.org/events/hike", Some(at(36)))
                == "https://scistarter.org/events/hike?v=10"
        );
        check!(
            shared_url("https://scistarter.org/events/hike", None)
                == "https://scistarter.org/events/hike"
        );
    }

    #[test]
    fn handles_are_what_was_entered_in_either_form() {
        let handles = Handles::of(
            "@birdcount",
            "https://www.instagram.com/bird.count/",
            "facebook.com/birdcount",
            "",
        );
        check!(handles.x.as_deref() == Some("birdcount"));
        check!(handles.instagram.as_deref() == Some("bird.count"));
        check!(handles.facebook.as_deref() == Some("https://facebook.com/birdcount"));
        check!(handles.linkedin == None);
        check!(
            handles.json()
                == r#"{"x":"birdcount","instagram":"bird.count","facebook":"https://facebook.com/birdcount"}"#
        );
        check!(Handles::of("", "", "", "").is_empty());
        // An address on another site names nobody on X.
        check!(Handles::of("https://example.org/me", "", "", "").x == None);
    }

    #[test]
    fn a_share_control_hands_the_widget_what_it_shares() {
        let html = ShareControl {
            kind: ShareKind::Event,
            url: "https://scistarter.org/events/hike?v=10".into(),
            name: "Beach \"Hike\"",
            description: "Walk the shore.".into(),
            image: "https://media.scistarter.org/hike.jpg",
            when: Some("Dec 20".into()),
            state: Some(EventState::Upcoming),
            handles: Handles::of("@birdcount", "", "", ""),
            target: Ulid::nil(),
        }
        .render_once()
        .unwrap();
        check!(html.contains(r#"<scistarter-share kind="event" url="https://scistarter.org/events/hike?v=10" name="Beach &quot;Hike&quot;" description="Walk the shore." image="https://media.scistarter.org/hike.jpg" when="Dec 20" state="upcoming" handles="{&quot;x&quot;:&quot;birdcount&quot;}" data-share-target="00000000000000000000000000">"#));
        check!(html.contains(
            r#"<button type="button" class="detail__link-action" aria-haspopup="dialog">"#
        ));

        let html = ShareControl {
            kind: ShareKind::Project,
            url: "https://scistarter.org/projects/birds".into(),
            name: "Birds",
            description: String::new(),
            image: "",
            when: None,
            state: None,
            handles: Handles::default(),
            target: Ulid::nil(),
        }
        .render_once()
        .unwrap();
        check!(!html.contains(" description="));
        check!(!html.contains(" image="));
        check!(!html.contains(" when="));
        check!(!html.contains(" state="));
        check!(!html.contains(" handles="));
    }

    #[test]
    fn shared_values_are_encoded_into_the_query() {
        let url = "https://scistarter.org/projects/a&b?c=d";

        check!(
            facebook_url(url)
                == "https://www.facebook.com/sharer/sharer.php?u=https%3A%2F%2Fscistarter.org%2Fprojects%2Fa%26b%3Fc%3Dd"
        );
        check!(
            twitter_url(url, "Me & you")
                == "https://twitter.com/intent/tweet?url=https%3A%2F%2Fscistarter.org%2Fprojects%2Fa%26b%3Fc%3Dd&text=Me%20%26%20you"
        );
        check!(
            email_url("Hi", "Line one\n\nLine two")
                == "mailto:?subject=Hi&body=Line%20one%0A%0ALine%20two"
        );
    }
}
