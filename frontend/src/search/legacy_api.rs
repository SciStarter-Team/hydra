//! orrery's JSON search API, `GET /p/finder`, kept for the partners and
//! scripts written against it. The /api page documents it as "Search
//! SciStarter's projects".
//!
//! Its parameters are orrery's (its `PublicParams`): `q` (or `phrase`);
//! `lat` and `lng`; `topic` and `activity` as orrery's choice ids, or exact
//! names; `tag`; `page`; the `projects` and `events` switches, which search
//! projects alone unless told otherwise; `all-status=true` to take in
//! projects of any status; and `format=csv`. The search is the Project
//! Finder's own ([`FinderQuery`]), ten results to a page as orrery gives
//! them, and each result carries orrery's names and shapes for the fields
//! hydra holds.

use std::collections::{BTreeSet, HashMap};

use anyhow::Error;
use common::shared::db;
use poem::{IntoResponse, Request, Response, handler, http::StatusCode, web::Json};
use serde_json::{Map, Value, json};
use url::form_urlencoded;

use super::query::{Filter, FinderQuery, Hit, HitKind, coordinate};
use crate::choice::{ChoiceList, ChoiceLists, ChoiceValue};
use crate::project::ProjectStatus;

/// How many records make a page, as orrery's API gave them: its callers
/// page through it ten at a time.
const PAGE_SIZE: u32 = 10;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Format {
    Json,
    Csv,
}

/// A request to the API, read as orrery read it.
#[derive(Debug)]
struct ApiQuery {
    finder: FinderQuery,
    page: u32,
    format: Format,
}

impl ApiQuery {
    /// Read the query string `query`, whose choices name values of `lists`.
    /// A parameter given more than once takes its last value, as Django's
    /// `QueryDict.get` does.
    fn parse(query: &str, lists: &ChoiceLists) -> Self {
        let pairs: Vec<(String, String)> = form_urlencoded::parse(query.as_bytes())
            .into_owned()
            .collect();
        let last = |key: &str| {
            pairs
                .iter()
                .rev()
                .find(|(held, _)| held == key)
                .map(|(_, value)| value.trim())
        };
        let switch = |key: &str, default: bool| last(key).map_or(default, |value| value == "true");

        // A choice orrery can't find matches no project, so one that names
        // nothing here is kept as given, and matches none either.
        let choice = |key: &str, values: &[ChoiceValue]| {
            last(key)
                .filter(|value| !value.is_empty())
                .map(|value| {
                    ChoiceValue::addressed(values, value)
                        .map_or(value, |value| value.slug.as_str())
                        .to_string()
                })
                .into_iter()
                .collect::<Vec<String>>()
        };

        let words = last("q")
            .filter(|q| !q.is_empty())
            .or_else(|| last("phrase"))
            .unwrap_or_default();

        let finder = FinderQuery {
            phrase: words.to_string(),
            longitude: coordinate(last("lng")),
            latitude: coordinate(last("lat")),
            topic: choice("topic", lists.get(ChoiceList::Topic)),
            activity: choice("activity", lists.get(ChoiceList::Activity)),
            tag: last("tag").unwrap_or_default().to_string(),
            projects: switch("projects", true),
            events: switch("events", false),
            filters: if switch("all-status", false) {
                vec![Filter::AllStatuses]
            } else {
                Vec::new()
            },
            ..FinderQuery::default()
        }
        .as_meant(lists);

        let page = last("page")
            .and_then(|page| page.parse::<u32>().ok())
            .unwrap_or(1)
            .max(1);

        let format = match last("format") {
            Some("csv") => Format::Csv,
            _ => Format::Json,
        };

        ApiQuery {
            finder,
            page,
            format,
        }
    }
}

#[handler]
pub async fn handle(req: &Request) -> Result<Response, poem::Error> {
    let lists = ChoiceLists::load().await.map_err(internal)?;
    let query = ApiQuery::parse(req.uri().query().unwrap_or(""), &lists);

    let found = query
        .finder
        .page(query.page, PAGE_SIZE)
        .await
        .map_err(internal)?;

    let entities = entity_records(&found.hits).await.map_err(internal)?;

    match query.format {
        Format::Json => Ok(Json(json!({
            "name": "Matches",
            "total": found.total,
            "page": found.page,
            "entities": entities,
        }))
        .into_response()),

        // orrery answered a page past the end with a 404 rather than an
        // empty file.
        Format::Csv if entities.is_empty() => Ok(StatusCode::NOT_FOUND
            .with_body("No data for page")
            .into_response()),

        Format::Csv => Ok(csv_page(&entities)
            .map_err(internal)?
            .with_content_type("text/csv; charset=utf-8")
            .with_header(
                "Content-Disposition",
                format!("attachment; filename=\"page-{}.csv\"", query.page),
            )
            .into_response()),
    }
}

fn internal(err: impl std::fmt::Display) -> poem::Error {
    tracing::error!("/p/finder search error: {err}");
    poem::Error::from_string(err.to_string(), StatusCode::INTERNAL_SERVER_ERROR)
}

/// The search's results, each as orrery's API described it, in the search's
/// order.
async fn entity_records(hits: &[Hit]) -> Result<Vec<Map<String, Value>>, Error> {
    let slugs = |kind: HitKind| -> Result<String, Error> {
        Ok(serde_json::to_string(
            &hits
                .iter()
                .filter(|hit| hit.kind == kind)
                .map(|hit| hit.slug.as_str())
                .collect::<Vec<_>>(),
        )?)
    };

    let mut records = project_records(&slugs(HitKind::Project)?).await?;
    records.extend(event_records(&slugs(HitKind::Event)?).await?);

    Ok(hits
        .iter()
        .filter_map(|hit| {
            let mut record = records.remove(&(hit.kind, hit.slug.clone()))?;
            record.insert("link".into(), json!(hit.link()));
            Some(record)
        })
        .collect())
}

type Records = HashMap<(HitKind, String), Map<String, Value>>;

/// The fields every record carries, under orrery's names.
fn common_fields(kind: &str, slug: &str, name: &str) -> Map<String, Value> {
    let mut record = Map::new();
    record.insert("type".into(), json!(kind));
    record.insert("slug".into(), json!(slug));
    record.insert("name".into(), json!(name));
    record.insert("value".into(), json!(name));
    record.insert("publish".into(), json!(true));
    record
}

/// A point as orrery gave it, longitude first.
fn point(lng: Option<f64>, lat: Option<f64>) -> Value {
    match (lng, lat) {
        (Some(lng), Some(lat)) => json!([lng, lat]),
        _ => Value::Null,
    }
}

/// A choice field as orrery gave it: each value's id and name, by name.
fn choices(values: &[ChoiceValue]) -> Value {
    let mut values: Vec<&ChoiceValue> = values.iter().collect();
    values.sort_by(|a, b| a.name.cmp(&b.name));

    Value::Array(
        values
            .into_iter()
            .map(|value| value.partner_json("value", "label"))
            .collect(),
    )
}

fn status(status: ProjectStatus) -> Value {
    json!({"value": status.orrery_code(), "label": status.label()})
}

/// The projects among `slugs`, a JSON array, by kind and slug.
async fn project_records(slugs: &str) -> Result<Records, Error> {
    let rows = sqlx::query!(
        r#"SELECT
             e.slug AS "slug!",
             p.project_id AS "project_id!",
             p.legacy_v2_project_id,
             p.legacy_v1_project_id,
             p.name, p.url, p.image, p.image_credit, p.presenter, p.goal, p.task,
             p.description, p.origin, p.guid,
             p.status AS "status: ProjectStatus",
             p.how_to_join, p.signup_url, p.special_skills, p.gear,
             p.video_url, p.video_label, p.blog_url, p.twitter_name, p.facebook_page,
             p.address, p.city, p.state, p.zip, p.country,
             p.entirely_online AS "entirely_online: bool",
             p.indoors AS "indoors: bool",
             p.outdoors AS "outdoors: bool",
             p.is_affiliate AS "is_affiliate: bool",
             ST_X(p.point) AS "lng: f64",
             ST_Y(p.point) AS "lat: f64"
           FROM entities e
           JOIN projects p ON p.project_id = e.target
           WHERE e.kind = 'Project'
             AND e.slug IN (SELECT value FROM json_each(?))"#,
        slugs
    )
    .fetch_all(db())
    .await?;

    let ids: Vec<String> = rows.iter().map(|row| row.project_id.clone()).collect();
    let topics = ChoiceValue::picked_by_each(ChoiceList::Topic, &ids).await?;
    let activities = ChoiceValue::picked_by_each(ChoiceList::Activity, &ids).await?;
    let audiences = ChoiceValue::picked_by_each(ChoiceList::Audience, &ids).await?;

    let none = Vec::new();

    Ok(rows
        .into_iter()
        .map(|row| {
            let mut record = common_fields("Project", &row.slug, &row.name);
            record.insert("id".into(), json!(row.legacy_v2_project_id));
            record.insert("legacy_id".into(), json!(row.legacy_v1_project_id));
            record.insert("status".into(), status(row.status));
            record.insert(
                "topics".into(),
                choices(topics.get(&row.project_id).unwrap_or(&none)),
            );
            record.insert(
                "activities".into(),
                choices(activities.get(&row.project_id).unwrap_or(&none)),
            );
            record.insert(
                "audience".into(),
                choices(audiences.get(&row.project_id).unwrap_or(&none)),
            );
            record.insert("point".into(), point(row.lng, row.lat));

            for (field, value) in [
                ("url", row.url),
                ("image", row.image),
                ("image_credit", row.image_credit),
                ("presenter", row.presenter),
                ("goal", row.goal),
                ("task", row.task),
                ("description", row.description),
                ("origin", row.origin),
                ("guid", row.guid),
                ("how_to_join", row.how_to_join),
                ("signup_url", row.signup_url),
                ("special_skills", row.special_skills),
                ("gear", row.gear),
                ("video_url", row.video_url),
                ("video_label", row.video_label),
                ("blog_url", row.blog_url),
                ("twitter_name", row.twitter_name),
                ("facebook_page", row.facebook_page),
                ("address", row.address),
                ("city", row.city),
                ("state", row.state),
                ("zip", row.zip),
                ("country", row.country),
            ] {
                record.insert(field.into(), json!(value));
            }

            for (field, value) in [
                ("entirely_online", row.entirely_online),
                ("indoors", row.indoors),
                ("outdoors", row.outdoors),
                ("is_affiliate", row.is_affiliate),
            ] {
                record.insert(field.into(), json!(value));
            }

            ((HitKind::Project, row.slug), record)
        })
        .collect())
}

/// The events among `slugs`, a JSON array, by kind and slug, each with the
/// beginning of its next session as `begin`. An event has no orrery number
/// here, so its `id` is null.
async fn event_records(slugs: &str) -> Result<Records, Error> {
    let now = common::timestring::TimeString::now();
    let rows = sqlx::query!(
        r#"SELECT
             e.slug AS "slug!",
             (SELECT MIN(i."begin") FROM event_instances i
              WHERE i.event_id = v.event_id AND i."begin" >= ?2) AS "begin: String",
             v.name, v.url, v.image, v.image_credit, v.presenter, v.description,
             v.origin, v.how_to_join,
             v.address, v.city, v.state, v.zip, v.country,
             v.entirely_online AS "entirely_online: bool",
             ST_X(v.point) AS "lng: f64",
             ST_Y(v.point) AS "lat: f64"
           FROM entities e
           JOIN events v ON v.event_id = e.target
           WHERE e.kind = 'Event'
             AND e.slug IN (SELECT value FROM json_each(?1))"#,
        slugs,
        now
    )
    .fetch_all(db())
    .await?;

    Ok(rows
        .into_iter()
        .map(|row| {
            let mut record = common_fields("Event", &row.slug, &row.name);
            record.insert("id".into(), Value::Null);
            record.insert("point".into(), point(row.lng, row.lat));
            record.insert("entirely_online".into(), json!(row.entirely_online));
            record.insert("begin".into(), json!(row.begin));

            for (field, value) in [
                ("url", row.url),
                ("image", row.image),
                ("image_credit", row.image_credit),
                ("presenter", row.presenter),
                ("description", row.description),
                ("origin", row.origin),
                ("how_to_join", row.how_to_join),
                ("address", row.address),
                ("city", row.city),
                ("state", row.state),
                ("zip", row.zip),
                ("country", row.country),
            ] {
                record.insert(field.into(), json!(value));
            }

            ((HitKind::Event, row.slug), record)
        })
        .collect())
}

/// A page of records as CSV: a column for every field any of them has, in
/// alphabetical order as orrery's were. A list or object is written as JSON.
fn csv_page(records: &[Map<String, Value>]) -> Result<String, Error> {
    let columns: BTreeSet<&str> = records
        .iter()
        .flat_map(|record| record.keys().map(String::as_str))
        .collect();

    let mut out = csv::Writer::from_writer(Vec::new());
    out.write_record(&columns)?;

    for record in records {
        out.write_record(columns.iter().map(|column| match record.get(*column) {
            None | Some(Value::Null) => String::new(),
            Some(Value::String(text)) => text.clone(),
            Some(other) => other.to_string(),
        }))?;
    }

    Ok(String::from_utf8(out.into_inner()?)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use assert2::check;

    fn value(list: ChoiceList, id: i64, name: &str) -> ChoiceValue {
        ChoiceValue {
            list,
            slug: crate::slug::slugify(name),
            name: name.to_string(),
            position: id,
            orrery_id: Some(id),
            deprecated: None,
            age_from: None,
            audience_kind: None,
            other: false,
        }
    }

    /// The query read against a few of orrery's values.
    fn parse(query: &str) -> ApiQuery {
        let lists = ChoiceLists::of([
            value(ChoiceList::Topic, 11, "Birds"),
            value(ChoiceList::Topic, 13, "Astronomy & Space"),
            value(ChoiceList::Activity, 40, "On a hike"),
            value(ChoiceList::Activity, 34, "Exclusively virtual"),
        ]);

        ApiQuery::parse(query, &lists)
    }

    /// The retired activity "Exclusively virtual" is read as the Virtual
    /// filter, as orrery's `find_projects` reads it.
    #[test]
    fn the_retired_virtual_activity_is_the_virtual_filter() {
        let query = parse("activity=34");
        check!(query.finder.activity.is_empty());
        check!(query.finder.filters == [Filter::Online]);
    }

    #[test]
    fn a_search_is_read_with_orrerys_names_and_defaults() {
        let query = parse("q=butterfly&lat=35.78&lng=-78.64&topic=13&activity=40&tag=moth&page=2");

        check!(query.finder.phrase == "butterfly");
        check!(query.finder.latitude == Some(35.78));
        check!(query.finder.longitude == Some(-78.64));
        check!(query.finder.topic == ["astronomy-space"]);
        check!(query.finder.activity == ["on-a-hike"]);
        check!(query.finder.tag == "moth");
        check!(query.finder.filters.is_empty());
        check!(query.finder.projects);
        check!(!query.finder.events);
        check!(query.page == 2);
        check!(query.format == Format::Json);
    }

    #[test]
    fn phrase_stands_in_for_an_empty_q() {
        check!(parse("q=&phrase=amateur").finder.phrase == "amateur");
        check!(parse("q=moths&phrase=amateur").finder.phrase == "moths");
        check!(parse("").finder.phrase.is_empty());
    }

    #[test]
    fn a_choice_may_be_named_and_one_naming_nothing_matches_nothing() {
        check!(parse("topic=Birds").finder.topic == ["birds"]);
        check!(parse("topic=99999").finder.topic == ["99999"]);
        check!(parse("topic=").finder.topic.is_empty());
    }

    #[test]
    fn the_last_of_a_repeated_parameter_counts() {
        check!(parse("topic=13&topic=11").finder.topic == ["birds"]);
    }

    #[test]
    fn events_are_searched_only_when_asked_for() {
        let both = parse("events=true").finder;
        check!((both.projects, both.events) == (true, true));
        let events = parse("events=true&projects=false").finder;
        check!((events.projects, events.events) == (false, true));
        let neither = parse("projects=false").finder;
        check!((neither.projects, neither.events) == (false, false));
    }

    #[test]
    fn all_status_takes_in_projects_of_any_status() {
        check!(parse("all-status=true").finder.filters == [Filter::AllStatuses]);
        check!(parse("all-status=false").finder.filters.is_empty());
    }

    #[test]
    fn an_unreadable_or_zero_coordinate_or_page_is_ignored() {
        let query = parse("lat=north&lng=0&page=-3");

        check!(query.finder.latitude.is_none());
        check!(query.finder.longitude.is_none());
        check!(query.page == 1);
    }

    #[test]
    fn csv_is_asked_for_by_format() {
        check!(parse("format=csv").format == Format::Csv);
    }

    #[test]
    fn a_choice_field_carries_orrerys_ids() {
        check!(
            choices(&[
                value(ChoiceList::Topic, 13, "Astronomy & Space"),
                value(ChoiceList::Topic, 11, "Birds"),
            ]) == json!([
                {"value": 13, "label": "Astronomy & Space"},
                {"value": 11, "label": "Birds"},
            ])
        );
    }

    #[test]
    fn a_status_carries_orrerys_number_where_orrery_has_one() {
        check!(status(ProjectStatus::Complete) == json!({"value": 4, "label": "Complete"}));
        check!(status(ProjectStatus::Expired) == json!({"value": null, "label": "Expired"}));
    }

    #[test]
    fn a_csv_page_has_a_column_for_every_field_in_order() {
        let mut project = common_fields("Project", "ebutterfly", "eButterfly");
        project.insert("topics".into(), json!([{"value": 11, "label": "Birds"}]));
        let event = common_fields("Event", "bioblitz", "BioBlitz, \"the\" event");

        let csv = csv_page(&[project, event]).unwrap();
        let lines: Vec<&str> = csv.lines().collect();

        check!(lines[0] == "name,publish,slug,topics,type,value");
        check!(
            lines[1]
                == r#"eButterfly,true,ebutterfly,"[{""label"":""Birds"",""value"":11}]",Project,eButterfly"#
        );
        check!(
            lines[2]
                == r#""BioBlitz, ""the"" event",true,bioblitz,,Event,"BioBlitz, ""the"" event""#
        );
    }
}
