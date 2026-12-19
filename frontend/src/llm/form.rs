//! Having a model read text into a form: one strict tool ([`Form`]), so
//! that it answers by filling the form in, as orrery's `bedrock::fill_in`
//! has it answer. It must fill the form in straight away, without thinking
//! first, unless its feature has it think ([`Thinking`]): then it's offered
//! the form rather than made to use it, since a model can't think before a
//! tool it's made to use.

use std::fmt;

use aws_sdk_bedrockruntime::types::{
    AutoToolChoice, SpecificToolChoice, Tool, ToolChoice, ToolConfiguration, ToolInputSchema,
    ToolSpecification,
};
use serde_json::Value;

use super::{
    Feature, Thinking,
    engine::{ConverseOutcome, Engine, engine, json_to_document},
    spending::{self, Asker, Refused},
    transcript::{TranscriptContent, TranscriptMsg, TranscriptRole},
};

/// A form for a model to fill in: a tool's name, what it's for, and the
/// JSON Schema of what it's filled in with.
pub struct Form {
    pub name: &'static str,
    pub description: &'static str,
    pub schema: Value,
}

impl Form {
    /// The tools a call for `feature` is made with: this form alone, which
    /// the model must fill in, or, when it thinks first, is offered. Either
    /// way the call names its tool choice, which is how the stub engine
    /// knows a form ([`Engine::converse`](super::engine::Engine::converse)).
    fn tools(&self, feature: &Feature) -> Result<ToolConfiguration, Unanswered> {
        let failed = |err: &dyn fmt::Display| Unanswered::Failed(err.to_string());
        let spec = ToolSpecification::builder()
            .name(self.name)
            .description(self.description)
            .input_schema(ToolInputSchema::Json(json_to_document(&self.schema)))
            .strict(true)
            .build()
            .map_err(|err| failed(&err))?;
        let choice = match feature.thinking {
            Thinking::Unasked => ToolChoice::Tool(
                SpecificToolChoice::builder()
                    .name(self.name)
                    .build()
                    .map_err(|err| failed(&err))?,
            ),
            Thinking::Low => ToolChoice::Auto(AutoToolChoice::builder().build()),
        };
        ToolConfiguration::builder()
            .tools(Tool::ToolSpec(spec))
            .tool_choice(choice)
            .build()
            .map_err(|err| failed(&err))
    }
}

/// Why a form isn't filled in.
#[derive(Debug)]
pub enum Unanswered {
    Refused(Refused),

    /// The model wasn't asked, or its answer filled nothing in.
    Failed(String),
}

impl fmt::Display for Unanswered {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Unanswered::Refused(Refused::Spent) => f.write_str("today's budget is spent"),
            Unanswered::Refused(Refused::AskedEnough) => {
                f.write_str("the asker has asked as often as they may today")
            }
            Unanswered::Failed(err) => f.write_str(err),
        }
    }
}

/// `form`, filled in from `text` as `instructions` say, for `asker`, by
/// `feature`'s model: counted against the feature's limits, and refused
/// past them.
pub async fn fill_in(
    feature: &Feature,
    asker: &Asker,
    instructions: &str,
    text: &str,
    form: &Form,
) -> Result<Value, Unanswered> {
    let tools = form.tools(feature)?;
    spending::ask(feature, asker)
        .await
        .map_err(Unanswered::Refused)?;
    let outcome = converse(engine(), feature, instructions, text, &tools).await?;
    spending::spend(feature, &outcome.usage).await;
    filled(outcome.message, form)
}

/// `engine`'s answer to `text`, asked as `instructions` say, with `tools`.
async fn converse(
    engine: &Engine,
    feature: &Feature,
    instructions: &str,
    text: &str,
    tools: &ToolConfiguration,
) -> Result<ConverseOutcome, Unanswered> {
    let question = TranscriptMsg {
        role: TranscriptRole::User,
        content: vec![TranscriptContent::Text(text.to_owned())],
    };
    engine
        .converse(feature, instructions, Some(tools), &[question])
        .await
        .map_err(|err| Unanswered::Failed(format!("{err:#}")))
}

/// `form`, filled in by the real model, uncounted: for tests run by hand
/// with Bedrock's keys, which cost a little.
#[cfg(test)]
pub async fn filled_in_by_bedrock(
    feature: &Feature,
    instructions: &str,
    text: &str,
    form: &Form,
) -> Result<Value, Unanswered> {
    let tools = form.tools(feature)?;
    let outcome = converse(&Engine::bedrock(), feature, instructions, text, &tools).await?;
    filled(outcome.message, form)
}

/// What `answer` filled `form` in with.
fn filled(answer: TranscriptMsg, form: &Form) -> Result<Value, Unanswered> {
    answer
        .content
        .into_iter()
        .find_map(|content| match content {
            TranscriptContent::ToolUse { name, input, .. } if name == form.name => Some(input),
            _ => None,
        })
        .ok_or_else(|| Unanswered::Failed(format!("the answer filled in no {}", form.name)))
}

#[cfg(test)]
mod tests {
    use assert2::check;
    use serde_json::json;

    use super::*;
    use crate::llm::{FINDER_FILTERS, FINDER_RELEVANCE};

    fn form() -> Form {
        Form {
            name: "colour",
            description: "A colour named.",
            schema: json!({
                "type": "object",
                "additionalProperties": false,
                "required": ["colour"],
                "properties": { "colour": { "type": "string" } }
            }),
        }
    }

    /// In development the model is the stub, which fills in no form, made
    /// to or offered: what asks for one goes on without it.
    #[tokio::test]
    async fn the_stub_fills_in_no_form() {
        for feature in [&FINDER_FILTERS, &FINDER_RELEVANCE] {
            let tools = form().tools(feature).unwrap();
            let question = TranscriptMsg {
                role: TranscriptRole::User,
                content: vec![TranscriptContent::Text("red".into())],
            };
            let answer = Engine::Stub
                .converse(feature, "Name the colour.", Some(&tools), &[question])
                .await;
            check!(answer.is_err(), "{}", feature.name);
        }
    }

    /// A model that thinks first is offered the form; one that doesn't is
    /// made to fill it in.
    #[test]
    fn a_form_is_offered_to_a_model_that_thinks() {
        let choice = |feature| form().tools(feature).unwrap().tool_choice().cloned();
        check!(matches!(choice(&FINDER_FILTERS), Some(ToolChoice::Tool(_))));
        check!(matches!(
            choice(&FINDER_RELEVANCE),
            Some(ToolChoice::Auto(_))
        ));
    }

    #[test]
    fn a_form_is_filled_in_by_its_own_tool() {
        let answer = |name: &str| TranscriptMsg {
            role: TranscriptRole::Assistant,
            content: vec![
                TranscriptContent::Text("Here it is.".into()),
                TranscriptContent::ToolUse {
                    id: "1".into(),
                    name: name.into(),
                    input: json!({"colour": "red"}),
                },
            ],
        };
        check!(filled(answer("colour"), &form()).unwrap() == json!({"colour": "red"}));
        check!(filled(answer("shape"), &form()).is_err());
    }
}
