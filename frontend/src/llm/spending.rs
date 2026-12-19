//! What each [`Feature`] has spent today (UTC), and whether there's room
//! for more: its weighted tokens against its daily budget, and each asker's
//! asks against its cap. The counts are kept in memory, from when an
//! instance started, and the instances tell each other what they count
//! ([`Spending`]), so a limit holds across them all, as nearly as signals
//! that may be lost allow.

use std::{
    collections::HashMap,
    net::{IpAddr, Ipv6Addr},
    sync::{LazyLock, Mutex, MutexGuard},
};

use anyhow::Error;
use async_nats::Message;
use serde::{Deserialize, Serialize};
use ulid::Ulid;

use super::{Feature, engine::TurnUsage};
use crate::peering::LoadStorePeered;

/// How many times the price of a token of question a token of answer is.
const OUTPUT_WEIGHT: i64 = 5;

/// What `usage` comes to, in weighted tokens: a token of answer counting
/// as [`OUTPUT_WEIGHT`] of question, as Bedrock prices them.
pub fn weighted(usage: &TurnUsage) -> i64 {
    usage.input_tokens + OUTPUT_WEIGHT * usage.output_tokens
}

/// Today, as days since the epoch (UTC).
pub fn today_key() -> u32 {
    (jiff::Timestamp::now().as_second() / 86_400) as u32
}

/// Who is asking, for a feature's cap on how often one asker may.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Asker {
    /// Someone signed in, by their account.
    Person(Ulid),

    /// Someone not signed in, by the address they asked from.
    Address(String),
}

impl Asker {
    /// Who asked: the account `person` when someone is signed in, else the
    /// address the request came from (`RealIp`, which Cloudflare reports).
    /// An IPv6 address counts by its network (its first 64 bits), which
    /// one household or phone is given whole, as orrery counts it.
    pub fn of(person: Option<Ulid>, address: Option<IpAddr>) -> Asker {
        if let Some(person) = person {
            return Asker::Person(person);
        }
        Asker::Address(match address {
            Some(IpAddr::V6(address)) => {
                let network = u128::from(address) & !u128::from(u64::MAX);
                format!("{}/64", Ipv6Addr::from(network))
            }
            Some(address) => address.to_string(),
            None => "unknown".to_owned(),
        })
    }
}

/// Why a feature won't ask its model now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refused {
    /// Today's budget is spent.
    Spent,

    /// The asker has asked as often as they may today.
    AskedEnough,
}

/// What one feature has spent on one day.
#[derive(Debug, Default)]
struct Spent {
    tokens: i64,
    asks: HashMap<Asker, u32>,
}

/// What the features have spent on one day (UTC), on every instance.
#[derive(Debug, Default)]
struct Day {
    day: u32,
    features: HashMap<String, Spent>,
}

impl Day {
    /// Starts over on a new day.
    fn on(&mut self, day: u32) -> &mut Self {
        if self.day != day {
            *self = Day {
                day,
                ..Day::default()
            };
        }
        self
    }

    fn of(&mut self, feature: &str) -> &mut Spent {
        self.features.entry(feature.to_owned()).or_default()
    }

    /// Whether `feature`'s budget has room left.
    fn available(&mut self, feature: &Feature) -> bool {
        self.of(feature.name).tokens < feature.daily_budget
    }

    /// Counts an ask of `feature` by `asker`, if there's room for it.
    fn ask(&mut self, feature: &Feature, asker: &Asker) -> Result<(), Refused> {
        if !self.available(feature) {
            return Err(Refused::Spent);
        }
        if let Some(cap) = feature.daily_asks
            && self
                .of(feature.name)
                .asks
                .get(asker)
                .is_some_and(|asks| *asks >= cap)
        {
            return Err(Refused::AskedEnough);
        }
        self.count(feature.name, &Counted::Ask(asker.clone()));
        Ok(())
    }

    fn count(&mut self, feature: &str, counted: &Counted) {
        let spent = self.of(feature);
        match counted {
            Counted::Ask(asker) => *spent.asks.entry(asker.clone()).or_default() += 1,
            Counted::Tokens(tokens) => spent.tokens += tokens,
        }
    }
}

/// Something counted against a day's limits.
#[derive(Debug, Clone, Serialize, Deserialize)]
enum Counted {
    Ask(Asker),

    /// What an answer came to, in weighted tokens.
    Tokens(i64),
}

/// Today's spending, as this instance knows it.
static DAY: LazyLock<Mutex<Day>> = LazyLock::new(Mutex::default);

fn today() -> MutexGuard<'static, Day> {
    let mut day = DAY.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    day.on(today_key());
    day
}

/// Whether `feature`'s budget has room left today.
pub fn available(feature: &Feature) -> bool {
    today().available(feature)
}

/// Counts an ask of `feature` by `asker`, if there's room for it: none when
/// today's budget is spent, or the asker has asked as often as the feature
/// lets one.
pub async fn ask(feature: &Feature, asker: &Asker) -> Result<(), Refused> {
    today().ask(feature, asker)?;
    tell(feature, Counted::Ask(asker.clone())).await;
    Ok(())
}

/// Counts what an answer for `feature` came to.
pub async fn spend(feature: &Feature, usage: &TurnUsage) {
    let counted = Counted::Tokens(weighted(usage));
    today().count(feature.name, &counted);
    tell(feature, counted).await;
}

async fn tell(feature: &Feature, counted: Counted) {
    let told = Told {
        feature: feature.name.to_owned(),
        counted,
    };
    if let Err(err) = Spending::transmit("spent", told).await {
        tracing::warn!(
            ?err,
            feature = feature.name,
            "Could not tell peers of model spending"
        );
    }
}

/// What one instance tells the others it counted.
#[derive(Debug, Serialize, Deserialize)]
struct Told {
    feature: String,
    counted: Counted,
}

/// Signal-only peered type carrying what each instance counts to the
/// others. Nothing is persisted.
#[derive(Debug, Serialize, Deserialize)]
pub struct Spending;

impl LoadStorePeered for Spending {
    type DatabaseKey = ();

    const GROUP: &str = "model_spending";

    async fn save_to_database(&self) -> Result<(), Error> {
        Ok(())
    }

    async fn read_from_database(_key: ()) -> Result<Self, Error> {
        Ok(Spending)
    }

    async fn receive(signal: String, _specific: Option<String>, msg: Message) -> Result<(), Error> {
        if signal == "spent" {
            let told: Told = flexbuffers::from_slice(&msg.payload)?;
            today().count(&told.feature, &told.counted);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use assert2::check;

    use super::*;
    use crate::llm::Model;

    const CAPPED: Feature = Feature {
        name: "capped",
        model: Model::Haiku,
        timeout: Duration::from_secs(1),
        max_output_tokens: 1,
        daily_budget: 100,
        daily_asks: Some(2),
        thinking: crate::llm::Thinking::Unasked,
    };

    const UNCAPPED: Feature = Feature {
        name: "uncapped",
        daily_asks: None,
        ..CAPPED
    };

    #[test]
    fn an_asker_may_ask_so_often_in_a_day() {
        let mut day = Day::default();
        let (ada, ben) = (
            Asker::Person(Ulid::from(1)),
            Asker::Address("192.0.2.1".into()),
        );
        for _ in 0..2 {
            check!(day.on(2).ask(&CAPPED, &ada) == Ok(()));
        }
        check!(day.on(2).ask(&CAPPED, &ada) == Err(Refused::AskedEnough));
        check!(day.on(2).ask(&CAPPED, &ben) == Ok(()));
        check!(day.on(3).ask(&CAPPED, &ada) == Ok(()));
        // Asks of one feature aren't another's.
        for _ in 0..5 {
            check!(day.on(3).ask(&UNCAPPED, &ada) == Ok(()));
        }
    }

    #[test]
    fn a_day_may_cost_so_much_for_each_feature() {
        let mut day = Day::default();
        let ada = Asker::Person(Ulid::from(1));
        day.on(2).count(CAPPED.name, &Counted::Tokens(99));
        check!(day.on(2).ask(&CAPPED, &ada) == Ok(()));
        day.on(2).count(CAPPED.name, &Counted::Tokens(1));
        check!(!day.on(2).available(&CAPPED));
        check!(day.on(2).ask(&CAPPED, &ada) == Err(Refused::Spent));
        check!(day.on(2).available(&UNCAPPED));
        check!(day.on(3).ask(&CAPPED, &ada) == Ok(()));
    }

    #[test]
    fn an_ipv6_asker_is_its_network() {
        let one: IpAddr = "2001:db8:1:2:aaaa::1".parse().unwrap();
        let other: IpAddr = "2001:db8:1:2:bbbb::9".parse().unwrap();
        check!(Asker::of(None, Some(one)) == Asker::of(None, Some(other)));
        check!(Asker::of(None, Some(one)) == Asker::Address("2001:db8:1:2::/64".into()));
        check!(
            Asker::of(None, Some("192.0.2.7".parse().unwrap()))
                == Asker::Address("192.0.2.7".into())
        );
        check!(Asker::of(Some(Ulid::from(3)), Some(one)) == Asker::Person(Ulid::from(3)));
    }

    #[test]
    fn usage_is_weighted_by_price() {
        let usage = TurnUsage {
            input_tokens: 100,
            output_tokens: 10,
        };
        check!(weighted(&usage) == 150);
    }
}
