use super::*;

fn date(s: &str) -> NaiveDate {
    s.parse().unwrap()
}

fn provider_row(provider: Provider) -> Row {
    Row {
        provider,
        totals: Totals::default(),
        revision: 1,
        calendar: None,
    }
}

fn add(row: &mut Row, day: NaiveDate, one: Totals) {
    row.record_day(day, one).unwrap();
    row.totals = row.totals.add(one).unwrap();
    row.calendar.as_mut().unwrap().prune(day);
}

#[test]
fn provider_filter_preserves_quiet_days_and_separates_missing_usage() -> Result<()> {
    let today = date("2026-01-14");
    let mut direct = provider_row(Provider::OpenAI);
    let mut web = provider_row(Provider::WebUI);
    let cost = Totals {
        replies: 1,
        estimated_replies: 1,
        estimated_usd_nanos: 750_000,
        token_replies: 1,
        split_replies: 1,
        prompt_tokens: 16,
        completion_tokens: 5,
        total_tokens: 21,
        ..Default::default()
    };
    add(&mut direct, date("2026-01-11"), cost);
    add(&mut direct, today, cost);
    web.totals.replies = 3; // Undated requests from an older ledger.
    add(
        &mut web,
        today,
        Totals {
            replies: 1,
            ..Default::default()
        },
    );
    let all = Ledger(vec![web, direct]);
    let mixed = all.report_on(Period::ThisMonth, today);
    assert!(!mixed.totals.has_token_breakdown());
    assert_eq!(mixed.undated_replies, 3);
    let filtered = all.for_provider(Provider::OpenAI);
    let (report, previous) = filtered.between_on(date("2026-01-13"), today, today)?;
    assert_eq!(
        report.daily,
        vec![(date("2026-01-13"), Totals::default()), (today, cost)]
    );
    assert_eq!(report.totals, cost);
    assert!(report.totals.has_token_breakdown());
    assert_eq!(report.undated_replies, 0);
    assert_eq!(
        report.day_provider(today, Provider::WebUI),
        Some(Totals::default())
    );
    assert_eq!(previous.unwrap().totals, cost);
    assert_eq!(
        all.for_provider(Provider::OpenRouter).totals(),
        Totals::default()
    );
    assert_eq!(all.for_provider(Provider::WebUI).totals().replies, 4);
    assert_eq!(all.totals().replies, 6);
    Ok(())
}

#[test]
fn custom_dates_keep_local_boundaries_and_distinct_sources_of_spend() -> Result<()> {
    let today = date("2024-03-02");
    let mut router = provider_row(Provider::OpenRouter);
    let mut direct = provider_row(Provider::OpenAI);
    for (day, cost) in [("2024-02-28", 1), ("2024-02-29", 2), ("2024-03-02", 4)] {
        add(
            &mut router,
            date(day),
            Totals {
                replies: 1,
                priced_replies: 1,
                cost_usd_nanos: cost,
                ..Default::default()
            },
        );
    }
    add(
        &mut direct,
        date("2024-03-01"),
        Totals {
            replies: 1,
            estimated_replies: 1,
            estimated_usd_nanos: 8,
            ..Default::default()
        },
    );
    let ledger = Ledger(vec![router, direct]);
    let (days, previous) = ledger.between_on(date("2024-02-29"), date("2024-03-01"), today)?;
    assert_eq!(days.daily.len(), 2);
    assert_eq!(days.totals.replies, 2);
    assert_eq!(days.totals.cost_usd_nanos, 2);
    assert_eq!(days.totals.estimated_usd_nanos, 8);
    assert_eq!(
        days.day_provider(date("2024-03-01"), Provider::OpenAI),
        Some(days.provider(Provider::OpenAI))
    );
    let previous = previous.unwrap();
    assert_eq!(previous.from, Some(date("2024-02-27")));
    assert_eq!(previous.through, Some(date("2024-02-28")));
    assert_eq!(previous.totals.cost_usd_nanos, 1);
    assert_eq!(previous.daily[0].1, Totals::default());
    Ok(())
}

#[test]
fn custom_dates_never_extend_the_retained_window() {
    let ledger = Ledger::default();
    let today = date("2026-01-01");
    let oldest = today - Days::new(89);
    let (full, prior) = ledger.between_on(oldest, today, today).unwrap();
    assert_eq!(full.daily.len(), 90);
    assert!(prior.is_none());
    let (first, prior) = ledger.between_on(oldest, oldest, today).unwrap();
    assert_eq!(first.daily.len(), 1);
    assert!(prior.is_none());
    let (_, prior) = ledger
        .between_on(today - Days::new(44), today, today)
        .unwrap();
    assert_eq!(prior.unwrap().from, Some(oldest));
    assert!(
        ledger
            .between_on(oldest - Days::new(1), today, today)
            .is_err()
    );
    assert!(
        ledger
            .between_on(today, today + Days::new(1), today)
            .is_err()
    );
    assert!(ledger.between_on(today, oldest, today).is_err());
}

#[test]
fn comparisons_are_adjacent_calendar_days_and_never_include_pruned_dates() {
    let ledger = Ledger::default();
    for (period, today, first, last) in [
        (Period::Today, "2026-01-01", "2025-12-31", "2025-12-31"),
        (Period::Last7Days, "2024-03-11", "2024-02-27", "2024-03-04"),
        (Period::Last30Days, "2026-01-30", "2025-12-02", "2025-12-31"),
        (Period::ThisMonth, "2024-03-01", "2024-02-29", "2024-02-29"),
        (Period::ThisMonth, "2024-03-31", "2024-01-30", "2024-02-29"),
        (Period::LastMonth, "2026-08-28", "2026-05-31", "2026-06-30"),
    ] {
        let (current, prior) = ledger.compare_on(period, date(today));
        let prior = prior.unwrap();
        assert_eq!(prior.from, Some(date(first)));
        assert_eq!(prior.through, Some(date(last)));
        assert_eq!(prior.through.unwrap().succ_opt(), current.from);
        assert_eq!(prior.daily.len(), current.daily.len());
    }
    let today = date("2026-08-29");
    for period in [Period::LastMonth, Period::SinceReset] {
        let (current, prior) = ledger.compare_on(period, today);
        assert!(prior.is_none());
        assert_eq!(current.daily, ledger.report_on(period, today).daily);
    }
}

#[test]
fn token_breakdown_coverage_is_local_to_the_provider_and_period() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("usage.dpapi");
    let first = date("2026-10-01");
    let today = date("2026-10-02");
    let router = Provider::OpenRouter;
    let full = Usage {
        provider: Some(router),
        prompt_tokens: Some(12),
        completion_tokens: Some(8),
        cost_usd_nanos: Some(321),
        ..Default::default()
    };
    record_on(&path, router, Some(&full), first)?;
    record_on(&path, router, Some(&full), today)?;
    let partial = Usage {
        total_tokens: Some(7),
        ..Default::default()
    };
    record_on(&path, Provider::Compatible, Some(&partial), today)?;
    let report = Ledger(STORE.load(&path)?).report_on(Period::Last7Days, today);
    assert_eq!(report.totals.total_tokens, 47);
    assert_eq!(report.totals.split_replies, 2);
    assert!(!report.totals.has_token_breakdown());
    assert!(report.provider(router).has_token_breakdown());
    assert_eq!(report.provider(router).cost_usd_nanos, 642);
    assert!(
        report
            .day_provider(today, router)
            .unwrap()
            .has_token_breakdown()
    );
    assert!(report.daily[5].1.has_token_breakdown());
    assert!(!report.daily[6].1.has_token_breakdown());
    assert!(!report.daily[0].1.has_token_breakdown());
    Ok(())
}

#[test]
fn legacy_token_sums_do_not_establish_component_coverage() -> Result<()> {
    let router = Provider::OpenRouter;
    let mut row = provider_row(router);
    let old = date("2026-12-01");
    let today = date("2026-12-02");
    let usage = Usage {
        provider: Some(router),
        prompt_tokens: Some(20),
        completion_tokens: Some(2),
        cost_usd_nanos: Some(123),
        ..Default::default()
    };
    let one = Totals::one(router, Some(&usage));
    add(&mut row, old, one);
    let mut legacy = serde_json::to_value(row)?;
    legacy["totals"]
        .as_object_mut()
        .unwrap()
        .remove("split_replies");
    legacy["calendar"]["days"][0]["totals"]
        .as_object_mut()
        .unwrap()
        .remove("split_replies");
    let mut row: Row = serde_json::from_value(legacy)?;
    validate(std::slice::from_ref(&row))?;
    add(&mut row, today, one);
    validate(std::slice::from_ref(&row))?;
    let updated = Ledger(vec![row]);
    assert_eq!(updated.totals().cost_usd_nanos, 246);
    assert_eq!(updated.totals().total_tokens, 44);
    assert!(!updated.totals().has_token_breakdown());
    assert!(
        !updated
            .report_on(Period::Today, old)
            .totals
            .has_token_breakdown()
    );
    assert!(
        updated
            .report_on(Period::Today, today)
            .totals
            .has_token_breakdown()
    );
    Ok(())
}

#[test]
fn inconsistent_token_components_never_certify_a_breakdown() {
    let router = Provider::OpenRouter;
    let one = |input, output, total_tokens| {
        Totals::one(
            router,
            Some(&Usage {
                prompt_tokens: Some(input),
                completion_tokens: Some(output),
                total_tokens,
                ..Default::default()
            }),
        )
    };
    let a = one(10, 2, Some(11));
    let b = one(10, 2, Some(13));
    assert_eq!(a.add(b).unwrap().split_replies, 0);
    assert_eq!(one(u64::MAX, 1, None).split_replies, 0);
    assert_eq!(one(u64::MAX, 1, Some(0)).split_replies, 0);
    assert!(
        validate_totals(
            Totals {
                split_replies: 1,
                ..a
            },
            router
        )
        .is_err()
    );
    let mut row = provider_row(router);
    add(&mut row, date("2026-10-01"), one(10, 2, None));
    row.totals.split_replies = 0;
    assert!(validate(std::slice::from_ref(&row)).is_err());
    row.totals.split_replies = 2;
    assert!(validate(std::slice::from_ref(&row)).is_err());
    row.totals.split_replies = 1;
    row.calendar.as_mut().unwrap().days[0].totals.split_replies = 0;
    assert!(validate(std::slice::from_ref(&row)).is_err());
}

#[test]
fn previous_period_keeps_free_estimated_and_unknown_replies_separate() {
    let mut router = provider_row(Provider::OpenRouter);
    router.totals.replies = 3; // Legacy replies with no calendar date.
    let mut direct = provider_row(Provider::OpenAI);
    let mut other = provider_row(Provider::Compatible);
    let free = Totals {
        replies: 1,
        priced_replies: 1,
        ..Default::default()
    };
    let estimate = Totals {
        replies: 1,
        estimated_replies: 1,
        estimated_usd_nanos: 6,
        ..Default::default()
    };
    add(&mut router, date("2026-01-01"), free);
    add(&mut direct, date("2026-01-07"), estimate);
    add(
        &mut other,
        date("2026-01-07"),
        Totals::one(Provider::Compatible, None),
    );
    add(
        &mut router,
        date("2026-01-08"),
        Totals {
            cost_usd_nanos: 7,
            ..free
        },
    );
    let ledger = Ledger(vec![router, direct, other]);
    let (current, prior) = ledger.compare_on(Period::Last7Days, date("2026-01-14"));
    let prior = prior.unwrap();
    assert_eq!(prior.undated_replies, 3);
    assert_eq!(prior.totals.replies, 3);
    assert_eq!(prior.totals.unpriced_replies(), 1);
    assert_eq!(prior.provider(Provider::OpenRouter), free);
    assert_eq!(
        prior.day_provider(date("2026-01-07"), Provider::OpenAI),
        Some(estimate)
    );
    assert_eq!(prior.daily[1].1, Totals::default());
    assert_eq!(current.totals.replies, 1);
    assert_eq!(current.totals.cost_usd_nanos, 7);
}

#[test]
fn ranges_use_inclusive_calendar_days_across_dst_leap_days_and_new_year() {
    let today = date("2024-03-11");
    for (period, first, last) in [
        (Period::Today, "2024-03-11", "2024-03-11"),
        (Period::ThisMonth, "2024-03-01", "2024-03-11"),
        (Period::LastMonth, "2024-02-01", "2024-02-29"),
        (Period::Last7Days, "2024-03-05", "2024-03-11"),
        (Period::Last30Days, "2024-02-11", "2024-03-11"),
    ] {
        assert_eq!(period.dates(today), Some((date(first), date(last))));
    }
    assert_eq!(Period::SinceReset.dates(today), None);
    assert_eq!(
        Period::LastMonth.dates(date("2026-01-01")),
        Some((date("2025-12-01"), date("2025-12-31")))
    );
}

#[test]
fn daily_rows_include_quiet_dates_and_skip_undated_history() {
    let today = date("2024-03-01");
    let ledger = Ledger::default();
    let month = ledger.report_on(Period::LastMonth, today);
    assert_eq!(month.daily.len(), 29);
    for (i, &(day, totals)) in month.daily.iter().enumerate() {
        assert_eq!(day, date("2024-02-01") + Days::new(i as u64));
        assert_eq!(totals, Totals::default());
        for provider in Provider::ALL {
            assert_eq!(month.day_provider(day, provider), Some(Totals::default()));
        }
    }
    let lifetime = ledger.report_on(Period::SinceReset, today);
    assert!(lifetime.daily.is_empty());
    for provider in Provider::ALL {
        assert_eq!(lifetime.day_provider(today, provider), None);
        assert_eq!(month.day_provider(date("2024-01-31"), provider), None);
        assert_eq!(month.day_provider(today, provider), None);
    }
    assert_eq!(
        ledger.report_on(Period::ThisMonth, today).daily,
        [(today, Totals::default())]
    );
}

#[test]
fn migration_keeps_the_original_ledger_without_guessing_when_replies_arrived() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("usage.dpapi");
    let provider = Provider::OpenRouter;
    let old = Totals {
        replies: 3,
        priced_replies: 2,
        cost_usd_nanos: 123,
        ..Default::default()
    };
    let legacy = serde_json::json!({"provider":"OpenRouter", "revision":5, "totals":old});
    STORE.update(&path, |rows| {
        rows.push(serde_json::from_value(legacy)?);
        Ok(())
    })?;
    let before = std::fs::read(&path)?;
    let today = date("2026-10-02");
    let snapshot = Ledger(STORE.load(&path)?);
    assert_eq!(
        snapshot.report_on(Period::Today, today).totals,
        Totals::default()
    );
    assert_eq!(
        snapshot
            .report_on(Period::SinceReset, today)
            .undated_replies,
        3
    );
    assert_eq!(std::fs::read(&path)?, before);
    let charge = Usage {
        provider: Some(provider),
        cost_usd_nanos: Some(42),
        ..Default::default()
    };
    record_on(&path, provider, Some(&charge), today)?;
    let new = Ledger(STORE.load(&path)?);
    let month = new.report_on(Period::ThisMonth, today);
    assert_eq!(month.undated_replies, 3);
    assert_eq!(month.totals.cost_usd_nanos, 42);
    assert_eq!(month.totals.replies, 1);
    assert_eq!(month.daily[0].1, Totals::default());
    assert_eq!(month.daily[1], (today, month.totals));
    assert_eq!(month.day_provider(today, provider), Some(month.totals));
    assert_eq!(new.totals().cost_usd_nanos, 165);
    assert!(snapshot.clear_at(&path).is_err());
    let empty = new.clear_at(&path)?;
    assert_eq!(empty.report_on(Period::Today, today).undated_replies, 0);
    assert!(STORE.load(&path)?.is_empty());
    Ok(())
}

#[test]
fn midnight_reversal_merges_per_provider_and_keeps_later_days_out_of_today() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("usage.dpapi");
    let router = Provider::OpenRouter;
    let openai = Provider::OpenAI;
    let actual = Usage {
        provider: Some(router),
        cost_usd_nanos: Some(0),
        total_tokens: Some(8),
        ..Default::default()
    };
    let estimate = Usage {
        provider: Some(openai),
        cost_usd_nanos: Some(70),
        total_tokens: Some(12),
        ..Default::default()
    };
    let first = date("2026-08-01");
    let next = date("2026-09-01");
    record_on(&path, router, Some(&actual), first)?;
    record_on(&path, openai, Some(&estimate), next)?;
    record_on(&path, router, Some(&actual), next)?;
    record_on(&path, Provider::WebUI, None, date("2026-08-31"))?;
    let snapshot = record_on(&path, router, Some(&actual), first)?;
    let month = snapshot.report_on(Period::LastMonth, date("2026-09-30"));
    assert_eq!(month.totals.replies, 3);
    assert_eq!(month.totals.total_tokens, 16);
    assert_eq!(month.totals.priced_replies, 2);
    assert_eq!(month.totals.unpriced_replies(), 1);
    assert_eq!(month.provider(Provider::WebUI).unmetered_replies(), 1);
    assert_eq!(month.provider(openai), Totals::default());
    assert_eq!(month.day_provider(next, openai), None);
    assert_eq!(month.day_provider(first, router).unwrap().priced_replies, 2);
    let week = snapshot.report_on(Period::Last7Days, next);
    assert_eq!(week.totals.replies, 3);
    assert_eq!(week.totals.total_tokens, 20);
    assert_eq!(week.totals.estimated_usd_nanos, 70);
    assert_eq!(week.daily.len(), 7);
    assert_eq!(week.daily[5].1.unpriced_replies(), 1);
    assert_eq!(
        week.day_provider(date("2026-08-31"), Provider::WebUI),
        Some(Totals::one(Provider::WebUI, None))
    );
    assert_eq!(
        week.day_provider(next, router),
        Some(Totals::one(router, Some(&actual)))
    );
    assert_eq!(
        week.day_provider(next, openai),
        Some(Totals::one(openai, Some(&estimate)))
    );
    assert_eq!(
        week.day_provider(next, Provider::WebUI),
        Some(Totals::default())
    );
    let (day, last) = week.daily[6];
    assert_eq!(day, next);
    assert_eq!(last.priced_replies, 1);
    assert_eq!(last.cost_usd_nanos, 0);
    assert_eq!(last.estimated_usd_nanos, 70);
    assert_eq!(last.total_tokens, 20);
    for period in Period::ALL.into_iter().filter(|p| *p != Period::SinceReset) {
        let report = snapshot.report_on(period, next);
        assert_eq!(
            report
                .daily
                .iter()
                .try_fold(Totals::default(), |s, (_, t)| s.add(*t))?,
            report.totals
        );
        for provider in Provider::ALL {
            let total = report
                .daily
                .iter()
                .try_fold(Totals::default(), |sum, &(day, _)| {
                    sum.add(report.day_provider(day, provider).unwrap())
                })?;
            assert_eq!(total, report.provider(provider));
        }
    }
    assert_eq!(
        snapshot.report_on(Period::ThisMonth, first).totals.replies,
        2
    );
    assert_eq!(
        snapshot.report_on(Period::SinceReset, next).totals,
        snapshot.totals()
    );
    Ok(())
}

#[test]
fn bounded_retention_preserves_lifetime_totals_across_all_providers() {
    let mut rows = Vec::new();
    let first = date("2025-01-01");
    let n = RETAIN_DAYS as u64 + 100;
    let high = u64::MAX / (n * Provider::ALL.len() as u64);
    for provider in Provider::ALL {
        let mut row = provider_row(provider);
        let usage = Usage {
            provider: Some(provider),
            cost_usd_nanos: Some(high),
            total_tokens: Some(high),
            prompt_tokens: Some(high),
            completion_tokens: Some(0),
            cached_tokens: Some(high),
            ..Usage::default()
        };
        for offset in 0..n {
            add(
                &mut row,
                first + Days::new(offset),
                Totals::one(provider, Some(&usage)),
            );
        }
        let calendar = row.calendar.as_ref().unwrap();
        assert_eq!(calendar.days.len(), RETAIN_DAYS);
        assert_eq!(
            calendar.days[0].date,
            (first + Days::new(100)).to_epoch_days()
        );
        assert_eq!(calendar.undated_replies, 0);
        rows.push(row);
    }
    validate(&rows).unwrap();
    assert!(serde_json::to_vec(&rows).unwrap().len() < STORE.max_bytes);
    let snapshot = Ledger(rows);
    assert_eq!(snapshot.totals().replies, n * 4);
    let report = snapshot.report_on(Period::Last30Days, first + Days::new(n - 1));
    assert_eq!(report.totals.replies, 120);
    assert_eq!(report.totals.estimated_usd_nanos, 30 * high);
    assert_eq!(report.totals.cost_usd_nanos, 30 * high);
}

#[test]
fn reject_duplicate_invalid_and_oversized_day_rows() {
    let mut row = provider_row(Provider::OpenRouter);
    add(
        &mut row,
        date("2026-01-01"),
        Totals::one(Provider::OpenRouter, None),
    );
    let mut calendar = row.calendar.clone().unwrap();
    calendar.days.push(calendar.days[0].clone());
    row.totals.replies = 2;
    assert!(calendar.validate(&row).is_err());
    calendar.days.pop();
    calendar.days[0].date = i32::MAX;
    assert!(calendar.validate(&row).is_err());
    calendar.days[0].date = 0;
    calendar.days[0].totals.prompt_tokens = 9;
    assert!(calendar.validate(&row).is_err());
}
