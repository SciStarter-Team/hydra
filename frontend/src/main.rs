pub mod account_deletion;
pub mod acts_connected;
pub mod add;
pub mod admin;
pub mod admin_area;
pub mod agent;
pub mod ambassador;
pub mod api;
pub mod articulate;
pub mod audience;
pub mod auth;
pub mod badge;
mod brand;
#[cfg(feature = "page-builder")]
pub mod builder;
pub mod catalogue;
pub mod certificates;
pub mod channel;
pub mod choice;
pub mod communities;
pub mod component;
pub mod concierge;
pub mod contact;
pub mod coverage;
pub mod csm;
pub mod dashboard;
pub mod design;
pub mod dev;
pub mod edit_access;
pub mod editor;
pub mod emailer;
pub mod embed;
pub mod entity;
pub mod entity_list;
pub mod event;
pub mod evolveme;
pub mod exchange;
pub mod external_link;
pub mod form;
pub mod geocode;
pub mod girlscouts;
pub mod gourl;
pub mod health;
pub mod home;
pub mod hosted_form;
pub mod htmx;
pub mod i18n;
pub mod indexing;
pub mod invitation;
pub mod keepalive;
pub mod lazy_cache;
pub mod library_signup;
pub mod llm;
pub mod llms;
pub mod local_time;
pub mod loopback;
pub mod lru_cache;
pub mod markdown;
pub mod mcp;
pub mod mcp_token;
pub mod message_box;
pub mod middleware;
pub mod mirror;
pub mod misc;
pub mod news;
pub mod number;
pub mod oauth2;
pub mod organization;
pub mod orrery_address;
pub mod page_change;
pub mod page_manager;
#[cfg(feature = "page-builder")]
pub mod pagebuilder;
pub mod pagecontent;
pub mod pages;
pub mod participant_file;
pub mod peering;
pub mod people_finder;
pub mod place;
pub mod profile;
pub mod profile_card;
pub mod project;
pub mod region;
pub mod remote_image;
pub mod request_kind;
pub mod rewrite;
pub mod rich_text;
pub mod schedule;
pub mod schema;
pub mod search;
pub mod session;
pub mod share;
pub mod sitemap;
pub mod slug;
pub mod social_accounts;
pub mod social_feed;
pub mod ssa_progress;
pub mod ssrf;
pub mod staff;
pub mod staff_pick;
pub mod submission;
pub mod tag;
#[cfg(test)]
mod test_db;
pub mod thumbnail;
pub mod training;
pub mod ui;
pub mod upload;
pub mod verify_email;
pub mod video;
pub mod web_address;
pub mod webinar;
pub mod widget;
pub mod wiki;
pub mod wordpress;
pub mod zipcode;

use anyhow::Error;
use async_nats::service::ServiceExt;
use common::shared::db;
use component::Component;
use entity::Entity;
use event::{all::EventAll, field::EventField};
use futures::StreamExt;
use middleware::authorization::Authenticated;
use pages::index::index_page_pseudo_handler;
use peering::LoadStorePeered;
use poem::{
    Endpoint, EndpointExt, IntoResponse, Route, Server,
    endpoint::{EmbeddedFileEndpoint, EmbeddedFilesEndpoint},
    get, handler,
    listener::TcpListener,
    middleware::{ForceHttps, NormalizePath, SetHeader, TrailingSlash},
    post, put,
    web::{Form, Path, Redirect},
};
use project::{all::ProjectAll, field::ProjectField};
use rust_embed::Embed;
use tracing::Level;

use middleware::session_cookie::server_session;

// Serving the files from static instead of dist doesn't work well
// when many of those files are inputs for compilers and are not ready
// for direct use
// #[cfg(debug_assertions)]
// #[derive(Embed)]
// #[folder = "static/"]
// struct Static;
// #[cfg(not(debug_assertions))]
#[derive(Embed)]
#[folder = "dist/"]
pub(crate) struct Static;

type StaticFiles = EmbeddedFilesEndpoint<Static>;
type StaticFile = EmbeddedFileEndpoint<Static>;

// This will be the implementation after https://github.com/poem-web/poem/issues/1098 is fixed
// #[handler]
// #[tracing::instrument]
// async fn entity_page(Path(slug): Path<String>) -> poem::Result<poem::Response> {
//     Entity::response_for_slug(dbg!(slug)).await
// }

// Temporary implementation until https://github.com/poem-web/poem/issues/1098 is fixed
#[handler]
#[tracing::instrument]
async fn entity_page(
    poem::web::RealIp(client_ip): poem::web::RealIp,
    Authenticated(user_info): Authenticated,
    session: &poem::session::Session,
    req: &poem::Request,
    Path(slug): Path<String>,
) -> poem::Result<poem::Response> {
    if let Some(answer) = loopback::answer_probe(req) {
        return Ok(answer);
    }

    // An editors' page as Markdown is at its address with `.md` on the end,
    // as a project's or an event's is.
    let slug = match slug.strip_suffix(component::detail_page::markdown::SUFFIX) {
        Some(page) if editor::page::EditorPage::at(page).await?.is_some() => page.to_string(),
        _ => slug,
    };

    if &slug == "" {
        Ok(index_page_pseudo_handler(session, client_ip, user_info).await?)
    } else {
        let response = Entity::response_for_slug(&slug, "/", user_info, session, req).await?;
        if response.status() != poem::http::StatusCode::NOT_FOUND {
            return Ok(response);
        }
        // An address orrery gave one of the pages it built anew.
        match orrery_address::hydra_path(&format!("/{slug}")).await {
            Some(path) => Ok(entity::moved(&path, req)),
            None => Ok(response),
        }
    }
}

/// Serve a project at its canonical `/projects/<slug>` path. Entities
/// of other kinds (or projects reached under the wrong prefix) are
/// permanently redirected to their canonical path by
/// `response_for_slug`.
#[handler]
#[tracing::instrument]
async fn project_page(
    Authenticated(user_info): Authenticated,
    session: &poem::session::Session,
    req: &poem::Request,
    Path(slug): Path<String>,
) -> poem::Result<poem::Response> {
    // The page as Markdown is at its address with `.md` on the end; the
    // page answers in the form the request asks for.
    let slug = component::detail_page::markdown::page_slug(slug);
    Entity::response_for_slug(slug, "/projects/", user_info, session, req).await
}

/// Serve an event at its canonical `/events/<slug>` path.
#[handler]
#[tracing::instrument]
async fn event_page(
    Authenticated(user_info): Authenticated,
    session: &poem::session::Session,
    req: &poem::Request,
    Path(slug): Path<String>,
) -> poem::Result<poem::Response> {
    // The page as Markdown is at its address with `.md` on the end; the
    // page answers in the form the request asks for.
    let slug = component::detail_page::markdown::page_slug(slug);
    Entity::response_for_slug(slug, "/events/", user_info, session, req).await
}

#[derive(Debug, serde::Deserialize)]
struct EntityPasswordForm {
    password: String,
}

#[handler]
#[tracing::instrument]
async fn entity_password_verify(
    Authenticated(user_info): Authenticated,
    session: &poem::session::Session,
    Path(slug): Path<String>,
    Form(form): Form<EntityPasswordForm>,
) -> poem::Result<poem::Response> {
    // Load the entity
    let entity = match Entity::load(slug.clone()).await {
        Ok(e) => e,
        Err(_) => return Err(poem::Error::from_status(poem::http::StatusCode::NOT_FOUND)),
    };

    // Check if the password matches, using a constant-time comparison so the
    // response time does not leak how much of the password was correct.
    if let Some(correct_password) = entity.password() {
        use subtle::ConstantTimeEq;
        let matches: bool = form
            .password
            .as_bytes()
            .ct_eq(correct_password.as_bytes())
            .into();
        if matches {
            // Password correct - grant access in session and redirect to entity
            entity::grant_password_authorization(session, &slug);
            return Ok(Redirect::see_other(entity.canonical_path()).into_response());
        }
    }

    // Password incorrect - show error
    entity.password_prompt_response(user_info, true).await
}

#[derive(sailfish::TemplateOnce)]
#[template(path = "dev/demo_forum.stpl.html")]
struct DemoForum {
    head: <component::Head as Component>::Prepared,
    layout: <component::StandardLayout<DemoForumContent> as Component>::Prepared,
}

#[derive(sailfish::TemplateOnce)]
#[template(path = "dev/demo_forum_content.stpl.html")]
struct DemoForumContent {
    forum: <component::Forum as Component>::Prepared,
}

#[handler]
#[tracing::instrument]
async fn demo_forum(
    Authenticated(user_info): Authenticated,
) -> Result<poem::Response, anyhow::Error> {
    let layout = component::StandardLayout::new(
        "/demo-forum",
        DemoForumContent {
            forum: component::Forum::new("general")
                .prepare(user_info.clone())
                .await?,
        },
    )
    .prepare(user_info.clone())
    .await?;

    let prepared = DemoForum {
        head: component::Head::default().prepare(None).await?,
        layout,
    };
    prepared.into_response(None).await
}

fn user_facing() -> impl Endpoint {
    Route::new()
        .at("/", get(pages::index::index_page))
        .at("/index.html", get(pages::index::index_page))
        .at(
            "/signup",
            post(auth::signup_action)
                .with(auth::credential_rate_limit())
                .with(middleware::session_cookie::EnablePartitionedCookies),
        )
        .at(
            auth::LOGIN_PATH,
            get(auth::login_signup_page).post(
                auth::login_action
                    .with(auth::credential_rate_limit())
                    .with(middleware::session_cookie::EnablePartitionedCookies),
            ),
        )
        .at(
            "/logout",
            get(auth::logout_action).with(middleware::session_cookie::EnablePartitionedCookies),
        )
        .at("/check-email", get(auth::check_email_page))
        .at(
            "/complete-signup",
            get(auth::complete_signup_action)
                .with(middleware::session_cookie::EnablePartitionedCookies),
        )
        .at("/verify", get(verify_email::verify_email_action))
        .at("/verified", get(verify_email::email_verified_page))
        .at(
            "/resend-verification",
            post(verify_email::resend_verification_action),
        )
        .at(
            "/invitations/:invitation_id",
            get(invitation::accept_invitation),
        )
        .at("/add", get(add::add_chooser_page))
        .at("/add/exchange/clear", post(add::add_exchange_clear))
        .at(
            event::form::ADD_PATH,
            get(event::form::add_page).post(event::form::add_submit),
        )
        .at(event::form::ADD_CHECK_PATH, post(event::form::add_check))
        .at("/add/event/draft", post(event::form::add_draft))
        .at(
            "/events/:slug/edit",
            get(event::form::edit_page).post(event::form::edit_submit),
        )
        .at(event::form::EDIT_CHECK_PATH, post(event::form::edit_check))
        .at("/events/:slug/messages", get(message_box::event_inbox))
        .at("/events/:slug/messages/sent", get(message_box::event_sent))
        .at(
            "/events/:slug/messages/:topic_id",
            get(message_box::event_conversation).post(message_box::event_reply),
        )
        .at(rewrite::PATH, post(rewrite::rewrite))
        .at("/add/tag-search", get(add::add_tag_search))
        .at("/add/upload-image", post(add::add_upload_image))
        .at(add::regions::SEARCH_PATH, get(add::regions::search))
        .at(add::regions::CENTRE_PATH, get(add::regions::centre))
        .at("/add/place-search", get(place::search))
        .at("/add/places-near", get(place::near))
        .at("/add/zip-lookup", get(place::zip_lookup))
        .nest("/staff", staff::routes())
        .at(common::ssa_progress::page::URL, get(ssa_progress::index))
        .at(common::ssa_progress::page::CSV_URL, get(ssa_progress::csv))
        .at(
            common::ssa_progress::upload::URL,
            get(ssa_progress::roster_form).post(ssa_progress::roster_load),
        )
        .at(
            common::ssa_progress::upload::PREVIEW_URL,
            post(ssa_progress::roster_preview)
                .with(poem::middleware::SizeLimit::new(ssa_progress::UPLOAD_LIMIT)),
        )
        .at(
            common::ssa_progress::page::ZOOM_IMPORT_URL,
            post(ssa_progress::zoom_import),
        )
        .at(
            project::form::ADD_PATH,
            get(project::form::add_page).post(project::form::add_submit),
        )
        .at(
            project::form::ADD_CHECK_PATH,
            post(project::form::add_check),
        )
        .at(
            project::form::countries::SEARCH_PATH,
            get(project::form::countries::country_search),
        )
        .at("/add/project/draft", post(project::form::add_draft))
        .at(add::related::SEARCH_PATH, get(add::related::related_search))
        .at(add::same_name::PATH, get(add::same_name::same_name))
        .at("/demo-forum", get(demo_forum))
        .at("/go/*friendly_url", get(gourl::handle_go_url))
        .at("/-link/:link_id", get(external_link::handle_external_link))
        .at("/-clickthrough", post(external_link::record_clickthrough))
        .at(
            "/-pageview",
            post(middleware::analytics::record_activated_view),
        )
        .nest("/badges", badge::routes())
        .nest("/evolveme", evolveme::routes())
        .nest("/exchange", exchange::routes())
        .nest("/-search", search::routes())
        .nest("/-form", hosted_form::routes())
        .nest("/-concierge", concierge::routes())
        .at(
            search::projects::PATH,
            get(search::projects::project_finder),
        )
        .at(search::events::PATH, get(search::events::event_finder))
        .at("/p/finder", get(search::legacy_api::handle))
        .at(brand::PATH, get(brand::page))
        .at("/data", get(pages::data::data_page))
        .at("/schema", get(schema::schema_page))
        .at("/schema/:entity_type", get(schema::old_schema_address))
        .at("/-news/:id/content", get(news::news_content))
        .nest("/list", entity_list::page::routes())
        .nest("/communities", communities::routes())
        .nest("/dashboard/communities", communities::dashboard_routes())
        .nest("/dashboard", dashboard::routes())
        .at("/profile", get(profile::legacy_profile_redirect))
        .at("/profile/:user_id", get(profile::public_profile_page))
        .nest("/citizensciencemonth", csm::routes())
        .at("/-csm/acts-to-date", get(csm::acts_to_date_api))
        .at("/-csm/picks", get(csm::csm_picks))
        .at("/-csm/events", get(csm::csm_events))
        .at("/-csm/wall-of-fame", get(csm::csm_wall_of_fame))
        .at(
            "/-csm/autocomplete/projects",
            get(csm::csm_autocomplete_projects),
        )
        .at(
            "/-csm/autocomplete/countries",
            get(csm::csm_autocomplete_countries),
        )
        .at("/-zipcode/:code", get(zipcode::zipcode_lookup))
        .at(
            "/-entity-password/*slug",
            post(entity_password_verify).with(auth::credential_rate_limit()),
        )
        .at(
            "/-detail/:id/like",
            post(component::detail_page::project::like),
        )
        .at(
            "/-detail/:id/unlike",
            post(component::detail_page::project::unlike),
        )
        .at(
            "/-detail/:id/suggestion",
            post(component::detail_page::project::suggest),
        )
        .at(
            "/-detail/:id/save",
            post(component::detail_page::save_project)
                .delete(component::detail_page::unsave_project),
        )
        .at(
            "/-detail/:id/message",
            post(component::detail_page::project::message),
        )
        .at(
            "/-detail/:id/share-click/:platform",
            post(component::detail_page::record_share),
        )
        .at(
            "/-detail/:id/review",
            post(component::detail_page::project::write_review),
        )
        .at(
            "/-detail/:id/lists",
            get(component::detail_page::lists_modal)
                .post(component::detail_page::project::add_to_list),
        )
        .at(
            "/-detail/:id/lists/:list/remove",
            post(component::detail_page::project::remove_from_list),
        )
        .at(
            "/-detail/:id/add-to-list",
            post(component::detail_page::add_to_list),
        )
        .at(
            "/-detail/:id/join",
            post(component::detail_page::project::took_part),
        )
        .at(
            "/-detail/:id/platform-account",
            get(component::detail_page::show_platform_account)
                .post(component::detail_page::connect_platform_account),
        )
        .at(
            "/-detail/:id/account",
            get(component::detail_page::inline_auth_form).post(
                component::detail_page::inline_auth
                    .with(auth::credential_rate_limit())
                    .with(middleware::session_cookie::EnablePartitionedCookies),
            ),
        )
        .at(
            "/-detail/:id/members",
            get(component::detail_page::interested::members_fragment),
        )
        .at(
            "/-detail/:id/edit-log",
            get(component::detail_page::edit_log),
        )
        .at(
            "/-detail/:id/field/:field_type",
            get(component::detail_page_edit::get_edit_form)
                .put(component::detail_page_edit::save_field),
        )
        .at(
            "/-detail/:id/field/:field_type/display",
            get(component::detail_page_edit::get_display),
        )
        .at(
            "/-detail/:id/contacts",
            get(component::detail_page_edit::get_contacts_display)
                .post(component::detail_page_edit::add_contact),
        )
        .at(
            "/-detail/:id/contacts/:contact_id",
            put(component::detail_page_edit::update_contact)
                .delete(component::detail_page_edit::delete_contact),
        )
        .at(
            "/-detail/:id/contacts/:contact_id/edit",
            get(component::detail_page_edit::get_contact_edit_form),
        )
        .at(
            "/-detail/:id/facebook",
            put(component::detail_page_edit::update_facebook_event),
        )
        .at(
            "/-detail/:id/managers",
            get(component::detail_page_edit::get_managers_display)
                .post(component::detail_page_edit::add_manager),
        )
        .at(
            "/-detail/:id/managers/:user_id",
            put(component::detail_page_edit::update_manager)
                .delete(component::detail_page_edit::delete_manager),
        )
        .at(
            "/-detail/:id/managers/:user_id/edit",
            get(component::detail_page_edit::get_manager_edit_form),
        )
        .at("/training/foundations", get(training::foundations::page))
        .at(
            "/training/foundations/-progress",
            get(training::foundations::progress),
        )
        .at("/training/data-ethics", get(training::dataethics::page))
        .at(
            "/training/data-ethics/-progress",
            get(training::dataethics::progress),
        )
        .at(
            "/training/data-ethics-es",
            get(training::dataethics::page_es),
        )
        .at(
            "/training/data-ethics-es/-progress",
            get(training::dataethics::progress_es),
        )
        .at(
            "/training/data-ethics-pt",
            get(training::dataethics::page_pt),
        )
        .at(
            "/training/data-ethics-pt/-progress",
            get(training::dataethics::progress_pt),
        )
        .at("/training/data-literacy", get(training::dataliteracy::page))
        .at(
            "/training/data-literacy/-progress",
            get(training::dataliteracy::progress),
        )
        .at("/training/higher-ed", get(training::highered::page))
        .at(
            "/training/higher-ed/-progress",
            get(training::highered::progress),
        )
        .at(
            "/training/higher-ed/explore",
            get(training::highered::explore),
        )
        .at("/training/libraries-hubs", get(training::libraries::page))
        .at(
            "/training/libraries-hubs/-progress",
            get(training::libraries::progress),
        )
        .at("/training/k12", get(training::k12::page))
        .at("/training/k12/-progress", get(training::k12::progress))
        .at(
            "/library-network/signup",
            get(library_signup::index).post(library_signup::submit),
        )
        .at(
            "/library-network/apply-for-connected",
            post(acts_connected::submit),
        )
        .at("/training/champion", get(training::champion::page))
        .at(
            "/training/champion/-progress",
            get(training::champion::progress),
        )
        // Paths and their history: see the `ambassador` module docs.
        .at(
            ambassador::APPLY_PATH,
            get(ambassador::apply::index).post(ambassador::apply::submit),
        )
        .at(
            format!("{}/draft", ambassador::APPLY_PATH),
            post(ambassador::apply::draft),
        )
        .at(
            ambassador::SUBMITTED_PATH,
            get(ambassador::apply::confirmation),
        )
        .at(
            ambassador::DIRECTORY_PATH,
            get(ambassador::directory::directory),
        )
        .at(
            format!("{}/:id", ambassador::DIRECTORY_PATH),
            get(ambassador::directory::profile_page),
        )
        .at(
            format!("{}/:id/contact", ambassador::DIRECTORY_PATH),
            post(ambassador::directory::contact),
        )
        .at(
            "/ambassador/:id",
            get(ambassador::directory::legacy_profile_redirect),
        )
        .at(
            "/ambassadors-directory/:id",
            get(ambassador::directory::legacy_profile_redirect),
        )
        .at(
            girlscouts::PATH,
            get(girlscouts::index).post(girlscouts::submit),
        )
        .at(people_finder::PATH, get(people_finder::page))
        .at(people_finder::COUNT_PATH, get(people_finder::count))
        .at(people_finder::SEND_PATH, post(people_finder::send))
        .at("/projects/:slug/stats", get(project::stats::page))
        .at(
            "/projects/:slug/recruitment",
            get(project::guides::recruitment),
        )
        .at("/projects/:slug/tools", get(project::guides::tools))
        .at("/projects/:slug/messages", get(message_box::project_inbox))
        .at(
            "/projects/:slug/messages/sent",
            get(message_box::project_sent),
        )
        .at(
            "/projects/:slug/messages/:topic_id",
            get(message_box::project_conversation).post(message_box::project_reply),
        )
        .at(
            "/projects/:slug/edit",
            get(project::form::edit_page).post(project::form::edit_submit),
        )
        .at(
            project::form::EDIT_CHECK_PATH,
            post(project::form::edit_check),
        )
        .at(
            "/projects/:slug/participants",
            get(project::participants::page),
        )
        .at(
            "/projects/:slug/participants/message",
            post(project::participants::message),
        )
        .at(
            "/projects/:slug/participants/star",
            post(project::participants::star),
        )
        .at("/projects/*slug", get(project_page))
        .at(
            "/events/:slug/calendar/:session",
            get(component::detail_page::event::calendar_file),
        )
        .at("/events/*slug", get(event_page))
        .at(
            "/*slug",
            get(entity_page).post(entity_page).delete(entity_page),
        )
        // No page of the public site loads a video player until its visitor
        // asks for one; see crate::video.
        .with(video::VideoPreviews)
        .with(middleware::analytics::AnalyticsMiddleware)
        .with(middleware::attribution::FirstTouchMiddleware)
}

fn dynamic() -> impl Endpoint {
    // IMPORTANT: When adding project/event creation, editing, or page editor management endpoints,
    // remember to call the appropriate page_manager sync functions:
    // - page_manager::after_project_added() when projects are created
    // - page_manager::after_event_added() when events are created
    // - page_manager::after_project_editor_added/removed() when editors are modified
    // - page_manager::after_event_editor_added/removed() when editors are modified
    // This ensures user page manager status stays synchronized with the user service.

    Route::new()
        // Orrery's path for this, which the two ported resource pages fetch
        // verbatim from their own copy of the gate script. It reads the
        // logged-in user through `Authenticated`, so it belongs in this tree:
        // that extractor panics where AuthMiddleware is not installed.
        .at("/-api/me/program-status", get(api::me::program_status))
        .nest("/-dev", dev::routes())
        .nest(
            "/-admin",
            admin::routes().with(middleware::error_pages::ErrorPages),
        )
        .nest(editor::area::PATH, editor::area::routes())
        .nest("/-channel", channel::routes())
        .nest("/-ui", ui::routes())
        .at(
            "/-certificate/:certificate_id",
            get(certificates::download_certificate),
        )
        .nest("/-upload", upload::authenticated_routes())
        .nest("/-forum", component::forum::forum_routes())
        .nest("/-webauthn", auth::webauthn_routes())
        .nest("/-embed", embed::routes())
        .nest("/-social-feed", social_feed::routes())
        .nest_no_strip("/", user_facing())
        // An agent browsing session changes nothing and leaves no analytics
        // behind. Inside the authentication middleware, which says whose
        // session it is, and outside everything that could record or change
        // anything.
        .with(agent::ReadOnly)
        .with(middleware::error_pages::ErrorPages)
        // Wraps the whole dynamic tree rather than just the user-facing
        // branch, so that `?lang=` means the same thing everywhere it can be
        // written. Applied inside the session middleware, because a language
        // chosen once has to be remembered for the requests that follow.
        .with(middleware::language::LanguageMiddleware)
        .with(middleware::authorization::AuthMiddleware)
        .with(server_session())
        .with(middleware::session_cookie::SessionCookieMiddleware)
        .with(SetHeader::new().overriding("Cache-Control", "no-store"))
        // Inside NormalizePath, so that a page's canonical address is its
        // path as served, without the trailing slash it may have been asked
        // with.
        .with(indexing::Indexing::for_this_server())
        .with(NormalizePath::new(TrailingSlash::Trim))
}

#[tokio::main]
async fn main() -> Result<(), Error> {
    // might want a 'vDuration, intervalne option for setting the it up with pretty and max level TRACE
    if cfg!(debug_assertions) {
        let subscriber = tracing_subscriber::FmtSubscriber::builder()
            .pretty()
            .with_max_level(Level::INFO)
            .finish();

        tracing::subscriber::set_global_default(subscriber)
            .expect("setting default tracing subscriber failed");
    } else {
        let subscriber = tracing_subscriber::FmtSubscriber::builder()
            .with_max_level(Level::WARN)
            .finish();

        tracing::subscriber::set_global_default(subscriber)
            .expect("setting default tracing subscriber failed");
    }

    common::shared::init("frontend").await;

    sqlx::migrate!("./migrations").run(db()).await?;
    let settled = event::settle_session_days(db()).await?;
    if settled > 0 {
        tracing::info!("Settled the days of {settled} event sessions");
    }

    let routes = Route::new()
        .at("/favicon.ico", StaticFile::new("favicon.ico"))
        .at(
            "/apple-touch-icon.png",
            StaticFile::new("apple-touch-icon.png"),
        )
        .at("/robots.txt", get(sitemap::robots_txt))
        .at("/llms.txt", get(llms::llms_txt))
        .at("/sitemap.xml", get(sitemap::sitemap_index))
        .at("/sitemap/:file_name", get(sitemap::section_sitemap))
        // Static HTML pages (the design mockups) embed videos too.
        .nest("/-static", StaticFiles::new().with(video::VideoPreviews))
        .at("/-design/icons.json", get(design::icons))
        .at("/-design/wordpress.json", get(design::wordpress))
        .at("/-widget/share.js", get(share::script::serve))
        .nest("/-video", video::routes())
        .at(social_feed::IMAGE_PATH, social_feed::image_route())
        .nest(upload::storage::UNTRACKED_PATH, upload::anonymous_routes())
        .nest("/messaging/emailer", emailer::routes())
        .at(
            emailer::MESSAGING_UNSUBSCRIBE,
            emailer::messaging_unsubscribe(),
        )
        .nest("/api", api::routes().with(api::middleware::api_cors()))
        .at("/-mcp", mcp::public_endpoint())
        .at("/-content-mcp", mcp::content::endpoint())
        .at(oauth2::resource::EDITOR_MCP.path, editor::mcp::endpoint())
        .nest("/oauth2", oauth2::oauth2_routes())
        .nest("/.well-known", oauth2::well_known_routes())
        .nest_no_strip("/", dynamic())
        // Until cutover nothing this server answers is to be indexed, files
        // included; the pages say so themselves (crate::indexing).
        .with_if(!common::primary::is_primary(), indexing::until_cutover())
        .with_if(
            cfg!(not(debug_assertions)),
            SetHeader::new().overriding(
                "Strict-Transport-Security",
                "max-age=31536000; includeSubDomains",
            ),
        )
        .with_if(
            cfg!(not(debug_assertions)),
            ForceHttps::new().filter(|req| {
                // Only redirect if the original request was HTTP
                // Check X-Forwarded-Proto header set by reverse proxy
                match req.headers().get("X-Forwarded-Proto") {
                    Some(proto) => proto != "https",
                    None => req.uri().scheme_str() != Some("https"),
                }
            }),
        );

    let _project_all_updates = tokio::spawn(ProjectAll::peering_task());
    let _project_field_updates = tokio::spawn(ProjectField::peering_task());
    let _event_all_updates = tokio::spawn(EventAll::peering_task());
    let _event_field_updates = tokio::spawn(EventField::peering_task());
    let _choice_value_updates = tokio::spawn(choice::ChoiceValue::peering_task());
    let _choice_list_copy_updates = tokio::spawn(choice::ChoiceListCopy::peering_task());
    let _exchange_updates = tokio::spawn(exchange::Exchange::peering_task());
    let _oauth2_client_updates = tokio::spawn(oauth2::types::Client::peering_task());
    let _oauth2_authz_code_updates = tokio::spawn(oauth2::types::AuthorizationCode::peering_task());
    let _oauth2_access_token_updates = tokio::spawn(oauth2::types::AccessToken::peering_task());
    let _oauth2_refresh_token_updates = tokio::spawn(oauth2::types::RefreshToken::peering_task());
    let _wiki_page_updates = tokio::spawn(wiki::WikiPage::peering_task());
    let _news_item_updates = tokio::spawn(news::NewsItem::peering_task());
    let _staff_pick_updates = tokio::spawn(staff_pick::StaffPick::peering_task());
    let _featured_results_updates = tokio::spawn(search::featured::FeaturedResults::peering_task());
    let _translation_updates = tokio::spawn(i18n::Phrase::peering_task());
    let _webinar_updates = tokio::spawn(webinar::Webinar::peering_task());
    let _content_editor_updates = tokio::spawn(editor::grant::ContentEditor::peering_task());
    let _editor_page_updates = tokio::spawn(editor::page::EditorPage::peering_task());
    let _editor_image_updates = tokio::spawn(editor::images::EditorImage::peering_task());
    let _oauth2_client_sweep = tokio::spawn(oauth2::registration::sweep_hourly());
    tokio::spawn(async {
        if let Err(error) = editor::style::check_installation().await {
            tracing::error!("Editors' pages cannot be saved: {error:#}");
        }
    });
    concierge::spawn_background_tasks();
    tokio::spawn(llm::spending::Spending::peering_task());
    tokio::spawn(search::relevance::Verdicts::peering_task());
    #[cfg(feature = "page-builder")]
    let _pagebuilder_component_updates =
        tokio::spawn(pagebuilder::PageBuilderComponent::peering_task());
    #[cfg(feature = "page-builder")]
    let _pagebuilder_page_updates = tokio::spawn(pagebuilder::PageBuilderPage::peering_task());
    let _project_reference_updates =
        tokio::spawn(project::reference::ProjectReference::peering_task());
    let _project_investigator_updates =
        tokio::spawn(project::investigator::ProjectInvestigator::peering_task());
    let _ala_import_updates = tokio::spawn(project::ala::AlaImport::peering_task());
    let _possible_duplicate_updates =
        tokio::spawn(project::possible_duplicate::PossibleDuplicate::peering_task());
    let _import_review_visit_updates =
        tokio::spawn(staff::import_review::ImportReviewVisit::peering_task());
    let _entity_list_updates = tokio::spawn(entity_list::EntityList::peering_task());
    let _entity_list_entry_updates = tokio::spawn(entity_list::EntityListEntry::peering_task());
    let _entity_list_viewer_updates = tokio::spawn(entity_list::EntityListViewer::peering_task());
    let _go_url_updates = tokio::spawn(gourl::GoUrl::peering_task());
    let _schedule_updates = tokio::spawn(schedule::Schedule::peering_task());
    let _entity_updates = tokio::spawn(entity::Entity::peering_task());
    let _redirect_updates = tokio::spawn(misc::Redirect::peering_task());
    let _html_updates = tokio::spawn(misc::Html::peering_task());
    let _home_settings_updates = tokio::spawn(home::HomeSettings::peering_task());
    let _pagecontent_updates = tokio::spawn(pagecontent::PageContent::peering_task());
    let _mcp_token_updates = tokio::spawn(mcp_token::McpToken::peering_task());
    let _training_content_updates =
        tokio::spawn(training::content::TrainingOverrides::peering_task());
    let _archive_entry_updates = tokio::spawn(admin::archive::ArchiveEntry::peering_task());
    let _file_metadata_updates = tokio::spawn(upload::storage::FileMetadata::peering_task());
    let _account_deletions = tokio::spawn(common::user_deletions::follow(
        "frontend",
        account_deletion::forget,
    ));
    let _zooniverse_affiliate_announcements = tokio::spawn(lazy_cache::follow(
        project::linked_platform::ZooniverseAffiliates,
    ));

    // Loads the translation catalog into memory and starts the writer that
    // records newly displayed phrases. Awaited rather than spawned so the
    // first page served is already translated.
    if let Err(err) = i18n::start().await {
        tracing::error!("unable to start translation: {err}");
    }

    let _synchronize_projects = tokio::spawn(sync::synchronize_projects());
    let _synchronize_events = tokio::spawn(sync::synchronize_events());
    let _synchronize_references = tokio::spawn(sync::synchronize_references());
    let _synchronize_investigators = tokio::spawn(sync::synchronize_investigators());
    let _synchronize_entity_lists = tokio::spawn(sync::synchronize_entity_lists());
    let _synchronize_go_urls = tokio::spawn(sync::synchronize_go_urls());
    let _synchronize_regions = tokio::spawn(sync::synchronize_regions());
    let _admin_areas = tokio::spawn(admin_area::keep());
    let _description_texts = tokio::spawn(search::document::keep());
    let _finder_verdicts_let_go = tokio::spawn(search::relevance::let_go());
    let _synchronize_exchanges = tokio::spawn(sync::synchronize_exchanges());
    let _synchronize_featured_results = tokio::spawn(sync::synchronize_featured_results());
    let _synchronize_possible_duplicates =
        tokio::spawn(project::possible_duplicate::mirror::synchronize());
    let _update_expired_statuses = tokio::spawn(sync::update_expired_statuses());
    let _ala_import = tokio::spawn(project::ala::import_periodically());
    let _inat_linking = tokio::spawn(project::inaturalist::link_periodically());
    let _form_pages = tokio::spawn(hosted_form::entities::reconcile_periodically());
    let _periodic_maintenance = tokio::spawn(periodic_maintenance());
    let _page_last_changes = tokio::spawn(page_change::refresh_page_last_changes_periodically());
    let _last_change_backfill = tokio::spawn(sync::backfill_last_changes());

    // Start NATS service
    let nats = common::shared::nats();
    let service = nats
        .service_builder()
        .start("frontend", env!("CARGO_PKG_VERSION"))
        .await
        .expect("Unable to start frontend NATS service");

    let health_group = service.group("frontend.health");
    tokio::spawn(async move {
        use common::handler;
        let mut tasks = tokio::task::JoinSet::new();
        tasks.spawn(handler!(health_group, "check", health::health_check));
        tasks.join_all().await;
    });

    // Entity resolution for other services (e.g. forum-service classifying a
    // message recipient/participant ULID). The Service API queue-groups this
    // across all frontend instances, so a request is answered by exactly one.
    let entity_group = service.group("frontend.entity");
    tokio::spawn(async move {
        use common::handler;
        let mut tasks = tokio::task::JoinSet::new();
        tasks.spawn(handler!(
            entity_group,
            "summary_by_id",
            dashboard::entity_summary::summary_by_id
        ));
        tasks.spawn(handler!(
            entity_group,
            "summary_by_slug",
            dashboard::entity_summary::summary_by_slug
        ));
        tasks.spawn(handler!(
            entity_group,
            "mailbox",
            message_box::recipients::mailbox
        ));
        tasks.spawn(handler!(
            entity_group,
            "project_slugs",
            project::stats::slugs::project_slugs
        ));
        tasks.join_all().await;
    });

    let inaturalist_group = service.group("frontend.inaturalist");
    tokio::spawn(async move {
        use common::handler;
        let mut tasks = tokio::task::JoinSet::new();
        tasks.spawn(handler!(
            inaturalist_group,
            "projects",
            project::inaturalist::projects
        ));
        tasks.join_all().await;
    });

    // Who operates a published project or event, for forum-service to
    // deliver an approved People Finder request with.
    let people_finder_group = service.group("frontend.people_finder");
    tokio::spawn(async move {
        use common::handler;
        let mut tasks = tokio::task::JoinSet::new();
        tasks.spawn(handler!(
            people_finder_group,
            "operators",
            people_finder::operators
        ));
        tasks.join_all().await;
    });

    println!("Listening on {}", env!("LISTEN_ON"));
    println!(
        "Frontend NATS service started: frontend.health.check, frontend.entity.summary_by_id, frontend.entity.summary_by_slug, frontend.entity.mailbox, frontend.entity.project_slugs, frontend.inaturalist.projects, frontend.people_finder.operators"
    );
    // The id peer messages are tagged with, and the one the staff query
    // tool reports as having answered a query against this instance's
    // copy of the frontend database.
    println!("Frontend instance id: {}", *peering::SERVER_ID_STR);

    // Set up graceful shutdown
    let (shutdown_tx, mut shutdown_rx) = tokio::sync::oneshot::channel::<()>();
    let shutdown_tx = std::sync::Arc::new(std::sync::Mutex::new(Some(shutdown_tx)));

    // Handle SIGINT and SIGTERM for graceful shutdown
    use tokio::signal::unix::{SignalKind, signal};

    let shutdown_tx_sigint = shutdown_tx.clone();
    let mut sigint = signal(SignalKind::interrupt())?;
    tokio::spawn(async move {
        sigint.recv().await;
        tracing::info!("Received SIGINT, initiating graceful shutdown...");
        if let Some(tx) = shutdown_tx_sigint.lock().unwrap().take() {
            let _ = tx.send(());
        }
    });

    let shutdown_tx_sigterm = shutdown_tx.clone();
    let mut sigterm = signal(SignalKind::terminate())?;
    tokio::spawn(async move {
        sigterm.recv().await;
        tracing::info!("Received SIGTERM, initiating graceful shutdown...");
        if let Some(tx) = shutdown_tx_sigterm.lock().unwrap().take() {
            let _ = tx.send(());
        }
    });

    // Run server with graceful shutdown
    // The site asks itself where its links lead (crate::loopback).
    let routes = std::sync::Arc::new(routes.map_to_response().boxed());
    loopback::install(routes.clone());

    let server = Server::new(TcpListener::bind(env!("LISTEN_ON")));
    let server_task = tokio::spawn(server.run(routes));

    tokio::select! {
        result = server_task => {
            match result {
                Ok(Ok(())) => tracing::info!("Server completed successfully"),
                Ok(Err(e)) => tracing::error!("Server error: {}", e),
                Err(e) => tracing::error!("Server task panicked: {}", e),
            }
        }
        _ = &mut shutdown_rx => {
            tracing::info!("Shutdown signal received, stopping server...");
        }
    }

    tracing::info!("Frontend service shutting down...");
    Ok(())
}

/// Background task for periodic maintenance operations
async fn periodic_maintenance() {
    use tokio::time::{Duration, interval};

    let mut interval = interval(Duration::from_secs(300)); // Run every 5 minutes

    loop {
        interval.tick().await;

        // Clean expired entries from WordPress cache
        if let Ok(mut cache) = wordpress::cache().lock() {
            cache.clean();
            tracing::debug!("WordPress cache cleaned");
        }

        // Add other periodic maintenance tasks here as needed
    }
}

mod sync {
    use std::{
        collections::{BTreeMap, BTreeSet},
        time::Duration,
    };

    use common::{
        insensitivestring::InsensitiveString,
        message::log::{Housekeeping, LastChangedRequest, LastChangedResponse, PageChange},
        misc,
        service::{log_activity, request},
        timestring::TimeString,
    };
    use jiff::Timestamp;
    use tokio::time::sleep;
    use ulid::Ulid;

    use crate::{
        choice::{ChoiceList, ChoiceListCopy, ChoiceValue, OrreryChoice, OrreryList},
        contact::{Contact, ContactRole, FlatContacts, FlatPerson},
        entity::Entity,
        event::{EventInstance, all::EventAll},
        page_change::Stored,
        page_manager,
        peering::LoadStorePeered,
        project::{
            ProjectParticipationDegree, ProjectPromotionTime, ProjectStatus, ala::AlaImport,
            all::ProjectAll, field::ProjectFieldType, field_source::FieldSource,
        },
    };

    trait EmptyAsNone: Sized {
        fn empty_as_none(self) -> Option<Self>;
    }

    impl EmptyAsNone for String {
        fn empty_as_none(self) -> Option<Self> {
            if self.is_empty() { None } else { Some(self) }
        }
    }

    impl EmptyAsNone for InsensitiveString {
        fn empty_as_none(self) -> Option<Self> {
            if self.is_empty() { None } else { Some(self) }
        }
    }

    /// Whether a change synced from orrery to `target` was an update to its
    /// page, rather than housekeeping.
    ///
    /// Orrery keeps two times for a record. `updated` moves only when the
    /// record is really updated, by its own people or by the import it came
    /// from; `changed` moves on every write, staff edits, publishing and
    /// affiliate linking included. So a change is an update exactly when
    /// `updated` is later than the last change logged against the page.
    /// When the log can't be asked, the change is taken to be an update.
    async fn is_update(target: Ulid, updated: Timestamp) -> bool {
        let last: LastChangedResponse = match request(
            "log.last_changed",
            LastChangedRequest {
                targets: vec![target],
            },
        )
        .await
        {
            Ok(last) => last,
            Err(err) => {
                tracing::error!("Error asking when {} last changed: {}", target, err);
                return true;
            }
        };

        last.changes
            .into_iter()
            .next()
            .and_then(|change| Timestamp::try_from(change.when).ok())
            .is_none_or(|when| updated > when)
    }

    /// Who orrery says made a record's last edits, by their addresses: its
    /// last update, and staff's last upkeep. Orrery names someone signed
    /// out, or the system, by something other than an address.
    #[derive(Default)]
    struct SyncedEditors<'a> {
        update: Option<&'a str>,
        housekeeping: Option<&'a str>,
    }

    /// The account orrery's editor `editor` is, if it's the address of one.
    async fn editor_account(editor: Option<&str>) -> Option<Ulid> {
        use common::{
            message::user::{UserByEmailRequest, UserByEmailResponse},
            ulid::AsUlid,
        };

        let address = editor
            .map(str::trim)
            .filter(|editor| editor.contains('@'))?;
        match request::<UserByEmailResponse>(
            "user.search.by_email",
            UserByEmailRequest {
                email: address.to_string(),
            },
        )
        .await
        {
            Ok(found) => found.user_id.and_then(|user_id| user_id.as_ulid().ok()),
            Err(err) => {
                tracing::error!("Error looking up the editor {address}: {err}");
                None
            }
        }
    }

    /// Logs a change synced from orrery to `target`: an update as `update`,
    /// at the time orrery says the record was updated, by the editor of its
    /// last update; and housekeeping as `housekeeping`, at the time it
    /// changed, by the editor of its last upkeep.
    async fn log_synced_change(
        target: Ulid,
        updated: Timestamp,
        changed: Timestamp,
        update: PageChange,
        housekeeping: Housekeeping,
        editors: SyncedEditors<'_>,
        edit: String,
    ) -> Result<(), anyhow::Error> {
        if is_update(target, updated).await {
            let editor = editor_account(editors.update).await;
            log_activity(TimeString::from(updated), update, editor, target, edit).await
        } else {
            let editor = editor_account(editors.housekeeping).await;
            log_activity(
                TimeString::from(changed),
                housekeeping,
                editor,
                target,
                edit,
            )
            .await
        }
    }

    /// One page of what one of orrery's `/staff/sync/` endpoints holds,
    /// from just past the cursor `since`, `last_id` on.
    async fn fetch_sync_page<T: serde::de::DeserializeOwned>(
        client: &reqwest::Client,
        url: &str,
        since: &str,
        last_id: i32,
    ) -> Result<Vec<T>, anyhow::Error> {
        use anyhow::Context;

        let response = client
            .get(url)
            .bearer_auth(env!("SYNC_TOKEN"))
            .query(&[("since", since), ("last_id", &last_id.to_string())])
            .send()
            .await
            .context("Request error")?
            .error_for_status()
            .context("HTTP error")?;

        let text = response
            .text()
            .await
            .context("Failed to read response body")?;

        serde_json::from_str(&text)
            .with_context(|| format!("JSON parsing error\nResponse body: {text}"))
    }

    /// When the backfill of earlier updates last ran to completion on this
    /// instance; see [`backfill_last_changes`].
    const LAST_CHANGE_BACKFILL: &str = "last-change-backfill";

    /// Record in the activity log when each project and event orrery holds
    /// was really updated, where the log has no record of it.
    ///
    /// The log is where a page's last update is read from -- the detail
    /// page's "Last Updated", the sitemap, the order an exchange lists
    /// projects in -- but [`log_synced_change`] only began logging synced
    /// updates in October 2026, so a record orrery last updated before then,
    /// and has not updated since, reads as never updated after it was
    /// created. This pages through everything orrery holds and, for each
    /// record whose `updated` is later than the last change logged against
    /// it, logs that update at orrery's time, as the sync would have had it
    /// seen the update happen.
    ///
    /// It writes no record, and a second pass logs nothing the first did, so
    /// it is safe to run again. One instance runs it, by election; the one
    /// that finishes remembers having done so.
    pub async fn backfill_last_changes() {
        use common::elect;

        match misc::get::<String>(LAST_CHANGE_BACKFILL).await {
            Ok(Some(_)) => return,
            Ok(None) => {}
            Err(err) => {
                tracing::error!("Could not tell whether the last changes were backfilled: {err}");
                return;
            }
        }

        let elected = elect::elect_instance(
            "TASK_CLAIMS",
            LAST_CHANGE_BACKFILL,
            &Ulid::new().to_string(),
            Duration::from_secs(7 * 24 * 60 * 60),
        )
        .await;

        match elected {
            Ok(true) => {}
            Ok(false) => return,
            Err(err) => {
                tracing::error!("Backfilling last changes: the election failed: {err:#}");
                return;
            }
        }

        loop {
            match backfill_last_changes_pass().await {
                Ok((projects, events)) => {
                    tracing::info!(
                        "Backfilled the last update of {projects} projects and {events} events"
                    );

                    if let Err(err) =
                        misc::set(LAST_CHANGE_BACKFILL, Timestamp::now().to_string()).await
                    {
                        tracing::error!("Could not record the last-change backfill: {err}");
                    }

                    return;
                }
                Err(err) => {
                    tracing::error!("Backfilling last changes failed, retrying: {err:#}");
                    sleep(Duration::from_secs(60)).await;
                }
            }
        }
    }

    /// One pass of [`backfill_last_changes`], reporting how many projects
    /// and events it logged an update for.
    async fn backfill_last_changes_pass() -> Result<(usize, usize), anyhow::Error> {
        let client = reqwest::Client::new();

        let projects = backfill_from::<ProjectData>(
            &client,
            "https://scistarter.org/staff/sync/projects",
            PageChange::ProjectEdit,
            |data| {
                let target = data.id.parse().ok()?;
                let cursor = (
                    data.changed.unwrap_or(data.updated),
                    data.legacy_v2_project_id,
                );
                Some((target, Some(data.updated), cursor))
            },
        )
        .await?;

        let events = backfill_from::<EventData>(
            &client,
            "https://scistarter.org/staff/sync/events",
            PageChange::EventEdit,
            |data| {
                let target = data.event_id.parse().ok()?;
                let changed = data
                    .changed
                    .or(data.event_last_edited)
                    .unwrap_or_else(Timestamp::now);
                Some((target, data.event_last_edited, (changed, data.legacy_id)))
            },
        )
        .await?;

        Ok((projects, events))
    }

    /// Page through everything the sync endpoint `url` holds, from the
    /// beginning, and log `update` against each record whose update the log
    /// has no record of. `read` gives a record's id, when it was really
    /// updated, if orrery knows, and its place in the paging cursor, the way
    /// the sync reads them; a record it cannot read is passed over.
    async fn backfill_from<T: serde::de::DeserializeOwned>(
        client: &reqwest::Client,
        url: &str,
        update: PageChange,
        read: impl Fn(&T) -> Option<(Ulid, Option<Timestamp>, (Timestamp, i32))>,
    ) -> Result<usize, anyhow::Error> {
        let mut cursor = (bookmark_time(None), 0);
        let mut logged = 0;

        loop {
            let page: Vec<T> =
                fetch_sync_page(client, url, &cursor.0.to_string(), cursor.1).await?;

            let records: Vec<_> = page.iter().filter_map(&read).collect();
            let next = records.iter().map(|(_, _, place)| *place).max();

            let updates: Vec<(Ulid, Timestamp)> = records
                .into_iter()
                .filter_map(|(target, updated, _)| Some((target, updated?)))
                .collect();

            let logged_already = crate::page_change::last_changes(
                updates.iter().map(|(target, _)| *target).collect(),
            )
            .await?;

            for (target, updated) in updates {
                let known = logged_already
                    .get(&target)
                    .and_then(|when| Timestamp::try_from(when.clone()).ok());

                if known.is_none_or(|when| updated > when) {
                    log_activity(
                        TimeString::from(updated),
                        update,
                        None,
                        target,
                        "earlier update (from orrery)".to_string(),
                    )
                    .await?;
                    logged += 1;
                }
            }

            match next {
                Some(next) if next > cursor => cursor = next,
                _ => return Ok(logged),
            }
        }
    }

    /// The start of a sync's paging cursor, as it was saved.
    fn bookmark_time(saved: Option<String>) -> Timestamp {
        saved
            .and_then(|saved| saved.parse().ok())
            .unwrap_or_else(|| "2000-01-01T00:00:00Z".parse().expect("a valid timestamp"))
    }

    /// One value of one of orrery's choice lists, as `/staff/sync/choices`
    /// gives it.
    #[derive(Debug, serde::Deserialize)]
    struct ChoiceData {
        list: String,
        id: i64,
        name: String,

        /// Where the value comes in its list; a value without one comes after
        /// those with, by id.
        position: Option<i64>,

        #[serde(default)]
        facet: String,

        /// What the value means beyond its name (orrery's `internal_value`):
        /// the age an Audience band starts at, or "other" on the Audience
        /// group value for an audience the list lacks; absent from an orrery
        /// without core 0317.
        #[serde(default)]
        extra: String,

        /// When the value was deprecated, for one forms no longer offer;
        /// absent from an orrery without core 0299.
        #[serde(default)]
        deprecated: Option<jiff::Timestamp>,
    }

    /// Bring the copies of orrery's choice lists up to date, so that every
    /// value a batch of projects or events picks by id is here to be found.
    /// Run before each batch.
    async fn synchronize_choices(client: &reqwest::Client) -> Result<(), anyhow::Error> {
        let choices: Vec<ChoiceData> = client
            .get("https://scistarter.org/staff/sync/choices")
            .bearer_auth(env!("SYNC_TOKEN"))
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;

        let mut lists: BTreeMap<OrreryList, Vec<ChoiceData>> = BTreeMap::new();
        for choice in choices {
            match OrreryList::from_name(&choice.list) {
                Some(from) => lists.entry(from).or_default().push(choice),
                None => tracing::warn!("Ignoring the value {choice:?} of a list hydra has not got"),
            }
        }

        // A list absent from the response is left as it is, rather than
        // taken for one orrery has emptied.
        for (from, mut values) in lists {
            values.sort_by_key(|choice| (choice.position.is_none(), choice.position, choice.id));

            let copy = ChoiceListCopy::new(
                from,
                values
                    .into_iter()
                    .filter_map(|choice| match from.list_for(&choice.facet) {
                        Some(list) => Some(OrreryChoice::new(
                            choice.id,
                            choice.name,
                            list,
                            &choice.facet,
                            &choice.extra,
                            choice.deprecated.map(TimeString::from),
                        )),
                        None => {
                            tracing::warn!(
                                "Leaving out orrery's {from:?} value {} ({:?}), whose facet {:?} names no list here",
                                choice.id,
                                choice.name,
                                choice.facet
                            );
                            None
                        }
                    })
                    .collect(),
            );

            if ChoiceListCopy::read_from_database(from).await? != copy {
                tracing::info!("Copying orrery's {from:?} list");
                copy.store().await?;
            }
        }

        Ok(())
    }

    /// The slugs of the values copied from `from` that orrery picks by `ids`,
    /// which it joins by commas, by the list each is in here.
    async fn orrery_picks(
        from: OrreryList,
        ids: Option<&str>,
    ) -> Result<BTreeMap<ChoiceList, BTreeSet<String>>, anyhow::Error> {
        let ids = ids
            .unwrap_or_default()
            .split(',')
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .map(str::parse::<i64>)
            .collect::<Result<Vec<_>, _>>()?;

        ChoiceValue::slugs_of_orrery_ids(from, &ids).await
    }

    /// What orrery picks by the ids `picked` gives for each of its lists, by
    /// the list each value is in here.
    async fn all_orrery_picks<const N: usize>(
        picked: [(OrreryList, Option<&str>); N],
    ) -> Result<BTreeMap<ChoiceList, BTreeSet<String>>, anyhow::Error> {
        let mut picks = BTreeMap::new();
        for (from, ids) in picked {
            picks.extend(orrery_picks(from, ids).await?);
        }
        Ok(picks)
    }

    #[derive(Default, Debug, serde::Deserialize)]
    #[serde(default)]
    struct ProjectData {
        legacy_v1_project_id: Option<i32>, // default null, partial index
        legacy_v2_project_id: i32,
        id: String, // Ulid
        slug: String,
        publish: bool,
        foreign_id: String, // default blank, partial index
        created: Timestamp,

        /// When the project was last really updated.
        updated: Timestamp,

        /// When the project last changed in any way, which orrery pages by.
        /// Absent from an orrery that predates it, which paged by `updated`.
        changed: Option<Timestamp>,

        /// Who made its last update, by their address, and who made staff's
        /// last upkeep of it.
        last_editor: Option<String>,
        last_editor_staff: Option<String>,

        name: String,
        tags: String,
        meta_description: String,
        published_at: Option<Timestamp>,
        owner: String,
        managers: String, // ulids joined by ","
        exchange: Option<String>,
        // section SciStarter
        wild_hope: bool,
        duplicate: bool,
        authoritative: bool,
        ignore_authoritative: bool,
        redirect: String,
        admin_notes: String,
        origin: String,
        suborigin: String,
        guid: String,
        opengraph_description: String,

        /// Two of the project's options (`core_entity.options`), which an
        /// orrery that doesn't send them leaves as they are here.
        click_is_participation: Option<bool>,
        opengraph_image: Option<String>,
        participation_degree: String, // choices = ["Collegial", "Co-Created", "Collaborative", "Contributory", "Contractual"]
        extra: String,
        is_test: bool,
        is_affiliate: bool,
        is_inaturalist: bool,
        inat_project_id: Option<i32>,
        welcomed: bool,
        participant_instructions: String,
        participant_instructions_email: String,
        participant_files: String, // multiple joined by ||
        connect_opaque_url: String,
        connect_opaque_url1: String,
        connect_opaque_url2: String,
        // section Admin
        flagged: bool,
        draft: bool,
        status: String, // choices = ["Pending", "Active", "Periodically Active", "Hiatus", "Complete", "Hidden"]
        promotion_time: String, // choices = ["Promote at any time", "Do not promote", "Prefer promotion on the target date"]
        promotion_target: Option<Timestamp>,
        // section Contact
        manager_name: String,
        manager_affiliation: String,
        manager_email: String,
        manager_phone: String,
        manager_address: String,
        contact_is_manager: bool,
        contact_name: String,
        contact_affiliation: String,
        contact_email: String,
        contact_phone: String,
        contact_address: String,
        additional_contact_name: String,
        additional_contact_affiliation: String,
        additional_contact_email: String,
        additional_contact_phone: String,
        additional_contact_address: String,
        technical_contact_email: String,
        notification_email: String,
        // section Project
        us_federally_funded: bool,
        presenter: String,
        goal: String,
        task: String,
        description: String,
        image: String,
        image_credit: String,
        // section Web
        url: String,
        video_url: String,
        // Absent until orrery's side of the sync is deployed.
        #[serde(default)]
        video_label: String,
        blog_url: String,
        twitter_name: String,
        facebook_page: String,
        instagram_page: String,
        /// Absent from an orrery that predates its sending it.
        #[serde(default)]
        linkedin_page: String,
        // section Categorization
        /// Orrery's ids of the project's topics, joined by commas. Absent
        /// from an orrery that predates them; see [`synchronize_projects`].
        topic_ids: Option<String>,
        fields_of_science: String, // multiple, joined by ||
        practices: String,         // multiple, joined by ||
        practices_how: String,
        search_terms: String,
        difficulty: String, // choices = [[1, "Easy"], [2, "medium"], [3, "Difficult"]]
        diy: bool,
        // section Joining
        /// Orrery's ids of the project's age bands, joined by commas.
        audience_ids: Option<String>,
        /// Whether it's for specific audiences, orrery's ids of them, and
        /// more about who it's for; absent from an orrery that predates
        /// them ([`crate::audience::synced_specific`]).
        specific_audience: Option<bool>,
        audience_group_ids: Option<String>,
        limited_to: String,
        signup_url: String,
        prefix_how_to_logged_in: String,
        prefix_how_to_logged_out: String,
        how_to_join: String,
        outcomes_label: String,
        outcomes_link: String,
        time_required: String,
        training_materials: Option<String>,
        classroom_materials: Option<String>,
        consent_statement: Option<String>,
        consent_statement_date: Option<Timestamp>,
        // section Relations
        part_of: Option<String>,
        associated_projects: Option<String>, // multiple, joined by ,
        associated_tools: Option<String>,    // multiple, joined by , but also deprecated
        // section Participants Need
        total_expense: Option<f32>,
        materials: Option<String>,
        gear: String,
        mobile_app_url_android: String,
        mobile_app_url_ios: String,
        mobile_app_url: String,
        // section Where
        location_type: String, // choices = ["Global, anywhere on the planet", "In a geographic location or range", "At a specific address"]
        entirely_online: bool,
        on_demand: bool,
        in_person: bool,
        regions: String,
        regions_description: String,
        point: String,
        address: String,
        city: String,
        state: String,
        zip: String,
        country: String,
        other: String,
        location_name: String,
        location_landuse: String,
        location_description: String,
        geographic_scope: String,      // multiple, joined by ||
        united_nations_region: String, // multiple, joined by ||
        // section When
        begin: Option<Timestamp>,
        end: Option<Timestamp>,
        project_timing: String,
        participation_schedule: String,
        time_per_participation: String,
        year_started: Option<i32>,
        year_completed: Option<i32>,
        month_completed: Option<i32>,
        // section Skills
        participation_tasks: String, // multiple, joined by ||
        /// Orrery's ids of the project's activities, joined by commas.
        activity_ids: Option<String>,
        special_skills: String,
        indoors: bool,
        outdoors: bool,
        // section Where, when and how (orrery's core 0329), which the older
        // fields above are kept agreeing with. Absent from an orrery that
        // predates them: the answers are then read from the older fields
        // ([`crate::project::where_and_how::answer_from_older`]).
        take_part_online: Option<bool>,
        take_part_at_home: Option<bool>,
        take_part_outdoors: Option<bool>,
        take_part_at_a_place: Option<bool>,
        /// "yes", "some", "no", or "" when not asked or not answered.
        take_part_outside: Option<String>,
        /// "anytime", "schedule", "season", "nature", or "" when not
        /// answered.
        take_part_when: Option<String>,
        /// The months in season, 1 to 12, joined by ",".
        take_part_months: Option<String>,
        /// ISO 3166-1 alpha-2 codes, joined by ","; the project's `regions`
        /// are their shapes.
        countries: Option<String>,
        // section Data
        data_results: String,
        data_aggregation: String, // multiple, joined by ||
        data_consent: String,     // multiple, joined by ||
        data_visualization: bool,
        data_access: String, // multiple, joined by ||
        data_quality: bool,
        metadata_publication_url: String,
        data_publication_url: String,
        data_license: String,
        // section Outcomes
        intended_outcomes: String, // multiple, joined by ||
        outcome_other: String,
        // section Sponsors
        university_affiliation: String,
        sponsors: String,     // multiple, joined by ||
        stakeholders: String, // multiple, joined by ||
        circuit_id: String,
        sustainable_development_goals: String,
        // Bookkeeping
        protected_fields: String, // ProjectAuthority columns that are set, joined by ","
        ala_last_updated: Option<Timestamp>,
    }

    /// The fields orrery protects from imports (its ProjectAuthority), as
    /// fields this sync writes as Form edits, which imports may not
    /// overwrite. Contact fields are one field here, and authority names
    /// with no field here are dropped.
    fn protected_field_sources(names: &str) -> Box<[(ProjectFieldType, FieldSource)]> {
        let mut fields: Vec<(ProjectFieldType, FieldSource)> = Vec::new();

        for name in names
            .split(',')
            .map(str::trim)
            .filter(|name| !name.is_empty())
        {
            let field_type = match name {
                "last_editor" => Some(ProjectFieldType::ProjectLastEditor),
                "contact_is_manager" | "technical_contact_email" | "notification_email" => {
                    Some(ProjectFieldType::Contacts)
                }
                _ if name.starts_with("contact_")
                    || name.starts_with("manager_")
                    || name.starts_with("additional_contact_") =>
                {
                    Some(ProjectFieldType::Contacts)
                }
                _ => ProjectFieldType::from_name(name),
            };

            if let Some(field_type) = field_type {
                if !fields.iter().any(|(held, _)| *held == field_type) {
                    fields.push((field_type, FieldSource::Form));
                }
            }
        }

        fields.into_boxed_slice()
    }

    #[tracing::instrument]
    pub async fn synchronize_projects() -> Result<(), anyhow::Error> {
        loop {
            let last_update = bookmark_time(
                misc::get("project-sync-bookmark-update")
                    .await
                    .expect("Retrieving sync bookmark failed"),
            )
            .to_string();

            let last_id = misc::get("project-sync-bookmark-id")
                .await
                .expect("Retrieving sync bookmark failed.")
                .unwrap_or(0);

            let client = reqwest::Client::new();

            if let Err(err) = synchronize_choices(&client).await {
                tracing::error!(
                    "Projects wait for orrery's choice lists, which failed to copy: {err}"
                );
                sleep(Duration::from_secs(60)).await;
                continue;
            }

            tracing::info!("Retrieving projects since {} {}...", &last_update, last_id);

            let projects: Vec<ProjectData> = match fetch_sync_page(
                &client,
                "https://scistarter.org/staff/sync/projects",
                &last_update,
                last_id,
            )
            .await
            {
                Ok(projects) => projects,
                Err(err) => {
                    eprintln!("{err:#}");
                    sleep(Duration::from_secs(60)).await;
                    continue;
                }
            };

            let mut bookmark = (bookmark_time(Some(last_update)), last_id);

            let got_projects = projects.len();
            tracing::info!("Synchronization received {} projects", got_projects);

            // An orrery that sends no choice ids predates them. Reading their
            // absence as no picks would clear every project's, so the batch
            // waits, its bookmark unmoved, for an orrery that sends them.
            if projects.iter().any(|data| {
                data.topic_ids.is_none()
                    || data.audience_ids.is_none()
                    || data.activity_ids.is_none()
            }) {
                tracing::error!(
                    "Orrery sent projects without their choice ids; waiting for it to send them"
                );
                sleep(Duration::from_secs(60 * 60)).await;
                continue;
            }

            // A retired age an older orrery still sends is the bands it
            // stood for ([`crate::audience::AgeBands::as_meant`]).
            let bands = match crate::audience::AgeBands::load().await {
                Ok(bands) => bands,
                Err(err) => {
                    tracing::error!("Could not read the age bands: {err}");
                    sleep(Duration::from_secs(60)).await;
                    continue;
                }
            };

            for data in projects {
                let changed = data.changed.unwrap_or(data.updated);
                let legacy_id = data.legacy_v2_project_id;

                let mut proj = ProjectAll::default();

                proj.project_id = match data.id.parse() {
                    Ok(ulid) => ulid,
                    Err(err) => {
                        tracing::error!("Error parsing ULID {:?}: {}", data.id, err);
                        continue;
                    }
                };

                proj.legacy_id = data.legacy_v1_project_id.map(|x| x as i64);
                proj.legacy_v1_project_id = data.legacy_v1_project_id.map(|x| x as i64);
                proj.legacy_v2_project_id = Some(data.legacy_v2_project_id as i64);
                proj.foreign_id = data.foreign_id.empty_as_none();
                proj.duplicate = data.duplicate;
                proj.authoritative = data.authoritative;
                proj.flagged = data.flagged;
                proj.is_test = data.is_test;
                proj.status = match data.status.as_str() {
                    "Pending" => ProjectStatus::Pending,
                    "Active" => ProjectStatus::Active,
                    "Periodically Active" => ProjectStatus::PeriodicallyActive,
                    "Hiatus" => ProjectStatus::Hiatus,
                    "Complete" => ProjectStatus::Complete,
                    "Hidden" => ProjectStatus::Hidden,
                    s => {
                        tracing::error!(
                            "Unknown project status `{}` in {}, setting to Hidden",
                            s,
                            &data.name,
                        );
                        ProjectStatus::Hidden
                    }
                };
                proj.promotion_time = match data.promotion_time.as_str() {
                    "Promote at any time" => ProjectPromotionTime::PromoteAtAnyTime,
                    "Do not promote" => ProjectPromotionTime::DoNotPromote,
                    "Prefer promotion on the target date" => {
                        ProjectPromotionTime::PreferOnTargetDate
                    }
                    s => {
                        tracing::error!(
                            "Unknown project protion time `{}` in {}, setting to PromoteAtAnyTime ",
                            s,
                            &data.name,
                        );
                        ProjectPromotionTime::PromoteAtAnyTime
                    }
                };
                proj.promotion_target = data.promotion_target.map(|ts| ts.into());
                proj.admin_notes = data.admin_notes;
                proj.created = data.created.into();
                proj.published_at =
                    crate::submission::first_public(data.published_at, data.publish, data.created);
                proj.wild_hope = data.wild_hope;
                proj.exchange = data.exchange;
                proj.origin = data.origin;
                proj.suborigin = data.suborigin;
                proj.guid = data.guid;
                proj.opengraph_description = data.opengraph_description;
                if let Some(click_is_participation) = data.click_is_participation {
                    proj.click_is_participation = click_is_participation;
                }
                if let Some(opengraph_image) = data.opengraph_image {
                    proj.opengraph_image = opengraph_image;
                }
                proj.is_affiliate = data.is_affiliate;
                proj.is_inaturalist = data.is_inaturalist;
                proj.inat_project_id = data.inat_project_id;
                proj.welcomed = data.welcomed;
                proj.page_creator_id = data.owner.parse().unwrap_or_default();
                proj.page_editor_ids = data
                    .managers
                    .split(',')
                    .filter_map(|u| u.parse().ok())
                    .collect::<Vec<_>>()
                    .into_boxed_slice();
                proj.extra = data.extra;
                proj.draft = data.draft;
                proj.name = data.name;
                proj.tags = crate::exchange::orrery::orrery_tags(&data.tags)
                    .map(InsensitiveString::from)
                    .collect();
                proj.participation_degree = match data.participation_degree.as_str() {
                    "Collegial" => ProjectParticipationDegree::Collegial,
                    "Co-Created" => ProjectParticipationDegree::CoCreated,
                    "Collaborative" => ProjectParticipationDegree::Collaborative,
                    "Contributory" => ProjectParticipationDegree::Contributory,
                    "Contractual" => ProjectParticipationDegree::Contractual,
                    s => {
                        tracing::error!(
                            "Unknown participation degree `{}` in {}, defaulting to Collegial",
                            s,
                            &proj.name
                        );
                        ProjectParticipationDegree::Collegial
                    }
                };
                proj.participant_instructions = data.participant_instructions;
                proj.participant_instructions_email = data.participant_instructions_email;
                proj.participant_files = {
                    let raw = data.participant_files.trim();
                    if raw.starts_with('[') {
                        // Current format: JSON array of {name, url} objects.
                        serde_json::from_str::<Vec<crate::participant_file::ParticipantFile>>(raw)
                            .unwrap_or_default()
                    } else {
                        // Legacy/resilience: a "||"-joined list of bare URLs.
                        raw.split("||")
                            .filter_map(|s| s.trim_matches('|').trim().to_string().empty_as_none())
                            .map(|url| crate::participant_file::ParticipantFile {
                                name: String::new(),
                                url,
                            })
                            .collect::<Vec<_>>()
                    }
                    .into_boxed_slice()
                };
                proj.us_federally_funded = data.us_federally_funded;
                proj.presenter = data.presenter;
                proj.goal = data.goal;
                proj.task = data.task;
                proj.description = data.description;
                proj.image = data.image;
                proj.image_credit = data.image_credit;
                proj.connect_opaque_url = data.connect_opaque_url;
                proj.connect_opaque_url1 = data.connect_opaque_url1;
                proj.connect_opaque_url2 = data.connect_opaque_url2;

                let person =
                    |name: &str, affiliation: &str, email: &str, phone: &str, address: &str| {
                        FlatPerson {
                            name: name.to_string(),
                            affiliation: affiliation.to_string(),
                            email: email.to_string(),
                            phone: phone.to_string(),
                            address: address.to_string(),
                            url: None,
                        }
                    };
                let flat = FlatContacts {
                    contact: person(
                        &data.contact_name,
                        &data.contact_affiliation,
                        &data.contact_email,
                        &data.contact_phone,
                        &data.contact_address,
                    ),
                    contact_is_manager: data.contact_is_manager,
                    additional: person(
                        &data.additional_contact_name,
                        &data.additional_contact_affiliation,
                        &data.additional_contact_email,
                        &data.additional_contact_phone,
                        &data.additional_contact_address,
                    ),
                    manager: person(
                        &data.manager_name,
                        &data.manager_affiliation,
                        &data.manager_email,
                        &data.manager_phone,
                        &data.manager_address,
                    ),
                    technical_email: data.technical_contact_email.clone(),
                    notification_email: data.notification_email.clone(),
                };
                proj.contacts = flat.to_contacts(&proj.contacts);
                proj.url = data.url;
                proj.video_url = data.video_url;
                proj.video_label = data.video_label;
                proj.blog_url = data.blog_url;
                proj.twitter_name = data.twitter_name;
                proj.facebook_page = data.facebook_page;
                proj.instagram_page = data.instagram_page;
                proj.linkedin_page = data.linkedin_page;
                proj.fields_of_science = data
                    .fields_of_science
                    .split("||")
                    .filter_map(|s| s.trim_matches('|').to_string().empty_as_none())
                    .collect::<Vec<_>>()
                    .into_boxed_slice();
                proj.practices = data
                    .practices
                    .split("||")
                    .filter_map(|s| s.trim_matches('|').to_string().empty_as_none())
                    .collect::<Vec<_>>()
                    .into_boxed_slice();
                proj.practices_how = data.practices_how;
                proj.search_terms = data.search_terms;
                proj.difficulty = data.difficulty;
                proj.diy = data.diy;
                proj.specific_audience =
                    crate::audience::synced_specific(data.specific_audience, &data.limited_to);
                proj.limited_to = data.limited_to;
                proj.signup_url = data.signup_url;
                proj.prefix_how_to_logged_in = data.prefix_how_to_logged_in;
                proj.prefix_how_to_logged_out = data.prefix_how_to_logged_out;
                proj.how_to_join = data.how_to_join;
                proj.outcomes_label = data.outcomes_label;
                proj.outcomes_link = data.outcomes_link;
                proj.time_required = data.time_required;
                proj.training_materials = data.training_materials.unwrap_or_default();
                proj.classroom_materials = data.classroom_materials.unwrap_or_default();
                proj.consent_statement = data.consent_statement.unwrap_or_default();
                proj.consent_statement_date = data.consent_statement_date.map(|ts| ts.into());
                proj.part_of = data.part_of.and_then(|s| s.parse().ok());
                proj.associated_projects = data
                    .associated_projects
                    .map(|s| {
                        s.split(',')
                            .filter_map(|s| s.parse().ok())
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default()
                    .into_boxed_slice();
                proj.total_expense = data.total_expense;
                proj.materials = data.materials.unwrap_or_default();
                proj.gear = data.gear;
                proj.mobile_app_url_android = data.mobile_app_url_android;
                proj.mobile_app_url_ios = data.mobile_app_url_ios;
                proj.mobile_app_url = data.mobile_app_url;
                proj.location_type = data.location_type;
                proj.entirely_online = data.entirely_online;
                proj.on_demand = data.on_demand;
                proj.in_person = data.in_person;
                proj.indoors = data.indoors;
                proj.outdoors = data.outdoors;
                proj.regions = data.regions.empty_as_none();
                proj.regions_description = data.regions_description;
                proj.point = data.point.empty_as_none();
                proj.address = data.address;
                proj.city = data.city;
                proj.state = data.state;
                proj.zip = data.zip;
                proj.country = data.country;
                proj.other = data.other;
                proj.location_name = data.location_name;
                proj.location_landuse = data.location_landuse;
                proj.location_description = data.location_description;
                proj.geographic_scope = data
                    .geographic_scope
                    .split("||")
                    .filter_map(|s| s.trim_matches('|').to_string().empty_as_none())
                    .collect::<Vec<_>>()
                    .into_boxed_slice();
                proj.united_nations_region = data.united_nations_region;
                proj.begin = data.begin.map(|ts| ts.into());
                proj.end = data.end.map(|ts| ts.into());
                proj.project_timing = data.project_timing;
                proj.participation_schedule = data.participation_schedule;
                proj.time_per_participation = data.time_per_participation;
                proj.year_started = data.year_started;
                proj.year_completed = data.year_completed;
                proj.month_completed = data.month_completed;
                proj.participation_tasks = data
                    .participation_tasks
                    .split("||")
                    .filter_map(|s| s.trim_matches('|').to_string().empty_as_none())
                    .collect::<Vec<_>>()
                    .into_boxed_slice();
                let picks = all_orrery_picks([
                    (OrreryList::Topics, data.topic_ids.as_deref()),
                    (OrreryList::Audience, data.audience_ids.as_deref()),
                    (
                        OrreryList::AudienceGroup,
                        data.audience_group_ids.as_deref(),
                    ),
                    (OrreryList::Activities, data.activity_ids.as_deref()),
                ]);
                match picks.await {
                    Ok(mut picks) => {
                        let mut take = |list| picks.remove(&list).unwrap_or_default();
                        proj.topics = take(ChoiceList::Topic);
                        proj.audience = bands
                            .as_meant(&take(ChoiceList::Audience))
                            .into_iter()
                            .collect();
                        proj.audience_groups = take(ChoiceList::AudienceGroup);
                        proj.activities = take(ChoiceList::Activity);
                    }
                    Err(err) => {
                        tracing::error!("Error reading the choices of {}: {}", &proj.name, err);
                        continue;
                    }
                };
                proj.special_skills = data.special_skills;

                // Where, when and how people take part, as orrery answers it,
                // or, from an orrery that doesn't yet send the answers, as
                // its older fields (set above) say.
                {
                    use crate::{
                        choice::OrreryValue,
                        project::where_and_how::{
                            Months, Outside, When, answer_from_older, countries_from_saved,
                        },
                    };
                    if data.take_part_online.is_some() || data.take_part_when.is_some() {
                        proj.take_part_online = data.take_part_online.unwrap_or_default();
                        proj.take_part_at_home = data.take_part_at_home.unwrap_or_default();
                        proj.take_part_outdoors = data.take_part_outdoors.unwrap_or_default();
                        proj.take_part_at_a_place = data.take_part_at_a_place.unwrap_or_default();
                        proj.take_part_outside =
                            Outside::from_key(data.take_part_outside.as_deref().unwrap_or(""));
                        proj.take_part_when =
                            When::from_key(data.take_part_when.as_deref().unwrap_or(""));
                        proj.take_part_months =
                            Months::from_saved(data.take_part_months.as_deref().unwrap_or(""));
                        proj.countries =
                            countries_from_saved(data.countries.as_deref().unwrap_or(""));
                    } else {
                        let at_home = OrreryValue::AT_HOME.id.to_string();
                        let at_home = data
                            .activity_ids
                            .as_deref()
                            .unwrap_or("")
                            .split(',')
                            .any(|id| id.trim() == at_home);
                        answer_from_older(&mut proj, at_home);
                    }
                }
                proj.data_results = data.data_results;
                proj.data_aggregation = data
                    .data_aggregation
                    .split("||")
                    .filter_map(|s| s.trim_matches('|').to_string().empty_as_none())
                    .collect::<Vec<_>>()
                    .into_boxed_slice();
                proj.data_consent = data
                    .data_consent
                    .split("||")
                    .filter_map(|s| s.trim_matches('|').to_string().empty_as_none())
                    .collect::<Vec<_>>()
                    .into_boxed_slice();
                proj.data_visualization = data.data_visualization;
                proj.data_access = data
                    .data_access
                    .split("||")
                    .filter_map(|s| s.trim_matches('|').to_string().empty_as_none())
                    .collect::<Vec<_>>()
                    .into_boxed_slice();
                proj.data_quality = data.data_quality;
                proj.metadata_publication_url = data.metadata_publication_url;
                proj.data_publication_url = data.data_publication_url;
                proj.data_license = data.data_license;
                proj.intended_outcomes = data
                    .intended_outcomes
                    .split("||")
                    .filter_map(|s| s.trim_matches('|').to_string().empty_as_none())
                    .collect::<Vec<_>>()
                    .into_boxed_slice();
                proj.outcome_other = data.outcome_other;
                proj.university_affiliation = data.university_affiliation;
                proj.sponsors = data
                    .sponsors
                    .split("||")
                    .filter_map(|s| s.trim_matches('|').to_string().empty_as_none())
                    .collect::<Vec<_>>()
                    .into_boxed_slice();
                proj.stakeholders = data
                    .stakeholders
                    .split("||")
                    .filter_map(|s| s.trim_matches('|').to_string().empty_as_none())
                    .collect::<Vec<_>>()
                    .into_boxed_slice();
                proj.circuit_id = data.circuit_id;
                proj.sustainable_development_goals = data.sustainable_development_goals;

                // Reviewed unless it is waiting in its exchange's approval
                // queue, so the queue carries over from orrery.
                proj.reviewed = !crate::exchange::orrery::awaiting_approval(
                    proj.exchange.as_deref(),
                    data.publish,
                    &data.tags,
                );

                // Use Legacy source so higher-priority sources aren't
                // overwritten, except for the fields orrery protects, which
                // are written as the Form edits they stand for.
                proj.update_source = Some(FieldSource::Legacy);
                proj.field_sources = protected_field_sources(&data.protected_fields);

                let before = Stored::of_project(proj.project_id).await;

                if let Err(err) = proj.store().await {
                    tracing::error!("Error saving {}: {}", &proj.name, err);
                    continue;
                }

                if let Some(last_updated) = data.ala_last_updated {
                    let state = AlaImport {
                        project_id: proj.project_id,
                        last_updated: Some(last_updated.into()),
                    };

                    if let Err(err) = state.store().await {
                        tracing::error!("Error saving ALA import state of {}: {}", &proj.name, err);
                        continue;
                    }
                }

                // Update page manager status for users associated with this project
                let creator_id = if proj.page_creator_id != Ulid::nil() {
                    Some(proj.page_creator_id)
                } else {
                    None
                };
                let editor_ids: Vec<Ulid> = proj.page_editor_ids.iter().copied().collect();
                if let Err(err) = page_manager::after_project_added(creator_id, &editor_ids).await {
                    tracing::error!(
                        "Error updating page manager status for project {}: {}",
                        &proj.name,
                        err
                    );
                    // Continue processing - don't fail the sync for this
                }

                let entity = Entity::new_with_publish(
                    data.slug,
                    crate::entity::EntityKind::Project,
                    crate::entity::EntityTarget::Ulid(proj.project_id),
                    data.publish,
                );

                if let Err(err) = entity.store().await {
                    tracing::error!(
                        "Error creating entity for {} ({}): {}",
                        &proj.name,
                        &entity.slug(),
                        err
                    );
                    continue;
                }

                let after = Stored::of_project(proj.project_id).await;
                if after != before {
                    if let Err(err) = log_synced_change(
                        proj.project_id,
                        data.updated,
                        changed,
                        PageChange::ProjectEdit,
                        Housekeeping::Project,
                        SyncedEditors {
                            update: data.last_editor.as_deref(),
                            housekeeping: data.last_editor_staff.as_deref(),
                        },
                        before.edit(&after, "orrery"),
                    )
                    .await
                    {
                        tracing::error!("Error logging the change to {}: {}", &proj.name, err);
                    }
                }

                let new_bookmark = (changed, legacy_id);
                if new_bookmark > bookmark {
                    bookmark = new_bookmark;
                }
            }

            misc::set("project-sync-bookmark-update", bookmark.0.to_string())
                .await
                .expect("Saving sync bookmark failed");

            misc::set("project-sync-bookmark-id", bookmark.1)
                .await
                .expect("Saving sync bookmark failed");

            if got_projects == 50 {
                sleep(Duration::from_secs(60)).await;
            } else {
                sleep(Duration::from_secs(60 * 60)).await;
            }
        }
    }

    #[derive(Default, Debug, serde::Deserialize)]
    #[serde(default)]
    struct EventData {
        legacy_id: i32,
        event_id: String, // Ulid,
        slug: String,

        /// The sender's identifier for an event added through the API, by
        /// which it's updated; blank for one that wasn't. Absent from an
        /// orrery that predates it.
        #[serde(default)]
        guid: String,

        created: Timestamp,
        publish: bool,
        published_at: Option<Timestamp>,
        flagged: bool,
        admin_notes: String,
        welcomed: bool,
        page_creator_id: String, // Ulid,        // NB was "owner"
        page_editor_ids: String, // Box<[Ulid]>, // NB was "managers"

        /// When the event was last really updated.
        event_last_edited: Option<Timestamp>, // Option<TimeString>,

        /// When the event last changed in any way, which orrery pages by.
        /// Absent from an orrery that predates it, which paged by
        /// `event_last_edited`.
        changed: Option<Timestamp>,

        name: String,
        tags: String, // HashSet<InsensitiveString>,
        /// The ULID of the exchange the event was submitted through, if any.
        exchange: Option<String>,
        meta_description: String,
        description: String,
        // contacts: Box<[Contact]>,
        manager_name: String,
        manager_affiliation: String,
        manager_email: String,
        manager_phone: String,
        manager_address: String,
        contact_name: String,
        contact_affiliation: String,
        contact_email: String,
        /// A contact form or page staff can reach the organizer through,
        /// beside or instead of `contact_email`. Absent from an orrery that
        /// predates it.
        #[serde(default)]
        contact_url: String,
        contact_phone: String,
        contact_address: String,
        presenter: String,
        url: String,
        /// Its social media accounts. Absent from an orrery that predates
        /// sending them.
        #[serde(default)]
        twitter_name: String,
        #[serde(default)]
        facebook_page: String,
        #[serde(default)]
        instagram_page: String,
        #[serde(default)]
        linkedin_page: String,
        image: String,
        image_credit: String,
        how_to_join: String,
        /// The larger event it's part of, by its ULID.
        part_of: Option<String>,
        /// The projects people take part in it through, their ULIDs joined
        /// by commas in the order they were picked; "" for none. Absent from
        /// an orrery that predates them, which leaves those saved as they
        /// are.
        projects: Option<String>,
        location_type: String,
        entirely_online: bool,
        /// Whether the event, held at its address, can also be joined online.
        /// Absent from an orrery that predates hybrid events.
        #[serde(default)]
        also_online: bool,
        location_name: String,
        location_description: String,
        address: String,
        city: String,
        zip: String,
        state: String,
        country: String,
        regions: Option<String>,
        point: Option<String>,
        /// Orrery's ids of the event's types, joined by commas. Absent from
        /// an orrery that predates them; see [`synchronize_events`].
        event_type_ids: Option<String>,

        /// Orrery's ids of the event's topics, joined by commas.
        topic_ids: Option<String>,

        /// Orrery's ids of the event's age bands, joined by commas.
        audience_ids: Option<String>,
        /// Whether it's for specific audiences, and orrery's ids of them;
        /// absent from an orrery that predates them
        /// ([`crate::audience::synced_specific`]).
        #[serde(default)]
        specific_audience: Option<bool>,
        #[serde(default)]
        audience_group_ids: Option<String>,
        ticketing_begins: Option<Timestamp>, // TimeString,
        /// Where people get tickets or register, and what attending costs.
        /// Absent from an orrery that predates them.
        #[serde(default)]
        ticket_url: String,
        #[serde(default)]
        cost: String,
        /// Whether admission is free, paid or a suggested donation ("free",
        /// "paid", "donation"), and whether people must register
        /// ("required", "none", "optional"); empty when the event wasn't
        /// asked, or from an orrery that predates them.
        #[serde(default)]
        admission: String,
        #[serde(default)]
        registration: String,
        /// More about who the event is for; empty from an orrery that
        /// predates it.
        #[serde(default)]
        limited_to: String,
        outcomes_label: String,
        outcomes_link: String,
        circuit_id: String,
        /// The organizer's Facebook answers, as orrery stores them: "yes",
        /// "no", or empty when unanswered.
        facebook_event: String,
        facebook_event_url: String,
        facebook_event_requested: String,
        // instances: Box<[EventInstance]>,
        begin0: Option<Timestamp>,
        end0: Option<Timestamp>,
        begin1: Option<Timestamp>,
        end1: Option<Timestamp>,
        begin2: Option<Timestamp>,
        end2: Option<Timestamp>,
        begin3: Option<Timestamp>,
        end3: Option<Timestamp>,
        begin4: Option<Timestamp>,
        end4: Option<Timestamp>,
        begin5: Option<Timestamp>,
        end5: Option<Timestamp>,
        begin6: Option<Timestamp>,
        end6: Option<Timestamp>,
        begin7: Option<Timestamp>,
        end7: Option<Timestamp>,
        begin8: Option<Timestamp>,
        end8: Option<Timestamp>,
        begin9: Option<Timestamp>,
        end9: Option<Timestamp>,
        begin10: Option<Timestamp>,
        end10: Option<Timestamp>,
        begin11: Option<Timestamp>,
        end11: Option<Timestamp>,
        begin12: Option<Timestamp>,
        end12: Option<Timestamp>,
        begin13: Option<Timestamp>,
        end13: Option<Timestamp>,
        begin14: Option<Timestamp>,
        end14: Option<Timestamp>,
        begin15: Option<Timestamp>,
        end15: Option<Timestamp>,
        begin16: Option<Timestamp>,
        end16: Option<Timestamp>,
        begin17: Option<Timestamp>,
        end17: Option<Timestamp>,
        begin18: Option<Timestamp>,
        end18: Option<Timestamp>,
        begin19: Option<Timestamp>,
        end19: Option<Timestamp>,
    }

    /// The dates of the event `name`, from orrery's begin/end slots, in date
    /// order. Orrery keeps whatever was saved: a slot with a start and no end
    /// is a date with no end, which hydra stores as ending at its start, as
    /// the add form saves one; an end before its start is kept as it is. A
    /// slot with an end and no start can't be a date here, and is left out.
    pub(crate) fn event_instances(
        name: &str,
        slots: [(Option<Timestamp>, Option<Timestamp>); 20],
    ) -> Box<[EventInstance]> {
        let mut instances = slots
            .into_iter()
            .enumerate()
            .filter_map(|(slot, (begin, end))| match (begin, end) {
                (Some(begin), end) => Some((begin, end.unwrap_or(begin))),
                (None, Some(_)) => {
                    tracing::warn!(
                        "Event {name:?} has an end with no start in slot {slot}; left out"
                    );
                    None
                }
                (None, None) => None,
            })
            .collect::<Vec<_>>();
        instances.sort_by_key(|(begin, _)| *begin);
        instances
            .into_iter()
            .map(|(begin, end)| EventInstance {
                begin: begin.into(),
                end: end.into(),
            })
            .collect()
    }

    /// The projects an orrery event names, as its feed joins their ULIDs:
    /// each once, in the order given, what isn't a ULID left out.
    pub(crate) fn synced_projects(joined: &str) -> Vec<Ulid> {
        let mut projects = Vec::new();
        for project in joined.split(',').filter_map(|id| id.trim().parse().ok()) {
            if !projects.contains(&project) {
                projects.push(project);
            }
        }
        projects
    }

    #[tracing::instrument]
    pub async fn synchronize_events() -> Result<(), anyhow::Error> {
        loop {
            let last_update = bookmark_time(
                misc::get("event-sync-bookmark-update")
                    .await
                    .expect("Retrieving sync bookmark failed"),
            )
            .to_string();

            let last_id = misc::get("event-sync-bookmark-id")
                .await
                .expect("Retrieving sync bookmark failed.")
                .unwrap_or(0);

            let client = reqwest::Client::new();

            if let Err(err) = synchronize_choices(&client).await {
                tracing::error!(
                    "Events wait for orrery's choice lists, which failed to copy: {err}"
                );
                sleep(Duration::from_secs(60)).await;
                continue;
            }

            tracing::info!("Retrieving events since {} {}...", &last_update, last_id);

            let events: Vec<EventData> = match fetch_sync_page(
                &client,
                "https://scistarter.org/staff/sync/events",
                &last_update,
                last_id,
            )
            .await
            {
                Ok(events) => events,
                Err(err) => {
                    eprintln!("{err:#}");
                    sleep(Duration::from_secs(60)).await;
                    continue;
                }
            };

            let mut bookmark = (bookmark_time(Some(last_update)), last_id);

            let got_events = events.len();
            tracing::info!("Synchronization received {} events", got_events);

            // As for projects: without the ids, the batch waits.
            if events.iter().any(|data| {
                data.event_type_ids.is_none()
                    || data.topic_ids.is_none()
                    || data.audience_ids.is_none()
            }) {
                tracing::error!(
                    "Orrery sent events without their choice ids; waiting for it to send them"
                );
                sleep(Duration::from_secs(60 * 60)).await;
                continue;
            }

            // A retired age an older orrery still sends is the bands it
            // stood for ([`crate::audience::AgeBands::as_meant`]).
            let bands = match crate::audience::AgeBands::load().await {
                Ok(bands) => bands,
                Err(err) => {
                    tracing::error!("Could not read the age bands: {err}");
                    sleep(Duration::from_secs(60)).await;
                    continue;
                }
            };

            for data in events {
                let updated = data.event_last_edited.unwrap_or_else(Timestamp::now);
                let changed = data.changed.unwrap_or(updated);

                let legacy_id = data.legacy_id;

                let mut evt = EventAll::default();

                evt.event_id = match data.event_id.parse() {
                    Ok(ulid) => ulid,
                    Err(err) => {
                        tracing::error!("Error parsing ULID {:?}: {}", data.event_id, err);
                        continue;
                    }
                };

                evt.created = data.created.into();
                evt.published_at =
                    crate::submission::first_public(data.published_at, data.publish, data.created);
                evt.flagged = data.flagged;
                evt.admin_notes = data.admin_notes;
                evt.welcomed = data.welcomed;

                evt.page_creator_id = match data.page_creator_id.parse() {
                    Ok(ulid) => ulid,
                    Err(err) => {
                        tracing::error!("Error parsing ULID {:?}: {}", data.event_id, err);
                        continue;
                    }
                };

                evt.page_editor_ids = data
                    .page_editor_ids
                    .split(",")
                    .flat_map(|s| s.trim().parse().ok())
                    .collect::<Vec<_>>()
                    .into_boxed_slice();

                evt.name = data.name;
                evt.guid = data.guid;

                // Reviewed unless it is waiting in its exchange's approval
                // queue, so the queue carries over from orrery.
                evt.reviewed = !crate::exchange::orrery::awaiting_approval(
                    data.exchange.as_deref(),
                    data.publish,
                    &data.tags,
                );
                evt.exchange = data.exchange;

                evt.tags = crate::exchange::orrery::orrery_tags(&data.tags)
                    .map(|s| s.into())
                    .collect();

                evt.description = data.description;

                let mut contacts = Vec::with_capacity(5);

                // Orrery's event forms want an email or a contact form link,
                // so a contact person may come with either alone.
                if !data.contact_email.is_empty() || !data.contact_url.is_empty() {
                    contacts.push(Contact {
                        contact_id: Ulid::new(),
                        role: ContactRole::ContactPerson,
                        name: data.contact_name.clone().empty_as_none(),
                        affiliation: data.contact_affiliation.clone().empty_as_none(),
                        email: data.contact_email.clone(),
                        phone: data.contact_phone.clone().empty_as_none(),
                        address: data.contact_address.clone().empty_as_none(),
                        url: data.contact_url.clone().empty_as_none(),
                    });
                }

                if !data.manager_email.is_empty() {
                    contacts.push(Contact {
                        contact_id: Ulid::new(),
                        role: ContactRole::Manager,
                        name: data.manager_name.empty_as_none(),
                        affiliation: data.manager_affiliation.empty_as_none(),
                        email: data.manager_email,
                        phone: data.manager_phone.empty_as_none(),
                        address: data.manager_address.empty_as_none(),
                        url: None,
                    });
                }

                evt.contacts = contacts.into_boxed_slice();

                evt.presenter = data.presenter;
                evt.url = data.url;
                evt.twitter_name = data.twitter_name;
                evt.facebook_page = data.facebook_page;
                evt.instagram_page = data.instagram_page;
                evt.linkedin_page = data.linkedin_page;
                evt.image = data.image;
                evt.image_credit = data.image_credit;
                evt.how_to_join = data.how_to_join;
                evt.part_of = data.part_of.and_then(|s| s.parse().ok());
                evt.projects = match data.projects.as_deref() {
                    Some(projects) => synced_projects(projects),
                    None => match crate::event::read_projects(
                        common::shared::db(),
                        &evt.event_id.to_string(),
                    )
                    .await
                    {
                        Ok(projects) => projects,
                        Err(err) => {
                            tracing::error!("Error reading the projects of {}: {}", &evt.name, err);
                            continue;
                        }
                    },
                };
                evt.legacy_id = Some(legacy_id.into());
                evt.location_type = data.location_type;
                evt.entirely_online = data.entirely_online;
                evt.also_online = data.also_online;
                evt.location_name = data.location_name;
                evt.location_description = data.location_description;
                evt.address = data.address;
                evt.city = data.city;
                evt.zip = data.zip;
                evt.state = data.state;
                evt.country = data.country;
                evt.regions = data.regions;
                evt.point = data.point;
                let picks = all_orrery_picks([
                    (OrreryList::EventType, data.event_type_ids.as_deref()),
                    (OrreryList::Topics, data.topic_ids.as_deref()),
                    (OrreryList::Audience, data.audience_ids.as_deref()),
                    (
                        OrreryList::AudienceGroup,
                        data.audience_group_ids.as_deref(),
                    ),
                ]);
                match picks.await {
                    Ok(picks) => {
                        for (list, slugs) in picks {
                            if let Some(picked) = evt.picks_mut(list) {
                                *picked = slugs;
                            }
                        }
                        evt.audience = bands.as_meant(&evt.audience).into_iter().collect();
                    }
                    Err(err) => {
                        tracing::error!("Error reading the choices of {}: {}", &evt.name, err);
                        continue;
                    }
                };
                evt.ticketing_begins = data.ticketing_begins.map(|ts| ts.into());
                evt.ticket_url = data.ticket_url;
                evt.cost = data.cost;
                // Orrery tells hydra before it answers either question a new
                // way; until hydra knows an answer, the event reads as never
                // asked, keeping its cost and link.
                evt.admission = crate::event::admission::Admission::parse(&data.admission);
                if evt.admission.is_none() && !data.admission.trim().is_empty() {
                    tracing::warn!(
                        event = %evt.event_id,
                        admission = %data.admission,
                        "Orrery sent an admission hydra doesn't know; the event is saved unanswered"
                    );
                }
                evt.registration =
                    crate::event::registration::Registration::parse(&data.registration);
                if evt.registration.is_none() && !data.registration.trim().is_empty() {
                    tracing::warn!(
                        event = %evt.event_id,
                        registration = %data.registration,
                        "Orrery sent a registration hydra doesn't know; the event is saved unanswered"
                    );
                }
                evt.specific_audience =
                    crate::audience::synced_specific(data.specific_audience, &data.limited_to);
                evt.limited_to = data.limited_to;
                evt.outcomes_label = data.outcomes_label.empty_as_none();
                evt.outcomes_link = data.outcomes_link.empty_as_none();
                evt.circuit_id = data.circuit_id.empty_as_none();
                evt.facebook_event = crate::event::facebook::FacebookEvent::from_answers(
                    &data.facebook_event,
                    &data.facebook_event_url,
                    &data.facebook_event_requested,
                );

                evt.instances = event_instances(
                    &evt.name,
                    [
                        (data.begin0, data.end0),
                        (data.begin1, data.end1),
                        (data.begin2, data.end2),
                        (data.begin3, data.end3),
                        (data.begin4, data.end4),
                        (data.begin5, data.end5),
                        (data.begin6, data.end6),
                        (data.begin7, data.end7),
                        (data.begin8, data.end8),
                        (data.begin9, data.end9),
                        (data.begin10, data.end10),
                        (data.begin11, data.end11),
                        (data.begin12, data.end12),
                        (data.begin13, data.end13),
                        (data.begin14, data.end14),
                        (data.begin15, data.end15),
                        (data.begin16, data.end16),
                        (data.begin17, data.end17),
                        (data.begin18, data.end18),
                        (data.begin19, data.end19),
                    ],
                );

                let before = Stored::of_event(evt.event_id).await;

                if let Err(err) = evt.store().await {
                    tracing::error!("Error saving {}: {}", &evt.name, err);
                    continue;
                }

                // Update page manager status for users associated with this event
                let creator_id = if evt.page_creator_id != Ulid::nil() {
                    Some(evt.page_creator_id)
                } else {
                    None
                };
                let editor_ids: Vec<Ulid> = evt.page_editor_ids.iter().copied().collect();
                if let Err(err) = page_manager::after_event_added(creator_id, &editor_ids).await {
                    tracing::error!(
                        "Error updating page manager status for event {}: {}",
                        &evt.name,
                        err
                    );
                    // Continue processing - don't fail the sync for this
                }

                let entity = Entity::new_with_publish(
                    data.slug,
                    crate::entity::EntityKind::Event,
                    crate::entity::EntityTarget::Ulid(evt.event_id),
                    data.publish,
                );

                if let Err(err) = entity.store().await {
                    tracing::error!(
                        "Error creating entity for {} ({}): {}",
                        &evt.name,
                        &entity.slug(),
                        err
                    );
                    continue;
                }

                let after = Stored::of_event(evt.event_id).await;
                if after != before {
                    if let Err(err) = log_synced_change(
                        evt.event_id,
                        updated,
                        changed,
                        PageChange::EventEdit,
                        Housekeeping::Event,
                        SyncedEditors::default(),
                        before.edit(&after, "orrery"),
                    )
                    .await
                    {
                        tracing::error!("Error logging the change to {}: {}", &evt.name, err);
                    }
                }

                let new_bookmark = (changed, legacy_id);
                if new_bookmark > bookmark {
                    bookmark = new_bookmark;
                }
            }

            misc::set("event-sync-bookmark-update", bookmark.0.to_string())
                .await
                .expect("Saving sync bookmark failed");

            misc::set("event-sync-bookmark-id", bookmark.1)
                .await
                .expect("Saving sync bookmark failed");

            if got_events == 50 {
                sleep(Duration::from_secs(60)).await;
            } else {
                sleep(Duration::from_secs(60 * 60)).await;
            }
        }
    }

    #[derive(Debug, serde::Deserialize)]
    struct ReferenceData {
        id: i32,
        entity_ulid: String,
        label: String,
        reference_type: String,
        url: String,
        citation: String,
        detailed_citation: String,
        updated: String,

        /// When the project last changed in any way, which orrery pages by.
        /// Absent from an orrery that predates it, which paged by `updated`.
        changed: Option<String>,
    }

    #[tracing::instrument]
    pub async fn synchronize_references() -> Result<(), anyhow::Error> {
        use crate::project::reference::{ProjectReference, ReferenceType};

        loop {
            let last_update = misc::get("reference-sync-bookmark-update")
                .await
                .expect("Retrieving sync bookmark failed")
                .unwrap_or_else(|| String::from("2000-01-01T00:00:00.0Z"));

            let last_id = misc::get("reference-sync-bookmark-id")
                .await
                .expect("Retrieving sync bookmark failed.")
                .unwrap_or(0);

            let client = reqwest::Client::new();

            tracing::info!(
                "Retrieving references since {} {}...",
                &last_update,
                last_id
            );

            let references: Vec<ReferenceData> = match client
                .get("https://scistarter.org/staff/sync/references")
                .bearer_auth(env!("SYNC_TOKEN"))
                .query(&[("since", &last_update), ("last_id", &last_id.to_string())])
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
                            Ok(refs) => refs,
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

            let mut bookmark = (last_update.clone(), last_id);

            let got_references = references.len();
            tracing::info!("Synchronization received {} references", got_references);

            for data in references {
                let entity_id: Ulid = match data.entity_ulid.parse() {
                    Ok(ulid) => ulid,
                    Err(err) => {
                        tracing::error!(
                            "Error parsing entity ULID {:?}: {}",
                            data.entity_ulid,
                            err
                        );
                        continue;
                    }
                };

                let reference_type: ReferenceType = data.reference_type.parse().unwrap_or_default();

                let mut reference = ProjectReference {
                    reference_id: Ulid::new(),
                    entity_id,
                    label: data.label,
                    reference_type,
                    url: data.url,
                    citation: data.citation,
                    detailed_citation: data.detailed_citation,
                    sort_order: data.id,
                    orrery_id: Some(data.id.into()),
                };

                match reference.synced_id(data.id.into()).await {
                    Ok(Some(held)) => reference.reference_id = held,
                    Ok(None) => {}
                    Err(err) => {
                        tracing::error!("Error finding reference {}: {}", data.id, err);
                        continue;
                    }
                }

                if let Err(err) = reference.store().await {
                    tracing::error!("Error saving reference: {}", err);
                    continue;
                }

                let new_bookmark = (data.changed.unwrap_or(data.updated), data.id);
                if new_bookmark > bookmark {
                    bookmark = new_bookmark;
                }
            }

            misc::set("reference-sync-bookmark-update", bookmark.0)
                .await
                .expect("Saving sync bookmark failed");

            misc::set("reference-sync-bookmark-id", bookmark.1)
                .await
                .expect("Saving sync bookmark failed");

            if got_references == 500 {
                sleep(Duration::from_secs(60)).await;
            } else {
                sleep(Duration::from_secs(60 * 60)).await;
            }
        }
    }

    #[derive(Debug, serde::Deserialize)]
    struct InvestigatorData {
        id: i32,
        entity_ulid: String,
        name: String,
        affiliation: String,
        updated: String,

        /// When the project last changed in any way, which orrery pages by.
        /// Absent from an orrery that predates it, which paged by `updated`.
        changed: Option<String>,
    }

    #[tracing::instrument]
    pub async fn synchronize_investigators() -> Result<(), anyhow::Error> {
        use crate::project::investigator::ProjectInvestigator;

        loop {
            let last_update = misc::get("investigator-sync-bookmark-update")
                .await
                .expect("Retrieving sync bookmark failed")
                .unwrap_or_else(|| String::from("2000-01-01T00:00:00.0Z"));

            let last_id = misc::get("investigator-sync-bookmark-id")
                .await
                .expect("Retrieving sync bookmark failed.")
                .unwrap_or(0);

            let client = reqwest::Client::new();

            tracing::info!(
                "Retrieving investigators since {} {}...",
                &last_update,
                last_id
            );

            let investigators: Vec<InvestigatorData> = match client
                .get("https://scistarter.org/staff/sync/investigators")
                .bearer_auth(env!("SYNC_TOKEN"))
                .query(&[("since", &last_update), ("last_id", &last_id.to_string())])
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
                            Ok(invs) => invs,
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

            let mut bookmark = (last_update.clone(), last_id);

            let got_investigators = investigators.len();
            tracing::info!(
                "Synchronization received {} investigators",
                got_investigators
            );

            for data in investigators {
                let entity_id: Ulid = match data.entity_ulid.parse() {
                    Ok(ulid) => ulid,
                    Err(err) => {
                        tracing::error!(
                            "Error parsing entity ULID {:?}: {}",
                            data.entity_ulid,
                            err
                        );
                        continue;
                    }
                };

                let mut investigator = ProjectInvestigator {
                    investigator_id: Ulid::new(),
                    entity_id,
                    name: data.name,
                    affiliation: data.affiliation,
                    sort_order: data.id,
                    orrery_id: Some(data.id.into()),
                };

                match investigator.synced_id(data.id.into()).await {
                    Ok(Some(held)) => investigator.investigator_id = held,
                    Ok(None) => {}
                    Err(err) => {
                        tracing::error!("Error finding investigator {}: {}", data.id, err);
                        continue;
                    }
                }

                if let Err(err) = investigator.store().await {
                    tracing::error!("Error saving investigator: {}", err);
                    continue;
                }

                let new_bookmark = (data.changed.unwrap_or(data.updated), data.id);
                if new_bookmark > bookmark {
                    bookmark = new_bookmark;
                }
            }

            misc::set("investigator-sync-bookmark-update", bookmark.0)
                .await
                .expect("Saving sync bookmark failed");

            misc::set("investigator-sync-bookmark-id", bookmark.1)
                .await
                .expect("Saving sync bookmark failed");

            if got_investigators == 500 {
                sleep(Duration::from_secs(60)).await;
            } else {
                sleep(Duration::from_secs(60 * 60)).await;
            }
        }
    }

    #[derive(Debug, serde::Deserialize)]
    struct EntityListEntryData {
        id: i32,
        #[allow(dead_code)]
        list_orrery_id: i32,
        priority: i32,
        when: String,
        entity_slug: String,
        note: String,
        link: String,
    }

    #[derive(Debug, serde::Deserialize)]
    struct EntityListData {
        id: i32,
        created: Option<String>,
        private: bool,
        owner_ulid: String,
        delegate_ulid: Option<String>,
        name: String,
        note: String,
        sidebar: String,
        slug: Option<String>,
        hide_identity_form: bool,
        image: Option<String>,
        entries: Vec<EntityListEntryData>,
    }

    #[tracing::instrument]
    pub async fn synchronize_entity_lists() -> Result<(), anyhow::Error> {
        use crate::entity_list::{EntityList, EntityListEntry};
        use common::shared::db;

        loop {
            let last_update = misc::get("entity-list-sync-bookmark-update")
                .await
                .expect("Retrieving sync bookmark failed")
                .unwrap_or_else(|| String::from("2000-01-01T00:00:00.0Z"));

            let last_id = misc::get("entity-list-sync-bookmark-id")
                .await
                .expect("Retrieving sync bookmark failed.")
                .unwrap_or(0);

            let client = reqwest::Client::new();

            tracing::info!(
                "Retrieving entity lists since {} {}...",
                &last_update,
                last_id
            );

            let lists: Vec<EntityListData> = match client
                .get("https://scistarter.org/staff/sync/entity_lists_with_entries")
                .bearer_auth(env!("SYNC_TOKEN"))
                .query(&[("since", &last_update), ("last_id", &last_id.to_string())])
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
                            Ok(lists) => lists,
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

            let mut bookmark = (last_update.clone(), last_id);

            let got_lists = lists.len();
            tracing::info!("Synchronization received {} entity lists", got_lists);

            for data in lists {
                let owner_id: Ulid = match data.owner_ulid.parse() {
                    Ok(ulid) => ulid,
                    Err(err) => {
                        tracing::error!("Error parsing owner ULID {:?}: {}", data.owner_ulid, err);
                        continue;
                    }
                };

                let delegate_id: Option<Ulid> =
                    data.delegate_ulid.as_deref().and_then(|s| s.parse().ok());

                // Check if we already have a mapping for this orrery ID
                let existing = sqlx::query_scalar!(
                    "SELECT list_id FROM entity_list_id_map WHERE orrery_id = ?",
                    data.id,
                )
                .fetch_optional(db())
                .await
                .ok()
                .flatten();

                let list_id: Ulid = if let Some(existing_id) = existing {
                    existing_id.parse().unwrap_or_else(|_| Ulid::new())
                } else {
                    Ulid::new()
                };

                let entity_list = EntityList {
                    list_id,
                    // An unknown creation date stays empty rather than
                    // becoming the current time. The bookmark below
                    // advances to the highest created_at seen, and
                    // orrery sorts its null dates first, so standing in
                    // "now" for them would push the bookmark past every
                    // real list and stall the sync permanently.
                    created_at: data.created.unwrap_or_default(),
                    private: data.private,
                    owner_id,
                    delegate_id,
                    name: data.name,
                    note: data.note,
                    sidebar: data.sidebar,
                    slug: data.slug,
                    hide_identity_form: data.hide_identity_form,
                    image: data.image.unwrap_or_default(),
                };

                if let Err(err) = entity_list.store().await {
                    tracing::error!("Error saving entity list: {}", err);
                    continue;
                }

                // Store orrery ID → hydra ULID mapping
                let list_id_str = list_id.to_string();
                sqlx::query!(
                    "INSERT OR REPLACE INTO entity_list_id_map (orrery_id, list_id) VALUES (?, ?)",
                    data.id,
                    list_id_str,
                )
                .execute(db())
                .await
                .ok();

                // Orrery sends the full entry set for every list it
                // returns, so anything already here that isn't in this
                // batch has been removed upstream.
                let previous_entries: Vec<String> = sqlx::query_scalar!(
                    "SELECT entry_id FROM entity_list_entries WHERE list_id = ?",
                    list_id_str,
                )
                .fetch_all(db())
                .await
                .unwrap_or_default();

                let mut current_entries = std::collections::HashSet::new();

                for entry_data in data.entries {
                    // Reusing the id orrery's entry mapped to last time
                    // is what keeps a re-sync from inserting a second
                    // copy of every entry.
                    let mapped = sqlx::query_scalar!(
                        "SELECT entry_id FROM entity_list_entry_id_map WHERE orrery_id = ?",
                        entry_data.id,
                    )
                    .fetch_optional(db())
                    .await
                    .ok()
                    .flatten();

                    let entry_id: Ulid = mapped
                        .and_then(|id| id.parse().ok())
                        .unwrap_or_else(Ulid::new);

                    let entry = EntityListEntry {
                        entry_id,
                        list_id,
                        priority: entry_data.priority,
                        added_at: entry_data.when,
                        entity_slug: entry_data.entity_slug,
                        note: entry_data.note,
                        link: entry_data.link,
                        // orrery's entity lists have no per-entry draft state,
                        // so everything it sends is on the page.
                        published: true,
                    };

                    if let Err(err) = entry.store().await {
                        tracing::error!("Error saving entity list entry: {}", err);
                        continue;
                    }

                    let entry_id_str = entry_id.to_string();
                    sqlx::query!(
                        "INSERT OR REPLACE INTO entity_list_entry_id_map (orrery_id, entry_id) VALUES (?, ?)",
                        entry_data.id,
                        entry_id_str,
                    )
                    .execute(db())
                    .await
                    .ok();

                    current_entries.insert(entry_id_str);
                }

                for stale in previous_entries
                    .into_iter()
                    .filter(|entry_id| !current_entries.contains(entry_id))
                {
                    match stale.parse::<Ulid>() {
                        Ok(entry_id) => {
                            if let Err(err) = EntityListEntry::delete(entry_id).await {
                                tracing::error!(
                                    "Error removing withdrawn entity list entry {}: {}",
                                    stale,
                                    err
                                );
                            }
                        }
                        Err(err) => {
                            tracing::error!("Unparsable entry id {} in list: {}", stale, err)
                        }
                    }
                }

                let new_bookmark = (entity_list.created_at.clone(), data.id);
                if new_bookmark > bookmark {
                    bookmark = new_bookmark;
                }
            }

            misc::set("entity-list-sync-bookmark-update", bookmark.0)
                .await
                .expect("Saving sync bookmark failed");

            misc::set("entity-list-sync-bookmark-id", bookmark.1)
                .await
                .expect("Saving sync bookmark failed");

            if got_lists == 500 {
                sleep(Duration::from_secs(60)).await;
            } else {
                sleep(Duration::from_secs(60 * 60)).await;
            }
        }
    }

    #[derive(Debug, serde::Deserialize)]
    struct GolinkRecordData {
        id: i32,
        when: String,
        slug: String,
        target: String,
        file: String,
        statemachine: String,
        transition: String,
        session_set_key: String,
        session_set_value: String,
    }

    #[derive(Debug, serde::Deserialize)]
    struct RegionIndexEntry {
        id: i64,
        name: String,
        digest: String,
    }

    #[derive(Debug, serde::Deserialize)]
    struct RegionShape {
        id: i64,
        name: String,
        digest: String,
        value: String,
    }

    /// Keep the region vocabulary and its polygons in step with orrery.
    ///
    /// Regions change perhaps once a year and run to about ten megabytes of
    /// geometry, so this reads an index of digests and fetches only the
    /// shapes that actually moved. When any of them does, every project's
    /// cached matches are suspect, so the whole cache is rebuilt -- a few
    /// seconds, against a change that rare.
    #[tracing::instrument]
    pub async fn synchronize_regions() -> Result<(), anyhow::Error> {
        loop {
            let client = reqwest::Client::new();

            tracing::info!("Retrieving region index...");

            let index: Vec<RegionIndexEntry> = match client
                .get("https://scistarter.org/staff/sync/regions")
                .bearer_auth(env!("SYNC_TOKEN"))
                .send()
                .await
            {
                Ok(response) => match response.error_for_status() {
                    Ok(resp) => match resp.text().await {
                        Ok(text) => match serde_json::from_str(&text) {
                            Ok(index) => index,
                            Err(e) => {
                                eprintln!("Region index JSON parsing error: {}", e);
                                eprintln!("Response body: {}", text);
                                sleep(Duration::from_secs(60)).await;
                                continue;
                            }
                        },
                        Err(e) => {
                            eprintln!("Failed to read region index body: {}", e);
                            sleep(Duration::from_secs(60)).await;
                            continue;
                        }
                    },
                    Err(e) => {
                        eprintln!("Region index HTTP error: {}", e);
                        sleep(Duration::from_secs(60)).await;
                        continue;
                    }
                },
                Err(e) => {
                    eprintln!("Region index request error: {}", e);
                    sleep(Duration::from_secs(60)).await;
                    continue;
                }
            };

            let mut moved = 0;

            // A change to the matching rule itself moves no polygon, so
            // nothing above would notice it. The rule the cache was last
            // built under is recorded alongside the bookmarks, and a
            // mismatch is as good a reason to rebuild as a moved boundary.
            let built_under: Option<String> = misc::get("region-match-rule").await.ok().flatten();
            let rule = crate::region::rule();

            if built_under.as_deref() != Some(rule.as_str()) {
                tracing::info!(
                    "Region matching rule is now {rule} (cache built under {built_under:?}); \
                     rebuilding project and event matches"
                );

                match crate::region::rebuild_all().await {
                    Ok(_) => {
                        if let Err(e) = misc::set("region-match-rule", rule).await {
                            eprintln!("Could not record the region matching rule: {}", e);
                        }
                    }
                    Err(e) => eprintln!("Region match rebuild failed: {}", e),
                }
            }

            for entry in index.iter() {
                match crate::region::digest_of(entry.id).await {
                    Ok(Some(held)) if held == entry.digest => continue,
                    Ok(_) => {}
                    Err(e) => {
                        eprintln!("Could not read held digest for region {}: {}", entry.id, e);
                        continue;
                    }
                }

                tracing::info!("Region {} ({}) has moved; fetching", entry.id, entry.name);

                let shape: RegionShape = match client
                    .get(format!(
                        "https://scistarter.org/staff/sync/regions/{}",
                        entry.id
                    ))
                    .bearer_auth(env!("SYNC_TOKEN"))
                    .send()
                    .await
                {
                    Ok(response) => match response.error_for_status() {
                        Ok(resp) => match resp.text().await {
                            Ok(text) => match serde_json::from_str(&text) {
                                Ok(shape) => shape,
                                Err(e) => {
                                    eprintln!("Region {} JSON parsing error: {}", entry.id, e);
                                    continue;
                                }
                            },
                            Err(e) => {
                                eprintln!("Failed to read region {} body: {}", entry.id, e);
                                continue;
                            }
                        },
                        Err(e) => {
                            eprintln!("Region {} HTTP error: {}", entry.id, e);
                            continue;
                        }
                    },
                    Err(e) => {
                        eprintln!("Region {} request error: {}", entry.id, e);
                        continue;
                    }
                };

                match crate::region::store(shape.id, &shape.name, &shape.digest, &shape.value).await
                {
                    Ok(true) => moved += 1,
                    Ok(false) => {}
                    Err(e) => eprintln!("Could not store region {}: {}", shape.id, e),
                }
            }

            let ids: Vec<i64> = index.iter().map(|entry| entry.id).collect();

            match crate::region::retain_only(&ids).await {
                Ok(0) => {}
                Ok(dropped) => {
                    tracing::info!("Dropped {} region(s) orrery no longer has", dropped);
                    moved += dropped;
                }
                Err(e) => eprintln!("Could not drop stale regions: {}", e),
            }

            if moved > 0 {
                tracing::info!(
                    "{} region(s) changed; rebuilding project and event matches",
                    moved
                );

                if let Err(e) = crate::region::rebuild_all().await {
                    eprintln!("Region match rebuild failed: {}", e);
                }
            }

            sleep(Duration::from_secs(60 * 60)).await;
        }
    }

    /// Keep every exchange orrery has in step with it: settings, people,
    /// prompted searches and squelches.
    ///
    /// Orrery is where exchanges are set up and moderated until the
    /// cutover, and there are only a handful, so the whole set is fetched
    /// each time and each one replaced; see `exchange::orrery` for what is
    /// kept from hydra's own copy. Exchanges orrery does not have are left
    /// alone.
    #[tracing::instrument]
    pub async fn synchronize_exchanges() -> Result<(), anyhow::Error> {
        use crate::exchange::orrery::{OrreryExchange, apply};

        loop {
            let client = reqwest::Client::new();

            tracing::info!("Retrieving exchanges...");

            let exchanges: Vec<OrreryExchange> = match client
                .get("https://scistarter.org/staff/sync/exchanges")
                .bearer_auth(env!("SYNC_TOKEN"))
                .send()
                .await
            {
                Ok(response) => match response.error_for_status() {
                    Ok(resp) => match resp.text().await {
                        Ok(text) => match serde_json::from_str(&text) {
                            Ok(exchanges) => exchanges,
                            Err(e) => {
                                eprintln!("Exchanges JSON parsing error: {}", e);
                                eprintln!("Response body: {}", text);
                                sleep(Duration::from_secs(60)).await;
                                continue;
                            }
                        },
                        Err(e) => {
                            eprintln!("Failed to read exchanges body: {}", e);
                            sleep(Duration::from_secs(60)).await;
                            continue;
                        }
                    },
                    Err(e) => {
                        eprintln!("Exchanges HTTP error: {}", e);
                        sleep(Duration::from_secs(60)).await;
                        continue;
                    }
                },
                Err(e) => {
                    eprintln!("Exchanges request error: {}", e);
                    sleep(Duration::from_secs(60)).await;
                    continue;
                }
            };

            for exchange in exchanges.iter() {
                if let Err(e) = apply(exchange).await {
                    eprintln!(
                        "Could not synchronize exchange {} ({}): {}",
                        exchange.id, exchange.name, e
                    );
                }
            }

            sleep(Duration::from_secs(60 * 60)).await;
        }
    }

    /// Keep the header search's featured pages as orrery has them.
    ///
    /// Until the cutover, staff keep the list in orrery's admin, and there
    /// are a few dozen, so the whole list is fetched each hour and replaces
    /// hydra's: a page taken off it there goes here too.
    #[tracing::instrument]
    pub async fn synchronize_featured_results() -> Result<(), anyhow::Error> {
        use crate::peering::LoadStorePeered;
        use crate::search::featured::{FeaturedResult, FeaturedResults};

        let client = reqwest::Client::new();
        loop {
            let fetched: Result<Vec<FeaturedResult>, anyhow::Error> = async {
                Ok(client
                    .get("https://scistarter.org/staff/sync/featured_results")
                    .bearer_auth(env!("SYNC_TOKEN"))
                    .send()
                    .await?
                    .error_for_status()?
                    .json()
                    .await?)
            }
            .await;

            match fetched {
                Ok(results) => {
                    let results = FeaturedResults::new(results);
                    if FeaturedResults::load(()).await.ok().as_ref() != Some(&results)
                        && let Err(e) = results.store().await
                    {
                        tracing::error!("Could not keep the featured results: {e:#}");
                    }
                }
                Err(e) => {
                    tracing::warn!("Could not fetch the featured results: {e:#}");
                    sleep(Duration::from_secs(5 * 60)).await;
                    continue;
                }
            }

            sleep(Duration::from_secs(60 * 60)).await;
        }
    }

    #[tracing::instrument]
    pub async fn synchronize_go_urls() -> Result<(), anyhow::Error> {
        use crate::gourl::GoUrl;
        use crate::peering::LoadStorePeered;

        loop {
            let last_update = misc::get("go-url-sync-bookmark-update")
                .await
                .expect("Retrieving sync bookmark failed")
                .unwrap_or_else(|| String::from("2000-01-01T00:00:00.0Z"));

            let last_id: i32 = misc::get("go-url-sync-bookmark-id")
                .await
                .expect("Retrieving sync bookmark failed")
                .unwrap_or(0);

            let client = reqwest::Client::new();

            tracing::info!("Retrieving go URLs since {} {}...", &last_update, last_id);

            let records: Vec<GolinkRecordData> = match client
                .get("https://scistarter.org/staff/sync/golink_records")
                .bearer_auth(env!("SYNC_TOKEN"))
                .query(&[("since", &last_update), ("last_id", &last_id.to_string())])
                .send()
                .await
            {
                Ok(response) => match response.error_for_status() {
                    Ok(resp) => match resp.text().await {
                        Ok(text) => match serde_json::from_str(&text) {
                            Ok(records) => records,
                            Err(e) => {
                                eprintln!("JSON parsing error: {}", e);
                                eprintln!("Response body: {}", text);
                                sleep(Duration::from_secs(60)).await;
                                continue;
                            }
                        },
                        Err(e) => {
                            eprintln!("Failed to read response body: {}", e);
                            sleep(Duration::from_secs(60)).await;
                            continue;
                        }
                    },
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

            let got_records = records.len();
            tracing::info!("Synchronization received {} go URLs", got_records);

            let mut bookmark = (last_update.clone(), last_id);

            for data in records {
                // Prefer target; fall back to file if target is empty. Skip
                // entries with no usable destination — orrery has some legacy
                // rows with neither populated.
                let target_url = if !data.target.is_empty() {
                    data.target
                } else if !data.file.is_empty() {
                    data.file
                } else {
                    tracing::warn!("Skipping go URL {} with no target or file", data.slug);
                    continue;
                };

                let go_url = GoUrl {
                    slug: data.slug.clone(),
                    url_type: crate::gourl::GoUrlType::Redirect { target_url },
                    statemachine: data.statemachine,
                    transition: data.transition,
                    session_set_key: data.session_set_key,
                    session_set_value: data.session_set_value,
                };
                if let Err(err) = go_url.store().await {
                    tracing::error!("Error saving go URL {}: {}", data.slug, err);
                    continue;
                }

                let new_bookmark = (data.when, data.id);
                if new_bookmark > bookmark {
                    bookmark = new_bookmark;
                }
            }

            misc::set("go-url-sync-bookmark-update", bookmark.0)
                .await
                .expect("Saving sync bookmark failed");

            misc::set("go-url-sync-bookmark-id", bookmark.1)
                .await
                .expect("Saving sync bookmark failed");

            if got_records == 500 {
                sleep(Duration::from_secs(60)).await;
            } else {
                sleep(Duration::from_secs(60 * 60)).await;
            }
        }
    }

    /// Each midnight UTC, marks the projects and events that have ended as
    /// expired. One instance is elected to do it; a failed night is logged
    /// and the task carries on to the next.
    #[tracing::instrument]
    pub async fn update_expired_statuses() {
        use jiff::Timestamp;

        loop {
            let wait = until_next_utc_midnight(Timestamp::now()).unwrap_or_else(|err| {
                tracing::error!("Expired-status task: unable to find the next midnight: {err:#}");
                Duration::from_secs(60 * 60)
            });
            sleep(wait).await;

            if let Err(err) = expire_statuses(Timestamp::now()).await {
                tracing::error!("Expired-status task: {err:#}");
            }
        }
    }

    fn until_next_utc_midnight(now: jiff::Timestamp) -> Result<Duration, anyhow::Error> {
        use jiff::tz::TimeZone;

        let tomorrow = now.to_zoned(TimeZone::UTC).date().tomorrow()?;
        let midnight_tomorrow = tomorrow.at(0, 0, 0, 0).to_zoned(TimeZone::UTC)?;
        Ok(Duration::from_secs(
            (midnight_tomorrow.timestamp() - now).total(jiff::Unit::Second)? as u64,
        ))
    }

    async fn expire_statuses(execution_time: jiff::Timestamp) -> Result<(), anyhow::Error> {
        use crate::event::{EventStatus, field::EventField};
        use crate::peering::LoadStorePeered;
        use crate::project::{ProjectStatus, field::ProjectField};
        use common::{
            elect,
            shared::{db, nats},
        };
        use jiff::tz::TimeZone;
        use std::time::Duration as StdDuration;

        let today_str = execution_time.to_zoned(TimeZone::UTC).date().to_string();
        let instance_id = ulid::Ulid::new().to_string();

        // Use elect function to determine if we should run the task
        let elected = elect::elect_instance(
            "TASK_CLAIMS",
            &format!("expired-status-{today_str}"),
            &instance_id,
            StdDuration::from_secs(25 * 60 * 60), // 25 hours to handle timezone edge cases
        )
        .await?;

        if elected {
            tracing::info!("Elected to run expired status task for {}", today_str);

            // Publish notification that this instance is running the task
            let notification = format!("running:{}:{}", instance_id, today_str);
            if let Err(err) = nats()
                .publish(
                    "frontend.tasks.expired-status.status",
                    notification.into_bytes().into(),
                )
                .await
            {
                tracing::warn!("Failed to publish task notification: {}", err);
            }

            let now_str = execution_time.to_string();

            // Find and update expired projects using ProjectField and peering
            let expired_projects = sqlx::query!(
                r#"SELECT project_id FROM projects 
                       WHERE status IN ('Active', 'Periodically Active') 
                       AND end IS NOT NULL 
                       AND end < ?"#,
                now_str
            )
            .fetch_all(db())
            .await?;

            let mut projects_updated = 0;
            for project in expired_projects {
                let project_id: ulid::Ulid = project.project_id.parse()?;
                let status_field = ProjectField {
                    project_id,
                    field: crate::project::field::ProjectFieldValue::Status(ProjectStatus::Expired),
                    source: None,
                };

                // Use the peering system to update the status
                if let Err(err) = status_field.store().await {
                    tracing::error!("Failed to update project {} status: {}", project_id, err);
                } else {
                    projects_updated += 1;
                }
            }

            // Find and update expired events using EventField and peering
            let expired_events = sqlx::query!(
                r#"SELECT DISTINCT e.event_id 
                       FROM events e
                       INNER JOIN event_instances ei ON e.event_id = ei.event_id
                       WHERE e.status = 'Active'
                       GROUP BY e.event_id
                       HAVING MAX(ei.end) < ?"#,
                now_str
            )
            .fetch_all(db())
            .await?;

            let mut events_updated = 0;
            for event in expired_events {
                let event_id: ulid::Ulid = event
                    .event_id
                    .ok_or_else(|| anyhow::anyhow!("Event has no event_id"))?
                    .parse()?;
                let status_field = EventField {
                    event_id,
                    field: crate::event::field::EventFieldValue::Status(EventStatus::Expired),
                };

                // Use the peering system to update the status
                if let Err(err) = status_field.store().await {
                    tracing::error!("Failed to update event {} status: {}", event_id, err);
                } else {
                    events_updated += 1;
                }
            }

            tracing::info!(
                "Updated {} projects and {} events to expired status for {}",
                projects_updated,
                events_updated,
                today_str
            );

            // Publish completion notification
            let completion = format!(
                "completed:{}:{}:projects={}:events={}",
                instance_id, today_str, projects_updated, events_updated
            );
            if let Err(err) = nats()
                .publish(
                    "frontend.tasks.expired-status.status",
                    completion.into_bytes().into(),
                )
                .await
            {
                tracing::warn!("Failed to publish completion notification: {}", err);
            }
        } else {
            tracing::debug!("Not elected to run expired status task for {}", today_str);
        }
        Ok(())
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use assert2::check;

        /// Orrery's choice rows say when a value was deprecated, as Django
        /// writes a timestamp, or nothing, before core 0299 adds it.
        #[test]
        fn a_choice_is_read_with_or_without_its_deprecation() {
            let rows: Vec<ChoiceData> = serde_json::from_str(
                r#"[
                    {"list": "Event type", "id": 205, "name": "Webinar", "position": 24,
                     "facet": "format", "deprecated": "2026-11-23T18:04:05.123456+00:00"},
                    {"list": "Event type", "id": 187, "name": "BioBlitz", "position": 1,
                     "facet": "format", "deprecated": null},
                    {"list": "Topic", "id": 3, "name": "Birds", "position": 0}
                ]"#,
            )
            .unwrap();

            check!(
                rows[0].deprecated
                    == Some("2026-11-23T18:04:05.123456Z".parse::<Timestamp>().unwrap())
            );
            check!(rows[1].deprecated.is_none());
            check!(rows[2].deprecated.is_none());
        }

        /// An event's projects come in the order they were picked, each once;
        /// "" is none, and a feed that predates them doesn't send them.
        #[test]
        fn an_events_projects_are_read_in_their_order() {
            let (a, b) = ("01ARZ3NDEKTSV4RRFFQ69G5FAV", "01BX5ZZKBKACTAV9WEVGEMMVRZ");
            check!(
                synced_projects(&format!("{b}, {a},{b},not-one"))
                    == [b.parse::<Ulid>().unwrap(), a.parse().unwrap()]
            );
            check!(synced_projects("").is_empty());

            let sent: EventData =
                serde_json::from_str(&format!(r#"{{"projects": "{a}"}}"#)).unwrap();
            check!(sent.projects.as_deref() == Some(a));
            let older: EventData = serde_json::from_str("{}").unwrap();
            check!(older.projects == None);
        }

        #[test]
        fn every_date_slot_is_synchronized_in_date_order() {
            let at = |s: &str| Some(s.parse::<Timestamp>().unwrap());
            let mut slots = [(None, None); 20];
            slots[0] = (at("2027-03-05T18:00:00Z"), at("2027-03-05T20:00:00Z"));
            // A start with no end, saved before orrery asked for ends.
            slots[3] = (at("2027-03-01T18:00:00Z"), None);
            // An end with no start can't be a date.
            slots[7] = (None, at("2027-03-09T18:00:00Z"));
            // An end before its start is kept as it was saved.
            slots[19] = (at("2027-03-12T18:00:00Z"), at("2027-03-12T17:00:00Z"));

            let instances = event_instances("Bugs at dusk", slots);
            let pairs = instances
                .iter()
                .map(|i| (i.begin.to_string(), i.end.to_string()))
                .collect::<Vec<_>>();
            check!(
                pairs
                    == [
                        (
                            "2027-03-01T18:00:00Z".to_string(),
                            "2027-03-01T18:00:00Z".to_string()
                        ),
                        (
                            "2027-03-05T18:00:00Z".to_string(),
                            "2027-03-05T20:00:00Z".to_string()
                        ),
                        (
                            "2027-03-12T18:00:00Z".to_string(),
                            "2027-03-12T17:00:00Z".to_string()
                        ),
                    ]
            );
        }

        #[test]
        fn orrery_authority_names_become_protected_fields() {
            let fields = protected_field_sources(
                "name,contact_email,manager_name,contact_is_manager,last_editor,form,regions",
            );

            check!(
                fields.as_ref()
                    == [
                        (ProjectFieldType::Name, FieldSource::Form),
                        (ProjectFieldType::Contacts, FieldSource::Form),
                        (ProjectFieldType::ProjectLastEditor, FieldSource::Form),
                        (ProjectFieldType::Regions, FieldSource::Form),
                    ]
            );
        }

        #[test]
        fn no_authority_protects_nothing() {
            check!(protected_field_sources("").is_empty());
        }

        #[test]
        fn bookmarks_order_by_time_not_by_text() {
            // As text, the whole second sorts after the fraction of it.
            let whole = bookmark_time(Some(String::from("2026-10-27T15:34:12Z")));
            let later = bookmark_time(Some(String::from("2026-10-27T15:34:12.5Z")));

            check!(later > whole);
        }

        #[test]
        fn a_missing_or_unreadable_bookmark_starts_at_the_beginning() {
            let beginning: Timestamp = "2000-01-01T00:00:00Z".parse().unwrap();

            check!(bookmark_time(None) == beginning);
            check!(bookmark_time(Some(String::from("garbage"))) == beginning);
        }
    }
}
