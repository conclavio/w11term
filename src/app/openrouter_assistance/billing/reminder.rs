//! The reminder is advisory. Read it on the worker for this specific review,
//! independent of approval, model requests and the settings panel lifetime.
use super::*;

const UNAVAILABLE: &str = "Monthly budget unavailable. Refresh usage in Model settings.";

struct Balance {
    label: String,
    remaining: u64,
}

fn summary(target: Target, ledger: &Ledger) -> Balance {
    let month = ledger.report(Period::ThisMonth);
    let date = month.through.expect("ThisMonth has an end date");
    let mut label = describe(target, month.totals);
    label.push_str(&format!(" · Local month through {date}"));
    if month.undated_replies > 0 {
        label.push_str(&format!(" · {} undated excluded", month.undated_replies));
    }
    let progress = target.compare(month.totals);
    let remaining = progress.remaining;
    if remaining > 0 {
        let pace = progress.daily_pace(date);
        if pace.days_remaining == 1 {
            label.push_str(" · Last day of the month");
        } else {
            let amount = pace
                .per_day
                .map(usd)
                .unwrap_or_else(|| "<$0.000000001".into());
            label.push_str(&format!(
                " · {amount}/day over {} days including today",
                pace.days_remaining
            ));
        }
    }
    Balance { label, remaining }
}

impl Balance {
    fn unavailable() -> Self {
        Self {
            label: UNAVAILABLE.into(),
            remaining: 0,
        }
    }

    // Catalog refresh does not revoke approval. Derive the warning from
    // the price on screen, even if the budget read finished much earlier.
    fn describe(&self, output: Option<(u64, Option<u64>)>, previous_usage: Option<u64>) -> String {
        let mut label = self.label.clone();
        let remaining = self.remaining;
        if remaining == 0 {
            return label;
        }
        if previous_usage.is_some_and(|cost| cost >= remaining) {
            label.push_str(
                " · At previous usage, this second opinion could use the remaining budget.",
            );
        } else if let Some((standard, long)) = output {
            if standard >= remaining {
                label.push_str(
                    " · At the reply limit, output alone could use the remaining budget.",
                );
            } else if long.is_some_and(|cost| cost >= remaining) {
                label.push_str(" · With long context, output alone at the reply limit could use the remaining budget.");
            }
        }
        label
    }
}

fn describe(target: Target, totals: Totals) -> String {
    let progress = target.compare(totals);
    let amount = target.dollars();
    let mut label = if progress.over > 0 {
        format!(
            "Monthly budget reached · {} over ${amount}",
            usd_total(progress.over)
        )
    } else if progress.reached {
        format!("Monthly budget reached · ${amount} target")
    } else {
        format!(
            "Monthly budget remaining · {} of ${amount}",
            usd(progress.remaining)
        )
    };
    if totals.priced_replies > 0 {
        label.push_str(&format!(" · {} charged", usd(totals.cost_usd_nanos)));
    }
    if totals.estimated_replies > 0 {
        label.push_str(&format!(" · {} estimated", usd(totals.estimated_usd_nanos)));
    }
    if totals.unpriced_replies() > 0 {
        label.push_str(&format!(
            " · {} unpriced excluded",
            totals.unpriced_replies()
        ));
    }
    label
}

fn read() -> anyhow::Result<Option<Balance>> {
    let Some(target) = Setting::load()?.target() else {
        return Ok(None);
    };
    Ok(Some(summary(target, &ledger::load()?)))
}

pub struct Notice {
    ticket: Arc<()>,
    balance: Option<Balance>,
}

impl PageState {
    pub(in crate::app::openrouter_assistance) fn check_reminder(
        &mut self,
        id: TabId,
        ctx: &ComponentContext<TerminalApp>,
    ) {
        let Some(review) = &self.review else { return };
        let ticket = review.ticket();
        if self
            .reminder
            .as_ref()
            .is_some_and(|n| Arc::ptr_eq(&n.ticket, &ticket))
        {
            return;
        }
        self.reminder = None;
        let ready = move |ticket, balance| {
            message(super::super::Action::Budget(id, Notice { ticket, balance }))
        };
        let rejected = ready(ticket.clone(), Some(Balance::unavailable()));
        ctx.spawn_background_with_rejection(
            move |_| {
                ready(
                    ticket,
                    read().unwrap_or_else(|_| Some(Balance::unavailable())),
                )
            },
            rejected,
        );
    }

    pub(in crate::app::openrouter_assistance) fn accept_reminder(&mut self, notice: Notice) {
        if self.reminder.is_none()
            && self
                .review
                .as_ref()
                .is_some_and(|r| Arc::ptr_eq(&r.ticket(), &notice.ticket))
        {
            self.reminder = Some(notice);
        }
    }

    pub(in crate::app::openrouter_assistance) fn reminder_text(
        &self,
        review: &Review,
    ) -> Option<String> {
        self.reminder
            .as_ref()
            .filter(|n| Arc::ptr_eq(&n.ticket, &review.ticket()))?
            .balance
            .as_ref()
            .map(|balance| {
                balance.describe(
                    self.output_prices(review),
                    self.workload_estimate(review).map(|e| e.nanos),
                )
            })
    }

    pub(in crate::app::openrouter_assistance) fn usage_loaded(
        &mut self,
        ledger: Ledger,
        setting: Option<Setting>,
    ) {
        // A refresh, save or reset supersedes any earlier read still in flight.
        if let Some(review) = &self.review {
            self.reminder = Some(Notice {
                ticket: review.ticket(),
                balance: match setting {
                    Some(setting) => setting.target().map(|target| summary(target, &ledger)),
                    None => Some(Balance::unavailable()),
                },
            });
        }
        self.billing.loaded(ledger, setting);
    }
}

impl Panel {
    pub(super) fn reminder_fields(
        &self,
        ledger: &Ledger,
        id: TabId,
        ctx: &ViewContext<TerminalApp>,
        idle: bool,
        fields: &mut Vec<KeyedView>,
    ) {
        let Some(setting) = self.setting else {
            fields.push(line("monthly-unavailable", UNAVAILABLE));
            return;
        };
        let current = setting.target();
        if let Some(target) = current {
            fields.push(line("monthly-status", summary(target, ledger).label));
        }
        if self.confirm {
            return;
        }
        let button = |label: &'static str, edit: Edit, enabled: bool| {
            let ticket = self.ticket.clone();
            Button::new()
                .is_enabled(idle && enabled)
                .on_click(ctx.callback(move |_| {
                    message(super::super::Action::Billing(
                        id,
                        Action(ticket.clone(), edit.clone()),
                    ))
                }))
                .content(label)
        };
        let Some(draft) = &self.draft else {
            let label = if current.is_some() {
                "Edit monthly reminder"
            } else {
                "Set monthly reminder"
            };
            fields.push(KeyedView::new(
                "monthly-edit",
                button(label, Edit::Start, true),
            ));
            return;
        };
        let changes = self.ticket.clone();
        let parsed = draft.parse::<Target>();
        let title = "Monthly budget in USD";
        fields.push(line("monthly-help", "Show this month's recorded charges and estimates before sending. You can still send after reaching the target. Resetting usage keeps this reminder."));
        fields.push(KeyedView::new(
            "monthly-draft",
            TextBox::new()
                .automation_name(title)
                .placeholder_text("Monthly budget in USD, e.g. 25.00")
                .text(draft)
                .is_enabled(idle)
                .on_text_changed(ctx.callback(move |value| {
                    message(super::super::Action::Billing(
                        id,
                        Action(changes.clone(), Edit::Amount(value)),
                    ))
                })),
        ));
        if let Err(hint) = parsed
            && !draft.is_empty()
        {
            fields.push(line("monthly-input-error", hint));
        }
        fields.push(KeyedView::new(
            "monthly-buttons",
            StackPanel::new()
                .orientation(Orientation::Horizontal)
                .spacing(8.0)
                .children((
                    button(
                        "Save reminder",
                        Edit::Save(parsed.ok()),
                        parsed.is_ok() && parsed.ok() != current,
                    ),
                    button("Cancel edit", Edit::Dismiss, true),
                    if current.is_some() {
                        button("Turn off reminder", Edit::Disable, true)
                    } else {
                        View::empty()
                    },
                )),
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn warn_only_when_output_at_the_reviewed_limit_could_exhaust_the_balance() {
        let ledger = Ledger::default();
        let target: Target = "0.05".parse().unwrap();
        let remaining = target.nanos();
        let caption = |cost| summary(target, &ledger).describe(cost, None);
        let plain = caption(None);
        assert!(!plain.contains("reply limit"));
        assert_eq!(caption(Some((remaining - 1, None))), plain);
        assert_eq!(caption(Some((1, Some(remaining - 1)))), plain);
        let long = caption(Some((remaining - 1, Some(remaining))));
        assert!(long.contains("With long context") && long.contains("remaining budget"));
        for standard in [remaining, remaining + 1] {
            let warning = caption(Some((standard, Some(standard + 1))));
            assert!(
                warning.contains("At the reply limit") && !warning.contains("With long context")
            );
        }
        assert_eq!(ledger.totals(), Totals::default());
    }

    #[test]
    fn previous_usage_warns_once_even_when_input_and_fees_tip_the_balance() {
        let ledger = Ledger::default();
        let balance = summary("0.05".parse().unwrap(), &ledger);
        let output = Some((40_960_000, None));
        assert_eq!(balance.describe(output, Some(49_999_999)), balance.label);
        for price in [50_000_000, 52_000_000] {
            for limit in [output, Some((60_000_000, None)), None] {
                let text = balance.describe(limit, Some(price));
                assert!(text.contains("At previous usage"));
                assert_eq!(text.matches("remaining budget").count(), 1);
            }
        }
        let unavailable = Balance::unavailable();
        assert_eq!(
            unavailable.describe(output, Some(52_000_000)),
            unavailable.label
        );
        assert_eq!(ledger.totals(), Totals::default());
    }

    #[test]
    fn advisory_separates_estimates_and_missing_prices_at_the_threshold() {
        let target = "5".parse().unwrap();
        let mut totals = Totals {
            replies: 4,
            priced_replies: 1,
            estimated_replies: 1,
            cost_usd_nanos: 3_000_000_000,
            estimated_usd_nanos: 1_999_999_999,
            ..Default::default()
        };
        let remaining = describe(target, totals);
        assert!(remaining.contains("$0.000000001 of $5.00"), "{remaining}");
        totals.estimated_usd_nanos += 1;
        let reached = describe(target, totals);
        for part in [
            "Monthly budget reached",
            "$5.00 target",
            "$3.00 charged",
            "$2.00 estimated",
            "2 unpriced excluded",
        ] {
            assert!(reached.contains(part), "{reached}");
        }
        totals.cost_usd_nanos += 1;
        assert!(describe(target, totals).contains("$0.000000001 over $5.00"));
    }

    #[test]
    fn queued_saves_require_the_same_editor_and_a_matching_current_value() {
        let mut panel = Panel::default();
        panel.loaded(Ledger::default(), Some(Setting::default()));
        panel.apply(Action(panel.ticket.clone(), Edit::Start));
        let editor = panel.ticket.clone();
        let first = Edit::Save(Some("4".parse().unwrap()));
        panel.apply(Action(editor.clone(), Edit::Amount("4".into())));
        panel.apply(Action(editor.clone(), Edit::Amount("4.999".into())));
        assert!(panel.apply(Action(editor.clone(), first.clone())).is_none());
        assert!(panel.apply(Action(editor.clone(), Edit::Load)).is_none());
        panel.apply(Action(editor.clone(), Edit::Dismiss));
        panel.apply(Action(panel.ticket.clone(), Edit::Start));
        panel.apply(Action(panel.ticket.clone(), Edit::Amount("4".into())));
        assert!(panel.apply(Action(editor, first.clone())).is_none());
        let valid = panel.ticket.clone();
        assert!(matches!(
            panel.apply(Action(valid.clone(), first.clone())),
            Some(Request::Save(_, Some(_)))
        ));
        assert!(panel.apply(Action(valid, first)).is_none());
    }

    #[test]
    fn catalog_refresh_reprices_the_review_without_reusing_the_old_warning() {
        let mut page = PageState::default();
        page.prefs.model = "fixture/second".into();
        page.review =
            Some(Review::prepare(Task::Draft, page.prefs.clone(), "check".into()).unwrap());
        let review = page.review.as_ref().unwrap();
        page.reminder = Some(Notice {
            ticket: review.ticket(),
            balance: Some(summary("0.04".parse().unwrap(), &Ledger::default())),
        });
        let warning =
            |page: &PageState| page.reminder_text(review).unwrap().contains("output alone");
        assert!(!warning(&page));
        for (id, rate, warns) in [
            ("fixture/second", 10_000_000_000, true),
            ("fixture/second", 3_000_000_000, false),
            ("fixture/different", 10_000_000_000, false),
        ] {
            ModelPicker::refresh(
                &mut page.model_picker,
                Arc::from([Model {
                    id: id.into(),
                    name: String::new(),
                    facts: openrouter::ModelFacts {
                        output_per_million_nanos: Some(rate),
                        ..Default::default()
                    },
                }]),
            );
            assert_eq!(warning(&page), warns);
            assert_eq!(page.output_preview(review).is_some(), id == review.model());
        }
    }

    #[test]
    fn late_reads_cannot_replace_a_new_review_or_a_refreshed_setting() {
        let mut page = PageState::default();
        page.prefs.model = "fixture/model".into();
        let prepare =
            || Review::prepare(Task::Draft, page.prefs.clone(), "example".into()).unwrap();
        let stale = prepare().ticket();
        page.review = Some(prepare());
        let current = page.review.as_ref().unwrap().ticket();
        let notice = |ticket| Notice {
            ticket,
            balance: Some(Balance {
                label: "earlier".into(),
                remaining: 0,
            }),
        };
        page.accept_reminder(notice(stale));
        assert!(page.reminder.is_none());
        page.accept_reminder(notice(current.clone()));
        assert_eq!(
            page.reminder_text(page.review.as_ref().unwrap()),
            Some("earlier".into())
        );
        page.usage_loaded(Ledger::default(), Some(Setting::default()));
        page.accept_reminder(notice(current));
        assert_eq!(page.reminder_text(page.review.as_ref().unwrap()), None);
        page.usage_loaded(Ledger::default(), None);
        assert_eq!(
            page.reminder_text(page.review.as_ref().unwrap()),
            Some(UNAVAILABLE.into())
        );
        assert!(page.pending.is_none());
    }
}
