//! The event form's tests: what a new event's form asks and checks, and
//! what an edit keeps of the event as saved.

use std::collections::{BTreeMap, BTreeSet};

use assert2::check;
use common::message::user::UserEmailInfo;
use jiff::tz::TimeZone;
use sailfish::TemplateOnce;
use ulid::Ulid;

use super::{
    ADD_PATH, CheckAnswer, Editing, FormShell,
    build::{Original, Saved, build, contact_of_account, event_type_picks},
    check_reply,
    values::{EventForm, FormValues, InstanceValues, StoredRow},
};
use crate::{
    add::TagInput,
    audience::{
        DETAILS_LIMIT,
        form::AudienceChoices,
        tests::{bands, groups},
    },
    choice::{ChoiceList, ChoiceValue},
    component::{
        detail_page::{PublishStatus, name::NAME_LIMIT},
        floating_field::{FormError, FormErrors},
        image_field::{ImageField, ImageLayout, ImageUrlInput},
        location_picker::LocationPicker,
    },
    contact::ContactRole,
    event::{
        EventInstance,
        admission::Admission,
        all::EventAll,
        choice_checkboxes,
        location::SavedAddress,
        registration::Registration,
        repeat::{RepeatFrequency, Repetition},
    },
    project::location::{ANYWHERE, AT_AN_ADDRESS, IN_A_RANGE, LocationMode},
    rewrite::{Described, RewriteOffer},
};

/// serde_qs reads the event form's indexed date/time rows and its
/// enum-valued fields.
#[test]
fn the_form_reads_indexed_rows_and_enums() {
    let body = "name=Bioblitz&location_mode=online\
        &instances[0][begin_date]=2026-11-01&instances[0][begin_time]=10:00\
        &instances[0][timezone]=America/Chicago&instances[0][repeat_frequency]=weekly\
        &instances[1][begin_date]=2026-11-02&instances[1][begin_time]=11:00\
        &instances[1][timezone]=America/Chicago";
    let form: EventForm = serde_qs::Config::new(10, false)
        .deserialize_bytes(body.as_bytes())
        .unwrap();

    check!(form.name == "Bioblitz");
    check!(form.location_mode == Some(LocationMode::Online));
    check!(form.instances[0].repeat_frequency == RepeatFrequency::Weekly);
    check!(form.instances[1].repeat_frequency == RepeatFrequency::Once);
    check!(form.instances.len() == 2);
    check!(form.instances[1].begin_time == "11:00");
    check!(form.instances[0].stored == None);

    let body = "instances[0][stored]=2&instances[1][stored]=";
    let form: EventForm = serde_qs::Config::new(10, false)
        .deserialize_bytes(body.as_bytes())
        .unwrap();
    check!(form.instances[0].stored == Some(2));
    check!(form.instances[1].stored == None);
}

fn account(first_name: &str, last_name: &str) -> UserEmailInfo {
    UserEmailInfo {
        user_id: Ulid::new(),
        handle: "ada".to_string(),
        first_name: first_name.to_string(),
        last_name: last_name.to_string(),
        primary_email: "ada@example.org".to_string(),
        verified: true,
        badge_allowed: false,
        accept_emails: true,
        is_agent: false,
    }
}

#[test]
fn the_contact_is_the_account_adding_the_event() {
    let contact = contact_of_account(&account(" Ada ", "Lovelace "));
    check!(contact.role == ContactRole::ContactPerson);
    check!(contact.name.as_deref() == Some("Ada Lovelace"));
    check!(contact.email == "ada@example.org");
    check!(contact.url == None);

    check!(contact_of_account(&account("Ada", "")).name.as_deref() == Some("Ada"));
    // An account with no name is known by its email address.
    check!(contact_of_account(&account(" ", "")).name.as_deref() == Some("ada@example.org"));
}

#[test]
fn the_form_asks_for_no_contact() {
    let html = event_form(fresh_event(), None);
    check!(!html.contains("contact_"));
    check!(submit_event(&[]).unwrap().contacts.is_empty());
}

#[test]
fn an_online_event_has_no_location_note() {
    let note = ("location_description", "Meet at the north entrance");

    let online = submit_event(&[note]).unwrap();
    check!(online.location_description == "");

    let in_person = submit_event(&[
        ("location_mode", "in_person"),
        ("address", "1 Main St"),
        note,
    ])
    .unwrap();
    check!(in_person.location_description == "Meet at the north entrance");

    let anywhere = submit_event(&[("location_mode", "anywhere"), note]).unwrap();
    check!(anywhere.location_description == "Meet at the north entrance");
}

#[test]
fn words_left_in_the_place_search_are_not_an_address() {
    let in_person = [("location_mode", "in_person"), ("url", "")];

    let refused = submit_event(&in_person).unwrap_err();
    check!(refused.is_about("address"));
    check!(refused.message == "Enter the address or city where the event takes place.");

    let mut typed = in_person.to_vec();
    typed.push(("place_query", "Shedd Aquarium loading dock"));
    let refused = submit_event(&typed).unwrap_err();
    check!(refused.is_about("address"));
    check!(
        refused.message == "Choose a place from the list, or use what you typed as the venue name."
    );

    // Used as the venue name, the words still want the venue's address.
    typed.push(("location_name", "Shedd Aquarium loading dock"));
    let refused = submit_event(&typed).unwrap_err();
    check!(refused.is_about("address"));
    check!(refused.message == "Add the venue\u{2019}s city or street address.");

    typed.push(("city", "Chicago"));
    let event = submit_event(&typed).unwrap();
    check!(event.location_name == "Shedd Aquarium loading dock");
    check!(event.city == "Chicago");
}

/// A place picked, whose street and city were then taken out, is no
/// address, and says what would make it one.
#[test]
fn a_place_picked_without_its_street_or_city_still_wants_one() {
    let picked = [
        ("location_mode", "in_person"),
        ("url", ""),
        ("state", "New York"),
        ("latitude", "40.96"),
        ("longitude", "-72.8"),
    ];
    let refused = submit_event(&picked).unwrap_err();
    check!(refused.is_about("address"));
    check!(refused.is_about("city"));
    check!(refused.message == "Add the venue\u{2019}s city or street address.");
}

#[test]
fn an_in_person_event_is_held_at_its_address() {
    let in_person = [("location_mode", "in_person"), ("url", "")];

    let placeless = submit_event(&in_person).unwrap_err();
    check!(placeless.is_about("address"));

    let event = submit_event(&[&in_person[..], &[("city", "Chicago")]].concat()).unwrap();
    check!(!event.entirely_online);
    check!(!event.also_online);
    check!(event.city == "Chicago");
    check!(event.url.is_empty());
}

#[test]
fn a_virtual_event_says_how_people_join() {
    let nothing = [
        ("url", ""),
        ("registration", "optional"),
        ("ticket_url", ""),
    ];
    let refused = submit_event(&nothing).unwrap_err();
    check!(refused.is_told_under("url"));
    check!(refused.is_about("ticket_url"));
    check!(
        refused.message
            == "Add the event\u{2019}s webpage or registration link, where people learn how to join."
    );

    for (field, value) in [
        ("url", "https://example.org/bioblitz"),
        ("ticket_url", "https://example.org/register"),
    ] {
        let mut changes = nothing.to_vec();
        changes.retain(|(name, _)| *name != field);
        changes.push((field, value));
        check!(submit_event(&changes).is_ok(), "{field}");
    }

    // An event held somewhere is joined there.
    check!(submit_event(&[&nothing[..], &[("location_mode", "anywhere")]].concat()).is_ok());
}

#[test]
fn a_new_event_needs_a_cover_image() {
    let refused = submit_event(&[(ImageUrlInput::NAME, " ")]).unwrap_err();
    check!(refused.is_about(ImageUrlInput::NAME));
    check!(refused.message == "Add a cover image for your event.");

    let html = event_form(fresh_event(), Some(refused));
    let upload = &html[html.find(r#"<input type="file""#).unwrap()..];
    let upload = &upload[..upload.find('>').unwrap()];
    check!(upload.contains(r#"aria-invalid="true""#), "{upload}");
}

#[test]
fn admission_is_free_or_paid_or_a_donation_kept() {
    let refused = submit_event(&[("admission", "")]).unwrap_err();
    check!(refused.is_about("admission"));
    check!(refused.message == "Choose whether admission is free or paid.");

    // A free event has no price, whatever was left typed.
    let free = submit_event(&[("cost", "$10")]).unwrap();
    check!(free.admission == Some(Admission::Free));
    check!(free.cost.is_empty());

    let refused = submit_event(&[("admission", "paid"), ("cost", " ")]).unwrap_err();
    check!(refused.is_about("cost"));
    check!(refused.message == "Enter the admission price.");
    let paid = submit_event(&[("admission", "paid"), ("cost", " $10 per person ")]).unwrap();
    check!(paid.admission == Some(Admission::Paid));
    check!(paid.cost == "$10 per person");

    // The donation, kept, is up to the organizer to suggest.
    let donation = submit_event(&[("admission", "donation")]).unwrap();
    check!(donation.admission == Some(Admission::Donation));
    check!(donation.cost.is_empty());
}

#[test]
fn registration_asks_its_link() {
    let refused = submit_event(&[("registration", "required"), ("ticket_url", " ")]).unwrap_err();
    check!(refused.is_about("ticket_url"));
    check!(refused.message == "Add the link where people register.");

    let link = ("ticket_url", "https://example.org/register");
    let required = submit_event(&[link, ("registration", "required")]).unwrap();
    check!(required.registration == Some(Registration::Required));
    check!(required.ticket_url == "https://example.org/register");
    check!(required.ticketing_begins == None);

    // Nobody registers for an event that needs none, so it isn't asked for a
    // link.
    let none = submit_event(&[link, ("registration", "none")]).unwrap();
    check!(none.registration == Some(Registration::NotNeeded));
    check!(none.ticket_url.is_empty());
}

/// The form doesn't ask when registration opens, as orrery's no longer does:
/// an opening an event was saved with (through the API, or from orrery) is
/// left as it is.
#[test]
fn an_opening_date_the_form_does_not_ask_is_kept() {
    let mut original = saved_event(
        &[
            ("registration", "required"),
            ("ticket_url", "https://example.org/register"),
        ],
        &["2099-11-01T15:00:00Z"],
    );
    let Original::Saved(saved) = &mut original else {
        panic!("the event is saved");
    };
    let opens =
        common::timestring::TimeString::try_from("2099-10-01T14:00:00Z".to_string()).unwrap();
    saved.event.ticketing_begins = Some(opens.clone());

    let form = event_form_submitted(&[
        ("registration", "none"),
        ("ticket_url", "https://example.org/register"),
    ]);
    let kept = build(&form, &original, false, &audience()).unwrap();
    check!(kept.ticketing_begins == Some(opens));
}

#[test]
fn a_registration_link_no_longer_asked_is_kept_unless_cleared() {
    let saved = saved_event(
        &[
            ("registration", "optional"),
            ("ticket_url", "https://example.org/register"),
        ],
        &["2099-11-01T15:00:00Z"],
    );
    let link = |registration: &str, typed: &str| {
        submit_edit(
            &saved,
            &[
                ("registration".to_string(), registration),
                ("ticket_url".to_string(), typed),
            ],
        )
        .unwrap()
        .ticket_url
    };
    for unasked in ["", "none"] {
        check!(link(unasked, "https://example.org/register") == "https://example.org/register");
        check!(link(unasked, "not a link") == "https://example.org/register");
        check!(link(unasked, "").is_empty());
    }
    check!(link("optional", "https://example.org/new") == "https://example.org/new");
}

#[test]
fn hybrid_is_no_longer_a_mode() {
    let body = "location_mode=hybrid";
    let form: Result<EventForm, _> =
        serde_qs::Config::new(10, false).deserialize_bytes(body.as_bytes());
    check!(form.is_err());
}

/// The lists who an event is for is chosen from.
fn audience() -> AudienceChoices {
    AudienceChoices {
        bands: bands(),
        groups: groups(),
        offer_groups: crate::audience::form::OFFER_GROUPS,
    }
}

#[test]
fn more_about_who_its_for_is_kept_only_for_specific_audiences() {
    // Open to everyone, what the hidden field holds isn't saved.
    let event = submit_event(&[("limited_to", "  Members only, others welcome ")]).unwrap();
    check!(!event.specific_audience);
    check!(event.limited_to.is_empty());
    check!(event.audience.len() == 7);
    check!(event.audience_groups.is_empty());

    // The audiences aren't offered to choose (`OFFER_GROUPS`), so one sent
    // anyway isn't saved; nor are ages, which aren't asked.
    let event = submit_event(&[
        ("limited", "limited"),
        ("audience_groups[]", "girl-scouts"),
        ("ages", "chosen"),
        ("audience[]", "ages-6-9"),
        ("limited_to", "Scouts and their families"),
    ])
    .unwrap();
    check!(event.specific_audience);
    check!(event.audience_groups.is_empty());
    check!(event.limited_to == "Scouts and their families");
    check!(event.audience.is_empty());
}

#[test]
fn the_audiences_are_kept_only_for_an_event_for_them() {
    let event = submit_event(&[("audience_groups[]", "girl-scouts")]).unwrap();
    check!(!event.specific_audience);
    check!(event.audience_groups.is_empty());
}

#[test]
fn specific_audiences_are_described_briefly() {
    // The audiences aren't offered to choose (`OFFER_GROUPS`), so they're
    // described, and one sent anyway doesn't describe them.
    for groups in [None, Some("girl-scouts")] {
        let mut fields = vec![("limited", "limited")];
        fields.extend(groups.map(|group| ("audience_groups[]", group)));
        let refused = submit_event(&fields).unwrap_err();
        check!(refused.is_about("limited_to"));
        check!(refused.message == "Describe who the event is for.");
    }

    let event = submit_event(&[
        ("limited", "limited"),
        ("limited_to", "Library cardholders"),
    ])
    .unwrap();
    check!(event.specific_audience);

    let at_limit = "é".repeat(DETAILS_LIMIT);
    let event = submit_event(&[("limited", "limited"), ("limited_to", &at_limit)]).unwrap();
    check!(event.limited_to == at_limit);

    let over = format!("{at_limit}!");
    let refused = submit_event(&[("limited", "limited"), ("limited_to", &over)]).unwrap_err();
    check!(refused.is_about("limited_to"));
    check!(refused.message == "Shorten this to 140 characters or fewer.");
}

/// An event's ages aren't asked (`ages_asked`): for specific audiences,
/// those it was saved with are kept as they are; open to everyone, it's for
/// all of them.
#[test]
fn an_events_ages_arent_asked_but_open_to_everyone_is_every_age() {
    let teens = submit_event(&[("limited", "limited"), ("limited_to", "Teens")]).unwrap();
    check!(teens.audience.is_empty());

    let mut original = saved_event(&[], &["2099-11-01T15:00:00Z"]);
    let Original::Saved(saved) = &mut original else {
        unreachable!()
    };
    let adults: BTreeSet<String> = bands().from(18).into_iter().collect();
    saved.event.specific_audience = true;
    saved.event.limited_to = "Adults".into();
    saved.event.audience = adults.clone();
    let edited = |changes: &[(&str, &str)]| {
        let changes = changes
            .iter()
            .map(|(name, value)| (name.to_string(), *value))
            .collect::<Vec<_>>();
        submit_edit(&original, &changes).unwrap()
    };
    let kept = edited(&[
        ("limited", "limited"),
        ("limited_to", "Adults and teens"),
        ("ages", "13"),
    ]);
    check!(kept.limited_to == "Adults and teens");
    check!(kept.audience == adults);

    // Open to everyone, it's for all ages, whatever a hidden question sent.
    for ages in ["", "13", "chosen"] {
        let event = edited(&[("limited", "everyone"), ("ages", ages)]);
        check!(event.audience == bands().all().into_iter().collect::<BTreeSet<_>>());
    }
}

/// What a new event's form shows: one date, not repeating.
fn fresh_event() -> FormValues {
    FormValues {
        instances: vec![InstanceValues::default()],
        ..Default::default()
    }
}

/// The account a new form's draft is kept for in these tests.
const DRAFT_OWNER: &str = "01M9KVC3XT4G236WKWB3689EVM";

/// A new event's form, showing `values` and refused over `error`.
fn new_event_form(values: FormValues, error: Option<FormError>) -> FormShell {
    let errors = FormErrors::from(error);
    let image_problem = errors.described_by(ImageUrlInput::NAME);
    FormShell {
        editing: None,
        errors: errors.clone(),
        values,
        exchange: None,
        publishes: false,
        discover: vec![
            choice_checkboxes(
                "topics",
                ChoiceList::Topic,
                vec![ChoiceValue::sample(
                    ChoiceList::Topic,
                    "birds",
                    "Birds",
                    None,
                )],
                &[],
            )
            .errors(&errors),
        ],
        tags: TagInput {
            value: String::new(),
            help: crate::add::words::tags_help(crate::rewrite::Described::Event),
        },
        same_name: crate::add::same_name::SameNameHolder::none(crate::rewrite::Described::Event),
        audience: audience(),
        saved_audience: None,
        location: LocationPicker::build("online", "", "", "", "", "", "", "", "", "", "", "")
            .for_events()
            .errors(&errors),
        image: ImageField {
            label: "Image link (instead of uploading)".to_string(),
            value: String::new(),
            credit: Some(String::new()),
            layout: ImageLayout::Cover,
            heading: Some("Event cover image"),
            required: true,
            problem: image_problem,
            errors: Some(errors.clone()),
            link: true,
            saved: None,
        },
        just_saved: false,
        restored: false,
        draft_owner: Some(DRAFT_OWNER.parse().unwrap()),
        kept_admission: None,
        rewrite: RewriteOffer::new(Described::Event, "event-description"),
        action: ADD_PATH.to_string(),
    }
}

/// [`new_event_form`], rendered.
fn event_form(values: FormValues, error: Option<FormError>) -> String {
    new_event_form(values, error).render_once().unwrap()
}

#[test]
fn the_sections_come_in_orrerys_order() {
    let html = event_form(fresh_event(), None);
    let at = |text: &str| html.find(text).unwrap();
    let order = [
        "Event name",
        "<span>When and where</span></h2>",
        "Start date",
        "How will people attend?",
        "<span>Event links &amp; registration</span></h2>",
        "Event webpage",
        "Is registration required?",
        "Registration link",
        "<span>Event details</span></h2>",
        "Event cover image",
        "Event description",
        "Host organization",
        ">Who can participate?<span",
        "Audience details",
        ">Admission<span",
        "<span>Help people discover your event</span></h2>",
        "<legend>Topics<span",
        "Press Enter or type a comma",
        r#"class="add-subsection-title">Social media</h3>"#,
        "<span>Related projects and events</span></h2>",
        r#"<span class="pill-label">Related projects</span>"#,
        "Part of a larger event",
        "Once you submit your event, SciStarter staff will review it",
        "Submit event for review",
    ];
    for pair in order.windows(2) {
        check!(at(pair[0]) < at(pair[1]), "{} before {}", pair[0], pair[1]);
    }
    // Orrery's form asks the larger event again, at Darlene's request, with
    // the projects related to it.
    check!(html.contains(r#"data-related="projects" data-problem-holder"#));
    check!(html.contains(
        "Help attendees get involved in citizen science by linking projects related to your event."
    ));
    check!(html.contains(r#"placeholder="Search SciStarter projects""#));
    check!(html.contains(r#"placeholder="Search SciStarter events""#));
    check!(html.contains("/add/related?kind=project&amp;picker=projects&amp;not="));
    check!(html.contains(r#"data-related="part_of" data-single data-problem-holder"#));
    check!(html.contains("/add/related?kind=event&amp;picker=part_of&amp;not="));
    check!(html.contains(
        "If your event belongs to a campaign, series or festival on SciStarter, pick it."
    ));
}

#[test]
fn each_section_heading_leads_with_its_icon() {
    let html = event_form(fresh_event(), None);
    check!(html.matches(r#"<h2 id="add-section-"#).count() == 7);
    check!(
        html.matches(r#"class="add-section-title"><svg class="line-icon add-section-icon""#)
            .count()
            == 7
    );
}

#[test]
fn who_its_for_is_asked_without_a_list_of_audiences() {
    let html = event_form(fresh_event(), None);
    check!(html.contains(r#"name="limited" value="everyone" checked>"#));
    check!(html.contains("<span>Open to everyone</span>"));
    check!(html.contains("<span>For a specific audience</span>"));
    // The audiences aren't offered to choose (`OFFER_GROUPS`).
    check!(!html.contains("Which audiences?"));
    check!(!html.contains("audience_groups"));
    // Who is asked only of an event for a specific audience, and its ages
    // aren't asked at all (`ages_asked`), so the help leaves nothing to a
    // question below.
    check!(html.contains("Audience details"));
    check!(html.contains(
        r#"<p id="limited-to-help" class="field-help">Say who can take part. Include any professional roles, membership requirements, or age limits.</p>"#
    ));
    check!(html.contains(r#"<div class="field-group" data-when="limited">"#));
    check!(!html.contains("audience-ages"));
    check!(!html.contains("What ages is this event suitable for?"));
    check!(!html.contains(r#"name="ages""#));
}

#[test]
fn a_problem_with_who_its_for_is_told_under_it() {
    let refused = submit_event(&[("limited", "limited")]).unwrap_err();
    let mut values = fresh_event();
    values.audience.specific = true;
    let html = event_form(values, Some(refused));
    check!(html.contains(r#"name="limited" value="limited" checked>"#));
    let field = &html[html.find(r#"id="limited-to""#).unwrap()..];
    let field = &field[..field.find('>').unwrap()];
    check!(field.contains(r#"aria-invalid="true""#), "{field}");
}

#[test]
fn each_question_is_a_list_of_radio_buttons() {
    let html = event_form(FormValues::default(), None);
    check!(!html.contains("toggle-option"));
    // How people attend, where an in-person event takes place,
    // registration, admission, and who can participate.
    check!(html.matches(r#"<div class="radio-options">"#).count() == 5);
    check!(html.contains(r#"<label class="radio-option">"#));
}

#[test]
fn each_answer_asks_its_own_fields() {
    let mut form = new_event_form(
        FormValues {
            admission: Some(Admission::Donation),
            registration: Some(Registration::NotNeeded),
            ..fresh_event()
        },
        None,
    );
    form.kept_admission = Some(Admission::Donation);
    let html = form.render_once().unwrap();
    let opening_tag = |marker: &str| {
        let at = html.find(marker).unwrap();
        html[at..at + html[at..].find('>').unwrap()].to_string()
    };
    check!(opening_tag(r#"data-cost-for="paid""#).ends_with("hidden disabled"));
    check!(!opening_tag(r#"data-cost-for="donation""#).contains("disabled"));
    check!(opening_tag(r#"<div class="field-group" data-registers"#).ends_with(" hidden"));
    // When registration opens isn't asked.
    check!(!html.contains("ticketing_"));
    check!(html.contains(">Suggested donation amount</span>"));

    // The registration link shows once people must or may register.
    let shown = |registration| {
        let html = event_form(
            FormValues {
                registration,
                ..fresh_event()
            },
            None,
        );
        html.match_indices("data-registers")
            .filter(|(at, _)| !html[*at..*at + html[*at..].find('>').unwrap()].contains("hidden"))
            .count()
    };
    check!(shown(Some(Registration::Required)) == 1);
    check!(shown(Some(Registration::Optional)) == 1);
    check!(shown(Some(Registration::NotNeeded)) == 0);
    check!(shown(None) == 0);

    // The registration link carries no `required` of its own: when it's
    // required is its asterisk's (`data-required-when`), which the
    // stylesheet shows and js/detail-form.js marks `aria-required`.
    let link_required = |registration| {
        let html = event_form(
            FormValues {
                registration,
                ..fresh_event()
            },
            None,
        );
        let at = html.find(r#"name="ticket_url""#).unwrap();
        html[at..at + html[at..].find('>').unwrap()].contains(" required")
    };
    check!(!link_required(Some(Registration::Required)));
    check!(!link_required(Some(Registration::Optional)));
    check!(!link_required(None));
    check!(event_form(fresh_event(), None).contains(
        r#"<span class="pill-required" aria-hidden="true" data-required-when="ticket-url"> *</span>"#
    ));
}

#[test]
fn the_virtual_guidance_shows_for_a_virtual_event() {
    let guidance = |mode: &str| {
        let html = event_form(
            FormValues {
                location_mode: mode.to_string(),
                ..fresh_event()
            },
            None,
        );
        let at = html.find("data-online-only").unwrap();
        html[at..at + html[at..].find('>').unwrap()].contains("hidden")
    };
    check!(!guidance("online"));
    check!(guidance("in_person"));
}

#[test]
fn repetition_is_offered_under_every_date() {
    let mut values = fresh_event();
    values.instances.push(InstanceValues {
        repetition: Repetition {
            frequency: RepeatFrequency::Weekly,
            until: "2099-11-15".to_string(),
        },
        ..Default::default()
    });
    let html = event_form(values, None);
    check!(html.matches("data-repeat-toggle").count() == 2);
    check!(html.matches("Add an end time").count() == 2);
    // Put away until it's asked for, unless the date repeats already.
    let first = html.find(r#"name="instances[1][begin_date]""#).unwrap();
    check!(html[..first].contains(r#"data-repeat-toggle >"#));
    check!(html[..first].contains(r#"data-repeat hidden"#));
    check!(html[first..].contains(r#"data-repeat-toggle hidden"#));
    check!(!html[first..].contains(r#"data-repeat hidden"#));
    check!(html[first..].contains(r#"<option value="weekly" selected>Weekly"#));
    check!(html[first..].contains(r#"value="2099-11-15""#));
    check!(html[first..].contains(r#"id="instances[1]-repeat-help""#));
}

#[test]
fn the_zone_is_the_right_half_of_the_start_time() {
    let html = event_form(fresh_event(), None);
    let pair = html.find(r#"<div class="time-zone">"#).unwrap();
    let time = html.find("Start time").unwrap();
    let zone = html.find(r#"name="instances[0][timezone]""#).unwrap();
    check!(pair < time && time < zone);
    check!(!html.contains("tz-chip"));
}

#[test]
fn a_refused_topic_choice_is_marked() {
    let refused = FormError::at("topics", "Choose no more than 3 topics.");
    let topics = |errors: FormErrors| {
        choice_checkboxes(
            "topics",
            ChoiceList::Topic,
            vec![ChoiceValue::sample(
                ChoiceList::Topic,
                "birds",
                "Birds",
                None,
            )],
            &[],
        )
        .errors(&errors)
        .render_once()
        .unwrap()
    };
    let html = topics(refused.into());
    check!(html.contains(r#"name="topics[]" value="birds" aria-invalid="true">"#));
    check!(html.contains(r#"aria-describedby="topics-problem topics-help""#));
    check!(!topics(FormErrors::new()).contains("aria-invalid"));
}

/// Check a new event's submission: an online event that passes every
/// check, with the fields in `changes` set as given (an empty value
/// leaves one unanswered). Refused, it is refused for the one problem
/// the changes make.
fn submit_event(changes: &[(&str, &str)]) -> Result<EventAll, FormError> {
    submit_event_with_problems(changes).map_err(|errors| {
        let told = errors
            .iter()
            .map(|e| e.message.as_str())
            .collect::<Vec<_>>();
        assert!(told.len() == 1, "{told:?}");
        errors.first().unwrap().clone()
    })
}

/// [`submit_event`], refused for every problem the changes make.
fn submit_event_with_problems(changes: &[(&str, &str)]) -> Result<EventAll, FormErrors> {
    build(
        &event_form_submitted(changes),
        &Original::New,
        false,
        &audience(),
    )
}

/// As orrery's event form does, every problem is told, in the order of
/// the page, and a check left meaningless by one is passed over: a date
/// refused is a date given, and repeats nothing.
#[test]
fn every_problem_is_told_in_the_pages_order() {
    let refused = submit_event_with_problems(&[
        ("admission", ""),
        ("name", " "),
        ("instances[0][begin_time]", ""),
        ("instances[0][repeat_frequency]", "weekly"),
        ("description", ""),
        ("location_mode", ""),
    ])
    .unwrap_err();
    let fields = [
        "name",
        "instances[0][begin_time]",
        "location_mode",
        "description",
        "admission",
    ];
    check!(refused.len() == fields.len());
    for (error, field) in refused.iter().zip(fields) {
        check!(error.is_about(field), "{}", error.message);
    }
}

/// A new event's submission, otherwise complete, with the fields in
/// `changes` set as given.
fn event_form_submitted(changes: &[(&str, &str)]) -> EventForm {
    let mut fields = vec![
        ("name", "Bioblitz".to_string()),
        (
            ImageUrlInput::NAME,
            "https://example.org/bioblitz.jpg".to_string(),
        ),
        ("description", "Count bugs".to_string()),
        ("location_mode", "online".to_string()),
        ("url", "https://example.org/bioblitz".to_string()),
        ("admission", "free".to_string()),
        ("topics[]", "birds".to_string()),
        ("ages", "all".to_string()),
        ("instances[0][begin_date]", "2099-11-01".to_string()),
        ("instances[0][begin_time]", "10:00".to_string()),
        ("instances[0][timezone]", "America/Chicago".to_string()),
    ];
    for (name, value) in changes {
        match fields.iter_mut().find(|(field, _)| field == name) {
            Some((_, old)) => *old = value.to_string(),
            None => fields.push((name, value.to_string())),
        }
    }

    let body = fields
        .iter()
        .map(|(name, value)| format!("{name}={}", urlencoding::encode(value)))
        .collect::<Vec<_>>()
        .join("&");
    serde_qs::Config::new(10, false)
        .deserialize_bytes(body.as_bytes())
        .unwrap()
}

#[test]
fn every_link_must_be_a_whole_web_address() {
    for (field, value) in [
        ("url", "https:example.org/bioblitz"),
        ("url", "https://example"),
        (ImageUrlInput::NAME, "example.org/photo.jpg"),
        (ImageUrlInput::NAME, "/-uploaded/photo.jpg"),
        ("ticket_url", "tickets.example.org"),
    ] {
        let refused = submit_event(&[("registration", "optional"), (field, value)]).unwrap_err();
        check!(refused.is_about(field), "{value}");
    }

    let refused = submit_event(&[
        ("registration", "optional"),
        ("ticket_url", "https:tickets"),
    ])
    .unwrap_err();
    check!(
        refused.message
            == "Enter the registration page\u{2019}s whole address, such as https://example.org/register."
    );

    let uploaded = format!("{}/{}", crate::upload::storage::UNTRACKED_PATH, Ulid::new());
    let event = submit_event(&[
        (ImageUrlInput::NAME, &uploaded),
        ("registration", "optional"),
        ("ticket_url", " https://example.org/tickets "),
    ])
    .unwrap();
    check!(event.image == uploaded);
    check!(event.ticket_url == "https://example.org/tickets");
}

#[test]
fn checks_come_in_orrerys_order() {
    // The name, then the dates, then the webpage's shape, then the
    // audience, then admission, then the topics, in the form's order.
    let changes = [
        ("limited", "limited"),
        ("topics[]", ""),
        ("admission", ""),
        ("url", "example.org"),
        ("instances[0][repeat_frequency]", "weekly"),
        ("name", " "),
    ];
    let fields = [
        "name",
        "instances[0][repeat_until]",
        "url",
        "limited_to",
        "admission",
        "topics",
    ];
    let refused = submit_event_with_problems(&changes).unwrap_err();
    check!(refused.len() == fields.len());
    for (error, field) in refused.iter().zip(fields) {
        check!(error.is_about(field), "{}", error.message);
    }
}

#[test]
fn a_new_event_picks_at_least_one_topic_and_at_most_three() {
    let refused = submit_event(&[("topics[]", "")]).unwrap_err();
    check!(refused.is_about("topics"));
    check!(refused.message == "Choose at least one topic.");

    check!(submit_event(&[]).is_ok());

    let mut form = event_form_submitted(&[]);
    form.topics = ["a", "b", "c", "d"].map(String::from).to_vec();
    let refused = build(&form, &Original::New, false, &audience()).unwrap_err();
    check!(refused.is_about("topics"));
    check!(refused.first().unwrap().message == "Choose no more than 3 topics.");
}

#[test]
fn a_name_is_held_to_the_limit_unless_kept_as_saved() {
    let longest = "é".repeat(NAME_LIMIT);
    let longer = "é".repeat(NAME_LIMIT + 1);
    check!(submit_event(&[("name", &longest)]).unwrap().name == longest);
    let refused = submit_event(&[("name", &longer)]).unwrap_err();
    check!(refused.is_about("name"));
    check!(refused.message == "Shorten the name to 80 characters or fewer.");

    // An event saved with a longer name, as an import may have made it,
    // keeps it through an edit, but not a change to it.
    let original = match saved_event(&[], &["2099-11-01T16:00:00Z"]) {
        Original::Saved(mut saved) => {
            saved.event.name = longer.clone();
            Original::Saved(saved)
        }
        Original::New => unreachable!(),
    };
    check!(submit_edit(&original, &[("name".to_string(), longer.as_str())]).is_ok());
    let changed = format!("{longer}!");
    let refused = submit_edit(&original, &[("name".to_string(), changed.as_str())]).unwrap_err();
    check!(refused.is_about("name"));
}

#[test]
fn a_repeating_date_needs_a_date_to_repeat_until() {
    let refused = submit_event(&[("instances[0][repeat_frequency]", "weekly")]).unwrap_err();
    check!(refused.is_about("instances[0][repeat_until]"));
    check!(refused.message == "Choose the date it repeats until.");

    let event = submit_event(&[
        ("instances[0][repeat_frequency]", "weekly"),
        ("instances[0][repeat_until]", "2099-11-15"),
    ])
    .unwrap();
    check!(event.instances.len() == 3);

    // Never repeating, a stray date is ignored.
    let event = submit_event(&[("instances[0][repeat_until]", "2099-11-15")]).unwrap();
    check!(event.instances.len() == 1);
}

#[test]
fn a_date_repeats_until_a_later_date() {
    for until in ["2099-10-31", "2099-11-01"] {
        let refused = submit_event(&[
            ("instances[0][repeat_frequency]", "weekly"),
            ("instances[0][repeat_until]", until),
        ])
        .unwrap_err();
        check!(refused.is_about("instances[0][repeat_until]"));
        check!(
            refused.message == "Choose a \u{201c}repeat until\u{201d} date after the start date."
        );
    }
    let event = submit_event(&[
        ("instances[0][repeat_frequency]", "weekly"),
        ("instances[0][repeat_until]", "2099-11-08"),
    ])
    .unwrap();
    check!(event.instances.len() == 2);
}

#[test]
fn each_date_repeats_on_its_own() {
    // A Monday-to-Tuesday span every 2 weeks, and a Thursday that
    // doesn't repeat (Roland's case).
    let event = submit_event(&[
        ("instances[0][begin_date]", "2099-11-02"),
        ("instances[0][has_end]", "on"),
        ("instances[0][end_date]", "2099-11-03"),
        ("instances[0][end_time]", "16:00"),
        ("instances[0][repeat_frequency]", "biweekly"),
        ("instances[0][repeat_until]", "2099-11-30"),
        ("instances[1][begin_date]", "2099-11-05"),
        ("instances[1][begin_time]", "10:00"),
        ("instances[1][timezone]", "America/Chicago"),
        ("instances[1][repeat_until]", "2099-11-30"),
    ])
    .unwrap();
    let begins = event
        .instances
        .iter()
        .map(|instance| instance.begin.to_string())
        .collect::<Vec<_>>();
    check!(
        begins
            == [
                "2099-11-02T16:00:00Z",
                "2099-11-16T16:00:00Z",
                "2099-11-30T16:00:00Z",
                "2099-11-05T16:00:00Z",
            ]
    );
    check!(&*event.instances[2].end == "2099-12-01T22:00:00Z");

    // The refusal marks the row that repeats without a date to stop.
    let refused = submit_event(&[
        ("instances[1][begin_date]", "2099-11-05"),
        ("instances[1][begin_time]", "10:00"),
        ("instances[1][timezone]", "America/Chicago"),
        ("instances[1][repeat_frequency]", "weekly"),
    ])
    .unwrap_err();
    check!(refused.is_about("instances[1][repeat_until]"));
}

#[test]
fn the_add_form_asks_nothing_about_facebook() {
    use crate::event::facebook::FacebookEvent;

    let event = submit_event(&[]).unwrap();
    check!(event.facebook_event == FacebookEvent::Unanswered);
}

#[test]
fn an_event_held_anywhere_has_no_place() {
    let event = submit_event(&[
        ("location_mode", "anywhere"),
        ("url", ""),
        ("city", "Chicago"),
        ("latitude", "41.88"),
        ("longitude", "-87.63"),
        ("regions", "x"),
    ])
    .unwrap();
    check!(event.location_type == ANYWHERE);
    check!(!event.entirely_online);
    check!(!event.also_online);
    check!(event.url.is_empty());
    check!(event.city.is_empty());
    check!(event.point.is_none());
    check!(event.regions.is_none());
}

#[test]
fn each_mode_has_orrerys_location_type() {
    let at_address = |mode| vec![("location_mode", mode), ("city", "Chicago")];
    for (changes, location_type) in [
        (vec![], ANYWHERE),
        (at_address("in_person"), AT_AN_ADDRESS),
        (
            vec![
                ("location_mode", "region"),
                ("location_description", "The Midwest"),
            ],
            IN_A_RANGE,
        ),
    ] {
        let event = submit_event(&changes).unwrap();
        check!(event.location_type == location_type, "{changes:?}");
    }
}

/// The event types saved for an event in `mode` with BioBlitz, Library and
/// City Nature Challenge ticked.
fn types_ticked_in(mode: &str) -> BTreeMap<ChoiceList, BTreeSet<String>> {
    let body = format!(
        "location_mode={mode}&formats[]=bioblitz&venue=library\
         &programs[]=city-nature-challenge"
    );
    let form: EventForm = serde_qs::Config::new(10, false)
        .deserialize_bytes(body.as_bytes())
        .unwrap();
    event_type_picks(&form)
}

fn saved(picks: &BTreeMap<ChoiceList, BTreeSet<String>>, list: ChoiceList) -> Vec<&str> {
    picks
        .get(&list)
        .into_iter()
        .flatten()
        .map(String::as_str)
        .collect()
}

/// Where an event is held is its location's to say: no type is added for
/// an online one, and a kind of venue is kept only at an address.
#[test]
fn the_types_are_what_was_ticked_and_a_venue_only_with_an_address() {
    let picks = types_ticked_in("in_person");
    check!(saved(&picks, ChoiceList::EventFormat) == ["bioblitz"]);
    check!(saved(&picks, ChoiceList::EventVenue) == ["library"]);
    check!(saved(&picks, ChoiceList::EventProgram) == ["city-nature-challenge"]);

    for mode in ["online", "anywhere", "region"] {
        let picks = types_ticked_in(mode);
        check!(
            saved(&picks, ChoiceList::EventFormat) == ["bioblitz"],
            "{mode}"
        );
        check!(saved(&picks, ChoiceList::EventVenue).is_empty(), "{mode}");
        check!(
            saved(&picks, ChoiceList::EventProgram) == ["city-nature-challenge"],
            "{mode}"
        );
    }
}

#[test]
fn the_event_choices_say_how_many_may_be_picked() {
    let topics = choice_checkboxes(
        "topics",
        ChoiceList::Topic,
        vec![ChoiceValue::sample(
            ChoiceList::Topic,
            "birds",
            "Birds",
            None,
        )],
        &["birds".to_string()],
    )
    .render_once()
    .unwrap();
    check!(topics.contains(
        r#"<legend>Topics<span class="pill-required" aria-hidden="true"> *</span></legend>"#
    ));
    check!(topics.contains("Choose up to three topics that best describe your event."));
    check!(topics.contains(r#"name="topics[]" value="birds" checked"#));
}

// ---------------------------------------------------------------------------
// Editing a saved event
// ---------------------------------------------------------------------------

/// The event a new event's submission with `changes` builds, saved, with its
/// dates moved to `begins`, each an hour long: what an edit is judged
/// against.
fn saved_event(changes: &[(&str, &str)], begins: &[&str]) -> Original {
    let mut event = submit_event(changes).unwrap();
    event.instances = begins
        .iter()
        .map(|begin| {
            let begin: jiff::Timestamp = begin.parse().unwrap();
            EventInstance {
                begin: begin.into(),
                end: (begin + jiff::SignedDuration::from_hours(1)).into(),
            }
        })
        .collect();
    Original::Saved(Box::new(Saved {
        event,
        slug: "bioblitz".to_string(),
        published: true,
        zone: Some(TimeZone::get("America/Chicago").unwrap()),
        address: SavedAddress::default(),
        below: Vec::new(),
        related_names: std::collections::HashMap::new(),
    }))
}

const LARGER: &str = "01ARZ3NDEKTSV4RRFFQ69G5FAV";
const FIRST_PROJECT: &str = "01BX5ZZKBKACTAV9WEVGEMMVRZ";
const SECOND_PROJECT: &str = "01CX5ZZKBKACTAV9WEVGEMMVRZ";

/// The larger event and the projects are saved by id, the projects in the
/// order they were picked, each once; a pick without an id is none.
#[test]
fn the_larger_event_and_the_projects_are_saved_by_id_in_order() {
    let event = submit_event(&[
        ("part_of[id]", LARGER),
        ("part_of[name]", "NASA GLOBE Snow Campaign"),
        ("projects[2][id]", FIRST_PROJECT),
        ("projects[2][name]", "Land Cover"),
        ("projects[1][id]", SECOND_PROJECT),
        ("projects[1][name]", "Bumble Bee Watch"),
        ("projects[3][id]", SECOND_PROJECT),
        ("projects[4][id]", ""),
    ])
    .unwrap();
    check!(event.part_of == Some(LARGER.parse().unwrap()));
    check!(
        event.projects
            == [
                SECOND_PROJECT.parse::<Ulid>().unwrap(),
                FIRST_PROJECT.parse().unwrap()
            ]
    );

    let event = submit_event(&[]).unwrap();
    check!(event.part_of.is_none());
    check!(event.projects.is_empty());

    // As the form shows them back when a submission is refused.
    let form = event_form_submitted(&[
        ("projects[1][id]", FIRST_PROJECT),
        ("projects[1][name]", "Land Cover"),
    ]);
    let values = FormValues::submitted(&form, None);
    let html = event_form(values, None);
    check!(html.contains(&format!(
        r#"<input type="hidden" name="projects[1][id]" value="{FIRST_PROJECT}" data-related-id>"#
    )));
    check!(html.contains(
        r#"<button type="button" class="link-btn" aria-label="Remove project: Land Cover" data-remove-related>Remove project</button>"#
    ));
    // With one picked, the field that holds several puts its search away
    // behind "+ Add another"; the larger event's, holding one, keeps it.
    check!(html.contains(r#"data-related="projects" data-collapsed data-problem-holder"#));
    check!(html.contains(
        r#"<button type="button" class="link-btn related-more" data-related-more>+ Add another project</button>"#
    ));
    check!(html.contains(r#"data-related="part_of" data-single data-problem-holder"#));
    check!(!html.contains("+ Add another event"));
}

/// An event can't be part of itself, nor of an event under it, which is
/// told under the larger event's picker.
#[test]
fn an_edited_event_cant_be_part_of_itself_or_of_one_under_it() {
    let mut original = saved_event(&[], &["2099-11-01T15:00:00Z"]);
    let Original::Saved(saved) = &mut original else {
        unreachable!()
    };
    let me = saved.event.event_id.to_string();
    saved.below = vec![LARGER.parse().unwrap()];

    let refused = |id: &str, name: &str| {
        submit_edit(
            &original,
            &[
                ("part_of[id]".to_string(), id),
                ("part_of[name]".to_string(), name),
            ],
        )
        .unwrap_err()
    };
    let errors = refused(&me, "Bioblitz");
    check!(errors.len() == 1);
    check!(errors.first().unwrap().is_about("part_of"));
    check!(errors.first().unwrap().message == "An event can't be part of itself.");
    let errors = refused(LARGER, "Workshop");
    check!(
        errors.first().unwrap().message
            == "Workshop is part of this event, so this event can't be part of it."
    );

    // The problem is told under the picker, which it describes.
    let mut shell = new_event_form(fresh_event(), None);
    shell.errors = errors;
    let html = shell.render_once().unwrap();
    check!(html.contains(
        r#"aria-describedby="part_of-problem part_of-help" aria-invalid="true" data-problem-for="part_of""#
    ));
    check!(
        html.contains("Workshop is part of this event, so this event can&#039;t be part of it.")
    );

    // Any other larger event may be picked.
    check!(submit_edit(&original, &[("part_of[id]".to_string(), FIRST_PROJECT)]).is_ok());
}

/// An edit of `original`, submitting the new event's fields with `changes`.
fn submit_edit(original: &Original, changes: &[(String, &str)]) -> Result<EventAll, FormErrors> {
    let changes = changes
        .iter()
        .map(|(name, value)| (name.as_str(), *value))
        .collect::<Vec<_>>();
    build(
        &event_form_submitted(&changes),
        original,
        false,
        &audience(),
    )
}

/// The first row showing the saved date `index`, which began at 10:00 on
/// `date` in Chicago and ended an hour later, left as it was.
fn kept_row(index: usize, date: &str) -> Vec<(String, &str)> {
    let field = |name: &str| format!("instances[0][{name}]");
    let index: &'static str = ["0", "1", "2"][index];
    vec![
        (field("stored"), index),
        (field("begin_date"), date),
        (field("begin_time"), "10:00"),
        (field("has_end"), "on"),
        (field("end_date"), date),
        (field("end_time"), "11:00"),
        (field("timezone"), "America/Chicago"),
    ]
}

#[test]
fn an_edit_keeps_a_date_that_has_passed_as_it_was() {
    let original = saved_event(&[], &["2020-11-01T16:00:00Z"]);
    let event = submit_edit(&original, &kept_row(0, "2020-11-01")).unwrap();
    check!(event.instances.len() == 1);
    check!(&*event.instances[0].begin == "2020-11-01T16:00:00Z");

    // Typed anew, a date that has passed is refused, as a new event's is.
    let mut moved = kept_row(0, "2020-11-02");
    moved.retain(|(name, _)| name != "instances[0][stored]");
    let refused = submit_edit(&original, &moved).unwrap_err();
    check!(
        refused
            .iter()
            .any(|error| error.is_about("instances[0][begin_date]"))
    );
}

#[test]
fn an_edit_keeps_what_a_new_event_would_be_refused() {
    // Saved without a cover image or topics, as orrery's imports may be.
    let original = match saved_event(&[], &["2099-11-01T16:00:00Z"]) {
        Original::Saved(mut saved) => {
            saved.event.image.clear();
            saved.event.topics.clear();
            Original::Saved(saved)
        }
        Original::New => unreachable!(),
    };
    let changes = [
        (ImageUrlInput::NAME.to_string(), ""),
        ("topics[]".to_string(), ""),
    ];
    check!(submit_edit(&original, &changes).is_ok());
    check!(submit_edit(&Original::New, &changes).is_err());
}

#[test]
fn the_edit_form_names_the_event_and_its_saved_dates() {
    let original = saved_event(&[], &["2099-11-01T16:00:00Z"]);
    let saved = original.saved().unwrap();
    let mut values = fresh_event();
    values.instances[0].stored = Some(StoredRow {
        index: 0,
        instance: saved.event.instances[0].clone(),
        follow_viewer: false,
    });
    values.publish = true;
    let mut shell = new_event_form(values, None);
    shell.editing = Some(Editing {
        event_id: saved.event.event_id,
        name: "Bioblitz".to_string(),
        slug: "bioblitz".to_string(),
        status: PublishStatus::Published,
    });
    shell.action = super::edit_path("bioblitz");
    let html = shell.render_once().unwrap();

    check!(html.contains(">Edit Bioblitz</h1>"));
    check!(html.contains(r#"hx-post="/events/bioblitz/edit""#));
    check!(html.contains(r#"data-check="/events/bioblitz/edit/check""#));
    check!(html.contains(r#"<input type="hidden" name="instances[0][stored]" value="0">"#));
    check!(html.contains(r#"name="publish" value="true" aria-label="Published" aria-describedby="publish-help" checked>"#));
    check!(html.contains("Save changes"));
    check!(html.contains(r#"href="/events/bioblitz" data-discard>Back to the event</a>"#));
    check!(!html.contains("Submit event for review"));
    check!(!html.contains(r#"name="exchange""#));
}

#[test]
fn only_a_published_event_is_offered_the_switch() {
    let html = |status| {
        let mut shell = new_event_form(fresh_event(), None);
        shell.editing = Some(Editing {
            event_id: Ulid::new(),
            name: "Bioblitz".to_string(),
            slug: "bioblitz".to_string(),
            status,
        });
        shell.render_once().unwrap()
    };
    check!(html(PublishStatus::Published).contains(r#"id="publish-switch""#));
    let unpublished = html(PublishStatus::Unpublished);
    check!(!unpublished.contains(r#"id="publish-switch""#));
    check!(unpublished.contains("Only SciStarter staff can publish it again"));
    check!(
        html(PublishStatus::Published)
            .contains("Once it&rsquo;s unpublished, only SciStarter staff can publish it again")
    );
    check!(!html(PublishStatus::NotYetPublished).contains("publish-switch"));
}

/// Tapping a word sets the switch to what the word says (js/event-form.js),
/// so neither word is a `<label>`, which would flip it whichever it said.
#[test]
fn the_publish_words_are_not_labels_for_the_switch() {
    let mut shell = new_event_form(fresh_event(), None);
    shell.editing = Some(Editing {
        event_id: Ulid::new(),
        name: "Bioblitz".to_string(),
        slug: "bioblitz".to_string(),
        status: PublishStatus::Published,
    });
    let html = shell.render_once().unwrap();
    check!(html.contains(r#"aria-hidden="true" data-publish-word="off">NOT Published</span>"#));
    check!(html.contains(r#"aria-hidden="true" data-publish-word="on">Published</span>"#));
    check!(!html.contains(r#"<label for="publish-switch""#));
}

#[tokio::test]
async fn the_check_tells_everything_wrong() {
    let form = event_form_submitted(&[("name", " "), ("description", "")]);
    let reply = check_reply(&form, &Original::New, &audience())
        .unwrap()
        .into_body()
        .into_string()
        .await
        .unwrap();

    let errors = build(&form, &Original::New, false, &audience()).unwrap_err();
    check!(errors.missing() > 1);
    check!(reply.contains(&CheckAnswer::new(&errors).render_once().unwrap()));
    check!(reply.contains(r#"data-for="name""#));
    check!(reply.contains("description-problem"));
}

/// What's no longer asked is asked only of an event saved with it.
#[test]
fn whats_no_longer_asked_is_only_on_events_that_have_it() {
    let added = event_form(fresh_event(), None);
    check!(!added.contains(r#"value="donation""#));
    check!(added.contains(r#"value="paid""#));
    check!(!added.contains("(optional)"));
    check!(added.contains("Make it easier to read with AI"));

    let mut form = new_event_form(fresh_event(), None);
    form.kept_admission = Some(Admission::Donation);
    let edited = form.render_once().unwrap();
    check!(edited.contains(r#"value="donation""#));

    let plain = saved_event(&[], &["2030-05-01T15:00:00Z"]);
    check!(plain.kept_admission() == Some(Admission::Free));
    let donated = saved_event(&[("admission", "donation")], &["2030-05-01T15:00:00Z"]);
    check!(donated.kept_admission() == Some(Admission::Donation));
    check!(Original::New.kept_admission() == None);
}

/// The form shows how to take part as the end of the description, and saves
/// it there, once. It doesn't say how people join a virtual event.
#[test]
fn how_to_take_part_is_saved_in_the_description() {
    let mut instructed = saved_event(&[], &["2030-05-01T15:00:00Z"]);
    let Original::Saved(saved) = &mut instructed else {
        panic!("the event is saved");
    };
    saved.event.how_to_join = "Dial 555-0100".into();
    let whole = "Count bugs\n\nDial 555-0100";
    check!(saved.description() == whole);

    let mut form = event_form_submitted(&[("description", &whole.replace('\n', "\r\n"))]);
    let kept = build(&form, &instructed, false, &audience()).unwrap();
    check!(kept.description == whole);
    check!(kept.how_to_join == "");

    form.url.clear();
    form.ticket_url.clear();
    check!(build(&form, &instructed, false, &audience()).is_err());
}

/// Rich text left as the form showed it stays rich text, however the browser
/// ended its lines.
#[test]
fn a_rich_description_left_alone_is_kept() {
    let mut rich = saved_event(&[], &["2030-05-01T15:00:00Z"]);
    let Original::Saved(saved) = &mut rich else {
        panic!("the event is saved");
    };
    let delta = r#"{"ops":[{"insert":"Count bugs\nThen bees\n"}]}"#;
    saved.event.description = delta.into();
    let shown = crate::rich_text::editable(&saved.description());
    check!(shown.contains('\n'));
    for sent in [shown.clone(), shown.replace('\n', "\r\n")] {
        let form = event_form_submitted(&[("description", &sent)]);
        check!(build(&form, &rich, false, &audience()).unwrap().description == delta);
    }
}

/// Every field the form refuses tells its problem under it, once, in the
/// element that describes its controls, and the submit button counts it.
#[test]
fn every_problem_is_told_under_its_field() {
    // The cost is asked under the admission that asks it.
    let values = || FormValues {
        admission: Some(Admission::Paid),
        ..FormValues::blank(String::new())
    };
    use crate::event::rules::Field;
    let controls = [
        Field::Name,
        Field::Description,
        Field::ImageLink,
        Field::Url,
        Field::TicketUrl,
        Field::Admission,
        Field::Cost,
        Field::LocationMode,
        Field::Address,
        Field::Regions,
        Field::LocationDescription,
        Field::Topics,
    ]
    .map(|field| field.control(0))
    .into_iter()
    .chain(
        [
            "begin_date",
            "begin_time",
            "timezone",
            "end_date",
            "end_time",
            "repeat_until",
        ]
        .map(|part| format!("instances[0][{part}]")),
    );
    for control in controls {
        let html = new_event_form(values(), Some(FormError::at(&control, "Fix this.")))
            .render_once()
            .unwrap();
        let told = format!(
            r#"<p id="{control}-problem" class="field-problem" data-for="{control}">Fix this.</p>"#
        );
        check!(html.matches(&told).count() == 1, "{control}");
        check!(
            html.contains(">Fix the field marked in red above, then submit again.</p>"),
            "{control}"
        );
    }
}

/// A date added and left empty is to be filled in or removed, rather than
/// lost on saving, as orrery's form says (Roland's case); the form's only
/// date, empty, is the event having none.
#[test]
fn a_date_added_and_left_empty_is_to_be_filled_in_or_removed() {
    let refused = submit_event(&[
        ("instances[1][begin_date]", ""),
        ("instances[1][begin_time]", ""),
        ("instances[1][timezone]", "America/Chicago"),
    ])
    .unwrap_err();
    check!(refused.is_about("instances[1][begin_date]"));
    check!(refused.is_about("instances[1][begin_time]"));
    check!(refused.message == "Add a start date and time for this date, or remove it.");

    // Both left empty: each is told, and not that there are no dates.
    let refused = submit_event_with_problems(&[
        ("instances[0][begin_date]", ""),
        ("instances[0][begin_time]", ""),
        ("instances[1][begin_date]", ""),
        ("instances[1][begin_time]", ""),
    ])
    .unwrap_err();
    let told = refused
        .iter()
        .map(|e| e.message.as_str())
        .collect::<Vec<_>>();
    check!(told == ["Add a start date and time for this date, or remove it."; 2]);

    let refused = submit_event(&[
        ("instances[0][begin_date]", ""),
        ("instances[0][begin_time]", ""),
    ])
    .unwrap_err();
    check!(refused.is_about("instances[0][begin_date]"));
    check!(refused.message == "Add at least one date and start time.");
}

/// Social media accounts are saved in one form whichever way they were
/// typed; one that can't be read is refused once it's changed, and kept as
/// it was saved until then, as orrery's form does.
#[test]
fn social_accounts_are_saved_as_handles_or_addresses_and_old_ones_kept() {
    let event = submit_event(&[
        ("instagram_page", "@scistarter"),
        ("twitter_name", "https://x.com/SciStarter"),
        ("facebook_page", "facebook.com/SciStarter"),
    ])
    .unwrap();
    check!(event.instagram_page == "https://www.instagram.com/scistarter/");
    check!(event.twitter_name == "SciStarter");
    check!(event.facebook_page == "https://facebook.com/SciStarter");
    check!(event.linkedin_page == "");

    let refused = submit_event(&[("linkedin_page", "scistarter")]).unwrap_err();
    check!(refused.is_about("linkedin_page"));

    let original = match saved_event(&[], &["2099-11-01T16:00:00Z"]) {
        Original::Saved(mut saved) => {
            saved.event.twitter_name = "an old name with spaces".into();
            Original::Saved(saved)
        }
        Original::New => unreachable!(),
    };
    let kept = submit_edit(
        &original,
        &[("twitter_name".to_string(), "an old name with spaces")],
    )
    .unwrap();
    check!(kept.twitter_name == "an old name with spaces");
    let changed = submit_edit(
        &original,
        &[("twitter_name".to_string(), "@also not a name")],
    )
    .unwrap_err();
    check!(changed.is_about("twitter_name"));
}
