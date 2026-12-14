use crate::error::{LogServiceError, Result};
use common::badge::Badge;
use common::message::log::{
    AnalyticsQuery, AnalyticsResponse, Edit, GoUrlChartPoint, GoUrlStatsRequest,
    GoUrlStatsResponse, GoUrlTotalsRequest, GoUrlTotalsResponse, GoUrlViewEntry, Housekeeping,
    LastActiveEntry, LastActiveForRequest, LastActiveForResponse, LastChange, LastChangedRequest,
    LastChangedResponse, LastEdits, LastEditsRequest, PageChange, ParticipationByEmailEntry,
    ParticipationByEmailRequest, ParticipationByEmailResponse, ParticipationByUsersEntry,
    ParticipationByUsersRequest, ParticipationByUsersResponse, ParticipationSummaryEntry,
    ParticipationSummaryRequest, ParticipationSummaryResponse, RecentActivityItem,
    RecentActivityRequest, RecentActivityResponse, TopItemCount, TopPerformersQuery,
    UserFirstParticipationEntry, UserFirstParticipationRequest, UserFirstParticipationResponse,
    UsersActiveSinceRequest, UsersActiveSinceResponse, WeeklyCount,
};
use common::timestring::TimeString;
use datafusion::arrow::record_batch::RecordBatch;
use datafusion::functions_aggregate::expr_fn::count;
use datafusion::prelude::*;
use std::str::FromStr;

use crate::database::storage::Database;
use crate::database::tables::{ClickthroughRow, ParticipationRow};
use std::sync::Arc;

/// Validate a date/timestamp string that will be interpolated into a DataFusion
/// SQL literal.
///
/// Several analytics queries build their `WHERE \`when\` >= '{}'` bounds with
/// `format!` because DataFusion's `ctx.sql` does not take bind parameters here.
/// To keep that safe against SQL injection, we require the value to consist only
/// of characters that appear in an ISO-8601 date/timestamp. Any quote, comment,
/// or other metacharacter is rejected, so the value cannot break out of the
/// literal regardless of what an upstream caller passes.
fn validate_sql_date(value: &str) -> Result<&str> {
    let ok = !value.is_empty()
        && value.len() <= 40
        && value
            .chars()
            .all(|c| c.is_ascii_digit() || matches!(c, '-' | ':' | 'T' | 'Z' | ' ' | '.' | '+'));
    if ok {
        Ok(value)
    } else {
        Err(LogServiceError::Validation(format!(
            "invalid date value: {value:?}"
        )))
    }
}

/// Get clickthrough analytics using DataFusion with safe parameter binding on pre-computed summary tables
pub async fn get_clickthrough_analytics(
    database: Arc<Database>,
    query: AnalyticsQuery,
) -> Result<AnalyticsResponse> {
    let ctx = database.context();

    // Use safe parameter binding with DataFusion expressions
    let df = ctx
        .table("clickthrough_weekly_summary")
        .await?
        .filter(col("week_start").gt_eq(lit(&query.start_date)))?
        .filter(col("week_start").lt_eq(lit(&query.end_date)))?
        .select(vec![col("week_start"), col("count")])?
        .sort(vec![col("week_start").sort(true, true)])?;

    let batches = df.collect().await?;
    let weekly_counts = extract_weekly_counts_from_batches(batches)?;

    Ok(AnalyticsResponse::WeeklyCounts(weekly_counts))
}

/// Get join analytics using DataFusion with safe parameter binding on pre-computed summary tables
pub async fn get_join_analytics(
    database: Arc<Database>,
    query: AnalyticsQuery,
) -> Result<AnalyticsResponse> {
    let ctx = database.context();

    // Use safe parameter binding with DataFusion expressions
    let df = ctx
        .table("join_weekly_summary")
        .await?
        .filter(col("week_start").gt_eq(lit(&query.start_date)))?
        .filter(col("week_start").lt_eq(lit(&query.end_date)))?
        .select(vec![col("week_start"), col("count")])?
        .sort(vec![col("week_start").sort(true, true)])?;

    let batches = df.collect().await?;
    let weekly_counts = extract_weekly_counts_from_batches(batches)?;

    Ok(AnalyticsResponse::WeeklyCounts(weekly_counts))
}

/// Helper function to extract WeeklyCount data from Arrow RecordBatches
fn extract_weekly_counts_from_batches(batches: Vec<RecordBatch>) -> Result<Vec<WeeklyCount>> {
    use datafusion::arrow::array::{
        Array, Date32Array, Int64Array, StringArray, StringViewArray, TimestampNanosecondArray,
    };
    let mut weekly_counts = Vec::new();

    for batch in batches {
        if batch.num_rows() == 0 {
            continue;
        }

        let week_start_array = batch.column(0);
        let count_array = batch.column(1);

        // Convert Arrow arrays to WeeklyCount structs
        for i in 0..batch.num_rows() {
            let week_start = if let Some(string_array) =
                week_start_array.as_any().downcast_ref::<StringArray>()
            {
                string_array.value(i).to_string()
            } else if let Some(string_view_array) =
                week_start_array.as_any().downcast_ref::<StringViewArray>()
            {
                string_view_array.value(i).to_string()
            } else if let Some(date_array) = week_start_array.as_any().downcast_ref::<Date32Array>()
            {
                // Convert Date32 to string format (YYYY-MM-DD) using jiff
                let days_since_epoch = date_array.value(i);
                // Date32 is days since Unix epoch (1970-01-01)
                let unix_epoch = jiff::civil::Date::constant(1970, 1, 1);
                let date = unix_epoch
                    .checked_add(jiff::Span::new().days(days_since_epoch as i64))
                    .map_err(|_| {
                        LogServiceError::Analytics(format!(
                            "Invalid date value: {}",
                            days_since_epoch
                        ))
                    })?;
                date.to_string()
            } else if let Some(timestamp_array) = week_start_array
                .as_any()
                .downcast_ref::<TimestampNanosecondArray>()
            {
                // Convert TimestampNanosecond to string format (YYYY-MM-DD)
                let nanoseconds = timestamp_array.value(i);
                // Convert nanoseconds to seconds for Timestamp::from_second
                let seconds = nanoseconds / 1_000_000_000;
                let timestamp = jiff::Timestamp::from_second(seconds).map_err(|_| {
                    LogServiceError::Analytics(format!("Invalid timestamp value: {}", nanoseconds))
                })?;
                // Convert to date string (just the date part, not time)
                timestamp
                    .to_zoned(jiff::tz::TimeZone::UTC)
                    .date()
                    .to_string()
            } else {
                return Err(LogServiceError::UnsupportedDataType(format!(
                    "{:?}",
                    week_start_array.data_type()
                )));
            };

            let count = count_array
                .as_any()
                .downcast_ref::<Int64Array>()
                .ok_or_else(|| {
                    LogServiceError::Analytics(
                        "Failed to cast count column to Int64Array".to_string(),
                    )
                })?
                .value(i);

            weekly_counts.push(WeeklyCount { week_start, count });
        }
    }

    Ok(weekly_counts)
}

/// Generate clickthrough analytics for real-time data directly from main tables
/// This can be used for more detailed queries when summary tables are not sufficient
pub async fn get_clickthrough_analytics_realtime(
    database: Arc<Database>,
    query: AnalyticsQuery,
) -> Result<AnalyticsResponse> {
    let ctx = database.context();

    // Use SQL directly for simpler string date handling
    // Extract date part, then use date arithmetic to get week start (Monday)
    // DataFusion's date_trunc requires a date/timestamp, so we use substr and date arithmetic
    let sql = format!(
        "SELECT \
            DATE_TRUNC('week', CAST(substr(`when`, 1, 10) AS DATE)) as week_start, \
            COUNT(*) as count \
         FROM {} \
         WHERE `when` >= '{}' AND `when` <= '{}' \
         GROUP BY week_start \
         ORDER BY week_start DESC",
        ClickthroughRow::CLICKS_REALTIME,
        validate_sql_date(&query.start_date)?,
        validate_sql_date(&query.end_date)?
    );

    let df = ctx.sql(&sql).await?;
    let batches = df.collect().await?;
    let weekly_counts = extract_weekly_counts_from_batches(batches)?;

    Ok(AnalyticsResponse::WeeklyCounts(weekly_counts))
}

/// Generate participation analytics for real-time data directly from main tables
pub async fn get_participation_analytics_realtime(
    database: Arc<Database>,
    query: AnalyticsQuery,
) -> Result<AnalyticsResponse> {
    let ctx = database.context();

    // Use SQL directly for simpler string date handling
    // Extract date part, then use date arithmetic to get week start (Monday)
    // DataFusion's date_trunc requires a date/timestamp, so we use substr and date arithmetic
    let sql = format!(
        "SELECT \
            DATE_TRUNC('week', CAST(substr(`when`, 1, 10) AS DATE)) as week_start, \
            COUNT(*) as count \
         FROM participation_realtime \
         WHERE `when` >= '{}' AND `when` <= '{}' \
         GROUP BY week_start \
         ORDER BY week_start DESC",
        validate_sql_date(&query.start_date)?,
        validate_sql_date(&query.end_date)?
    );

    let df = ctx.sql(&sql).await?;
    let batches = df.collect().await?;
    let weekly_counts = extract_weekly_counts_from_batches(batches)?;

    Ok(AnalyticsResponse::WeeklyCounts(weekly_counts))
}

/// Per-entity participation summary: the count of participation records within
/// `[first, last)` and the most recent participation of all time, for each of
/// the requested entities. Each orrery `repetition` is one record here, so the
/// count is `COUNT(*)` (not a magnitude sum). Powers the affiliate-activity
/// staff report.
pub async fn get_participation_summary(
    database: Arc<Database>,
    request: ParticipationSummaryRequest,
) -> Result<ParticipationSummaryResponse> {
    use datafusion::arrow::array::{Array, Int64Array, StringArray, StringViewArray};

    // Entity ids are ULIDs; keep only alphanumeric ones so they're safe to
    // interpolate into the IN list.
    let ids: Vec<String> = request
        .project_ids
        .into_iter()
        .filter(|id| !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric()))
        .collect();
    if ids.is_empty() {
        return Ok(ParticipationSummaryResponse {
            entries: Vec::new(),
        });
    }
    let in_list = ids
        .iter()
        .map(|id| format!("'{id}'"))
        .collect::<Vec<_>>()
        .join(",");

    let ctx = database.context();
    let sql = format!(
        "SELECT entity_id, \
            SUM(CASE WHEN `when` > '{first}' AND `when` < '{last}' THEN 1 ELSE 0 END) AS activity, \
            MAX(`when`) AS latest \
         FROM participation_realtime \
         WHERE entity_id IN ({in_list}) \
         GROUP BY entity_id",
        first = validate_sql_date(&request.first)?,
        last = validate_sql_date(&request.last)?,
    );

    let batches = ctx.sql(&sql).await?.collect().await?;

    fn str_at(arr: &dyn Array, i: usize) -> Option<String> {
        if arr.is_null(i) {
            return None;
        }
        if let Some(a) = arr.as_any().downcast_ref::<StringArray>() {
            return Some(a.value(i).to_string());
        }
        if let Some(a) = arr.as_any().downcast_ref::<StringViewArray>() {
            return Some(a.value(i).to_string());
        }
        None
    }

    let mut entries = Vec::new();
    for batch in batches {
        if batch.num_rows() == 0 {
            continue;
        }
        let id_col = batch.column(0);
        let activity_col = batch.column(1).as_any().downcast_ref::<Int64Array>();
        let latest_col = batch.column(2);
        for i in 0..batch.num_rows() {
            let project_id = match str_at(id_col, i) {
                Some(s) => s,
                None => continue,
            };
            let activity = activity_col
                .map(|a| if a.is_null(i) { 0 } else { a.value(i) })
                .unwrap_or(0);
            let latest = str_at(latest_col, i);
            entries.push(ParticipationSummaryEntry {
                project_id,
                activity,
                latest,
            });
        }
    }

    Ok(ParticipationSummaryResponse { entries })
}

/// Participation counts for each (person, project) pair in the two lists
/// (`log.participation_by_users`), and for each day too when asked
/// `by_day`; without the records that report joining when asked
/// `contributions_only`.
///
/// Each participation record is one repetition, so the count is `COUNT(*)` —
/// the same unit the affiliate activity report uses.
pub async fn get_participation_by_users(
    database: Arc<Database>,
    request: ParticipationByUsersRequest,
) -> Result<ParticipationByUsersResponse> {
    use datafusion::arrow::array::{Array, Int64Array, StringArray, StringViewArray};

    // Both id kinds are ULIDs; keep only alphanumeric ones so they are safe to
    // interpolate into the IN lists, as the other summaries here do.
    let clean = |ids: Vec<String>| -> Vec<String> {
        ids.into_iter()
            .filter(|id| !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric()))
            .collect()
    };

    let user_ids = clean(request.user_ids);
    let project_ids = clean(request.project_ids);

    if user_ids.is_empty() || project_ids.is_empty() {
        return Ok(ParticipationByUsersResponse::default());
    }

    let in_list = |ids: &[String]| {
        ids.iter()
            .map(|id| format!("'{id}'"))
            .collect::<Vec<_>>()
            .join(",")
    };

    // The day, in UTC, of each record's `when`, which may be written with an
    // offset ("2026-07-31T20:01:45-04:00" is August 1st). A moment outside
    // what a timestamp can hold (a few records say year 2) is dated as
    // written, since there is no telling what was meant.
    let day = if request.by_day {
        "COALESCE(CASE WHEN `when` >= '1678' AND `when` < '2262' \
                  THEN to_char(to_timestamp(`when`), '%Y-%m-%d') END, \
                  substr(`when`, 1, 10))"
    } else {
        "CAST(NULL AS VARCHAR)"
    };
    let joins = if request.contributions_only {
        let names = in_list(&ParticipationRow::JOIN_TASK_NAMES.map(String::from));
        format!("AND (task_name IS NULL OR task_name NOT IN ({names}))")
    } else {
        String::new()
    };

    let ctx = database.context();
    let sql = format!(
        "SELECT user_id, entity_id, {day} AS day, COUNT(*) AS count \
         FROM participation_realtime \
         WHERE user_id IN ({users}) AND entity_id IN ({projects}) {joins} \
         GROUP BY 1, 2, 3",
        users = in_list(&user_ids),
        projects = in_list(&project_ids),
    );

    let batches = ctx.sql(&sql).await?.collect().await?;

    fn str_at(arr: &dyn Array, i: usize) -> Option<String> {
        if arr.is_null(i) {
            return None;
        }
        if let Some(a) = arr.as_any().downcast_ref::<StringArray>() {
            return Some(a.value(i).to_string());
        }
        if let Some(a) = arr.as_any().downcast_ref::<StringViewArray>() {
            return Some(a.value(i).to_string());
        }
        None
    }

    let mut entries = Vec::new();
    for batch in batches {
        let user_col = batch.column(0);
        let project_col = batch.column(1);
        let day_col = batch.column(2);
        let count_col = batch.column(3).as_any().downcast_ref::<Int64Array>();

        for i in 0..batch.num_rows() {
            let (Some(user_id), Some(project_id)) = (str_at(user_col, i), str_at(project_col, i))
            else {
                continue;
            };
            let count = count_col
                .map(|a| if a.is_null(i) { 0 } else { a.value(i) })
                .unwrap_or(0);

            if count > 0 {
                entries.push(ParticipationByUsersEntry {
                    user_id,
                    project_id,
                    day: str_at(day_col, i),
                    count,
                });
            }
        }
    }

    Ok(ParticipationByUsersResponse { entries })
}

/// For a single user, the earliest participation timestamp in each project they
/// participated in. Powers the join `when` returned by the check-join API.
pub async fn get_user_first_participation(
    database: Arc<Database>,
    request: UserFirstParticipationRequest,
) -> Result<UserFirstParticipationResponse> {
    use datafusion::arrow::array::{Array, StringArray, StringViewArray};

    // user_id is a ULID; keep only alphanumeric so it's safe to interpolate.
    let user_id = request.user_id;
    if user_id.is_empty() || !user_id.chars().all(|c| c.is_ascii_alphanumeric()) {
        return Ok(UserFirstParticipationResponse {
            entries: Vec::new(),
        });
    }

    let ctx = database.context();
    let sql = format!(
        "SELECT entity_id, MIN(`when`) AS first_when \
         FROM participation_realtime \
         WHERE user_id = '{user_id}' \
         GROUP BY entity_id",
    );

    let batches = ctx.sql(&sql).await?.collect().await?;

    fn str_at(arr: &dyn Array, i: usize) -> Option<String> {
        if arr.is_null(i) {
            return None;
        }
        if let Some(a) = arr.as_any().downcast_ref::<StringArray>() {
            return Some(a.value(i).to_string());
        }
        if let Some(a) = arr.as_any().downcast_ref::<StringViewArray>() {
            return Some(a.value(i).to_string());
        }
        None
    }

    let mut entries = Vec::new();
    for batch in batches {
        if batch.num_rows() == 0 {
            continue;
        }
        let id_col = batch.column(0);
        let when_col = batch.column(1);
        for i in 0..batch.num_rows() {
            let (Some(project_id), Some(when)) = (str_at(id_col, i), str_at(when_col, i)) else {
                continue;
            };
            entries.push(UserFirstParticipationEntry { project_id, when });
        }
    }

    Ok(UserFirstParticipationResponse { entries })
}

/// Participation counts grouped by year and entity, for users whose cached
/// email contains `email_contains` and ends with `email_ends`, since
/// `since_year`. Joins the participation time-series to `user_emails_cache`.
/// Powers one-off client reports (e.g. the Verizon report).
pub async fn get_participation_by_email(
    database: Arc<Database>,
    request: ParticipationByEmailRequest,
) -> Result<ParticipationByEmailResponse> {
    use datafusion::arrow::array::{Array, Int64Array, StringArray, StringViewArray};

    // Escape single quotes in the interpolated filters.
    let contains = request.email_contains.to_lowercase().replace('\'', "''");
    let ends = request.email_ends.to_lowercase().replace('\'', "''");
    let since = request.since_year.replace('\'', "''");

    let ctx = database.context();
    let sql = format!(
        "SELECT substr(p.`when`, 1, 4) AS year, p.entity_id AS entity_id, COUNT(*) AS contributions \
         FROM participation_realtime p \
         JOIN user_emails_cache u ON u.user_id = p.user_id \
         WHERE lower(u.email) LIKE '%{contains}%' AND lower(u.email) LIKE '%{ends}' \
           AND substr(p.`when`, 1, 4) >= '{since}' \
         GROUP BY year, p.entity_id \
         ORDER BY year, contributions DESC",
    );

    let batches = ctx.sql(&sql).await?.collect().await?;

    fn str_at(arr: &dyn Array, i: usize) -> Option<String> {
        if arr.is_null(i) {
            return None;
        }
        if let Some(a) = arr.as_any().downcast_ref::<StringArray>() {
            return Some(a.value(i).to_string());
        }
        if let Some(a) = arr.as_any().downcast_ref::<StringViewArray>() {
            return Some(a.value(i).to_string());
        }
        None
    }

    let mut entries = Vec::new();
    for batch in batches {
        if batch.num_rows() == 0 {
            continue;
        }
        let year_col = batch.column(0);
        let entity_col = batch.column(1);
        let count_col = batch.column(2).as_any().downcast_ref::<Int64Array>();
        for i in 0..batch.num_rows() {
            let year = str_at(year_col, i).unwrap_or_default();
            let project_id = match str_at(entity_col, i) {
                Some(s) => s,
                None => continue,
            };
            let contributions = count_col
                .map(|a| if a.is_null(i) { 0 } else { a.value(i) })
                .unwrap_or(0);
            entries.push(ParticipationByEmailEntry {
                year,
                project_id,
                contributions,
            });
        }
    }

    Ok(ParticipationByEmailResponse { entries })
}

/// Get recent activity from the activity log
pub async fn get_recent_activity(
    database: Arc<Database>,
    request: RecentActivityRequest,
) -> Result<RecentActivityResponse> {
    let ctx = database.context();
    let limit = request.limit.unwrap_or(10) * 3; // Get more records to filter out uninteresting ones

    // Query multiple tables to get comprehensive recent activity (including WAL data)
    // Get activities from activity_log_realtime table (includes both parquet and WAL)
    let activity_df = ctx
        .table("activity_log_realtime")
        .await?
        .select(vec![
            col("when"),
            col("action"),
            col("user_id"),
            col("target"),
            col("extra"),
        ])?
        .filter(
            // Filter out system/bulk operations that aren't interesting for admin dashboard
            col("action")
                .not_eq(lit("imported"))
                .and(col("action").not_eq(lit("synced")))
                .and(col("action").not_eq(lit("processed")))
                .and(col("action").not_eq(lit("cached"))),
        )?;

    // Get page views and convert to activity format (includes WAL via union table)
    let pageview_df = ctx.table("page_views_realtime").await?.select(vec![
        col("when"),
        lit("pageview").alias("action"),
        col("user_id"),
        col("path").alias("target"),
        col("query").alias("extra"),
    ])?;

    // Get clickthroughs and convert to activity format (includes WAL val union table)
    // Fall back to from_path (which contains the go-link slug) when to_url is empty
    let clickthrough_df = ctx
        .table(ClickthroughRow::CLICKS_REALTIME)
        .await?
        .select(vec![
            col("when"),
            lit("clickthrough").alias("action"),
            col("user_id"),
            when(col("to_url").eq(lit("")), col("from_path"))
                .otherwise(col("to_url"))?
                .alias("target"),
            col("program_id").alias("extra"),
        ])?;

    // 3. Union activities and page views together
    let df = activity_df
        .union(pageview_df)?
        .union(clickthrough_df)?
        .sort(vec![col("when").sort(false, true)])? // DESC order (most recent first)
        .limit(0, Some(limit as usize))?;

    let batches = df.collect().await?;
    let mut activities = extract_activity_items_from_batches(batches)?;

    // Enhance activities with user emails and better action titles
    enhance_activities(database, &mut activities).await?;

    // Filter out activities that don't format well and limit to requested count
    activities.retain(|activity| {
        !activity.formatted_description.starts_with("imported:")
            && !activity.formatted_description.contains(": unknown")
    });
    activities.truncate(request.limit.unwrap_or(10) as usize);

    Ok(RecentActivityResponse { activities })
}

/// Helper function to extract RecentActivityItem data from Arrow RecordBatches
fn extract_activity_items_from_batches(
    batches: Vec<RecordBatch>,
) -> Result<Vec<RecentActivityItem>> {
    use datafusion::arrow::array::{Array, StringArray};
    let mut activities = Vec::new();

    for batch in batches {
        if batch.num_rows() == 0 {
            continue;
        }

        let when_array = batch.column(0);
        let action_array = batch.column(1);
        let user_id_array = batch.column(2);
        let target_array = batch.column(3);
        let extra_array = batch.column(4);

        for i in 0..batch.num_rows() {
            let when = when_array
                .as_any()
                .downcast_ref::<StringArray>()
                .ok_or_else(|| {
                    LogServiceError::Analytics("Failed to cast when column".to_string())
                })?
                .value(i)
                .to_string();

            let action = action_array
                .as_any()
                .downcast_ref::<StringArray>()
                .ok_or_else(|| {
                    LogServiceError::Analytics("Failed to cast action column".to_string())
                })?
                .value(i)
                .to_string();

            let user_id = if user_id_array.is_null(i) {
                None
            } else {
                Some(
                    user_id_array
                        .as_any()
                        .downcast_ref::<StringArray>()
                        .ok_or_else(|| {
                            LogServiceError::Analytics("Failed to cast user_id column".to_string())
                        })?
                        .value(i)
                        .to_string(),
                )
            };

            let target = if target_array.is_null(i) {
                None
            } else {
                Some(
                    target_array
                        .as_any()
                        .downcast_ref::<StringArray>()
                        .ok_or_else(|| {
                            LogServiceError::Analytics("Failed to cast target column".to_string())
                        })?
                        .value(i)
                        .to_string(),
                )
            };

            let extra = if extra_array.is_null(i) {
                None
            } else {
                Some(
                    extra_array
                        .as_any()
                        .downcast_ref::<StringArray>()
                        .ok_or_else(|| {
                            LogServiceError::Analytics("Failed to cast extra column".to_string())
                        })?
                        .value(i)
                        .to_string(),
                )
            };

            // Format the activity for display
            let (formatted_description, icon) = format_activity(&action, &user_id, &target, &extra);
            let time_ago = format_time_ago(&when);

            activities.push(RecentActivityItem {
                when,
                action,
                user_id,
                target,
                extra,
                formatted_description,
                time_ago,
                icon,
            });
        }
    }

    Ok(activities)
}

/// Enhance activities with better user display names and action titles
async fn enhance_activities(
    _database: Arc<Database>,
    activities: &mut [RecentActivityItem],
) -> Result<()> {
    for activity in activities {
        // Replace ULID user_id with email if we can resolve one; otherwise drop
        // it so display falls back to a generic "someone" rather than a raw ULID.
        if let Some(user_id) = activity.user_id.as_deref() {
            activity.user_id = lookup_user_email(user_id).await;
        }

        // Convert action to human-readable title
        activity.action = humanize_action(&activity.action);

        // Re-format the description with enhanced data
        let (new_description, new_icon) = format_activity(
            &activity.action.to_lowercase().replace(" ", "_"), // Convert back for matching
            &activity.user_id,
            &activity.target,
            &activity.extra,
        );
        activity.formatted_description = new_description;
        activity.icon = new_icon;
    }

    Ok(())
}

/// Look up a user's email for display, populating the cache from user-service on miss.
/// Returns None if the user has no known email.
async fn lookup_user_email(user_id: &str) -> Option<String> {
    crate::cache::get_user_emails(user_id)
        .await
        .ok()
        .and_then(|emails| emails.into_iter().next())
}

/// Convert action names to human-readable titles
fn humanize_action(action: &str) -> String {
    match action {
        // We can add special cases here if needed
        _ => {
            // Convert snake_case and dot.case to Title Case
            action
                .replace("_", " ")
                .replace(".", " ")
                .split_whitespace()
                .map(|word| {
                    let mut chars = word.chars();
                    match chars.next() {
                        None => String::new(),
                        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
                    }
                })
                .collect::<Vec<_>>()
                .join(" ")
        }
    }
}

/// Format activity for human-readable display
fn format_activity(
    action: &str,
    user_id: &Option<String>,
    target: &Option<String>,
    extra: &Option<String>,
) -> (String, String) {
    match action {
        "user_signup" => (
            format!(
                "New user registered: {}",
                user_id.as_deref().unwrap_or("someone")
            ),
            "user-plus".to_string(),
        ),
        "user_login" => (
            format!(
                "User logged in: {}",
                user_id.as_deref().unwrap_or("someone")
            ),
            "log-in".to_string(),
        ),
        "project_created" => (
            format!(
                "Created project: {}",
                target.as_deref().unwrap_or("Untitled Project")
            ),
            "folder-plus".to_string(),
        ),
        "event_created" => (
            format!(
                "Created event: {}",
                target.as_deref().unwrap_or("Untitled Event")
            ),
            "calendar-plus".to_string(),
        ),
        "badge_earned" => {
            let badge_name = extra
                .as_deref()
                .and_then(Badge::from_badgeclass)
                .map(|badge| badge.name())
                .unwrap_or("Unknown Badge");

            (
                format!(
                    "{} earned badge: {}",
                    user_id.as_deref().unwrap_or("someone"),
                    badge_name
                ),
                "award".to_string(),
            )
        }
        "topic_created" => (
            format!(
                "New forum topic created: {}",
                target.as_deref().unwrap_or("Untitled Topic")
            ),
            "message-square".to_string(),
        ),
        "topic_updated" => (
            format!(
                "Forum topic updated: {}",
                target.as_deref().unwrap_or("a topic")
            ),
            "edit".to_string(),
        ),
        "post_created" => (
            format!(
                "New forum post by {}",
                user_id.as_deref().unwrap_or("someone")
            ),
            "message-circle".to_string(),
        ),
        "post_updated" => (
            format!(
                "Forum post updated by {}",
                user_id.as_deref().unwrap_or("someone")
            ),
            "edit".to_string(),
        ),
        "moderation_action" => (
            format!(
                "Moderation action taken by {}",
                user_id.as_deref().unwrap_or("a moderator")
            ),
            "shield".to_string(),
        ),
        "forum_created" => (
            format!(
                "New forum created: {}",
                target.as_deref().unwrap_or("Untitled Forum")
            ),
            "users".to_string(),
        ),
        "forum_updated" => (
            format!("Forum updated: {}", target.as_deref().unwrap_or("a forum")),
            "edit".to_string(),
        ),
        "forum_moderator_added" => (
            format!(
                "New moderator added to forum: {}",
                user_id.as_deref().unwrap_or("someone")
            ),
            "user-plus".to_string(),
        ),
        "forum_moderator_removed" => (
            format!(
                "Moderator removed from forum: {}",
                user_id.as_deref().unwrap_or("someone")
            ),
            "user-minus".to_string(),
        ),
        "forum_category_created" => (
            format!(
                "New forum category created: {}",
                target.as_deref().unwrap_or("Untitled Category")
            ),
            "folder-plus".to_string(),
        ),
        "forum_category_updated" => (
            format!(
                "Forum category updated: {}",
                target.as_deref().unwrap_or("a category")
            ),
            "folder".to_string(),
        ),
        "forum_category_deleted" => (
            format!(
                "Forum category deleted: {}",
                target.as_deref().unwrap_or("a category")
            ),
            "folder-minus".to_string(),
        ),
        "personal_forum_created" => (
            format!(
                "Personal forum created by {}",
                user_id.as_deref().unwrap_or("someone")
            ),
            "user".to_string(),
        ),
        "project_saved" => (
            format!("Saved project: {}", target.as_deref().unwrap_or("an item")),
            "bookmark".to_string(),
        ),
        "project_joined" => (
            format!(
                "Joined project: {}",
                target.as_deref().unwrap_or("a project")
            ),
            "users".to_string(),
        ),
        "pageview" => (
            format!(
                "{} viewed {}",
                user_id.as_deref().unwrap_or("someone"),
                target.as_deref().unwrap_or("a page"),
            ),
            "eye".to_string(),
        ),
        "clickthrough" => (
            format!(
                "{} clicked through to {}",
                user_id.as_deref().unwrap_or("someone"),
                target
                    .as_deref()
                    .filter(|s| !s.is_empty())
                    .unwrap_or("external site")
            ),
            "external-link".to_string(),
        ),
        _ => {
            // Format unknown activities nicely
            let description = match (user_id, target) {
                (Some(user), Some(tgt)) => format!("User {} performed {}: {}", user, action, tgt),
                (Some(user), None) => format!("User {} performed {}", user, action),
                (None, Some(tgt)) => format!("{} on {}", action.replace('.', " "), tgt),
                (None, None) => format!("{}", action.replace('.', " ")),
            };
            (description, "activity".to_string())
        }
    }
}

/// Format timestamp to human-readable time ago
fn format_time_ago(when: &str) -> String {
    if let Ok(parsed_time) = jiff::Timestamp::from_str(when) {
        let now = jiff::Timestamp::now();
        if let Ok(duration) = now.since(parsed_time) {
            let total_seconds = duration.total(jiff::Unit::Second).unwrap_or(0.0);

            if total_seconds < 60.0 {
                format!("{} seconds ago", total_seconds as i64)
            } else if total_seconds < 3600.0 {
                format!("{} minutes ago", (total_seconds / 60.0) as i64)
            } else if total_seconds < 86400.0 {
                format!("{} hours ago", (total_seconds / 3600.0) as i64)
            } else {
                format!("{} days ago", (total_seconds / 86400.0) as i64)
            }
        } else {
            "unknown time".to_string()
        }
    } else {
        "unknown time".to_string()
    }
}

/// Get go URL statistics including view counts and chart data
/// All-time clicks across a set of go-links (`log.gourl_totals`).
///
/// One aggregate over the whole set rather than a query per slug: the ledger
/// asks about seventeen kit links at once, and their individual counts are not
/// what it reports.
pub async fn get_go_url_totals(
    database: Arc<Database>,
    request: GoUrlTotalsRequest,
) -> Result<GoUrlTotalsResponse> {
    use datafusion::arrow::array::Int64Array;

    let paths: Vec<Expr> = request
        .slugs
        .iter()
        .filter(|slug| !slug.is_empty())
        .map(|slug| lit(format!("/go/{slug}")))
        .collect();

    if paths.is_empty() {
        return Ok(GoUrlTotalsResponse::default());
    }

    let batches = database
        .context()
        .table(ClickthroughRow::CLICKS_REALTIME)
        .await?
        .filter(col("link_type").eq(lit("golink")))?
        .filter(col("from_path").in_list(paths, false))?
        .aggregate(vec![], vec![count(lit(1)).alias("total")])?
        .collect()
        .await?;

    let total = batches
        .first()
        .filter(|batch| batch.num_rows() > 0)
        .and_then(|batch| batch.column(0).as_any().downcast_ref::<Int64Array>())
        .map(|column| column.value(0))
        .unwrap_or(0);

    Ok(GoUrlTotalsResponse { total })
}

pub async fn get_go_url_stats(
    database: Arc<Database>,
    request: GoUrlStatsRequest,
) -> Result<GoUrlStatsResponse> {
    let ctx = database.context();

    // Determine date range
    let today = jiff::Timestamp::now()
        .to_zoned(jiff::tz::TimeZone::UTC)
        .date();
    let (start_date, end_date) = match (request.start_date, request.end_date) {
        (Some(start), Some(end)) => (start, end),
        (Some(start), None) => (start, today.to_string()),
        (None, Some(end)) => {
            // Default to 28 days before end date
            let end_date = jiff::civil::Date::strptime("%Y-%m-%d", &end).unwrap_or(today);
            let start = end_date.saturating_sub(jiff::ToSpan::days(28));
            (start.to_string(), end)
        }
        (None, None) => {
            // Default: last 28 days for chart, all time for total
            let start = today.saturating_sub(jiff::ToSpan::days(28));
            (start.to_string(), today.to_string())
        }
    };

    // Query the clicks among the clickthroughs (both parquet and WAL data) where from_path matches the go URL pattern
    let from_path_pattern = format!("/go/{}", request.slug);

    // Get total views (all time) for golink clicks
    let total_views_df = ctx
        .table(ClickthroughRow::CLICKS_REALTIME)
        .await?
        .filter(col("link_type").eq(lit("golink")))?
        .filter(col("from_path").eq(lit(&from_path_pattern)))?
        .aggregate(vec![], vec![count(lit(1)).alias("total")])?;

    let total_views_batches = total_views_df.collect().await?;
    let total_views = if !total_views_batches.is_empty() && total_views_batches[0].num_rows() > 0 {
        total_views_batches[0]
            .column(0)
            .as_any()
            .downcast_ref::<datafusion::arrow::array::Int64Array>()
            .unwrap()
            .value(0)
    } else {
        0
    };

    // Get views in date range
    let views_in_range_df = ctx
        .table(ClickthroughRow::CLICKS_REALTIME)
        .await?
        .filter(col("link_type").eq(lit("golink")))?
        .filter(col("from_path").eq(lit(&from_path_pattern)))?
        .filter(col("when").gt_eq(lit(&start_date)))?
        .filter(col("when").lt_eq(lit(format!("{}T23:59:59", end_date))))?
        .aggregate(vec![], vec![count(lit(1)).alias("total")])?;

    let views_in_range_batches = views_in_range_df.collect().await?;
    let views_in_range =
        if !views_in_range_batches.is_empty() && views_in_range_batches[0].num_rows() > 0 {
            views_in_range_batches[0]
                .column(0)
                .as_any()
                .downcast_ref::<datafusion::arrow::array::Int64Array>()
                .unwrap()
                .value(0)
        } else {
            0
        };

    // Calculate chart date range (use selected range, but limit to reasonable number of days)
    let chart_start = jiff::civil::Date::strptime("%Y-%m-%d", &start_date).unwrap_or(today);
    let chart_end = jiff::civil::Date::strptime("%Y-%m-%d", &end_date).unwrap_or(today);
    let days_diff = chart_end
        .since(chart_start)
        .unwrap()
        .total(jiff::Unit::Day)
        .unwrap_or(0.0) as i64;

    // Limit chart to max 30 days for readability
    let chart_days = if days_diff > 30 { 30 } else { days_diff.max(1) };
    let actual_chart_start = chart_end.saturating_sub(jiff::ToSpan::days(chart_days - 1));

    // Get chart data
    let mut chart_data = Vec::new();
    let mut max_views = 0;

    for i in 0..chart_days {
        let date = actual_chart_start.saturating_add(jiff::ToSpan::days(i));
        let date_str = date.to_string();

        let daily_views_df = ctx
            .table(ClickthroughRow::CLICKS_REALTIME)
            .await?
            .filter(col("link_type").eq(lit("golink")))?
            .filter(col("from_path").eq(lit(&from_path_pattern)))?
            .filter(col("when").like(lit(format!("{}%", date_str))))?
            .aggregate(vec![], vec![count(lit(1)).alias("total")])?;

        let daily_views_batches = daily_views_df.collect().await?;
        let daily_views =
            if !daily_views_batches.is_empty() && daily_views_batches[0].num_rows() > 0 {
                daily_views_batches[0]
                    .column(0)
                    .as_any()
                    .downcast_ref::<datafusion::arrow::array::Int64Array>()
                    .unwrap()
                    .value(0)
            } else {
                0
            };

        max_views = max_views.max(daily_views);

        let date_label = date.strftime("%b %d").to_string();
        chart_data.push(GoUrlChartPoint {
            date: date_str,
            date_label,
            views: daily_views,
            height_percent: 0.0, // Will be calculated after we know max_views
        });
    }

    // Calculate height percentages
    for point in &mut chart_data {
        point.height_percent = if max_views > 0 {
            (point.views as f64 / max_views as f64) * 100.0
        } else {
            0.0
        };
    }

    // Get recent views (last 10 in the date range)
    let recent_views_df = ctx
        .table(ClickthroughRow::CLICKS_REALTIME)
        .await?
        .filter(col("link_type").eq(lit("golink")))?
        .filter(col("from_path").eq(lit(&from_path_pattern)))?
        .filter(col("when").gt_eq(lit(&start_date)))?
        .filter(col("when").lt_eq(lit(format!("{}T23:59:59", end_date))))?
        .select(vec![col("when")])?
        .sort(vec![col("when").sort(false, true)])? // DESC
        .limit(0, Some(10))?;

    let recent_views_batches = recent_views_df.collect().await?;
    let mut recent_views = Vec::new();

    for batch in recent_views_batches {
        for row in 0..batch.num_rows() {
            let when_array = batch
                .column(0)
                .as_any()
                .downcast_ref::<datafusion::arrow::array::StringArray>()
                .unwrap();
            let timestamp = when_array.value(row).to_string();

            recent_views.push(GoUrlViewEntry {
                timestamp,
                ip_address: None, // We don't track IP in activity logs
            });
        }
    }

    Ok(GoUrlStatsResponse {
        slug: request.slug,
        total_views,
        views_in_range,
        chart_data,
        chart_max_views: max_views,
        recent_views,
        date_range_start: start_date,
        date_range_end: end_date,
    })
}

/// Get top performers by a specified criterion (views, clickthroughs, or participation)
pub async fn get_top_performers(
    database: Arc<Database>,
    query: TopPerformersQuery,
) -> Result<AnalyticsResponse> {
    let ctx = database.context();

    let start_date = validate_sql_date(&query.start_date)?;
    let end_date = validate_sql_date(&query.end_date)?;

    let sql = match query.criterion.as_str() {
        "views" => {
            format!(
                "SELECT \
                    path as identifier, \
                    COUNT(*) as count \
                 FROM page_views_realtime \
                 WHERE `when` >= '{}' AND `when` <= '{}' \
                   AND path IS NOT NULL \
                 GROUP BY path \
                 ORDER BY count DESC \
                 LIMIT {}",
                start_date, end_date, query.limit
            )
        }
        "clickthroughs" => {
            format!(
                "SELECT \
                    program_id as identifier, \
                    COUNT(*) as count \
                 FROM {} \
                 WHERE `when` >= '{}' AND `when` <= '{}' \
                   AND program_id IS NOT NULL \
                 GROUP BY program_id \
                 ORDER BY count DESC \
                 LIMIT {}",
                ClickthroughRow::CLICKS_REALTIME,
                start_date,
                end_date,
                query.limit
            )
        }
        "participation" => {
            format!(
                "SELECT \
                    entity_id as identifier, \
                    COUNT(*) as count \
                 FROM participation_realtime \
                 WHERE `when` >= '{}' AND `when` <= '{}' \
                   AND entity_id IS NOT NULL \
                 GROUP BY entity_id \
                 ORDER BY count DESC \
                 LIMIT {}",
                start_date, end_date, query.limit
            )
        }
        _ => {
            return Err(LogServiceError::Validation(format!(
                "Invalid criterion: {}",
                query.criterion
            )));
        }
    };

    let df = ctx.sql(&sql).await?;
    let batches = df.collect().await?;

    let mut item_counts = Vec::new();

    for batch in batches {
        let identifier_array = batch.column(0);
        let count_array = batch.column(1);

        for i in 0..batch.num_rows() {
            if let Some(identifier) = extract_string_value(identifier_array, i) {
                if let Some(count) = extract_count_value(count_array, i) {
                    item_counts.push(TopItemCount { identifier, count });
                }
            }
        }
    }

    Ok(AnalyticsResponse::TopPerformers(item_counts))
}

// Helper function to extract string values from Arrow arrays
fn extract_string_value(
    array: &datafusion::arrow::array::ArrayRef,
    index: usize,
) -> Option<String> {
    use datafusion::arrow::array::{Array, StringArray, StringViewArray};

    if let Some(string_array) = array.as_any().downcast_ref::<StringArray>() {
        if !string_array.is_null(index) {
            return Some(string_array.value(index).to_string());
        }
    } else if let Some(string_view_array) = array.as_any().downcast_ref::<StringViewArray>() {
        if !string_view_array.is_null(index) {
            return Some(string_view_array.value(index).to_string());
        }
    }

    None
}

// Helper function to extract count values from Arrow arrays
fn extract_count_value(array: &datafusion::arrow::array::ArrayRef, index: usize) -> Option<i64> {
    use datafusion::arrow::array::{Array, Int64Array, UInt64Array};

    if let Some(int64_array) = array.as_any().downcast_ref::<Int64Array>() {
        if !int64_array.is_null(index) {
            return Some(int64_array.value(index));
        }
    } else if let Some(uint64_array) = array.as_any().downcast_ref::<UInt64Array>() {
        if !uint64_array.is_null(index) {
            return Some(uint64_array.value(index) as i64);
        }
    }

    None
}

/// A ULID is alphanumeric, so a list of them can be interpolated into SQL once
/// anything else has been dropped. Anything rejected here simply goes
/// unanswered, which the caller treats as "no activity recorded".
fn quoted_ulids(ids: &[String]) -> Vec<String> {
    ids.iter()
        .filter(|id| !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric()))
        .map(|id| format!("'{id}'"))
        .collect()
}

/// Read one string column out of a batch, whichever Arrow string flavour it
/// arrived as.
fn string_at(array: &dyn datafusion::arrow::array::Array, row: usize) -> Option<String> {
    use datafusion::arrow::array::{StringArray, StringViewArray};

    if array.is_null(row) {
        return None;
    }

    if let Some(values) = array.as_any().downcast_ref::<StringArray>() {
        return Some(values.value(row).to_string());
    }

    if let Some(values) = array.as_any().downcast_ref::<StringViewArray>() {
        return Some(values.value(row).to_string());
    }

    None
}

/// Both tables that witness a person being present. Page views land in one and
/// everything else -- logins, and the `legacy-active` marker seeded from the
/// account's last-active date when it was imported -- in the other, so a
/// truthful answer is the later of the two.
const ACTIVITY_UNION: &str = "SELECT user_id, `when` FROM activity_log WHERE user_id IS NOT NULL \
     UNION ALL \
     SELECT user_id, `when` FROM page_views WHERE user_id IS NOT NULL";

/// The accounts seen since `since`.
///
/// Powers the Constant Contact sweep's work list: an account whose last-active
/// date has moved needs its record refreshed over there.
pub async fn get_users_active_since(
    database: Arc<Database>,
    request: UsersActiveSinceRequest,
) -> Result<UsersActiveSinceResponse> {
    // A timestamp, not free text; quotes and backslashes have no business in
    // one and would be the only way out of the literal below.
    if request.since.contains(['\'', '\\']) {
        return Ok(UsersActiveSinceResponse {
            user_ids: Vec::new(),
        });
    }

    let since = request.since;
    let sql = format!("SELECT DISTINCT user_id FROM ({ACTIVITY_UNION}) WHERE `when` > '{since}'");

    let batches = database.context().sql(&sql).await?.collect().await?;

    let mut user_ids = Vec::new();

    for batch in batches {
        let column = batch.column(0);

        for row in 0..batch.num_rows() {
            if let Some(user_id) = string_at(column, row) {
                user_ids.push(user_id);
            }
        }
    }

    Ok(UsersActiveSinceResponse { user_ids })
}

/// When each of the given accounts was last seen.
///
/// Accounts with nothing recorded are simply absent from the response rather
/// than reported as never-active, so the caller can tell "we have no record"
/// from "the record says a long time ago".
pub async fn get_last_active_for(
    database: Arc<Database>,
    request: LastActiveForRequest,
) -> Result<LastActiveForResponse> {
    let ids = quoted_ulids(&request.user_ids);

    if ids.is_empty() {
        return Ok(LastActiveForResponse {
            entries: Vec::new(),
        });
    }

    let wanted = ids.join(", ");
    let sql = format!(
        "SELECT user_id, MAX(`when`) AS last_active FROM ({ACTIVITY_UNION}) \
         WHERE user_id IN ({wanted}) GROUP BY user_id"
    );

    let batches = database.context().sql(&sql).await?.collect().await?;

    let mut entries = Vec::new();

    for batch in batches {
        let ids = batch.column(0);
        let whens = batch.column(1);

        for row in 0..batch.num_rows() {
            let (Some(user_id), Some(when)) = (string_at(ids, row), string_at(whens, row)) else {
                continue;
            };

            entries.push(LastActiveEntry { user_id, when });
        }
    }

    Ok(LastActiveForResponse { entries })
}

/// When each of the requested pages last changed: the latest [`PageChange`]
/// logged against it.
///
/// A page with no change logged is absent from the response, so the caller
/// can tell "we have no record" from "the record says a long time ago".
/// Who last edited `request.target`, and when: the last page change logged
/// against it, as [`get_last_changed`] reads it, and the last housekeeping
/// of a project.
pub async fn get_last_edits(
    database: Arc<Database>,
    request: LastEditsRequest,
) -> Result<LastEdits> {
    let updates = PageChange::ALL
        .iter()
        .map(|change| lit(change.action()))
        .collect();
    let housekeeping = vec![lit(Housekeeping::Project.action())];
    let target = request.target.to_string();

    Ok(LastEdits {
        update: last_edit(&database, &target, updates).await?,
        housekeeping: last_edit(&database, &target, housekeeping).await?,
    })
}

/// The last of the edits to `target` logged as one of `actions`.
async fn last_edit(database: &Database, target: &str, actions: Vec<Expr>) -> Result<Option<Edit>> {
    let batches = database
        .context()
        .table("activity_log_realtime")
        .await?
        .filter(col("action").in_list(actions, false))?
        .filter(col("target").eq(lit(target)))?
        .select(vec![col("when"), col("user_id")])?
        .sort(vec![col("when").sort(false, true)])?
        .limit(0, Some(1))?
        .collect()
        .await?;

    for batch in batches {
        if batch.num_rows() == 0 {
            continue;
        }
        let Some(when) = string_at(batch.column(0), 0) else {
            continue;
        };
        return Ok(Some(Edit {
            when: TimeString::try_from(when)?,
            user_id: string_at(batch.column(1), 0).and_then(|id| id.parse().ok()),
        }));
    }
    Ok(None)
}

pub async fn get_last_changed(
    database: Arc<Database>,
    request: LastChangedRequest,
) -> Result<LastChangedResponse> {
    use datafusion::functions_aggregate::expr_fn::max;

    if request.targets.is_empty() {
        return Ok(LastChangedResponse {
            changes: Vec::new(),
        });
    }

    let actions = PageChange::ALL
        .iter()
        .map(|change| lit(change.action()))
        .collect();
    let targets = request
        .targets
        .iter()
        .map(|target| lit(target.to_string()))
        .collect();

    let batches = database
        .context()
        .table("activity_log_realtime")
        .await?
        .filter(col("action").in_list(actions, false))?
        .filter(col("target").in_list(targets, false))?
        .aggregate(vec![col("target")], vec![max(col("when")).alias("when")])?
        .collect()
        .await?;

    let mut changes = Vec::new();

    for batch in batches {
        let targets = batch.column(0);
        let whens = batch.column(1);

        for row in 0..batch.num_rows() {
            let (Some(target), Some(when)) = (string_at(targets, row), string_at(whens, row))
            else {
                continue;
            };

            changes.push(LastChange {
                target: target.parse()?,
                when: TimeString::try_from(when)?,
            });
        }
    }

    Ok(LastChangedResponse { changes })
}
