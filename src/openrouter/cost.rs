//! Accounting is based on the reviewed destination, not the model's display label.
//! Store the result in the reply so reopening it never reprices old conversations.
use super::{Review, ledger::Provider, webui};
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Usage {
    pub prompt_tokens: Option<u64>,
    pub completion_tokens: Option<u64>,
    /// A reported subset of completion_tokens. Never add it to totals.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_tokens: Option<u64>,
    pub total_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cached_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<Provider>,
    /// Reported by OpenRouter or estimated at OpenAI list prices, in billionths of USD.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cost_usd_nanos: Option<u64>,
    /// Snapshot on the reply only. Device totals remain aggregated by provider.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub estimate: Option<Box<Estimate>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub estimate_issue: Option<EstimateIssue>,
    /// Direct OpenAI replied with an ID different from the requested label.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub returned_model_differs: bool,
}

/// A local classification, never an error string supplied by a remote endpoint.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum EstimateIssue {
    ServiceTier,
    MissingModel,
    UnknownRate,
    TokenCounts,
    CacheCounts,
    CacheWriteRate,
    Overflow,
    #[serde(other)]
    Unknown,
}

/// Components of a direct OpenAI estimate in billionths of USD. Keep these
/// with the original answer so a future price change cannot rewrite history.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Estimate {
    pub input: u64,
    pub cache_read: u64,
    pub cache_write: u64,
    pub output: u64,
    pub long_context: bool,
    /// The same prompt at the ordinary rate applied to this request.
    /// For comparison only. Exclude it from the charge and ledger.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_without_cache: Option<u64>,
}

impl Estimate {
    fn input_total(&self) -> Option<u64> {
        self.input
            .checked_add(self.cache_read)?
            .checked_add(self.cache_write)
    }

    fn total(&self) -> Option<u64> {
        self.input_total()?.checked_add(self.output)
    }

    /// Net savings in billionths of USD. A negative value is a premium
    /// when cache writes cost more than the discount on reads.
    pub fn cache_savings(&self) -> Option<i128> {
        let baseline = self.input_without_cache?;
        if baseline < self.input || (self.cache_read == 0 && self.cache_write == 0) {
            return None;
        }
        Some(i128::from(baseline) - i128::from(self.input_total()?))
    }
}

impl Usage {
    pub fn estimate_breakdown(&self) -> Option<&Estimate> {
        let estimate = self.estimate.as_deref()?;
        (self.provider == Some(Provider::OpenAI) && self.cost_usd_nanos? == estimate.total()?)
            .then_some(estimate)
    }

    pub fn tokens(&self) -> Option<u64> {
        self.total_tokens
            .or_else(|| self.prompt_tokens?.checked_add(self.completion_tokens?))
    }
}

// Only the resolved, reviewed API endpoint identifies a billing provider.
// The credential selection and request privacy options still follow the route.
pub(super) fn provider(target: Option<&webui::completions::Target>) -> Provider {
    match target {
        None => Provider::OpenRouter,
        Some(t) if !t.server.is_openai() => Provider::WebUI,
        Some(t) if t.url.as_str() == super::CHAT => Provider::OpenRouter,
        Some(t) if t.url.as_str() == "https://api.openai.com/v1/chat/completions" => {
            Provider::OpenAI
        }
        Some(_) => Provider::Compatible,
    }
}

// Keep the wire type separate. An endpoint cannot set the persisted provider,
// currency or amount directly. The raw JSON decimal avoids a trip through f64.
#[derive(Default, Deserialize)]
pub(super) struct WireUsage {
    prompt_tokens: Option<Counter>,
    completion_tokens: Option<Counter>,
    #[serde(
        default,
        rename = "completion_tokens_details",
        deserialize_with = "output_details"
    )]
    reasoning_tokens: Option<Counter>,
    total_tokens: Option<Counter>,
    #[serde(default, deserialize_with = "prompt_details")]
    prompt_tokens_details: PromptDetails,
    cost: Option<Box<RawValue>>,
}

// A missing field leaves a previous SSE count in place. An explicit malformed
// value replaces it so we never estimate a stale partial answer. Use a
// per-response bound well above the request and response limits, leaving
// the full u64 range for device totals.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Counter(Option<u32>);

impl<'de> Deserialize<'de> for Counter {
    fn deserialize<D: serde::Deserializer<'de>>(input: D) -> Result<Self, D::Error> {
        let raw = <&RawValue>::deserialize(input)?;
        Ok(Self(raw.get().parse().ok()))
    }
}

fn count(field: Option<Counter>) -> Option<u64> {
    field?.0.map(u64::from)
}

// A malformed optional breakdown should never invalidate the metered total,
// answer or charge. Read the counter alone, including on usage-only SSE frames.
fn output_details<'de, D: serde::Deserializer<'de>>(input: D) -> Result<Option<Counter>, D::Error> {
    #[derive(Deserialize)]
    struct Details {
        reasoning_tokens: Option<Counter>,
    }
    let Some(raw) = Option::<&RawValue>::deserialize(input)? else {
        return Ok(None);
    };
    Ok(match serde_json::from_str::<Details>(raw.get()) {
        Ok(details) if raw.get().starts_with('{') => details.reasoning_tokens,
        _ => Some(Counter(None)),
    })
}

// Ignore incompatible optional metadata without rejecting completed text.
// Keep a usage-only frame recognizable to the stream decoder.
pub(super) fn wire_usage<'de, D: serde::Deserializer<'de>>(
    input: D,
) -> Result<Option<WireUsage>, D::Error> {
    let raw = Option::<&RawValue>::deserialize(input)?;
    Ok(raw.map(|raw| {
        if raw.get().starts_with('{')
            && let Ok(usage) = serde_json::from_str(raw.get())
        {
            return usage;
        }
        WireUsage {
            prompt_tokens_details: PromptDetails {
                invalid: true,
                ..Default::default()
            },
            ..Default::default()
        }
    }))
}

#[derive(Default, Deserialize)]
struct PromptDetails {
    cached_tokens: Option<Counter>,
    cache_write_tokens: Option<Counter>,
    // An unreadable object cannot be repaired by a partial update. A single
    // malformed field can be replaced by a later value for that same field.
    #[serde(skip)]
    invalid: bool,
}

// A compatible endpoint may send unrelated metadata in these optional fields.
// Malformed pricing details should suppress the estimate and leave text usable.
fn prompt_details<'de, D: serde::Deserializer<'de>>(input: D) -> Result<PromptDetails, D::Error> {
    let Some(raw) = Option::<&RawValue>::deserialize(input)? else {
        return Ok(PromptDetails::default());
    };
    if raw.get().starts_with('{')
        && let Ok(details) = serde_json::from_str(raw.get())
    {
        return Ok(details);
    }
    Ok(PromptDetails {
        invalid: true,
        ..PromptDetails::default()
    })
}

pub(super) fn nonstandard<'de, D: serde::Deserializer<'de>>(input: D) -> Result<bool, D::Error> {
    Ok(Option::<serde_json::Value>::deserialize(input)?.is_some_and(|tier| tier != "default"))
}

impl WireUsage {
    // SSE usage events are cumulative snapshots. A later event can supply only
    // the final cost or token total, and a repeated snapshot must not add to it.
    pub(super) fn merge(&mut self, next: Self) {
        // A revised input or output count supersedes a previously reported
        // total. Retain the total on frames that update only cost or cache.
        let changed = |old, new| matches!((old, new), (Some(a), Some(b)) if a != b);
        let revised_input = changed(self.prompt_tokens, next.prompt_tokens);
        let revised_output = changed(self.completion_tokens, next.completion_tokens);
        if revised_input || revised_output {
            self.total_tokens = None;
        }
        if revised_output || next.reasoning_tokens.is_some() {
            self.reasoning_tokens = next.reasoning_tokens;
        }
        self.prompt_tokens = next.prompt_tokens.or(self.prompt_tokens);
        self.completion_tokens = next.completion_tokens.or(self.completion_tokens);
        self.total_tokens = next.total_tokens.or(self.total_tokens);
        let details = next.prompt_tokens_details;
        let old = &mut self.prompt_tokens_details;
        old.invalid |= details.invalid;
        // An earlier breakdown describes the old prompt. Require a fresh
        // value for each previously supplied counter before pricing again.
        // Dropping the fields outright would silently bill all input as new.
        let merge_cache = |old: Option<Counter>, update: Option<Counter>| {
            update.or_else(|| old.map(|count| if revised_input { Counter(None) } else { count }))
        };
        old.cached_tokens = merge_cache(old.cached_tokens, details.cached_tokens);
        old.cache_write_tokens = merge_cache(old.cache_write_tokens, details.cache_write_tokens);
        if next.cost.is_some() {
            self.cost = next.cost;
        }
    }
}

pub(super) fn finalize(
    usage: Option<WireUsage>,
    provider: Provider,
    model: Option<&str>,
    nonstandard: bool,
) -> Option<Usage> {
    let raw = usage?;
    let details = raw.prompt_tokens_details;
    let prompt_tokens = count(raw.prompt_tokens);
    let completion_tokens = count(raw.completion_tokens);
    // A total can arrive before, with or after the breakdown, including in a
    // single JSON reply. Ignore impossible totals and let Usage::tokens derive
    // a replacement only when both components are known. Each fits in u32.
    let minimum = prompt_tokens.unwrap_or_default() + completion_tokens.unwrap_or_default();
    let total_tokens = count(raw.total_tokens).filter(|&total| total >= minimum);
    let cached = count(details.cached_tokens);
    let writes = count(details.cache_write_tokens).unwrap_or_default();
    // Use total minus output as an upper bound on cache reads and writes
    // without inventing a prompt count for pricing.
    let input_bound =
        prompt_tokens.or_else(|| total_tokens?.checked_sub(completion_tokens.unwrap_or_default()));
    let invalid_cache = details.invalid
        || matches!(details.cached_tokens, Some(Counter(None)))
        || matches!(details.cache_write_tokens, Some(Counter(None)))
        || input_bound.is_some_and(|input| cached.unwrap_or_default() + writes > input);
    let mut result = Usage {
        prompt_tokens,
        completion_tokens,
        reasoning_tokens: count(raw.reasoning_tokens)
            .filter(|&reasoning| completion_tokens.is_some_and(|output| reasoning <= output)),
        total_tokens,
        cached_tokens: cached.filter(|_| !invalid_cache),
        provider: Some(provider),
        cost_usd_nanos: None,
        estimate: None,
        estimate_issue: None,
        returned_model_differs: false,
    };
    match provider {
        // https://openrouter.ai/docs/guides/guides/usage-accounting
        // Account charge, not the upstream vendor's inference cost.
        Provider::OpenRouter => {
            result.cost_usd_nanos = raw.cost.as_deref().and_then(|cost| nanos(cost, 0))
        }
        Provider::OpenAI => {
            let parts = if nonstandard {
                Err(EstimateIssue::ServiceTier)
            } else if invalid_cache {
                Err(EstimateIssue::CacheCounts)
            } else if let Some(id) = model.filter(|id| !id.is_empty()) {
                estimate(id, &result, writes)
            } else {
                Err(EstimateIssue::MissingModel)
            };
            match parts.and_then(|p| {
                p.total()
                    .map(|total| (p, total))
                    .ok_or(EstimateIssue::Overflow)
            }) {
                Ok((parts, total)) => {
                    result.cost_usd_nanos = Some(total);
                    result.estimate = Some(Box::new(parts));
                }
                Err(issue) => result.estimate_issue = Some(issue),
            }
        }
        Provider::Compatible | Provider::WebUI => {}
    }
    Some(result)
}

// Input is already a validated JSON value. Accept only nonnegative numbers,
// including exponential notation. Apply the decimal scale before rounding
// (six places for a per-million price). Round once at the nanodollar boundary and
// never turn a positive amount below our precision into a reported free call.
pub(super) fn nanos(value: &RawValue, scale: u8) -> Option<u64> {
    let raw = value.get();
    if raw.len() > 64 || !raw.as_bytes().first()?.is_ascii_digit() {
        return None;
    }
    let (decimal, exponent) = match raw.split_once(['e', 'E']) {
        Some((decimal, exp)) => (decimal, exp.parse::<i32>().ok()?),
        None => (raw, 0),
    };
    let (integer, fraction) = decimal.split_once('.').unwrap_or((decimal, ""));
    let digits = format!("{integer}{fraction}");
    let digits = digits.trim_start_matches('0');
    if digits.is_empty() {
        return Some(0);
    }
    let shift = exponent.checked_add(9 + i32::from(scale) - fraction.len() as i32)?;
    if shift >= 0 {
        return digits
            .parse::<u64>()
            .ok()?
            .checked_mul(10u64.checked_pow(shift as u32)?);
    }
    let keep = digits.len().checked_sub(shift.unsigned_abs() as usize)?;
    let whole = if keep == 0 {
        0
    } else {
        digits[..keep].parse::<u64>().ok()?
    };
    let rounded = whole.checked_add(u64::from(digits.as_bytes()[keep] >= b'5'))?;
    (rounded != 0).then_some(rounded)
}

struct TextRates {
    input: u64,
    read: u64,
    output: u64,
    long_output: Option<u64>,
    cache_writes: bool,
}

// Standard Chat Completions text rates as of 2026-12-15.
// https://developers.openai.com/api/docs/pricing.md and individual model pages
// https://developers.openai.com/api/docs/models/{id} for older models and snapshots.
// Each triple is ordinary input, cached input and output in nanodollars per token.
// Exact IDs only: a newer snapshot or similarly named fine-tune may cost differently.
fn text_rates(model: &str) -> Result<TextRates, EstimateIssue> {
    let (input, read, output) = match model {
        "gpt-6.3-astra" | "gpt-6.2-astra" => (8_000, 400, 40_000),
        "gpt-6.2-sol" | "gpt-6.1-sol" => (2_000, 100, 10_000),
        "gpt-6.1-terra" => (1_000, 50, 5_000),
        "gpt-6-astra" => (10_000, 1_000, 50_000),
        "gpt-6-sol" => (2_000, 200, 10_000),
        "gpt-6-luna" => (100, 10, 500),
        "gpt-5.6-sol" | "gpt-5.5" | "gpt-5.5-2026-04-23" => (5_000, 500, 30_000),
        "gpt-5.6-terra" => (2_000, 200, 12_000),
        "gpt-5.6-luna" => (200, 20, 1_200),
        "gpt-5.4" | "gpt-5.4-2026-03-05" => (2_500, 250, 15_000),
        "gpt-5.4-mini" | "gpt-5.4-mini-2026-03-17" => (750, 75, 4_500),
        "gpt-5.4-nano" | "gpt-5.4-nano-2026-03-17" => (200, 20, 1_250),
        "gpt-5.2" | "gpt-5.2-2025-12-11" | "gpt-5.2-chat-latest" | "gpt-5.3-chat-latest" => {
            (1_750, 175, 14_000)
        }
        "gpt-5.1"
        | "gpt-5.1-2025-11-13"
        | "gpt-5.1-chat-latest"
        | "gpt-5"
        | "gpt-5-2025-08-07"
        | "gpt-5-chat-latest" => (1_250, 125, 10_000),
        "gpt-5-mini" | "gpt-5-mini-2025-08-07" => (250, 25, 2_000),
        "gpt-5-nano" | "gpt-5-nano-2025-08-07" => (50, 5, 400),
        "gpt-4.1" | "gpt-4.1-2025-04-14" | "o3" | "o3-2025-04-16" => (2_000, 500, 8_000),
        "gpt-4.1-mini" | "gpt-4.1-mini-2025-04-14" => (400, 100, 1_600),
        "gpt-4.1-nano" | "gpt-4.1-nano-2025-04-14" => (100, 25, 400),
        "gpt-4o" | "gpt-4o-2024-08-06" | "gpt-4o-2024-11-20" => (2_500, 1_250, 10_000),
        "gpt-4o-mini" | "gpt-4o-mini-2024-07-18" => (150, 75, 600),
        "o4-mini" | "o4-mini-2025-04-16" => (1_100, 275, 4_400),
        "o3-mini" | "o3-mini-2025-01-31" | "o1-mini" | "o1-mini-2024-09-12" => (1_100, 550, 4_400),
        "o1" | "o1-2024-12-17" => (15_000, 7_500, 60_000),
        _ => return Err(EstimateIssue::UnknownRate),
    };
    let cache_writes = model.starts_with("gpt-6") || model.starts_with("gpt-5.6-");
    let long_context = cache_writes
        || matches!(
            model,
            "gpt-5.5" | "gpt-5.5-2026-04-23" | "gpt-5.4" | "gpt-5.4-2026-03-05"
        );
    Ok(TextRates {
        input,
        read,
        output,
        long_output: long_context.then_some(output * 3 / 2),
        cache_writes,
    })
}

fn cost(tokens: u64, rate: u64) -> Result<u64, EstimateIssue> {
    tokens.checked_mul(rate).ok_or(EstimateIssue::Overflow)
}

impl webui::Server {
    pub fn has_openai_pricing(&self) -> bool {
        webui::completions::Target::resolve(self.clone())
            .is_ok_and(|target| provider(Some(&target)) == Provider::OpenAI)
    }

    /// Standard text prices for the exact direct API destination. The account
    /// catalog supplies IDs only, never prices or the identity of a provider.
    pub fn openai_rates(&self, model: &str) -> Option<super::ModelFacts> {
        let rates = text_rates(model).ok()?;
        if !self.has_openai_pricing() {
            return None;
        }
        Some(super::ModelFacts {
            input_per_million_nanos: Some(cost(1_000_000, rates.input).ok()?),
            output_per_million_nanos: Some(cost(1_000_000, rates.output).ok()?),
            conditional: rates.long_output.is_some(),
            ..Default::default()
        })
    }
}

impl super::Model {
    /// Local projection only. Reuse the same model IDs and long-context
    /// thresholds as the ledger, with no assumption of a cache hit.
    pub fn openai_sample_cost(&self, input: u32, output: u32) -> Option<u64> {
        let usage = Usage {
            prompt_tokens: Some(input.into()),
            completion_tokens: Some(output.into()),
            ..Default::default()
        };
        estimate(&self.id, &usage, 0).ok()?.total()
    }
}

impl Review {
    /// Output alone at the full reviewed token limit, in billionths of USD.
    /// Show a second amount only for a distinct long-context rate. The actual
    /// prompt token count and the model returned by the API are still unknown.
    pub fn output_cost_scenario(&self) -> Option<(u64, Option<u64>)> {
        if self.provider() != Provider::OpenAI {
            return None;
        }
        let rates = text_rates(self.model()).ok()?;
        let tokens = u64::from(self.reply_limit().0);
        let standard = cost(tokens, rates.output).ok()?;
        let long = match rates.long_output {
            Some(rate) if rate != rates.output => Some(cost(tokens, rate).ok()?),
            _ => None,
        };
        Some((standard, long))
    }
}

fn estimate(model: &str, usage: &Usage, writes: u64) -> Result<Estimate, EstimateIssue> {
    let prompt = usage.prompt_tokens.ok_or(EstimateIssue::TokenCounts)?;
    let completion = usage.completion_tokens.ok_or(EstimateIssue::TokenCounts)?;
    let cached = usage.cached_tokens.unwrap_or(0);
    let ordinary = prompt
        .checked_sub(cached)
        .and_then(|n| n.checked_sub(writes))
        .ok_or(EstimateIssue::CacheCounts)?;
    let rates = text_rates(model)?;
    if writes > 0 && !rates.cache_writes {
        return Err(EstimateIssue::CacheWriteRate);
    }
    let long_output = rates.long_output.filter(|_| prompt > 272_000);
    let (input, read, output) = if let Some(output) = long_output {
        (rates.input * 2, rates.read * 2, output)
    } else {
        (rates.input, rates.read, rates.output)
    };
    // https://developers.openai.com/api/docs/guides/prompt-caching
    // Chat uses the default 30-minute write rate. Completion already includes reasoning.
    Ok(Estimate {
        input: cost(ordinary, input)?,
        cache_read: cost(cached, read)?,
        cache_write: cost(writes, input * 5 / 4)?,
        output: cost(completion, output)?,
        long_context: long_output.is_some(),
        input_without_cache: if cached > 0 || writes > 0 {
            prompt.checked_mul(input)
        } else {
            None
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::openrouter::{Preferences, ReplyLimit, Task};

    const DIRECT: &str = "https://api.openai.com/v1/";

    fn review(model: &str, server: Option<(&str, bool)>) -> Review {
        let server = server.map(|(address, is_openai)| {
            serde_json::from_value(serde_json::json!({
                "address": address, "name": "OpenAI", "revision": 1, "is_openai": is_openai
            }))
            .unwrap()
        });
        Review::prepare_via(
            Task::Draft,
            Preferences {
                model: model.into(),
                require_zdr: false,
            },
            "show current load".into(),
            server,
        )
        .unwrap()
    }

    #[test]
    fn output_scenario_prices_only_the_reviewed_allowance_at_each_distinct_rate() {
        let review = review("gpt-5.4", Some((DIRECT, true)));
        assert_eq!(
            review.output_cost_scenario(),
            Some((61_440_000, Some(92_160_000)))
        );
        let expanded = review.with_reply_limit(ReplyLimit::CHOICES[2]);
        assert_eq!(
            expanded.output_cost_scenario(),
            Some((245_760_000, Some(368_640_000)))
        );
    }

    #[test]
    fn output_scenario_requires_an_exact_direct_openai_model_and_destination() {
        let direct =
            review("gpt-4.1", Some((DIRECT, true))).with_reply_limit(ReplyLimit::CHOICES[1]);
        assert_eq!(direct.output_cost_scenario(), Some((65_536_000, None)));
        for request in [
            review("gpt-5.4-unknown", Some((DIRECT, true))),
            review("gpt-5.4", Some(("https://example.org/v1/", true))),
            review("gpt-5.4", Some((DIRECT, false))),
            review("openai/gpt-5.4", None),
        ] {
            assert_eq!(request.output_cost_scenario(), None);
        }
    }

    fn json(provider: Provider, usage: &str) -> Usage {
        let body = format!(
            r#"{{"model":"gpt-5-mini-2025-08-07","choices":[{{"message":{{"content":"ok"}}}}],"usage":{usage}}}"#
        );
        crate::openrouter::parse_reply(body.as_bytes(), provider)
            .unwrap()
            .usage
            .unwrap()
    }

    #[test]
    fn compatible_route_counts_router_charges_only_at_the_reviewed_official_url() {
        let request = review(
            "openai/gpt-4.1",
            Some(("https://openrouter.ai/api/v1/", true)),
        );
        assert_eq!(request.request_destination(), crate::openrouter::CHAT);
        assert_eq!(request.provider(), Provider::OpenRouter);
        assert!(request.web_server().unwrap().is_openai());
        assert!(request.output_cost_scenario().is_none());
        for (wire, expected) in [
            (r#"{"cost":0.000012345}"#, Some(12_345)),
            (r#"{"cost":0}"#, Some(0)),
            (r#"{"total_tokens":12}"#, None),
        ] {
            let usage = json(request.provider(), wire);
            assert_eq!(usage.provider, Some(Provider::OpenRouter));
            assert_eq!(usage.cost_usd_nanos, expected);
        }
        for (address, api, expected) in [
            (
                "https://openrouter.ai.example.org/api/v1/",
                true,
                Provider::Compatible,
            ),
            (
                "https://openrouter.ai:8443/api/v1/",
                true,
                Provider::Compatible,
            ),
            (
                "https://openrouter.ai/private/api/v1/",
                true,
                Provider::Compatible,
            ),
            // A stored base without the final slash resolves to /api/chat/completions.
            ("https://openrouter.ai/api/v1", true, Provider::Compatible),
            ("https://api.openai.com/v1", true, Provider::Compatible),
            ("https://openrouter.ai/api/v1/", false, Provider::WebUI),
        ] {
            let other = review("gpt-4.1", Some((address, api)));
            assert_eq!(other.provider(), expected, "{address}");
            assert_eq!(
                json(other.provider(), r#"{"cost":12}"#).cost_usd_nanos,
                None
            );
        }
    }

    #[test]
    fn compare_returned_id_before_replacing_it_with_the_requested_label() {
        let answer = |provider, returned: Option<&str>| {
            let body = serde_json::json!({
                "model": returned,
                "choices": [{"message": {"content": "ok"}}],
                "usage": {"prompt_tokens": 10, "completion_tokens": 1, "returned_model_differs": true},
            });
            let mut reply =
                crate::openrouter::parse_reply(body.to_string().as_bytes(), provider).unwrap();
            reply.label_requested_model("OpenAI", "gpt-4.1");
            reply
        };
        let priced = answer(Provider::OpenAI, Some("gpt-4o-mini"));
        assert_eq!(priced.model.as_deref(), Some("OpenAI · gpt-4.1"));
        let usage = priced.usage.as_ref().unwrap();
        assert!(usage.returned_model_differs);
        assert_eq!(usage.cost_usd_nanos, Some(2100));
        let unpriced = answer(Provider::OpenAI, Some("private-unknown-id"));
        let usage = unpriced.usage.as_ref().unwrap();
        assert!(usage.returned_model_differs);
        assert_eq!(usage.estimate_issue, Some(EstimateIssue::UnknownRate));
        for reply in [priced, unpriced] {
            let encoded = serde_json::to_string(&reply).unwrap();
            assert!(!encoded.contains("private-unknown-id") && !encoded.contains("gpt-4o-mini"));
            let restored: crate::openrouter::Reply = serde_json::from_str(&encoded).unwrap();
            assert!(restored == reply);
        }
        for reply in [
            answer(Provider::OpenAI, Some("gpt-4.1")),
            answer(Provider::OpenAI, None),
            answer(Provider::Compatible, Some("gpt-4o-mini")),
            answer(Provider::WebUI, Some("gpt-4o-mini")),
        ] {
            let encoded = serde_json::to_string(&reply).unwrap();
            assert!(!encoded.contains("returned_model_differs"));
            let restored: crate::openrouter::Reply = serde_json::from_str(&encoded).unwrap();
            assert!(!restored.usage.unwrap().returned_model_differs);
        }
    }

    #[test]
    fn invalid_usage_metadata_does_not_discard_text_or_independent_charges() {
        for invalid in [
            r#""12""#,
            "false",
            "-1",
            "0.5",
            "{}",
            "18446744073709551615",
        ] {
            let wire = format!(
                r#"{{"prompt_tokens":{invalid},"completion_tokens":4,"total_tokens":16,"cost":0.003}}"#
            );
            let router = json(Provider::OpenRouter, &wire);
            assert_eq!(router.prompt_tokens, None);
            assert_eq!(router.completion_tokens, Some(4));
            assert_eq!(router.tokens(), Some(16));
            assert_eq!(router.cost_usd_nanos, Some(3_000_000));
            assert_eq!(json(Provider::OpenAI, &wire).cost_usd_nanos, None);
        }
        let other = json(
            Provider::Compatible,
            r#"{"total_tokens":18446744073709551615,"prompt_tokens":3,"completion_tokens":4}"#,
        );
        assert_eq!(other.tokens(), Some(7));
        for value in [
            r#""unknown""#,
            "true",
            "[12,4,16,null,1]",
            r#"{"total_tokens":4,"total_tokens":8}"#,
        ] {
            let usage = json(Provider::OpenAI, value);
            assert_eq!(usage.tokens(), None);
            assert_eq!(usage.cost_usd_nanos, None);
        }
        for cached in [13, u64::MAX] {
            let wire = format!(
                r#"{{"prompt_tokens":12,"completion_tokens":2,"prompt_tokens_details":{{"cached_tokens":{cached}}}}}"#
            );
            let usage = json(Provider::OpenAI, &wire);
            assert_eq!(usage.cached_tokens, None);
            assert_eq!(usage.tokens(), Some(14));
            assert_eq!(usage.cost_usd_nanos, None);
        }
    }

    #[test]
    fn missing_prompt_still_limits_cache_to_the_total_less_known_output() {
        for (reads, writes, valid) in [
            (20, 0, true),
            (20, 1, false),
            (13, 7, true),
            (50, 0, false),
            (u32::MAX, u32::MAX, false),
        ] {
            let wire = format!(
                r#"{{"total_tokens":100,"completion_tokens":80,"cost":0.1,"prompt_tokens_details":{{"cached_tokens":{reads},"cache_write_tokens":{writes}}}}}"#
            );
            let router = json(Provider::OpenRouter, &wire);
            assert_eq!(router.prompt_tokens, None);
            assert_eq!(router.completion_tokens, Some(80));
            assert_eq!(router.tokens(), Some(100));
            assert_eq!(router.cached_tokens, valid.then_some(u64::from(reads)));
            assert_eq!(router.cost_usd_nanos, Some(100_000_000));
            let direct = json(Provider::OpenAI, &wire);
            assert_eq!(direct.cost_usd_nanos, None);
            assert_eq!(
                direct.estimate_issue,
                Some(if valid {
                    EstimateIssue::TokenCounts
                } else {
                    EstimateIssue::CacheCounts
                })
            );
        }
    }

    #[test]
    fn reported_total_must_cover_known_components_without_changing_prices() {
        for (total, reported, effective) in [
            (0, None, 17),
            (16, None, 17),
            (17, Some(17), 17),
            (21, Some(21), 21),
        ] {
            let wire = format!(
                r#"{{"prompt_tokens":12,"completion_tokens":5,"total_tokens":{total},"cost":0.003}}"#
            );
            let usage = json(Provider::OpenRouter, &wire);
            assert_eq!(usage.total_tokens, reported);
            assert_eq!(usage.tokens(), Some(effective));
            assert_eq!(usage.cost_usd_nanos, Some(3_000_000));
            assert_eq!(json(Provider::OpenAI, &wire).cost_usd_nanos, Some(13_000));
        }
        for wire in [
            r#"{"prompt_tokens":12,"total_tokens":11}"#,
            r#"{"completion_tokens":5,"total_tokens":4}"#,
        ] {
            assert_eq!(json(Provider::Compatible, wire).tokens(), None);
        }
        let zero = r#"{"prompt_tokens":0,"completion_tokens":0,"total_tokens":0}"#;
        assert_eq!(json(Provider::OpenRouter, zero).total_tokens, Some(0));
    }

    #[test]
    fn router_takes_the_account_charge_even_when_it_is_zero() {
        for (raw, expected) in [
            ("0", Some(0)),
            ("0.000000001", Some(1)),
            ("1.2345678905", Some(1_234_567_891)),
            ("123e-7", Some(12_300)),
            ("9.99E+1", Some(99_900_000_000)),
            ("18446744073.709551615", Some(u64::MAX)),
            ("18446744073.709551616", None),
            ("-0.50", None),
            ("null", None),
            ("true", None),
            ("1e-11", None),
            ("1e200", None),
            ("{}", None),
        ] {
            let wire =
                format!(r#"{{"cost":{raw},"cost_details":{{"upstream_inference_cost":42}}}}"#);
            assert_eq!(
                json(Provider::OpenRouter, &wire).cost_usd_nanos,
                expected,
                "{raw}"
            );
        }
        assert_eq!(json(Provider::OpenRouter, "{}").cost_usd_nanos, None);
    }

    #[test]
    fn invalid_reasoning_details_do_not_damage_counts_prices_or_saved_usage() {
        for details in [
            r#"{"reasoning_tokens":6}"#,
            r#"{"reasoning_tokens":-1}"#,
            r#"{"reasoning_tokens":"3"}"#,
            r#"{"reasoning_tokens":3,"reasoning_tokens":2}"#,
            "true",
            "[4]",
            "null",
        ] {
            let wire = format!(
                r#"{{"prompt_tokens":10,"completion_tokens":5,"completion_tokens_details":{details},"cost":0.04}}"#
            );
            for provider in [Provider::OpenRouter, Provider::OpenAI] {
                let usage = json(provider, &wire);
                assert_eq!(usage.reasoning_tokens, None);
                assert_eq!(usage.tokens(), Some(15));
                assert!(usage.cost_usd_nanos.is_some());
                let encoded = serde_json::to_string(&usage).unwrap();
                assert!(!encoded.contains("reasoning_tokens"));
                assert_eq!(serde_json::from_str::<Usage>(&encoded).unwrap(), usage);
            }
        }
    }

    #[test]
    fn only_the_reviewed_destination_determines_pricing() {
        let wire = r#"{"prompt_tokens":1000,"completion_tokens":10,
            "prompt_tokens_details":{"cached_tokens":400},
            "completion_tokens_details":{"reasoning_tokens":8},
            "cost":0.25,"provider":"OpenRouter","cost_usd_nanos":7,
            "estimate":{"input":0,"cache_read":0,"cache_write":0,"output":7,"long_context":true}}"#;
        for (provider, expected) in [
            (Provider::OpenRouter, Some(250_000_000)),
            (Provider::OpenAI, Some(180_000)),
            (Provider::Compatible, None),
            (Provider::WebUI, None),
        ] {
            let result = json(provider, wire);
            assert_eq!(result.tokens(), Some(1010));
            assert_eq!(result.reasoning_tokens, Some(8));
            let stored = serde_json::to_string(&result).unwrap();
            assert_eq!(serde_json::from_str::<Usage>(&stored).unwrap(), result);
            assert_eq!(result.cached_tokens, Some(400));
            assert_eq!(result.provider, Some(provider));
            assert_eq!(result.cost_usd_nanos, expected);
            assert_eq!(result.estimate.is_some(), provider == Provider::OpenAI);
            if provider == Provider::OpenAI {
                let parts = result.estimate_breakdown().unwrap();
                assert_eq!(
                    (
                        parts.input,
                        parts.cache_read,
                        parts.cache_write,
                        parts.output
                    ),
                    (150_000, 10_000, 0, 20_000)
                );
                assert!(!parts.long_context);
            }
            let saved = serde_json::to_vec(&result).unwrap();
            assert_eq!(serde_json::from_slice::<Usage>(&saved).unwrap(), result);
        }
        let old: Usage = serde_json::from_str(r#"{"total_tokens":23}"#).unwrap();
        assert_eq!(old.tokens(), Some(23));
        assert_eq!(old.provider, None);
        assert_eq!(old.cost_usd_nanos, None);
        assert!(old.estimate_breakdown().is_none());
    }

    #[test]
    fn long_context_uses_all_input_and_changes_only_listed_rates() {
        let mut usage = Usage {
            prompt_tokens: Some(272_000),
            cached_tokens: Some(2_000),
            completion_tokens: Some(100),
            ..Usage::default()
        };
        let ordinary = estimate("gpt-5.4", &usage, 0).unwrap();
        assert_eq!(ordinary.total(), Some(677_000_000));
        assert_eq!(ordinary.cache_savings(), Some(4_500_000));
        assert!(!ordinary.long_context);
        usage.prompt_tokens = Some(272_001);
        let long = estimate("gpt-5.4", &usage, 0).unwrap();
        assert!(long.long_context);
        assert_eq!(long.total(), Some(1_353_255_000));
        assert_eq!(long.cache_savings(), Some(9_000_000));
        assert_eq!(
            estimate("gpt-4.1", &usage, 0).unwrap().total(),
            Some(541_802_000)
        );
        // Writes and reads each replace ordinary input tokens.
        usage.prompt_tokens = Some(5_000);
        let parts = estimate("gpt-5.6-sol", &usage, 1_000).unwrap();
        assert_eq!(parts.total(), Some(20_250_000));
        assert_eq!(parts.cache_write, 6_250_000);
        assert_eq!(parts.input_without_cache, Some(25_000_000));
        assert_eq!(parts.cache_savings(), Some(7_750_000));
        assert_eq!(
            estimate("gpt-5.6-sol", &usage, 3_001),
            Err(EstimateIssue::CacheCounts)
        );
    }

    #[test]
    fn cache_comparison_keeps_the_actual_price_and_requires_a_recorded_baseline() {
        let mut usage = Usage {
            prompt_tokens: Some(1_000),
            completion_tokens: Some(100),
            ..Usage::default()
        };
        let plain = estimate("gpt-6-sol", &usage, 0).unwrap();
        assert_eq!(plain.total(), Some(3_000_000));
        assert!(plain.input_without_cache.is_none());
        let writes = estimate("gpt-6-sol", &usage, 100).unwrap();
        assert_eq!(writes.total(), Some(3_050_000));
        assert_eq!(writes.cache_savings(), Some(-50_000));
        usage.cached_tokens = Some(25);
        let even = estimate("gpt-6-sol", &usage, 90).unwrap();
        assert_eq!(even.total(), plain.total());
        assert_eq!(even.cache_savings(), Some(0));

        let old: Estimate = serde_json::from_str(
            r#"{"input":1800000,"cache_read":0,"cache_write":250000,"output":1000000,"long_context":false}"#,
        )
        .unwrap();
        assert_eq!(old.total(), writes.total());
        assert!(old.cache_savings().is_none());
        assert!(
            !serde_json::to_string(&old)
                .unwrap()
                .contains("input_without_cache")
        );
    }

    #[test]
    fn unpriced_reason_is_local_and_round_trips_without_recalculating() {
        for (wire, reason) in [
            (
                r#"{"total_tokens":8,"estimate_issue":"ServiceTier"}"#,
                EstimateIssue::TokenCounts,
            ),
            (
                r#"{"prompt_tokens":5,"completion_tokens":3,"prompt_tokens_details":{"cached_tokens":9}}"#,
                EstimateIssue::CacheCounts,
            ),
            (
                r#"{"prompt_tokens":5,"completion_tokens":3,"prompt_tokens_details":{"cache_write_tokens":2}}"#,
                EstimateIssue::CacheWriteRate,
            ),
        ] {
            let usage = json(Provider::OpenAI, wire);
            assert_eq!(usage.estimate_issue, Some(reason));
            assert_eq!(usage.tokens(), Some(8));
            assert!(usage.cost_usd_nanos.is_none() && usage.estimate.is_none());
            assert_eq!(
                serde_json::from_slice::<Usage>(&serde_json::to_vec(&usage).unwrap()).unwrap(),
                usage
            );
            assert_eq!(json(Provider::OpenRouter, wire).estimate_issue, None);
        }
        let wire = br#"{"choices":[{"message":{"content":"ok"}}],"usage":{"prompt_tokens":5,"completion_tokens":3}}"#;
        let reply = crate::openrouter::parse_reply(wire, Provider::OpenAI).unwrap();
        assert_eq!(
            reply.usage.unwrap().estimate_issue,
            Some(EstimateIssue::MissingModel)
        );
    }

    #[test]
    fn unsupported_rates_incomplete_usage_and_overflow_remain_unpriced() {
        for (model, tier) in [
            ("gpt-4o-unknown", "null"),
            ("gpt-5.4", r#""flex""#),
            ("gpt-5.4", r#""priority""#),
            ("gpt-5.4", r#""other""#),
            ("gpt-5.4", "42"),
        ] {
            let raw = format!(
                r#"{{"model":"{model}","service_tier":{tier},"choices":[{{"message":{{"content":"ok"}}}}],"usage":{{"prompt_tokens":5,"completion_tokens":2}}}}"#
            );
            let usage = crate::openrouter::parse_reply(raw.as_bytes(), Provider::OpenAI)
                .unwrap()
                .usage
                .unwrap();
            assert_eq!(usage.cost_usd_nanos, None);
            assert_eq!(usage.tokens(), Some(7));
            assert_eq!(
                usage.estimate_issue,
                Some(if tier == "null" {
                    EstimateIssue::UnknownRate
                } else {
                    EstimateIssue::ServiceTier
                })
            );
        }
        for wire in [
            r#"{"total_tokens":100}"#,
            r#"{"prompt_tokens":12,"completion_tokens":7,"prompt_tokens_details":"unknown"}"#,
            r#"{"prompt_tokens":12,"completion_tokens":7,"prompt_tokens_details":[4,0]}"#,
            r#"{"prompt_tokens":12,"completion_tokens":7,"prompt_tokens_details":{"cached_tokens":13}}"#,
            r#"{"prompt_tokens":18446744073709551615,"completion_tokens":7}"#,
        ] {
            assert_eq!(json(Provider::OpenAI, wire).cost_usd_nanos, None);
        }
    }
}
