# Analysis pricing

Pricing snapshot checked on December 15, 2026.

w11term tracks completed analysis requests on this Windows account. Every follow-up or second opinion is a separate request. Reopening a saved answer preserves its original cost and does not count it again. For streamed replies, later usage fields update earlier ones. Repeated events count once. Cancelled or incomplete requests can still incur provider charges that w11term never receives.

Some requests finish normally or reach the output limit without returning any visible answer. If the provider confirms completion and supplies a charge or usable counts, the review shows those amounts and adds one request to **Usage on this device**. Only a reply that hit its limit suggests raising it. The conversation stays unchanged and your question and attachments remain editable. A retry requires fresh approval and can incur another charge. Device and CLI reply counts include these metered requests even though they add no answer to the conversation.

| Destination | How the price is determined |
| --- | --- |
| OpenRouter | The account charge in [`usage.cost`](https://openrouter.ai/docs/guides/guides/usage-accounting). An explicit zero counts as free. A missing charge stays unknown, even if an upstream cost is present. |
| OpenAI at `https://api.openai.com/v1` | An estimate using the returned model ID and [Chat Completions token counts](https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create/). |
| Other compatible servers and Open WebUI | Token counts when supplied. Prices stay unknown even if the server reports a familiar model ID. |

When you enter `https://openrouter.ai/api/v1` or its full `/chat/completions` URL in the compatible endpoint editor, usage goes into the OpenRouter totals. Only the exact resolved endpoint qualifies. This choice still uses the compatible connection’s key and request settings. Choose the built-in OpenRouter connection to use its routing and data collection controls. Previously unpriced replies keep their original records.

Amounts are stored in billionths of a US dollar. OpenRouter decimals are rounded once to that precision. Invalid amounts, overflow and positive values that would round to zero remain unpriced.

An unusable token count leaves the completed answer available. Each incoming counter accepts a nonnegative integer up to 4,294,967,295. Device totals use 64-bit counters. If a stream revises the input or output count, w11term drops the earlier total and uses the new total or derives it from the updated counts. A valid OpenRouter charge remains available even when an individual token count is unusable. Direct OpenAI estimates require valid input, output and cache information.

When a stream corrects the input count after reporting cache reads or writes, w11term waits for updated counts for those same fields. If they never arrive, the reply and token totals remain available and the OpenAI estimate stays unavailable.

## Before sending

On a built-in OpenRouter request, the review can price the selected reply limit using the model catalog already loaded in this window. At $10 per million output tokens, for example, 4,096 output tokens would cost $0.04096. Input and request fees are separate. Refreshing the catalog updates this comparison and any monthly warning without sending a prompt. Completed replies still use the charge reported by OpenRouter.

The comparison requires an exact model ID and an unconditional output rate. It stays hidden if the entire reported context window would be needed for output alone, or a positive amount would round to zero. A free output rate displays $0.00. The comparison cannot establish that the input and output together fit the model.

When a direct OpenAI request uses a model with a known local rate, the review shows what the output alone would cost if the reply used the entire selected token allowance. Models with a distinct long-context rate show both amounts. The preview uses the requested model and standard list prices. It makes no network request and adds nothing to usage totals.

Input and cache charges are separate. The actual reply may use fewer tokens or report a different model. After the reply, the usage estimate uses the returned counts and model ID. Changing the reply limit requires a new review.

If a metered direct OpenAI reply reports a different model ID, the heading identifies the requested model and flags the difference. This can happen when an alias resolves to a dated snapshot. An unrecognized returned ID leaves the cost unavailable even if the requested model has a preview price. A saved reply remembers the difference without storing the additional ID. The comparison stays out of device totals and Open WebUI uploads.

If the provider supplies usage without visible answer text, check the message in the review. It identifies when the returned model determined the estimate or had no local rate, even if the reply stopped at the output limit.

## Check a model before sending

For a direct OpenAI connection, type an exact model ID in **Model settings** to see standard input and output prices from the local table. No catalog request is needed for that lookup. A model with a higher long-context rate is flagged. During review, check the output costs at the selected reply limit.

Choose **Refresh OpenAI models**, then **Lowest input rate** or **Lowest output rate** to compare known standard rates in USD per million tokens. Models outside the local table sort last with **Rate unknown**. Sorting leaves the selected model and request approval alone. Only the official Chat Completions destination uses these local rates. Open WebUI and other compatible endpoints do not inherit them from a model name.

After a direct OpenAI response, choose **Get a second opinion** and sort by **Cost at last usage**. This estimates what each model would charge for the original input and output token counts. It assumes uncached text and uses the higher long-context rate where applicable. The original response must include consistent counts. Unknown prices sort last. Check that the model accepts the request size separately.

Sorting runs locally and leaves your recorded charges alone. Another model may count the same input differently or give a longer reply.

When you choose **Review second opinion**, the selected model's rates also show an estimate at the previous input and output counts. This works with a manually entered OpenAI model ID or an OpenRouter model in the refreshed catalog. OpenRouter estimates include one request fee. This comparison uses the original reply length. The separate output preview uses your selected reply limit.

In OpenRouter settings, choose **Refresh model catalog**. Select a model or enter its exact ID. The same details follow that ID into the request review and the second opinion picker. A model outside the current filter can still show its details if its ID is in the loaded catalog.

When the catalog includes context sizes, **Any context** beside model search lets you narrow the list. Select **1M+ tokens** to show models that advertise at least 1,000,000 tokens. The other choices start at 64,000, 128,000, 256,000 and 512,000 tokens. Combine this with a name or ID search. Models with unknown sizes reappear when you return to **Any context**.

Filtering leaves your model ID and the local input limit unchanged. Pick a model from the list to change which one receives the request. A second opinion starts with the full catalog and has its own filter. Refreshing the catalog keeps each picker's search, context minimum and sort order. If the new catalog omits the data needed for a control, that control returns to its default.

Choose **Best match** beside the model list to change its order. **Lowest input rate** helps compare large prompts, **Lowest output rate** helps compare long replies, and **Largest context** puts the widest windows first. Each row shows the selected rate in USD per million tokens or the context size in tokens. Models with missing values come last. The list only offers an order when the catalog includes that information.

Reordering the list leaves the selected ID and request approval unchanged.

In **Get a second opinion**, choose **Cost at last usage** to compare models with the input and output token counts from the original OpenRouter reply. For example, at $1 per million input tokens, $10 per million output tokens and $0.001 per request, 50,000 input tokens and 100 output tokens would cost $0.052. Changing the sort stays local. It sends nothing and leaves usage totals alone.

This comparison uses base rates and one request fee. It treats all input as uncached and counts reasoning tokens only as part of the output. Another model may tokenize the same question differently or return a different length answer. Models with incomplete pricing, conditional rates or a known context window too small for the sample appear last with **No estimate**. The option requires consistent input and output counts and at least one model with a usable price.

The [OpenRouter model catalog](https://openrouter.ai/docs/guides/overview/models) supplies the context window in tokens and base token prices. w11term displays rates in USD per million tokens, any nonzero request fee and a notice for conditional pricing. For instance, a longer prompt can change the rate. Unavailable values are omitted. An explicit zero rate applies only to that component.

The catalog is a snapshot from your last refresh. A context window counts tokens, while the local input limit counts UTF-8 bytes. Neither the catalog rates nor the text size determine the recorded charge. Usage totals use the charge OpenRouter reports after the request.

## How much did caching change the estimate?

For a priced direct OpenAI reply with cache reads or writes, look below the reply total. w11term compares the estimated input cost with the cost of the same prompt at the ordinary input rate for that request. Both sides use the same context tier.

For example, if the whole prompt would cost $0.10 and ordinary input, cache reads and cache writes together cost $0.07, the reply shows a $0.03 saving. If writes outweigh the discount on reads, the reply shows the added cost. Output is independent of this comparison.

The comparison adds nothing to the reply total, device history or monthly budget. Saved replies retain the original comparison. Older replies without a recorded baseline and OpenRouter replies show no comparison.

## Conversation and device totals

When [OpenAI](https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create) or [OpenRouter](https://openrouter.ai/blog/announcements/smarter-charts-inline-svgs-and-live-usage-accounting/) includes a reasoning token count, the reply shows it inside the output count. For example, **4,096 output (4,096 reasoning)** can explain why a request used its whole allowance before displaying an answer. The breakdown adds no extra tokens or cost. w11term keeps only the count from this field and ignores invalid counts.

**Cost unavailable** explains what prevented pricing. For example, a provider can return no usage data, OpenRouter can omit the charge, or OpenAI can report a model or service tier without a matching local rate. Saved replies keep the reason available at the time of the request. Older replies can have less detail. Unpriced replies still contribute any usable token counts. An explicit zero charge appears as **Charged $0.00**.

The **Reply limit** applies to each submitted request separately. The default of 4,096 tokens gives the client a 60 second deadline and up to 4 MiB of response traffic including stream framing. Choosing 8,192 or 16,384 tokens scales those bounds to 120 seconds and 8 MiB or 240 seconds and 16 MiB. The decoder still caps individual events, a single JSON response and assembled text at 256 KiB each. The usage display uses the counts returned by the provider. Raising the maximum alone adds no tokens to those counts.

The latest reply shows input and output tokens when available. If the provider omits the total, w11term adds those two counts. Cached tokens are part of the input and count only once. After a follow-up, **Current conversation** shows token totals even when the service supplies no prices. A reply without counts is marked separately from a reported zero.

**Current conversation** sums the replies on the current branch. You can also check individual reply prices in Earlier replies, the second-opinion comparison, Recent analyses and Saved analyses. Choosing fewer replies changes the conversation subtotal. The device totals still include every recorded completion, including the unchosen second opinion. Resetting device totals leaves saved replies intact.

When inspecting a reply in **Earlier replies**, **Recent analyses**, **Saved analyses** or a second opinion, the token counts and price come from that response. Changing the selected provider or model leaves them intact. A missing price stays unavailable. An answer cut off at its limit stays marked incomplete after you ask for a continuation.

## Local calendar periods

Choose a provider beside **Usage period** to filter the totals, daily chart, day details and previous period together. This lets you see a complete token breakdown for one provider even if another supplied no counts. Refresh keeps the filter. The monthly budget always includes every provider. Choose **All providers** and **Since reset** to reset device usage.

The provider summary shows an average for two or more priced replies. For example, an OpenRouter charge of $0.50, a free reply and an unpriced reply average $0.25 across the two known prices. The OpenAI estimate has its own average. Each period uses its underlying totals so a quiet day and a busy day get the correct weight. The comparison reports a change only when both periods have complete prices for that provider. The averages are calculated locally from existing totals without retaining individual requests.

Expand **Compare with previous…** to see how the number of replies and average cost per reply affected spending. Suppose one reply cost $0.40 last week and two replies cost $0.50 this week. At the old average, the extra reply would have added $0.40. This week’s lower average offset $0.30, leaving a $0.10 increase. The breakdown alone cannot tell you whether the model, its rates or the amount of text changed.

To see whether requests grew, select a provider and compare **Input per reply** with **Output per reply**. For example, if input rose from 100 tokens across one reply to 160 across two, the average fell from 100 to 80. Each period uses its own totals and reply count. The comparison skips these rows when both periods have at most one reply. A dash means a count is unavailable. Older records can have a total without a reliable input and output split.

The comparison keeps OpenRouter charges and OpenAI estimates separate. Each provider needs at least one reply and complete prices in both periods. The app omits the explanation when both effects are zero.

**Per 1M tokens** compares recorded cost at the same token volume. For example, $0.10 over 100,000 tokens works out to $1.00 per million. If another 100,000 tokens were free, the combined rate would be $0.50. The blend reflects input and output mix, caching and any fees included in the price. It can change even when a model's published rates stay the same.

Each period needs a positive token total and complete token counts and prices for the provider. The comparison skips a row when both periods were free. In `w11term-cli analysis-usage --period last-7-days --compare --daily`, check `charged_per_million_tokens_usd` for OpenRouter or `estimated_per_million_tokens_usd` for direct OpenAI. These decimal strings are rounded to the nearest billionth of a dollar. Mixed providers, missing data and positive amounts too small to represent give `null`. Use the provider rows or select one with `--provider`.

**Model settings → Usage on this device** and [`w11term-cli analysis-usage --period`](control/costs.md#set-the-analysis-limit-and-check-costs) use the same daily totals. w11term assigns the local Windows date at completion, so a request that crosses midnight counts on the following day. Traveling or changing the Windows time zone leaves the dates of earlier replies intact. A provider’s billing period can use a different time zone.

The Windows user’s DPAPI-protected usage file holds provider totals since reset and up to 90 local days of provider summaries. Each completion prunes older daily summaries while keeping their contributions to **Since reset**. The file omits individual request times, models, hosts, keys and conversation content. Existing totals from builds that recorded no dates stay under **Since reset**. The date filters show only replies recorded with a date.

The local summaries also count how many replies supplied both input and output counts consistent with their token total. A report of 100 tokens with 80 input and 20 output includes any cached input in the 80. If one provider reports only a total, other providers can still show their own breakdown. Earlier summaries retain their charges and totals but cannot establish whether every reply included both counts.

Update the GUI and CLI together. Once a new reply writes the additional counter, older builds that reject unfamiliar ledger fields cannot read the updated usage file.

## Monthly reminder

In **Model settings → Usage on this device**, choose **Set monthly reminder** and enter a USD target. The amount is shared by all analysis tabs on this Windows account. Windows protects it separately in `analysis-budget.dpapi`. Changing the target leaves usage intact. Clearing usage restarts the comparison at zero with the same target.

When you review a request, w11term checks the local files in the background. The line above Send shows recorded spend through the displayed local date. It includes OpenRouter charges and direct OpenAI estimates, with separate labels for each. Replies without a price and older entries without dates are excluded. A missing price can make the remaining amount look too high.

The reminder also divides the remaining amount evenly across the local days left in the month, including today. With $12 remaining on April 25, that gives you $2 per day for six days. On the final day, the entire remaining amount is available for that day. This figure follows the global reminder even if you filter the usage charts to one provider.

For direct OpenAI and built-in OpenRouter requests with an output preview, the reminder flags when a reply at the selected token limit could use up the remaining amount on output alone. It says when this only applies at the long-context rate. Input, cache and other fees are separate. A shorter answer can cost less. The comparison leaves the recorded totals unchanged.

For a second opinion, the reminder also checks the estimate at the original request’s token counts, including uncached input and any known OpenRouter request fee. With $0.05 left, a $0.052 estimate triggers a warning even when output at the reply limit costs only $0.04096. If both comparisons reach the remaining amount, the reminder shows the previous-usage warning once. Neither estimate is recorded as spending.

The reminder does not predict the next request, block sending or enforce a provider spending limit. Review again for a fresh snapshot after another window finishes a request or the local month changes. You can also use `w11term-cli analysis-usage --budget` to check the saved target or `--budget 25.00` to try a different amount once.

## OpenAI estimates

For a new direct OpenAI estimate, the line below the total shows the separate costs of uncached input, cache reads, cache writes and output. Zero cache costs are omitted. **Long-context rates** indicates that the higher rates applied. Saved replies keep the amounts calculated when the answer arrived. Older replies with only a total remain unchanged. This breakdown stays with the reply and adds no data to device totals.

The [local rate table](https://github.com/conclavio/w11term/blob/main/src/openrouter/cost.rs) uses [standard text prices](https://developers.openai.com/api/docs/pricing.md) and individual model pages such as [GPT-5 mini](https://developers.openai.com/api/docs/models/gpt-5-mini). A missing or null service tier assumes standard rates. Any explicit tier other than `default`, an unlisted model or snapshot, missing input or output counts, or inconsistent cache counts leaves the price unknown.

- Subtract cached reads and cache writes from prompt tokens before charging ordinary input. Missing cache counters count as zero. Apply the model's cached input price to reads and the [default 30-minute write price](https://developers.openai.com/api/docs/guides/prompt-caching) to supported writes.
- Charge completion tokens once, including reasoning tokens already in that count.
- Above 272,000 prompt tokens, apply long-context rates to the entire request for models with a published long-context price.

Account discounts, regional premiums and other billing adjustments can change the invoice. Check provider billing records for actual spend.
