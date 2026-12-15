use anyhow::{Error, anyhow};
use async_nats::service::Request;
use common::{
    message::dashboard::{PublicProfile, PublicProfileVisibility, UserProfile, UserProfileUpdate},
    message::user::PRIVATE_DISPLAY_NAME,
    service::decode_structured_message,
    shared::db,
    social::Network,
    timestring::TimeString,
    ulid::AsUlid,
};

pub async fn get(req: &Request) -> Result<UserProfile, Error> {
    let user_id: String = flexbuffers::from_slice(&req.message.payload)?;

    let row = sqlx::query!(
        r#"SELECT
            "user_id",
            "handle",
            "first_name",
            "last_name",
            "primary_email",
            "image",
            "bio",
            "birthday",
            "gender",
            "zipcode",
            "country",
            "country_code",
            "mailing_address",
            "facebook_url",
            "twitter_profile",
            "instagram_profile",
            "home_page",
            "inat_username",
            "zooniverse_username",
            "orcid",
            "degree",
            "ethnicity",
            "income",
            "scientist" as "scientist: bool",
            "educator" as "educator: bool",
            "ambassador",
            "public" as "public: bool",
            "protected" as "protected: bool",
            "accept_emails" as "accept_emails: bool",
            "newsletter" as "newsletter: bool",
            "accept_messages" as "accept_messages: bool",
            "track_contributions" as "track_contributions: bool",
            "ai_opt_out" as "ai_opt_out: bool",
            "date_joined",
            AsText("point") as "point: String",
            "extra_skills",
            "extra_tools"
        FROM "users"
        WHERE "user_id" = ?"#,
        user_id
    )
    .fetch_optional(db())
    .await?
    .ok_or_else(|| anyhow!("User not found: {}", user_id))?;

    Ok(UserProfile {
        user_id: row.user_id.as_ulid()?,
        handle: row.handle,
        first_name: row.first_name,
        last_name: row.last_name,
        primary_email: row.primary_email,
        image: row.image,
        bio: row.bio,
        birthday: row.birthday,
        gender: row.gender,
        zipcode: row.zipcode,
        country: row.country,
        country_code: row.country_code,
        mailing_address: row.mailing_address,
        facebook_url: row.facebook_url,
        twitter_profile: row.twitter_profile,
        instagram_profile: row.instagram_profile,
        home_page: row.home_page,
        inat_username: row.inat_username,
        zooniverse_username: row.zooniverse_username,
        orcid: row.orcid,
        degree: row.degree,
        ethnicity: row.ethnicity,
        income: row.income,
        scientist: row.scientist,
        educator: row.educator,
        ambassador: row.ambassador,
        public: row.public,
        protected: row.protected,
        accept_emails: row.accept_emails,
        newsletter: row.newsletter,
        accept_messages: row.accept_messages,
        track_contributions: row.track_contributions,
        ai_opt_out: row.ai_opt_out,
        date_joined: row.date_joined,
        point: row.point,
        extra_skills: row.extra_skills,
        extra_tools: row.extra_tools,
    })
}

/// Record when a linked platform account was connected, before the save that
/// names it.
///
/// The connection time is the floor for importing that platform's activity,
/// so it has to move whenever the username does: naming a different account
/// is a new connection, and that account's history is no more ours to
/// backfill than the last one's was. Clearing the username unsets the time,
/// so reconnecting later starts from later. The iNaturalist importer's
/// watermark belonged to the old account too, and is cleared with it, as is
/// what Panoptes told us about the old Zooniverse account.
///
/// Run first, while the stored username is still the old one, and written as
/// its own statement per platform rather than a CASE inside the save: sqlx
/// checks these at compile time and cannot take a column name as a
/// parameter, and a CASE here is what once turned a four-second build into a
/// thirty-minute one.
async fn stamp_platform_links(
    user_id: &str,
    inat_username: Option<&str>,
    zooniverse_username: Option<&str>,
) -> Result<(), Error> {
    if let Some(username) = inat_username {
        let linked_at = (!username.is_empty()).then(TimeString::now);

        sqlx::query!(
            r#"UPDATE "users" SET "inat_linked_at" = ?, "inat_last_update" = NULL
               WHERE "user_id" = ? AND COALESCE("inat_username", '') != ?"#,
            linked_at,
            user_id,
            username,
        )
        .execute(db())
        .await?;
    }

    if let Some(username) = zooniverse_username {
        let linked_at = (!username.is_empty()).then(TimeString::now);

        sqlx::query!(
            r#"UPDATE "users" SET "zooniverse_linked_at" = ?,
                   "zooniverse_id" = NULL, "zooniverse_checked_at" = NULL,
                   "zooniverse_id_received_at" = NULL
               WHERE "user_id" = ? AND COALESCE("zooniverse_username", '') != ?"#,
            linked_at,
            user_id,
            username,
        )
        .execute(db())
        .await?;
    }

    Ok(())
}

pub async fn save(req: &Request) -> Result<(), Error> {
    let update: UserProfileUpdate = decode_structured_message(req.message.clone())?;
    let user_id_str = update.user_id.to_string();

    stamp_platform_links(
        &user_id_str,
        update.inat_username.as_deref(),
        update.zooniverse_username.as_deref(),
    )
    .await?;

    // Kept as "@name" however they were typed, as orrery keeps them.
    let twitter_profile = update
        .twitter_profile
        .as_deref()
        .map(|typed| Network::X.stored(typed));
    let instagram_profile = update
        .instagram_profile
        .as_deref()
        .map(|typed| Network::Instagram.stored(typed));

    sqlx::query!(
        r#"UPDATE "users" SET
            "handle" = COALESCE(?, "handle"),
            "first_name" = COALESCE(?, "first_name"),
            "last_name" = COALESCE(?, "last_name"),
            "image" = COALESCE(?, "image"),
            "bio" = COALESCE(?, "bio"),
            "birthday" = COALESCE(?, "birthday"),
            "gender" = COALESCE(?, "gender"),
            "zipcode" = COALESCE(?, "zipcode"),
            "country" = COALESCE(?, "country"),
            "country_code" = COALESCE(?, "country_code"),
            "mailing_address" = COALESCE(?, "mailing_address"),
            "facebook_url" = COALESCE(?, "facebook_url"),
            "twitter_profile" = COALESCE(?, "twitter_profile"),
            "instagram_profile" = COALESCE(?, "instagram_profile"),
            "home_page" = COALESCE(?, "home_page"),
            "inat_username" = COALESCE(?, "inat_username"),
            "zooniverse_username" = COALESCE(?, "zooniverse_username"),
            "orcid" = COALESCE(?, "orcid"),
            "degree" = COALESCE(?, "degree"),
            "ethnicity" = COALESCE(?, "ethnicity"),
            "income" = COALESCE(?, "income"),
            "scientist" = COALESCE(?, "scientist"),
            "educator" = COALESCE(?, "educator"),
            "public" = COALESCE(?, "public"),
            "protected" = COALESCE(?, "protected"),
            "accept_emails" = COALESCE(?, "accept_emails"),
            "newsletter" = COALESCE(?, "newsletter"),
            "accept_messages" = COALESCE(?, "accept_messages"),
            "track_contributions" = COALESCE(?, "track_contributions"),
            "ai_opt_out" = COALESCE(?, "ai_opt_out"),
            "extra_skills" = COALESCE(?, "extra_skills"),
            "extra_tools" = COALESCE(?, "extra_tools"),
            "updated" = current_timestamp,
            -- Handle, name, postal code and newsletter are all things Constant
            -- Contact holds, so any save here may have made their copy stale.
            -- Set in the same statement rather than by a call afterwards: the
            -- flag cannot then be forgotten, and the sweep compares a digest
            -- before sending, so a save that changed nothing they hold costs
            -- nothing.
            "constant_contact_dirty" = 1
        WHERE "user_id" = ?"#,
        update.handle,
        update.first_name,
        update.last_name,
        update.image,
        update.bio,
        update.birthday,
        update.gender,
        update.zipcode,
        update.country,
        update.country_code,
        update.mailing_address,
        update.facebook_url,
        twitter_profile,
        instagram_profile,
        update.home_page,
        update.inat_username,
        update.zooniverse_username,
        update.orcid,
        update.degree,
        update.ethnicity,
        update.income,
        update.scientist,
        update.educator,
        update.public,
        update.protected,
        update.accept_emails,
        update.newsletter,
        update.accept_messages,
        update.track_contributions,
        update.ai_opt_out,
        update.extra_skills,
        update.extra_tools,
        user_id_str,
    )
    .execute(db())
    .await?;

    // A protected user is never on a mailing list, and their profile is never
    // public. Enforced as its own statement, after the fact, so it holds
    // however the account arrived at being protected — asking for either in
    // the same save that protects it, or asking on a profile that was already
    // protected. Readers report `public && !protected` regardless; this keeps
    // the stored answer from disagreeing with the shown one, so that lifting
    // protection cannot open a profile by itself.
    sqlx::query!(
        r#"UPDATE "users" SET "newsletter" = 0, "public" = 0 WHERE "user_id" = ? AND "protected" = 1"#,
        user_id_str,
    )
    .execute(db())
    .await?;

    Ok(())
}

/// Stop sending a user email, as following an unsubscribe link does. Answers
/// whether this call was what stopped it: false when the user had already
/// opted out, or is unknown. Deciding that in the same statement that makes
/// the change means two clicks of one link arriving together still answer
/// true only once.
pub async fn stop_emails(req: &Request) -> Result<bool, Error> {
    let user_id: ulid::Ulid = decode_structured_message(req.message.clone())?;

    opt_out_of_emails(db(), user_id).await
}

async fn opt_out_of_emails(pool: &sqlx::SqlitePool, user_id: ulid::Ulid) -> Result<bool, Error> {
    let user_id = user_id.to_string();
    let now = TimeString::now();

    let stopped = sqlx::query!(
        r#"UPDATE "users"
           SET "accept_emails" = 0, "date_unsubscribed" = ?, "updated" = current_timestamp
           WHERE "user_id" = ? AND "accept_emails" != 0"#,
        now,
        user_id,
    )
    .execute(pool)
    .await?
    .rows_affected();

    Ok(stopped == 1)
}

pub async fn public_get(req: &Request) -> Result<PublicProfile, Error> {
    let user_id: String = flexbuffers::from_slice(&req.message.payload)?;

    let row = sqlx::query!(
        r#"SELECT
            "user_id",
            "handle",
            "first_name",
            "last_name",
            "image",
            "bio",
            "facebook_url",
            "twitter_profile",
            "instagram_profile",
            "home_page",
            "inat_username",
            "zooniverse_username",
            "orcid",
            "scientist" as "scientist: bool",
            "educator" as "educator: bool",
            "ambassador",
            "public" as "public: bool",
            "protected" as "protected: bool",
            "accept_messages" as "accept_messages: bool",
            "date_joined"
        FROM "users"
        WHERE "user_id" = ?"#,
        user_id
    )
    .fetch_optional(db())
    .await?
    .ok_or_else(|| anyhow!("User not found: {}", user_id))?;

    let visibility = if row.public && !row.protected {
        PublicProfileVisibility::Public
    } else {
        PublicProfileVisibility::Restricted
    };

    let zooniverse_username = if row.zooniverse_username.is_empty() {
        None
    } else {
        Some(row.zooniverse_username)
    };

    Ok(match visibility {
        PublicProfileVisibility::Public => PublicProfile {
            user_id: row.user_id.as_ulid()?,
            handle: row.handle,
            visibility,
            first_name: row.first_name,
            last_name: row.last_name,
            image: row.image,
            bio: row.bio,
            home_page: row.home_page,
            facebook_url: row.facebook_url,
            twitter_profile: row.twitter_profile,
            instagram_profile: row.instagram_profile,
            inat_username: row.inat_username,
            zooniverse_username,
            orcid: row.orcid,
            scientist: row.scientist,
            educator: row.educator,
            ambassador: row.ambassador,
            date_joined: row.date_joined,
            accept_messages: row.accept_messages,
        },
        // The handle and the avatar identify their owner as surely as the
        // name does, so a restricted profile carries neither: consumers
        // that title a page or label a list entry with `handle` would
        // otherwise republish exactly what was withheld below.
        PublicProfileVisibility::Restricted => PublicProfile {
            user_id: row.user_id.as_ulid()?,
            handle: PRIVATE_DISPLAY_NAME.to_string(),
            visibility,
            first_name: String::new(),
            last_name: String::new(),
            image: None,
            bio: None,
            home_page: None,
            facebook_url: None,
            twitter_profile: None,
            instagram_profile: None,
            inat_username: None,
            zooniverse_username: None,
            orcid: None,
            scientist: false,
            educator: false,
            ambassador: None,
            // Nothing here varies between accounts except this, and a cohort
            // enrolled through a school all joins within a day or two, so the
            // date is the one thing a restricted record could be matched on.
            // No caller renders it on a restricted profile; it is dropped so
            // that a new one cannot start.
            date_joined: String::new(),
            accept_messages: false,
        },
    })
}

#[cfg(test)]
mod tests {
    use assert2::check;
    use sqlx::SqlitePool;
    use ulid::Ulid;

    use super::*;

    async fn with_a_user(accept_emails: bool) -> (SqlitePool, Ulid) {
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .expect("pool");

        sqlx::raw_sql(
            r#"create table "users" (
                 "user_id" text primary key not null,
                 "accept_emails" integer not null default 1,
                 "date_unsubscribed" text,
                 "updated" text not null default current_timestamp
               );"#,
        )
        .execute(&pool)
        .await
        .expect("schema");

        let user_id = Ulid::new();

        sqlx::query(r#"insert into "users" ("user_id", "accept_emails") values (?, ?)"#)
            .bind(user_id.to_string())
            .bind(accept_emails)
            .execute(&pool)
            .await
            .expect("user");

        (pool, user_id)
    }

    async fn emails_of(pool: &SqlitePool, user_id: Ulid) -> (bool, Option<String>) {
        sqlx::query_as(
            r#"select "accept_emails", "date_unsubscribed" from "users" where "user_id" = ?"#,
        )
        .bind(user_id.to_string())
        .fetch_one(pool)
        .await
        .expect("user")
    }

    #[tokio::test]
    async fn opting_out_stops_email_and_says_so_once() {
        let (pool, user_id) = with_a_user(true).await;

        check!(opt_out_of_emails(&pool, user_id).await.unwrap());

        let (accepts, unsubscribed_at) = emails_of(&pool, user_id).await;
        check!(!accepts);
        check!(unsubscribed_at.is_some());

        check!(!opt_out_of_emails(&pool, user_id).await.unwrap());
    }

    #[tokio::test]
    async fn opting_out_again_keeps_the_first_time() {
        let (pool, user_id) = with_a_user(false).await;

        check!(!opt_out_of_emails(&pool, user_id).await.unwrap());
        check!(emails_of(&pool, user_id).await == (false, None));
    }

    #[tokio::test]
    async fn an_unknown_user_stops_nothing() {
        let (pool, _) = with_a_user(true).await;

        check!(!opt_out_of_emails(&pool, Ulid::new()).await.unwrap());
    }
}
