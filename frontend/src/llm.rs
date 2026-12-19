//! Language models, through Amazon Bedrock ([`engine`]), as orrery uses
//! them (`src/bedrock.rs` there). A debug build asks no model, and costs
//! nothing.
//!
//! Each use of a model is a [`Feature`], with its own model, time limit and
//! caps: on what a day's asks may cost in all, and, for some, on how often
//! one asker may ask ([`spending`]). They're soft limits against runaway
//! spending, not accounts; the account's own billing alarm is behind them.

pub mod engine;
pub mod form;
pub mod spending;
pub mod transcript;

use std::time::Duration;

/// Which model a feature asks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Model {
    /// The one the deployment configures (`BEDROCK_MODEL_ID`).
    Configured,

    /// Claude Haiku 5.5, Bedrock's cross-region profile: quick and cheap,
    /// for reading short text into a few fields.
    Haiku,
}

impl Model {
    pub fn id(self) -> &'static str {
        match self {
            Model::Configured => env!("BEDROCK_MODEL_ID"),
            Model::Haiku => "global.anthropic.claude-haiku-5-5",
        }
    }
}

/// One use of a model, and its limits.
#[derive(Debug)]
pub struct Feature {
    /// What its spending is counted under, on every instance.
    pub name: &'static str,
    pub model: Model,

    /// The longest an answer is waited for.
    pub timeout: Duration,

    /// The most an answer may come to, in tokens, whatever thinking the
    /// model does first included.
    pub max_output_tokens: i32,

    /// What a day's asks may come to, in weighted tokens
    /// ([`spending::weighted`]), across all instances.
    pub daily_budget: i64,

    /// How many times a day one asker may ask, when that's capped.
    pub daily_asks: Option<u32>,

    /// How much the model thinks before it answers.
    pub thinking: Thinking,
}

/// How much a model thinks before it answers a [`Feature`]'s question, as
/// orrery's `bedrock::Thinking`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Thinking {
    /// As the model does unasked; with a form, not at all, since it must
    /// fill the form in straight away ([`form`]).
    Unasked,

    /// A little, as it sees fit (adaptive thinking at low effort), before it
    /// fills in a form it's offered: for a judgement a snap answer gets
    /// wrong.
    Low,
}

/// The concierge's conversations ([`crate::concierge`]). At Haiku's prices
/// the budget bounds a day to some $3–4. How often a visitor may ask is
/// bounded by the concierge's rate limits and per-conversation caps.
pub const CONCIERGE: Feature = Feature {
    name: "concierge",
    model: Model::Configured,
    timeout: Duration::from_secs(25),
    max_output_tokens: 600,
    daily_budget: 2_000_000,
    daily_asks: None,
    thinking: Thinking::Unasked,
};

/// Rewriting a project's or event's description, for someone signed in
/// ([`crate::rewrite`]).
pub const REWRITE: Feature = Feature {
    name: "rewrite",
    model: Model::Configured,
    timeout: Duration::from_secs(25),
    max_output_tokens: 8_000,
    daily_budget: 1_000_000,
    daily_asks: Some(30),
    thinking: Thinking::Unasked,
};

/// Reading the Project Finder's filters from the words of a search, for
/// anyone ([`crate::search::inferred`]). A search is about 1,500 tokens of
/// question and 100 of answer, so a day's budget is about 2,500 searches,
/// some $0.60 at Haiku 5.5's prices. What's been read is kept, and reading
/// it again costs nothing and isn't counted. Orrery's limits.
pub const FINDER_FILTERS: Feature = Feature {
    name: "finder filters",
    model: Model::Haiku,
    // The search waits for it: past this, it goes ahead without.
    timeout: Duration::from_secs(5),
    max_output_tokens: 500,
    daily_budget: 5_000_000,
    daily_asks: Some(200),
    thinking: Thinking::Unasked,
};

/// Judging whether what a finder's search found only through descriptions
/// is about what was searched for, for anyone ([`crate::search::relevance`]).
/// It's asked about 5 candidates at a time, all of a search's at once: each
/// ask is about 1,500 tokens of question and 450 of answer, thinking
/// included (measured by orrery, Dec 18 2026). A search with the most to
/// judge, 100, is 20 asks, some 30,000 tokens of question and 9,000 of
/// answer, under a cent at Haiku 5.5's prices, so a day's budget is about
/// 400 such searches, some $3, and one asker's asks about 50. Verdicts are
/// kept, and a search judged before costs nothing. Orrery's limits.
pub const FINDER_RELEVANCE: Feature = Feature {
    name: "finder relevance",
    model: Model::Haiku,
    // The search waits for less (`relevance::WAIT`); what comes after it
    // is kept for the next search.
    timeout: Duration::from_secs(20),
    max_output_tokens: 4_000,
    daily_budget: 30_000_000,
    daily_asks: Some(1_000),
    thinking: Thinking::Low,
};
