//! What kind of request reached a counted address.
//!
//! A go link counts the people who follow it and a page counts the people
//! who look at it, and plenty of requests are nobody doing either: a browser
//! loading the address speculatively in case it's wanted, an email client
//! fetching an image, a link checker, a crawler. Each request is classified
//! from its method and headers, by the rules and data in
//! `common/request-kinds.json`.
//!
//! That file is a verbatim copy of orrery's `shared/request-kinds.json`,
//! which orrery's Python and Rust read too, and whose `cases` every one of
//! them runs as its tests. Change it there and copy it here, never the other
//! way, so that a hit is the same kind whichever side counted it.

use serde::{Deserialize, Serialize};
use std::sync::LazyLock;

/// The classification rules. The file also holds prose and test cases,
/// which are not read here.
#[derive(Deserialize)]
struct Rules {
    purpose_headers: Vec<String>,
    click_methods: Vec<String>,
    embed_destinations: Vec<String>,
    page_destinations: Vec<String>,
    automated_agent_tokens: Vec<String>,
    agent_token_exceptions: Vec<String>,
}

const RULES_JSON: &str = include_str!("../request-kinds.json");

static RULES: LazyLock<Rules> = LazyLock::new(|| {
    serde_json::from_str(RULES_JSON)
        .expect("common/request-kinds.json should hold the classification rules")
});

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, strum::Display, strum::EnumString,
)]
#[serde(rename_all = "lowercase")]
#[strum(serialize_all = "lowercase")]
pub enum RequestKind {
    /// Somebody following a link or opening a page.
    Click,

    /// A browser loading speculatively, in case it's wanted.
    Prefetch,

    /// A request that only asks about the address: HEAD, say.
    Probe,

    /// The address loaded as a part of some page: an image in an email.
    Embed,

    /// A crawler, a link checker, a script.
    Automated,
}

/// What a request said about itself. A header it didn't send is `None`,
/// which is not the same as one it sent blank.
///
/// It is kept with what it was found to be, so that a better rule can be run
/// over it later.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Evidence {
    pub method: String,
    pub user_agent: Option<String>,
    /// The name, lowercase, of the first of the rules' purpose headers the
    /// request sent, and below it that header's value.
    pub purpose_header: Option<String>,
    pub purpose: Option<String>,
    pub sec_fetch_dest: Option<String>,
    pub sec_fetch_mode: Option<String>,
    pub sec_fetch_site: Option<String>,
    pub sec_fetch_user: Option<String>,
}

impl Evidence {
    /// The evidence of a request made with `method`, whose headers `header`
    /// looks up. It is asked for each header by its lowercase name, and is
    /// expected to find it whatever case the request gave it, as an
    /// `http::HeaderMap` does.
    pub fn of<'a>(method: &str, header: impl Fn(&str) -> Option<&'a [u8]>) -> Self {
        // Header values are bytes; Latin-1 reads every one of them, as
        // Django does.
        let text = |name: &str| {
            header(name).map(|value| value.iter().map(|&b| b as char).collect::<String>())
        };

        let purpose_header = RULES
            .purpose_headers
            .iter()
            .find(|name| header(name).is_some())
            .cloned();

        Evidence {
            method: method.to_ascii_uppercase(),
            user_agent: text("user-agent"),
            purpose: purpose_header.as_deref().and_then(text),
            purpose_header,
            sec_fetch_dest: text("sec-fetch-dest"),
            sec_fetch_mode: text("sec-fetch-mode"),
            sec_fetch_site: text("sec-fetch-site"),
            sec_fetch_user: text("sec-fetch-user"),
        }
    }

    /// The first rule that matches decides the kind.
    pub fn kind(&self) -> RequestKind {
        let rules = &*RULES;

        if self
            .purpose
            .as_deref()
            .is_some_and(|purpose| !purpose.trim().is_empty())
        {
            return RequestKind::Prefetch;
        }

        if !rules.click_methods.contains(&self.method) {
            return RequestKind::Probe;
        }

        let dest = self.sec_fetch_dest.as_deref().map(str::to_ascii_lowercase);
        if dest
            .as_ref()
            .is_some_and(|dest| rules.embed_destinations.contains(dest))
        {
            return RequestKind::Embed;
        }

        if is_automated(self.user_agent.as_deref()) {
            return RequestKind::Automated;
        }

        RequestKind::Click
    }

    /// Whether this was somebody looking at a page: a click that loads a
    /// document, rather than a fetch from a page's script. Whether what it
    /// was sent is the page, rather than some other form of it, is for the
    /// page to say.
    pub fn is_page_view(&self) -> bool {
        self.kind() == RequestKind::Click && self.is_for_a_page()
    }

    /// Whether the request is for a page to show, as a navigation is, rather
    /// than for something a page loads or fetches. A browser that predates
    /// `Sec-Fetch-Dest` sends none, which says nothing either way.
    pub fn is_for_a_page(&self) -> bool {
        self.sec_fetch_dest
            .as_deref()
            .is_none_or(|dest| RULES.page_destinations.contains(&dest.to_ascii_lowercase()))
    }

    /// Whether this is a report one of the site's own pages sent about
    /// itself, such as a beacon saying it was shown: a click, from the same
    /// origin or from a browser too old to say where it came from. Orrery's
    /// view beacon is held to the same rule.
    pub fn is_own_page_report(&self) -> bool {
        self.kind() == RequestKind::Click
            && self
                .sec_fetch_site
                .as_deref()
                .is_none_or(|site| site.eq_ignore_ascii_case("same-origin"))
    }
}

/// A request as it was found to be, with the evidence it was judged on.
///
/// The kind is the one acted on when the request was answered, which a
/// later change to the rules does not alter; the evidence is there to judge
/// it again by. The evidence is flattened, so that a log row holding one
/// keeps each header in a column of its own.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClassifiedRequest {
    pub kind: RequestKind,
    #[serde(flatten)]
    pub evidence: Evidence,
}

impl From<Evidence> for ClassifiedRequest {
    fn from(evidence: Evidence) -> Self {
        ClassifiedRequest {
            kind: evidence.kind(),
            evidence,
        }
    }
}

fn is_automated(user_agent: Option<&str>) -> bool {
    let Some(agent) = user_agent.filter(|agent| !agent.trim().is_empty()) else {
        return true;
    };

    let mut agent = agent.to_lowercase();
    for exception in &RULES.agent_token_exceptions {
        agent = agent.replace(exception.as_str(), "");
    }

    RULES
        .automated_agent_tokens
        .iter()
        .any(|token| agent.contains(token.as_str()))
}

#[cfg(test)]
mod tests {
    use assert2::check;
    use serde::Deserialize;
    use std::collections::BTreeMap;

    use super::{ClassifiedRequest, Evidence, RULES_JSON, RequestKind};

    /// The shared cases: a request, and what it should be found to be.
    #[derive(Deserialize)]
    struct Cases {
        cases: Vec<Case>,
    }

    #[derive(Deserialize)]
    struct Case {
        name: String,
        method: String,
        headers: BTreeMap<String, String>,
        kind: RequestKind,
        page_view: bool,
    }

    /// The evidence of a request with `headers`, looked up without regard to
    /// case, as an `http::HeaderMap` does.
    fn evidence(method: &str, headers: &[(&str, &str)]) -> Evidence {
        let headers: BTreeMap<String, &str> = headers
            .iter()
            .map(|(name, value)| (name.to_ascii_lowercase(), *value))
            .collect();

        Evidence::of(method, |name| {
            headers.get(name).map(|value| value.as_bytes())
        })
    }

    #[test]
    fn every_shared_case() {
        let shared: Cases = serde_json::from_str(RULES_JSON).unwrap();

        check!(!shared.cases.is_empty());

        for case in &shared.cases {
            let headers: Vec<(&str, &str)> = case
                .headers
                .iter()
                .map(|(name, value)| (name.as_str(), value.as_str()))
                .collect();
            let found = evidence(&case.method, &headers);

            check!(found.kind() == case.kind, "{}", case.name);
            check!(found.is_page_view() == case.page_view, "{}", case.name);
        }
    }

    #[test]
    fn a_header_not_sent_is_told_from_one_sent_blank() {
        check!(evidence("GET", &[]).user_agent == None);
        check!(evidence("GET", &[("user-agent", "")]).user_agent == Some(String::new()));
    }

    #[test]
    fn the_purpose_header_is_named() {
        let found = evidence("GET", &[("x-moz", "prefetch")]);

        check!(found.purpose_header.as_deref() == Some("x-moz"));
        check!(found.purpose.as_deref() == Some("prefetch"));
        check!(found.kind() == RequestKind::Prefetch);
    }

    #[test]
    fn header_bytes_are_read_as_latin_1() {
        let found = Evidence::of("GET", |name| {
            (name == "user-agent").then_some(b"caf\xe9".as_slice())
        });

        check!(found.user_agent.as_deref() == Some("café"));
    }

    const CHROME: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 \
        (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

    #[test]
    fn a_beacon_from_the_sites_own_page_is_its_own_report() {
        let found = evidence(
            "POST",
            &[("user-agent", CHROME), ("sec-fetch-site", "same-origin")],
        );

        check!(found.is_own_page_report());
    }

    #[test]
    fn a_browser_that_does_not_say_where_it_came_from_is_believed() {
        check!(evidence("POST", &[("user-agent", CHROME)]).is_own_page_report());
    }

    #[test]
    fn a_report_from_another_site_is_not_the_sites_own() {
        let found = evidence(
            "POST",
            &[("user-agent", CHROME), ("sec-fetch-site", "cross-site")],
        );

        check!(!found.is_own_page_report());
    }

    #[test]
    fn a_crawler_running_a_pages_script_is_not_its_report() {
        let found = evidence(
            "POST",
            &[
                ("user-agent", "Mozilla/5.0 (compatible; Googlebot/2.1)"),
                ("sec-fetch-site", "same-origin"),
            ],
        );

        check!(!found.is_own_page_report());
    }

    /// It crosses NATS in a message, as flexbuffers.
    #[test]
    fn a_classified_request_survives_flexbuffers() {
        let request = ClassifiedRequest::from(evidence(
            "GET",
            &[("user-agent", CHROME), ("sec-purpose", "prefetch")],
        ));

        let bytes = flexbuffers::to_vec(&request).unwrap();
        let back: ClassifiedRequest = flexbuffers::from_slice(&bytes).unwrap();

        check!(back == request);
        check!(back.kind == RequestKind::Prefetch);
    }

    /// In a log row the evidence sits beside the kind, a column apiece.
    #[test]
    fn a_classified_request_is_flat_in_json() {
        let request = ClassifiedRequest::from(evidence("HEAD", &[("user-agent", CHROME)]));

        let json = serde_json::to_value(&request).unwrap();

        check!(json["kind"] == "probe");
        check!(json["method"] == "HEAD");
        check!(json["user_agent"] == CHROME);
        check!(json["sec_fetch_dest"].is_null());
    }

    #[test]
    fn a_kind_reads_and_writes_as_its_lowercase_name() {
        check!(RequestKind::Click.to_string() == "click");
        check!(serde_json::to_string(&RequestKind::Automated).unwrap() == r#""automated""#);
        check!("prefetch".parse::<RequestKind>().unwrap() == RequestKind::Prefetch);
    }
}
