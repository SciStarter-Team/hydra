use assert2::check;
use ulid::Ulid;

use super::*;

fn revision(page_type: PageType) -> Revision {
    Revision {
        revision_id: Ulid::new(),
        page_id: Ulid::new(),
        title: "Library kits".to_string(),
        description: "Borrow a citizen science kit from your library.".to_string(),
        image: Some("/-uploaded/kit.png".to_string()),
        image_alt: Some("A kit on a library shelf".to_string()),
        page_type,
        indexable: true,
        author: None,
        html: String::new(),
        text: String::new(),
        css: String::new(),
        conditions: Default::default(),
        saved_by: Some(Ulid::new()),
        via: "Claude".to_string(),
        note: None,
    }
}

fn described<'a>(
    revision: &'a Revision,
    crumbs: &'a [Crumb],
    questions: &'a [Question],
    published: Option<&'a TimeString>,
) -> Value {
    json_ld(&Described {
        revision,
        url: "https://scistarter.org/library-kits",
        language: "en",
        image: Some("https://scistarter.org/-uploaded/kit.png"),
        published,
        crumbs,
        questions,
    })
}

fn node<'a>(graph: &'a Value, kind: &str) -> &'a Value {
    graph["@graph"]
        .as_array()
        .unwrap()
        .iter()
        .find(|node| node["@type"] == kind)
        .unwrap_or_else(|| panic!("no {kind} in {graph}"))
}

#[test]
fn every_page_type_has_a_name_it_is_read_back_by() {
    use strum::IntoEnumIterator;

    for page_type in PageType::iter() {
        check!(page_type.name().parse::<PageType>() == Ok(page_type));
        check!(serde_json::to_value(page_type).unwrap() == page_type.name());
    }
}

#[test]
fn a_page_is_described_within_the_site_by_scistarter() {
    let revision = revision(PageType::CollectionPage);
    let crumbs = vec![
        Crumb {
            name: "Home".into(),
            url: "https://scistarter.org/".into(),
        },
        Crumb {
            name: "Library kits".into(),
            url: "https://scistarter.org/library-kits".into(),
        },
    ];
    let published = TimeString::now();
    let graph = described(&revision, &crumbs, &[], Some(&published));

    let page = node(&graph, "CollectionPage");
    check!(page["name"] == "Library kits");
    check!(page["publisher"]["@id"] == crate::organization::ID);
    check!(page["isPartOf"]["@id"] == node(&graph, "WebSite")["@id"]);
    check!(page["primaryImageOfPage"]["caption"] == "A kit on a library shelf");
    check!(page["datePublished"] == published.to_string());
    check!(node(&graph, "Organization")["@id"] == crate::organization::ID);

    let trail = node(&graph, "BreadcrumbList");
    check!(trail["itemListElement"][1]["position"] == 2);
    check!(trail["itemListElement"][1]["name"] == "Library kits");
}

#[test]
fn an_article_names_its_author_or_else_scistarter() {
    let mut article = revision(PageType::Article);
    let graph = described(&article, &[], &[], None);
    check!(node(&graph, "Article")["author"]["@id"] == crate::organization::ID);
    check!(node(&graph, "Article")["mainEntityOfPage"]["@id"] == node(&graph, "WebPage")["@id"]);

    article.author = Some("Darlene Cavalier".into());
    let graph = described(&article, &[], &[], None);
    check!(node(&graph, "Article")["author"]["name"] == "Darlene Cavalier");
}

#[test]
fn an_faq_page_names_its_questions() {
    let questions = questions(
        r#"<h1>FAQ</h1>
           <details><summary>Is it free?</summary><p>Yes, <b>always</b>.</p></details>
           <details><summary>Who can join?</summary>Anyone.</details>
           <details><summary>Empty?</summary></details>"#,
    );

    check!(
        questions
            == vec![
                Question {
                    question: "Is it free?".into(),
                    answer: "Yes, always.".into(),
                },
                Question {
                    question: "Who can join?".into(),
                    answer: "Anyone.".into(),
                },
            ]
    );

    let revision = revision(PageType::FaqPage);
    let graph = described(&revision, &[], &questions, None);
    let page = node(&graph, "FAQPage");
    check!(page["mainEntity"][0]["name"] == "Is it free?");
    check!(page["mainEntity"][0]["acceptedAnswer"]["text"] == "Yes, always.");
}

#[test]
fn the_markdown_reads_with_full_addresses() {
    let revision = revision(PageType::WebPage);

    let page = markdown(
        &revision,
        r#"<h1>Library kits</h1><p>See <a href="/finder">the finder</a>.</p><img src="/-uploaded/kit.png" alt="A kit">"#,
        "https://scistarter.org/library-kits",
    )
    .unwrap();

    check!(page.starts_with("# Library kits\n"));
    check!(page.matches("# Library kits").count() == 1);
    check!(page.contains(&format!("({}/finder)", site())));
    check!(page.contains(&format!("{}/-uploaded/kit.png", site())));
    check!(page.contains("From SciStarter, at <https://scistarter.org/library-kits>"));
}

#[test]
fn a_page_without_a_heading_is_given_its_title() {
    let page = markdown(&revision(PageType::WebPage), "<p>Hello</p>", "https://x").unwrap();

    check!(page.starts_with("# Library kits\n\nHello\n"));
}
