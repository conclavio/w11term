//! Incremental Chat Completions decoding. Keep transport fragments separate from
//! UTF-8 text and publish only assistant content, never reasoning or raw errors.
use super::{Reply, cost, decode_json_reply, ledger::Provider};
use anyhow::{Result, ensure};
use serde::{Deserialize, de::IgnoredAny};

const LIMIT: usize = 256 * 1024;
const INVALID: &str = "Invalid OpenRouter stream";
const INCOMPLETE: &str = "OpenRouter did not complete the reply.";

#[derive(Default)]
pub(super) struct Response {
    webui: bool,
    json: Option<bool>,
    buffer: Vec<u8>,
    event: Vec<u8>,
    text: String,
    model: Option<String>,
    usage: Option<cost::WireUsage>,
    nonstandard: bool,
    truncated: Option<bool>,
    tool_call: bool,
    done: bool,
}

// An omitted field leaves the last ID in place. An explicit unusable ID
// clears it so direct OpenAI estimates cannot use a stale rate.
fn model_update<'de, D: serde::Deserializer<'de>>(
    input: D,
) -> Result<Option<Option<String>>, D::Error> {
    super::reply_model(input).map(Some)
}

#[derive(Deserialize)]
struct Chunk {
    #[serde(default, deserialize_with = "model_update")]
    model: Option<Option<String>>,
    #[serde(default, deserialize_with = "cost::wire_usage")]
    usage: Option<cost::WireUsage>,
    #[serde(
        default,
        rename = "service_tier",
        deserialize_with = "cost::nonstandard"
    )]
    nonstandard: bool,
    error: Option<IgnoredAny>,
    sources: Option<IgnoredAny>,
    #[serde(default)]
    choices: Vec<Choice>,
}

#[derive(Deserialize)]
struct Choice {
    #[serde(default)]
    index: usize,
    delta: Option<Delta>,
    finish_reason: Option<String>,
}

#[derive(Deserialize)]
struct Delta {
    content: Option<String>,
    tool_calls: Option<IgnoredAny>,
    function_call: Option<IgnoredAny>,
}

impl Response {
    pub(super) fn webui() -> Self {
        Self {
            webui: true,
            ..Default::default()
        }
    }

    pub(super) fn push(&mut self, bytes: &[u8], preview: &mut impl FnMut(&str)) -> Result<()> {
        // Some compatible endpoints still return a single JSON object. Accept
        // it on this connection, without retrying a potentially billable POST.
        if self.json.is_none() {
            let Some(first) = bytes.iter().find(|byte| !byte.is_ascii_whitespace()) else {
                return Ok(());
            };
            self.json = Some(*first == b'{');
        }
        if self.json == Some(true) {
            ensure!(
                self.buffer.len() + bytes.len() <= LIMIT,
                "OpenRouter reply too large"
            );
            self.buffer.extend_from_slice(bytes);
            return Ok(());
        }
        let previous = self.text.len();
        let result = self.push_events(bytes);
        // A read can contain valid deltas followed by a broken event. Keep
        // only the accepted answer prefix for the local interruption reader.
        if (!self.done || result.is_err()) && previous != self.text.len() {
            preview(&self.text);
        }
        result
    }

    fn push_events(&mut self, bytes: &[u8]) -> Result<()> {
        for part in bytes.split_inclusive(|&byte| byte == b'\n') {
            ensure!(
                self.buffer.len() + self.event.len() + part.len() <= LIMIT,
                "OpenRouter event too large"
            );
            self.buffer.extend_from_slice(part);
            if !part.ends_with(b"\n") {
                continue;
            }
            self.buffer.pop();
            if self.buffer.ends_with(b"\r") {
                self.buffer.pop();
            }
            if self.buffer.is_empty() && !self.event.is_empty() {
                self.dispatch()?;
                self.event.clear();
            } else if let Some(data) = self.buffer.strip_prefix(b"data:") {
                ensure!(!self.done, "{INVALID}");
                self.event
                    .extend_from_slice(data.strip_prefix(b" ").unwrap_or(data));
                self.event.push(b'\n');
            } else if !self.buffer.is_empty() && !self.buffer.starts_with(b":") {
                ensure!(
                    self.buffer.starts_with(b"id:")
                        || self.buffer.starts_with(b"retry:")
                        || matches!(self.buffer.as_slice(), b"event: message" | b"event:message"),
                    "{INVALID}"
                );
            }
            self.buffer.clear();
        }
        Ok(())
    }

    fn dispatch(&mut self) -> Result<()> {
        if self.event == b"[DONE]\n" {
            ensure!(self.truncated.is_some(), "{INCOMPLETE}");
            self.done = true;
            return Ok(());
        }
        let chunk: Chunk =
            serde_json::from_slice(&self.event).map_err(|_| anyhow::anyhow!("{INVALID}"))?;
        ensure!(chunk.error.is_none(), "{INCOMPLETE}");
        // Open WebUI can prefix a stream with retrieval metadata, with no choices.
        if self.webui
            && chunk.sources.is_some()
            && chunk.choices.is_empty()
            && chunk.usage.is_none()
        {
            return Ok(());
        }
        ensure!(
            chunk.choices.len() == 1 || (chunk.choices.is_empty() && chunk.usage.is_some()),
            "{INVALID}"
        );
        if let Some(choice) = chunk.choices.into_iter().next() {
            ensure!(choice.index == 0, "{INVALID}");
            self.tool_call |= choice
                .delta
                .as_ref()
                .is_some_and(|delta| delta.tool_calls.is_some() || delta.function_call.is_some());
            if let Some(content) = choice
                .delta
                .and_then(|delta| delta.content)
                .filter(|s| !s.is_empty())
            {
                ensure!(self.truncated.is_none(), "{INVALID}");
                ensure!(
                    self.text.len() + content.len() <= LIMIT,
                    "OpenRouter reply too large"
                );
                self.text.push_str(&content);
            }
            if let Some(reason) = choice.finish_reason {
                ensure!(matches!(reason.as_str(), "stop" | "length"), "{INCOMPLETE}");
                // OpenRouter can repeat the finish reason in its final usage event.
                let limited = reason == "length";
                ensure!(self.truncated.is_none_or(|old| old == limited), "{INVALID}");
                self.truncated = Some(limited);
            }
        }
        if let Some(usage) = chunk.usage {
            self.usage.get_or_insert_default().merge(usage);
        }
        self.nonstandard |= chunk.nonstandard;
        if let Some(model) = chunk.model {
            self.model = model;
        }
        Ok(())
    }

    pub(super) fn finish(self, provider: Provider) -> Result<Reply> {
        self.finish_for(provider, None)
    }

    pub(super) fn finish_for(
        self,
        provider: Provider,
        requested: Option<(&str, &str)>,
    ) -> Result<Reply> {
        let (mut reply, confirmed) = self.decode(provider)?;
        // Price the returned ID first. Preserve the comparison even when
        // require_text drops the reply and keeps only the validated usage.
        if let Some((label, model)) = requested {
            reply.label_requested_model(label, model);
        }
        reply.require_text(confirmed)
    }

    fn decode(self, provider: Provider) -> Result<(Reply, bool)> {
        if self.json == Some(true) {
            return decode_json_reply(&self.buffer, provider);
        }
        ensure!(
            self.done && self.buffer.is_empty() && self.event.is_empty(),
            "{INCOMPLETE}"
        );
        let reply = Reply {
            text: self.text,
            usage: cost::finalize(
                self.usage,
                provider,
                self.model.as_deref(),
                self.nonstandard,
            ),
            model: self.model,
            truncated: self.truncated == Some(true),
        };
        // [DONE] already requires an explicit stop or length.
        Ok((reply, !self.tool_call))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::openrouter::{EmptyAnswer, EstimateIssue, parse_reply};

    const START: &str = "data: {\"choices\":[{\"delta\":{\"content\":\"Hello\"}}]}\n\n";
    const STOP: &str = "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}]}\n\n";
    const DONE: &str = "data: [DONE]\n\n";

    fn read(bytes: &[u8]) -> Result<Reply> {
        let mut reply = Response::default();
        reply.push(bytes, &mut |_| {})?;
        reply.finish(Provider::OpenRouter)
    }

    #[test]
    fn a_completed_output_limit_preserves_only_metered_usage_for_an_empty_answer() {
        let usage = r#"{"prompt_tokens":100,"completion_tokens":4096,"completion_tokens_details":{"reasoning_tokens":4096},"cost":0.012345}"#;
        let frame = format!("data: {{\"choices\":[],\"usage\":{usage}}}\n\n");
        let limit = "data: {\"choices\":[{\"delta\":{\"reasoning\":\"private\"},\"finish_reason\":\"length\"}]}\n\n";
        let json = format!(
            r#"{{"model":"gpt-5-mini-2025-08-07","choices":[{{"message":{{"content":null,"reasoning":"private"}},"finish_reason":"length"}}],"usage":{usage}}}"#
        );
        let stream = format!("{limit}{frame}{frame}{DONE}");
        for data in [&json, &stream] {
            let error = read(data.as_bytes()).err().unwrap();
            let limited = error.downcast_ref::<EmptyAnswer>().unwrap();
            assert!(limited.truncated);
            assert_eq!(limited.usage.cost_usd_nanos, Some(12_345_000));
            assert_eq!(limited.usage.tokens(), Some(4196));
            assert_eq!(limited.usage.reasoning_tokens, Some(4096));
            assert!(!format!("{error:#}").contains("private"));
        }
        let error = parse_reply(json.as_bytes(), Provider::OpenAI)
            .err()
            .unwrap();
        let limited = error.downcast_ref::<EmptyAnswer>().unwrap();
        assert!(limited.truncated);
        assert_eq!(limited.usage.provider, Some(Provider::OpenAI));
        assert!(
            limited
                .usage
                .cost_usd_nanos
                .is_some_and(|n| n > 0 && n != 12_345_000)
        );
    }

    #[test]
    fn metered_empty_replies_identify_returned_model_pricing_without_retaining_ids() {
        for (returned, different, cost, issue) in [
            (Some("gpt-4o-mini"), true, Some(2100), None),
            (Some("gpt-4.1"), false, Some(28_000), None),
            (
                Some("private-unknown-id"),
                true,
                None,
                Some(EstimateIssue::UnknownRate),
            ),
            (None, false, None, Some(EstimateIssue::MissingModel)),
        ] {
            let usage = serde_json::json!({"prompt_tokens":10, "completion_tokens":1, "cost":0.07});
            let json = serde_json::json!({
                "model": returned,
                "choices":[{"message":{"content":null},"finish_reason":"length"}],
                "usage":usage
            });
            let frame = serde_json::json!({"model":returned,"choices":[],"usage":usage});
            let stream = format!("{STOP}data: {frame}\n\ndata: {frame}\n\n{DONE}");
            for wire in [json.to_string(), stream] {
                for provider in [Provider::OpenAI, Provider::OpenRouter] {
                    let mut response = Response::default();
                    response.push(wire.as_bytes(), &mut |_| {}).unwrap();
                    let error = response
                        .finish_for(provider, Some(("OpenAI", "gpt-4.1")))
                        .err()
                        .unwrap();
                    let answer = error.downcast_ref::<EmptyAnswer>().unwrap();
                    assert_eq!(answer.usage.tokens(), Some(11));
                    assert_eq!(answer.truncated, wire.starts_with('{'));
                    assert!(!format!("{answer:?}").contains("private-unknown-id"));
                    if provider == Provider::OpenAI {
                        assert_eq!(answer.usage.returned_model_differs, different);
                        assert_eq!(answer.usage.cost_usd_nanos, cost);
                        assert_eq!(answer.usage.estimate_issue, issue);
                    } else {
                        assert!(!answer.usage.returned_model_differs);
                        assert_eq!(answer.usage.cost_usd_nanos, Some(70_000_000));
                    }
                }
            }
        }
    }

    #[test]
    fn explicit_empty_stop_keeps_charges_and_counts_without_reasoning_or_refusal_text() {
        let cost = "data: {\"choices\":[],\"usage\":{\"cost\":0.5}}\n\n";
        let delta =
            "data: {\"choices\":[{\"delta\":{\"content\":\" \",\"reasoning\":\"private\"}}]}\n\n";
        for data in [
            format!("{STOP}{cost}{DONE}"),
            format!("{delta}{STOP}{cost}{cost}{DONE}"),
            r#"{"choices":[{"message":{"content":null,"refusal":"private"},"finish_reason":"stop"}],"usage":{"cost":0.5}}"#.to_owned(),
        ] {
            let error = read(data.as_bytes()).err().unwrap();
            let answer = error.downcast_ref::<EmptyAnswer>().unwrap();
            assert!(!answer.truncated);
            assert_eq!(answer.usage.provider, Some(Provider::OpenRouter));
            assert_eq!(answer.usage.cost_usd_nanos, Some(500_000_000));
            assert_eq!(answer.usage.tokens(), None);
            assert!(!format!("{error:#}").contains("private"));
        }
        let json = br#"{"model":"gpt-4.1","choices":[{"message":{"content":" \n"},"finish_reason":"stop"}],"usage":{"prompt_tokens":12,"completion_tokens":0}}"#;
        for (provider, expected) in [
            (Provider::OpenAI, Some(24_000)),
            (Provider::Compatible, None),
        ] {
            let error = parse_reply(json, provider).err().unwrap();
            let answer = error.downcast_ref::<EmptyAnswer>().unwrap();
            assert!(!answer.truncated);
            assert_eq!(answer.usage.tokens(), Some(12));
            assert_eq!(answer.usage.cost_usd_nanos, expected);
        }
    }

    #[test]
    fn no_missing_or_invalid_completion_is_mistaken_for_a_metered_empty_answer() {
        let limit = "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"length\"}]}\n\n";
        let cost = "data: {\"choices\":[],\"usage\":{\"cost\":0.5}}\n\n";
        let tools = "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{}]}}]}\n\n";
        for data in [
            format!("{limit}{cost}"),
            format!("{limit}{cost}data: {{\"error\":{{}}}}\n\n{DONE}"),
            format!("{STOP}{cost}"),
            format!("{STOP}{cost}data: {{\"error\":{{}}}}\n\n{DONE}"),
            format!("{STOP}{DONE}"),
            format!("{tools}{STOP}{cost}{DONE}"),
            format!("{limit}{DONE}"),
            format!("{tools}{limit}{cost}{DONE}"),
            r#"{"choices":[{"message":{}}],"usage":{"cost":0.5}}"#.to_owned(),
            r#"{"choices":[{"message":{},"finish_reason":"stop"}],"usage":{"cost":"invalid"}}"#.to_owned(),
            r#"{"choices":[{"message":{"tool_calls":[{}]},"finish_reason":"stop"}],"usage":{"cost":0.5}}"#.to_owned(),
            r#"{"choices":[{"message":{"function_call":{}},"finish_reason":"length"}],"usage":{"cost":0.5}}"#.to_owned(),
            r#"{"choices":[{"message":{},"finish_reason":"length"}],"error":{},"usage":{"cost":0.5}}"#.to_owned(),
        ] {
            let error = read(data.as_bytes()).err().unwrap();
            assert!(!error.is::<EmptyAnswer>());
        }
    }

    #[test]
    fn optional_model_names_have_identical_bounds_for_json_and_streams() {
        for (model, valid) in [
            ("vendor/model".to_owned(), true),
            ("é".repeat(128), true),
            ("é".repeat(129), false),
            ("vendor\nmodel".to_owned(), false),
            (String::new(), false),
        ] {
            let json =
                serde_json::json!({"model": model, "choices": [{"message": {"content": "Hello"}}]});
            let chunk =
                serde_json::json!({"model": model, "choices": [{"delta": {"content":"Hello"}}]});
            for body in [json.to_string(), format!("data: {chunk}\n\n{STOP}{DONE}")] {
                let answer = read(body.as_bytes()).unwrap();
                assert_eq!(answer.text, "Hello");
                assert_eq!(answer.model.as_deref(), valid.then_some(model.as_str()));
            }
        }
    }

    #[test]
    fn invalid_model_updates_preserve_text_and_usage_without_reusing_an_earlier_rate() {
        let first = r#"data: {"model":"gpt-4.1","choices":[{"delta":{"content":"Hello"}}]}"#;
        let usage = serde_json::json!({"prompt_tokens":12,"completion_tokens":5,"cost":0.001});
        for model in [
            serde_json::json!({"id":"gpt-4.1"}),
            42.into(),
            serde_json::Value::Null,
            "".into(),
            "bad\nid".into(),
        ] {
            let json = serde_json::json!({
                "model": model, "choices": [{"message": {"content":"Hello"}}], "usage": usage
            });
            let update = serde_json::json!({"model":model,"choices":[],"usage":usage});
            let stream = format!("{first}\n\n{STOP}data: {update}\n\n{DONE}");
            for body in [json.to_string(), stream] {
                let reply = read(body.as_bytes()).unwrap();
                assert_eq!(reply.text, "Hello");
                assert_eq!(reply.model, None);
                let metered = reply.usage.unwrap();
                assert_eq!(metered.tokens(), Some(17));
                assert_eq!(metered.cost_usd_nanos, Some(1_000_000));

                let mut direct = Response::default();
                direct.push(body.as_bytes(), &mut |_| {}).unwrap();
                let direct = direct.finish(Provider::OpenAI).unwrap().usage.unwrap();
                assert_eq!(direct.tokens(), Some(17));
                assert_eq!(direct.cost_usd_nanos, None);
                assert_eq!(
                    direct.estimate_issue,
                    Some(cost::EstimateIssue::MissingModel)
                );
            }
        }
    }

    #[test]
    fn unreadable_saved_model_does_not_invalidate_the_reply_or_its_recorded_charge() {
        let reply = read(br#"{"choices":[{"message":{"content":"Hello"}}],"usage":{"cost":0.01}}"#)
            .unwrap();
        let mut saved = serde_json::to_value(&reply).unwrap();
        saved["model"] = serde_json::json!({"invalid":"value"});
        assert!(serde_json::from_value::<Reply>(saved).unwrap() == reply);
    }

    #[test]
    fn only_webui_accepts_a_sources_prelude_and_never_renders_it() {
        let data = format!("data: {{\"sources\":[\"private\"]}}\n\n{START}{STOP}{DONE}");
        assert!(read(data.as_bytes()).is_err());
        let mut response = Response::webui();
        for bytes in data.as_bytes().chunks(5) {
            response
                .push(bytes, &mut |text| assert!(!text.contains("private")))
                .unwrap();
        }
        assert_eq!(response.finish(Provider::WebUI).unwrap().text, "Hello");
        let mut error = Response::webui();
        assert!(
            error
                .push(b"data: {\"sources\":[],\"error\":\"bad\"}\n\n", &mut |_| {})
                .is_err()
        );
    }

    #[test]
    fn fragmented_unicode_content_and_repeated_finish_with_usage() {
        let data = format!(r#": OPENROUTER PROCESSING

data: {{"model":"fixture","choices":[{{"delta":{{"role":"assistant","reasoning":"hidden"}}}}]}}

{START}data:{{"choices":[
data: {{"delta":{{"content":" café 雪"}},"finish_reason":"length"}}]}}

data: {{"choices":[{{"delta":{{"content":""}},"finish_reason":"length"}}],"usage":{{"total_tokens":42}}}}

{DONE}"#).replace('\n', "\r\n");
        let mut reply = Response::default();
        let mut seen = Vec::new();
        for byte in data.as_bytes().chunks(1) {
            reply
                .push(byte, &mut |text| seen.push(text.to_owned()))
                .unwrap();
        }
        assert_eq!(seen, ["Hello", "Hello café 雪"]);
        let answer = reply.finish(Provider::OpenRouter).unwrap();
        assert_eq!(answer.text, "Hello café 雪");
        assert!(answer.truncated);
        assert_eq!(answer.model.as_deref(), Some("fixture"));
        assert_eq!(answer.usage.unwrap().total_tokens, Some(42));
    }

    #[test]
    fn accepts_empty_choice_usage_and_whole_json_on_the_same_request() {
        let usage = "data: {\"choices\":[],\"usage\":{\"total_tokens\":81}}\n\n";
        let reply = read(format!("{START}{STOP}{usage}{DONE}").as_bytes()).unwrap();
        assert_eq!(reply.usage.unwrap().total_tokens, Some(81));
        assert!(!reply.truncated);
        let reply = read(br#" {"choices":[{"message":{"content":"complete"}}]}"#).unwrap();
        assert_eq!(reply.text, "complete");
    }

    #[test]
    fn partial_stream_total_cannot_be_smaller_than_later_input_and_output() {
        let partial = r#"{"choices":[],"usage":{"total_tokens":3}}"#;
        let complete =
            r#"{"choices":[],"usage":{"prompt_tokens":12,"completion_tokens":5,"cost":0.001}}"#;
        let wire = format!("{START}data: {partial}\n\n{STOP}data: {complete}\n\n{DONE}");
        let usage = read(wire.as_bytes()).unwrap().usage.unwrap();
        assert_eq!(usage.tokens(), Some(17));
        assert_eq!(usage.cost_usd_nanos, Some(1_000_000));
    }

    #[test]
    fn revised_stream_counts_retire_stale_totals_and_keep_completed_text() {
        let first = r#"{"model":"gpt-4.1","choices":[],"usage":{"prompt_tokens":12,"completion_tokens":2,"total_tokens":14}}"#;
        for (update, total, cost) in [
            (r#"{"completion_tokens":5}"#, Some(17), Some(64_000)),
            (r#"{"total_tokens":0}"#, Some(14), Some(40_000)),
            (
                r#"{"completion_tokens":5,"total_tokens":14}"#,
                Some(17),
                Some(64_000),
            ),
            (r#"{"total_tokens":23}"#, Some(23), Some(40_000)),
            (r#"{"completion_tokens":-1}"#, None, None),
            (r#"{"completion_tokens":null}"#, Some(14), Some(40_000)),
            (r#""unknown""#, Some(14), None),
        ] {
            let wire = format!(
                "{START}data: {first}\n\n{STOP}data: {{\"choices\":[],\"usage\":{update}}}\n\n{DONE}"
            );
            let mut response = Response::default();
            response.push(wire.as_bytes(), &mut |_| {}).unwrap();
            let answer = response.finish(Provider::OpenAI).unwrap();
            assert_eq!(answer.text, "Hello");
            let usage = answer.usage.unwrap();
            assert_eq!(usage.tokens(), total, "{update}");
            assert_eq!(usage.cost_usd_nanos, cost, "{update}");
        }
    }

    #[test]
    fn later_output_limits_cache_without_losing_the_reported_total_or_charge() {
        let first = r#"{"choices":[],"usage":{"total_tokens":100,"prompt_tokens_details":{"cached_tokens":15,"cache_write_tokens":5},"cost":0.003}}"#;
        for (output, expected) in [(80, Some(15)), (81, None)] {
            let wire = format!(
                "{START}data: {first}\n\n{STOP}data: {{\"choices\":[],\"usage\":{{\"completion_tokens\":{output}}}}}\n\n{DONE}"
            );
            let usage = read(wire.as_bytes()).unwrap().usage.unwrap();
            assert_eq!(usage.cached_tokens, expected);
            assert_eq!(usage.tokens(), Some(100));
            assert_eq!(usage.prompt_tokens, None);
            assert_eq!(usage.completion_tokens, Some(output));
            assert_eq!(usage.cost_usd_nanos, Some(3_000_000));
        }
    }

    #[test]
    fn corrected_prompt_requires_a_current_breakdown_but_preserves_account_charges() {
        let initial = r#"{"prompt_tokens":100,"prompt_tokens_details":{"cached_tokens":40},"completion_tokens":3,"total_tokens":103,"cost":0.00125}"#;
        let correction = r#"{"prompt_tokens":80}"#;
        let fresh = r#"{"prompt_tokens_details":{"cached_tokens":20}}"#;
        for (updates, tokens, cached, expected) in [
            (vec![correction], 83, None, None),
            (vec![correction, correction], 83, None, None),
            (vec![correction, fresh], 83, Some(20), Some(154_000)),
            (
                vec![r#"{"prompt_tokens":80,"prompt_tokens_details":{"cached_tokens":20}}"#],
                83,
                Some(20),
                Some(154_000),
            ),
            (
                vec![r#"{"prompt_tokens":100}"#],
                103,
                Some(40),
                Some(164_000),
            ),
            (
                vec![r#"{"completion_tokens":5}"#],
                105,
                Some(40),
                Some(180_000),
            ),
        ] {
            let mut wire = format!("{START}{STOP}");
            for snapshot in std::iter::once(initial).chain(updates) {
                wire.push_str(&format!(
                    "data: {{\"model\":\"gpt-4.1\",\"choices\":[],\"usage\":{snapshot}}}\n\n"
                ));
            }
            wire.push_str(DONE);
            for (provider, cost) in [
                (Provider::OpenAI, expected),
                (Provider::OpenRouter, Some(1_250_000)),
            ] {
                let mut response = Response::default();
                response.push(wire.as_bytes(), &mut |_| {}).unwrap();
                let reply = response.finish(provider).unwrap();
                assert_eq!(reply.text, "Hello");
                let usage = reply.usage.unwrap();
                assert_eq!(usage.tokens(), Some(tokens));
                assert_eq!(usage.cached_tokens, cached);
                assert_eq!(usage.cost_usd_nanos, cost);
            }
        }
    }

    #[test]
    fn a_revised_input_needs_each_previously_supplied_cache_counter() {
        let first = r#"{"prompt_tokens":110,"completion_tokens":5,"prompt_tokens_details":{"cached_tokens":40,"cache_write_tokens":10}}"#;
        let reads = r#"{"prompt_tokens":100,"prompt_tokens_details":{"cached_tokens":40}}"#;
        let writes = r#"{"prompt_tokens":100,"prompt_tokens_details":{"cache_write_tokens":10}}"#;
        for (partial, other) in [(reads, writes), (writes, reads)] {
            let mut wire = format!("{START}{STOP}");
            for snapshot in [first, partial, other] {
                wire.push_str(&format!(
                    "data: {{\"model\":\"gpt-5.6-sol\",\"choices\":[],\"usage\":{snapshot}}}\n\n"
                ));
                let mut response = Response::default();
                response
                    .push(format!("{wire}{DONE}").as_bytes(), &mut |_| {})
                    .unwrap();
                let usage = response.finish(Provider::OpenAI).unwrap().usage.unwrap();
                if snapshot == partial {
                    assert_eq!(
                        usage.estimate_issue,
                        Some(crate::openrouter::EstimateIssue::CacheCounts)
                    );
                    assert!(usage.cost_usd_nanos.is_none());
                } else if snapshot == other {
                    assert_eq!(usage.cost_usd_nanos, Some(482_500));
                }
            }
        }
    }

    #[test]
    fn cache_corrections_replace_only_the_supplied_counter() {
        let reads = r#"{"cached_tokens":40}"#;
        let writes = r#"{"cache_write_tokens":10}"#;
        let both = r#"{"cached_tokens":40,"cache_write_tokens":10}"#;
        let bad_read = r#"{"cached_tokens":-1,"cache_write_tokens":10}"#;
        let bad_write = r#"{"cached_tokens":40,"cache_write_tokens":"unknown"}"#;
        for (earlier, later, valid) in [
            (bad_read, reads, true),
            (bad_write, writes, true),
            (bad_read, writes, false),
            (bad_write, reads, false),
            (both, bad_read, false),
            (both, bad_write, false),
            (bad_read, r#"{"cached_tokens":null}"#, false),
            (r#""unknown""#, both, false),
            (r#"{"cached_tokens":1,"cached_tokens":2}"#, both, false),
        ] {
            let first = format!(
                r#"{{"model":"gpt-5.6-sol","choices":[],"usage":{{"prompt_tokens":100,"completion_tokens":5,"prompt_tokens_details":{earlier},"cost":0.025}}}}"#
            );
            let update = format!(r#"{{"choices":[],"usage":{{"prompt_tokens_details":{later}}}}}"#);
            let wire =
                format!("{START}data: {first}\n\n{STOP}data: {update}\n\ndata: {update}\n\n{DONE}");
            let router = read(wire.as_bytes()).unwrap().usage.unwrap();
            assert_eq!(router.cost_usd_nanos, Some(25_000_000));
            let mut response = Response::default();
            response.push(wire.as_bytes(), &mut |_| {}).unwrap();
            let answer = response.finish(Provider::OpenAI).unwrap();
            assert_eq!(answer.text, "Hello");
            let usage = answer.usage.unwrap();
            assert_eq!(usage.tokens(), Some(105));
            assert_eq!(usage.cached_tokens, valid.then_some(40));
            assert_eq!(usage.cost_usd_nanos, valid.then_some(482_500));
            assert_eq!(
                usage.estimate_issue,
                (!valid).then_some(crate::openrouter::EstimateIssue::CacheCounts)
            );
        }
    }

    #[test]
    fn streamed_reasoning_follows_the_latest_output_count_even_if_cost_arrives_later() {
        let first = r#"{"completion_tokens":8,"completion_tokens_details":{"reasoning_tokens":3}}"#;
        for (update, expected) in [
            (first, Some(3)),
            (r#"{"completion_tokens":9}"#, None),
            (
                r#"{"completion_tokens_details":{"reasoning_tokens":4}}"#,
                Some(4),
            ),
            (r#"{"completion_tokens_details":"invalid"}"#, None),
        ] {
            let mut wire = format!("{START}{STOP}");
            for snapshot in [first, update, r#"{"cost":0.125}"#] {
                wire.push_str(&format!(
                    "data: {{\"choices\":[],\"usage\":{snapshot}}}\n\n"
                ));
            }
            wire.push_str(DONE);
            let usage = read(wire.as_bytes()).unwrap().usage.unwrap();
            assert_eq!(usage.reasoning_tokens, expected);
            assert_eq!(usage.cost_usd_nanos, Some(125_000_000));
        }
    }

    #[test]
    fn partial_and_repeated_usage_frames_are_snapshots_even_after_the_stop() {
        let initial = r#"{"model":"gpt-4.1","service_tier":"default","choices":[],"usage":{"prompt_tokens":100,"prompt_tokens_details":{"cached_tokens":40},"completion_tokens":3}}"#;
        let final_counts =
            r#"{"choices":[],"usage":{"completion_tokens":5,"total_tokens":105,"cost":1.7e-6}}"#;
        let wire = format!(
            "{START}data: {initial}\n\n{STOP}data: {final_counts}\n\ndata: {final_counts}\n\n{DONE}"
        );
        for (provider, expected) in [(Provider::OpenRouter, 1700), (Provider::OpenAI, 180_000)] {
            let mut response = Response::default();
            for bytes in wire.as_bytes().chunks(7) {
                response.push(bytes, &mut |_| {}).unwrap();
            }
            let usage = response.finish(provider).unwrap().usage.unwrap();
            assert_eq!(usage.provider, Some(provider));
            assert_eq!(usage.prompt_tokens, Some(100));
            assert_eq!(usage.cached_tokens, Some(40));
            assert_eq!(usage.completion_tokens, Some(5));
            assert_eq!(usage.tokens(), Some(105));
            assert_eq!(usage.cost_usd_nanos, Some(expected));
        }
    }

    #[test]
    fn a_late_default_tier_cannot_erase_a_nonstandard_price() {
        let delta =
            r#"{"model":"gpt-4.1","service_tier":"flex","choices":[{"delta":{"content":"hi"}}]}"#;
        let usage = r#"{"service_tier":"default","choices":[],"usage":{"prompt_tokens":4,"completion_tokens":1}}"#;
        let wire = format!("data: {delta}\n\n{STOP}data: {usage}\n\n{DONE}");
        let mut response = Response::default();
        response.push(wire.as_bytes(), &mut |_| {}).unwrap();
        let answer = response.finish(Provider::OpenAI).unwrap();
        assert_eq!(answer.text, "hi");
        assert_eq!(answer.usage.unwrap().cost_usd_nanos, None);
    }

    #[test]
    fn a_failed_event_in_the_same_read_keeps_only_preceding_answer_text() {
        let mut stream = Response::default();
        let mut seen = String::new();
        let bytes = format!("{START}data: {{\"error\":{{\"message\":\"private\"}}}}\n\n");
        let error = stream
            .push(bytes.as_bytes(), &mut |s| seen = s.to_owned())
            .unwrap_err();
        assert_eq!(seen, "Hello");
        assert!(!error.to_string().contains("private"));
        assert!(stream.finish(Provider::OpenRouter).is_err());
    }

    #[test]
    fn interrupted_invalid_or_failed_streams_never_commit_the_preview() {
        for suffix in [
            "".into(),
            STOP.into(),
            DONE.into(),
            format!("{STOP}{START}{DONE}"),
            format!("{STOP}{DONE}data: leaked"),
            format!("data: leaked\n\n{STOP}{DONE}"),
            format!("data: {{\"error\":{{\"message\":\"leaked\"}}}}\n\n{STOP}{DONE}"),
            format!("data: {{\"choices\":[{{\"finish_reason\":\"error\"}}]}}\n\n{DONE}"),
        ] {
            let err = read(format!("{START}{suffix}").as_bytes())
                .err()
                .expect("invalid stream");
            assert!(!format!("{err:#}").contains("leaked"));
        }
        assert!(read(&vec![b'x'; LIMIT + 1]).is_err());
        assert!(read(&vec![b'{'; LIMIT + 1]).is_err());
        let mut response = Response {
            text: "a".repeat(LIMIT),
            ..Default::default()
        };
        assert!(response.push(START.as_bytes(), &mut |_| {}).is_err());
    }
}
