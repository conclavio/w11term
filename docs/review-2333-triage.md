# Triage of the #2333 review

The external review covered the stack through [#2333](https://github.com/conclavio/w11term/pull/2333) and commits from `01c027ea` to `9b6a85e8`. These changes start at `249a3cc7` ([#2341](https://github.com/conclavio/w11term/pull/2341)), which includes subsequent OpenSSH setup fixes. The IDs and priority groups below follow the report.

Each high-priority entry has a concrete fix. The most consequential boundaries are SSH command construction, Windows file publication and elevated storage. The focus and sizing defects affect specific navigation paths. Two of the report’s failure claims deserve narrower wording. Focus could be recovered, and the detach race depended on timing. No test demonstrated a successful null output from Windows DPAPI.

## High priority

| ID | Assessment | Change | PR |
| --- | --- | --- | --- |
| H1 | Confirmed on Fish. Backslashes can change the meaning of a quoted SSH argument before the helper starts. | Use one encoder for POSIX and Fish login shells. Check exact bytes for arguments and a complete helper script. | [#2342](https://github.com/conclavio/w11term/pull/2342) |
| H2 | Confirmed. Adjacent delimiters, service labels and partial IPv6 matches could leave address text visible. | Scan bounded address candidates and use the same matches for preview, counts, replacement and copy. Ambiguous IPv6 suffixes may be masked with the address. Review the text before sending. | [#2343](https://github.com/conclavio/w11term/pull/2343) |
| H3 | Confirmed stale search ownership after Back. Another focus transition could recover input. | Drop hidden comparison fields from keyboard routing. Refresh terminal focus when a dialog closes, including after SSH reattachment. | [#2346](https://github.com/conclavio/w11term/pull/2346), [#2358](https://github.com/conclavio/w11term/pull/2358) |
| H4 | Confirmed when a drawer changes tabs during grid restoration or an initial sizing request remains pending. | Derive drawer visibility from the active view. Retire stale sizing requests while keeping explicit resizes. | [#2346](https://github.com/conclavio/w11term/pull/2346) |
| H5 | Confirmed shutdown race. Early wrapper exit could shorten the grace period and race scratch cleanup. | Keep the foreground wrapper alive through detach, drain output, and finish the private process group before cleanup. Preserve ordinary exit codes 124 and 137. | [#2348](https://github.com/conclavio/w11term/pull/2348), [#2359](https://github.com/conclavio/w11term/pull/2359) |
| H6 | Confirmed. The staged directory relied on a path again after checking its parent. | Hold the parent with traverse access and use relative handles for staging, publication and cleanup. Check object identity before removal. | [#2347](https://github.com/conclavio/w11term/pull/2347) |
| H7 | Confirmed for a pre-existing elevated store with unsafe permissions. Correct ownership and integrity alone were insufficient. | Verify the protected DACL and inheritance rules through the pinned handle before reuse. Refuse unexpected access. | [#2344](https://github.com/conclavio/w11term/pull/2344) |
| H8 | Confirmed the interval before applying file permissions and the missing cleanup guard. Null output is a defensive case. | Set the access rules at file creation. Validate output and token lengths, and use a guard to wipe and release DPAPI buffers on all exits. | [#2344](https://github.com/conclavio/w11term/pull/2344), [#2351](https://github.com/conclavio/w11term/pull/2351) |
| H9 | Confirmed under concurrent slow operations. Stop and pane commands could run out of admission slots. | Put long transfers, previews, captures and triage in the wait pool. Signal cancellation when the SFTP client disconnects. Completed writes cannot be rolled back. | [#2345](https://github.com/conclavio/w11term/pull/2345) |

## Medium priority

| ID | Assessment and resolution | PR |
| --- | --- | --- |
| M1 | Confirmed. Toolbar and mouse Back now respect the same modal and SSH prompt rules. | [#2346](https://github.com/conclavio/w11term/pull/2346), [#2358](https://github.com/conclavio/w11term/pull/2358) |
| M2 | Confirmed shared vault references, including jump hosts. New copies get independent references. Older shared entries in one catalog block Forget until separated. Existing passwords stay in place. | [#2349](https://github.com/conclavio/w11term/pull/2349) |
| M3 | Confirmed a probe parsing failure under tcsh. Use a single-line outer command and report an unsupported login shell correctly. This does not add csh shell integration. | [#2342](https://github.com/conclavio/w11term/pull/2342) |
| M4 | Confirmed. Normalize line endings consistently before applying the 16 KiB diagnostic draft limit. | [#2343](https://github.com/conclavio/w11term/pull/2343) |
| M5 | Confirmed. Escape invisible formatting and line-control characters for display and copy. | [#2343](https://github.com/conclavio/w11term/pull/2343) |
| M6 | Confirmed retries on the UI thread and a failed save retaining its temporary file. Shorten GUI retries, release failed files immediately and sync window state before replacement. Disk latency still applies. | [#2350](https://github.com/conclavio/w11term/pull/2350) |
| M7 | Conditional COM apartment conflict on a reused worker. Write shortcuts in a dedicated single-threaded apartment and test a multithreaded caller. | [#2352](https://github.com/conclavio/w11term/pull/2352) |
| M8 | Confirmed blocking trust-store and vault calls. Bound file reads and blocking workers, recheck trust under lock, and serialize vault changes inside the process. A Windows operation already in progress keeps its slot until it returns. | [#2353](https://github.com/conclavio/w11term/pull/2353) |
| M9 | Confirmed a shared temporary directory could block another account’s capture. Use a private lock in the account home resolved by the system. Check suitability during review without creating the lock. | [#2348](https://github.com/conclavio/w11term/pull/2348), [#2359](https://github.com/conclavio/w11term/pull/2359) |
| M10 | Confirmed incomplete child cleanup on disconnect. Close inherited descriptors and wait for shutdown before removing scratch. Exercise a stalled recording and a delayed stack flush. | [#2348](https://github.com/conclavio/w11term/pull/2348), [#2359](https://github.com/conclavio/w11term/pull/2359) |
| M11 | Confirmed excess audio workers, queued sounds after close and an unchecked local profile lookup. Use a bounded shared worker and completion-based timing. An active sound may finish. Use the exact catalog committed under the write lock. | [#2356](https://github.com/conclavio/w11term/pull/2356), [#2357](https://github.com/conclavio/w11term/pull/2357) |

## Low priority

| ID | Assessment and resolution | PR |
| --- | --- | --- |
| L1 | Confirmed. A shell hint belongs to its original setup tab and connection even when that tab is in the background. | [#2354](https://github.com/conclavio/w11term/pull/2354) |
| L2 | Confirmed simultaneous first use. Reuse a concurrently created starter only if its full contents match. | [#2354](https://github.com/conclavio/w11term/pull/2354) |
| L3 | Confirmed. Release an unused inline form when opening a saved report. Explain how to proceed if the form contains edits, an approval review or an active operation. | [#2355](https://github.com/conclavio/w11term/pull/2355) |
| L4 | Confirmed inconsistent drawer, history and comparison state. Use active view checks and retire stale source actions. | [#2346](https://github.com/conclavio/w11term/pull/2346) |
| L5 | Confirmed unbounded reply model labels. Validate incoming and stored labels and cap the displayed preview. Preserve saved answers when old metadata is invalid. | [#2343](https://github.com/conclavio/w11term/pull/2343) |
| L6 | Confirmed key edit lifetime and save coordination gaps. Wipe the draft on hide and serialize protected key updates with bounded replacement retries. | [#2351](https://github.com/conclavio/w11term/pull/2351) |
| L7 | Confirmed missing dialog guards in the title editor. **Keep screenshot replacement.** The [control protocol](../CONTROL.md) promises atomic replacement after successful PNG encoding. Changing that contract would break callers that refresh the same file. | [#2346](https://github.com/conclavio/w11term/pull/2346) |
| L8 | Existing directory callers use synchronous handles. Reject overlapped handles defensively. The resume publication path did need a change and now uses the pinned parent. | [#2347](https://github.com/conclavio/w11term/pull/2347) |

## Verification

- Windows coverage includes native directory and permission fixtures, DPAPI round trips, control client disconnects, SSH host trust and jump hosts, focus routing, fixed window sizing and a tab switch during a delayed shell response.
- Linux coverage includes sh, Bash, Zsh and Fish byte comparisons, a tcsh probe, real strace attachment and detachment, and controlled CPU recorder fixtures. The stalled recorder reproduced a shutdown problem with uutils timeout 0.10.0 even after it reported sending its final signal.
- The live OpenSSH smoke uses a dedicated test account. Hosted jobs cover additional environments, including loopback packet capture. A separate administrator run is required for the elevated Windows integrity test.
