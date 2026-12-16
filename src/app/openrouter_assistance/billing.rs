//! On-demand, device-local usage totals. Re-rendering a reply never writes data.
use super::*;
use chrono::NaiveDate;
use openrouter::ledger::budget::{Setting, Target};
use openrouter::ledger::{self, Ledger, Period, Provider, Totals};

mod comparison;
mod daily;
mod dates;
mod reminder;
pub use reminder::Notice;

pub(super) fn usd(nanos: u64) -> String {
    usd_total(nanos.into())
}

fn usd_total(nanos: u128) -> String {
    let digits = format!("{:09}", nanos % 1_000_000_000);
    let end = digits.trim_end_matches('0').len().max(2);
    format!("${}.{}", nanos / 1_000_000_000, &digits[..end])
}

pub(super) fn price(reply: &Reply) -> String {
    price_for_usage(reply.usage.as_ref())
}

impl PageState {
    fn output_prices(&self, review: &Review) -> Option<(u64, Option<u64>)> {
        if review.web_server().is_some() {
            return review.output_cost_scenario();
        }
        let facts = self.catalog_facts(review.model())?;
        Some((facts.output_at_limit(review.reply_limit())?, None))
    }

    pub(super) fn output_preview(&self, review: &Review) -> Option<String> {
        let (standard, long) = self.output_prices(review)?;
        let mut amount = usd(standard);
        if review.web_server().is_none() {
            return Some(format!(
                "OpenRouter output at the reply limit · {amount} at catalog rates · Input and fees separate"
            ));
        }
        if let Some(long) = long {
            amount.push_str(&format!(" standard or {} with long context", usd(long)));
        }
        Some(format!(
            "Estimated output at the reply limit · {amount} · Input billed separately"
        ))
    }
}

/// Revisiting a reply uses its original counts and charge, including when
/// the active model has since changed. No counters are updated here.
pub(super) fn usage_view(reply: &Reply) -> View {
    let counts = reply.usage.as_ref().and_then(tokens);
    StackPanel::new().spacing(3.0).children((
        counts.map_or_else(View::empty, |text| {
            TextBlock::new()
                .text(text)
                .text_wrapping(TextWrapping::Wrap)
                .into()
        }),
        TextBlock::new()
            .text(price(reply))
            .text_wrapping(TextWrapping::Wrap),
        reply
            .usage
            .as_ref()
            .and_then(estimate_line)
            .map_or_else(View::empty, |line| {
                TextBlock::new()
                    .text(line)
                    .font_size(12.0)
                    .text_wrapping(TextWrapping::Wrap)
                    .into()
            }),
    ))
}

fn estimate_line(usage: &openrouter::Usage) -> Option<String> {
    let parts = usage.estimate_breakdown()?;
    let mut line = vec![format!("Uncached input {}", usd(parts.input))];
    if parts.cache_read > 0 {
        line.push(format!("Cache reads {}", usd(parts.cache_read)));
    }
    if parts.cache_write > 0 {
        line.push(format!("Cache writes {}", usd(parts.cache_write)));
    }
    line.push(format!("Output {}", usd(parts.output)));
    if parts.long_context {
        line.push("Long-context rates".into());
    }
    if let Some(savings) = parts.cache_savings() {
        let amount = usd_total(savings.unsigned_abs());
        line.push(match savings {
            0 => "Caching left estimated input cost unchanged".into(),
            n if n > 0 => format!("Caching lowered estimated input cost by {amount}"),
            _ => format!("Caching raised estimated input cost by {amount}"),
        });
    }
    Some(line.join(" · "))
}

fn price_for_usage(usage: Option<&openrouter::Usage>) -> String {
    use openrouter::EstimateIssue;
    let Some(usage) = usage else {
        return "Cost unavailable · No usage data".into();
    };
    let reason = match (usage.provider, usage.cost_usd_nanos) {
        (Some(Provider::OpenRouter), Some(amount)) => return format!("Charged {}", usd(amount)),
        (Some(Provider::OpenAI), Some(amount)) => {
            if usage.returned_model_differs {
                return format!(
                    "Estimated {} · OpenAI list prices for the returned model",
                    usd(amount)
                );
            }
            return format!("Estimated {} · OpenAI list prices", usd(amount));
        }
        (Some(Provider::OpenRouter), None) => "OpenRouter supplied no usable charge",
        (Some(Provider::OpenAI), None) => match usage.estimate_issue {
            Some(EstimateIssue::ServiceTier) => "Only standard OpenAI rates are available",
            Some(EstimateIssue::MissingModel) => "OpenAI returned no model ID",
            Some(EstimateIssue::UnknownRate) if usage.returned_model_differs => {
                "No local rate for the returned model"
            }
            Some(EstimateIssue::UnknownRate) => "No local rate for this OpenAI model",
            Some(EstimateIssue::TokenCounts) => "Missing or invalid input or output counts",
            Some(EstimateIssue::CacheCounts) => "Invalid usage or cache details",
            Some(EstimateIssue::CacheWriteRate) => "No cache write rate for this model",
            Some(EstimateIssue::Overflow) => "Estimate exceeds the supported range",
            Some(EstimateIssue::Unknown) | None => "No OpenAI estimate recorded",
        },
        (Some(Provider::Compatible), _) => "No pricing for compatible servers",
        (Some(Provider::WebUI), _) => "No pricing for Open WebUI",
        (None, _) => "No pricing source recorded",
    };
    format!("Cost unavailable · {reason}")
}

pub(super) fn account_empty_answer(provider: Provider, error: anyhow::Error) -> anyhow::Error {
    let Some(answer) = error.downcast_ref::<openrouter::EmptyAnswer>() else {
        return error;
    };
    let recorded = ledger::record(provider, Some(&answer.usage)).is_ok();
    anyhow::Error::msg(empty_answer_status(answer, recorded))
}

fn empty_answer_status(answer: &openrouter::EmptyAnswer, recorded: bool) -> String {
    let recorded = if recorded {
        "Usage recorded"
    } else {
        "Could not add usage to local totals"
    };
    let usage = &answer.usage;
    let price = price_for_usage(Some(usage));
    let counts = tokens(usage).map_or_else(String::new, |s| format!(" · {s}"));
    let hint = if answer.truncated {
        " Try a shorter question or a higher reply limit."
    } else {
        ""
    };
    format!("{answer} {recorded} · {price}{counts}.{hint} Review again to retry.")
}

pub(super) fn tokens(usage: &openrouter::Usage) -> Option<String> {
    let mut pieces = Vec::new();
    for (value, label) in [
        (usage.prompt_tokens, "input"),
        (usage.completion_tokens, "output"),
        (usage.tokens(), "total"),
        (usage.cached_tokens.filter(|&n| n > 0), "cached"),
    ] {
        if let Some(tokens) = value {
            let mut item = format!("{tokens} {label}");
            if label == "output"
                && let Some(n) = usage.reasoning_tokens.filter(|&n| n > 0 && n <= tokens)
            {
                item.push_str(&format!(" ({n} reasoning)"));
            }
            pieces.push(item);
        }
    }
    (!pieces.is_empty()).then(|| format!("Tokens {}", pieces.join(" · ")))
}

pub(super) fn conversation(turns: &[Turn]) -> Option<String> {
    if turns.len() < 2 {
        return None;
    }
    let totals = Totals::conversation(turns.iter().map(|t| &t.reply)).ok()?;
    if totals.token_replies == 0 && totals.priced_replies + totals.estimated_replies == 0 {
        return None;
    }
    Some(caption("Current conversation", totals))
}

fn caption(label: &str, totals: Totals) -> String {
    let count = totals.replies;
    let mut pieces = vec![
        label.into(),
        format!("{count} {}", if count == 1 { "reply" } else { "replies" }),
    ];
    append_usage(&mut pieces, totals);
    pieces.join(" · ")
}

// These are two distinct requests for the same question. Each includes
// any resubmitted context, but earlier replies are not separate charges here.
pub(super) fn opinion_usage(original: &Reply, second: &Reply) -> Option<String> {
    let totals = Totals::conversation([original, second]).ok()?;
    if totals.token_replies == 0 && totals.unpriced_replies() == 2 {
        return None;
    }
    let mut pieces = vec!["Both requests".into()];
    append_usage(&mut pieces, totals);
    let basis = match (totals.priced_replies, totals.estimated_replies) {
        (2, 0) => "Second charge",
        (0, 2) => "Second estimate",
        _ => return Some(pieces.join(" · ")),
    };
    let first = original.usage.as_ref()?.cost_usd_nanos?;
    let next = second.usage.as_ref()?.cost_usd_nanos?;
    if first == next {
        pieces.push(format!("{basis} unchanged"));
    } else {
        let direction = if next < first { "less" } else { "more" };
        pieces.push(format!("{basis} {} {direction}", usd(first.abs_diff(next))));
    }
    Some(pieces.join(" · "))
}

fn append_usage(pieces: &mut Vec<String>, totals: Totals) {
    let missing = totals.unmetered_replies();
    if totals.token_replies > 0 {
        // Partial replies may contribute cache reads without a token total.
        // Only show a subset when the two counters cover the same replies.
        if missing > 0 {
            pieces.push(format!("{} known tokens", totals.total_tokens));
        } else if totals.total_tokens > 0 && totals.has_token_breakdown() {
            pieces.push(format!(
                "{} tokens ({} input, {} output)",
                totals.total_tokens, totals.prompt_tokens, totals.completion_tokens
            ));
        } else {
            pieces.push(format!("{} tokens", totals.total_tokens));
        }
        if missing == 0 && (1..=totals.total_tokens).contains(&totals.cached_tokens) {
            pieces.push(format!("{} cached", totals.cached_tokens));
        }
    }
    if missing > 0 {
        pieces.push(format!("{missing} without a token total"));
    }
    append_costs(pieces, totals);
}

fn provider_caption(provider: Provider, totals: Totals) -> String {
    let mut text = caption(provider.label(), totals);
    let (count, average) = match provider {
        Provider::OpenRouter => (totals.priced_replies, totals.average_charge_nanos()),
        Provider::OpenAI => (totals.estimated_replies, totals.average_estimate_nanos()),
        _ => return text,
    };
    if count > 1 {
        let amount = average.map(usd).unwrap_or_else(|| "<$0.000000001".into());
        text.push_str(&format!(
            " · Average {amount} across {count} priced replies"
        ));
    }
    text
}

/// A projection of this conversation only. Branches can share past replies,
/// so the list must never add the costs of its entries together.
pub(super) fn recorded_cost<'a>(replies: impl Iterator<Item = &'a Reply>) -> Option<String> {
    let totals = Totals::conversation(replies).ok()?;
    if totals.replies == 0 {
        return None;
    }
    if totals.priced_replies == 0 && totals.estimated_replies == 0 {
        return Some("Unpriced".into());
    }
    let mut pieces = Vec::new();
    append_costs(&mut pieces, totals);
    Some(pieces.join(" · "))
}

fn append_costs(pieces: &mut Vec<String>, totals: Totals) {
    if totals.priced_replies > 0 {
        pieces.push(format!("Charged {}", usd(totals.cost_usd_nanos)));
    }
    if totals.estimated_replies > 0 {
        pieces.push(format!("Estimated {}", usd(totals.estimated_usd_nanos)));
    }
    if totals.unpriced_replies() > 0 {
        pieces.push(format!("{} unpriced", totals.unpriced_replies()));
    }
}

#[derive(Default)]
pub(super) struct Panel {
    snapshot: Option<Arc<Ledger>>,
    setting: Option<Setting>,
    draft: Option<String>,
    period: Period,
    provider: Option<Provider>,
    custom: Option<dates::Range>,
    comparing: bool,
    expanded: bool,
    day: Option<NaiveDate>,
    confirm: bool,
    ticket: Arc<()>,
}

pub struct Action(Arc<()>, Edit);

#[derive(Clone)]
enum Edit {
    Start,
    Amount(String),
    Dismiss,
    Save(Option<Target>),
    Disable,
    Load,
    Close,
    Period(Option<usize>),
    Provider(Option<usize>),
    Date(dates::Bound, String),
    Compare(bool),
    Expand(bool),
    Day(NaiveDate),
    Confirm,
    Cancel,
    Clear,
}

enum Request {
    Load,
    Clear(Arc<Ledger>),
    Save(Setting, Option<Target>),
}

impl Panel {
    pub(super) fn loaded(&mut self, ledger: Ledger, setting: Option<Setting>) {
        self.snapshot = Some(Arc::new(ledger));
        self.setting = setting;
        self.draft = None;
        self.confirm = false;
        self.ticket = Arc::new(());
    }

    fn can_reset(&self) -> bool {
        self.provider.is_none()
            && self.custom.is_none()
            && self.period == Period::SinceReset
            && self
                .snapshot
                .as_ref()
                .is_some_and(|s| s.totals().replies > 0)
    }

    fn apply(&mut self, Action(ticket, edit): Action) -> Option<Request> {
        if !Arc::ptr_eq(&ticket, &self.ticket) {
            return None;
        }
        let mut request = None;
        match edit {
            Edit::Amount(text) if self.draft.is_some() => {
                self.draft = Some(text);
                // TextChanged may queue multiple keystrokes from one editor.
                return None;
            }
            Edit::Dismiss if self.draft.is_some() => self.draft = None,
            Edit::Disable if self.draft.is_some() && self.setting?.target().is_some() => {
                request = Some(Request::Save(self.setting?, None));
            }
            Edit::Save(Some(target))
                if self.draft.as_ref()?.parse().ok() == Some(target)
                    && self.setting?.target() != Some(target) =>
            {
                request = Some(Request::Save(self.setting?, Some(target)));
            }
            _ if self.draft.is_some() => return None,
            Edit::Start if !self.confirm && self.snapshot.is_some() => {
                self.draft = Some(
                    self.setting?
                        .target()
                        .map(Target::dollars)
                        .unwrap_or_default(),
                );
            }
            Edit::Load if !self.confirm => request = Some(Request::Load),
            Edit::Close if !self.confirm => *self = Self::default(),
            Edit::Provider(Some(index)) if !self.confirm && self.snapshot.is_some() => {
                let provider = match index {
                    0 => None,
                    _ => Some(*Provider::ALL.get(index - 1)?),
                };
                if self.provider == provider {
                    return None;
                }
                self.provider = provider;
            }
            Edit::Period(Some(index)) if !self.confirm && self.snapshot.is_some() => {
                if self.period_index() == Some(index) {
                    return None;
                }
                if index == Period::ALL.len() {
                    self.custom = Some(dates::Range::default());
                } else {
                    self.period = *Period::ALL.get(index)?;
                    self.custom = None;
                }
                self.comparing = false;
                self.day = None;
            }
            Edit::Date(bound, text) if !self.confirm => {
                if self.custom.as_mut()?.set(bound, text) {
                    self.comparing = false;
                    self.expanded = false;
                    self.day = None;
                }
                // Keep accepting queued keystrokes from these editors.
                return None;
            }
            Edit::Compare(open)
                if self.snapshot.is_some()
                    && (self.custom.is_some() || self.period != Period::SinceReset)
                    && !self.confirm
                    && self.comparing != open =>
            {
                self.comparing = open;
            }
            Edit::Expand(open) if self.snapshot.is_some() && !self.confirm => {
                if open == self.expanded {
                    return None;
                }
                self.expanded = open;
            }
            Edit::Day(date) if self.expanded && !self.confirm => {
                if self.day == Some(date) {
                    return None;
                }
                self.day = Some(date);
            }
            Edit::Confirm if !self.confirm && self.can_reset() => self.confirm = true,
            Edit::Cancel if self.confirm => self.confirm = false,
            Edit::Clear if self.confirm && self.can_reset() => {
                self.confirm = false;
                request = Some(Request::Clear(self.snapshot.clone()?));
            }
            _ => return None,
        }
        // A queued reset or period change must still belong to the view
        // that generated it, even after cancelling and confirming again.
        self.ticket = Arc::new(());
        request
    }

    pub(super) fn fields(
        &self,
        id: TabId,
        ctx: &ViewContext<TerminalApp>,
        idle: bool,
        fields: &mut Vec<KeyedView>,
    ) {
        let available = idle && self.draft.is_none();
        let button = |label: &'static str, edit: Edit| {
            let ticket = self.ticket.clone();
            Button::new()
                .is_enabled(available)
                .on_click(ctx.callback(move |_| {
                    message(super::Action::Billing(
                        id,
                        Action(ticket.clone(), edit.clone()),
                    ))
                }))
                .content(label)
        };
        let Some(current) = &self.snapshot else {
            fields.push(KeyedView::new(
                "billing",
                button("Usage on this device", Edit::Load),
            ));
            return;
        };
        // Keep the full snapshot for reminders, refresh and confirmed resets.
        let filtered = self.provider.map(|provider| current.for_provider(provider));
        let selected = filtered.as_ref().unwrap_or(current);
        let reports = match &self.custom {
            Some(dates) => dates.reports(selected),
            None => Ok(selected.report_with_previous(self.period)),
        };
        let range = match (&self.custom, &reports) {
            (None, Ok((report, _))) => match (report.from, report.through) {
                (Some(from), Some(through)) if from == through => format!("{from} · Local date"),
                (Some(from), Some(through)) => format!("{from} to {through} · Local dates"),
                _ if self.provider.is_some() => "Since reset".to_owned(),
                _ => "All recorded replies".to_owned(),
            },
            _ => "Local dates · YYYY-MM-DD".to_owned(),
        };
        let ticket = self.ticket.clone();
        let provider_ticket = ticket.clone();
        let label = "Usage period";
        fields.push(KeyedView::new(
            "usage-period",
            Grid::new()
                .columns([GridLength::Auto, GridLength::Auto, GridLength::Auto, GridLength::STAR])
                .column_spacing(8.0)
                .children((
                    TextBlock::new()
                        .text(label)
                        .vertical_alignment(VerticalAlignment::Center),
                    ComboBox::new()
                        .grid_column(1)
                        .automation_name(label)
                        .items_source(
                            Period::ALL
                                .map(|p| p.label())
                                .into_iter()
                                .chain(["Custom dates"]),
                        )
                        .selected_index(self.period_index())
                        .is_enabled(available && !self.confirm)
                        .on_selection_changed(ctx.callback(move |index: Option<usize>| {
                            message(super::Action::Billing(
                                id,
                                Action(ticket.clone(), Edit::Period(index)),
                            ))
                        })),
                    ComboBox::new()
                        .grid_column(2)
                        .automation_name("Usage provider")
                        .items_source(std::iter::once("All providers").chain(Provider::ALL.map(Provider::label)))
                        .selected_index(self.provider.map_or(0, |provider| provider as usize + 1))
                        .is_enabled(available && !self.confirm)
                        .on_selection_changed(ctx.callback(move |index: Option<usize>| {
                            message(super::Action::Billing(
                                id,
                                Action(provider_ticket.clone(), Edit::Provider(index)),
                            ))
                        }))
                        .tooltip_with(title_tools::below("Filter usage and comparisons by provider. Monthly reminders include all providers.")),
                    TextBlock::new()
                        .grid_column(3)
                        .text(range)
                        .text_wrapping(TextWrapping::Wrap)
                        .vertical_alignment(VerticalAlignment::Center),
                )),
        ));
        if let Some(dates) = &self.custom {
            fields.push(dates.fields(id, self.ticket.clone(), ctx, available));
        }
        match &reports {
            Ok((report, _)) => fields.push(line(
                "usage-local",
                self.provider.map_or_else(
                    || caption("All providers", report.totals),
                    |provider| provider_caption(provider, report.totals),
                ),
            )),
            Err(hint) => fields.push(line("usage-date-error", hint)),
        }
        self.reminder_fields(current, id, ctx, idle, fields);
        if let Ok((report, previous)) = reports {
            for provider in Provider::ALL {
                let used = report.provider(provider);
                if self.provider.is_none() && used.replies > 0 {
                    fields.push(line(
                        &format!("cost-{}", provider.label()),
                        provider_caption(provider, used),
                    ));
                }
            }
            if let Some(previous) = previous {
                fields.push(KeyedView::new(
                    "usage-comparison",
                    self.comparison(&previous, &report, id, ctx),
                ));
            } else if self.custom.is_some() || self.period != Period::SinceReset {
                fields.push(line(
                    "usage-history-limit",
                    "The previous period extends beyond the last 90 local dates.",
                ));
            }
            if report.daily.len() > 1 && report.totals.replies > 0 {
                fields.push(KeyedView::new(
                    "usage-daily",
                    self.chart(&report, id, ctx, available),
                ));
            }
            if report.undated_replies > 0 {
                let count = report.undated_replies;
                let noun = if count == 1 {
                    "reply appears"
                } else {
                    "replies appear"
                };
                fields.push(line(
                    "usage-undated",
                    format!("{count} undated {noun} only in “Since reset”."),
                ));
            }
        }
        fields.push(line("usage-scope", "Completed replies for this Windows user. OpenRouter reports charges. OpenAI estimates use standard text rates. Missing usage, interrupted requests and other clients can make totals differ from your bill."));
        if self.confirm {
            fields.push(line("confirm-reset", "Clear usage for all providers and all periods on this device? This restarts monthly tracking. Your reminder and saved replies stay intact."));
        }
        fields.push(KeyedView::new(
            "billing",
            StackPanel::new()
                .orientation(Orientation::Horizontal)
                .spacing(8.0)
                .children((
                    if self.confirm {
                        button("Keep totals", Edit::Cancel)
                    } else {
                        button("Hide usage", Edit::Close)
                    },
                    if !self.confirm {
                        button("Refresh usage", Edit::Load)
                    } else {
                        View::empty()
                    },
                    if self.confirm {
                        button("Clear all totals", Edit::Clear)
                    } else if self.can_reset() {
                        button("Reset usage…", Edit::Confirm)
                    } else {
                        View::empty()
                    },
                )),
        ));
    }
}

impl PageState {
    pub(super) fn billing_action(
        &mut self,
        id: TabId,
        action: Action,
        ctx: &ComponentContext<TerminalApp>,
    ) {
        match self.billing.apply(action) {
            Some(Request::Clear(snapshot)) => {
                let (ticket, _) = self.begin("Clearing local usage…", false);
                run(ctx, id, ticket, move |_| {
                    Ok(Outcome::Usage(snapshot.clear()?, Setting::load().ok()))
                });
            }
            Some(Request::Load) => {
                let (ticket, _) = self.begin("Reading local usage…", false);
                run(ctx, id, ticket, move |_| {
                    Ok(Outcome::Usage(ledger::load()?, Setting::load().ok()))
                });
            }
            Some(Request::Save(previous, target)) => {
                let (ticket, _) = self.begin("Updating monthly reminder…", false);
                run(ctx, id, ticket, move |_| {
                    let ledger = ledger::load()?;
                    Ok(Outcome::Usage(ledger, Some(previous.save(target)?)))
                });
            }
            None => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_preview_prices_only_the_output_allowance_and_expires_with_approval() {
        let server: openrouter::webui::Server = serde_json::from_value(serde_json::json!({
            "address":"https://api.openai.com/v1/", "name":"OpenAI", "revision":1, "is_openai":true
        }))
        .unwrap();
        let review = |model: &str| {
            Review::prepare_via(
                Task::Draft,
                Preferences {
                    model: model.into(),
                    ..Default::default()
                },
                "show memory use".into(),
                Some(server.clone()),
            )
            .unwrap()
        };
        let mut page = PageState::default();
        page.review = Some(review("gpt-5.4"));
        assert_eq!(
            page.output_preview(page.review.as_ref().unwrap())
                .as_deref(),
            Some(
                "Estimated output at the reply limit · $0.06144 standard or $0.09216 with long context · Input billed separately"
            )
        );
        page.change_reply_limit(openrouter::ReplyLimit::CHOICES[1]);
        assert!(page.review.is_none());
        let next = review("gpt-4.1").with_reply_limit(page.reply_limit);
        assert_eq!(
            page.output_preview(&next).as_deref(),
            Some("Estimated output at the reply limit · $0.065536 · Input billed separately")
        );
        assert!(page.output_preview(&review("unlisted")).is_none());
    }

    #[test]
    fn unpriced_replies_explain_the_origin_without_guessing_a_charge() {
        let mut usage = openrouter::Usage::default();
        assert_eq!(price_for_usage(None), "Cost unavailable · No usage data");
        assert!(price_for_usage(Some(&usage)).contains("No pricing source"));
        usage.provider = Some(Provider::OpenRouter);
        assert!(price_for_usage(Some(&usage)).contains("no usable charge"));
        usage.cost_usd_nanos = Some(0);
        assert_eq!(price_for_usage(Some(&usage)), "Charged $0.00");
        usage.provider = Some(Provider::Compatible);
        assert!(price_for_usage(Some(&usage)).contains("No pricing for compatible servers"));
        usage.provider = Some(Provider::WebUI);
        assert!(price_for_usage(Some(&usage)).contains("No pricing for Open WebUI"));
        usage.cost_usd_nanos = None;
        usage.provider = Some(Provider::OpenAI);
        assert!(price_for_usage(Some(&usage)).contains("No OpenAI estimate recorded"));
        usage.estimate_issue = Some(openrouter::EstimateIssue::UnknownRate);
        assert!(price_for_usage(Some(&usage)).contains("No local rate"));
    }

    #[test]
    fn only_show_the_original_breakdown_when_it_agrees_with_the_direct_estimate() {
        let mut usage = openrouter::Usage {
            provider: Some(Provider::OpenAI),
            cost_usd_nanos: Some(12_100_001),
            ..Default::default()
        };
        assert!(estimate_line(&usage).is_none());
        usage.estimate = Some(Box::new(openrouter::Estimate {
            input: 10_000_000,
            cache_read: 1,
            cache_write: 100_000,
            output: 2_000_000,
            long_context: true,
            input_without_cache: None,
        }));
        assert_eq!(
            estimate_line(&usage).as_deref(),
            Some(
                "Uncached input $0.01 · Cache reads $0.000000001 · Cache writes $0.0001 · Output $0.002 · Long-context rates"
            )
        );
        usage.provider = Some(Provider::OpenRouter);
        assert!(estimate_line(&usage).is_none());
        usage.provider = Some(Provider::OpenAI);
        usage.cost_usd_nanos = Some(12_000_000);
        assert!(estimate_line(&usage).is_none());
        let parts = usage.estimate.as_mut().unwrap();
        parts.cache_read = 0;
        parts.cache_write = 0;
        parts.long_context = false;
        assert_eq!(
            estimate_line(&usage).as_deref(),
            Some("Uncached input $0.01 · Output $0.002")
        );
        usage.estimate.as_mut().unwrap().output = u64::MAX;
        assert!(estimate_line(&usage).is_none());
    }

    #[test]
    fn net_cache_comparison_excludes_output_and_preserves_the_reply_price() {
        let mut usage = openrouter::Usage {
            provider: Some(Provider::OpenAI),
            cost_usd_nanos: Some(12_100_000),
            estimate: Some(Box::new(openrouter::Estimate {
                input: 10_000_000,
                cache_read: 10_000,
                cache_write: 90_000,
                output: 2_000_000,
                long_context: false,
                input_without_cache: None,
            })),
            ..Default::default()
        };
        let original = price_for_usage(Some(&usage));
        for (baseline, label) in [
            (
                10_200_000,
                "Caching lowered estimated input cost by $0.0001",
            ),
            (
                10_099_999,
                "Caching raised estimated input cost by $0.000000001",
            ),
            (10_100_000, "Caching left estimated input cost unchanged"),
        ] {
            usage.estimate.as_mut().unwrap().input_without_cache = Some(baseline);
            assert!(estimate_line(&usage).unwrap().ends_with(label));
            assert_eq!(price_for_usage(Some(&usage)), original);
        }
    }

    #[test]
    fn empty_answer_reports_usage_and_suggests_a_higher_limit_only_for_truncation() {
        let mut answer = openrouter::EmptyAnswer {
            usage: openrouter::Usage {
                provider: Some(Provider::OpenRouter),
                cost_usd_nanos: Some(500_000_000),
                total_tokens: Some(42),
                ..Default::default()
            },
            truncated: false,
        };
        assert_eq!(
            empty_answer_status(&answer, true),
            "Provider finished without any answer text. Usage recorded · Charged $0.50 · Tokens 42 total. Review again to retry."
        );
        answer.truncated = true;
        answer.usage.completion_tokens = Some(40);
        answer.usage.reasoning_tokens = Some(40);
        let status = empty_answer_status(&answer, false);
        assert!(status.contains("40 output (40 reasoning) · 42 total"));
        assert!(status.starts_with("Output limit reached before any answer text."));
        assert!(status.contains("Could not add usage to local totals · Charged $0.50"));
        assert!(status.contains("higher reply limit"));

        answer.usage.provider = Some(Provider::OpenAI);
        answer.usage.returned_model_differs = true;
        assert!(
            empty_answer_status(&answer, true)
                .contains("OpenAI list prices for the returned model")
        );
        answer.usage.cost_usd_nanos = None;
        answer.usage.estimate_issue = Some(openrouter::EstimateIssue::UnknownRate);
        assert!(
            empty_answer_status(&answer, true).contains("No local rate for the returned model")
        );
        answer.usage.returned_model_differs = false;
        assert!(empty_answer_status(&answer, true).contains("No local rate for this OpenAI model"));
    }

    #[test]
    fn usage_provider_preserves_dates_blocks_reset_and_ignores_stale_callbacks() {
        let mut panel = Panel::default();
        panel.loaded(Ledger::default(), Some(Setting::default()));
        panel.apply(Action(
            panel.ticket.clone(),
            Edit::Period(Some(Period::ALL.len())),
        ));
        let stale = panel.ticket.clone();
        panel.apply(Action(stale.clone(), Edit::Provider(Some(2))));
        assert_eq!(panel.provider, Some(Provider::OpenAI));
        assert!(panel.custom.is_some());
        panel.apply(Action(stale, Edit::Provider(Some(0))));
        panel.loaded(Ledger::default(), None);
        assert_eq!(panel.provider, Some(Provider::OpenAI));
        panel.apply(Action(panel.ticket.clone(), Edit::Period(Some(0))));
        panel.apply(Action(panel.ticket.clone(), Edit::Confirm));
        assert!(!panel.confirm);
        panel.apply(Action(panel.ticket.clone(), Edit::Provider(Some(0))));
        assert_eq!(panel.provider, None);
    }

    #[test]
    fn usage_period_changes_locally_and_survives_refresh() {
        let mut panel = Panel::default();
        panel.loaded(Ledger::default(), Some(Setting::default()));
        let first = panel.ticket.clone();
        let today = Period::ALL.iter().position(|&p| p == Period::Today);
        assert!(
            panel
                .apply(Action(first.clone(), Edit::Period(today)))
                .is_none()
        );
        assert_eq!(panel.period, Period::Today);
        assert!(panel.apply(Action(first, Edit::Load)).is_none());
        assert!(!panel.can_reset());

        let pending = panel.ticket.clone();
        assert!(matches!(
            panel.apply(Action(pending.clone(), Edit::Load)),
            Some(Request::Load)
        ));
        panel.loaded(Ledger::default(), Some(Setting::default()));
        assert!(panel.apply(Action(pending, Edit::Close)).is_none());
        assert!(panel.snapshot.is_some());
        assert_eq!(panel.period, Period::Today);
        assert!(
            panel
                .apply(Action(panel.ticket.clone(), Edit::Close))
                .is_none()
        );
        assert_eq!(panel.period, Period::SinceReset);
        assert!(panel.snapshot.is_none());
    }

    #[test]
    fn reset_confirmation_locks_period_and_retires_queued_actions_on_cancel() {
        let mut panel = Panel::default();
        panel.loaded(Ledger::default(), Some(Setting::default()));
        panel.confirm = true;
        let prior = panel.ticket.clone();
        let filtered = Period::ALL.iter().position(|&p| p != Period::SinceReset);
        for edit in [Edit::Period(filtered), Edit::Load, Edit::Close] {
            assert!(panel.apply(Action(prior.clone(), edit)).is_none());
            assert_eq!(panel.period, Period::SinceReset);
            assert!(panel.confirm);
        }
        assert!(panel.apply(Action(prior.clone(), Edit::Cancel)).is_none());
        assert!(!panel.confirm);
        assert!(panel.apply(Action(prior, Edit::Period(filtered))).is_none());
        assert_eq!(panel.period, Period::SinceReset);
    }

    #[test]
    fn token_labels_derive_missing_totals_without_counting_cached_input_twice() {
        let mut usage = openrouter::Usage::default();
        assert_eq!(tokens(&usage), None);
        usage.prompt_tokens = Some(12);
        assert_eq!(tokens(&usage).as_deref(), Some("Tokens 12 input"));
        usage.completion_tokens = Some(5);
        usage.cached_tokens = Some(3);
        assert_eq!(
            tokens(&usage).as_deref(),
            Some("Tokens 12 input · 5 output · 17 total · 3 cached")
        );
        usage.total_tokens = Some(19);
        assert!(tokens(&usage).unwrap().contains("19 total"));
    }

    #[test]
    fn second_opinions_compare_only_prices_from_the_same_source() {
        let priced = |provider, amount| Reply {
            text: "answer".into(),
            model: None,
            truncated: false,
            usage: Some(openrouter::Usage {
                provider: Some(provider),
                cost_usd_nanos: Some(amount),
                prompt_tokens: Some(40),
                completion_tokens: Some(10),
                cached_tokens: Some(30),
                ..Default::default()
            }),
        };
        let first = priced(Provider::OpenRouter, 1);
        let free = priced(Provider::OpenRouter, 0);
        assert_eq!(
            opinion_usage(&first, &free).as_deref(),
            Some(
                "Both requests · 100 tokens (80 input, 20 output) · 60 cached · Charged $0.000000001 · Second charge $0.000000001 less"
            )
        );
        let estimate = priced(Provider::OpenAI, 2_000_000);
        let mixed = opinion_usage(&first, &estimate).unwrap();
        assert!(mixed.ends_with("Charged $0.000000001 · Estimated $0.002"));
        assert!(
            opinion_usage(&estimate, &priced(Provider::OpenAI, 3_000_000))
                .unwrap()
                .ends_with("Estimated $0.005 · Second estimate $0.001 more")
        );
        assert!(
            opinion_usage(&free, &free)
                .unwrap()
                .ends_with("Charged $0.00 · Second charge unchanged")
        );
        let compatible = priced(Provider::Compatible, 99);
        assert!(
            opinion_usage(&first, &compatible)
                .unwrap()
                .ends_with("Charged $0.000000001 · 1 unpriced")
        );
        let mut unknown = compatible;
        unknown.usage = None;
        assert!(opinion_usage(&unknown, &unknown).is_none());
        assert_eq!(
            opinion_usage(&unknown, &first).as_deref(),
            Some(
                "Both requests · 50 known tokens · 1 without a token total · Charged $0.000000001 · 1 unpriced"
            )
        );
        assert!(opinion_usage(&first, &priced(Provider::OpenRouter, u64::MAX)).is_none());
    }

    #[test]
    fn path_totals_exclude_dropped_replies_and_keep_old_token_only_records_unpriced() {
        let turn = |provider, amount| Turn {
            question: String::new(),
            attachment: None,
            output: None,
            formatted: Default::default(),
            reply: Reply {
                text: String::new(),
                model: None,
                truncated: false,
                usage: Some(openrouter::Usage {
                    provider,
                    cost_usd_nanos: amount,
                    total_tokens: Some(40),
                    ..Default::default()
                }),
            },
        };
        let mut turns = [
            turn(Some(Provider::OpenRouter), Some(20_000_000)),
            turn(None, None),
            turn(Some(Provider::OpenAI), Some(150_000)),
        ];
        let full = conversation(&turns).unwrap();
        assert_eq!(
            full,
            "Current conversation · 3 replies · 120 tokens · Charged $0.02 · Estimated $0.00015 · 1 unpriced"
        );
        let shortened = conversation(&turns[1..]).unwrap();
        assert!(!shortened.contains("Charged"));
        assert!(shortened.contains("80 tokens"));
        assert!(conversation(&turns[2..]).is_none());

        for t in &mut turns {
            let usage = t.reply.usage.as_mut().unwrap();
            usage.prompt_tokens = Some(30);
            usage.completion_tokens = Some(10);
            usage.cached_tokens = Some(12);
            usage.reasoning_tokens = Some(2);
        }
        turns[0].reply.usage.as_mut().unwrap().total_tokens = None;
        assert_eq!(
            conversation(&turns).as_deref(),
            Some(
                "Current conversation · 3 replies · 120 tokens (90 input, 30 output) · 36 cached · Charged $0.02 · Estimated $0.00015 · 1 unpriced"
            )
        );
        assert!(
            conversation(&turns[1..])
                .unwrap()
                .contains("80 tokens (60 input, 20 output)")
        );
        turns[0].reply.usage.as_mut().unwrap().total_tokens = Some(35);
        turns[1].reply.usage.as_mut().unwrap().total_tokens = Some(45);
        assert!(!conversation(&turns).unwrap().contains("input"));
        turns[0].reply.usage.as_mut().unwrap().total_tokens = Some(40);
        turns[1].reply.usage.as_mut().unwrap().total_tokens = Some(40);
        turns[1].reply.usage.as_mut().unwrap().completion_tokens = None;
        assert!(!conversation(&turns).unwrap().contains("input"));

        let mut unpriced = [turn(Some(Provider::WebUI), None), turn(None, None)];
        unpriced[1].reply.usage = None;
        unpriced[0].reply.usage.as_mut().unwrap().total_tokens = Some(0);
        assert_eq!(
            conversation(&unpriced).as_deref(),
            Some(
                "Current conversation · 2 replies · 0 known tokens · 1 without a token total · 2 unpriced"
            )
        );
        unpriced[0].reply.usage = None;
        assert_eq!(conversation(&unpriced), None);
    }

    #[test]
    fn partial_usage_never_compares_cached_input_to_an_unrelated_token_total() {
        let mut replies = [5, 1000].map(|input| Reply {
            text: String::new(),
            model: None,
            truncated: false,
            usage: Some(openrouter::Usage {
                prompt_tokens: Some(input),
                completion_tokens: (input == 5).then_some(0),
                cached_tokens: (input == 1000).then_some(900),
                ..Default::default()
            }),
        });
        let partial = Totals::conversation(&replies).unwrap();
        assert_eq!(partial.cached_tokens, 900);
        assert_eq!(
            caption("All", partial),
            "All · 2 replies · 5 known tokens · 1 without a token total · 2 unpriced"
        );
        replies[1].usage.as_mut().unwrap().completion_tokens = Some(1);
        assert_eq!(
            caption("All", Totals::conversation(&replies).unwrap()),
            "All · 2 replies · 1006 tokens (1005 input, 1 output) · 900 cached · 2 unpriced"
        );
    }

    #[test]
    fn show_billed_and_estimated_separately_without_rounding_small_prices_to_zero() {
        assert_eq!(usd(0), "$0.00");
        assert_eq!(usd(1), "$0.000000001");
        assert_eq!(usd(12_345_000), "$0.012345");
        assert_eq!(usd(11_100_000_000), "$11.10");
        let line = caption(
            "All",
            Totals {
                replies: 4,
                priced_replies: 1,
                estimated_replies: 1,
                estimated_usd_nanos: 500_000,
                token_replies: 3,
                total_tokens: 999,
                ..Default::default()
            },
        );
        for s in [
            "4 replies",
            "999 known tokens",
            "Charged $0.00",
            "Estimated $0.0005",
            "2 unpriced",
            "1 without a token total",
        ] {
            assert!(line.contains(s), "{line}");
        }
    }
}
