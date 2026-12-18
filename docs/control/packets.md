# Capture packets and open Wireshark

[CLI reference](../../CONTROL.md) · [Guides](../README.md) · [w11term](../../README.md)

- [Capture Linux packets and open Wireshark](#capture-linux-packets-and-open-wireshark)
- [Review packets and conversations](#review-packets-and-conversations)
- [Compare captures and export excerpts](#compare-captures-and-export-excerpts)
- [Capture from the CLI](#capture-from-the-cli)
- [Check packet comparison limits](#check-packet-comparison-limits)

## Capture Linux packets and open Wireshark

If you switch tabs or panes while preparing a capture, choose **Return to source pane** to resume a Health selection or reviewed plan on the original SSH session. This preserves the filter and any completed review. It sends no commands and starts no capture. If the connection ended, make a new selection and review it on a connected SSH pane.

If interface discovery or review finds that `tcpdump` is missing, choose **Insert** to [place the command at the original SSH prompt](diagnostics.md#check-diagnostic-tools) or use the copy icon. Review the suggested command and run it on that host, then choose **List capture interfaces** or **Review packet capture** again. w11term offers a command only when it recognizes the distribution and package manager. You can still open existing captures on Windows.

In the Windows app, select a connected Linux SSH pane and open **More → Diagnostics → Packet capture** or search for it in the command palette. Choose the interface, optional BPF filter, snap length, duration, and byte budget. Turn on **Use RAM-backed scratch storage** to require tmpfs. **Review packet capture** shows the verified host, effective packet limit, scratch location, and tcpdump arguments. **Capture and save…** starts the capture after you choose a new Windows file. **Stop and save** asks the running tcpdump to finish writing its capture, then transfers the verified file. The result reports why the capture ended and how many packets the kernel dropped when tcpdump reports that count.

Expand **Capture settings files** to save the current inputs as a new JSON file or load settings from an earlier run. Loading fills the editable fields and clears the previous review. Select the SSH pane and review the settings for that connection before capturing. The file contains `schema_version: 1` and `options`, using the packet capture request's option fields. It carries the interface, filter, duration, snap length, packet and file limits, byte budget, and scratch settings.

Use `--settings PATH` in place of the capture option flags in both CLI commands. Pass the pane, review ID, connection generation, and output path as usual. Both commands read the settings file when called. If its capture options change after preview, run the review again.

Use `save-packet-capture-settings` to create the same JSON from the capture flags without launching w11term or connecting to SSH. With `--output-file`, it saves a new file and returns its path in the JSON reply. Omit the option to print the settings to stdout.

```powershell
$settings = '.\packet-capture-settings.json'
& $ctl save-packet-capture-settings --interface lo --filter 'udp and port 4321' --seconds 15 --output-file $settings
$plan = (& $ctl --pid 12345 preview-packet-capture --pane 1 --settings $settings | ConvertFrom-Json).result.plan
& $ctl --pid 12345 capture-packets --pane 1 --settings $settings --connection-generation $plan.connection_generation --review-id $plan.review_id --output-file '.\after.pcap'
```

To save a PCAP and its report in one step, select **Save JSON report alongside capture** during review. This option starts off for each new review. The JSON includes the SSH endpoint, host key fingerprint, filter, settings, scratch location and tcpdump arguments. It also records the capture filename, byte count, SHA-256, stop reason, available packet counters and rolling-buffer outcome.

For `traffic.pcap`, w11term saves `traffic.pcap.json` in the same folder. If that name is taken, it tries `traffic.pcap-2.json`, then `traffic.pcap-3.json`. It verifies the report against the PCAP before linking it in Recent. If saving or verification fails, the capture remains available.

Choose **Save capture report…** on a completed capture to pick another location or save a report later. This also works after the SSH pane closes.

Choose **Reuse capture settings** on a completed capture or after verifying a report with recorded settings. The command fills the editable capture form and leaves the displayed capture available. Select the SSH pane for the new run, review the interface and limits, and choose a new output file to start it.

After the new run is saved, **Compare with original capture** opens the source as **Before** and the new capture as **After**. w11term checks the saved sizes and SHA-256 values before comparing. **Back to capture** returns to the new capture.

Pass `--report-file '.\after.pcap.json'` to `capture-packets` to save the report automatically. The reply includes `result.report_path` after export. If the report destination becomes unavailable during capture, the verified PCAP remains saved and the reply includes `result.report_error` alongside `result.capture`. Choose a new path for each file.

Open the capture and choose **Verify capture report…**, or use `verify-packet-capture-report CAPTURE REPORT` from a shell. Either check compares the file's byte count and SHA-256 with the selected report and works offline. You can verify a moved or renamed capture. Windows shows the recorded host and host key, interface, filter, snap length, stop reason, and available drop and rotation counts after a match. The CLI returns the two absolute paths, byte count, digest, and the report's descriptive metadata in `result.details`. A digest-only report returns `details: null`. Invalid digests and mismatches return a nonzero exit code and a JSON error. The digest checks the capture file itself. The host, settings, and counters are the values recorded in the selected report.

```powershell
& $ctl verify-packet-capture-report '.\after.pcap' '.\after.pcap.json' --save-settings '.\packet settings.json'
```

Use `--save-settings PATH` to write the recorded capture options to a new settings file after verification. The reply includes `result.settings_path`. Load the file in the Windows panel or pass it to `preview-packet-capture --settings PATH` for a fresh review.

Choose **Open in Wireshark** after saving. w11term looks in the standard Windows Program Files folders. Use **Choose Wireshark executable…** for another installation. The saved capture stays available after you disconnect the SSH pane or close the packet capture panel.

If Windows cannot find Wireshark when you open a capture or comparison, choose **Browse…** to locate an existing installation or **Download page** to open the [official Wireshark download page](https://www.wireshark.org/download.html) in your default browser. The capture stays on your PC. After installing Wireshark, open the saved capture again.

Choose **Open capture file…** in the same panel to reopen a local PCAP or PCAPNG file from an earlier session. This works without SSH. The panel shows the format, file size, packet count, captured bytes, truncated packets, and interface link types. The timestamp span uses the earliest and latest timestamps and shows how many packets were timestamped. The scan stops after one million records or blocks and reads only a bounded prefix of each packet. A partial summary shows the reason it stopped. **Open in Wireshark** opens the original file for packet analysis. [PCAP format](https://datatracker.ietf.org/doc/draft-ietf-opsawg-pcap/) · [PCAPNG format](https://datatracker.ietf.org/doc/draft-ietf-opsawg-pcapng/) · [Link types](https://www.iana.org/assignments/pcap)

Use `inspect-packet-capture` to read the same summary as schema-version-1 JSON without a running w11term instance. The report records the local filename, numeric link types, and the timestamp span in nanoseconds as a decimal string. A missing span is `null`. An incomplete scan returns the verified prefix with `complete: false` and the reason in `issue`. A file with an invalid capture header returns a nonzero exit code. Use `--output-file` to save the report to a new file and get its absolute path in the CLI reply.

## Review packets and conversations

After **Capture and save…**, w11term checks the saved file on a background thread and shows packet details alongside the capture result. Expand **Packet timeline** to inspect a time range, or open a conversation list to see which endpoints exchanged traffic. A rolling capture summarizes the packets still in the file. Each new capture starts with a fresh selection.

The capture remains saved if w11term cannot build a summary. You can still save its report or open it in Wireshark. Comparisons check the saved bytes again.

The capture and interface summaries show captured bytes and original packet bytes. Original bytes sum each observed record's packet length before snap-length truncation. For legacy records with a shorter original length field, the total uses the captured length. Use the interface and OS drop counters to check for capture loss when a file provides them. JSON includes `original_bytes` in the overall and per-interface totals. [PCAP packet records](https://ietf-opsawg-wg.github.io/draft-ietf-opsawg-pcap/draft-ietf-opsawg-pcap.html#section-5) · [PCAPNG packet blocks](https://ietf-opsawg-wg.github.io/draft-ietf-opsawg-pcap/draft-ietf-opsawg-pcapng.html#section-4.3)

Add `--all-conversations` to include every tracked IP and transport pair, or use `--filter-conversations 'udp 443 192.0.2.0/24'` to search both lists with the same terms as the app. The optional `conversation_results` object contains `ip` and `transport` arrays ranked by captured bytes. A search with no matches returns empty arrays. The existing top-ten arrays and scan coverage remain available in the same report.

Use **Saved capture interfaces** when a capture contains multiple interfaces. Each entry shows the recorded name when available, link type, snap length, packet count, bytes, truncation, and timestamp coverage. The JSON `interface_details` array includes the same breakdown. PCAPNG sections are numbered starting at one, and interface IDs start at zero within each section. A classic PCAP file has one implicit interface with a `null` section. A `null` snap length means the PCAPNG interface has no limit.

If a PCAPNG file records interface statistics, the panel shows the newest timestamped counter snapshot for that interface. These cumulative counters can report packets received, accepted by the filter, delivered, dropped by the interface, or dropped by the OS. The JSON `capture_statistics` object includes the snapshot time as `timestamp_unix_ns`, a decimal nanosecond string. Missing counters are `null`. Each snapshot is reported once, and the packet-record totals still describe the packets stored in the file. [PCAPNG Interface Statistics Block](https://datatracker.ietf.org/doc/html/draft-ietf-opsawg-pcapng-06#section-4.6)

Expand **Packet timeline** to see packet activity across the whole capture, with the peak bucket and its captured bytes. The timeline uses up to 64 equal-width buckets of at least one microsecond, including empty intervals, and counts packets that have usable timestamps. The JSON `timeline` object gives the start and bucket width as decimal nanosecond strings, followed by packet and byte counts for each bucket. Bucket intervals include their start and exclude their end. A capture without usable timestamps has a `null` timeline. The timeline covers the scanned prefix when the report is partial.

Hover to read packet and captured byte counts. Click one interval or drag in either direction to select a range. The highlight previews your selection until you release the pointer. For keyboard selection, choose **Start interval** and then **Range ends at**. Changing the start resets the selection to that one interval. The default selection is the earliest interval with the most packets.

Switch between **Packets** and **Captured bytes** to rescale the chart without moving the selection. **Go to peak** selects the earliest interval with the highest value for that measure. If all values are zero, the button is disabled. To ask about the selection, choose **Review interval with OpenRouter…** and [review the aggregate figures](analysis.md#review-terminal-text-with-openrouter) before sending.

The selection includes any empty intervals between its endpoints and skips packets without usable timestamps. A range with zero packets disables opening and saving that range. **Open interval in Wireshark** uses a UTC display filter with the exact start and exclusive end. **Open in Wireshark** opens the full capture. [Wireshark display filters](https://www.wireshark.org/docs/man-pages/wireshark-filter.html)

The packet capture panel shows the first and last packet times and the selected interval in the viewing machine's Windows time zone. The comparison shows how the selected elapsed range maps to the local clock for each capture. Each endpoint includes the date and the offset in effect at that instant, including across midnight or a daylight-saving transition.

Expand **IP protocols** for packet and captured-byte counts by outer IP protocol. IPv4 uses its protocol field. IPv6 follows supported extension headers within the first 256 captured bytes and counts unresolved protocol chains separately. The panel also reports unclassified records and identified fragments. It counts observed SYN without ACK, SYN-ACK, RST, and FIN flags when the full TCP header is available, including its options. Later fragments contribute protocol counts when the protocol can be identified. The JSON `ip_protocols` object exposes the same data, with numeric protocol keys in `by_number`. The counts describe captured packets and may include retransmissions. [IANA protocol numbers](https://www.iana.org/assignments/protocol-numbers) · [IPv6 extension headers](https://www.rfc-editor.org/rfc/rfc8200.html#section-4) · [TCP header](https://www.rfc-editor.org/rfc/rfc9293.html#section-3.1)

Expand **IP conversations** to browse tracked outer IPv4 or IPv6 address pairs ranked by captured bytes, with totals and bytes in each direction. This works offline with Ethernet (including up to four 802.1Q or 802.1ad tags), Linux cooked v1 and v2, raw IP, and BSD or Npcap loopback captures. Each captured record contributes once, across all interfaces, with the link header included in its recorded byte count. The panel reports packets without classifiable IP headers and packets omitted after the first 4,096 distinct pairs. A tracked pair continues to accumulate traffic after that limit. JSON lists coverage and the top ten pairs under `ip_conversations`, with packet and byte counts in both `a_to_b` and `b_to_a`. [Link types](https://www.iana.org/assignments/pcap)

Expand **TCP and UDP conversations** to browse tracked address-and-port pairs ranked by captured bytes. Each row combines both traffic directions for one protocol and endpoint pair. The scan tracks the first 4,096 distinct transport pairs independently of the IP conversation list. The coverage count includes classified TCP or UDP packets whose port header could not be used, such as later fragments or truncated transport headers. Packet and byte totals include only records with a usable port header. JSON lists coverage and the top ten pairs under `transport_conversations`. [TCP header](https://www.rfc-editor.org/rfc/rfc9293.html#section-3.1) · [UDP header](https://www.rfc-editor.org/rfc/rfc768.html)

Use **Previous** or **Next** to browse ten pairs at a time. **Filter IP conversations** and **Filter port pairs** search every tracked pair in their respective lists. Enter an exact IP address, address prefix, or CIDR. The transport filter also accepts TCP or UDP, ports, and exact address-and-port endpoints. Separate terms with spaces to require all of them. Select any matching row to open it in Wireshark or save its packets as a capture excerpt.

Select a TCP or UDP row and choose **Open port pair in Wireshark** to open the original capture at that protocol and both address-and-port endpoints, in either direction. The filter selects the transport associated with the outer IP header. Wireshark uses its own dissection and reassembly preferences when displaying the packets. [Wireshark layer filters](https://www.wireshark.org/docs/man-pages/wireshark-filter.html#_the_layer_operator)

Select a ranked pair and choose **Open conversation in Wireshark** to open the original capture with both directions of that outer IP pair. The filter uses the layer operator in Wireshark 4.0 or later. [Wireshark layer filters](https://www.wireshark.org/docs/man-pages/wireshark-filter.html#_the_layer_operator) · [Wireshark 4.0 release notes](https://www.wireshark.org/docs/relnotes/wireshark-4.0.0.html)

Turn on **Limit to timeline interval** to apply the selected packet interval as well. The checkbox shows the start and end relative to the timeline start. The interval includes its start and excludes its end. Choose a different interval in **Packet timeline** to change those bounds. The selection remains in effect when the timeline is collapsed. The checkbox starts off for each opened capture.

In **TCP and UDP conversations**, **Limit port pair to timeline interval** controls the same time limit for both conversation views in that capture.

Choose **Compare captures…** to use the displayed capture as **Before** and choose a second PCAP or PCAPNG as **After**. The comparison shows each capture's packet totals, timestamp span, and coverage. It lists changes across all tracked IP pairs, with packet and byte counts in each direction. Deltas subtract **Before** from **After** and describe the two capture windows as recorded. Partial scans withhold deltas, and pairs whose counts could be hidden by a scan or tracking limit show unavailable coverage. Pair counts describe decoded outer IP headers. Non-IP or undecodable packets contribute to capture totals and the unclassified count.

Choose **Swap captures** to reverse Before and After. The conversation filter, selected conversation, and elapsed interval stay in place. Capture reports, clip criteria, and the selected Wireshark source follow their files. If either source changed since an active elapsed comparison was scanned, w11term keeps the current comparison and shows the error. With the order reversed, **Back to capture** opens the new Before capture.

**Average rates over each recorded timestamp span** shows packets, captured bytes, and original packet bytes per second for each file. Each rate divides the observed total by the time between that file's earliest and latest packet timestamps. Original bytes and their rates help compare files recorded with different snap lengths, including comparisons limited to an elapsed interval. A side needs a complete scan, timestamps on every packet, and a positive span. Conversation averages for packets and captured bytes use the same full-file spans, so a pair with identical packet and byte counts can appear if its average rate changed. Transport averages also require usable TCP and UDP port coverage. JSON reports each scope's `average_rates` with `before`, `after`, and the difference when both rates are available. Capture-wide and elapsed-interval rates include `original_bytes_per_second`. It lists pairs whose counts stayed the same under `rate_only_changes`.

Expand **Elapsed packet timeline** to compare bursts on two charts with the same interval widths and vertical scale. Choose **Packets** or **Captured bytes** for both charts. **Combined peak** selects the earliest interval with the largest observed total across both files. Changing the scale alone keeps the selected range and any attached evidence intact.

## Compare captures and export excerpts

For ordinary captures, each file's first timestamped record marks zero. Out-of-order records can appear at negative offsets. Hover over either chart to read the same interval on both sides. Click to select one interval or drag in either direction to preview a range. Release to apply the selection. You can also choose a **Start interval**, then use **Range ends at** to include more consecutive intervals. Dots mark missing coverage. The charts highlight the range and show the observed packet and byte totals for both files. The charts count timestamped records from the scanned portion. Intervals between a side's occupied buckets can show zero, and intervals outside its occupied span show unavailable coverage. The Before and After Wireshark buttons open the selected range on each file's original clock when that side has packets in it. Text and JSON exports include the aligned intervals. JSON `timeline` gives the two Unix timestamp origins, shared start offset and bucket width as decimal nanosecond strings. Each bucket contains both observations and uses `null` for a side outside its timestamped coverage.

Expand **IP protocol changes** to see which decoded protocols account for changed packet or byte totals. TCP flag observations show counts and decoded-header coverage for each file. TCP flag deltas require complete scans, no unresolved IP protocol chains, and usable headers for every classified TCP packet on both sides. Text and JSON exports include these observations. JSON uses `protocol_changes` and `tcp_flag_comparison`.

Set **Conversation type** to **TCP and UDP ports** to compare changed endpoint pairs across all tracked ports, including changes in traffic direction. Each row identifies its protocol and both endpoints. Deltas require complete scans, resolved IP protocol chains, and usable port headers for all observed TCP and UDP packets on both sides. If the tracking limit leaves a pair's counts unknown, that side and its delta show unavailable coverage. Counts for pairs tracked on both sides remain comparable when the limit is reached. JSON includes these rows under `transport_changes`.

**Filter conversations** searches across all pages in the selected view. Enter an IP address, address prefix, or CIDR, such as `192.0.2.0/24` or `2001:db8::/32`. The transport view also accepts TCP or UDP, an exact port, or an address and port such as `[2001:db8::1]:443`. Separate terms with spaces to require all of them, such as `tcp 443 192.0.2.0/24`. The count shows how many conversations matched. **Clear conversation filter** restores the full list. Exports always include the full comparison.

Choose **Export comparison…** to save a new Text or JSON report. The report includes both capture filenames, totals, scan coverage, and every changed IP and transport pair across all pages. Use `compare-packet-captures BEFORE AFTER [--format json|text] [--output-file PATH]` to produce the same report offline. JSON is the CLI default and represents unavailable counts and deltas as `null`. Each file is subject to the same scan limits as `inspect-packet-capture`.

In the comparison, select a changed IP or transport pair, choose **Before capture** or **After capture**, and choose **Open conversation in Wireshark**. The source defaults to **After capture**. Wireshark opens the selected original file with both directions of the pair, including when the summary reports zero packets or unavailable coverage for that side. A transport row also filters by the protocol and both ports. Use **Choose Wireshark executable…** to select an installation from the comparison view.

Choose **Open both** beside **Open conversation in Wireshark** to launch the selected pair in both originals at once. For timeline-only review, **Open both intervals in Wireshark** uses the highlighted elapsed range on each file's own clock. An elapsed filter needs a timestamp origin in both captures. The launcher checks both files and filters before starting either process. [Wireshark command-line options](https://www.wireshark.org/docs/man-pages/wireshark.html)

Turn on **Limit to elapsed interval** to apply the selected interval from **Elapsed packet timeline** to the conversation. The same elapsed bounds are translated to the chosen file's clock. The checkbox remains active when the timeline is collapsed. A capture without timestamped records cannot open with the interval applied. Clear the checkbox to open the whole conversation. The interval affects Wireshark only, and the comparison and its exports still cover both files in full.

Choose **Compare selected interval** in **Elapsed packet timeline** to recompute the report for the highlighted range. Counts, protocol and conversation changes, and exports use only timestamped packets reached by the scan at or after the start and before the end. Rates divide by the full range's width. A side needs a complete scan, timestamps on every source packet, and a recorded span that covers the range for rates and signed changes. A scoped conversation opens in Wireshark at the report's range. **Compare whole captures** restores the full report. The equivalent CLI option is `compare-packet-captures BEFORE AFTER --elapsed-ns START:END`, using signed integer nanosecond offsets from each file's first timestamped record. JSON includes both offsets, both absolute ranges, and timestamp coverage in `window`.

Choose **Save capture excerpt…** in a saved capture's timeline, or **Save Before excerpt…** or **Save After excerpt…** in an elapsed comparison. The new capture preserves selected packet bytes, order, and original timestamps in PCAP or PCAPNG. PCAPNG retains the interface definitions needed by those packets and omits capture-wide statistics, comments, decryption-secret blocks, and unrelated metadata. The writer scans the source within the usual record limits and publishes a new file only when the scan succeeds and packets match. For a scripted export, use `clip-packet-capture FILE --elapsed-ns START:END --output-file PATH`. The signed nanosecond bounds are relative to the first timestamped record, include the start, and exclude the end. [PCAPNG format](https://www.ietf.org/archive/id/draft-ietf-opsawg-pcapng-06.html)

Select a conversation and choose **Save conversation excerpt…** or **Save port pair excerpt…** to save both directions of that pair. A comparison uses the selected Before or After source. The export honors an active time limit or the current elapsed comparison window. An IP pair uses the outer IP addresses. A TCP or UDP pair also requires the recorded transport header to contain both ports. Add `--ip-pair A,B`, `--tcp-pair A:PORT,B:PORT`, or `--udp-pair A:PORT,B:PORT` to `clip-packet-capture`. Use brackets around IPv6 addresses with ports. Omit `--elapsed-ns` to select the pair across the whole source, including matching records without usable timestamps.

In a comparison, choose **Save both…** beside the conversation excerpt action or **Save both interval excerpts…** in the timeline. Choose a parent folder. w11term creates a new `packet-excerpts-…` folder with separate Before and After files in their original formats, using each capture's own timestamp bounds. A side with zero matches becomes a readable empty capture. The folder is published after both source scans and both writes succeed. [PCAPNG format](https://www.ietf.org/archive/id/draft-ietf-opsawg-pcapng-06.html)

To save a pair offline, use `w11term-cli clip-packet-captures BEFORE AFTER --output-dir DIR` with `--elapsed-ns START:END`, an IP, TCP or UDP pair filter, or both. An elapsed filter requires a clock on each side. Use `w11term-cli clip-packet-excerpts FOLDER|ZIP --output-dir DIR` with the same filters to narrow a shared pair. It verifies the source manifest when present and keeps the recorded clocks. The JSON reply gives `result.folder` and both `result.excerpts` in Before/After order, including their paths and packet counts.

The pair appears as one **Before + After** entry in Diagnostics history. Choose it to compare the two excerpts again in the original order. The entry's menu can pin the pair, copy both paths, or open one capture on its own. New exports include `w11term-packet-excerpts.json` alongside the two captures. Keep it with the files to preserve each original capture's elapsed zero, even when there are no packets near that point in an excerpt. w11term verifies the byte counts and SHA-256 digests before using those clocks. Pairs without a manifest use each excerpt's own first timestamped packet.

Expand **Exported clip criteria** in a reopened comparison to see the filters used to create it. Narrowing a pair records another step and keeps the earlier criteria. Text reports show the same steps, and JSON stores them in `clip_history` in the order applied. Interval values are decimal nanosecond strings and each side identifies its `elapsed` or `unix` clock. Earlier manifests can still supply clocks without clip criteria.

To open a shared pair, choose **More diagnostic file actions → Open paired packet excerpts…** in Diagnostics overview, drop the folder onto the saved diagnostics area, or run `w11term --open-packet-excerpts "path\to\folder"`. Keep one `before.pcap` or `before.pcapng` and one `after.pcap` or `after.pcapng` in the folder. You can rename or move the folder. Opening it adds the pair at its new location to Diagnostics history.

For an offline report, use `w11term-cli compare-packet-excerpts FOLDER|ZIP [--elapsed-ns START:END] [--format json|text] [--output-file PATH]`. The command verifies both captures when the manifest is present and uses the original clocks for the timeline and any requested elapsed window. Output defaults to JSON on standard output. Comparing or clipping an excerpt ZIP uses temporary storage for the source files.

Use `w11term-cli pack-packet-excerpts FOLDER --output-file pair.zip` to share the captures and their manifest as one ZIP. Use `w11term-cli unpack-packet-excerpts pair.zip --output-dir DIR` to validate the ZIP and publish a new pair folder. Open or compare the folder shown in the JSON reply with the usual commands. Both operations verify the capture digests when the manifest is present. Each archived capture has a 1 GiB limit.

In Diagnostics overview, choose **Save pair as ZIP…** from the pair's file menu. To import a ZIP, choose **Open saved diagnostic…** or drop the ZIP onto the saved diagnostics area, then choose a parent folder. w11term validates the ZIP, opens the extracted pair for comparison, and adds it to history.

```powershell
$summary = & $ctl inspect-packet-capture '.\loopback.pcap' | ConvertFrom-Json
$summary.packets
& $ctl inspect-packet-capture '.\loopback.pcap' --output-file '.\capture-summary.json'
& $ctl compare-packet-excerpts '.\pair.zip' --format text
& $ctl clip-packet-excerpts '.\pair.zip' --elapsed-ns '0:5000000000' --output-dir '.'
```

Opening **Packet capture** with an empty interface starts a read-only device lookup on the selected SSH connection. The suggested device appears first. w11term prefers a default route, then the active device with the highest combined receive and transmit byte count. These are cumulative counters. You can override the choice, refresh with **List capture interfaces**, or type a name if discovery is unavailable. Only **Capture and save…** starts recording after review and destination selection. The fixed action area keeps progress, Stop and errors visible. On completion the view returns to the packet count, size and saved path.

## Capture from the CLI

From the CLI, `w11term-cli [--pid PID] list-packet-interfaces --pane ID` returns device names, details, an optional `recommendation` on the first entry, and the connection generation. [tcpdump device listing](https://github.com/the-tcpdump-group/tcpdump/blob/master/tcpdump.1.in)

Use a connected Linux SSH pane and review the interface, literal tcpdump filter, limits, and scratch location. Pass the same capture options and the returned connection generation and review ID to record. The host needs tcpdump, Bash, GNU coreutils, flock, getent, the SSH SFTP subsystem, and permission to capture on the selected interface. The per-account lock uses a private directory in the home returned by `getent passwd`. The home must be a directory owned by the account, with no group or world write permission. Symlinked homes are unsupported. The first capture needs permission to create the lock directory. [tcpdump manual](https://github.com/the-tcpdump-group/tcpdump/blob/master/tcpdump.1.in)

```powershell
$packetOptions = @('--pane', $pane, '--interface', 'lo', '--filter', 'udp port 4096', '--seconds', '10', '--max-mib', '8', '--tmpfs')
$plan = (& $ctl --pid 12345 preview-packet-capture @packetOptions | ConvertFrom-Json).result.plan
$plan
$job = [guid]::NewGuid().ToString('N')
& $ctl --pid 12345 capture-packets @packetOptions --connection-generation $plan.connection_generation --review-id $plan.review_id --job-id $job --output-file '.\loopback.pcap' --wireshark 'C:\Program Files\Wireshark\Wireshark.exe'
```

Run `stop-packet-capture --pane ID --connection-generation N --job-id HEX` from a separate prompt to finish the matching capture early. Use the pane, connection generation and job ID from the capture command. Choose a fresh job ID for each run. The stop reply confirms the request, and the original command returns the saved capture and its stop reason. Omit `--job-id` when a script only needs to wait for the automatic packet or time limit.

Defaults are 15 seconds, a 192-byte snap length, a 16 MiB budget, and `/tmp` scratch storage. Use `--tmpfs` to verify a RAM-backed mount, which defaults to `/dev/shm`, or choose a path with `--scratch-directory`. The worker requires 1 MiB of free-space headroom and applies a shared Linux-account capture lease. The effective packet limit is the smaller of `--packet-limit` and the number of maximum-size packet records that fit in the budget. A time limit interrupts tcpdump so it can finish writing and report drops.

Set **Rolling capture files** in the Windows panel or pass `--rotate-files 2..16` to both preview and capture to keep a rolling buffer. The total byte budget is divided into equal per-file limits, with room for a full packet record in every file. On the host, a Python 3.8+ worker reads tcpdump’s classic pcap stream and reuses the oldest slot when the next record would exceed the current file’s limit. The capture can continue until the duration or explicit packet limit is reached. The review shows the slot count and per-file budget.

Windows verifies the hashes, headers, and packet records of the retained files, then saves them in capture order as one `.pcap`. **Stop and save** works with the rolling buffer. The result reports the total packets captured, packets saved and files overwritten. [tcpdump capture output](https://github.com/the-tcpdump-group/tcpdump/blob/master/tcpdump.1.in) · [libpcap savefile format](https://github.com/the-tcpdump-group/libpcap/blob/master/pcap-savefile.manfile.in)

SFTP transfers the completed file over the existing SSH connection. w11term checks its size, SHA-256, and packet records before publishing a new local file and reports the packet count, stop reason, and available drop statistics. The private scratch files expire after the transfer lease or are cleaned up after verified receipt. `--wireshark` is optional and launches Wireshark on Windows after saving. If it cannot launch, the reply includes the saved path and the launch error. [Wireshark command-line options](https://www.wireshark.org/docs/wsug_html_chunked/ChCustCommandLine.html)

## Check packet comparison limits

Use `check-packet-captures BEFORE AFTER` or `check-packet-excerpts FOLDER|ZIP` in CI. Set one or more inclusive limits with `--max-packet-increase N`, `--max-packet-decrease N`, `--max-original-byte-increase N`, or `--max-original-byte-decrease N`. Original byte totals use the packet lengths recorded before snap-length truncation. Add `--elapsed-ns START:END` to check the same elapsed interval on both sides.

```powershell
w11term-cli check-packet-captures baseline.pcap current.pcap --max-packet-increase 10 --max-original-byte-increase 65536
w11term-cli check-packet-excerpts pair.zip --elapsed-ns '0:5000000000' --max-packet-decrease 0 --output-file packet-check.json
w11term-cli check-packet-captures baseline.pcap current.pcap --tcp-pair '192.0.2.1:50000,192.0.2.2:443' --max-original-byte-increase 4096
w11term-cli check-packet-captures baseline.pcap current.pcap --tcp-service '192.0.2.2:443' --max-packet-increase 10
```

Use one of `--ip-pair A,B`, `--tcp-pair A:PORT,B:PORT`, or `--udp-pair A:PORT,B:PORT` to apply the limits to both directions of one conversation. Put IPv6 addresses in brackets when giving ports, for example `[2001:db8::1]:50000,[2001:db8::2]:443`. The check scans for that pair directly, even if the capture has more conversations than the summary tracks. A covered interval with no matching packets counts as zero. If relevant headers are unreadable or incomplete, the result is inconclusive and `conversation.before` and `conversation.after` list the unresolved packet counts. The scoped observations come from `conversation.totals_delta`. The top-level `totals_delta` describes the overall capture or elapsed interval.

Use `--tcp-service PORT|IP:PORT` or `--udp-service PORT|IP:PORT` to match either endpoint of a service while allowing the peer address and port to change between runs. A bare port matches across IP addresses. Use a socket such as `192.0.2.2:443` or `[2001:db8::2]:443` to restrict it to one address. Each matching packet counts once, even if both endpoints match. The JSON report records the selector, counts, unresolved packets, and deltas under `service`. Unreadable headers that could hide a match make the check inconclusive. Use one service or pair selector per check.

The JSON report includes both capture summaries, signed deltas when available, and the outcome of each limit. Exit code `0` means all limits passed, `2` means a limit was exceeded, and `1` means the check was inconclusive or an error occurred. Partial scans and elapsed intervals without full timestamp coverage yield an inconclusive report with unavailable observations. `--output-file` publishes the report to a new file and returns its path in a JSON receipt.

For original captures, pass `--before-report PATH` or `--after-report PATH` to verify a saved report's byte count and SHA-256 against the matching capture. The check includes the recorded filters, stop reasons, kernel drops, and overwritten file counts when available. Kernel drops, overwritten files, or different recorded filters make the check inconclusive. A manual stop or byte-budget stop also makes a whole-file check inconclusive. A fully covered elapsed interval can still be checked after those stops. The JSON retains measured deltas and names the issues under `capture_issues`. Digest-only reports verify the file and leave the recorded capture details unavailable.
