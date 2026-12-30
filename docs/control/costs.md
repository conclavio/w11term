# Input limits and cost tracking

[CLI reference](../../CONTROL.md) · [Guides](../README.md) · [w11term](../../README.md)

## Set the analysis limit and check costs

**Input limit for this analysis** offers 16, 64, 256, 512 or 1,024 KiB. The default is 256 KiB per original input, question or attachment. Total context is four times the selected limit, or 1 MiB by default. Changing the limit requires a new review. If a draft exceeds the limit, you can edit it or raise the limit without discarding your work. Source-specific capture and import limits still apply.

If a larger limit would fit the current draft, the warning offers the smallest one that covers both individual inputs and the full conversation. Choose **Use 512 KiB**, for example, to raise this analysis’s allowance. Check the refreshed preview before reviewing the request. A larger allowance can bring more source text into the preview. Nothing is sent automatically. If no choice can fit the draft, shorten the evidence or choose fewer replies.

Opening a saved analysis selects the smallest limit of 256 KiB or more that fits its completed inputs and conversation. For example, a saved 300 KiB question reopens at 512 KiB. The original text stays intact. If the history still exceeds the maximum, choose fewer replies before continuing. Each new request needs your review.

**Reply limit** starts at 4,096 tokens per response. For a long report or a model that spends much of the allowance on reasoning, choose 8,192 or 16,384 tokens. This setting applies to the current analysis, including follow-ups and second opinions. Recent analyses restore the setting in this window. New analyses start at 4,096.

Changing the reply limit keeps your draft and clears the previous approval. Check the limit shown beside the model before sending. A higher maximum can increase cost. Some models allow fewer tokens or count the input and reply together. If a request used its allowance without returning any text, adjust the draft or limit and review it again. Each retry needs a separate Send and may incur another charge.

Load the OpenRouter catalog to see the cost of using the full reply limit at the selected model’s output rate. This also works for a second opinion. The review separates output from input and request fees, and warns if output alone could consume the remaining monthly budget. Refreshing the catalog updates the comparison. Only returned charges count toward OpenRouter spending. [Details and limits](../analysis-pricing.md#before-sending).

The limits count UTF-8 bytes after line ending conversion. The final review shows the total message text, split into conversation context and model instructions. Only the context counts toward the conversation limit. The breakdown counts the original input, questions and attachments (including their source labels), and the previous replies included in this request. JSON formatting and escaping are excluded. Models count tokens differently and may reject a request that fits here. Follow-ups resend selected history and can increase the charge. **Choose replies…** lets you reduce the history before sending.

After a follow-up, **Current conversation** shows how many tokens went into requests and how many came back in replies. Input includes context sent again on later turns. Cached tokens count toward input and reasoning tokens count toward output. The split appears only when every reply in the current conversation reports consistent input and output counts. A total-only reply keeps the overall count without guessing the split.

**Usage on this device** applies that same check separately to each period, provider and day. If an older reply lacks the breakdown, choose a more recent period or check the individual provider rows. The offline `analysis-usage` command includes `split_replies` in each set of totals. Treat `prompt_tokens` and `completion_tokens` as a complete breakdown only when `split_replies` equals the nonzero `replies` count.

Open **Model settings → Usage on this device** for totals across providers and a breakdown by provider for this Windows user. OpenRouter reports charges. Direct OpenAI requests show estimates when model and usage information match the [local pricing rules](../analysis-pricing.md). Missing prices are listed as unpriced. Other compatible servers and Open WebUI can report tokens without a price. **Reset usage…** clears local totals after confirmation and leaves saved replies intact. Interrupted requests can still incur charges. Check your provider’s billing records for actual spend.

With at least two priced replies, each provider shows the average cost per priced reply. Compare it with the previous period to see whether more replies or higher cost per reply drove a change in spending. An explicit free response counts toward the average. Unknown prices are excluded. The comparison marks partial coverage and leaves the change blank with a dash if either period lacks complete prices for that provider.

Choose **Set monthly reminder** to see the remaining USD budget when reviewing a request, follow-up or second opinion. Enter an amount such as `25.00` and choose **Save reminder**. The comparison uses the local calendar month across all providers, even when you explore a different period. It adds reported charges and estimated costs and calls out unpriced replies. You can still send when you reach the target. The reminder is off by default. Choose **Edit monthly reminder → Turn off reminder** to disable it.

Choose a **Usage period** to check **Today**, **Last 7 days**, **Last 30 days**, **This month** or **Last month**. The last 7 and 30 days include today. This month runs through today, and Last month covers the entire previous calendar month. Each reply keeps the local date on the Windows machine when it finished. **Refresh usage** keeps the selected period. Switch to **Since reset** to see every recorded reply, including entries from older builds without dates. This is the only view with a reset button, which clears all periods and keeps your reminder.

Choose **Usage period → Custom dates** to enter a start and end date in `YYYY-MM-DD` format. The fields start with the last seven local dates. The panel updates as you edit and keeps both dates when refreshed. Invalid or expired dates show a message and hide the range totals. The monthly reminder still covers this month.

For a period covering multiple dates with at least one recorded reply, expand **Daily usage**. Each column is one local day, oldest first. OpenRouter charges and OpenAI estimates share a dollar scale. Tokens and replies each use their own scale. A thin line means a reported zero, and a blank means there was no reading for that metric. Point to a day or choose its **Usage date** for exact amounts and counts, including any unpriced replies. The date picker starts on the latest day with activity.

Expand **Compare with previous 7 days** under **Last 7 days** to see two weeks side by side. Other dated periods use the same number of days immediately before the selected range. The table shows the local dates and subtracts the previous value from the selected value. OpenRouter charges and OpenAI estimates stay separate. A dash means a value is unavailable. Partial totals show what was recorded, with no change calculated for incomplete figures. Resetting usage can remove earlier readings.

**Input tokens** and **Output tokens** show whether larger requests or longer answers drove a change. Each period needs consistent counts for all its replies to show a breakdown. If only one period qualifies, you can see its counts with dashes in the other period and change columns.

Use `w11term-cli analysis-usage` to read the same totals with the GUI open or closed. This offline command reads the current Windows user's usage ledger and, for `--budget` without an amount, the local reminder setting. It never contacts a provider, loads conversation content or resets counters.

```powershell
$usage = (& $ctl analysis-usage | ConvertFrom-Json).result
$usage.totals
$usage.providers | Format-Table provider, replies, total_tokens, charged_usd, estimated_usd, unpriced_replies
$usage.providers | Format-Table provider, priced_replies, average_charged_usd, estimated_replies, average_estimated_usd

$month = (& $ctl analysis-usage --period this-month | ConvertFrom-Json).result
$month | Select-Object period, from, through, undated_replies
$month.providers | Format-Table provider, replies, charged_usd, estimated_usd

$check = (& $ctl analysis-usage --budget 25.00 | ConvertFrom-Json).result
$check.budget | Format-List target_usd, counted_usd, remaining_usd, days_remaining, remaining_per_day_usd, over_usd, reached, unpriced_replies

$week = (& $ctl analysis-usage --period last-7-days --daily | ConvertFrom-Json).result
$week.daily | Format-Table date, replies, total_tokens, charged_usd, estimated_usd, unpriced_replies

# Compare two adjacent weeks from a single local snapshot.
$usage = (& $ctl analysis-usage --period last-7-days --compare | ConvertFrom-Json).result
$usage.previous.totals, $usage.totals | Format-Table replies, charged_usd, estimated_usd, unpriced_replies

$direct = (& $ctl analysis-usage --provider openai --period last-7-days --daily --compare | ConvertFrom-Json).result
$direct.daily | Format-Table date, replies, prompt_tokens, completion_tokens, estimated_usd
```

Add `--compare` to a dated `--period` to receive a `previous` object with inclusive local dates `from` and `through`, `totals` and `providers`. The two ranges cover the same number of calendar days. For example, on March 10, `this-month` compares March 1–10 with the ten days ending on the last day of February. Add `--daily` to include daily rows in both ranges. The comparison requires both ranges to fit within the last 90 local dates, so `last-month` can be unavailable near the end of a long month. Neither `since-reset` nor `--budget` supports `--compare`.

The optional `--period` accepts `since-reset`, `today`, `last-7-days`, `last-30-days`, `this-month` or `last-month`. When specified, the response also includes `period`, inclusive local dates `from` and `through` (`YYYY-MM-DD`, both null for `since-reset`), and the number of legacy `undated_replies` in scope. The default command keeps its original JSON fields.

Use `--provider openrouter`, `--provider openai`, `--provider compatible` or `--provider webui` to match the provider filter in Model settings. The result identifies the selected `provider`. All totals, days, previous periods and undated counts cover just that provider. Each `providers` array contains one entry even on quiet days. With no date selection the filter applies to **Since reset**. Monthly reminders cover all providers, so use `--period this-month` for a single provider instead of combining the filter with `--budget`.

With `--compare`, `spend_changes` lists each provider with at least one reply and complete prices in both periods. The array is empty when none qualify. Each entry identifies the `provider`, its `basis` (`charged` or `estimated`), `previous_replies` and `selected_replies`. To separate the two effects, w11term multiplies the previous total by the selected count, divides by the previous count, then rounds once to the nearest nanodollar, with ties rounded up. The difference from the previous total is `reply_count_effect_usd`. The difference from that intermediate amount to the selected total is `average_cost_effect_usd`. These signed decimal strings add up to `change_usd`, including when the two effects cancel each other out.

Use `--budget 25.00` in place of `--period` for a one-time comparison against $25 this local calendar month. It accepts USD 0.01 through 999999.99 and leaves preferences unchanged. Omit the amount to read the saved reminder. The report includes `budget` (null when disabled). `counted_usd` adds reported charges and OpenAI estimates. `reached` includes equality. Both `remaining_usd` and `over_usd` have a floor of zero. Check `unpriced_replies` for missing amounts. This comparison excludes undated replies, and any reset clears earlier spend from it.

`days_remaining` counts the local dates from `through` up to and including the last day of that month. `remaining_per_day_usd` splits the remaining amount evenly over those dates and rounds down to nine decimal places. It is zero at or above the target and null for a positive share below $0.000000001. The daily figure is advisory.

Add `--daily` to any dated period or budget check to include a `daily` array. Each row has a `date` in `YYYY-MM-DD` format, the same fields as `totals` for the providers in scope, and its own `providers` array in the same order as the period report. Rows include empty days in calendar order. Daily rows require a dated range or budget because `since-reset` can include replies outside the retained daily history.

For specific local calendar dates, use `--from` and `--through` together in place of `--period`. Both endpoints count. The result uses `period: custom` and includes the same provider totals, optional daily rows and optional comparison as a named period. The dates and any comparison must fit in the last 90 local dates, including today. Dates use the Windows time zone at completion, so a provider statement using another time zone can group charges differently.

```powershell
# Check the two most recent complete local days against the two days before them.
$today = (Get-Date).Date
$start = $today.AddDays(-2).ToString("yyyy-MM-dd")
$end = $today.AddDays(-1).ToString("yyyy-MM-dd")
$usage = (& $ctl analysis-usage --from $start --through $end --daily --compare | ConvertFrom-Json).result
$usage.daily | Format-Table date, replies, charged_usd, estimated_usd, unpriced_replies
```

To check which provider accounted for a spike, choose the linked date beside **Daily peak**. Each chart opens its own highest recorded day, choosing the most recent date in a tie. The marker follows the selected date across all charts. You can also choose any **Usage date**. The table shows replies, tokens and costs by active provider. Point to a provider row for its average across two or more priced replies. Missing token counts and unpriced replies are marked separately. The CLI includes all four rows even on quiet days.

```powershell
$week = (& $ctl analysis-usage --period last-7-days --daily | ConvertFrom-Json).result
$week.daily[-1].providers | Format-Table provider, replies, total_tokens, charged_usd, estimated_usd, unpriced_replies
```

Version 1 includes `totals` and a `providers` row for each of `OpenRouter`, `OpenAI`, `Compatible` and `WebUI`. The decimal strings `charged_usd` and `estimated_usd` are separate. A missing price is `null`, while a reported free reply counts as priced at zero. For integer arithmetic use `cost_usd_nanos` and `estimated_usd_nanos` in billionths of a US dollar. Check `unpriced_replies` and `unmetered_replies` for missing prices and token counts. A missing ledger returns zero counters. An unreadable ledger returns a JSON error on stderr and exit code 1.

Each summary also includes `average_charged_usd` for OpenRouter and `average_estimated_usd` for OpenAI. Divide the respective total by `priced_replies` or `estimated_replies` to reproduce the mean. Amounts round once to nine decimal places, with ties rounded up. A mean is `null` when there are no applicable replies or when a positive mean would round to zero.

To compare costs at the same volume, use `charged_per_million_tokens_usd` for OpenRouter or `estimated_per_million_tokens_usd` for OpenAI. Each divides the period's cost by total tokens and scales to one million. These figures include free replies and reflect the mix of input, output, caching and fees. A summary with mixed price sources, missing prices or token counts, zero total tokens or a positive rate too small to represent returns `null`. Use `--provider` or the individual provider rows for a breakdown.

`average_tokens`, `average_input_tokens` and `average_output_tokens` are decimal strings in tokens per reply. Each uses the aggregate count divided by all replies in that summary, rounded to two places with ties up. The value is `null` for an empty summary, incomplete counts or a positive mean that would round to zero. Input and output require a consistent breakdown for every reply. Older records may still support `average_tokens`. The comparison in Model settings subtracts the displayed averages when both periods have data.

```powershell
$usage = (w11term-cli analysis-usage --period last-7-days --provider openrouter --compare | ConvertFrom-Json).result
$usage.previous, $usage | ForEach-Object {
    [pscustomobject]@{
        From = $_.from
        Through = $_.through
        Replies = $_.totals.replies
        InputPerReply = $_.totals.average_input_tokens
        OutputPerReply = $_.totals.average_output_tokens
    }
} | Format-Table
```
