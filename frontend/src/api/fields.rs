//! The fields of a project or an event as the v1 API takes them: what the
//! project and event forms save, each under the key it's saved by, as orrery
//! takes them (its `orrery/api/fields.py`).
//!
//! Each field has a [`Kind`], which checks a value sent for it and turns it
//! into what's saved ([`Kind::read`]). A value that isn't one of its kind's
//! is refused ([`Refused`]) before anything is written. The answers a field
//! may take, where it has a fixed set ([`Fixed`]) or a list ([`Listing`]),
//! are the ones the schema page shows.
//!
//! Nothing here is required: a record may be sent in part, and a field left
//! out is left as it was. Which fields each endpoint reads, and what the
//! forms insist on, is in [`crate::schema::fields`].

use std::collections::BTreeMap;

use common::{
    insensitivestring::InsensitiveString, message::user::normalize_tag, shared::db,
    timestring::TimeString,
};
use serde_json::Value;
use ulid::Ulid;

use crate::{
    add::related::Finds,
    audience::AgeBands,
    choice::{ChoiceList, ChoiceLists, ChoiceValue},
    project::field::Vocabulary,
};

/// A value sent for `field` that isn't one it may hold. The request is
/// answered with a 400 naming the field, and nothing is saved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refused {
    pub field: String,
    pub message: String,
}

impl Refused {
    pub fn new(field: &str, message: impl Into<String>) -> Self {
        Refused {
            field: field.to_string(),
            message: message.into(),
        }
    }
}

/// What a request sent that was left out, though it wasn't refused for it:
/// values a list doesn't hold, and SciStarter's own tags. The answer lists
/// them, by field (`left_out`).
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Notes {
    pub left_out: BTreeMap<String, Vec<Value>>,
}

impl Notes {
    pub fn leave_out(&mut self, field: &str, value: Value) {
        self.left_out
            .entry(field.to_string())
            .or_default()
            .push(value);
    }

    pub fn is_empty(&self) -> bool {
        self.left_out.is_empty()
    }
}

/// One answer of a fixed set, as it's sent and saved.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fixed {
    Code(i64),
    Word(&'static str),
}

impl Fixed {
    /// It as JSON, as the schema page shows it.
    pub fn json(self) -> String {
        match self {
            Fixed::Code(code) => code.to_string(),
            Fixed::Word(word) => Value::from(word).to_string(),
        }
    }

    fn is(self, sent: &Value) -> bool {
        match (self, sent) {
            (Fixed::Code(code), Value::Number(number)) => number.as_i64() == Some(code),
            (Fixed::Code(code), Value::String(text)) => text.trim() == code.to_string(),
            (Fixed::Word(word), Value::String(text)) => text == word,
            _ => false,
        }
    }
}

impl std::fmt::Display for Fixed {
    /// It as a form submits it: the code's digits, or the word.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Fixed::Code(code) => write!(f, "{code}"),
            Fixed::Word(word) => f.write_str(word),
        }
    }
}

/// A fixed set of answers, each with what it means.
pub type FixedAnswers = &'static [(Fixed, &'static str)];

/// The answer of `answers` a form submitted as `text` ([`Fixed`]'s
/// `Display`); `None` for anything else, a blank among it.
pub fn posted_answer(answers: FixedAnswers, text: &str) -> Option<Fixed> {
    let text = text.trim();
    answers
        .iter()
        .map(|(answer, _)| *answer)
        .find(|answer| answer.to_string() == text)
}

/// A list a field picks from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Listing {
    /// One of the lists staff keep ([`crate::choice`]).
    Choice(ChoiceList),

    /// The three lists that together say what kind of event an event is,
    /// which orrery keeps as one.
    EventTypes,

    /// A fixed list kept in code.
    Vocabulary(Vocabulary),
}

/// A value picked from a [`Listing`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Picked {
    Choice(ChoiceValue),
    Entry(i64, &'static str),
}

impl Listing {
    /// The value `item` names, among those still offered, as orrery finds
    /// one: a number is its orrery id; text is its name, exactly and then
    /// ignoring case, or else its slug, or else digits holding its orrery
    /// id. `None` for anything else.
    fn find(self, lists: &ChoiceLists, item: &Value) -> Option<Picked> {
        self.find_among(lists, item, Offered::Only)
    }

    /// The values `item` names, as [`Listing::find`] finds one; or, where it
    /// names a value orrery merged into another (an event type, core 0320),
    /// the one it became ([`ChoiceLists::merged_into`]), offered or not
    /// yet deprecated here; or, where it names a retired audience
    /// ("Adults", "Families"), the age bands that stand for it
    /// ([`AgeBands::as_meant`]). Nothing for anything else.
    fn find_meant(self, lists: &ChoiceLists, item: &Value) -> Vec<Picked> {
        if let Some(Picked::Choice(value)) = self.find_among(lists, item, Offered::OrNot)
            && let Some(into) = lists.merged_into(&value)
            && self.lists().contains(&into.list)
        {
            return vec![Picked::Choice(into.clone())];
        }
        if let Some(found) = self.find(lists, item) {
            return vec![found];
        }
        if self != Listing::Choice(ChoiceList::Audience) {
            return Vec::new();
        }
        let Some(Picked::Choice(value)) = self.find_among(lists, item, Offered::OrNot) else {
            return Vec::new();
        };
        let values = lists.get(ChoiceList::Audience);
        let bands = AgeBands::of(values);
        if !bands.is_retired(&value.slug) {
            return Vec::new();
        }
        bands
            .as_meant([&value.slug])
            .into_iter()
            .filter_map(|slug| values.iter().find(|value| value.slug == slug))
            .cloned()
            .map(Picked::Choice)
            .collect()
    }

    fn find_among(self, lists: &ChoiceLists, item: &Value, offered: Offered) -> Option<Picked> {
        match unwrap(item) {
            Value::Number(number) => self.with_id(lists, number.as_i64()?, offered),
            Value::String(text) => {
                let text = text.trim();
                self.named(lists, text, offered).or_else(|| {
                    let digits = !text.is_empty() && text.chars().all(|c| c.is_ascii_digit());
                    digits
                        .then(|| text.parse().ok())
                        .flatten()
                        .and_then(|id| self.with_id(lists, id, offered))
                })
            }
            _ => None,
        }
    }

    fn with_id(self, lists: &ChoiceLists, id: i64, offered: Offered) -> Option<Picked> {
        match self {
            Listing::Vocabulary(vocabulary) => vocabulary
                .with_id(id)
                .map(|(id, name)| Picked::Entry(id, name)),
            _ => self
                .values(lists, offered)
                .find(|value| value.orrery_id == Some(id))
                .cloned()
                .map(Picked::Choice),
        }
    }

    fn named(self, lists: &ChoiceLists, name: &str, offered: Offered) -> Option<Picked> {
        match self {
            Listing::Vocabulary(vocabulary) => vocabulary
                .named(name)
                .map(|(id, name)| Picked::Entry(id, name)),
            _ => self
                .values(lists, offered)
                .find(|value| value.goes_by().any(|own| own == name))
                .or_else(|| {
                    self.values(lists, offered)
                        .find(|value| value.goes_by().any(|own| own.eq_ignore_ascii_case(name)))
                })
                .or_else(|| self.values(lists, offered).find(|value| value.slug == name))
                .cloned()
                .map(Picked::Choice),
        }
    }

    /// The values of its choice lists, in list order: those still offered,
    /// or every one.
    fn values<'l>(
        self,
        lists: &'l ChoiceLists,
        offered: Offered,
    ) -> impl Iterator<Item = &'l ChoiceValue> {
        self.lists()
            .iter()
            .flat_map(|list| lists.get(*list))
            .filter(move |value| offered == Offered::OrNot || value.deprecated.is_none())
    }

    /// The choice lists it is, if it's kept as data.
    pub fn lists(self) -> &'static [ChoiceList] {
        match self {
            Listing::Choice(ChoiceList::EventFormat) => &[ChoiceList::EventFormat],
            Listing::Choice(ChoiceList::EventProgram) => &[ChoiceList::EventProgram],
            Listing::Choice(ChoiceList::EventVenue) => &[ChoiceList::EventVenue],
            Listing::Choice(ChoiceList::Topic) => &[ChoiceList::Topic],
            Listing::Choice(ChoiceList::Activity) => &[ChoiceList::Activity],
            Listing::Choice(ChoiceList::Audience) => &[ChoiceList::Audience],
            Listing::Choice(ChoiceList::AudienceGroup) => &[ChoiceList::AudienceGroup],
            Listing::EventTypes => &ChoiceList::EVENT_TYPES,
            Listing::Vocabulary(_) => &[],
        }
    }
}

/// Which values of a list a sent value is looked for among.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Offered {
    /// Those still offered.
    Only,
    /// Every one, deprecated or not.
    OrNot,
}

/// What a field holds, as the API takes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Text, of at most `limit` characters when there's a limit.
    Text { limit: Option<usize> },

    /// A whole web address, or blank.
    Link,

    /// A social media account, typed as a handle or its profile's address,
    /// saved as [`Account::saved`](crate::social_accounts::Account::saved)
    /// keeps it; or blank.
    Account(crate::social_accounts::Account),

    /// An email address, or blank.
    Email,

    /// True or false: as such, as 1 or 0, or as one of the words "true",
    /// "yes", "1", "false", "no" or "0".
    Flag,

    /// One of a fixed set, or blank.
    Fixed(FixedAnswers),

    /// Any number of a fixed set, each as [`Kind::Fixed`] takes one: a
    /// list, or one of them alone; blank for none.
    FixedMany(FixedAnswers),

    /// Countries, each by its ISO 3166-1 alpha-2 code ("US"): a list, or
    /// text separated by commas; blank for none. A code that names no
    /// country is refused.
    Countries,

    /// One of a fixed set of codes, sent as a number, or as a word: one of
    /// `words`, ignoring case, or any other, which stands for `otherwise`.
    /// A refusal suggests `example`.
    Coded {
        answers: FixedAnswers,
        words: &'static [(&'static str, i64)],
        otherwise: i64,
        example: &'static str,
    },

    /// Any number of values of a list; `max` is how many the form allows,
    /// which the page tells of.
    Listed { from: Listing, max: Option<usize> },

    /// One value of a list, or blank.
    OneListed(Listing),

    /// A day, as YYYY-MM-DD, saved as noon UTC on it; or a [`Kind::Moment`].
    Date,

    /// A moment: milliseconds since 1970-01-01 UTC, or an ISO 8601 date and
    /// time, UTC unless it says otherwise.
    Moment,

    /// A whole number from `low` to `high`, or blank.
    Whole { low: i64, high: i64 },

    /// An amount of money, not negative, as a number or as text such as
    /// "$1,250.00", or blank.
    Amount,

    /// SciStarter's own projects or events, as `finds` says, by orrery's id
    /// for each, or hydra's for one made here: one, or a list when `many`.
    Related { many: bool, finds: Finds },

    /// Files or links, each a name and a link.
    Resources,

    /// Words or phrases.
    Tags,

    /// A GeoJSON Point.
    Point,

    /// A GeoJSON Polygon or MultiPolygon, or a Feature or FeatureCollection
    /// holding them.
    Area,

    /// Read in a way of its own by the endpoint, as its field says.
    Special,
}

/// A value read for a field, as it's saved.
#[derive(Debug, Clone, PartialEq)]
pub enum Read {
    Text(String),
    Flag(bool),
    Fixed(Option<Fixed>),
    FixedMany(Vec<Fixed>),
    /// ISO 3166-1 alpha-2 codes, in their order, each once.
    Countries(Vec<String>),
    Listed(Vec<Picked>),
    OneListed(Option<Picked>),
    Time(Option<TimeString>),
    Whole(Option<i64>),
    Amount(Option<f64>),
    Related(Vec<Ulid>),
    Resources(Vec<(String, String)>),
    Tags(SentTags),
    /// GeoJSON or EWKT, as the stores take either.
    Geometry(Option<String>),
}

/// A value sent as `{"value": x}`, as the site's own scripts send one, is `x`.
pub fn unwrap(value: &Value) -> &Value {
    match value {
        Value::Object(object) => object.get("value").unwrap_or(value),
        _ => value,
    }
}

fn blank(value: &Value) -> bool {
    matches!(value, Value::Null) || value.as_str() == Some("")
}

impl Kind {
    /// What `value`, sent for `field`, saves; refused if it isn't one of
    /// this kind's. A value of a list that the list doesn't hold is left
    /// out, and noted; where that was the one value sent, the field is left
    /// as it was (`None`).
    pub async fn read(
        self,
        field: &str,
        value: &Value,
        lists: &ChoiceLists,
        notes: &mut Notes,
    ) -> Result<Option<Read>, Refused> {
        if let Kind::OneListed(from) = self {
            return one_listed(field, value, from, lists, notes);
        }
        let read = match self {
            Kind::Text { limit } => text(field, value, limit).map(Read::Text),
            Kind::Link => link(field, value).map(Read::Text),
            Kind::Account(account) => {
                let typed = text(field, value, None)?;
                account
                    .saved(&typed)
                    .map(Read::Text)
                    .map_err(|problem| Refused::new(field, problem))
            }
            Kind::Email => email(field, value).map(Read::Text),
            Kind::Flag => flag(field, value).map(Read::Flag),
            Kind::Fixed(answers) => fixed(field, value, answers).map(Read::Fixed),
            Kind::FixedMany(answers) => fixed_many(field, value, answers).map(Read::FixedMany),
            Kind::Countries => countries(field, value).await.map(Read::Countries),
            Kind::Coded {
                answers,
                words,
                otherwise,
                example,
            } => coded(field, value, answers, words, otherwise, example).map(Read::Fixed),
            Kind::Listed { from, .. } => Ok(Read::Listed(listed(field, value, from, lists, notes))),
            Kind::OneListed(_) => unreachable!("read above"),
            Kind::Date => date(field, value).map(Read::Time),
            Kind::Moment => moment(field, value).map(Read::Time),
            Kind::Whole { low, high } => whole(field, value, low, high).map(Read::Whole),
            Kind::Amount => amount(field, value).map(Read::Amount),
            Kind::Related { many, finds } => {
                related(field, value, many, finds).await.map(Read::Related)
            }
            Kind::Resources => resources(field, value).map(Read::Resources),
            Kind::Tags => SentTags::read(value)
                .inspect(|sent| sent.note(field, notes))
                .map(Read::Tags)
                .ok_or_else(|| {
                    Refused::new(
                        field,
                        format!("{field} must be a list of words, or text separated by commas."),
                    )
                }),
            Kind::Point => point(field, value).await.map(Read::Geometry),
            Kind::Area => area(field, value).await.map(Read::Geometry),
            Kind::Special => unreachable!("{field} is read by its endpoint"),
        };
        read.map(Some)
    }

    /// The list it picks from, if it does.
    pub fn listing(self) -> Option<Listing> {
        match self {
            Kind::Listed { from, .. } | Kind::OneListed(from) => Some(from),
            _ => None,
        }
    }

    /// The fixed set of answers it takes, if it does.
    pub fn answers(self) -> Option<FixedAnswers> {
        match self {
            Kind::Fixed(answers) | Kind::FixedMany(answers) | Kind::Coded { answers, .. } => {
                Some(answers)
            }
            _ => None,
        }
    }
}

/// `value` as text, without the spaces around it, as the forms save it.
fn text(field: &str, value: &Value, limit: Option<usize>) -> Result<String, Refused> {
    let text = match value {
        Value::Null => String::new(),
        Value::String(text) => text.trim().to_string(),
        _ => return Err(Refused::new(field, format!("{field} must be text."))),
    };
    if let Some(limit) = limit
        && text.chars().count() > limit
    {
        return Err(Refused::new(
            field,
            format!("{field} may have at most {limit} characters."),
        ));
    }
    Ok(text)
}

fn link(field: &str, value: &Value) -> Result<String, Refused> {
    let link = text(field, value, None)?;
    if !link.is_empty() && !crate::web_address::is_web_address(&link) {
        return Err(Refused::new(
            field,
            format!("{field} must be a whole web address, starting with https:// or http://."),
        ));
    }
    Ok(link)
}

fn email(field: &str, value: &Value) -> Result<String, Refused> {
    let email = text(field, value, None)?;
    if !email.is_empty() && !crate::contact::plausible_email(&email) {
        return Err(Refused::new(
            field,
            format!("{field} must be an email address."),
        ));
    }
    Ok(email)
}

fn flag(field: &str, value: &Value) -> Result<bool, Refused> {
    let flag = match value {
        Value::Bool(flag) => Some(*flag),
        Value::Number(number) => match number.as_i64() {
            Some(1) => Some(true),
            Some(0) => Some(false),
            _ => None,
        },
        Value::String(text) => match text.trim().to_lowercase().as_str() {
            "true" | "yes" | "1" => Some(true),
            "false" | "no" | "0" => Some(false),
            _ => None,
        },
        _ => None,
    };
    flag.ok_or_else(|| Refused::new(field, format!("{field} must be true or false.")))
}

fn fixed(field: &str, value: &Value, answers: FixedAnswers) -> Result<Option<Fixed>, Refused> {
    let value = unwrap(value);
    if blank(value) {
        return Ok(None);
    }
    answers
        .iter()
        .map(|(answer, _)| *answer)
        .find(|answer| answer.is(value))
        .map(Some)
        .ok_or_else(|| {
            let answers: Vec<String> = answers.iter().map(|(answer, _)| answer.json()).collect();
            Refused::new(
                field,
                format!("{field} must be one of {}.", answers.join(", ")),
            )
        })
}

fn fixed_many(field: &str, value: &Value, answers: FixedAnswers) -> Result<Vec<Fixed>, Refused> {
    let value = unwrap(value);
    if blank(value) {
        return Ok(Vec::new());
    }
    let items = match value {
        Value::Array(items) => items.as_slice(),
        one => std::slice::from_ref(one),
    };
    let mut picked = Vec::new();
    for item in items {
        if let Some(answer) = fixed(field, item, answers)?
            && !picked.contains(&answer)
        {
            picked.push(answer);
        }
    }
    Ok(picked)
}

async fn countries(field: &str, value: &Value) -> Result<Vec<String>, Refused> {
    let value = unwrap(value);
    let refused = || Refused::new(field, format!("{field} must be two-letter country codes."));
    let sent: Vec<&str> = match value {
        Value::Null => Vec::new(),
        Value::String(text) => text.split(',').collect(),
        Value::Array(items) => items
            .iter()
            .map(Value::as_str)
            .collect::<Option<_>>()
            .ok_or_else(refused)?,
        _ => return Err(refused()),
    };
    let mut codes: Vec<String> = Vec::new();
    for code in sent {
        let code = code.trim().to_ascii_uppercase();
        if !code.is_empty() && !codes.contains(&code) {
            codes.push(code);
        }
    }
    let unknown = crate::project::where_and_how::Country::unknown(&codes)
        .await
        .map_err(|err| {
            tracing::error!(?err, "Countries couldn't be looked up");
            Refused::new(field, format!("{field} couldn't be checked; try again."))
        })?;
    if !unknown.is_empty() {
        return Err(Refused::new(
            field,
            format!("{field} names no country by {}.", unknown.join(", ")),
        ));
    }
    Ok(codes)
}

fn coded(
    field: &str,
    value: &Value,
    answers: FixedAnswers,
    words: &[(&str, i64)],
    otherwise: i64,
    example: &str,
) -> Result<Option<Fixed>, Refused> {
    match value {
        Value::String(word) => Ok(Some(Fixed::Code(
            words
                .iter()
                .find(|(known, _)| known.eq_ignore_ascii_case(word))
                .map_or(otherwise, |(_, code)| *code),
        ))),
        Value::Number(number) => answers
            .iter()
            .map(|(answer, _)| *answer)
            .find(|answer| number.as_i64().is_some_and(|n| *answer == Fixed::Code(n)))
            .map(Some)
            .ok_or_else(|| coded_refused(field, answers, example)),
        _ => Err(coded_refused(field, answers, example)),
    }
}

fn coded_refused(field: &str, answers: FixedAnswers, example: &str) -> Refused {
    let codes: Vec<i64> = answers
        .iter()
        .filter_map(|(answer, _)| match answer {
            Fixed::Code(code) => Some(*code),
            Fixed::Word(_) => None,
        })
        .collect();
    let low = codes.iter().min().copied().unwrap_or_default();
    let high = codes.iter().max().copied().unwrap_or_default();
    Refused::new(
        field,
        format!("{field} must be a word, such as \"{example}\", or a number from {low} to {high}."),
    )
}

fn listed(
    field: &str,
    value: &Value,
    from: Listing,
    lists: &ChoiceLists,
    notes: &mut Notes,
) -> Vec<Picked> {
    let value = unwrap(value);
    let items = match value {
        Value::Null => return Vec::new(),
        Value::Array(items) => items.as_slice(),
        single => std::slice::from_ref(single),
    };
    let mut picked = Vec::new();
    for item in items {
        let found = from.find_meant(lists, item);
        if found.is_empty() {
            notes.leave_out(field, unwrap(item).clone());
        }
        for found in found {
            if !picked.contains(&found) {
                picked.push(found);
            }
        }
    }
    picked
}

fn one_listed(
    field: &str,
    value: &Value,
    from: Listing,
    lists: &ChoiceLists,
    notes: &mut Notes,
) -> Result<Option<Read>, Refused> {
    let value = unwrap(value);
    if blank(value) {
        return Ok(Some(Read::OneListed(None)));
    }
    if value.is_array() {
        return Err(Refused::new(field, format!("{field} takes one value.")));
    }
    let found = from.find(lists, value);
    if found.is_none() {
        notes.leave_out(field, value.clone());
    }
    Ok(found.map(|found| Read::OneListed(Some(found))))
}

fn moment_refused(field: &str) -> Refused {
    Refused::new(
        field,
        format!("{field} must be milliseconds since 1970-01-01 UTC, or an ISO 8601 date and time."),
    )
}

fn moment(field: &str, value: &Value) -> Result<Option<TimeString>, Refused> {
    if blank(value) {
        return Ok(None);
    }
    let timestamp = match value {
        Value::Number(number) => {
            let millis = number
                .as_i64()
                .or_else(|| number.as_f64().map(|n| n.trunc() as i64))
                .ok_or_else(|| moment_refused(field))?;
            jiff::Timestamp::from_millisecond(millis).map_err(|_| moment_refused(field))?
        }
        Value::String(text) => {
            let text = text.trim();
            if !text.is_empty() && text.chars().all(|c| c.is_ascii_digit()) {
                let millis: i64 = text.parse().map_err(|_| moment_refused(field))?;
                jiff::Timestamp::from_millisecond(millis).map_err(|_| moment_refused(field))?
            } else if let Ok(timestamp) = text.parse::<jiff::Timestamp>() {
                timestamp
            } else if let Ok(datetime) = text.parse::<jiff::civil::DateTime>() {
                datetime
                    .to_zoned(jiff::tz::TimeZone::UTC)
                    .map_err(|_| moment_refused(field))?
                    .timestamp()
            } else if let Ok(day) = text.parse::<jiff::civil::Date>() {
                day.to_zoned(jiff::tz::TimeZone::UTC)
                    .map_err(|_| moment_refused(field))?
                    .timestamp()
            } else {
                return Err(moment_refused(field));
            }
        }
        _ => return Err(moment_refused(field)),
    };
    Ok(Some(TimeString::from(timestamp)))
}

fn date(field: &str, value: &Value) -> Result<Option<TimeString>, Refused> {
    let refused = || Refused::new(field, format!("{field} must be a date, as YYYY-MM-DD."));
    if let Value::String(text) = value
        && text.trim().len() == 10
    {
        let day: jiff::civil::Date = text.trim().parse().map_err(|_| refused())?;
        let noon = day
            .at(12, 0, 0, 0)
            .to_zoned(jiff::tz::TimeZone::UTC)
            .map_err(|_| refused())?;
        return Ok(Some(TimeString::from(noon.timestamp())));
    }
    moment(field, value).map_err(|_| refused())
}

fn whole(field: &str, value: &Value, low: i64, high: i64) -> Result<Option<i64>, Refused> {
    if blank(value) {
        return Ok(None);
    }
    let number = match value {
        Value::Number(number) => number.as_i64(),
        Value::String(text) if text.trim().chars().all(|c| c.is_ascii_digit()) => {
            text.trim().parse().ok()
        }
        _ => None,
    };
    number
        .filter(|number| (low..=high).contains(number))
        .map(Some)
        .ok_or_else(|| {
            Refused::new(
                field,
                format!("{field} must be a whole number from {low} to {high}."),
            )
        })
}

fn amount(field: &str, value: &Value) -> Result<Option<f64>, Refused> {
    if blank(value) {
        return Ok(None);
    }
    let refused = || {
        Refused::new(
            field,
            format!("{field} must be an amount of money, such as 12.50."),
        )
    };
    let text = match value {
        Value::Number(number) => number.to_string(),
        Value::String(text) => text.clone(),
        _ => return Err(refused()),
    };
    let text = text.trim().trim_start_matches('$').replace(',', "");
    let amount: f64 = text.trim().parse().map_err(|_| refused())?;
    if !amount.is_finite() || amount < 0.0 {
        return Err(refused());
    }
    Ok(Some(amount))
}

/// A project or an event, as a request names it.
enum SentEntry {
    /// By orrery's id for it: a project's `legacy_v2_project_id`, an
    /// event's `legacy_id`.
    Orrery(i64),
    /// By hydra's own, for one made here, which orrery has no id for.
    Hydra(Ulid),
}

impl SentEntry {
    /// The one `text` names: digits are orrery's id, a ULID hydra's.
    fn read(text: &str) -> Option<SentEntry> {
        let text = text.trim();
        match text.parse::<i64>() {
            Ok(id) => Some(SentEntry::Orrery(id)),
            Err(_) => text.parse::<Ulid>().ok().map(SentEntry::Hydra),
        }
    }

    /// Hydra's id for the project, or the event, as `finds` says, if there
    /// is one.
    async fn find(self, finds: Finds) -> Result<Option<Ulid>, anyhow::Error> {
        let found = match (self, finds) {
            (SentEntry::Orrery(id), Finds::Projects) => {
                sqlx::query_scalar!(
                    r#"SELECT project_id AS "id!" FROM projects
                       WHERE legacy_v2_project_id = ? LIMIT 1"#,
                    id
                )
                .fetch_optional(db())
                .await?
            }
            (SentEntry::Orrery(id), Finds::Events) => {
                sqlx::query_scalar!(
                    r#"SELECT event_id AS "id!" FROM events WHERE legacy_id = ? LIMIT 1"#,
                    id
                )
                .fetch_optional(db())
                .await?
            }
            (SentEntry::Hydra(id), finds) => {
                return Ok(finds.existing(&[id]).await?.first().copied());
            }
        };
        Ok(found.and_then(|id| id.parse::<Ulid>().ok()))
    }
}

/// The projects or events, as `finds` says, that `value` names, by orrery's
/// id for each, or, for one made here, hydra's.
async fn related(
    field: &str,
    value: &Value,
    many: bool,
    finds: Finds,
) -> Result<Vec<Ulid>, Refused> {
    if !many && value.is_array() {
        return Err(Refused::new(field, format!("{field} takes one id.")));
    }
    if blank(value) {
        return Ok(Vec::new());
    }
    let items = match value {
        Value::Array(items) => items.as_slice(),
        single => std::slice::from_ref(single),
    };
    let refused = || {
        Refused::new(
            field,
            format!("{field} must hold the ids of SciStarter's own entries."),
        )
    };

    let mut found = Vec::new();
    for item in items {
        let item = match item {
            Value::Object(object) => object.get("id").or_else(|| object.get("value")),
            item => Some(item),
        };
        let entry = match item {
            Some(Value::Number(number)) => number.as_i64().map(SentEntry::Orrery),
            Some(Value::String(text)) => SentEntry::read(text),
            _ => None,
        }
        .ok_or_else(refused)?
        .find(finds)
        .await
        .map_err(|_| refused())?
        .ok_or_else(refused)?;

        if !found.contains(&entry) {
            found.push(entry);
        }
    }
    Ok(found)
}

/// The longest name a project's file or link may have.
pub const RESOURCE_NAME_LIMIT: usize = 255;

fn resources(field: &str, value: &Value) -> Result<Vec<(String, String)>, Refused> {
    let items = match value {
        Value::Null => return Ok(Vec::new()),
        Value::Array(items) => items,
        _ => return Err(Refused::new(field, format!("{field} must be a list."))),
    };
    let mut pairs: Vec<(String, String)> = Vec::new();
    for item in items {
        let (name, url) = match item {
            Value::Object(object) => (object.get("name"), object.get("url")),
            Value::Array(pair) if pair.len() == 2 => (pair.first(), pair.get(1)),
            _ => {
                return Err(Refused::new(
                    field,
                    format!("Each of {field} must be a name and a link."),
                ));
            }
        };
        let name = name.and_then(Value::as_str).map(str::trim).unwrap_or("");
        if name.is_empty() || name.chars().count() > RESOURCE_NAME_LIMIT {
            return Err(Refused::new(
                field,
                format!(
                    "Each of {field} needs a name of at most {RESOURCE_NAME_LIMIT} characters."
                ),
            ));
        }
        if pairs.iter().any(|(seen, _)| seen == name) {
            return Err(Refused::new(
                field,
                format!("Each of {field} needs a name of its own."),
            ));
        }
        let url = url.and_then(Value::as_str).map(str::trim).unwrap_or("");
        if !crate::web_address::is_web_address(url) {
            return Err(Refused::new(
                field,
                format!("Each of {field} needs a whole web address."),
            ));
        }
        pairs.push((name.to_string(), url.to_string()));
    }
    Ok(pairs)
}

async fn point(field: &str, value: &Value) -> Result<Option<String>, Refused> {
    if blank(value) {
        return Ok(None);
    }
    crate::coverage::point(db(), value)
        .await
        .map(Some)
        .map_err(|_| Refused::new(field, format!("{field} must be a GeoJSON Point.")))
}

async fn area(field: &str, value: &Value) -> Result<Option<String>, Refused> {
    if blank(value) {
        return Ok(None);
    }
    crate::coverage::multipolygon(db(), value)
        .await
        .map(Some)
        .map_err(|_| {
            Refused::new(
                field,
                format!("{field} must be a GeoJSON Polygon or MultiPolygon."),
            )
        })
}

/// The tags a partner sent: those it may set, and SciStarter's own
/// ([`crate::tag::is_hidden`]), which it may not, and which are left out.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct SentTags {
    pub tags: Vec<String>,
    pub left_out: Vec<String>,
}

impl SentTags {
    /// The tags in `value`: a list of words, or text separated by commas;
    /// null for none. `None` for anything else. Each is read in the form
    /// tags are stored in ([`normalize_tag`]) before it's judged.
    pub fn read(value: &Value) -> Option<SentTags> {
        let words: Vec<&str> = match value {
            Value::Null => Vec::new(),
            Value::String(text) => text.split(',').collect(),
            Value::Array(items) => items.iter().map(Value::as_str).collect::<Option<_>>()?,
            _ => return None,
        };

        let mut sent = SentTags::default();
        for tag in words.into_iter().map(normalize_tag) {
            if crate::tag::is_hidden(&tag) {
                sent.left_out.push(tag);
            } else if !tag.is_empty() && !sent.tags.contains(&tag) {
                sent.tags.push(tag);
            }
        }
        Some(sent)
    }

    /// The tags a record holding `stored` has once these take their place:
    /// these, and SciStarter's own from `stored`, as the forms keep them.
    pub fn replacing<'a, Set: FromIterator<InsensitiveString>>(
        &self,
        stored: impl IntoIterator<Item = &'a InsensitiveString>,
    ) -> Set {
        crate::tag::as_set_by(
            self.tags.iter().map(String::as_str),
            stored.into_iter().map(InsensitiveString::as_str),
            false,
        )
    }

    /// Note the tags left out.
    pub fn note(&self, field: &str, notes: &mut Notes) {
        for tag in &self.left_out {
            notes.leave_out(field, Value::from(tag.as_str()));
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use assert2::check;
    use serde_json::json;

    use super::*;

    fn stored(tags: &[&str]) -> HashSet<InsensitiveString> {
        tags.iter()
            .map(|&tag| InsensitiveString::from(tag))
            .collect()
    }

    fn sorted(tags: HashSet<InsensitiveString>) -> Vec<String> {
        let mut tags: Vec<String> = tags.into_iter().map(String::from).collect();
        tags.sort();
        tags
    }

    /// The event types as orrery's core 0320 left them: BioBlitz and the
    /// venue Library merged into Hands-on activities and the program
    /// Library events, the latter not yet deprecated in the copy here.
    fn event_types() -> ChoiceLists {
        let mut bioblitz = ChoiceValue::sample(
            ChoiceList::EventFormat,
            "bioblitz",
            "BioBlitz / Field Event",
            Some(187),
        );
        bioblitz.deprecated = Some(TimeString::now());
        ChoiceLists::of([
            ChoiceValue::sample(
                ChoiceList::EventFormat,
                "nature-monitoring",
                "Hands-on Citizen Science",
                Some(404),
            ),
            bioblitz,
            ChoiceValue::sample(
                ChoiceList::EventProgram,
                "scistarter-library-network",
                "Library events",
                Some(462),
            ),
            ChoiceValue::sample(ChoiceList::EventVenue, "library", "Library", Some(406)),
        ])
    }

    fn slugs_meant(from: Listing, lists: &ChoiceLists, item: Value) -> Vec<String> {
        from.find_meant(lists, &item)
            .into_iter()
            .map(|picked| match picked {
                Picked::Choice(value) => value.slug,
                Picked::Entry(_, name) => name.to_string(),
            })
            .collect()
    }

    #[test]
    fn an_event_type_merged_into_another_is_the_one_it_became() {
        let lists = event_types();
        for sent in [
            json!(187),
            json!("187"),
            json!("BioBlitz"),
            json!("bioblitz / field event"),
        ] {
            check!(
                slugs_meant(Listing::EventTypes, &lists, sent.clone()) == ["nature-monitoring"],
                "{sent}"
            );
        }
        // Whatever the copy here has called it yet.
        for sent in [json!("Hands-on activities"), json!("Nature monitoring")] {
            check!(slugs_meant(Listing::EventTypes, &lists, sent) == ["nature-monitoring"]);
        }
        for sent in [json!(406), json!("Library"), json!("Hosted by a Library")] {
            check!(
                slugs_meant(Listing::EventTypes, &lists, sent.clone())
                    == ["scistarter-library-network"],
                "{sent}"
            );
        }
        // A field of the venues alone can't pick the program it became.
        check!(
            slugs_meant(Listing::Choice(ChoiceList::EventVenue), &lists, json!(406)) == ["library"]
        );
    }

    #[test]
    fn tags_come_as_a_list_or_as_text_separated_by_commas() {
        let listed = SentTags::read(&json!(["birds", " water ", "", "birds"])).unwrap();
        check!(listed.tags == ["birds", "water"]);
        let typed = SentTags::read(&json!("birds, water,,birds")).unwrap();
        check!(typed == listed);
        check!(SentTags::read(&json!(null)).unwrap() == SentTags::default());
    }

    #[test]
    fn tags_of_any_other_shape_are_refused() {
        check!(SentTags::read(&json!(7)).is_none());
        check!(SentTags::read(&json!(["birds", 7])).is_none());
        check!(SentTags::read(&json!({"tag": "birds"})).is_none());
    }

    #[test]
    fn scistarters_own_tags_are_left_out() {
        let sent = SentTags::read(&json!("birds, _nasa, Internal_review, #_NASA")).unwrap();
        check!(sent.tags == ["birds"]);
        check!(sent.left_out == ["_nasa", "internal_review", "_nasa"]);
    }

    #[test]
    fn tags_are_judged_as_they_are_stored() {
        let sent = SentTags::read(&json!(["#Birds", "birds", " BIRDS "])).unwrap();
        check!(sent.tags == ["birds"]);
    }

    #[test]
    fn tags_sent_replace_all_but_scistarters_own() {
        let sent = SentTags::read(&json!(["Water", "soil"])).unwrap();
        let tags = sent.replacing(&stored(&["birds", "_nasa", "internal_review"]));
        check!(sorted(tags) == ["_nasa", "internal_review", "soil", "water"]);
        let none = SentTags::read(&json!(null)).unwrap();
        check!(sorted(none.replacing(&stored(&["birds", "_nasa"]))) == ["_nasa"]);
    }

    #[test]
    fn text_is_text_or_null_within_its_limit() {
        check!(text("goal", &json!("Map bees"), None) == Ok("Map bees".into()));
        check!(text("goal", &json!(null), None) == Ok(String::new()));
        check!(text("goal", &json!(7), None).is_err());
        check!(text("limited_to", &json!(" abc "), Some(3)) == Ok("abc".into()));
        check!(text("name", &json!("Monarch Blitz \n"), None) == Ok("Monarch Blitz".into()));
        check!(text("limited_to", &json!("abcd"), Some(3)).is_err());
    }

    #[test]
    fn a_link_is_whole_or_blank() {
        check!(link("url", &json!(" https://example.org ")) == Ok("https://example.org".into()));
        check!(link("url", &json!("")) == Ok(String::new()));
        let refused = link("url", &json!("example.org")).unwrap_err();
        check!(refused.field == "url");
    }

    #[test]
    fn an_email_is_plausible_or_blank() {
        check!(email("contact_email", &json!("a@example.org")).is_ok());
        check!(email("contact_email", &json!("")).is_ok());
        check!(email("contact_email", &json!("a@b")).is_err());
    }

    #[test]
    fn flags_take_pythons_words() {
        for yes in [
            json!(true),
            json!(1),
            json!("yes"),
            json!(" TRUE "),
            json!("1"),
        ] {
            check!(flag("indoors", &yes) == Ok(true), "{yes}");
        }
        for no in [
            json!(false),
            json!(0),
            json!("no"),
            json!("False"),
            json!("0"),
        ] {
            check!(flag("indoors", &no) == Ok(false), "{no}");
        }
        for neither in [json!(2), json!("maybe"), json!(null), json!([])] {
            check!(flag("indoors", &neither).is_err(), "{neither}");
        }
    }

    const ANSWERS: FixedAnswers = &[(Fixed::Word("free"), "Free"), (Fixed::Word("paid"), "Paid")];
    const CODES: FixedAnswers = &[(Fixed::Code(1), "Easy"), (Fixed::Code(3), "Difficult")];

    #[test]
    fn a_fixed_answer_is_one_of_its_set() {
        check!(fixed("admission", &json!("free"), ANSWERS) == Ok(Some(Fixed::Word("free"))));
        check!(
            fixed("admission", &json!({"value": "paid"}), ANSWERS) == Ok(Some(Fixed::Word("paid")))
        );
        check!(fixed("admission", &json!(""), ANSWERS) == Ok(None));
        check!(fixed("difficulty", &json!("3"), CODES) == Ok(Some(Fixed::Code(3))));
        let refused = fixed("admission", &json!("Free"), ANSWERS).unwrap_err();
        check!(refused.message == r#"admission must be one of "free", "paid"."#);
    }

    const STATUSES: FixedAnswers = &[(Fixed::Code(0), "Pending"), (Fixed::Code(5), "Hidden")];
    const STATUS_WORDS: &[(&str, i64)] = &[("pending", 0)];

    #[test]
    fn a_code_is_a_number_of_its_set_or_any_word() {
        let read = |value| coded("status", &value, STATUSES, STATUS_WORDS, 5, "pending");
        check!(read(json!(0)) == Ok(Some(Fixed::Code(0))));
        check!(read(json!("PENDING")) == Ok(Some(Fixed::Code(0))));
        check!(read(json!("retired")) == Ok(Some(Fixed::Code(5))));
        check!(read(json!("0")) == Ok(Some(Fixed::Code(5))));
        check!(
            read(json!(3)).unwrap_err().message
                == r#"status must be a word, such as "pending", or a number from 0 to 5."#
        );
        check!(read(json!(true)).is_err());
    }

    #[test]
    fn a_date_is_noon_utc_on_its_day() {
        let noon = date("begin", &json!("2027-03-01")).unwrap().unwrap();
        check!(noon.parse::<jiff::Timestamp>().unwrap().to_string() == "2027-03-01T12:00:00Z");
        check!(date("begin", &json!("2027-02-30")).is_err());
        check!(date("begin", &json!("")) == Ok(None));
    }

    #[test]
    fn a_moment_is_milliseconds_or_iso_8601() {
        let at = |value| {
            moment("begin", &value)
                .unwrap()
                .unwrap()
                .parse::<jiff::Timestamp>()
                .unwrap()
                .to_string()
        };
        check!(at(json!(1_800_000_000_000_i64)) == "2027-01-15T08:00:00Z");
        check!(at(json!("1800000000000")) == "2027-01-15T08:00:00Z");
        check!(at(json!("2027-04-18T10:00:00-04:00")) == "2027-04-18T14:00:00Z");
        check!(at(json!("2027-04-18T10:00:00")) == "2027-04-18T10:00:00Z");
        check!(at(json!("2027-04-18")) == "2027-04-18T00:00:00Z");
        check!(at(json!(1_800_000_000_000.9)) == "2027-01-15T08:00:00Z");
        check!(moment("begin", &json!("soon")).is_err());
        check!(moment("begin", &json!(true)).is_err());
    }

    #[test]
    fn whole_numbers_stay_in_range() {
        check!(whole("month_completed", &json!(12), 1, 12) == Ok(Some(12)));
        check!(whole("month_completed", &json!("3"), 1, 12) == Ok(Some(3)));
        check!(whole("month_completed", &json!(13), 1, 12).is_err());
        check!(whole("month_completed", &json!(true), 1, 12).is_err());
    }

    #[test]
    fn amounts_are_money_and_never_negative() {
        check!(amount("total_expense", &json!("$1,250.50")) == Ok(Some(1250.5)));
        check!(amount("total_expense", &json!(12)) == Ok(Some(12.0)));
        check!(amount("total_expense", &json!("-1")).is_err());
        check!(amount("total_expense", &json!("lots")).is_err());
    }

    #[test]
    fn resources_are_named_links() {
        let pairs = resources(
            "participant_files",
            &json!([["Guide", "https://example.org/g.pdf"], {"name": "Sheet", "url": "https://example.org/s"}]),
        )
        .unwrap();
        check!(pairs.len() == 2);
        check!(resources("participant_files", &json!([["Guide", "x"]])).is_err());
        check!(
            resources(
                "participant_files",
                &json!([["A", "https://a.org"], ["A", "https://b.org"]])
            )
            .is_err()
        );
    }

    const SIZES: Vocabulary = Vocabulary(&[(1, "Small"), (2, "Large")]);

    #[test]
    fn a_vocabulary_is_picked_from_by_id_or_name() {
        let lists = ChoiceLists::default();
        let mut notes = Notes::default();
        let picked = listed(
            "sizes",
            &json!([2, "small", "huge", "2"]),
            Listing::Vocabulary(SIZES),
            &lists,
            &mut notes,
        );
        check!(picked == [Picked::Entry(2, "Large"), Picked::Entry(1, "Small")]);
        check!(notes.left_out["sizes"] == [json!("huge")]);
    }

    fn value(list: ChoiceList, slug: &str, name: &str, orrery_id: Option<i64>) -> ChoiceValue {
        ChoiceValue::sample(list, slug, name, orrery_id)
    }

    #[test]
    fn a_choice_list_is_picked_from_by_id_name_or_slug_while_offered() {
        let mut old = value(ChoiceList::Topic, "old", "Old", Some(3));
        old.deprecated = Some(TimeString::now());
        let lists = ChoiceLists::of([
            value(ChoiceList::Topic, "birds", "Birds", Some(11)),
            value(ChoiceList::Topic, "insects", "Insects & Pollinators", None),
            old,
        ]);
        let topics = Listing::Choice(ChoiceList::Topic);
        let mut notes = Notes::default();
        let picked = listed(
            "topics",
            &json!([11, "insects & pollinators", "birds", 3, "Old"]),
            topics,
            &lists,
            &mut notes,
        );
        let slugs: Vec<&str> = picked
            .iter()
            .map(|picked| match picked {
                Picked::Choice(value) => value.slug.as_str(),
                Picked::Entry(..) => "",
            })
            .collect();
        check!(slugs == ["birds", "insects"]);
        check!(notes.left_out["topics"] == [json!(3), json!("Old")]);
    }

    /// "Adults" and "Families", retired when the ages became age groups,
    /// are taken as the groups that stand for them: every one from 18, and
    /// every one.
    #[test]
    fn a_retired_audience_is_taken_as_the_ages_it_stood_for() {
        let lists = ChoiceLists::of(crate::audience::tests::audience_values());
        let ages = Listing::Choice(ChoiceList::Audience);
        let slugs = |sent: Value| -> Vec<String> {
            let mut notes = Notes::default();
            let picked = listed("audience", &sent, ages, &lists, &mut notes);
            check!(notes.left_out.is_empty());
            picked
                .into_iter()
                .map(|picked| match picked {
                    Picked::Choice(value) => value.slug,
                    Picked::Entry(..) => String::new(),
                })
                .collect()
        };
        check!(slugs(json!(["Adults"])) == ["ages-18-24", "ages-25-34", "ages-35-64", "ages-65"]);
        check!(
            slugs(json!([116, "Ages 25–34"]))
                == ["ages-18-24", "ages-25-34", "ages-35-64", "ages-65"]
        );
        check!(slugs(json!(["families"])).len() == 7);

        // Only the ages are so taken.
        let mut notes = Notes::default();
        let topics = ChoiceLists::of([{
            let mut old = value(ChoiceList::Topic, "old", "Old", Some(3));
            old.deprecated = Some(TimeString::now());
            old
        }]);
        check!(
            listed(
                "topics",
                &json!(["Old"]),
                Listing::Choice(ChoiceList::Topic),
                &topics,
                &mut notes
            )
            .is_empty()
        );
    }

    #[test]
    fn one_value_of_a_list_is_one() {
        let lists = ChoiceLists::default();
        let mut notes = Notes::default();
        let from = Listing::Vocabulary(SIZES);
        check!(
            one_listed("size", &json!("1"), from, &lists, &mut notes)
                == Ok(Some(Read::OneListed(Some(Picked::Entry(1, "Small")))))
        );
        check!(
            one_listed("size", &json!(""), from, &lists, &mut notes)
                == Ok(Some(Read::OneListed(None)))
        );
        check!(one_listed("size", &json!("Huge"), from, &lists, &mut notes) == Ok(None));
        check!(notes.left_out["size"] == [json!("Huge")]);
        check!(one_listed("size", &json!([1]), from, &lists, &mut notes).is_err());
    }
}
