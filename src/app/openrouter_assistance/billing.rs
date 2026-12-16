//! On-demand, device-local usage totals. Re-rendering a reply never writes data.
use super::*;
use openrouter::ledger::{self, Ledger, Provider, Totals};

fn usd(nanos: u64) -> String {
    let digits = format!("{:09}", nanos % 1_000_000_000);
    let end = digits.trim_end_matches('0').len().max(2);
    format!("${}.{}", nanos / 1_000_000_000, &digits[..end])
}

pub(super) fn price(reply: &Reply) -> String {
    let Some((provider, amount)) = reply
        .usage
        .as_ref()
        .and_then(|u| u.provider.zip(u.cost_usd_nanos))
    else {
        return "Cost unavailable".into();
    };
    match provider {
        Provider::OpenRouter => format!("Charged {}", usd(amount)),
        Provider::OpenAI => format!("Estimated {} · OpenAI list prices", usd(amount)),
        _ => "Cost unavailable".into(),
    }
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
            pieces.push(format!("{tokens} {label}"));
        }
    }
    (!pieces.is_empty()).then(|| format!("Tokens {}", pieces.join(" · ")))
}

pub(super) fn conversation(turns: &[Turn]) -> Option<String> {
    if turns.len() < 2 {
        return None;
    }
    let totals = Totals::conversation(turns.iter().map(|t| &t.reply)).ok()?;
    (totals.token_replies > 0 || totals.priced_replies + totals.estimated_replies > 0)
        .then(|| caption("Current conversation", totals))
}

fn caption(label: &str, totals: Totals) -> String {
    let count = totals.replies;
    let mut pieces = vec![
        label.into(),
        format!("{count} {}", if count == 1 { "reply" } else { "replies" }),
    ];
    if totals.token_replies > 0 {
        pieces.push(format!("{} tokens", totals.total_tokens));
        if totals.cached_tokens != 0 {
            pieces.push(format!("{} cached", totals.cached_tokens));
        }
    }
    if totals.unmetered_replies() > 0 {
        pieces.push(format!(
            "{} without token counts",
            totals.unmetered_replies()
        ));
    }
    if totals.priced_replies > 0 {
        pieces.push(format!("Charged {}", usd(totals.cost_usd_nanos)));
    }
    if totals.estimated_replies > 0 {
        pieces.push(format!("Estimated {}", usd(totals.estimated_usd_nanos)));
    }
    if totals.unpriced_replies() > 0 {
        pieces.push(format!("{} unpriced", totals.unpriced_replies()));
    }
    pieces.join(" · ")
}

#[derive(Default)]
pub(super) struct Panel {
    snapshot: Option<Arc<Ledger>>,
    confirm: bool,
}

pub enum Action {
    Load,
    Close,
    Confirm(Arc<Ledger>),
    Cancel,
    Clear(Arc<Ledger>),
}

impl Panel {
    pub(super) fn loaded(&mut self, ledger: Ledger) {
        self.snapshot = Some(Arc::new(ledger));
        self.confirm = false;
    }

    pub(super) fn fields(
        &self,
        id: TabId,
        ctx: &ViewContext<TerminalApp>,
        idle: bool,
        fields: &mut Vec<KeyedView>,
    ) {
        let button = |label: &'static str, action: fn() -> Action| {
            Button::new()
                .is_enabled(idle)
                .on_click(ctx.callback(move |_| message(super::Action::Billing(id, action()))))
                .content(label)
        };
        let Some(current) = &self.snapshot else {
            fields.push(KeyedView::new(
                "billing",
                button("Usage on this device", || Action::Load),
            ));
            return;
        };
        let totals = current.totals();
        fields.push(line("usage-local", caption("All providers", totals)));
        for provider in Provider::ALL {
            let used = current.provider(provider);
            if used.replies > 0 {
                fields.push(line(
                    &format!("cost-{}", provider.label()),
                    caption(provider.label(), used),
                ));
            }
        }
        fields.push(line("usage-scope", "Completed replies for this Windows user since the last reset. OpenRouter reports charges. OpenAI estimates use standard text rates. Missing usage, interrupted requests and other clients can make totals differ from your bill."));
        let snapshot = current.clone();
        let confirm = self.confirm;
        if confirm {
            fields.push(line("confirm-reset","Clear usage totals for all providers on this device? Saved replies keep their cost details."));
        }
        fields.push(KeyedView::new(
            "billing",
            StackPanel::new()
                .orientation(Orientation::Horizontal)
                .spacing(8.0)
                .children((
                    if confirm {
                        button("Keep totals", || Action::Cancel)
                    } else {
                        button("Hide usage", || Action::Close)
                    },
                    if !confirm {
                        button("Refresh usage", || Action::Load)
                    } else {
                        View::empty()
                    },
                    if totals.replies > 0 {
                        Button::new()
                            .is_enabled(idle)
                            .on_click(ctx.callback(move |_| {
                                message(super::Action::Billing(
                                    id,
                                    if confirm {
                                        Action::Clear(snapshot.clone())
                                    } else {
                                        Action::Confirm(snapshot.clone())
                                    },
                                ))
                            }))
                            .content(if confirm {
                                "Clear all totals"
                            } else {
                                "Reset usage…"
                            })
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
        let matches = |s: &Arc<Ledger>| {
            self.billing
                .snapshot
                .as_ref()
                .is_some_and(|l| Arc::ptr_eq(l, s))
        };
        match action {
            Action::Close => self.billing = Panel::default(),
            Action::Confirm(snapshot) if matches(&snapshot) => self.billing.confirm = true,
            Action::Cancel => self.billing.confirm = false,
            Action::Clear(snapshot) if self.billing.confirm && matches(&snapshot) => {
                self.billing.confirm = false;
                let (ticket, _) = self.begin("Clearing local usage…", false);
                run(ctx, id, ticket, move |_| {
                    Ok(Outcome::Usage(snapshot.clear()?))
                });
            }
            Action::Load => {
                let (ticket, _) = self.begin("Reading local usage…", false);
                run(ctx, id, ticket, move |_| {
                    Ok(Outcome::Usage(ledger::load()?))
                });
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        let turns = [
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

        let mut unpriced = [turn(Some(Provider::WebUI), None), turn(None, None)];
        unpriced[1].reply.usage = None;
        unpriced[0].reply.usage.as_mut().unwrap().total_tokens = Some(0);
        assert_eq!(
            conversation(&unpriced).as_deref(),
            Some(
                "Current conversation · 2 replies · 0 tokens · 1 without token counts · 2 unpriced"
            )
        );
        unpriced[0].reply.usage = None;
        assert_eq!(conversation(&unpriced), None);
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
            "999 tokens",
            "Charged $0.00",
            "Estimated $0.0005",
            "2 unpriced",
            "1 without token counts",
        ] {
            assert!(line.contains(s), "{line}");
        }
    }
}
