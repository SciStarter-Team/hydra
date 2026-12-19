//! Whether what a finder's search found only through a description is
//! about what was searched for, as orrery's finder judges it
//! (`src/finder/relevance.rs` there). "rocks" is in MacroBlitz's
//! description ("turn over a few rocks"), but MacroBlitz is about water
//! insects; "frogs" is only in the Loudoun Amphibian Monitoring Program's,
//! and it's about frogs. Words can't tell the two apart, so a language
//! model is asked ([`FINDER_RELEVANCE`]), and what it judges off topic is
//! left out of the search ([`FinderQuery::judged`](super::query::FinderQuery::judged)).
//!
//! Only weak matches are asked about: a term in a name or a summary (what a
//! project or event says of itself besides its description) always counts
//! (`strong` in [`push_matched_table`](super::query::push_matched_table)).
//! The model is asked about [`CHUNK`] at a time, every chunk at once, and
//! the search waits [`WAIT`] for its verdicts: what isn't judged by then is
//! kept. Each verdict is kept ([`Verdicts`]) for as long as the
//! instructions and what the model was shown stay the same, so later pages
//! and searches cost nothing, and those that come after the search has
//! stopped waiting serve the next one. When the model can't be asked,
//! everything found is kept.
//!
//! The instructions, the form and what the model is shown are orrery's,
//! copied: `frontend/finder-relevance.txt` is a verbatim copy of its
//! `INSTRUCTIONS`, so change them there and copy them here. Each side keeps
//! its own verdicts.

use std::collections::{HashMap, HashSet};
use std::net::IpAddr;
use std::sync::LazyLock;
use std::time::Duration;

use anyhow::Error;
use common::{
    request_kind::RequestKind, shared::db, timestring::TimeString, transaction::Immediate,
};
use futures::stream::{FuturesUnordered, StreamExt};
use jiff::{Timestamp, ToSpan};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};
use sqlx::{QueryBuilder, Row, Sqlite, SqlitePool};
use tokio::time::Instant;
use ulid::Ulid;

use super::{
    query::weak_matches,
    words::{self, Reading, Term, forms, typed},
};
use crate::{
    llm::{
        FINDER_RELEVANCE,
        form::{Form, fill_in},
        spending::Asker,
    },
    peering::LoadStorePeered,
};

/// Whose search's weak matches are judged, if anyone's.
#[derive(Debug, Clone)]
pub enum Judge {
    /// Nobody's: a crawler, a browser loading ahead, or something other
    /// than a finder's page (the API, the concierge, tests).
    Skip,

    /// Someone looking at a finder, whose asks it's counted against.
    For(Asker),
}

impl Judge {
    /// The judge for a request for a finder's page: someone following a
    /// link or sending the form, by the shared request rules
    /// (`common::request_kind`), is judged for; anything else isn't.
    pub fn of(req: &poem::Request, person: Option<Ulid>, visitor: Option<IpAddr>) -> Judge {
        match crate::request_kind::evidence(req).kind() {
            RequestKind::Click => Judge::For(Asker::of(person, visitor)),
            RequestKind::Prefetch
            | RequestKind::Probe
            | RequestKind::Embed
            | RequestKind::Automated => Judge::Skip,
        }
    }
}

/// The most weak matches a search asks about, the most relevant first; any
/// beyond them are kept unasked.
pub const MOST: usize = 100;

/// How many candidates the model is asked about at once. Asks are made all
/// at once, and the model, thinking first, takes about 3 seconds over 5
/// (6 over 10, 7 over 20; orrery's measures, Dec 18 2026).
const CHUNK: usize = 5;

/// How long a search waits for the model's verdicts.
const WAIT: Duration = Duration::from_secs(4);

/// The most of a description the model is shown of one candidate.
const EXCERPT: usize = 300;

/// The most of what a candidate says it's about that the model is shown.
const ABOUT: usize = 200;

/// How long a verdict is kept without being judged again. It still counts
/// until then only while what it was judged on is unchanged ([`digest`]);
/// one let go is asked again when it's next wanted.
const KEPT_FOR_DAYS: i64 = 180;

/// What the model is told: orrery's `INSTRUCTIONS`, copied.
const INSTRUCTIONS: &str = include_str!("../../finder-relevance.txt");

static FORM: LazyLock<Form> = LazyLock::new(|| Form {
    name: "judge_results",
    description: "The candidates that aren't about what was searched for.",
    schema: json!({
        "type": "object",
        "properties": {
            "off_topic": {
                "type": "array",
                "items": {"type": "integer"},
                "description": "The numbers of the candidates that aren't about the search."
            }
        },
        "required": ["off_topic"],
        "additionalProperties": false
    }),
});

/// The form, filled in.
#[derive(Deserialize)]
struct Answer {
    off_topic: Vec<i64>,
}

/// What `judge` leaves out of a search read as `reading`: of its weak
/// matches among what `push_listed` lists ([`weak_matches`]), those judged
/// not about its terms, by id, sorted. None, when the judge is nobody or
/// can't be asked, or the search has no words.
pub async fn left_out(
    judge: &Judge,
    reading: &Reading,
    push_listed: impl FnOnce(&mut QueryBuilder<Sqlite>),
) -> Vec<String> {
    let Judge::For(asker) = judge else {
        return Vec::new();
    };
    if reading.terms.is_empty() {
        return Vec::new();
    }
    match weak_matches(db(), reading, push_listed).await {
        Ok(weak) => off_topic(asker, reading, &weak).await,
        Err(err) => {
            tracing::warn!(?err, "finder relevance not judged");
            Vec::new()
        }
    }
}

/// Which of `weak`, a search's weak matches by id, the most relevant first,
/// aren't about `reading`'s terms, sorted, asked for `asker`: none, when
/// the model can't be asked.
async fn off_topic(asker: &Asker, reading: &Reading, weak: &[String]) -> Vec<String> {
    if weak.is_empty() {
        return Vec::new();
    }
    match judged(asker, reading, weak).await {
        Ok(off) => {
            let mut off: Vec<String> = off.into_iter().collect();
            off.sort();
            off
        }
        Err(err) => {
            tracing::warn!(?err, "finder relevance not judged");
            Vec::new()
        }
    }
}

/// A weak match as the model is shown it.
#[derive(Debug, Clone)]
struct Candidate {
    id: String,
    shown: String,

    /// What its verdict is kept by ([`digest`]).
    digest: String,
}

/// Which of `ids` aren't about `reading`'s terms: as judged before, or as
/// the model judges now, [`CHUNK`] at a time, all at once. What isn't
/// judged within [`WAIT`] counts as about them, and its verdict, when it
/// comes, is kept for the next search.
async fn judged(
    asker: &Asker,
    reading: &Reading,
    ids: &[String],
) -> Result<HashSet<String>, Error> {
    let search = key(reading);
    let terms = shown_terms(reading);
    let said = said(db(), ids).await?;
    let candidates = ids.iter().filter_map(|id| said.get(id)).map(|said| {
        let shown = shown(said, reading);
        Candidate {
            id: said.id.clone(),
            digest: digest(&shown),
            shown,
        }
    });

    let kept = Verdicts::load((search.clone(), ids.to_vec())).await?;
    let kept: HashMap<&str, &Verdict> = kept
        .verdicts
        .iter()
        .map(|verdict| (verdict.entity_id.as_str(), verdict))
        .collect();

    let mut off = HashSet::new();
    let mut unjudged = Vec::new();
    for candidate in candidates {
        match kept.get(candidate.id.as_str()) {
            Some(verdict) if verdict.digest == candidate.digest => {
                if !verdict.on_topic {
                    off.insert(candidate.id);
                }
            }
            _ => unjudged.push(candidate),
        }
    }
    if unjudged.is_empty() {
        return Ok(off);
    }

    let asks = unjudged.len().div_ceil(CHUNK);
    let mut asking: FuturesUnordered<_> = unjudged
        .chunks(CHUNK)
        .map(|chunk| {
            tokio::spawn(judge_chunk(
                asker.clone(),
                search.clone(),
                terms.clone(),
                chunk.to_vec(),
            ))
        })
        .collect();
    let deadline = Instant::now() + WAIT;
    while let Ok(Some(finished)) = tokio::time::timeout_at(deadline, asking.next()).await {
        if let Ok(judged_off) = finished {
            off.extend(judged_off);
        }
    }
    if !asking.is_empty() {
        tracing::info!(
            terms,
            unanswered = asking.len(),
            asks,
            "finder relevance asks not answered within {WAIT:?}"
        );
    }
    Ok(off)
}

/// Which of `chunk` the model judges aren't about `terms`, its verdicts
/// kept under `search`; none, when it can't be asked.
async fn judge_chunk(
    asker: Asker,
    search: String,
    terms: String,
    chunk: Vec<Candidate>,
) -> HashSet<String> {
    let Some(answer) = ask(&asker, &terms, &chunk).await else {
        return HashSet::new();
    };
    let verdicts = Verdicts {
        search,
        verdicts: verdicts_of(&chunk, &answer, TimeString::now()),
    };
    let off: HashSet<String> = verdicts
        .verdicts
        .iter()
        .filter(|verdict| !verdict.on_topic)
        .map(|verdict| verdict.entity_id.clone())
        .collect();
    tracing::info!(
        terms,
        judged = chunk.len(),
        off_topic = off.len(),
        "finder relevance judged"
    );
    if let Err(err) = verdicts.store().await {
        tracing::warn!(?err, terms, "finder relevance verdicts not kept");
    }
    off
}

/// The verdicts `answer` gives `chunk`, numbered from 1 in its order: off
/// topic what it names, on topic the rest. A number naming no candidate
/// names nothing.
fn verdicts_of(chunk: &[Candidate], answer: &Answer, judged: TimeString) -> Vec<Verdict> {
    let off: HashSet<i64> = answer.off_topic.iter().copied().collect();
    chunk
        .iter()
        .zip(1i64..)
        .map(|(candidate, number)| Verdict {
            entity_id: candidate.id.clone(),
            digest: candidate.digest.clone(),
            on_topic: !off.contains(&number),
            judged: judged.clone(),
        })
        .collect()
}

/// The model's answer about `candidates`, numbered from 1 in their order,
/// or nothing when it can't be had.
async fn ask(asker: &Asker, terms: &str, candidates: &[Candidate]) -> Option<Answer> {
    let shown: Vec<&str> = candidates
        .iter()
        .map(|candidate| candidate.shown.as_str())
        .collect();
    let question = question(terms, &shown);

    match fill_in(&FINDER_RELEVANCE, asker, INSTRUCTIONS, &question, &FORM)
        .await
        .map(serde_json::from_value::<Answer>)
    {
        Ok(Ok(answer)) => Some(answer),
        Ok(Err(err)) => {
            tracing::warn!(?err, terms, "finder relevance answer unreadable");
            None
        }
        Err(unanswered) => {
            tracing::info!(terms, "finder relevance not judged: {unanswered}");
            None
        }
    }
}

/// What the model is asked: the search's terms, then each candidate as
/// it's shown, numbered from 1.
fn question(terms: &str, shown: &[&str]) -> String {
    let mut question = format!("Search terms: {terms}\n\nCandidates:\n");
    for (at, shown) in shown.iter().enumerate() {
        question.push_str(&format!("\n{}. {shown}\n", at + 1));
    }
    question
}

/// The search's terms as one key, however they were typed: each word as
/// all its forms, each synonym group as its first entry, sorted.
fn key(reading: &Reading) -> String {
    let mut terms: Vec<String> = reading
        .terms
        .iter()
        .map(|term| match term {
            Term::Word(word) => forms(word).join("|"),
            Term::Group(group) => words::entries(*group)
                .first()
                .map(|entry| format!("={}", entry.join(" ")))
                .unwrap_or_default(),
        })
        .collect();
    terms.sort();
    terms.join(" + ")
}

/// The search's terms as the model is shown them: each word as typed, each
/// synonym group as its entries.
fn shown_terms(reading: &Reading) -> String {
    reading
        .terms
        .iter()
        .map(|term| match term {
            Term::Word(word) => word.clone(),
            Term::Group(group) => words::entries(*group)
                .iter()
                .map(|entry| entry.join(" "))
                .collect::<Vec<_>>()
                .join(" or "),
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// What one project or event says of itself, as the model is shown it.
#[derive(Debug, Clone)]
struct Said {
    id: String,
    name: String,

    /// What it says it's about besides its description: a project's goal
    /// and task, an event's types and topics.
    about: Vec<String>,

    /// Its description, as a visitor reads it, as it's searched.
    description: String,
}

/// What the projects and events `ids` say of themselves, by id; any that's
/// gone, left out.
async fn said(pool: &SqlitePool, ids: &[String]) -> Result<HashMap<String, Said>, Error> {
    let mut qb: QueryBuilder<Sqlite> = QueryBuilder::new(
        "SELECT DISTINCT e.target AS id, e.kind AS kind, \
         COALESCE(p.name, ev.name, '') AS name, \
         COALESCE(p.goal, '') AS goal, COALESCE(p.task, '') AS task, \
         COALESCE(c.names, '') AS choices, COALESCE(d.text, '') AS description \
         FROM entities e \
         LEFT JOIN projects p ON e.kind = 'Project' AND p.project_id = e.target \
         LEFT JOIN events ev ON e.kind = 'Event' AND ev.event_id = e.target \
         LEFT JOIN event_searched_choices c ON e.kind = 'Event' AND c.event_id = e.target \
         LEFT JOIN entities_fts_descriptions d ON d.entity_type = e.kind AND d.target = e.target \
         WHERE e.kind IN ('Project', 'Event') AND e.target IN (",
    );
    let mut listed = qb.separated(", ");
    for id in ids {
        listed.push_bind(id.clone());
    }
    qb.push(")");

    let rows = qb.build().fetch_all(pool).await?;
    Ok(rows
        .iter()
        .map(|row| {
            let get = |column: &str| row.get::<String, _>(column);
            let about = match get("kind").as_str() {
                "Event" => vec![get("choices")],
                _ => vec![get("goal"), get("task")],
            };
            let said = Said {
                id: get("id"),
                name: get("name"),
                about,
                description: get("description"),
            };
            (said.id.clone(), said)
        })
        .collect())
}

/// A candidate as the model is shown it: its name, what it says it's
/// about, and the sentences of its description that have a term.
fn shown(said: &Said, reading: &Reading) -> String {
    let about: Vec<&str> = said
        .about
        .iter()
        .map(|part| part.trim())
        .filter(|part| !part.is_empty())
        .collect();
    let mut shown = said.name.trim().to_owned();
    if !about.is_empty() {
        shown.push_str("\nAbout: ");
        shown.push_str(&cut(&about.join("; "), ABOUT));
    }
    shown.push_str("\nDescription: ");
    shown.push_str(&excerpt(&said.description, reading));
    shown
}

/// The digest a verdict is kept by: of the instructions and of what the
/// model was shown of the candidate.
fn digest(shown: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(INSTRUCTIONS.as_bytes());
    hasher.update([0]);
    hasher.update(shown.as_bytes());
    hex::encode(hasher.finalize())
}

/// The sentences of `description` that have one of `reading`'s terms, up
/// to [`EXCERPT`] characters; or, when none does, its start.
fn excerpt(description: &str, reading: &Reading) -> String {
    let wanted: Vec<Vec<String>> = reading
        .terms
        .iter()
        .flat_map(|term| match term {
            Term::Word(word) => forms(word).into_iter().map(|form| vec![form]).collect(),
            Term::Group(group) => words::entries(*group).to_vec(),
        })
        .filter(|entry| !entry.is_empty())
        .collect();
    let has_a_term = |sentence: &str| {
        let sentence = typed(sentence);
        wanted.iter().any(|entry| {
            sentence
                .windows(entry.len())
                .any(|window| window.iter().zip(entry).all(|(a, b)| a == b))
        })
    };

    let found: Vec<&str> = sentences(description)
        .filter(|sentence| has_a_term(sentence))
        .collect();
    if found.is_empty() {
        return cut(description.trim(), EXCERPT);
    }
    cut(&found.join(" … "), EXCERPT)
}

/// `text`'s sentences: each ends at ".", "!" or "?" followed by a space
/// or the end, or at a line's end.
fn sentences(text: &str) -> impl Iterator<Item = &str> {
    let mut rest = text;
    std::iter::from_fn(move || {
        rest = rest.trim_start();
        if rest.is_empty() {
            return None;
        }
        let mut end = rest.len();
        let mut chars = rest.char_indices().peekable();
        while let Some((at, c)) = chars.next() {
            if c == '\n' {
                end = at;
                break;
            }
            if matches!(c, '.' | '!' | '?')
                && chars.peek().is_none_or(|(_, next)| next.is_whitespace())
            {
                end = at + c.len_utf8();
                break;
            }
        }
        let (sentence, after) = rest.split_at(end);
        rest = after;
        Some(sentence.trim())
    })
    .filter(|sentence| !sentence.is_empty())
}

/// `text`, cut to at most `most` characters with "…" where it's cut.
fn cut(text: &str, most: usize) -> String {
    if text.chars().count() <= most {
        return text.to_owned();
    }
    let kept: String = text.chars().take(most.saturating_sub(1)).collect();
    format!("{}…", kept.trim_end())
}

/// One verdict on one project or event, for one search.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Verdict {
    entity_id: String,

    /// Of what it was judged on ([`digest`]).
    digest: String,
    on_topic: bool,
    judged: TimeString,
}

/// Verdicts for one search (its [`key`]), kept in `finder_verdicts` on
/// every instance: those reached on one are sent to the others, so that a
/// search is judged once, wherever it's made.
#[derive(Debug, Serialize, Deserialize)]
pub struct Verdicts {
    search: String,
    verdicts: Vec<Verdict>,
}

impl LoadStorePeered for Verdicts {
    /// A search's key, and the ids of what's wanted of its verdicts.
    type DatabaseKey = (String, Vec<String>);

    const GROUP: &str = "finder_verdicts";

    async fn save_to_database(&self) -> Result<(), Error> {
        let mut tx = Immediate::begin_with_retry(db(), None, None).await?;
        for verdict in &self.verdicts {
            sqlx::query!(
                "INSERT INTO finder_verdicts (search, entity_id, digest, on_topic, judged)
                 VALUES (?, ?, ?, ?, ?)
                 ON CONFLICT (search, entity_id) DO UPDATE
                 SET digest = excluded.digest, on_topic = excluded.on_topic,
                     judged = excluded.judged",
                self.search,
                verdict.entity_id,
                verdict.digest,
                verdict.on_topic,
                verdict.judged,
            )
            .execute(&mut tx)
            .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    async fn read_from_database((search, ids): Self::DatabaseKey) -> Result<Self, Error> {
        let mut qb: QueryBuilder<Sqlite> = QueryBuilder::new(
            "SELECT entity_id, digest, on_topic, judged FROM finder_verdicts WHERE search = ",
        );
        qb.push_bind(search.clone());
        qb.push(" AND entity_id IN (");
        let mut listed = qb.separated(", ");
        for id in &ids {
            listed.push_bind(id.clone());
        }
        qb.push(")");
        let verdicts = qb
            .build()
            .fetch_all(db())
            .await?
            .iter()
            .map(|row| Verdict {
                entity_id: row.get("entity_id"),
                digest: row.get("digest"),
                on_topic: row.get("on_topic"),
                judged: row.get("judged"),
            })
            .collect();
        Ok(Verdicts { search, verdicts })
    }
}

/// Lets go, once a day, of the verdicts not judged within
/// [`KEPT_FOR_DAYS`]: this instance's copies, as every instance lets its
/// own go.
pub async fn let_go() {
    let mut daily = tokio::time::interval(Duration::from_secs(24 * 60 * 60));
    loop {
        daily.tick().await;
        let before = TimeString::from(
            Timestamp::now()
                .checked_sub((KEPT_FOR_DAYS * 24).hours())
                .unwrap_or(Timestamp::MIN),
        );
        let gone = sqlx::query!("DELETE FROM finder_verdicts WHERE judged < ?", before)
            .execute(db())
            .await;
        match gone {
            Ok(gone) if gone.rows_affected() > 0 => {
                tracing::info!(gone = gone.rows_affected(), "finder verdicts let go");
            }
            Ok(_) => {}
            Err(err) => tracing::warn!(?err, "finder verdicts not let go"),
        }
    }
}

#[cfg(test)]
mod tests;
