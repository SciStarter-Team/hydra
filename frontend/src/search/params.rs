//! A Project Finder search as its address spells it, which is how orrery's
//! finder spells it (its `FinderParams`), so that a link to either server's
//! finder reads the same here. Choices are written as hydra's slugs
//! ([`FinderQuery::params`]) and read as a slug, an orrery id or an exact
//! name ([`ChoiceValue::addressed`]).

use url::form_urlencoded;

use crate::{
    audience::AgeBands,
    choice::{ChoiceList, ChoiceLists, ChoiceValue},
    geocode::us_states,
};

use super::{
    inferred::Inferred,
    link::choice_param,
    query::{Filter, FinderQuery, Sort, Within, coordinate},
};

/// What a Project Finder address asks for.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FinderParams {
    pairs: Vec<(String, String)>,
}

impl FinderParams {
    /// The parameters of the query string `query`.
    pub fn parse(query: &str) -> FinderParams {
        FinderParams {
            pairs: form_urlencoded::parse(query.as_bytes())
                .into_owned()
                .collect(),
        }
    }

    /// Every value given for `name`, in order.
    pub fn all<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a str> + 'a {
        self.pairs
            .iter()
            .filter(move |(given, _)| given == name)
            .map(|(_, value)| value.as_str())
    }

    /// The last value given for `name`, trimmed.
    pub fn last<'a>(&'a self, name: &'a str) -> Option<&'a str> {
        self.all(name).last().map(str::trim)
    }

    /// The text given for `name`, or "".
    fn text(&self, name: &str) -> String {
        self.last(name).unwrap_or_default().to_owned()
    }

    /// A yes-or-no that defaults to yes: a form's checkbox follows a hidden
    /// `false`, so it says `true` last when it's ticked, and the last word
    /// counts.
    fn flag(&self, name: &str) -> bool {
        self.last(name).is_none_or(|value| value != "false")
    }

    /// The page asked for, counting from 1.
    pub fn page(&self) -> u32 {
        self.last("page")
            .and_then(|page| page.parse::<u32>().ok())
            .unwrap_or(1)
            .max(1)
    }

    /// Whether the visitor came asking for what's near them (`near=me`),
    /// which the page asks their device for.
    pub fn near_me(&self) -> bool {
        self.last("near") == Some("me")
    }

    /// Where the visitor came from, when the page links back there.
    pub fn back(&self) -> String {
        self.text("back")
    }

    /// The words of the search read before, which the Project Finder's form
    /// carries with its reading ([`crate::search::inferred::to_read`]).
    pub fn read_as(&self) -> String {
        self.text("read_as")
    }

    /// The US states named (`state`), by code or name, as their codes, each
    /// once; what isn't a state is left out.
    fn states(&self) -> Vec<&'static str> {
        let mut states: Vec<&'static str> = Vec::new();
        for state in self.all("state").filter_map(us_states::state_code) {
            if !states.contains(&state) {
                states.push(state);
            }
        }
        states
    }

    /// Whether the Project Finder's form sent the search, asking for its
    /// words to be read for filters ([`crate::search::inferred`]).
    pub fn infer(&self) -> bool {
        self.last("infer").is_some_and(|infer| !infer.is_empty())
    }

    /// The slugs of the values given of `list`. A value that names nothing
    /// is kept as given, and so matches nothing, as orrery's search finds
    /// nothing for a value it doesn't know. A retired audience ("Adults",
    /// "Families") is the age bands it stood for ([`AgeBands::as_meant`]),
    /// in either finder.
    pub fn choices(&self, list: ChoiceList, lists: &ChoiceLists) -> Vec<String> {
        let values = lists.get(list);
        let mut slugs: Vec<String> = Vec::new();
        for given in self
            .all(choice_param(list))
            .map(str::trim)
            .filter(|given| !given.is_empty())
        {
            let slug = ChoiceValue::addressed(values, given)
                .map_or_else(|| given.to_owned(), |value| value.slug.clone());
            if !slugs.contains(&slug) {
                slugs.push(slug);
            }
        }
        match list {
            ChoiceList::Audience => AgeBands::of(values).as_meant(&slugs),
            _ => slugs,
        }
    }

    /// The search asked for, its choices read against `lists`. Empty and
    /// unknown filter numbers are ignored: the form's "Anywhere" gives an
    /// empty one, and old links may carry numbers since retired. A retired
    /// value is read as it's meant ([`FinderQuery::as_meant`]). What the
    /// address says was read from the words (`typed`, `inferred`) is what
    /// the search still has of it ([`Inferred::kept`]).
    pub fn query(&self, lists: &ChoiceLists) -> FinderQuery {
        let mut filters: Vec<Filter> = Vec::new();
        for filter in self
            .all("filters")
            .filter_map(|code| code.trim().parse::<i32>().ok())
            .filter_map(Filter::from_code)
        {
            if !filters.contains(&filter) {
                filters.push(filter);
            }
        }

        let mut query = FinderQuery {
            states: self.states(),
            within: Within::from_param(self.last("within").unwrap_or_default()),
            phrase: self.text("phrase"),
            location: self.text("location"),
            longitude: coordinate(self.last("longitude")),
            latitude: coordinate(self.last("latitude")),
            activity: self.choices(ChoiceList::Activity, lists),
            topic: self.choices(ChoiceList::Topic, lists),
            audience: self.choices(ChoiceList::Audience, lists),
            filters,
            sort: Sort::from_param(self.last("ordering").unwrap_or_default()),
            tag: self.text("tag"),
            sdg: self.text("SDG"),
            events: self.flag("events"),
            projects: self.flag("projects"),
            active: self.flag("active"),
            ..FinderQuery::default()
        }
        .as_meant(lists);
        query.inferred = Inferred::from_params(&self.text("typed"), self.all("inferred"), lists)
            .map(|inferred| inferred.kept(&query));
        query
    }

    /// The search, for the Project Finder's own page, where nearness is an
    /// order of its own ([`FinderQuery::place_is_a_sort`]): in the order
    /// asked for, or, when none is, best match, which is the page's usual
    /// order ([`FinderQuery::usual_sort`]) once the place is known: it's
    /// nearest first for a search near a place with no words, and a place
    /// named only by the location is found after this. The `/p/finder` JSON
    /// keeps newest first as its usual order, as orrery's does.
    pub fn page_query(&self, lists: &ChoiceLists) -> FinderQuery {
        let mut query = FinderQuery {
            place_is_a_sort: true,
            ..self.query(lists)
        };
        if self.last("ordering").is_none_or(str::is_empty) {
            query.sort = Sort::Phrase;
        }
        query
    }
}

#[cfg(test)]
mod tests {
    use assert2::check;

    use super::*;

    /// An old link's "Adults" or "Families", by slug or by orrery's id,
    /// asks for the age bands it stood for.
    #[test]
    fn a_retired_audience_asks_for_the_ages_it_stood_for() {
        let lists = ChoiceLists::of(crate::audience::tests::audience_values());
        let from_18 = ["ages-18-24", "ages-25-34", "ages-35-64", "ages-65"];
        for address in ["audience=adults", "audience=116", "audience=Adults"] {
            check!(FinderParams::parse(address).choices(ChoiceList::Audience, &lists) == from_18);
        }
        check!(
            FinderParams::parse("audience=ages-25-34&audience=adults")
                .choices(ChoiceList::Audience, &lists)
                == ["ages-25-34", "ages-18-24", "ages-35-64", "ages-65"]
        );
        check!(
            FinderParams::parse("audience=families")
                .choices(ChoiceList::Audience, &lists)
                .len()
                == 7
        );
        check!(
            FinderParams::parse("audience=ages-6-9").choices(ChoiceList::Audience, &lists)
                == ["ages-6-9"]
        );
    }

    fn lists() -> ChoiceLists {
        ChoiceLists::of([ChoiceValue {
            list: ChoiceList::Topic,
            slug: "ocean".into(),
            name: "Ocean, Water, Marine & Terrestrial".into(),
            position: 1,
            orrery_id: Some(12),
            deprecated: None,
            age_from: None,
            audience_kind: None,
            other: false,
        }])
    }

    #[test]
    fn a_query_reads_back_from_the_address_it_writes() {
        let query = FinderQuery {
            phrase: "rain gauge".into(),
            topic: vec!["ocean".into()],
            filters: vec![Filter::Affiliate, Filter::Online],
            sort: Sort::Created,
            within: Some(Within::Miles25),
            events: false,
            active: false,
            tag: "birds".into(),
            sdg: "SDG_13".into(),
            ..FinderQuery::default()
        };
        let address = super::super::view::address("", &query.params());
        let read = FinderParams::parse(address.trim_start_matches('?')).query(&lists());
        check!(read == query);
    }

    /// The page lists a search with words by best match unless asked
    /// otherwise, and says so in its address only when it's asked
    /// otherwise.
    #[test]
    fn the_page_lists_the_best_matches_first_unless_asked_otherwise() {
        let best = FinderParams::parse("phrase=bird").page_query(&lists());
        check!(best.sort == Sort::Phrase);
        check!(best.params() == [("phrase", "bird".to_owned())]);

        let newest = FinderParams::parse("phrase=bird&ordering=-updated").page_query(&lists());
        check!(newest.sort == Sort::UpdatedDescending);
        check!(
            newest
                .params()
                .contains(&("ordering", "-updated".to_owned()))
        );

        let unworded = FinderParams::parse("ordering=phrase").page_query(&lists());
        check!(unworded.sort_meant() == Sort::UpdatedDescending);
        check!(unworded.params().is_empty());
        check!(
            FinderParams::parse("").page_query(&lists()).sort_meant() == Sort::UpdatedDescending
        );

        // Near a place, with no words, nearest first is usual; a place
        // named only by the location is found later, and is meant all the
        // same.
        let near = FinderParams::parse("latitude=35.78&longitude=-78.64").page_query(&lists());
        check!(near.sort_meant() == Sort::Nearest);
        check!(!near.params().iter().any(|(name, _)| *name == "ordering"));
        let mut named = FinderParams::parse("location=Raleigh").page_query(&lists());
        named.latitude = Some(35.78);
        named.longitude = Some(-78.64);
        check!(named.sort_meant() == Sort::Nearest);
        check!(!named.params().iter().any(|(name, _)| *name == "ordering"));
        let nearest = FinderParams::parse("phrase=bird&location=Raleigh&ordering=nearest")
            .page_query(&lists());
        check!(nearest.sort == Sort::Nearest);

        // The JSON's usual order is the newest first, words or not.
        check!(FinderParams::parse("phrase=bird").query(&lists()).sort == Sort::UpdatedDescending);
    }

    #[test]
    fn a_choice_is_read_by_slug_orrery_id_or_name() {
        for given in ["ocean", "12", "Ocean, Water, Marine & Terrestrial"] {
            let address = format!("topic={}", urlencoding::encode(given));
            check!(FinderParams::parse(&address).query(&lists()).topic == ["ocean"]);
        }
        check!(FinderParams::parse("topic=99").query(&lists()).topic == ["99"]);
    }

    #[test]
    fn a_checkbox_says_true_last_when_ticked() {
        check!(
            FinderParams::parse("events=false&events=true")
                .query(&lists())
                .events
        );
        check!(!FinderParams::parse("events=false").query(&lists()).events);
        check!(FinderParams::parse("").query(&lists()).events);
    }

    #[test]
    fn empty_and_unknown_filters_are_ignored() {
        let query = FinderQuery {
            filters: vec![Filter::WithinUsa],
            ..FinderQuery::default()
        };
        check!(
            FinderParams::parse("filters=&filters=6&filters=42&filters=x").query(&lists()) == query
        );
    }

    #[test]
    fn the_page_and_the_visitors_requests_are_read() {
        let params = FinderParams::parse("page=3&near=me&back=philly");
        check!(params.page() == 3);
        check!(params.near_me());
        check!(params.back() == "philly");
        check!(FinderParams::parse("page=0").page() == 1);
    }

    /// A link that still asks for the retired activity "Exclusively
    /// virtual", by orrery's id or by slug, asks for the Virtual filter.
    #[test]
    fn the_retired_virtual_activity_is_the_virtual_filter() {
        let activity = |slug: &str, name: &str, id: i64| ChoiceValue {
            list: ChoiceList::Activity,
            slug: slug.into(),
            name: name.into(),
            position: id,
            orrery_id: Some(id),
            deprecated: None,
            age_from: None,
            audience_kind: None,
            other: false,
        };
        let lists = ChoiceLists::of([
            activity("exclusively-online", "Exclusively virtual", 34),
            activity("on-a-hike", "On a hike", 40),
        ]);
        for address in [
            "activity=34&activity=40",
            "activity=exclusively-online&activity=on-a-hike",
            "activity=34&filters=1&activity=40",
        ] {
            let query = FinderParams::parse(address).query(&lists);
            check!(query.activity == ["on-a-hike"], "{address}");
            check!(query.filters == [Filter::Online], "{address}");
        }
    }
}
