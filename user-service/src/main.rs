use std::{collections::BTreeMap, time::Duration};

use async_nats::service::ServiceExt;
use common::{
    handler,
    message::{dashboard::AmbassadorAppStatus, user::Session},
    misc, recv_handler,
    service::{TriggerEvent, log_activity, replay_trigger},
    shared::{db, hash_identifier, hash_identifier_capfirst, hash_identifier_lower, nats},
    timestring::TimeString,
    ulid::AsUlid,
};
use futures::StreamExt;
use supervise::supervise;
use tokio::{task::JoinSet, time::sleep};
use ulid::Ulid;

pub mod acts_connected;
pub mod address_sets;
mod ambassador;
pub mod auth;
pub mod bookmarks;
pub mod certificates;
pub mod communities;
pub mod constant_contact;
pub mod deletion;
pub mod email_verification;
pub mod forms;
pub mod foundations;
pub mod geocode;
pub mod girlscouts;
pub mod health;
pub mod inat;
pub mod legacy_id;
pub mod library;
pub mod link_tokens;
pub mod moore;
pub mod people_finder;
pub mod permissions;
pub mod places;
pub mod primary_since;
pub mod profile;
pub mod project_declines;
pub mod project_joins;
pub mod project_stats;
pub mod recipient_search;
pub mod referrals;
pub mod roster;
pub mod secret_code;
pub mod sessions;
pub mod signup_tag_grants;
pub mod solar_system_ambassadors;
pub mod stats;
pub mod suggestions;
mod supervise;
pub mod sync;
pub mod user_matching;
pub mod user_sets;
pub mod users;
pub mod webauthn;
pub mod workflow;
pub mod zoom_webinars;
pub mod zooniverse;

async fn cleanup() {
    loop {
        match sessions::canonicalize_expiries().await {
            Ok(()) => {
                if let Err(err) = sessions::delete_expired().await {
                    eprintln!("Error while performing session cleanup: {:?}", err);
                }
            }
            Err(err) => {
                eprintln!("Error while canonicalizing session expiries: {:?}", err);
            }
        }

        if let Err(err) = sqlx::query!(
            r#"delete from "pending_signups" where datetime("created") < datetime('now', '-7 days')"#
        )
        .execute(db())
        .await
        {
            eprintln!("Error while sweeping expired pending signups: {:?}", err);
        }

        sleep(Duration::from_secs(60 * 60 * 13)).await;
    }
}

async fn analyze_tables() {
    loop {
        // Wait 7 days between runs
        sleep(Duration::from_secs(60 * 60 * 24 * 7)).await;

        println!("Running weekly ANALYZE on database tables...");

        // Update statistics for the users table and its indexes
        if let Err(err) = sqlx::query!("ANALYZE users").execute(db()).await {
            eprintln!("Error while running ANALYZE on users table: {:?}", err);
        }

        // Update statistics for the emails table (used in joins)
        if let Err(err) = sqlx::query!("ANALYZE emails").execute(db()).await {
            eprintln!("Error while running ANALYZE on emails table: {:?}", err);
        }

        // Update statistics for the user_tags table
        if let Err(err) = sqlx::query!("ANALYZE user_tags").execute(db()).await {
            eprintln!("Error while running ANALYZE on user_tags table: {:?}", err);
        }

        println!("Weekly ANALYZE completed for all tables");
    }
}

// dev feature, remove when this codebase becomes the primary version
async fn sessions_synchronize() {
    if cfg!(debug_assertions) {
        return;
    }

    #[derive(serde::Deserialize)]
    struct SessionDataImport {
        session_key: String,
        session_data: BTreeMap<String, serde_json::Value>,
        expire_date: String,
    }

    loop {
        let last = misc::get("session-sync-bookmark")
            .await
            .expect("Retrieving sync bookmark failed")
            .unwrap_or_else(|| String::from("2000-01-01 00:00:00+00"));

        let client = reqwest::Client::new();

        let sessions: Vec<SessionDataImport> = match client
            .get("https://scistarter.org/staff/sync/sessions")
            .bearer_auth(env!("SYNC_TOKEN"))
            .query(&[("since", &last)])
            .send()
            .await
        {
            Ok(response) => match response.error_for_status() {
                Ok(resp) => {
                    let response_text = match resp.text().await {
                        Ok(text) => text,
                        Err(e) => {
                            eprintln!("Failed to read response body: {}", e);
                            sleep(Duration::from_secs(60)).await;
                            continue;
                        }
                    };

                    match serde_json::from_str(&response_text) {
                        Ok(sessions) => sessions,
                        Err(e) => {
                            eprintln!("JSON parsing error: {}", e);
                            eprintln!("Response body: {}", response_text);
                            sleep(Duration::from_secs(60)).await;
                            continue;
                        }
                    }
                }
                Err(e) => {
                    eprintln!("HTTP error: {}", e);
                    sleep(Duration::from_secs(60)).await;
                    continue;
                }
            },
            Err(e) => {
                eprintln!("Request error: {}", e);
                sleep(Duration::from_secs(60)).await;
                continue;
            }
        };

        let mut bookmark = last.clone();

        let got_sessions = sessions.len();

        for session in sessions {
            let data =
                flexbuffers::to_vec(session.session_data).expect("Encoding session data failed");

            if session.expire_date > bookmark {
                bookmark = session.expire_date.clone();
            }

            if let Err(err) = sessions::canonical_expiry(&session.expire_date) {
                eprintln!(
                    "Skipping session {} with unreadable expiry {}: {err}",
                    session.session_key, session.expire_date
                );
                continue;
            }

            sessions::save_session(&Session {
                session_id: session.session_key.clone(),
                expires: Some(session.expire_date.clone()),
                data: data.into_boxed_slice(),
            })
            .await
            .expect("Saving session failed");

            println!(
                "Saved session {} expiring {}",
                session.session_key, session.expire_date
            );
        }

        misc::set("session-sync-bookmark", bookmark)
            .await
            .expect("Saving sync bookmark failed");

        if got_sessions == 500 {
            sleep(Duration::from_secs(60)).await;
        } else {
            sleep(Duration::from_secs(60 * 60)).await;
        }
    }
}

fn notify_reviewers_by_default() -> bool {
    true
}

// dev feature, remove when this codebase becomes the primary version
async fn users_synchronize() {
    #[derive(serde::Deserialize)]
    #[allow(dead_code)]
    struct UserDataImport {
        id: i32,
        legacy_id: Option<i32>,
        ulid: String,
        updated: String,
        username: String,
        password: String,
        verified: bool,
        // Orrery's `badge-allowed` UserFlag. Absent from a payload orrery
        // sent before it learned to carry the flag, and read as unset, so
        // the sync survives orrery deploying second.
        #[serde(default)]
        badge_allowed: bool,
        is_superuser: bool,
        is_staff: bool,
        is_test: bool,
        // Orrery's `core_user.is_agent`, marking an account an AI assistant
        // browses the site as. Absent from a payload orrery sent before it
        // learned to carry the flag, and read as unset, so the sync survives
        // either side deploying first.
        #[serde(default)]
        is_agent: bool,
        is_active: bool,
        first_name: String,
        last_name: String,
        date_joined: String,
        date_active: String,
        last_login: Option<String>,
        public: bool,
        accept_emails: bool,
        accept_messages: bool,
        track_contributions: bool,
        handle: String,
        image: Option<String>,
        birthday: Option<String>,
        gender: Option<String>,
        bio: String,
        facebook_url: String,
        twitter_profile: String,
        // Absent from a payload orrery sent before core migration 0315, which
        // reads as no Instagram account, so either site can deploy first.
        #[serde(default)]
        instagram_profile: String,
        inat_username: String,
        // Absent from a payload orrery sent before it learned to report the
        // connection time. Read as "connected, when unknown", which is the
        // same thing null means for an account connected before the August
        // 2026 policy: common::linked_platform floors both at the cutover.
        // So this sync survives orrery deploying second, rather than halting
        // the whole account mirror over a field.
        #[serde(default)]
        inat_linked_at: Option<String>,
        zipcode: String,
        state: String,
        country: String,
        mailing_address: String,
        point: Option<String>,
        scientist: bool,
        educator: bool,
        origin: String,
        referer: String,
        utm_source: String,
        utm_medium: String,
        utm_campaign: String,
        utm_term: String,
        utm_content: String,
        misc: String,
        restricted_navigation: bool,
        received_certificate: bool,
        protected: bool,
        extra_skills: String,
        extra_tools: String,
        regions: Option<String>,
        api_key: Option<String>,
        site_dressing: i64,
        email: String,
        tags: String,
        signup_tags: String,
        additional_email: String,
        needs_additional_email: bool,
        country_code: String,
        needs_inat_username: bool,
        opaque_id: Option<String>,
        legacy_userdata_id: Option<i32>,
        zooniverse_username: String,
        #[serde(default)]
        zooniverse_linked_at: Option<String>,
        // Absent from a payload orrery sent before it learned to carry it,
        // and read as not yet identified.
        #[serde(default)]
        zooniverse_id: Option<i64>,
        degree: Option<String>,
        ethnicity: Option<String>,
        income: Option<String>,
        ai_opt_out: bool,
        umbrella_project_id: Option<String>,
        automatic_affiliate: bool,
        // Absent from a payload orrery sent before it learned to carry the
        // flag, and read as orrery's default, so this sync survives orrery
        // deploying second without silencing every key's reviewer notices.
        #[serde(default = "notify_reviewers_by_default")]
        api_projects_notify_reviewers: bool,
        primary_email: i64,
        circuit_id: Option<String>,
        home_page: String,
        newsletter: bool,
        constant_contact_id: Option<String>,
        constant_contact_digest: String,
        ai_opt_out_at: Option<String>,
        date_unsubscribed: Option<String>,
        ambassador: Option<String>,
        profile_id: Option<i32>,
        profile_legacy_id: Option<i32>,
        profile_alias_id: Option<i32>,
        profile_identifier_username: Option<String>,
        profile_anonymized: Option<String>,
        profile_extra: Option<String>,
    }

    loop {
        let last = misc::get("user-sync-bookmark")
            .await
            .expect("Retrieving sync bookmark failed")
            .unwrap_or_else(|| String::from("2000-01-01 00:00:00+00"));
        // The last account read at `last`: a bulk update gives thousands of
        // accounts the same `updated`, and a page can end partway through
        // them. Zero for a bookmark saved before this was kept, which
        // re-reads the accounts at that instant rather than skipping them.
        let last_id: i32 = misc::get("user-sync-last-id")
            .await
            .expect("Retrieving sync last_id failed")
            .unwrap_or(0);

        println!("Syncing users since {} with last_id {}", &last, last_id);

        let client = reqwest::Client::new();

        let users: Vec<UserDataImport> = match client
            .get("https://scistarter.org/staff/sync/users")
            .bearer_auth(env!("SYNC_TOKEN"))
            .query(&[("since", &last), ("last_id", &last_id.to_string())])
            .send()
            .await
        {
            Ok(response) => match response.error_for_status() {
                Ok(resp) => {
                    let response_text = match resp.text().await {
                        Ok(text) => text,
                        Err(e) => {
                            eprintln!("Failed to read response body: {}", e);
                            sleep(Duration::from_secs(60)).await;
                            continue;
                        }
                    };

                    match serde_json::from_str(&response_text) {
                        Ok(users) => users,
                        Err(e) => {
                            eprintln!("JSON parsing error: {}", e);
                            eprintln!("Response body: {}", response_text);
                            sleep(Duration::from_secs(60)).await;
                            continue;
                        }
                    }
                }
                Err(e) => {
                    eprintln!("HTTP error: {}", e);
                    sleep(Duration::from_secs(60)).await;
                    continue;
                }
            },
            Err(e) => {
                eprintln!("Request error: {}", e);
                sleep(Duration::from_secs(60)).await;
                continue;
            }
        };

        let db = db();
        let mut bookmark = last.clone();
        let mut bookmark_id = last_id;

        let got_users = users.len();

        for user in users {
            if user.updated > bookmark || (user.updated == bookmark && user.id > bookmark_id) {
                bookmark = user.updated.clone();
                bookmark_id = user.id;
            }

            let user_primary_email = match user.primary_email {
                1 => user.email.clone(),
                2 => user.additional_email.clone(),
                _ => user.username.clone(),
            };

            let user_is_superuser = match user.is_superuser {
                true => 1,
                false => 0,
            };

            let user_is_staff = match user.is_staff {
                true => 1,
                false => 0,
            };

            let user_is_test = match user.is_test {
                true => 1,
                false => 0,
            };

            let user_is_active = match user.is_active {
                true => 1,
                false => 0,
            };

            let user_is_public = match user.public {
                true => 1,
                false => 0,
            };

            let user_accept_emails = match user.accept_emails {
                true => 1,
                false => 0,
            };

            let user_newsletter = match user.newsletter {
                true => 1,
                false => 0,
            };

            let user_accept_messages = match user.accept_messages {
                true => 1,
                false => 0,
            };

            let user_track_contributions = match user.track_contributions {
                true => 1,
                false => 0,
            };

            let user_image = user
                .image
                .and_then(|s| if s.is_empty() { None } else { Some(s) })
                .map(|s| format!("https://orrery-media.s3.amazonaws.com/{}", s));

            let user_scientist = match user.scientist {
                true => 1,
                false => 0,
            };

            let user_educator = match user.educator {
                true => 1,
                false => 0,
            };

            let user_restricted_navigation = match user.restricted_navigation {
                true => 1,
                false => 0,
            };

            let user_protected = match user.protected {
                true => 1,
                false => 0,
            };

            let user_needs_inat_username = match user.needs_inat_username {
                true => 1,
                false => 0,
            };

            let user_ai_opt_out = match user.ai_opt_out {
                true => 1,
                false => 0,
            };

            let user_automatic_affiliate = match user.automatic_affiliate {
                true => 1,
                false => 0,
            };

            let user_api_projects_notify_reviewers = match user.api_projects_notify_reviewers {
                true => 1,
                false => 0,
            };

            let user_date_joined = match TimeString::try_from(user.date_joined) {
                Ok(ts) => ts,
                Err(err) => {
                    eprintln!("{}", err);
                    continue;
                }
            };

            let user_date_active = TimeString::try_from(user.date_active).ok();

            let is_new = sqlx::query_scalar!(
                r#"SELECT NOT EXISTS (SELECT 1 FROM "users" WHERE "user_id" = ?) AS "new!: bool""#,
                user.ulid
            )
            .fetch_one(db)
            .await
            .expect("Checking for an existing user failed");

            // A new account is passed on as the signup it was, welcome and all,
            // at the time it joined: chosen by its signup tags as a signup here
            // chooses, so that the delayed emails bound to it are scheduled as
            // they would have been had it joined here.
            let joined = is_new.then(|| {
                let tags: Vec<String> = constant_contact::decode_tags(&user.signup_tags)
                    .into_iter()
                    .collect();

                (
                    common::message::user::welcome_trigger_for_signup(&tags)
                        .unwrap_or(TriggerEvent::UserWelcome),
                    user_date_joined.clone(),
                )
            });

            // orrery's iNaturalist watermark is not copied: hydra's importer
            // keeps its own, since it is the importer of record for the
            // accounts it serves, and adopting orrery's would skip whatever
            // orrery's importer reached first. A different username is a
            // different account, though, and the old account's watermark says
            // nothing about it, so it goes before the save that names the new
            // one -- as it does for an edit made here, in
            // `profile::stamp_platform_links`.
            sqlx::query!(
                r#"UPDATE "users" SET "inat_last_update" = NULL
                   WHERE "user_id" = ? AND COALESCE("inat_username", '') != ?"#,
                user.ulid,
                user.inat_username,
            )
            .execute(db)
            .await
            .expect("Clearing a changed account's iNaturalist watermark failed");

            // Likewise when Panoptes was last asked about the old Zooniverse
            // username, which says nothing about when to ask about the new
            // one. The id itself arrives with the account, from orrery.
            sqlx::query!(
                r#"UPDATE "users" SET "zooniverse_checked_at" = NULL
                   WHERE "user_id" = ? AND COALESCE("zooniverse_username", '') != ?"#,
                user.ulid,
                user.zooniverse_username,
            )
            .execute(db)
            .await
            .expect("Clearing a changed account's Zooniverse lookup time failed");

            // When a Panoptes id the account didn't have before arrives, for
            // log-service's bridge: it can match the account's
            // classifications only from now on, and orrery has been crediting
            // them since it found the id. A new account is stamped by the
            // insert below instead.
            let zooniverse_id_received_at = user.zooniverse_id.map(|_| TimeString::now());

            sqlx::query!(
                r#"UPDATE "users" SET "zooniverse_id_received_at" = ?
                   WHERE "user_id" = ? AND "zooniverse_id" IS NOT ?"#,
                zooniverse_id_received_at,
                user.ulid,
                user.zooniverse_id,
            )
            .execute(db)
            .await
            .expect("Stamping a newly arrived Panoptes id failed");

            // I would really like to see keyword parameters in SQLx
            // for DBs that support them.
            //
            // An upsert, never INSERT OR REPLACE. REPLACE deletes the old row
            // before inserting, and with foreign keys on that delete cascades
            // to everything hanging off the account (applications, joins,
            // bookmarks, emails, tags, passkeys ...). It also resets every
            // column the sync does not carry, such as `orcid` and
            // `is_page_manager`, which hydra maintains itself.
            sqlx::query!(
                r#"insert into "users" (
                     "user_id",
                     "legacy_v2_id",
                     "legacy_v2_userdata_id",
                     "legacy_v3_id",
                     "legacy_v2_profile_id",
                     "legacy_v3_alias_id",
                     "legacy_v3_profile_id",
                     "date_joined",
                     "updated",
                     "password",
                     "handle",
                     "primary_email",
                     "verified",
                     "is_superuser",
                     "is_staff",
                     "is_page_manager",
                     "is_test",
                     "is_active",
                     "public",
                     "accept_emails",
                     "newsletter",
                     "date_unsubscribed",
                     "accept_messages",
                     "track_contributions",
                     "first_name",
                     "last_name",
                     "image",
                     "birthday",
                     "gender",
                     "bio",
                     "facebook_url",
                     "twitter_profile",
                     "inat_username",
                     "inat_linked_at",
                     "zipcode",
                     "country",
                     "mailing_address",
                     "scientist",
                     "educator",
                     "origin",
                     "referer",
                     "utm_source",
                     "utm_medium",
                     "utm_campaign",
                     "utm_term",
                     "utm_content",
                     "misc",
                     "restricted_navigation",
                     "protected",
                     "extra_skills",
                     "extra_tools",
                     "api_key",
                     "site_dressing",
                     "country_code",
                     "needs_inat_username",
                     "opaque_id",
                     "zooniverse_username",
                     "zooniverse_linked_at",
                     "degree",
                     "ethnicity",
                     "income",
                     "ai_opt_out",
                     "ai_opt_out_at",
                     "umbrella_project_id",
                     "automatic_affiliate",
                     "circuit_id",
                     "home_page",
                     "constant_contact_id",
                     "ambassador",
                     "point",
                     "regions",
                     "state",
                     -- Carried from orrery rather than recomputed, so that
                     -- taking over the sweep does not look like 107,000
                     -- changed accounts and spend three weeks of the daily
                     -- request allowance re-sending what is already there.
                     "constant_contact_digest",
                     -- Which of this account's tags arrived from a signup
                     -- context. Carried rather than re-derived because it
                     -- cannot be: nothing about a tag says where it came
                     -- from, and the mirror on this side needs the same
                     -- answer orrery reached or the two compute different
                     -- digests for the same account.
                     "signup_tags",
                     "badge_allowed",
                     "constant_contact_dirty",
                     "api_projects_notify_reviewers",
                     "zooniverse_id",
                     "zooniverse_id_received_at",
                     "instagram_profile",
                     "is_agent"
                   )
                   values (
                     ?1,
                     ?2,
                     ?3,
                     ?4,
                     ?5,
                     ?6,
                     ?7,
                     ?8,
                     ?9,
                     ?10,
                     ?11,
                     ?12,
                     ?13,
                     ?14,
                     ?15,
                     ?16,
                     ?17,
                     ?18,
                     ?19,
                     ?20,
                     ?21,
                     ?22,
                     ?23,
                     ?24,
                     ?25,
                     ?26,
                     ?27,
                     ?28,
                     ?29,
                     ?30,
                     ?31,
                     ?32,
                     ?33,
                     ?34,
                     ?35,
                     ?36,
                     ?37,
                     ?38,
                     ?39,
                     ?40,
                     ?41,
                     ?42,
                     ?43,
                     ?44,
                     ?45,
                     ?46,
                     ?47,
                     ?48,
                     ?49,
                     ?50,
                     ?51,
                     ?52,
                     ?53,
                     ?54,
                     ?55,
                     ?56,
                     ?57,
                     ?58,
                     ?59,
                     ?60,
                     ?61,
                     ?62,
                     ?63,
                     ?64,
                     ?65,
                     ?66,
                     ?67,
                     ?68,
                     ?69,
                     GeomFromEWKT(?70),
                     GeomFromEWKT(?71),
                     ?72,
                     ?73,
                     ?74,
                     ?75,
                     -- Orrery is doing the pushing for as long as it is the
                     -- primary and this sync is running, and the digest it
                     -- sends says the record is current.
                     0,
                     ?76,
                     ?77,
                     ?78,
                     ?79,
                     ?80
                   )
                   on conflict ("user_id") do update set
                     "legacy_v2_id" = excluded."legacy_v2_id",
                     "legacy_v2_userdata_id" = excluded."legacy_v2_userdata_id",
                     "legacy_v3_id" = excluded."legacy_v3_id",
                     "legacy_v2_profile_id" = excluded."legacy_v2_profile_id",
                     "legacy_v3_alias_id" = excluded."legacy_v3_alias_id",
                     "legacy_v3_profile_id" = excluded."legacy_v3_profile_id",
                     "date_joined" = excluded."date_joined",
                     "updated" = excluded."updated",
                     "password" = excluded."password",
                     "handle" = excluded."handle",
                     "primary_email" = excluded."primary_email",
                     "verified" = excluded."verified",
                     "is_superuser" = excluded."is_superuser",
                     "is_staff" = excluded."is_staff",
                     "is_test" = excluded."is_test",
                     "is_agent" = excluded."is_agent",
                     "is_active" = excluded."is_active",
                     "public" = excluded."public",
                     "accept_emails" = excluded."accept_emails",
                     "newsletter" = excluded."newsletter",
                     "date_unsubscribed" = excluded."date_unsubscribed",
                     "accept_messages" = excluded."accept_messages",
                     "track_contributions" = excluded."track_contributions",
                     "first_name" = excluded."first_name",
                     "last_name" = excluded."last_name",
                     "image" = excluded."image",
                     "birthday" = excluded."birthday",
                     "gender" = excluded."gender",
                     "bio" = excluded."bio",
                     "facebook_url" = excluded."facebook_url",
                     "twitter_profile" = excluded."twitter_profile",
                     "instagram_profile" = excluded."instagram_profile",
                     "inat_username" = excluded."inat_username",
                     "inat_linked_at" = excluded."inat_linked_at",
                     "zipcode" = excluded."zipcode",
                     "country" = excluded."country",
                     "mailing_address" = excluded."mailing_address",
                     "scientist" = excluded."scientist",
                     "educator" = excluded."educator",
                     "origin" = excluded."origin",
                     "referer" = excluded."referer",
                     "utm_source" = excluded."utm_source",
                     "utm_medium" = excluded."utm_medium",
                     "utm_campaign" = excluded."utm_campaign",
                     "utm_term" = excluded."utm_term",
                     "utm_content" = excluded."utm_content",
                     "misc" = excluded."misc",
                     "restricted_navigation" = excluded."restricted_navigation",
                     "protected" = excluded."protected",
                     "extra_skills" = excluded."extra_skills",
                     "extra_tools" = excluded."extra_tools",
                     "api_key" = excluded."api_key",
                     "site_dressing" = excluded."site_dressing",
                     "country_code" = excluded."country_code",
                     "needs_inat_username" = excluded."needs_inat_username",
                     "opaque_id" = excluded."opaque_id",
                     "zooniverse_username" = excluded."zooniverse_username",
                     "zooniverse_linked_at" = excluded."zooniverse_linked_at",
                     "degree" = excluded."degree",
                     "ethnicity" = excluded."ethnicity",
                     "income" = excluded."income",
                     "ai_opt_out" = excluded."ai_opt_out",
                     "ai_opt_out_at" = excluded."ai_opt_out_at",
                     "umbrella_project_id" = excluded."umbrella_project_id",
                     "automatic_affiliate" = excluded."automatic_affiliate",
                     "circuit_id" = excluded."circuit_id",
                     "home_page" = excluded."home_page",
                     "constant_contact_id" = excluded."constant_contact_id",
                     "ambassador" = excluded."ambassador",
                     "point" = excluded."point",
                     "regions" = excluded."regions",
                     "state" = excluded."state",
                     "constant_contact_digest" = excluded."constant_contact_digest",
                     "signup_tags" = excluded."signup_tags",
                     "badge_allowed" = excluded."badge_allowed",
                     "constant_contact_dirty" = excluded."constant_contact_dirty",
                     "api_projects_notify_reviewers" = excluded."api_projects_notify_reviewers",
                     "zooniverse_id" = excluded."zooniverse_id"
                   "#,
                user.ulid,
                user.legacy_id,
                user.legacy_userdata_id,
                user.id,
                user.profile_legacy_id,
                user.profile_alias_id,
                user.profile_id,
                user_date_joined,
                user.updated,
                user.password,
                user.handle,
                user_primary_email,
                user.verified,
                user_is_superuser,
                user_is_staff,
                0, // is_page_manager: false for a new account; hydra derives it, so an update leaves it alone
                user_is_test,
                user_is_active,
                user_is_public,
                user_accept_emails,
                user_newsletter,
                user.date_unsubscribed,
                user_accept_messages,
                user_track_contributions,
                user.first_name,
                user.last_name,
                user_image,
                user.birthday,
                user.gender,
                user.bio,
                user.facebook_url,
                user.twitter_profile,
                user.inat_username,
                user.inat_linked_at,
                user.zipcode,
                user.country,
                user.mailing_address,
                user_scientist,
                user_educator,
                user.origin,
                user.referer,
                user.utm_source,
                user.utm_medium,
                user.utm_campaign,
                user.utm_term,
                user.utm_content,
                user.misc,
                user_restricted_navigation,
                user_protected,
                user.extra_skills,
                user.extra_tools,
                user.api_key,
                user.site_dressing,
                user.country_code,
                user_needs_inat_username,
                user.opaque_id,
                user.zooniverse_username,
                user.zooniverse_linked_at,
                user.degree,
                user.ethnicity,
                user.income,
                user_ai_opt_out,
                user.ai_opt_out_at,
                user.umbrella_project_id,
                user_automatic_affiliate,
                user.circuit_id,
                user.home_page,
                user.constant_contact_id,
                user.ambassador,
                user.point,
                user.regions,
                user.state,
                user.constant_contact_digest,
                user.signup_tags,
                user.badge_allowed,
                user_api_projects_notify_reviewers,
                user.zooniverse_id,
                zooniverse_id_received_at,
                user.instagram_profile,
                user.is_agent,
            )
            .execute(db)
            .await
            .expect("Saving user failed");

            if let (Some((welcome, when)), Ok(user_id)) = (joined, user.ulid.as_ulid()) {
                if let Err(e) = replay_trigger(welcome, user_id, when).await {
                    eprintln!("Failed to replay the signup of user {}: {e}", user.ulid);
                }
            }

            if let Some(stamp) = user.last_login {
                log_activity(
                    stamp.try_into().ok(),
                    "login",
                    user.ulid.as_ulid().ok(),
                    None,
                    None,
                )
                .await
                .expect("Error sending log entry");
            }

            let verified = user.verified && user.username == user_primary_email;
            let hashed = hash_identifier(&user.username);
            let hashed_lower = hash_identifier_lower(&user.username);
            let hashed_capfirst = hash_identifier_capfirst(&user.username);
            sqlx::query!(
                r#"
                insert into "emails" ("user_id", "email", "verified", "hash", "hash_lower", "hash_capfirst")
                values (?, ?, ?, ?, ?, ?)
                on conflict ("email") do
                update set "user_id" = excluded."user_id"
                on conflict ("hash") do
                update set "user_id" = excluded."user_id"
                on conflict ("hash_lower") do
                update set "user_id" = excluded."user_id"
                on conflict ("hash_capfirst") do
                update set "user_id" = excluded."user_id"
                "#,
                user.ulid,
                user.username,
                verified,
                hashed,
                hashed_lower,
                hashed_capfirst
            )
            .execute(db)
            .await
            .expect("Saving username email failed");

            if !user.email.is_empty() && user.email != user.username {
                let verified = user.verified && user.email == user_primary_email;
                let hashed = hash_identifier(&user.email);
                let hashed_lower = hash_identifier_lower(&user.email);
                let hashed_capfirst = hash_identifier_capfirst(&user.email);
                sqlx::query!(
                    r#"
                insert into "emails" ("user_id", "email", "verified", "hash", "hash_lower", "hash_capfirst")
                values (?, ?, ?, ?, ?, ?)
                on conflict ("email") do nothing
                on conflict ("hash") do nothing
                on conflict ("hash_lower") do nothing
                on conflict ("hash_capfirst") do nothing
                "#,
                    user.ulid,
                    user.email,
                    verified,
                    hashed,
                    hashed_lower,
                    hashed_capfirst
                )
                .execute(db)
                .await
                .expect("Saving first email failed");
            }

            if !user.additional_email.is_empty()
                && user.additional_email != user.username
                && user.additional_email != user.email
            {
                let verified = user.verified && user.additional_email == user_primary_email;
                let hashed = hash_identifier(&user.additional_email);
                let hashed_lower = hash_identifier_lower(&user.additional_email);
                let hashed_capfirst = hash_identifier_capfirst(&user.additional_email);
                sqlx::query!(
                    r#"
                insert into "emails" ("user_id", "email", "verified", "hash", "hash_lower", "hash_capfirst")
                values (?, ?, ?, ?, ?, ?)
                on conflict ("email") do nothing
                on conflict ("hash") do nothing
                on conflict ("hash_lower") do nothing
                on conflict ("hash_capfirst") do nothing
                "#,
                    user.ulid,
                    user.additional_email,
                    verified,
                    hashed,
                    hashed_lower,
                    hashed_capfirst
                )
                .execute(db)
                .await
                .expect("Saving second email failed");
            }

            // The inserts above record whether an address is verified only
            // when the address is new here. Orrery is the primary for as long
            // as this sync runs, so its word on the account has to reach the
            // addresses it already had as well: an unverified account has no
            // verified address, and a verified one's primary address is
            // verified. Without this, `users.verified` -- which this sync
            // does overwrite -- comes to disagree with the addresses it is
            // otherwise derived from, and the next thing to re-derive it
            // (an admin edit, a bounce) undoes what orrery said.
            sqlx::query!(
                r#"
                update "emails"
                set "verified" = (? and ("email" = ? or "verified"))
                where "user_id" = ?
                "#,
                user.verified,
                user_primary_email,
                user.ulid
            )
            .execute(db)
            .await
            .expect("Updating email verification failed");

            let tag_list: Vec<String> = user
                .tags
                .split("||")
                .filter(|tag| !tag.is_empty())
                .map(|tag| tag.to_string())
                .collect();

            for tag in &tag_list {
                sqlx::query!(
                    r#"
                    insert into "user_tags" ("user_id", "tag")
                    values (?, ?)
                    on conflict ("user_id", "tag") do nothing"#,
                    user.ulid,
                    tag
                )
                .execute(db)
                .await
                .expect("Error inserting tag");
            }

            // Notify log service of tag update if there are tags
            if !tag_list.is_empty() {
                if let Err(e) =
                    common::service::send("log.user_tags_update", (user.ulid.clone(), tag_list))
                        .await
                {
                    eprintln!("Failed to notify log service of tag update: {}", e);
                }
            }

            // Check for any badges this user has and create missing workflow records
            let user_badges = sqlx::query!(
                r#"SELECT badgeclass, "when" FROM user_badges WHERE user_id = ?"#,
                user.ulid
            )
            .fetch_all(db)
            .await
            .unwrap_or_default();

            for badge in user_badges {
                match badge.badgeclass.as_str() {
                    "6Jg_IwmfQTaJ2kUNePsO5Q" => {
                        // Foundations of Citizen Science
                        let exists = sqlx::query_scalar::<_, i64>(
                            "SELECT COUNT(*) FROM foundations_progress WHERE user_id = ?",
                        )
                        .bind(&user.ulid)
                        .fetch_one(db)
                        .await
                        .unwrap_or(0)
                            > 0;

                        if !exists {
                            if let Err(e) = sqlx::query!(
                                "INSERT INTO foundations_progress (user_id, hour1_completed_at, squirrel_completed_at, stall_completed_at, debris_completed_at, badge_granted_at) VALUES (?, ?, ?, ?, ?, ?)",
                                user.ulid, badge.when, badge.when, badge.when, badge.when, badge.when
                            )
                            .execute(db)
                            .await {
                                eprintln!("Failed to create foundations workflow record during user sync for {}: {}", user.ulid, e);
                            } else {
                                println!("Created missing foundations workflow record for user {}", user.ulid);
                            }
                        }
                    }
                    "CWZrsNMPSZSHqKJoz8pLMQ" => {
                        // Libraries as Community Hubs
                        let exists = sqlx::query_scalar::<_, i64>(
                            "SELECT COUNT(*) FROM libraries_hubs_progress WHERE user_id = ?",
                        )
                        .bind(&user.ulid)
                        .fetch_one(db)
                        .await
                        .unwrap_or(0)
                            > 0;

                        if !exists {
                            if let Err(e) = sqlx::query!(
                                "INSERT INTO libraries_hubs_progress (user_id, hour2_completed_at, supplemental_signup_at, badge_granted_at) VALUES (?, ?, ?, ?)",
                                user.ulid, badge.when, badge.when, badge.when
                            )
                            .execute(db)
                            .await {
                                eprintln!("Failed to create libraries_hubs workflow record during user sync for {}: {}", user.ulid, e);
                            } else {
                                println!("Created missing libraries_hubs workflow record for user {}", user.ulid);
                            }
                        }
                    }
                    "e_t41dudSc6dXymoEa8iNw" => {
                        // Data Literacy
                        let exists = sqlx::query_scalar::<_, i64>(
                            "SELECT COUNT(*) FROM data_literacy_progress WHERE user_id = ?",
                        )
                        .bind(&user.ulid)
                        .fetch_one(db)
                        .await
                        .unwrap_or(0)
                            > 0;

                        if !exists {
                            if let Err(e) = sqlx::query!(
                                "INSERT INTO data_literacy_progress (user_id, tutorial_completed_at, badge_granted_at) VALUES (?, ?, ?)",
                                user.ulid, badge.when, badge.when
                            )
                            .execute(db)
                            .await {
                                eprintln!("Failed to create data_literacy workflow record during user sync for {}: {}", user.ulid, e);
                            } else {
                                println!("Created missing data_literacy workflow record for user {}", user.ulid);
                            }
                        }
                    }
                    "OP_wrFm7QauZgaXrZY-DhA" => {
                        // Higher Education
                        let exists = sqlx::query_scalar::<_, i64>(
                            "SELECT COUNT(*) FROM higher_ed_progress WHERE user_id = ?",
                        )
                        .bind(&user.ulid)
                        .fetch_one(db)
                        .await
                        .unwrap_or(0)
                            > 0;

                        if !exists {
                            if let Err(e) = sqlx::query!(
                                "INSERT INTO higher_ed_progress (user_id, tutorial_completed_at, badge_granted_at) VALUES (?, ?, ?)",
                                user.ulid, badge.when, badge.when
                            )
                            .execute(db)
                            .await {
                                eprintln!("Failed to create higher_ed workflow record during user sync for {}: {}", user.ulid, e);
                            } else {
                                println!("Created missing higher_ed workflow record for user {}", user.ulid);
                            }
                        }
                    }
                    "1OeTfgY1Q-exWqz---kPAQ" => {
                        // Data Ethics
                        let exists = sqlx::query_scalar::<_, i64>(
                            "SELECT COUNT(*) FROM data_ethics_progress WHERE user_id = ?",
                        )
                        .bind(&user.ulid)
                        .fetch_one(db)
                        .await
                        .unwrap_or(0)
                            > 0;

                        if !exists {
                            if let Err(e) = sqlx::query!(
                                "INSERT INTO data_ethics_progress (user_id, tutorial_completed_at, badge_granted_at) VALUES (?, ?, ?)",
                                user.ulid, badge.when, badge.when
                            )
                            .execute(db)
                            .await {
                                eprintln!("Failed to create data_ethics workflow record during user sync for {}: {}", user.ulid, e);
                            } else {
                                println!("Created missing data_ethics workflow record for user {}", user.ulid);
                            }
                        }
                    }
                    "a8cFJfeBTRec05glGM3_9w" => {
                        // IDEAL
                        let exists = sqlx::query_scalar::<_, i64>(
                            "SELECT COUNT(*) FROM ideal_progress WHERE user_id = ?",
                        )
                        .bind(&user.ulid)
                        .fetch_one(db)
                        .await
                        .unwrap_or(0)
                            > 0;

                        if !exists {
                            if let Err(e) = sqlx::query!(
                                "INSERT INTO ideal_progress (user_id, tutorial_completed_at, badge_granted_at) VALUES (?, ?, ?)",
                                user.ulid, badge.when, badge.when
                            )
                            .execute(db)
                            .await {
                                eprintln!("Failed to create ideal workflow record during user sync for {}: {}", user.ulid, e);
                            } else {
                                println!("Created missing ideal workflow record for user {}", user.ulid);
                            }
                        }
                    }
                    "9csPkdhzQLSZuk-OWREaKg" => {
                        // Ambassador
                        let exists = sqlx::query_scalar::<_, i64>(
                            "SELECT COUNT(*) FROM ambassador_progress WHERE user_id = ?",
                        )
                        .bind(&user.ulid)
                        .fetch_one(db)
                        .await
                        .unwrap_or(0)
                            > 0;

                        if !exists {
                            if let Err(e) = sqlx::query!(
                                "INSERT INTO ambassador_progress (user_id, tutorial_completed_at, badge_granted_at) VALUES (?, ?, ?)",
                                user.ulid, badge.when, badge.when
                            )
                            .execute(db)
                            .await {
                                eprintln!("Failed to create ambassador workflow record during user sync for {}: {}", user.ulid, e);
                            } else {
                                println!("Created missing ambassador workflow record for user {}", user.ulid);
                            }
                        }
                    }
                    "QLLs6Nm9TfqIj3_722yFQg" => {
                        // One Million Acts 2024
                        let exists = sqlx::query_scalar::<_, i64>(
                            "SELECT COUNT(*) FROM one_million_2024_progress WHERE user_id = ?",
                        )
                        .bind(&user.ulid)
                        .fetch_one(db)
                        .await
                        .unwrap_or(0)
                            > 0;

                        if !exists {
                            if let Err(e) = sqlx::query!(
                                "INSERT INTO one_million_2024_progress (user_id, completed_at, badge_granted_at) VALUES (?, ?, ?)",
                                user.ulid, badge.when, badge.when
                            )
                            .execute(db)
                            .await {
                                eprintln!("Failed to create one_million_2024 workflow record during user sync for {}: {}", user.ulid, e);
                            } else {
                                println!("Created missing one_million_2024 workflow record for user {}", user.ulid);
                            }
                        }
                    }
                    "U431wPFaTaKwUQO0WhQJRg" => {
                        // One Million Acts 2025
                        let exists = sqlx::query_scalar::<_, i64>(
                            "SELECT COUNT(*) FROM one_million_2025_progress WHERE user_id = ?",
                        )
                        .bind(&user.ulid)
                        .fetch_one(db)
                        .await
                        .unwrap_or(0)
                            > 0;

                        if !exists {
                            if let Err(e) = sqlx::query!(
                                "INSERT INTO one_million_2025_progress (user_id, completed_at, badge_granted_at) VALUES (?, ?, ?)",
                                user.ulid, badge.when, badge.when
                            )
                            .execute(db)
                            .await {
                                eprintln!("Failed to create one_million_2025 workflow record during user sync for {}: {}", user.ulid, e);
                            } else {
                                println!("Created missing one_million_2025 workflow record for user {}", user.ulid);
                            }
                        }
                    }
                    "01KPAY9A4VN929P02MECQ1W90N" => {
                        // Citizen Science for K-12 Educators
                        let exists = sqlx::query_scalar::<_, i64>(
                            "SELECT COUNT(*) FROM k12_progress WHERE user_id = ?",
                        )
                        .bind(&user.ulid)
                        .fetch_one(db)
                        .await
                        .unwrap_or(0)
                            > 0;

                        if !exists {
                            if let Err(e) = sqlx::query!(
                                "INSERT INTO k12_progress (user_id, tutorial_completed_at, badge_granted_at) VALUES (?, ?, ?)",
                                user.ulid, badge.when, badge.when
                            )
                            .execute(db)
                            .await {
                                eprintln!("Failed to create k12 workflow record during user sync for {}: {}", user.ulid, e);
                            } else {
                                println!("Created missing k12 workflow record for user {}", user.ulid);
                            }
                        }
                    }
                    _ => {
                        // Other badges don't have workflow tracking
                    }
                }
            }

            log_activity(None, "imported", user.ulid.as_ulid().ok(), None, None)
                .await
                .ok();

            if let Some(date_active) = user_date_active {
                log_activity(
                    date_active,
                    "legacy-active",
                    user.ulid.as_ulid().ok(),
                    None,
                    None,
                )
                .await
                .ok();
            }

            println!(
                "Saved user {} {} {}",
                &user.username, &user.updated, &user.ulid
            );
        }

        misc::set("user-sync-bookmark", bookmark)
            .await
            .expect("Saving sync bookmark failed");
        misc::set("user-sync-last-id", bookmark_id)
            .await
            .expect("Saving sync last_id failed");

        if got_users == 500 {
            sleep(Duration::from_secs(60)).await;
        } else {
            sleep(Duration::from_secs(60 * 60)).await;
        }
    }
}

async fn userbadges_synchronize() {
    #[derive(serde::Deserialize)]
    #[allow(dead_code)]
    struct UserbadgeDataImport {
        id: i32,
        badgeclass: String,
        when: String, // ISO 8601 timestamp string
        user_ulid: String,
        name: String,
        #[serde(default)]
        in_arrears: bool,
    }

    loop {
        let last = misc::get("userbadge-sync-bookmark")
            .await
            .expect("Retrieving sync bookmark failed")
            .unwrap_or_else(|| String::from("1900-01-01T00:00:00Z"));
        let last_id = misc::get("userbadge-sync-last-id")
            .await
            .expect("Retrieving sync last_id failed")
            .unwrap_or_else(|| 0);

        println!("Syncing userbadges since {} with last_id {}", last, last_id);

        let client = reqwest::Client::new();

        let userbadges: Vec<UserbadgeDataImport> = match client
            .get("https://scistarter.org/staff/sync/userbadges")
            .bearer_auth(env!("SYNC_TOKEN"))
            .query(&[("since", &last), ("last_id", &last_id.to_string())])
            .send()
            .await
        {
            Ok(response) => match response.error_for_status() {
                Ok(resp) => {
                    let response_text = match resp.text().await {
                        Ok(text) => text,
                        Err(e) => {
                            eprintln!("Failed to read response body: {}", e);
                            sleep(Duration::from_secs(60)).await;
                            continue;
                        }
                    };

                    match serde_json::from_str(&response_text) {
                        Ok(badges) => badges,
                        Err(e) => {
                            eprintln!("JSON parsing error: {}", e);
                            eprintln!("Response body: {}", response_text);
                            sleep(Duration::from_secs(60)).await;
                            continue;
                        }
                    }
                }
                Err(e) => {
                    eprintln!("HTTP error: {}", e);
                    sleep(Duration::from_secs(60)).await;
                    continue;
                }
            },
            Err(e) => {
                eprintln!("Request error: {}", e);
                sleep(Duration::from_secs(60)).await;
                continue;
            }
        };

        let db = db();
        let mut bookmark = last.clone();
        let mut bookmark_id = last_id;

        let got_userbadges = userbadges.len();

        for badge in userbadges {
            println!(
                "Saving userbadge {} for user {}",
                &badge.badgeclass, &badge.user_ulid
            );

            // Update bookmark to the latest timestamp and id
            if badge.when > bookmark || (badge.when == bookmark && badge.id > bookmark_id) {
                bookmark = badge.when.clone();
                bookmark_id = badge.id;
            }

            // Parse the timestamp through TimeString
            let badge_when = match TimeString::try_from(badge.when.clone()) {
                Ok(ts) => ts,
                Err(e) => {
                    eprintln!("Failed to parse timestamp '{}': {}", badge.when, e);
                    continue;
                }
            };

            // Insert the badge into the database
            let result = sqlx::query!(
                r#"insert into "user_badges" ("user_id", "badgeclass", "when", "in_arrears")
                   values (?, ?, ?, ?)
                   on conflict ("user_id", "badgeclass") do nothing"#,
                badge.user_ulid,
                badge.badgeclass,
                badge_when,
                badge.in_arrears,
            )
            .execute(db)
            .await
            .expect("Saving user badge failed");

            // The flag is the one thing about an existing badge the sync
            // corrects: orrery sets it once, at the award, but badges awarded
            // before the sync carried it arrived without it.
            if result.rows_affected() == 0 {
                sqlx::query!(
                    r#"update "user_badges" set "in_arrears" = ?
                       where "user_id" = ? and "badgeclass" = ? and "in_arrears" <> ?"#,
                    badge.in_arrears,
                    badge.user_ulid,
                    badge.badgeclass,
                    badge.in_arrears,
                )
                .execute(db)
                .await
                .expect("Correcting user badge failed");
            }

            // A badge new to hydra is passed on as the event its award was, at
            // the time of the award, so that the delayed emails bound to it are
            // scheduled as they would have been had it been earned here. Not
            // for a badge awarded in arrears, which is no fresh achievement.
            // Fired whether or not the account has arrived yet: a scheduled
            // send needs the account only when it falls due.
            if result.rows_affected() > 0 && !badge.in_arrears {
                let event = match badge.badgeclass.as_str() {
                    "6Jg_IwmfQTaJ2kUNePsO5Q" => Some(TriggerEvent::BadgeFoundations),
                    "9csPkdhzQLSZuk-OWREaKg" => Some(TriggerEvent::BadgeAmbassador),
                    _ => None,
                };

                if let (Some(event), Ok(user_id)) = (event, badge.user_ulid.as_ulid()) {
                    if let Err(e) = replay_trigger(event, user_id, badge_when.clone()).await {
                        eprintln!("Failed to replay {event} for user {}: {e}", badge.user_ulid);
                    }
                }
            }

            // Log the badge earning activity
            log_activity(
                Some(badge_when.clone()),
                "badge_earned",
                badge.user_ulid.as_ulid().ok(),
                None::<Ulid>,
                Some(badge.badgeclass.clone()),
            )
            .await
            .expect("Error logging badge activity");

            // If badge was actually inserted (not a duplicate), create workflow record
            // Only create workflow record if user exists in users table
            if result.rows_affected() > 0 {
                // Check if user exists in users table first
                let user_exists =
                    sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM users WHERE user_id = ?")
                        .bind(&badge.user_ulid)
                        .fetch_one(db)
                        .await
                        .unwrap_or(0)
                        > 0;

                if user_exists {
                    let now_str = badge_when.to_string();
                    match badge.badgeclass.as_str() {
                        // Foundations of Citizen Science
                        "6Jg_IwmfQTaJ2kUNePsO5Q" => {
                            if let Err(e) = sqlx::query!(
                                "INSERT OR IGNORE INTO foundations_progress (user_id, hour1_completed_at, squirrel_completed_at, stall_completed_at, debris_completed_at, badge_granted_at) VALUES (?, ?, ?, ?, ?, ?)",
                                badge.user_ulid, now_str, now_str, now_str, now_str, now_str
                            )
                            .execute(db)
                            .await {
                                eprintln!("Failed to create foundations workflow record for user {}: {}", badge.user_ulid, e);
                            }
                        }
                        // Libraries as Community Hubs
                        "CWZrsNMPSZSHqKJoz8pLMQ" => {
                            if let Err(e) = sqlx::query!(
                                "INSERT OR IGNORE INTO libraries_hubs_progress (user_id, hour2_completed_at, supplemental_signup_at, badge_granted_at) VALUES (?, ?, ?, ?)",
                                badge.user_ulid, now_str, now_str, now_str
                            )
                            .execute(db)
                            .await {
                                eprintln!("Failed to create libraries_hubs workflow record for user {}: {}", badge.user_ulid, e);
                            }
                        }
                        // Data Literacy
                        "e_t41dudSc6dXymoEa8iNw" => {
                            if let Err(e) = sqlx::query!(
                                "INSERT OR IGNORE INTO data_literacy_progress (user_id, tutorial_completed_at, badge_granted_at) VALUES (?, ?, ?)",
                                badge.user_ulid, now_str, now_str
                            )
                            .execute(db)
                            .await {
                                eprintln!("Failed to create data_literacy workflow record for user {}: {}", badge.user_ulid, e);
                            }
                        }
                        // Higher Education
                        "OP_wrFm7QauZgaXrZY-DhA" => {
                            if let Err(e) = sqlx::query!(
                                "INSERT OR IGNORE INTO higher_ed_progress (user_id, tutorial_completed_at, badge_granted_at) VALUES (?, ?, ?)",
                                badge.user_ulid, now_str, now_str
                            )
                            .execute(db)
                            .await {
                                eprintln!("Failed to create higher_ed workflow record for user {}: {}", badge.user_ulid, e);
                            }
                        }
                        // Data Ethics
                        "1OeTfgY1Q-exWqz---kPAQ" => {
                            if let Err(e) = sqlx::query!(
                                "INSERT OR IGNORE INTO data_ethics_progress (user_id, tutorial_completed_at, badge_granted_at) VALUES (?, ?, ?)",
                                badge.user_ulid, now_str, now_str
                            )
                            .execute(db)
                            .await {
                                eprintln!("Failed to create data_ethics workflow record for user {}: {}", badge.user_ulid, e);
                            }
                        }
                        // IDEAL
                        "a8cFJfeBTRec05glGM3_9w" => {
                            if let Err(e) = sqlx::query!(
                                "INSERT OR IGNORE INTO ideal_progress (user_id, tutorial_completed_at, badge_granted_at) VALUES (?, ?, ?)",
                                badge.user_ulid, now_str, now_str
                            )
                            .execute(db)
                            .await {
                                eprintln!("Failed to create ideal workflow record for user {}: {}", badge.user_ulid, e);
                            }
                        }
                        // Ambassador
                        "9csPkdhzQLSZuk-OWREaKg" => {
                            if let Err(e) = sqlx::query!(
                                "INSERT OR IGNORE INTO ambassador_progress (user_id, tutorial_completed_at, badge_granted_at) VALUES (?, ?, ?)",
                                badge.user_ulid, now_str, now_str
                            )
                            .execute(db)
                            .await {
                                eprintln!("Failed to create ambassador workflow record for user {}: {}", badge.user_ulid, e);
                            }
                        }
                        // One Million Acts 2024
                        "QLLs6Nm9TfqIj3_722yFQg" => {
                            if let Err(e) = sqlx::query!(
                                "INSERT OR IGNORE INTO one_million_2024_progress (user_id, completed_at, badge_granted_at) VALUES (?, ?, ?)",
                                badge.user_ulid, now_str, now_str
                            )
                            .execute(db)
                            .await {
                                eprintln!("Failed to create one_million_2024 workflow record for user {}: {}", badge.user_ulid, e);
                            }
                        }
                        // One Million Acts 2025
                        "U431wPFaTaKwUQO0WhQJRg" => {
                            if let Err(e) = sqlx::query!(
                                "INSERT OR IGNORE INTO one_million_2025_progress (user_id, completed_at, badge_granted_at) VALUES (?, ?, ?)",
                                badge.user_ulid, now_str, now_str
                            )
                            .execute(db)
                            .await {
                                eprintln!("Failed to create one_million_2025 workflow record for user {}: {}", badge.user_ulid, e);
                            }
                        }
                        // Citizen Science for K-12 Educators
                        "01KPAY9A4VN929P02MECQ1W90N" => {
                            if let Err(e) = sqlx::query!(
                                "INSERT OR IGNORE INTO k12_progress (user_id, tutorial_completed_at, badge_granted_at) VALUES (?, ?, ?)",
                                badge.user_ulid, now_str, now_str
                            )
                            .execute(db)
                            .await {
                                eprintln!("Failed to create k12 workflow record for user {}: {}", badge.user_ulid, e);
                            }
                        }
                        _ => {
                            // Other badges don't have workflow tracking
                        }
                    }
                } else {
                    println!(
                        "Badge {} for user {} - user not found in users table, skipping workflow record creation",
                        badge.badgeclass, badge.user_ulid
                    );
                }
            }

            println!(
                "Saved badge {} for user {}",
                badge.badgeclass, badge.user_ulid
            );
        }

        misc::set("userbadge-sync-bookmark", bookmark)
            .await
            .expect("Saving sync bookmark failed");
        misc::set("userbadge-sync-last-id", bookmark_id)
            .await
            .expect("Saving sync last_id failed");

        if got_userbadges == 500 {
            sleep(Duration::from_secs(60)).await;
        } else {
            sleep(Duration::from_secs(60 * 60)).await;
        }
    }
}

/// Mirror orrery's confirmed joins into the `project_joins` operational
/// store, and its "did not participate" answers into `project_declines`,
/// as [`JoinSource::LegacyOrrery`] copies dated when orrery made them.
/// Orrery keeps one row per person and project, whose kind moves between
/// prospective (0, a visit), confirmed (1) and did not participate (2), so
/// a join's copy exists exactly while that row is confirmed, a decline's
/// while it says they didn't, and neither while it's only a visit.
/// Starting bookmarks at the epoch backfills the full orrery history on
/// first run.
///
/// [`JoinSource::LegacyOrrery`]: common::message::user::JoinSource::LegacyOrrery
async fn joins_synchronize() {
    use common::timestring::TimeString;

    #[derive(serde::Deserialize)]
    struct JoinDataImport {
        id: i64,
        when: String,
        user_ulid: String,
        entity_ulid: String,
        /// The star orrery's Participant Manager puts on a participant.
        active: bool,
        activity: String,
        kind: i64,
        consented: Option<String>,
        /// Why someone who didn't join (kind 2) didn't: a code the
        /// dashboard offered, or their own words.
        reason: String,
    }

    loop {
        let last: String = misc::get("join-sync-bookmark")
            .await
            .expect("Retrieving sync bookmark failed")
            .unwrap_or_else(|| String::from("1900-01-01T00:00:00Z"));
        let last_id: i64 = misc::get("join-sync-last-id")
            .await
            .expect("Retrieving sync last_id failed")
            .unwrap_or(0);

        println!("Syncing joins since {} with last_id {}", last, last_id);

        let client = reqwest::Client::new();

        let joins: Vec<JoinDataImport> = match client
            .get("https://scistarter.org/staff/sync/joins")
            .bearer_auth(env!("SYNC_TOKEN"))
            .query(&[("since", &last), ("last_id", &last_id.to_string())])
            .send()
            .await
        {
            Ok(response) => match response.error_for_status() {
                Ok(resp) => {
                    let response_text = match resp.text().await {
                        Ok(text) => text,
                        Err(e) => {
                            eprintln!("Failed to read joins response body: {}", e);
                            sleep(Duration::from_secs(60)).await;
                            continue;
                        }
                    };

                    match serde_json::from_str(&response_text) {
                        Ok(joins) => joins,
                        Err(e) => {
                            eprintln!("Joins JSON parsing error: {}", e);
                            eprintln!("Response body: {}", response_text);
                            sleep(Duration::from_secs(60)).await;
                            continue;
                        }
                    }
                }
                Err(e) => {
                    eprintln!("Joins HTTP error: {}", e);
                    sleep(Duration::from_secs(60)).await;
                    continue;
                }
            },
            Err(e) => {
                eprintln!("Joins request error: {}", e);
                sleep(Duration::from_secs(60)).await;
                continue;
            }
        };

        let db = db();
        let mut bookmark = last.clone();
        let mut bookmark_id = last_id;
        let got_joins = joins.len();
        let mut stopped_early = false;

        for join in joins {
            // Orrery counts a join confirmed by its kind alone; `active` is
            // only the participant's star.
            let when = TimeString::try_from(join.when.clone())
                .map_err(|e| anyhow::anyhow!("unreadable time {:?}: {e}", join.when));
            let result = match (join.kind, when) {
                (1, Ok(when)) => {
                    project_joins::store_legacy_join(
                        db,
                        &join.user_ulid,
                        &join.entity_ulid,
                        &when,
                        join.active,
                        join.consented.as_deref(),
                    )
                    .await
                }
                (2, Ok(when)) => {
                    project_declines::store_legacy_decline(
                        db,
                        &join.user_ulid,
                        &join.entity_ulid,
                        &when,
                        &join.reason,
                    )
                    .await
                }
                (1 | 2, Err(e)) => Err(e),
                _ => {
                    match project_joins::retract_legacy_join(db, &join.user_ulid, &join.entity_ulid)
                        .await
                    {
                        Ok(()) => {
                            project_declines::retract_legacy_decline(
                                db,
                                &join.user_ulid,
                                &join.entity_ulid,
                            )
                            .await
                        }
                        Err(e) => Err(e),
                    }
                }
            };

            if let Err(e) = result {
                // Most likely the user row hasn't been synced yet.
                // Stop without advancing past this row; the retry after
                // the user sync catches up will pick it up again.
                eprintln!(
                    "Failed to save join {} for user {}: {}",
                    join.id, join.user_ulid, e
                );
                stopped_early = true;
                break;
            }

            if join.activity > bookmark || (join.activity == bookmark && join.id > bookmark_id) {
                bookmark = join.activity;
                bookmark_id = join.id;
            }
        }

        misc::set("join-sync-bookmark", bookmark)
            .await
            .expect("Saving sync bookmark failed");
        misc::set("join-sync-last-id", bookmark_id)
            .await
            .expect("Saving sync last_id failed");

        if stopped_early {
            sleep(Duration::from_secs(60)).await;
        } else if got_joins == 500 {
            // Full page: more history is waiting, keep going quickly so
            // the initial backfill completes in reasonable time.
            sleep(Duration::from_secs(1)).await;
        } else {
            sleep(Duration::from_secs(60 * 60)).await;
        }
    }
}

/// Mirror orrery's bookmarks into the `bookmarks` operational store. Orrery's
/// `active` is the star its Participant Manager puts on a saver, and is kept
/// as `starred`; a save orrery withdraws it deletes, which this feed cannot
/// show, so `bookmarks::reconcile_with_orrery` carries those across.
/// Starting bookmarks at the epoch backfills the full orrery history on
/// first run.
async fn bookmarks_synchronize() {
    #[derive(serde::Deserialize)]
    struct BookmarkDataImport {
        id: i64,
        when: String,
        user_ulid: String,
        entity_ulid: String,
        active: bool,
        activity: String,
        contacted: Option<String>,
    }

    loop {
        let last: String = misc::get("bookmark-sync-bookmark")
            .await
            .expect("Retrieving sync bookmark failed")
            .unwrap_or_else(|| String::from("1900-01-01T00:00:00Z"));
        let last_id: i64 = misc::get("bookmark-sync-last-id")
            .await
            .expect("Retrieving sync last_id failed")
            .unwrap_or(0);

        println!("Syncing bookmarks since {} with last_id {}", last, last_id);

        let client = reqwest::Client::new();

        let bookmarks: Vec<BookmarkDataImport> = match client
            .get("https://scistarter.org/staff/sync/bookmarks")
            .bearer_auth(env!("SYNC_TOKEN"))
            .query(&[("since", &last), ("last_id", &last_id.to_string())])
            .send()
            .await
        {
            Ok(response) => match response.error_for_status() {
                Ok(resp) => {
                    let response_text = match resp.text().await {
                        Ok(text) => text,
                        Err(e) => {
                            eprintln!("Failed to read bookmarks response body: {}", e);
                            sleep(Duration::from_secs(60)).await;
                            continue;
                        }
                    };

                    match serde_json::from_str(&response_text) {
                        Ok(bookmarks) => bookmarks,
                        Err(e) => {
                            eprintln!("Bookmarks JSON parsing error: {}", e);
                            eprintln!("Response body: {}", response_text);
                            sleep(Duration::from_secs(60)).await;
                            continue;
                        }
                    }
                }
                Err(e) => {
                    eprintln!("Bookmarks HTTP error: {}", e);
                    sleep(Duration::from_secs(60)).await;
                    continue;
                }
            },
            Err(e) => {
                eprintln!("Bookmarks request error: {}", e);
                sleep(Duration::from_secs(60)).await;
                continue;
            }
        };

        let db = db();
        let mut bookmark = last.clone();
        let mut bookmark_id = last_id;
        let got_bookmarks = bookmarks.len();
        let mut stopped_early = false;

        for bm in bookmarks {
            let result = sqlx::query!(
                r#"INSERT INTO "bookmarks"
                       ("user_id", "project_id", "created", "activity", "contacted", "starred")
                   VALUES (?, ?, ?, ?, ?, ?)
                   ON CONFLICT ("user_id", "project_id") DO UPDATE SET
                       "created" = excluded."created",
                       "activity" = excluded."activity",
                       "contacted" = excluded."contacted",
                       "starred" = excluded."starred""#,
                bm.user_ulid,
                bm.entity_ulid,
                bm.when,
                bm.activity,
                bm.contacted,
                bm.active,
            )
            .execute(db)
            .await;

            if let Err(e) = result {
                // Most likely the user row hasn't been synced yet.
                // Stop without advancing past this row; the retry after
                // the user sync catches up will pick it up again.
                eprintln!(
                    "Failed to save bookmark {} for user {}: {}",
                    bm.id, bm.user_ulid, e
                );
                stopped_early = true;
                break;
            }

            if bm.activity > bookmark || (bm.activity == bookmark && bm.id > bookmark_id) {
                bookmark = bm.activity;
                bookmark_id = bm.id;
            }
        }

        misc::set("bookmark-sync-bookmark", bookmark)
            .await
            .expect("Saving sync bookmark failed");
        misc::set("bookmark-sync-last-id", bookmark_id)
            .await
            .expect("Saving sync last_id failed");

        if stopped_early {
            sleep(Duration::from_secs(60)).await;
        } else if got_bookmarks == 500 {
            // Full page: more history is waiting, keep going quickly so
            // the initial backfill completes in reasonable time.
            sleep(Duration::from_secs(1)).await;
        } else {
            sleep(Duration::from_secs(60 * 60)).await;
        }
    }
}

async fn certificates_synchronize() {
    #[derive(serde::Deserialize)]
    struct CertificateDataImport {
        id: i32,
        user_ulid: String,
        project: String,
        mode: String,
        when: String,
    }

    loop {
        let last = misc::get("certificate-sync-bookmark")
            .await
            .expect("Retrieving sync bookmark failed")
            .unwrap_or_else(|| String::from("1900-01-01T00:00:00Z"));
        let last_id = misc::get("certificate-sync-last-id")
            .await
            .expect("Retrieving sync last_id failed")
            .unwrap_or(0);

        let client = reqwest::Client::new();

        let certs: Vec<CertificateDataImport> = match client
            .get("https://scistarter.org/staff/sync/certificates")
            .bearer_auth(env!("SYNC_TOKEN"))
            .query(&[("since", &last), ("last_id", &last_id.to_string())])
            .send()
            .await
        {
            Ok(response) => match response.error_for_status() {
                Ok(resp) => {
                    let response_text = match resp.text().await {
                        Ok(text) => text,
                        Err(e) => {
                            eprintln!("Failed to read response body: {}", e);
                            sleep(Duration::from_secs(60)).await;
                            continue;
                        }
                    };

                    match serde_json::from_str(&response_text) {
                        Ok(certs) => certs,
                        Err(e) => {
                            eprintln!("JSON parsing error: {}", e);
                            eprintln!("Response body: {}", response_text);
                            sleep(Duration::from_secs(60)).await;
                            continue;
                        }
                    }
                }
                Err(e) => {
                    eprintln!("HTTP error: {}", e);
                    sleep(Duration::from_secs(60)).await;
                    continue;
                }
            },
            Err(e) => {
                eprintln!("Request error: {}", e);
                sleep(Duration::from_secs(60)).await;
                continue;
            }
        };

        let mut bookmark = last.clone();
        let mut bookmark_id = last_id;

        let got_certs = certs.len();

        for cert in certs {
            if cert.when > bookmark || (cert.when == bookmark && cert.id > bookmark_id) {
                bookmark = cert.when.clone();
                bookmark_id = cert.id;
            }

            let certificate_id = Ulid::new().to_string();

            // INSERT OR IGNORE deduplicates on (user_id, project, mode)
            let inserted = match sqlx::query!(
                r#"INSERT OR IGNORE INTO certificates (certificate_id, created_at, user_id, project, mode)
                   VALUES (?, ?, ?, ?, ?)"#,
                certificate_id,
                cert.when,
                cert.user_ulid,
                cert.project,
                cert.mode,
            )
            .execute(db())
            .await
            {
                Ok(result) => result.rows_affected() > 0,
                Err(e) => {
                    eprintln!(
                        "Failed to save certificate for user {}: {}",
                        cert.user_ulid, e
                    );
                    false
                }
            };

            // orrery issues the Champion certificate as the Champion training
            // completes, once per person, so a new one is that completion:
            // passed on at its time, for the delayed emails bound to it.
            if inserted && cert.mode == "champion" && cert.project.is_empty() {
                match (
                    cert.user_ulid.as_ulid(),
                    TimeString::try_from(cert.when.clone()),
                ) {
                    (Ok(user_id), Ok(when)) => {
                        if let Err(e) =
                            replay_trigger(TriggerEvent::AmbassadorTrainingComplete, user_id, when)
                                .await
                        {
                            eprintln!(
                                "Failed to replay Champion training completion for user {}: {e}",
                                cert.user_ulid
                            );
                        }
                    }
                    _ => eprintln!(
                        "Unreadable Champion certificate for user {} at {}",
                        cert.user_ulid, cert.when
                    ),
                }
            }
        }

        misc::set("certificate-sync-bookmark", bookmark)
            .await
            .expect("Saving sync bookmark failed");
        misc::set("certificate-sync-last-id", bookmark_id)
            .await
            .expect("Saving sync last_id failed");

        if got_certs == 500 {
            sleep(Duration::from_secs(60)).await;
        } else {
            sleep(Duration::from_secs(60 * 60)).await;
        }
    }
}

async fn workflow_states_synchronize() {
    #[derive(serde::Deserialize)]
    struct WorkflowStateImport {
        id: i32,
        ulid: String,
        workflow: String,
        state: String,
        state_changed: String,
    }

    loop {
        let last = misc::get("workflow-state-sync-bookmark")
            .await
            .expect("Retrieving sync bookmark failed")
            .unwrap_or_else(|| String::from("1900-01-01T00:00:00Z"));
        let last_id = misc::get("workflow-state-sync-last-id")
            .await
            .expect("Retrieving sync last_id failed")
            .unwrap_or(0);

        let client = reqwest::Client::new();

        let states: Vec<WorkflowStateImport> = match client
            .get("https://scistarter.org/staff/sync/workflow_states")
            .bearer_auth(env!("SYNC_TOKEN"))
            .query(&[("since", &last), ("last_id", &last_id.to_string())])
            .send()
            .await
        {
            Ok(response) => match response.error_for_status() {
                Ok(resp) => {
                    let response_text = match resp.text().await {
                        Ok(text) => text,
                        Err(e) => {
                            eprintln!("Failed to read workflow_states response body: {}", e);
                            sleep(Duration::from_secs(60)).await;
                            continue;
                        }
                    };

                    match serde_json::from_str(&response_text) {
                        Ok(states) => states,
                        Err(e) => {
                            eprintln!("JSON parsing error for workflow_states: {}", e);
                            eprintln!("Response body: {}", response_text);
                            sleep(Duration::from_secs(60)).await;
                            continue;
                        }
                    }
                }
                Err(e) => {
                    eprintln!("HTTP error for workflow_states: {}", e);
                    sleep(Duration::from_secs(60)).await;
                    continue;
                }
            },
            Err(e) => {
                eprintln!("Request error for workflow_states: {}", e);
                sleep(Duration::from_secs(60)).await;
                continue;
            }
        };

        let db = db();
        let mut bookmark = last.clone();
        let mut bookmark_id = last_id;

        let got_states = states.len();

        for ws in states {
            if ws.state_changed > bookmark || (ws.state_changed == bookmark && ws.id > bookmark_id)
            {
                bookmark = ws.state_changed.clone();
                bookmark_id = ws.id;
            }

            // Use state_changed as the upper bound for completed step timestamps
            let ts = &ws.state_changed;

            let result = match ws.workflow.as_str() {
                "foundations" => apply_foundations_state(db, &ws.ulid, &ws.state, ts).await,
                "libraries_hubs" => apply_libraries_hubs_state(db, &ws.ulid, &ws.state, ts).await,
                "ambassador" => apply_ambassador_state(db, &ws.ulid, &ws.state, ts).await,
                "data_literacy" => {
                    apply_simple_tutorial_state(
                        db,
                        "data_literacy_progress",
                        &ws.ulid,
                        &ws.state,
                        ts,
                    )
                    .await
                }
                "higher_ed" => apply_higher_ed_state(db, &ws.ulid, &ws.state, ts).await,
                "data_ethics" => {
                    apply_simple_tutorial_state(db, "data_ethics_progress", &ws.ulid, &ws.state, ts)
                        .await
                }
                "ideal" => {
                    apply_simple_tutorial_state(db, "ideal_progress", &ws.ulid, &ws.state, ts).await
                }
                "k12" => apply_k12_state(db, &ws.ulid, &ws.state, ts).await,
                other => {
                    eprintln!("Unknown workflow type: {}", other);
                    Ok(())
                }
            };

            if let Err(e) = result {
                eprintln!(
                    "Failed to apply workflow state {} {} for user {}: {}",
                    ws.workflow, ws.state, ws.ulid, e
                );
            }
        }

        misc::set("workflow-state-sync-bookmark", bookmark)
            .await
            .expect("Saving sync bookmark failed");
        misc::set("workflow-state-sync-last-id", bookmark_id)
            .await
            .expect("Saving sync last_id failed");

        if got_states == 500 {
            sleep(Duration::from_secs(60)).await;
        } else {
            sleep(Duration::from_secs(60 * 60)).await;
        }
    }
}

/// Foundations states: initial → hour1 → squirrel/stall/debris → bookmark2
/// Each later state implies all earlier steps were completed.
async fn apply_foundations_state(
    db: &sqlx::SqlitePool,
    user_id: &str,
    state: &str,
    ts: &str,
) -> Result<(), anyhow::Error> {
    // Ensure row exists
    sqlx::query!(
        "INSERT OR IGNORE INTO foundations_progress (user_id) VALUES (?)",
        user_id
    )
    .execute(db)
    .await?;

    let had_tutorial = sqlx::query_scalar!(
        r#"SELECT hour1_completed_at IS NOT NULL AS "done!: bool" FROM foundations_progress WHERE user_id = ?"#,
        user_id
    )
    .fetch_one(db)
    .await?;

    match state {
        "hour1" => {
            sqlx::query!(
                "UPDATE foundations_progress SET hour1_completed_at = COALESCE(hour1_completed_at, ?) WHERE user_id = ?",
                ts, user_id
            ).execute(db).await?;
        }
        "squirrel" => {
            sqlx::query!(
                "UPDATE foundations_progress SET hour1_completed_at = COALESCE(hour1_completed_at, ?), squirrel_completed_at = COALESCE(squirrel_completed_at, ?) WHERE user_id = ?",
                ts, ts, user_id
            ).execute(db).await?;
        }
        "stall" => {
            sqlx::query!(
                "UPDATE foundations_progress SET hour1_completed_at = COALESCE(hour1_completed_at, ?), stall_completed_at = COALESCE(stall_completed_at, ?) WHERE user_id = ?",
                ts, ts, user_id
            ).execute(db).await?;
        }
        "debris" => {
            sqlx::query!(
                "UPDATE foundations_progress SET hour1_completed_at = COALESCE(hour1_completed_at, ?), debris_completed_at = COALESCE(debris_completed_at, ?) WHERE user_id = ?",
                ts, ts, user_id
            ).execute(db).await?;
        }
        "bookmark2" => {
            sqlx::query!(
                r#"UPDATE foundations_progress SET
                    hour1_completed_at = COALESCE(hour1_completed_at, ?),
                    squirrel_completed_at = COALESCE(squirrel_completed_at, ?),
                    stall_completed_at = COALESCE(stall_completed_at, ?),
                    debris_completed_at = COALESCE(debris_completed_at, ?),
                    badge_granted_at = COALESCE(badge_granted_at, ?)
                   WHERE user_id = ?"#,
                ts,
                ts,
                ts,
                ts,
                ts,
                user_id
            )
            .execute(db)
            .await?;
        }
        // Legacy intermediate states
        "participation" | "bookmark1" => {
            sqlx::query!(
                "UPDATE foundations_progress SET hour1_completed_at = COALESCE(hour1_completed_at, ?) WHERE user_id = ?",
                ts, user_id
            ).execute(db).await?;
        }
        _ => return Ok(()),
    }

    // Every state above implies the tutorial. Its completion is what makes a
    // nudge to start Foundations moot, so it is passed on, at its time, the
    // first time the sync sees it.
    if !had_tutorial {
        replay_trigger(
            TriggerEvent::FoundationsTutorial,
            user_id.as_ulid()?,
            TimeString::try_from(ts.to_string())?,
        )
        .await?;
    }

    Ok(())
}

/// Libraries Hubs states: initial → hour2 → supplemental
async fn apply_libraries_hubs_state(
    db: &sqlx::SqlitePool,
    user_id: &str,
    state: &str,
    ts: &str,
) -> Result<(), anyhow::Error> {
    sqlx::query!(
        "INSERT OR IGNORE INTO libraries_hubs_progress (user_id) VALUES (?)",
        user_id
    )
    .execute(db)
    .await?;

    match state {
        "hour2" => {
            sqlx::query!(
                "UPDATE libraries_hubs_progress SET hour2_completed_at = COALESCE(hour2_completed_at, ?) WHERE user_id = ?",
                ts, user_id
            ).execute(db).await?;
        }
        "supplemental" => {
            sqlx::query!(
                r#"UPDATE libraries_hubs_progress SET
                    hour2_completed_at = COALESCE(hour2_completed_at, ?),
                    supplemental_signup_at = COALESCE(supplemental_signup_at, ?),
                    badge_granted_at = COALESCE(badge_granted_at, ?)
                   WHERE user_id = ?"#,
                ts,
                ts,
                ts,
                user_id
            )
            .execute(db)
            .await?;
        }
        _ => {}
    }

    Ok(())
}

/// Ambassador states: initial → tutorial → application → verified → passed
async fn apply_ambassador_state(
    db: &sqlx::SqlitePool,
    user_id: &str,
    state: &str,
    ts: &str,
) -> Result<(), anyhow::Error> {
    sqlx::query!(
        "INSERT OR IGNORE INTO ambassador_progress (user_id) VALUES (?)",
        user_id
    )
    .execute(db)
    .await?;

    // tutorial_completed_at = the Champion tutorial (grants the Champion
    // certificate in orrery). The Certified Ambassador badge is granted at the
    // "verified" state (orrery's verified_enter); "passed" follows verified, so
    // it also implies the badge. "application"/"international"/"rejected"/"failed"
    // are tutorial-complete (Champion) but not badge-earning.
    match state {
        "tutorial" | "application" | "international" | "rejected" | "failed" => {
            sqlx::query!(
                "UPDATE ambassador_progress SET tutorial_completed_at = COALESCE(tutorial_completed_at, ?) WHERE user_id = ?",
                ts, user_id
            ).execute(db).await?;
        }
        "verified" | "passed" => {
            sqlx::query!(
                r#"UPDATE ambassador_progress SET
                    tutorial_completed_at = COALESCE(tutorial_completed_at, ?),
                    badge_granted_at = COALESCE(badge_granted_at, ?)
                   WHERE user_id = ?"#,
                ts,
                ts,
                user_id
            )
            .execute(db)
            .await?;
        }
        _ => {}
    }

    // Date the ways the route can close. hydra derives the funnel stage from
    // these milestones, so recording orrery's closure here is what keeps a
    // later native staff review from reading the same verdict as fresh and
    // re-sending the entry email orrery already sent. This is a sync, so the
    // stamp is all it does: `close_route` reports whether it landed, and here
    // that answer is deliberately discarded.
    let closed = match state {
        "rejected" => Some(crate::ambassador::ClosedRoute::Rejected),
        "international" => Some(crate::ambassador::ClosedRoute::International),
        "failed" => Some(crate::ambassador::ClosedRoute::ScreeningFailed),
        _ => None,
    };

    if let Some(closed) = closed {
        crate::ambassador::close_route(user_id, closed, ts).await?;
    }

    Ok(())
}

/// Higher Ed states: initial → tutorial → list → explore
async fn apply_higher_ed_state(
    db: &sqlx::SqlitePool,
    user_id: &str,
    state: &str,
    ts: &str,
) -> Result<(), anyhow::Error> {
    sqlx::query!(
        "INSERT OR IGNORE INTO higher_ed_progress (user_id) VALUES (?)",
        user_id
    )
    .execute(db)
    .await?;

    // orrery's HigherEdState is sequential (tutorial → list → explore), and each
    // state's levels are cumulative, so a later state implies the earlier ones.
    // Reaching explore grants the badge.
    match state {
        "tutorial" => {
            sqlx::query!(
                "UPDATE higher_ed_progress SET tutorial_completed_at = COALESCE(tutorial_completed_at, ?) WHERE user_id = ?",
                ts, user_id
            ).execute(db).await?;
        }
        "list" => {
            sqlx::query!(
                r#"UPDATE higher_ed_progress SET
                    tutorial_completed_at = COALESCE(tutorial_completed_at, ?),
                    list_completed_at = COALESCE(list_completed_at, ?)
                   WHERE user_id = ?"#,
                ts,
                ts,
                user_id
            )
            .execute(db)
            .await?;
        }
        "explore" => {
            sqlx::query!(
                r#"UPDATE higher_ed_progress SET
                    tutorial_completed_at = COALESCE(tutorial_completed_at, ?),
                    list_completed_at = COALESCE(list_completed_at, ?),
                    explore_completed_at = COALESCE(explore_completed_at, ?),
                    badge_granted_at = COALESCE(badge_granted_at, ?)
                   WHERE user_id = ?"#,
                ts,
                ts,
                ts,
                ts,
                user_id
            )
            .execute(db)
            .await?;
        }
        _ => {}
    }

    Ok(())
}

/// K-12 Educators states: initial → tutorial
/// Reaching tutorial grants the badge.
async fn apply_k12_state(
    db: &sqlx::SqlitePool,
    user_id: &str,
    state: &str,
    ts: &str,
) -> Result<(), anyhow::Error> {
    sqlx::query!(
        "INSERT OR IGNORE INTO k12_progress (user_id) VALUES (?)",
        user_id
    )
    .execute(db)
    .await?;

    match state {
        "tutorial" => {
            sqlx::query!(
                r#"UPDATE k12_progress SET
                    tutorial_completed_at = COALESCE(tutorial_completed_at, ?),
                    badge_granted_at = COALESCE(badge_granted_at, ?)
                   WHERE user_id = ?"#,
                ts,
                ts,
                user_id
            )
            .execute(db)
            .await?;
        }
        _ => {}
    }

    Ok(())
}

/// Simple tutorial workflows (data_literacy, data_ethics, ideal):
/// initial → tutorial (terminal, grants badge)
async fn apply_simple_tutorial_state(
    db: &sqlx::SqlitePool,
    table: &str,
    user_id: &str,
    state: &str,
    ts: &str,
) -> Result<(), anyhow::Error> {
    // `table` cannot be a bind parameter (it is a SQL identifier), so it is
    // interpolated directly. SAFETY: every caller passes a hardcoded table name,
    // never untrusted input, so this is not an injection vector.
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "INSERT OR IGNORE INTO {} (user_id) VALUES (?)",
        table
    )))
    .bind(user_id)
    .execute(db)
    .await?;

    if state == "tutorial" {
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "UPDATE {} SET tutorial_completed_at = COALESCE(tutorial_completed_at, ?), badge_granted_at = COALESCE(badge_granted_at, ?) WHERE user_id = ?",
            table
        )))
        .bind(ts)
        .bind(ts)
        .bind(user_id)
        .execute(db)
        .await?;
    }

    Ok(())
}

async fn claim_codes_synchronize() {
    if cfg!(debug_assertions) {
        return;
    }

    #[derive(serde::Deserialize)]
    struct ClaimCodeDataImport {
        id: i32,
        code: String,
        category: String,
        claimed: bool,
        claimed_by: Option<String>,
        claimed_at: Option<String>,
    }

    loop {
        let last_id: i32 = misc::get("claim-code-sync-last-id")
            .await
            .expect("Retrieving sync last_id failed")
            .unwrap_or(0);
        let claimed_since: String = misc::get("claim-code-sync-claimed-since")
            .await
            .expect("Retrieving sync claimed_since failed")
            .unwrap_or_else(|| String::from("1900-01-01T00:00:00Z"));

        println!(
            "Syncing claim codes with last_id {} and claimed_since {}",
            last_id, claimed_since
        );

        let client = reqwest::Client::new();

        let claim_codes: Vec<ClaimCodeDataImport> = match client
            .get("https://scistarter.org/staff/sync/claim_codes")
            .bearer_auth(env!("SYNC_TOKEN"))
            .query(&[
                ("last_id", &last_id.to_string()),
                ("claimed_since", &claimed_since),
            ])
            .send()
            .await
        {
            Ok(response) => match response.error_for_status() {
                Ok(resp) => {
                    let response_text = match resp.text().await {
                        Ok(text) => text,
                        Err(e) => {
                            eprintln!("Failed to read claim_codes response body: {}", e);
                            sleep(Duration::from_secs(60)).await;
                            continue;
                        }
                    };

                    match serde_json::from_str(&response_text) {
                        Ok(codes) => codes,
                        Err(e) => {
                            eprintln!("JSON parsing error for claim_codes: {}", e);
                            eprintln!("Response body: {}", response_text);
                            sleep(Duration::from_secs(60)).await;
                            continue;
                        }
                    }
                }
                Err(e) => {
                    eprintln!("HTTP error for claim_codes: {}", e);
                    sleep(Duration::from_secs(60)).await;
                    continue;
                }
            },
            Err(e) => {
                eprintln!("Request error for claim_codes: {}", e);
                sleep(Duration::from_secs(60)).await;
                continue;
            }
        };

        let db = db();
        let mut new_last_id = last_id;
        let mut new_claimed_since = claimed_since.clone();

        let got_codes = claim_codes.len();

        for code in claim_codes {
            if code.id > new_last_id {
                new_last_id = code.id;
            }

            if let Some(ref ca) = code.claimed_at {
                if *ca > new_claimed_since {
                    new_claimed_since = ca.clone();
                }
            }

            let claimed = code.claimed as i32;

            if let Err(e) = sqlx::query!(
                r#"INSERT OR REPLACE INTO claim_codes
                   (id, code, category, claimed, claimed_by, claimed_at)
                   VALUES (?, ?, ?, ?, ?, ?)"#,
                code.id,
                code.code,
                code.category,
                claimed,
                code.claimed_by,
                code.claimed_at,
            )
            .execute(db)
            .await
            {
                eprintln!("Failed to insert claim code {}: {}", code.id, e);
                continue;
            }

            println!(
                "Synced claim code {} (category: {})",
                code.id, code.category
            );
        }

        misc::set("claim-code-sync-last-id", new_last_id)
            .await
            .expect("Saving sync last_id failed");
        misc::set("claim-code-sync-claimed-since", new_claimed_since)
            .await
            .expect("Saving sync claimed_since failed");

        if got_codes == 0 {
            println!("No new claim codes to sync");
        }

        if got_codes == 500 {
            sleep(Duration::from_secs(60)).await;
        } else {
            sleep(Duration::from_secs(60 * 60)).await;
        }
    }
}

/// Mirror orrery's ambassador applications into our own table.
///
/// Orrery is the system of record: every synced column overwrites ours,
/// review fields included, so a review made in our grid does not survive the
/// next pass. That is the agreed policy while orrery still owns the process.
///
/// The cursor is `(updated, id)`, but orrery's `updated` is a **date**, so a
/// row edited later on a day we have already passed would hide behind the
/// cursor. Once caught up (a short batch) we rewind `last_id` to 0, which
/// re-reads that final day next pass. Re-reading is free because the upsert is
/// idempotent.
async fn applications_synchronize() {
    #[derive(serde::Deserialize)]
    struct ApplicationDataImport {
        id: i32,
        user_ulid: String,
        updated: String,
        submitted: String,
        contact_email: String,
        phone: String,
        city: String,
        state: String,
        tee_size: String,
        gender: String,
        ethnicity: String,
        handles: String,
        birthdate: Option<String>,
        self_description: String,
        introduction: String,
        introduction_other: String,
        experience: String,
        motivation: String,
        related: String,
        vision: String,
        activities: String,
        community_access: String,
        questions: String,
        bio: String,
        youtube_video_url: String,
        citscimonth: bool,
        background_check: bool,
        conduct: bool,
        signature_name: String,
        signature_date: Option<String>,
        draft: bool,
        hidden: bool,
        marked: bool,
        archived: bool,
        cohort: i16,
        app_status: i16,
        screening_status: i16,
        verified: Option<String>,
        orientation: Option<String>,
        kit_sent: Option<String>,
        renewal_date: Option<String>,
        welcome_sent: bool,
        rejection_sent: bool,
        survey: bool,
        reviewers: String,
        notes: String,
        // The directory's shuffle position. Absent from a payload orrery sent
        // before it carried the field; the row then keeps the one it has, or
        // draws one on insert, so the sync survives orrery deploying second.
        #[serde(default)]
        position: Option<f64>,
    }

    loop {
        let last = misc::get("application-sync-bookmark")
            .await
            .expect("Retrieving sync bookmark failed")
            .unwrap_or_else(|| String::from("1900-01-01"));
        let last_id = misc::get("application-sync-last-id")
            .await
            .expect("Retrieving sync last_id failed")
            .unwrap_or(0);

        let client = reqwest::Client::new();

        let applications: Vec<ApplicationDataImport> = match client
            .get("https://scistarter.org/staff/sync/applications")
            .bearer_auth(env!("SYNC_TOKEN"))
            .query(&[("since", &last), ("last_id", &last_id.to_string())])
            .send()
            .await
        {
            Ok(response) => match response.error_for_status() {
                Ok(resp) => {
                    let response_text = match resp.text().await {
                        Ok(text) => text,
                        Err(e) => {
                            eprintln!("Failed to read application response body: {}", e);
                            sleep(Duration::from_secs(60)).await;
                            continue;
                        }
                    };

                    match serde_json::from_str(&response_text) {
                        Ok(applications) => applications,
                        Err(e) => {
                            eprintln!("Application JSON parsing error: {}", e);
                            eprintln!("Response body: {}", response_text);
                            sleep(Duration::from_secs(60)).await;
                            continue;
                        }
                    }
                }
                Err(e) => {
                    eprintln!("Application HTTP error: {}", e);
                    sleep(Duration::from_secs(60)).await;
                    continue;
                }
            },
            Err(e) => {
                eprintln!("Application request error: {}", e);
                sleep(Duration::from_secs(60)).await;
                continue;
            }
        };

        let mut bookmark = last.clone();
        let mut bookmark_id = last_id;

        let got_applications = applications.len();
        let mut stalled = false;

        for application in applications {
            // The row references a user, so an application can arrive before
            // the user sync has caught up. Stopping the bookmark at the last
            // row that landed means the next pass retries this one rather than
            // stepping over it and losing the application for good.
            let saved = sqlx::query!(
                r#"INSERT INTO "ambassador_applications" (
                     "user_id", "contact_email", "phone", "city", "state", "tee_size",
                     "gender", "ethnicity", "handles", "birthdate", "self_description",
                     "introduction", "introduction_other", "experience", "motivation",
                     "related", "vision", "activities", "community_access", "questions",
                     "bio", "youtube_video_url", "citscimonth", "background_check",
                     "conduct", "signature_name", "signature_date", "draft", "hidden",
                     "marked", "archived", "cohort", "app_status", "screening_status",
                     "verified", "orientation", "kit_sent", "renewal_date",
                     "welcome_sent", "rejection_sent", "survey", "reviewers", "notes",
                     "submitted", "updated_at", "position"
                   ) VALUES (
                     ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?,
                     ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?
                   )
                   ON CONFLICT ("user_id") DO UPDATE SET
                     "contact_email" = excluded."contact_email",
                     "phone" = excluded."phone",
                     "city" = excluded."city",
                     "state" = excluded."state",
                     "tee_size" = excluded."tee_size",
                     "gender" = excluded."gender",
                     "ethnicity" = excluded."ethnicity",
                     "handles" = excluded."handles",
                     "birthdate" = excluded."birthdate",
                     "self_description" = excluded."self_description",
                     "introduction" = excluded."introduction",
                     "introduction_other" = excluded."introduction_other",
                     "experience" = excluded."experience",
                     "motivation" = excluded."motivation",
                     "related" = excluded."related",
                     "vision" = excluded."vision",
                     "activities" = excluded."activities",
                     "community_access" = excluded."community_access",
                     "questions" = excluded."questions",
                     "bio" = excluded."bio",
                     "youtube_video_url" = excluded."youtube_video_url",
                     "citscimonth" = excluded."citscimonth",
                     "background_check" = excluded."background_check",
                     "conduct" = excluded."conduct",
                     "signature_name" = excluded."signature_name",
                     "signature_date" = excluded."signature_date",
                     "draft" = excluded."draft",
                     "hidden" = excluded."hidden",
                     "marked" = excluded."marked",
                     "archived" = excluded."archived",
                     "cohort" = excluded."cohort",
                     "app_status" = excluded."app_status",
                     "screening_status" = excluded."screening_status",
                     "verified" = excluded."verified",
                     "orientation" = excluded."orientation",
                     "kit_sent" = excluded."kit_sent",
                     "renewal_date" = excluded."renewal_date",
                     "welcome_sent" = excluded."welcome_sent",
                     "rejection_sent" = excluded."rejection_sent",
                     "survey" = excluded."survey",
                     "reviewers" = excluded."reviewers",
                     "notes" = excluded."notes",
                     "submitted" = excluded."submitted",
                     "updated_at" = excluded."updated_at",
                     "position" = COALESCE(excluded."position", "ambassador_applications"."position")"#,
                application.user_ulid,
                application.contact_email,
                application.phone,
                application.city,
                application.state,
                application.tee_size,
                application.gender,
                application.ethnicity,
                application.handles,
                application.birthdate,
                application.self_description,
                application.introduction,
                application.introduction_other,
                application.experience,
                application.motivation,
                application.related,
                application.vision,
                application.activities,
                application.community_access,
                application.questions,
                application.bio,
                application.youtube_video_url,
                application.citscimonth,
                application.background_check,
                application.conduct,
                application.signature_name,
                application.signature_date,
                application.draft,
                application.hidden,
                application.marked,
                application.archived,
                application.cohort,
                application.app_status,
                application.screening_status,
                application.verified,
                application.orientation,
                application.kit_sent,
                application.renewal_date,
                application.welcome_sent,
                application.rejection_sent,
                application.survey,
                application.reviewers,
                application.notes,
                application.submitted,
                application.updated,
                application.position,
            )
            .execute(db())
            .await;

            if let Err(e) = saved {
                eprintln!(
                    "Failed to save ambassador application for user {}: {}",
                    application.user_ulid, e
                );
                stalled = true;
                break;
            }

            replay_application_events(
                &application.user_ulid,
                ApplicationFacts {
                    submitted: (!application.draft).then_some(application.submitted.as_str()),
                    orientation_recorded: application.orientation.is_some(),
                    app_status: AmbassadorAppStatus::from_i64(application.app_status.into()),
                    updated: &application.updated,
                },
            )
            .await;

            if application.updated > bookmark
                || (application.updated == bookmark && application.id > bookmark_id)
            {
                bookmark = application.updated.clone();
                bookmark_id = application.id;
            }
        }

        // Caught up: rewind within the final day so that a later edit on that
        // same date is seen next time. Skipped while a row is failing, so a
        // stalled sync keeps retrying from where it stopped.
        if !stalled && got_applications < 500 {
            bookmark_id = 0;
        }

        misc::set("application-sync-bookmark", bookmark)
            .await
            .expect("Saving sync bookmark failed");
        misc::set("application-sync-last-id", bookmark_id)
            .await
            .expect("Saving sync last_id failed");

        if got_applications == 500 {
            sleep(Duration::from_secs(60)).await;
        } else {
            sleep(Duration::from_secs(60 * 60)).await;
        }
    }
}

/// What an application synced from orrery says has happened, as far as the
/// events hydra raises for it go.
struct ApplicationFacts<'a> {
    /// When it was submitted, if it is not a draft.
    submitted: Option<&'a str>,
    orientation_recorded: bool,
    app_status: AmbassadorAppStatus,
    /// The date orrery last changed it: the nearest it records to when the
    /// orientation, promotion or demotion happened.
    updated: &'a str,
}

/// Pass on what a synced application says has happened, as the events a
/// review here would have raised, so that the delayed emails they cancel are
/// cancelled -- or never scheduled -- as they would have been here.
///
/// Raised on every pass that reads the application. Each is idempotent: the
/// emailer notes an event once per user, and cancelling what is already gone
/// does nothing.
async fn replay_application_events(user_ulid: &str, facts: ApplicationFacts<'_>) {
    let Ok(user_id) = user_ulid.as_ulid() else {
        eprintln!("Unreadable user id on synced application: {user_ulid}");
        return;
    };

    // `updated` is a date. Counted from the start of its day.
    let updated = TimeString::try_from(format!("{}T00:00:00Z", facts.updated)).ok();

    let mut events = Vec::new();

    if let Some(submitted) = facts.submitted {
        match TimeString::try_from(submitted.to_string()) {
            Ok(when) => events.push((TriggerEvent::AmbassadorApplicationSubmitted, when)),
            Err(e) => eprintln!("Unreadable submission time {submitted:?} for {user_ulid}: {e}"),
        }
    }

    let later = [
        (
            facts.orientation_recorded,
            TriggerEvent::AmbassadorOrientationRecorded,
        ),
        (
            facts.app_status == AmbassadorAppStatus::Ambassador,
            TriggerEvent::AmbassadorPromoted,
        ),
        (
            facts.app_status == AmbassadorAppStatus::Champion,
            TriggerEvent::AmbassadorDemoted,
        ),
    ];

    for (happened, event) in later {
        if !happened {
            continue;
        }

        match &updated {
            Some(when) => events.push((event, when.clone())),
            None => eprintln!("Unreadable update date {:?} for {user_ulid}", facts.updated),
        }
    }

    for (event, when) in events {
        if let Err(e) = replay_trigger(event, user_id, when).await {
            eprintln!("Failed to replay {event} for user {user_ulid}: {e}");
        }
    }
}

/// Mirror orrery's ambassador connections (`User.ambassador_connections`).
///
/// A snapshot, not a change feed: orrery keeps no dates on the relationship,
/// so the whole set is fetched and replaces ours, which is also how a removed
/// connection goes away. It is a few hundred rows.
async fn ambassador_connections_synchronize() {
    #[derive(serde::Deserialize)]
    struct ConnectionImport {
        user_ulid: String,
        entity_ulid: String,
    }

    loop {
        let client = reqwest::Client::new();
        let fetched = match client
            .get("https://scistarter.org/staff/sync/ambassador_connections")
            .bearer_auth(env!("SYNC_TOKEN"))
            .send()
            .await
            .and_then(|response| response.error_for_status())
        {
            Ok(response) => response.json::<Vec<ConnectionImport>>().await,
            Err(e) => Err(e),
        };

        match fetched {
            Ok(connections) => {
                let pairs: Vec<(String, String)> = connections
                    .into_iter()
                    .map(|c| (c.user_ulid, c.entity_ulid))
                    .collect();
                if let Err(e) = ambassador::replace_connections(&pairs).await {
                    eprintln!("Failed to save ambassador connections: {}", e);
                }
            }
            Err(e) => eprintln!("Ambassador connections sync error: {}", e),
        }

        sleep(Duration::from_secs(60 * 60)).await;
    }
}

/// Mirror orrery's Link Tokens, so that an affiliate holding one goes on
/// reporting through it here.
///
/// A snapshot, like the ambassador connections: there are about a thousand,
/// with no dates to page on, and a token deleted on orrery is deleted here
/// when it is missing from the set. The tokens keep orrery's strings.
async fn link_tokens_synchronize() {
    // Once hydra keeps the copies, there is no orrery to copy Link Tokens from.
    if !common::primary::CopyKeeper::now().orrery_keeps_copies() {
        return;
    }

    loop {
        let client = reqwest::Client::new();
        let fetched = match client
            .get("https://scistarter.org/staff/sync/link_tokens")
            .bearer_auth(env!("SYNC_TOKEN"))
            .send()
            .await
            .and_then(|response| response.error_for_status())
        {
            Ok(response) => response.json::<Vec<link_tokens::OrreryLinkToken>>().await,
            Err(e) => Err(e),
        };

        match fetched {
            Ok(tokens) => {
                if let Err(e) = link_tokens::mirror_orrery(&tokens).await {
                    eprintln!("Failed to save link tokens: {}", e);
                }
            }
            Err(e) => eprintln!("Link tokens sync error: {}", e),
        }

        sleep(Duration::from_secs(60 * 60)).await;
    }
}

/// Mirror orrery's signup tag grants, so that a cohort tag made in orrery's
/// admin credits its cohort here too.
///
/// A snapshot, like the link tokens: there are a handful, with nothing to page
/// on, and a grant deleted on orrery is deleted here when it is missing from
/// the set.
async fn signup_tag_grants_synchronize() {
    // Once hydra keeps the copies, there is no orrery to copy signup tag grants from.
    if !common::primary::CopyKeeper::now().orrery_keeps_copies() {
        return;
    }

    loop {
        let client = reqwest::Client::new();
        let fetched = match client
            .get("https://scistarter.org/staff/sync/signup_tag_grants")
            .bearer_auth(env!("SYNC_TOKEN"))
            .send()
            .await
            .and_then(|response| response.error_for_status())
        {
            Ok(response) => response.json::<Vec<signup_tag_grants::OrreryGrant>>().await,
            Err(e) => Err(e),
        };

        match fetched {
            Ok(grants) => {
                if let Err(e) = signup_tag_grants::mirror_orrery(&grants).await {
                    eprintln!("Failed to save signup tag grants: {}", e);
                }
            }
            Err(e) => eprintln!("Signup tag grants sync error: {}", e),
        }

        sleep(Duration::from_secs(60 * 60)).await;
    }
}

/// Mirror NASA's Solar System Ambassadors rosters, which staff load in
/// orrery.
///
/// A snapshot, like the signup tag grants: a few rosters of about a thousand
/// addresses each, with nothing to page on, and a roster deleted on orrery
/// is deleted here when it is missing from the set.
async fn solar_system_ambassadors_synchronize() {
    // Once hydra keeps the copies, there is no orrery to copy the roster from.
    if !common::primary::CopyKeeper::now().orrery_keeps_copies() {
        return;
    }

    loop {
        let client = reqwest::Client::new();
        let fetched = match client
            .get("https://scistarter.org/staff/sync/solar_system_ambassador_rosters")
            .bearer_auth(env!("SYNC_TOKEN"))
            .send()
            .await
            .and_then(|response| response.error_for_status())
        {
            Ok(response) => {
                response
                    .json::<Vec<solar_system_ambassadors::OrreryRoster>>()
                    .await
            }
            Err(e) => Err(e),
        };

        match fetched {
            Ok(rosters) => {
                if let Err(e) = solar_system_ambassadors::mirror_orrery(&rosters).await {
                    eprintln!("Failed to save the Solar System Ambassadors rosters: {}", e);
                }
            }
            Err(e) => eprintln!("Solar System Ambassadors roster sync error: {}", e),
        }

        sleep(Duration::from_secs(60 * 60)).await;
    }
}

/// Mirror orrery's copy of the webinars on SciStarter's Zoom account, which
/// staff import on orrery's `/ssa-progress`, for the report's DNSL figures.
///
/// Paged by `(imported, id)`, each webinar whole: every import sets
/// `imported` on each webinar it finds, so after one every webinar comes
/// again and replaces the copy of it (`zoom_webinars::mirror_orrery`). Hydra
/// never asks Zoom itself while orrery imports, so the two never share
/// Zoom's rate limits.
async fn zoom_webinars_synchronize() {
    // Once hydra keeps the copies, it imports from Zoom itself.
    if !common::primary::CopyKeeper::now().orrery_keeps_copies() {
        return;
    }

    loop {
        let since: String = misc::get("zoom-webinar-sync-bookmark")
            .await
            .expect("Retrieving sync bookmark failed")
            .unwrap_or_else(|| String::from(zoom_webinars::START));
        let last_id: i64 = misc::get("zoom-webinar-sync-last-id")
            .await
            .expect("Retrieving sync last_id failed")
            .unwrap_or(0);

        let client = reqwest::Client::new();
        let fetched = match client
            .get("https://scistarter.org/staff/sync/zoom_webinars")
            .bearer_auth(env!("SYNC_TOKEN"))
            .query(&[("since", since.as_str()), ("last_id", &last_id.to_string())])
            .send()
            .await
            .and_then(|response| response.error_for_status())
        {
            Ok(response) => response.json::<Vec<zoom_webinars::OrreryWebinar>>().await,
            Err(e) => Err(e),
        };

        let webinars = match fetched {
            Ok(webinars) => webinars,
            Err(e) => {
                eprintln!("Zoom webinar sync error: {}", e);
                sleep(Duration::from_secs(60 * 60)).await;
                continue;
            }
        };

        let Some(last) = webinars.last() else {
            sleep(Duration::from_secs(60 * 60)).await;
            continue;
        };
        let (bookmark, bookmark_id) = (last.imported.clone(), last.id);

        if let Err(e) = zoom_webinars::mirror_orrery(&webinars).await {
            eprintln!("Failed to save the Zoom webinars: {}", e);
            sleep(Duration::from_secs(60 * 60)).await;
            continue;
        }

        misc::set("zoom-webinar-sync-bookmark", bookmark)
            .await
            .expect("Setting sync bookmark failed");
        misc::set("zoom-webinar-sync-last-id", bookmark_id)
            .await
            .expect("Setting sync last_id failed");
    }
}

/// Mirror orrery's Library Network signups into our own table.
///
/// Orrery owns the signup form and remains the system of record, so every
/// synced column overwrites ours. Keyed on orrery's row id, and ordered on
/// `COALESCE(updated, recorded)` so that a staff correction made in orrery's
/// admin — which leaves `recorded` untouched — still comes across.
async fn library_signups_synchronize() {
    #[derive(serde::Deserialize)]
    struct LibrarySignupImport {
        id: i32,
        recorded: String,
        updated: String,
        user_ulid: Option<String>,
        email: String,
        first_name: String,
        last_name: String,
        job_title: String,
        have_account: i16,
        organization_name: String,
        organization_type: String,
        primary_job_type: String,
        organization_street_address: String,
        organization_city: String,
        organization_state: String,
        organization_zip_code: String,
        organization_country: String,
        organization_web_page: String,
        organization_social_handles: String,
        add_to_map: bool,
    }

    loop {
        let last = misc::get("library-signup-sync-bookmark")
            .await
            .expect("Retrieving sync bookmark failed")
            .unwrap_or_else(|| String::from("1900-01-01T00:00:00Z"));
        let last_id = misc::get("library-signup-sync-last-id")
            .await
            .expect("Retrieving sync last_id failed")
            .unwrap_or(0);

        let client = reqwest::Client::new();

        let signups: Vec<LibrarySignupImport> = match client
            .get("https://scistarter.org/staff/sync/library_signups")
            .bearer_auth(env!("SYNC_TOKEN"))
            .query(&[("since", &last), ("last_id", &last_id.to_string())])
            .send()
            .await
        {
            Ok(response) => match response.error_for_status() {
                Ok(resp) => {
                    let response_text = match resp.text().await {
                        Ok(text) => text,
                        Err(e) => {
                            eprintln!("Failed to read library signup response body: {}", e);
                            sleep(Duration::from_secs(60)).await;
                            continue;
                        }
                    };

                    match serde_json::from_str(&response_text) {
                        Ok(signups) => signups,
                        Err(e) => {
                            eprintln!("Library signup JSON parsing error: {}", e);
                            eprintln!("Response body: {}", response_text);
                            sleep(Duration::from_secs(60)).await;
                            continue;
                        }
                    }
                }
                Err(e) => {
                    eprintln!("Library signup HTTP error: {}", e);
                    sleep(Duration::from_secs(60)).await;
                    continue;
                }
            },
            Err(e) => {
                eprintln!("Library signup request error: {}", e);
                sleep(Duration::from_secs(60)).await;
                continue;
            }
        };

        let mut bookmark = last.clone();
        let mut bookmark_id = last_id;

        let got_signups = signups.len();

        for signup in signups {
            let add_to_map = if signup.add_to_map { 1_i64 } else { 0_i64 };

            // Our own key for the row; only used when this signup is new to
            // us, since the upsert matches on orrery's id.
            let signup_id = Ulid::new().to_string();

            if let Err(e) = sqlx::query!(
                r#"INSERT INTO "library_network_signups" (
                     "signup_id", "orrery_id", "recorded", "updated", "user_id", "email",
                     "first_name", "last_name", "job_title", "have_account",
                     "organization_name", "organization_type", "primary_job_type",
                     "organization_street_address", "organization_city",
                     "organization_state", "organization_zip_code", "organization_country",
                     "organization_web_page", "organization_social_handles", "add_to_map"
                   ) VALUES (
                     ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?
                   )
                   ON CONFLICT ("orrery_id") DO UPDATE SET
                     "recorded" = excluded."recorded",
                     "updated" = excluded."updated",
                     "user_id" = excluded."user_id",
                     "email" = excluded."email",
                     "first_name" = excluded."first_name",
                     "last_name" = excluded."last_name",
                     "job_title" = excluded."job_title",
                     "have_account" = excluded."have_account",
                     "organization_name" = excluded."organization_name",
                     "organization_type" = excluded."organization_type",
                     "primary_job_type" = excluded."primary_job_type",
                     "organization_street_address" = excluded."organization_street_address",
                     "organization_city" = excluded."organization_city",
                     "organization_state" = excluded."organization_state",
                     "organization_zip_code" = excluded."organization_zip_code",
                     "organization_country" = excluded."organization_country",
                     "organization_web_page" = excluded."organization_web_page",
                     "organization_social_handles" = excluded."organization_social_handles",
                     "add_to_map" = excluded."add_to_map""#,
                signup_id,
                signup.id,
                signup.recorded,
                signup.updated,
                signup.user_ulid,
                signup.email,
                signup.first_name,
                signup.last_name,
                signup.job_title,
                signup.have_account,
                signup.organization_name,
                signup.organization_type,
                signup.primary_job_type,
                signup.organization_street_address,
                signup.organization_city,
                signup.organization_state,
                signup.organization_zip_code,
                signup.organization_country,
                signup.organization_web_page,
                signup.organization_social_handles,
                add_to_map,
            )
            .execute(db())
            .await
            {
                eprintln!("Failed to save library signup {}: {}", signup.id, e);
                break;
            }

            if signup.updated > bookmark || (signup.updated == bookmark && signup.id > bookmark_id)
            {
                bookmark = signup.updated.clone();
                bookmark_id = signup.id;
            }
        }

        misc::set("library-signup-sync-bookmark", bookmark)
            .await
            .expect("Saving sync bookmark failed");
        misc::set("library-signup-sync-last-id", bookmark_id)
            .await
            .expect("Saving sync last_id failed");

        if got_signups == 500 {
            sleep(Duration::from_secs(60)).await;
        } else {
            sleep(Duration::from_secs(60 * 60)).await;
        }
    }
}

#[tokio::main]
async fn main() {
    common::shared::init("user").await;

    sqlx::migrate!("./migrations")
        .run(db())
        .await
        .expect("Unable to run migrations");

    // One-off Constant Contact operations, so that a single account can be
    // inspected or pushed by hand without standing the whole service up. Gated
    // on the exact first argument, so nothing else the service is started with
    // is affected.
    let mut arguments = std::env::args().skip(1);

    if arguments.next().as_deref() == Some("constant-contact") {
        let what = arguments.next();
        let argument = arguments.next();

        constant_contact::command(what.as_deref(), argument.as_deref()).await;

        return;
    }

    primary_since::note(db())
        .await
        .expect("Unable to note when hydra became the primary server");

    let cleanup_task = supervise("Session and signup cleanup", cleanup);

    let analyze_task = supervise("Weekly ANALYZE", analyze_tables);

    let sessions_sync_task = supervise("Session sync", sessions_synchronize);

    let users_sync_task = supervise("User sync", users_synchronize);

    let userbadges_sync_task = supervise("User badge sync", userbadges_synchronize);

    let _joins_sync_task = supervise("Join sync", joins_synchronize);

    let _bookmarks_sync_task = supervise("Bookmark sync", bookmarks_synchronize);

    let _bookmarks_reconcile_task =
        supervise("Bookmark reconciliation", bookmarks::reconcile_with_orrery);

    let _certificates_sync_task = supervise("Certificate sync", certificates_synchronize);

    let _workflow_states_sync_task = supervise("Workflow state sync", workflow_states_synchronize);

    let _claim_codes_sync_task = supervise("Claim code sync", claim_codes_synchronize);

    let _applications_sync_task = supervise("Application sync", applications_synchronize);

    let _library_signups_sync_task = supervise("Library signup sync", library_signups_synchronize);
    let _deletions_sweep_task =
        supervise("Orrery deletion sweep", deletion::sweep_orrery_deletions);
    let _ambassador_connections_sync_task = supervise(
        "Ambassador connection sync",
        ambassador_connections_synchronize,
    );
    let _link_tokens_sync_task = supervise("Link token sync", link_tokens_synchronize);
    let _signup_tag_grants_sync_task =
        supervise("Signup tag grant sync", signup_tag_grants_synchronize);
    let _solar_system_ambassadors_sync_task = supervise(
        "Solar System Ambassador sync",
        solar_system_ambassadors_synchronize,
    );
    let _zoom_webinars_sync_task = supervise("Zoom webinar sync", zoom_webinars_synchronize);
    let _forms_sync_task = supervise("Form sync", forms::mirror::synchronize);
    let _suggestions_sync_task = supervise("Suggestion sync", suggestions::mirror::synchronize);

    let _constant_contact_task = supervise(
        "Constant Contact sweep",
        constant_contact::sweep_periodically,
    );

    let _constant_contact_reconcile_task = supervise(
        "Constant Contact reconciliation",
        constant_contact::reconcile_periodically,
    );

    // WebAuthn session cleanup task
    let webauthn_cleanup_task = supervise("WebAuthn session cleanup", || async {
        use tokio::time::{Duration, interval};
        let mut interval = interval(Duration::from_secs(3600)); // Every hour
        loop {
            interval.tick().await;
            if let Err(e) = webauthn::cleanup_expired_sessions().await {
                eprintln!("WebAuthn session cleanup error: {}", e);
            }
        }
    });

    let nats = nats();

    let service = nats
        .service_builder()
        .start("user", env!("CARGO_PKG_VERSION"))
        .await
        .expect("Unable to start user service");

    let mut toplevel = JoinSet::new();

    let deleted = service.group("user.deleted");
    toplevel.spawn(handler!(deleted, "since", deletion::deleted_since));

    let info = service.group("user.basic_info");
    toplevel.spawn(handler!(info, "by_username", users::basic_info_by_username));
    toplevel.spawn(handler!(info, "by_user_id", users::basic_info_by_user_id));
    toplevel.spawn(handler!(info, "agent", users::agent_account));

    let user_info = service.group("user.info");
    toplevel.spawn(handler!(user_info, "email_info", users::user_email_info));
    toplevel.spawn(handler!(
        user_info,
        "display_info_batch",
        users::user_display_info_batch
    ));
    toplevel.spawn(handler!(user_info, "review_authors", users::review_authors));
    toplevel.spawn(handler!(
        user_info,
        "refusing_messages",
        users::refusing_messages
    ));

    let stats = service.group("user.stats");
    toplevel.spawn(handler!(stats, "total_count", stats::total_count));
    toplevel.spawn(handler!(stats, "verified_count", stats::verified_count));
    toplevel.spawn(handler!(stats, "count_as_of", stats::count_as_of));
    toplevel.spawn(handler!(stats, "admin_analytics", stats::admin_analytics));
    toplevel.spawn(handler!(stats, "geographic", stats::geographic_analytics));
    toplevel.spawn(handler!(stats, "activity", stats::activity_analytics));

    let search = service.group("user.search");
    toplevel.spawn(handler!(search, "by_handle", users::search_by_handle));
    toplevel.spawn(handler!(search, "by_email", users::user_by_email));
    toplevel.spawn(handler!(search, "recipients", recipient_search::search));

    let session = service.group("user.session");
    toplevel.spawn(recv_handler!(session, "store", sessions::store));
    toplevel.spawn(handler!(session, "save", sessions::save));
    toplevel.spawn(handler!(session, "retrieve", sessions::retrieve));
    toplevel.spawn(handler!(session, "delete", sessions::delete));

    let auth = service.group("user.auth");
    toplevel.spawn(handler!(auth, "signup", auth::signup));
    toplevel.spawn(handler!(auth, "defer_signup", auth::defer_signup));
    toplevel.spawn(handler!(auth, "complete_signup", auth::complete_signup));
    toplevel.spawn(handler!(
        auth,
        "resend_email_verification",
        email_verification::resend
    ));
    toplevel.spawn(handler!(auth, "verify_email", email_verification::verify));
    toplevel.spawn(handler!(auth, "login", auth::login));
    toplevel.spawn(handler!(auth, "snm_login", auth::snm_login));

    let tags = service.group("user.tags");
    toplevel.spawn(handler!(tags, "get", users::get_user_tags));
    toplevel.spawn(recv_handler!(tags, "set", users::set_user_tags));
    toplevel.spawn(recv_handler!(tags, "add", users::add_user_tag));
    toplevel.spawn(recv_handler!(tags, "add_signup", users::add_signup_tag));
    toplevel.spawn(recv_handler!(tags, "remove", users::remove_user_tag));
    toplevel.spawn(handler!(tags, "cohort", users::tag_cohort));

    // Who has joined, bookmarked or reviewed a set of projects.
    let interest = service.group("user.interest");
    toplevel.spawn(handler!(
        interest,
        "by_projects",
        users::interested_by_projects
    ));

    // Anonymous user locations for the staff map.
    let points = service.group("user.points");
    toplevel.spawn(handler!(points, "page", users::points_page));

    let emails = service.group("user.emails");
    toplevel.spawn(handler!(emails, "get", users::get_user_emails));
    toplevel.spawn(handler!(emails, "has", users::has_user_email));
    toplevel.spawn(recv_handler!(emails, "set", users::set_user_emails));
    toplevel.spawn(recv_handler!(emails, "add", users::add_user_email));
    toplevel.spawn(recv_handler!(emails, "remove", users::remove_user_email));
    toplevel.spawn(handler!(emails, "account", users::account_emails));
    toplevel.spawn(handler!(
        emails,
        "request_add",
        email_verification::request_add
    ));
    toplevel.spawn(handler!(emails, "add_own", users::add_own_email));
    toplevel.spawn(handler!(emails, "drop", users::drop_email));
    toplevel.spawn(recv_handler!(
        emails,
        "bounced",
        email_verification::bounced
    ));

    let badges = service.group("user.badges");
    toplevel.spawn(handler!(badges, "all", users::get_user_badges));
    toplevel.spawn(handler!(badges, "get", users::get_user_badge));
    toplevel.spawn(recv_handler!(badges, "grant", users::grant_user_badge));
    toplevel.spawn(recv_handler!(badges, "revoke", users::revoke_user_badge));
    toplevel.spawn(handler!(badges, "has", users::has_user_badge));
    toplevel.spawn(handler!(badges, "holders", users::get_badge_holders));

    let cache = service.group("user.cache");
    toplevel.spawn(handler!(cache, "user_tags", users::user_tags));
    toplevel.spawn(handler!(cache, "user_emails", users::user_emails));

    // Admin endpoints
    let admin = service.group("user.admin");
    toplevel.spawn(handler!(admin, "user_list", users::user_details_list));
    toplevel.spawn(handler!(admin, "user_search", users::user_details_search));
    toplevel.spawn(handler!(admin, "user_export", users::user_details_export));
    toplevel.spawn(handler!(admin, "user_get", users::user_details_get));
    toplevel.spawn(handler!(
        admin,
        "user_batch_get",
        users::user_details_batch_get
    ));
    toplevel.spawn(handler!(admin, "user_create", users::user_details_create));
    toplevel.spawn(handler!(admin, "user_update", users::user_details_update));
    toplevel.spawn(handler!(admin, "user_delete", users::user_details_delete));
    toplevel.spawn(handler!(
        admin,
        "password_reset",
        users::admin_password_reset
    ));
    toplevel.spawn(handler!(admin, "email_add", users::admin_email_add));
    toplevel.spawn(handler!(admin, "masquerade", users::masquerade));
    toplevel.spawn(handler!(admin, "email_update", users::admin_email_update));
    toplevel.spawn(handler!(admin, "email_delete", users::admin_email_delete));
    toplevel.spawn(handler!(
        admin,
        "email_toggle_verified",
        users::admin_email_toggle_verified
    ));

    // Page manager endpoints
    let page_manager = service.group("user.page_manager");
    toplevel.spawn(handler!(page_manager, "sync", users::page_manager_sync));
    toplevel.spawn(handler!(page_manager, "update", users::page_manager_update));

    // Community endpoints
    let communities = service.group("user.communities");
    toplevel.spawn(handler!(communities, "list", communities::list));
    toplevel.spawn(handler!(communities, "get", communities::get));
    toplevel.spawn(handler!(communities, "create", communities::create));
    toplevel.spawn(handler!(communities, "update", communities::update));
    toplevel.spawn(handler!(communities, "delete", communities::delete));
    toplevel.spawn(handler!(communities, "join", communities::join));
    toplevel.spawn(handler!(communities, "leave", communities::leave));
    toplevel.spawn(handler!(
        communities,
        "check",
        communities::check_membership
    ));
    toplevel.spawn(handler!(communities, "members", communities::members));
    toplevel.spawn(handler!(
        communities,
        "user_list",
        communities::user_communities
    ));

    // Bookmark endpoints
    let bookmarks = service.group("user.bookmarks");
    toplevel.spawn(handler!(bookmarks, "create", bookmarks::create_bookmark));
    toplevel.spawn(handler!(bookmarks, "check", bookmarks::check_bookmark));
    toplevel.spawn(handler!(bookmarks, "delete", bookmarks::delete_bookmark));
    toplevel.spawn(handler!(bookmarks, "list_by_user", bookmarks::list_by_user));
    toplevel.spawn(handler!(
        bookmarks,
        "count_by_projects",
        bookmarks::count_by_projects
    ));

    // Project join endpoints
    let joins = service.group("user.joins");
    toplevel.spawn(handler!(joins, "create", project_joins::create_join));
    toplevel.spawn(handler!(joins, "check", project_joins::check_join));
    toplevel.spawn(handler!(
        joins,
        "list_by_user",
        project_joins::list_user_joins
    ));
    toplevel.spawn(handler!(
        joins,
        "list_by_user_id",
        project_joins::list_by_user_id
    ));
    toplevel.spawn(handler!(
        joins,
        "count_by_users",
        project_joins::count_by_users
    ));
    toplevel.spawn(handler!(
        joins,
        "count_by_projects",
        project_joins::count_by_projects
    ));
    toplevel.spawn(handler!(joins, "count_all", project_joins::count_all));

    // The parts of each project's stats held here, for the log service's
    // daily snapshot, and one project's as they stand.
    toplevel.spawn(handler!(stats, "joins", project_stats::joins));
    toplevel.spawn(handler!(stats, "saves", project_stats::saves));
    toplevel.spawn(handler!(stats, "people", project_stats::people));
    toplevel.spawn(handler!(stats, "project", project_stats::project));
    toplevel.spawn(handler!(stats, "declines", project_declines::declines));
    toplevel.spawn(handler!(
        stats,
        "written_reasons",
        project_declines::written_reasons
    ));
    // Edits members suggest to pages, for staff.
    let suggestions_group = service.group("user.suggestions");
    toplevel.spawn(handler!(suggestions_group, "create", suggestions::create));
    toplevel.spawn(handler!(suggestions_group, "list", suggestions::list));
    toplevel.spawn(handler!(suggestions_group, "update", suggestions::update));

    let declines = service.group("user.declines");
    toplevel.spawn(handler!(declines, "create", project_declines::create));
    toplevel.spawn(handler!(declines, "by_user", project_declines::by_user));
    toplevel.spawn(handler!(
        stats,
        "primary_since",
        project_stats::primary_since
    ));

    // Each project's roster, for its Participant Manager, and the members
    // interested in it, for its page.
    let roster_group = service.group("user.roster");
    toplevel.spawn(handler!(roster_group, "list", roster::list));
    toplevel.spawn(handler!(roster_group, "star", roster::star));
    toplevel.spawn(handler!(roster_group, "matching", roster::matching));
    toplevel.spawn(handler!(roster_group, "among", roster::among));
    toplevel.spawn(handler!(roster_group, "interested", roster::interested));

    let forms_group = service.group("user.forms");
    toplevel.spawn(handler!(forms_group, "get", forms::get));
    toplevel.spawn(handler!(forms_group, "list", forms::list));
    toplevel.spawn(handler!(forms_group, "for_project", forms::for_project));
    toplevel.spawn(handler!(forms_group, "owned_by", forms::owned_by));
    toplevel.spawn(handler!(forms_group, "save", forms::save));
    toplevel.spawn(handler!(forms_group, "delete", forms::delete));
    toplevel.spawn(handler!(forms_group, "submit", forms::submissions::submit));
    toplevel.spawn(handler!(
        forms_group,
        "remembered",
        forms::submissions::remembered
    ));
    toplevel.spawn(handler!(
        forms_group,
        "submissions",
        forms::submissions::list
    ));
    toplevel.spawn(handler!(
        forms_group,
        "evaluate",
        forms::submissions::evaluate
    ));
    toplevel.spawn(handler!(
        forms_group,
        "delete_submission",
        forms::submissions::delete
    ));
    toplevel.spawn(handler!(forms_group, "map", forms::submissions::map));

    let permissions = service.group("user.permissions");
    toplevel.spawn(handler!(
        permissions,
        "check",
        permissions::check_permission
    ));
    toplevel.spawn(handler!(
        permissions,
        "grant",
        permissions::grant_permission
    ));
    toplevel.spawn(handler!(
        permissions,
        "revoke",
        permissions::revoke_permission
    ));
    toplevel.spawn(handler!(permissions, "list", permissions::list_permissions));
    toplevel.spawn(handler!(
        permissions,
        "list_by_resource",
        permissions::list_permissions_by_resource
    ));

    // User matching for API participation recording
    let user_match = service.group("user");
    toplevel.spawn(handler!(user_match, "match", user_matching::match_user));

    // API key management
    let api_key = service.group("user.api_key");
    toplevel.spawn(handler!(api_key, "get", user_matching::get_api_key));
    toplevel.spawn(handler!(
        api_key,
        "validate",
        user_matching::validate_api_key
    ));

    // Opaque ID retrieval
    let opaque_id = service.group("user.opaque_id");
    toplevel.spawn(handler!(opaque_id, "get", user_matching::get_opaque_id));

    // Profile ID lookup and API user creation (v1 API compat)
    let profile = service.group("user.profile");
    toplevel.spawn(handler!(
        profile,
        "lookup",
        user_matching::lookup_profile_id
    ));
    toplevel.spawn(handler!(
        profile,
        "api_create",
        user_matching::api_create_user
    ));
    toplevel.spawn(handler!(
        profile,
        "ai_opted_out",
        user_matching::ai_opted_out
    ));
    toplevel.spawn(handler!(
        profile,
        "ai_opt_out_status",
        user_matching::ai_opt_out_status
    ));
    toplevel.spawn(handler!(profile, "get", profile::get));
    toplevel.spawn(handler!(profile, "save", profile::save));
    toplevel.spawn(handler!(profile, "stop_emails", profile::stop_emails));
    toplevel.spawn(handler!(profile, "public_get", profile::public_get));

    // Girl Scouts Take Action write-ups
    let girlscouts_group = service.group("user.girlscouts");
    toplevel.spawn(handler!(
        girlscouts_group,
        "take_action_submit",
        girlscouts::take_action_submit
    ));
    toplevel.spawn(handler!(
        girlscouts_group,
        "take_action_list",
        girlscouts::take_action_list
    ));
    toplevel.spawn(handler!(
        girlscouts_group,
        "take_action_delete",
        girlscouts::take_action_delete
    ));

    // Ambassador application
    // The Moore Foundation grant ledger.
    let moore_group = service.group("user.moore");
    toplevel.spawn(handler!(moore_group, "buckets", moore::buckets));

    // The monthly sign-up referral report.
    let referrals_group = service.group("user.referrals");
    toplevel.spawn(handler!(referrals_group, "monthly", referrals::monthly));

    // How far NASA's Solar System Ambassadors have got, and their rosters.
    let ssa_group = service.group("user.ssa");
    toplevel.spawn(handler!(
        ssa_group,
        "history",
        solar_system_ambassadors::history
    ));
    toplevel.spawn(handler!(
        ssa_group,
        "load_roster",
        solar_system_ambassadors::load_roster
    ));
    toplevel.spawn(handler!(ssa_group, "webinars", zoom_webinars::page));
    toplevel.spawn(handler!(
        ssa_group,
        "zoom_import",
        zoom_webinars::zoom_import
    ));

    // The monthly Foundations completions report.
    let foundations_group = service.group("user.foundations");
    toplevel.spawn(handler!(foundations_group, "monthly", foundations::monthly));

    // Acts of Science Connected hosting applications.
    let acts_connected_group = service.group("user.acts_connected");
    toplevel.spawn(handler!(
        acts_connected_group,
        "record",
        acts_connected::record
    ));
    toplevel.spawn(handler!(acts_connected_group, "list", acts_connected::list));

    let library_group = service.group("user.library");
    toplevel.spawn(handler!(
        library_group,
        "directory_record",
        library::directory_record
    ));
    toplevel.spawn(handler!(
        library_group,
        "directory_list",
        library::directory_list
    ));
    toplevel.spawn(handler!(library_group, "list", library::list));
    toplevel.spawn(handler!(library_group, "map", library::map));
    toplevel.spawn(handler!(library_group, "get", library::get));
    toplevel.spawn(handler!(library_group, "save", library::save));
    toplevel.spawn(handler!(library_group, "create", library::create));

    let people_finder_group = service.group("user.people_finder");
    toplevel.spawn(handler!(people_finder_group, "count", people_finder::count));
    toplevel.spawn(handler!(
        people_finder_group,
        "recipients",
        people_finder::recipients
    ));

    let ambassador_group = service.group("user.ambassador");
    toplevel.spawn(handler!(ambassador_group, "get", ambassador::get));
    toplevel.spawn(handler!(ambassador_group, "update", ambassador::update));
    toplevel.spawn(handler!(
        ambassador_group,
        "save_draft",
        ambassador::save_draft
    ));
    toplevel.spawn(handler!(ambassador_group, "submit", ambassador::submit));
    toplevel.spawn(handler!(ambassador_group, "list", ambassador::list));
    toplevel.spawn(handler!(ambassador_group, "export", ambassador::export));
    toplevel.spawn(handler!(ambassador_group, "review", ambassador::review));
    toplevel.spawn(handler!(
        ambassador_group,
        "directory",
        ambassador::directory
    ));
    toplevel.spawn(handler!(
        ambassador_group,
        "directory_listing",
        ambassador::directory_listing
    ));
    toplevel.spawn(handler!(ambassador_group, "profile", ambassador::profile));
    toplevel.spawn(handler!(
        ambassador_group,
        "message_send",
        ambassador::message_send
    ));
    toplevel.spawn(handler!(
        ambassador_group,
        "message_list",
        ambassador::message_list
    ));
    toplevel.spawn(handler!(
        ambassador_group,
        "message_review",
        ambassador::message_review
    ));
    toplevel.spawn(handler!(
        ambassador_group,
        "passed_locations",
        ambassador::passed_locations
    ));
    toplevel.spawn(handler!(ambassador_group, "stages", ambassador::stages));
    toplevel.spawn(handler!(
        ambassador_group,
        "standings",
        ambassador::standings
    ));

    // Legacy user-id lookup (User-level legacy ids only — distinct from
    // user.profile.lookup which handles Profile-level legacy ids).
    let legacy_id_group = service.group("user.legacy_id");
    toplevel.spawn(handler!(legacy_id_group, "lookup", legacy_id::lookup));

    // User-saved point-of-interest places
    let places_group = service.group("user.places");
    toplevel.spawn(handler!(places_group, "list_by_user", places::list_by_user));
    toplevel.spawn(handler!(places_group, "add", places::add));
    toplevel.spawn(handler!(places_group, "delete", places::delete));

    // User-issued API link tokens
    let link_tokens_group = service.group("user.link_tokens");
    toplevel.spawn(handler!(
        link_tokens_group,
        "ensure_by_user",
        link_tokens::ensure_by_user
    ));
    toplevel.spawn(handler!(link_tokens_group, "add", link_tokens::add));
    toplevel.spawn(handler!(link_tokens_group, "delete", link_tokens::delete));

    // Signup tags that credit their cohort with a training, for the admin
    let signup_tag_grants_group = service.group("user.signup_tag_grants");
    toplevel.spawn(handler!(
        signup_tag_grants_group,
        "list",
        signup_tag_grants::list
    ));
    toplevel.spawn(handler!(
        signup_tag_grants_group,
        "add",
        signup_tag_grants::add
    ));
    toplevel.spawn(handler!(
        signup_tag_grants_group,
        "delete",
        signup_tag_grants::delete
    ));

    // Workflow progress tracking
    let workflow_group = service.group("user.workflow");
    toplevel.spawn(handler!(
        workflow_group,
        "progress",
        workflow::record_progress
    ));
    toplevel.spawn(handler!(workflow_group, "status", workflow::get_status));
    toplevel.spawn(handler!(
        workflow_group,
        "tutorial_count",
        workflow::tutorial_count
    ));
    toplevel.spawn(handler!(workflow_group, "funnel", workflow::funnel));
    toplevel.spawn(handler!(
        workflow_group,
        "training_states",
        workflow::training_states
    ));

    let health = service.group("user.health");
    toplevel.spawn(handler!(health, "check", health::health_check));

    // Ad-hoc read-only SQL over this service's database, for the staff
    // query tool in the frontend's MCP endpoint.
    toplevel.spawn(common::query::serve(service.group("user.query")));

    // Sync endpoints
    let sync = service.group("sync.sequence");
    toplevel.spawn(handler!(sync, "next_project_id", sync::next_project_id));

    // WebAuthn endpoints
    let webauthn = service.group("user.webauthn");
    toplevel.spawn(handler!(
        webauthn,
        "registration_start",
        webauthn::registration_start
    ));
    toplevel.spawn(handler!(
        webauthn,
        "registration_complete",
        webauthn::registration_complete
    ));
    toplevel.spawn(handler!(
        webauthn,
        "authentication_start",
        webauthn::authentication_start
    ));
    toplevel.spawn(handler!(
        webauthn,
        "authentication_complete",
        webauthn::authentication_complete
    ));
    toplevel.spawn(handler!(
        webauthn,
        "credentials_list",
        webauthn::credentials_list
    ));
    toplevel.spawn(handler!(
        webauthn,
        "credential_delete",
        webauthn::credential_delete
    ));

    // Address sets endpoints
    let address_sets = service.group("user.address_sets");
    toplevel.spawn(handler!(address_sets, "list", address_sets::list));
    toplevel.spawn(handler!(address_sets, "get", address_sets::get));
    toplevel.spawn(handler!(address_sets, "create", address_sets::create));
    toplevel.spawn(handler!(address_sets, "update", address_sets::update));
    toplevel.spawn(handler!(address_sets, "delete", address_sets::delete));
    toplevel.spawn(handler!(
        address_sets,
        "add_member",
        address_sets::add_member
    ));
    toplevel.spawn(handler!(
        address_sets,
        "remove_member",
        address_sets::remove_member
    ));

    // User sets endpoints
    let user_sets = service.group("user.user_sets");
    toplevel.spawn(handler!(user_sets, "list", user_sets::list));
    toplevel.spawn(handler!(user_sets, "get", user_sets::get));
    toplevel.spawn(handler!(user_sets, "create", user_sets::create));
    toplevel.spawn(handler!(user_sets, "update", user_sets::update));
    toplevel.spawn(handler!(user_sets, "delete", user_sets::delete));
    toplevel.spawn(handler!(user_sets, "get_detail", user_sets::get_detail));
    toplevel.spawn(handler!(
        user_sets,
        "add_criterion",
        user_sets::add_criterion
    ));
    toplevel.spawn(handler!(
        user_sets,
        "remove_criterion",
        user_sets::remove_criterion
    ));
    toplevel.spawn(handler!(
        user_sets,
        "release_results",
        user_sets::release_results
    ));

    let geocode = service.group("user.geocode");
    toplevel.spawn(handler!(geocode, "search", geocode::geocode));
    toplevel.spawn(handler!(geocode, "resolve", geocode::resolve));
    toplevel.spawn(handler!(geocode, "forward", geocode::forward));
    toplevel.spawn(handler!(geocode, "reverse", geocode::reverse));

    // Certificate endpoints
    let certs = service.group("user.certificates");
    toplevel.spawn(handler!(certs, "create", certificates::create));
    toplevel.spawn(handler!(certs, "check", certificates::check));
    toplevel.spawn(handler!(certs, "list", certificates::list));
    toplevel.spawn(handler!(certs, "get", certificates::get));
    toplevel.spawn(handler!(
        certs,
        "program_status",
        certificates::program_status
    ));

    // iNaturalist endpoints
    let inat = service.group("user.inat");
    toplevel.spawn(handler!(inat, "list_users", inat::list_users));
    toplevel.spawn(handler!(inat, "username_set", inat::username_set));
    toplevel.spawn(recv_handler!(
        inat,
        "update_last_sync",
        inat::update_last_sync
    ));

    // Zooniverse endpoints
    let zooniverse = service.group("user.zooniverse");
    toplevel.spawn(handler!(zooniverse, "list_links", zooniverse::list_links));
    toplevel.spawn(handler!(zooniverse, "to_identify", zooniverse::to_identify));
    toplevel.spawn(handler!(
        zooniverse,
        "record_identity",
        zooniverse::record_identity
    ));

    // Set up graceful shutdown
    use tokio::signal::unix::{SignalKind, signal};

    let mut sigint = signal(SignalKind::interrupt()).expect("Failed to create SIGINT handler");
    let mut sigterm = signal(SignalKind::terminate()).expect("Failed to create SIGTERM handler");

    tokio::select! {
        _ = toplevel.join_all() => {
            println!("All service handlers completed");
        }
        _ = sigint.recv() => {
            println!("Received SIGINT, shutting down user service gracefully...");
        }
        _ = sigterm.recv() => {
            println!("Received SIGTERM, shutting down user service gracefully...");
        }
    }

    println!("User service shutting down...");
    cleanup_task.abort();
    analyze_task.abort();

    sessions_sync_task.abort();
    users_sync_task.abort();
    userbadges_sync_task.abort();
    webauthn_cleanup_task.abort();

    println!("User service shutdown complete");
}
