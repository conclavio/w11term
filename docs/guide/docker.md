# Inspect Docker and Compose

[All guides](../README.md) · [CLI reference](../../CONTROL.md) · [w11term](../../README.md)

- [Inspect Docker containers](#inspect-docker-containers)
- [Compose projects and logs](#compose-projects-and-logs)
- [Container details and activity](#container-details-and-activity)
- [Capture and compare usage](#capture-and-compare-usage)
- [Record usage over time](#record-usage-over-time)
- [Container controls](#container-controls)

## Inspect Docker containers

Open **SSH Health** from the tab menu and choose **Docker containers**. The list includes stopped containers and shows the image, state, status, and port mappings. Filter by any of these fields, the name, or the ID.

If the list fails to load, check that the SSH account can run `docker` in a noninteractive session and reach the Docker daemon. Choose **Refresh Docker containers** after fixing the reported problem. A count of **0 of 0 containers** means Docker returned an empty list. If a later refresh fails, **Previous result** marks the last successful list.

For example, enter `state:running` to see only running containers. When you switch to a pane sharing the same SSH connection, Health refreshes the list and restores your filter and page. A separate SSH login starts with an unfiltered list. Compose searches and lookups from selected terminal text leave the main list’s filter intact.

Choose **Disk usage** for the Docker daemon’s reported space used and reclaimable by images, containers, local volumes, and build cache, alongside total and active counts. The read runs on demand on a separate SSH tools channel. **Refresh Docker disk usage** takes a new reading and keeps the previous result visible if the refresh fails. **Back to containers** restores the list and filter. [Docker disk usage](https://docs.docker.com/reference/cli/docker/system/df/)

Select **Containers** in the disk usage summary to rank running and stopped containers by writable-layer size. The sizes cover data written to each container’s own filesystem layer. Filter by name, ID, image, or state and select a row to inspect that container by its full ID. **Back to container disk usage** keeps the filter and page. [Docker storage layers](https://docs.docker.com/engine/storage/drivers/)

Select **Images** in the summary to rank images by unique size and see how much data they share, their total sizes, and their container counts. Filter by image tag or ID. Selecting a row opens the inspector by full image ID, where **Containers using this image** shows its verified consumers. **Back to image disk usage** keeps the filter and page. [Docker image disk usage](https://docs.docker.com/reference/cli/docker/system/df/)

Choose **Images** from the Docker container list to look up images by repository, tag, registry digest, or full image ID. References to the same image share one row. **Untagged only** includes images available by digest and images with no references. Open a row to inspect its full ID and see the containers using that image. Back navigation preserves your filter and toggle. [Docker image listing and digests](https://docs.docker.com/reference/cli/docker/image/ls/#list-image-digests---digests)

Select **Local Volumes** to rank Docker volumes by reported size and see their drivers and reference counts. **Unreferenced only** shows volumes with zero reported references. Filter by name or driver, then select a volume to see its details and attached containers, including stopped ones. **Back to volume disk usage** keeps the filters and page. [Docker volume disk usage](https://docs.docker.com/reference/cli/docker/system/df/)

Choose **Volumes** from the Docker container list to browse the volumes the daemon reports independently of disk usage. Filter by daemon name, driver, scope, Compose project, or the volume name used in Compose configuration. Inspect a volume to see its mountpoint and current consumers, including stopped containers. Back navigation keeps the volume list’s filter and page. [Docker volume list](https://docs.docker.com/reference/cli/docker/volume/ls/) · [Docker Compose volume labels](https://docs.docker.com/reference/compose-file/volumes/#labels)

Select **Build Cache** to rank the connected Docker daemon’s build cache records by size. Each record shows its type, usage count, whether it is in use or shared, and its last-used time in Windows local time when available. Filter by cache ID or type, or select **Not in use only** to show idle records. [Docker build cache disk usage](https://docs.docker.com/reference/cli/docker/system/df/)

Choose **Compose** to group the reported containers by project. Each row shows the number of represented services, how many containers are running, and how many need attention. Filter projects by project or service name. Open a project to filter its containers and jump to their logs or details. Back navigation restores your filters and pages. **Refresh Compose projects** rereads the same Docker inventory. Containers without a Compose project label are available in the full container list. [Docker Compose project names](https://docs.docker.com/compose/how-tos/project-name/) · [Docker container list](https://docs.docker.com/reference/cli/docker/container/ls/#format-the-output---format)

## Compose projects and logs

Within a project, choose **Services** to find a service and see its running, stopped, and unhealthy replicas. **Service logs** combines logs from up to 16 matching replicas and offers the same recent, historical, and live views as project logs. The service roster, replica list, and full project list have independent filters. One-off containers launched with `docker compose run` remain in the full project list and are counted separately in the roster.

Choose **Dependencies** in the Compose service roster to see the relationships reported by current containers. Search by either service name or the startup condition. Each row shows how many replicas report the relationship and the current state of the dependency’s observed replicas. Different declarations stay visible as separate rows. Missing or unreadable labels and the inspection limit appear in the coverage summary. **Refresh Compose dependencies** reads a fresh snapshot and Back restores the service filter. [Docker Compose dependency labels](https://github.com/docker/compose/blob/v2.35.1/pkg/compose/create.go#L481-L497)

Open a relationship to see the observed dependency replicas and the source replicas that reported that exact declaration. Select a replica to inspect its full container ID. Back returns to the relationship and then to the filtered dependency list.

Choose **Configuration sources** inside a Compose project to see its reported working directories and configuration files in order, grouped by the containers that report the same source. The view checks current project containers, including stopped ones, and shows missing labels and differences between containers. Select a usable Linux path to browse its working directory or preview its file over SFTP. Closing **Files** returns to the same configuration view and keeps the project’s container filter. [Docker Compose source labels](https://github.com/docker/compose/blob/v2.35.1/pkg/api/labels.go)

Choose **Activity** beside the logs button on a Compose project or service to read retained container events or follow new ones. Docker’s exact Compose labels determine which events appear, including events from containers that have since been removed. Going back restores the container list and its filter.

Choose **Resources** inside a Compose project to browse its networks and volumes. It includes resources carrying the project’s exact Compose label and resources reported on its containers, including stopped ones. Each row shows why it appears and how many project containers report the attachment. The results show inspection coverage and unresolved attachments. Use the existing resource inspectors to see endpoints or volume consumers, then return to the same project. [Compose network labels](https://docs.docker.com/reference/compose-file/networks/#labels) · [Compose volume labels](https://docs.docker.com/reference/compose-file/volumes/#labels)

Choose **Project logs** to read the matching containers across all pages of the project list. The combined view labels each entry with its container, orders entries by timestamp, and supports search, time ranges, and snapshot export. Filter the project to at most 16 containers. Each snapshot keeps up to 100 recent lines and 128 KiB per container within the requested window, and marks omitted output in the viewer and saved snapshot. **Project log sources** shows the full IDs that refreshes use. Individual read failures are shown beside results from the other containers. If every read fails during a refresh, the previous snapshot stays visible. [Docker log timestamps and time filters](https://docs.docker.com/reference/cli/docker/container/logs/)

In combined project or service logs, expand **Project log sources** and select the log icon next to a container. SSH Health requests that full container ID on the same SSH connection. It keeps the displayed time range and highlights the closest entry to the selected time. For recent logs, highlight a timestamped line first to open a five-minute window around it, or leave the selection empty to read the container’s recent log.

Opening one source pauses live follow. With a live filter, the last visible line sets the time. **Back** restores the combined log, search and selection without fetching another snapshot. Choose **Follow log** to resume streaming.

Choose **Follow log** in recent project logs to read a fresh tail and stream updates from the same containers. The initial tail keeps the newest entries across containers by timestamp. The combined live view then adds new entries in batches and shows which containers are still following or have failed. **Pause follow** closes the streams and keeps the displayed lines for search or export. The project shares one 2,000-line, 256 KiB live buffer. [Docker log follow](https://docs.docker.com/reference/cli/docker/container/logs/#follow)

When you switch shells on the same SSH connection, project and service logs keep the selected container IDs, live streams, filters and per-container status. You can close the original shell once the log appears in the new pane. **Back** fetches the current containers using the filters you left in place. Starting a time-range query, leaving the log or switching to another SSH connection stops the streams.

Choose a container to view up to 200 recent timestamped log entries from stdout and stderr. If the reply exceeds the 256 KiB snapshot budget, the viewer keeps the newest lines that fit and reports omissions. Search and snapshot exports preserve the original line numbers. The viewer shows the full ID used for every refresh and supports the same local search as the service journal. Both views show selectable monospace text, snapshot line numbers, and timestamp and severity highlighting. Queries use the Docker CLI and daemon configured for the remote SSH account.

## Container details and activity

Choose **Review container snapshot with OpenRouter…** to draft a question about the current inspection. The draft includes recognized state, health, exit and restart information, timestamps and configured limits. Choose **Pause live usage** first to include a separate CPU, memory and task reading. A failed refresh leaves the old sample out. Container and image names, IDs, addresses, mounts and logs stay local. Opening the draft runs no commands and sends nothing. Review the text before sending or use **Back** to return to the inspection.

Choose **Return to snapshot review** to reopen your edits or conversation for the same reading. After a reply, refresh the inspection or pause a newer usage sample. Open **Review updated snapshot** and choose **Attach snapshot to follow-up** to compare the readings, or **Start a new snapshot review**. Check the editable attachment and review the request again before sending.

The follow-up option requires the same open inspection, SSH pane and connection, and full Docker container ID. A replacement container with the same name starts a new review. Finish or remove any existing attachment first.

For a local comparison, choose **Refresh container details** and expand **Changes since last inspection**. Read each row from the previous successful inspection to the current one. The list tracks state, health, exit code, OOM status, restarts, start and exit times, restart policy, CPU quota and memory limit. **Not set** indicates a reported lack of a configured limit. **Unavailable** means the value was missing. Refreshing the comparison leaves paused usage samples alone and sends no data to a model.

To compare several refreshes with one starting point, choose **Use inspection as baseline** beside the container name. Expand **Changes since pinned inspection** after each refresh. **Clear inspection baseline** switches back to the latest two successful readings without another request. The pin lasts only for this inspection and excludes live usage samples.

Use **Container logs between inspections** beside the pin to read the selected container’s logs from the pinned or previous reading through the current one. The viewer includes both Windows receipt times to whole seconds, so you can adjust the range if the host clock differs. **Back to container details** keeps the pin and any paused usage samples.

Use **Find nearest log entry…** to jump to **Before** or **After** without another SSH request. Each timestamped entry shows its distance from both Windows receipt times when selected. To correlate a restart with host activity, open **Other journals for this time window** and use the same jumps in the system or kernel journal.

Expand the changes and choose **Review comparison…** to review the earlier and current inspections together. The draft includes recognized state, health, exit and restart information and limits. Names, IDs, image references, logs, events and separately sampled live usage stay out of this comparison. Check and edit the preview before sending.

**Return to comparison review** reopens edits for the same pair. After a reply, refresh and expand the new changes. **Review updated comparison** can attach the new pair to a follow-up or start a new comparison. Each send requires a separate review. Single-snapshot conversations stay separate.

To follow up on an answered comparison, go back and open **Container logs between inspections**. Select a line and choose **Attach log line … to comparison review**. The original pair, full container ID and SSH connection must still match. Related system and kernel journals work for the same time window. Check the log text for sensitive data and trim or redact it before sending. Cited lines open in the local log beside the answer. **Back to inspection log** restores the selected entry.

In the log draft, choose **Redact text… → Use time offsets** to replace recognized leading timestamps with signed seconds from both readings. A negative value means the log time is earlier than the corresponding Windows receipt time. Host clock differences shift the offsets. Embedded dates, unrecognized timestamps and earlier turns stay unchanged.

Use the inspect icon beside a container or **Inspect container** in its log view to see runtime state, health, restarts, resource limits, network addresses, published ports, and mounts. Docker timestamps use the client’s Windows time zone. **Refresh container details** checks the same full container ID. Leaving the details view restores the container filter or the displayed logs and search position. [Docker inspect fields and templates](https://docs.docker.com/reference/cli/docker/inspect/)

Choose **Inspect volume** under **Mounts** to see its Docker driver, scope, host mountpoint, and creation time in the Windows client’s time zone. The view shows the mount destinations and access modes in the selected container, plus other attached containers, including stopped ones. Filter the list and open a consumer by its full container ID. **Back to volume details** restores the filter, and an unsuccessful refresh keeps the previous results visible. [Docker volume inspect](https://docs.docker.com/reference/cli/docker/volume/inspect/)

Choose **Inspect image** to see the image ID pinned to the container alongside the original requested reference, current local tags, registry digests, platform, size, creation time in the Windows client’s time zone, and filesystem layer IDs in base-first order. **Containers using this image** verifies the full image ID of each candidate, lists stopped containers as well as running ones, and reports coverage when the search reaches its 256-candidate limit. Filter the list and open a container by its full ID. [Docker image inspect](https://docs.docker.com/reference/cli/docker/image/inspect/)

Choose **Health checks** in a container inspection to see its current health status and consecutive failures. Select a recent check to read its completion time in the Windows client’s time zone, exit status, elapsed time, and recorded stdout and stderr. The selectable output preview uses the first 8 KiB of recorded output, up to 128 lines. **Refresh health checks** rereads the same full container ID and keeps a selected older check while Docker still retains it. Probe output is fetched when you open or refresh this view. [Docker health checks](https://docs.docker.com/reference/dockerfile/#healthcheck)

To investigate a failed probe, select its run and choose **Logs around selected health check**. Open the container logs, system journal, or kernel journal for the five minutes around completion. If Docker reports only a start time, the window centers on that instead. The viewer selects the nearest timestamped line. **Back to health checks** restores the selected run and its output. This reads existing logs and never runs a probe. The shortcut is hidden for missing or inconsistent times and after a failed refresh.

Choose **Events** in **Container details** to see Docker’s retained activity for the full container ID, newest first. Switch between the last 15 minutes, hour, or 24 hours, then use **Refresh container events** for a fresh snapshot. The timeline shows Windows-local timestamps, lifecycle actions, health transitions, and any reported exit code or signal. Docker retains up to 256 events across the daemon, so busy hosts may have less history than the selected window. [Docker events](https://docs.docker.com/reference/cli/docker/system/events/)

After two successful inspections, **Container event window** also offers **Between inspections**. Choose it to check for exits, restarts or out-of-memory kills during the same seconds as **Container logs between inspections**. If you pinned the earlier reading, **Events** opens on that interval automatically. Otherwise it starts with **Last hour**. Switching to a recent window and back keeps the original interval. **Back to container details** restores the pin and the live usage settings.

To investigate a restart, choose its numbered event above the timeline, then open **Logs around selected event**. Choose **Container logs** for that full container ID, **Kernel journal** for host memory pressure, or **System journal** for related service activity. Each option requests five minutes centered on the event and selects the closest timestamped line. The host journals can include unrelated activity. **Back to container events** keeps the list and selection. Events without a usable time stay in the timeline and cannot anchor a log request.

Choose **Activity** in the Docker container list to see recent events across the connected daemon. Filter by object type, action, name, ID, or scope. Open a container, network, or image by its event ID, or use a volume event to look up the current volume with that exact name. Back returns to the same event filter and page. The timestamps use your Windows time zone. **Refresh Docker activity** takes a new snapshot of the selected interval and keeps the previous result if the request fails. Docker returns at most its most recent 256 events, and local events come from the connected node. [Docker event retention and scope](https://docs.docker.com/reference/cli/docker/system/events/)

In **Docker activity** and **Compose activity**, combine words and field filters in the same search. For example, `service:web exit:nonzero` finds failed exits for the web service. Try `action:oom`, `exit:137`, `signal:9`, or `health:unhealthy` to investigate a specific event. Missing exit codes never count as zero or nonzero. Health filters match status transitions recorded in the feed.

- Use `type:`, `action:`, `scope:`, `health:`, and `signal:` for exact values ignoring case.
- Use `name:`, `project:`, and `service:` for exact names including case, or `id:` for an ID prefix.
- Plain words match parts of a value, including exit codes and signals. All terms must match the same event. Filtering searches the captured events locally and leaves a live stream running.

Choose **Follow Docker activity** to replay Docker’s retained events for the selected interval and watch new events arrive on the same SSH tools channel. **Pause Docker activity** closes the stream and keeps its captured events searchable. Back navigation, opening a resource, refreshing, or changing the time window also stops the stream. Following again starts a fresh replay. The live view keeps up to 2,000 events within a 256 KiB stream buffer. [Docker event time bounds](https://docs.docker.com/reference/cli/docker/system/events/#limit-events-by-time---since---until)

While following Docker or Compose activity, set a filter such as `service:web exit:nonzero` and choose **Pause on next matching Docker event** beside **Pause Docker activity**. Leave the filter blank to watch for any event in this view. The watch checks complete events received after you arm it, including any replay still arriving. It ignores rows already captured. On a match the feed pauses, puts that event first and sends one [Attention alert](alerts.md). You can open the logs around the event without losing the paused list. Editing the filter cancels the watch. **Cancel Docker activity watch** keeps the feed running. A new follow starts with the watch off.

In **Docker activity** and **Compose activity**, use the log icon on a timestamped event to open five minutes of system or kernel messages around it. For a container event with a usable full ID, **Container logs** goes straight to that container’s output. A destroy event still offers the host journals. Opening a log pauses the live feed. **Back** restores the captured page and filter. Choose **Follow Docker activity** to start a new replay.

Switching to a tab or split on the same SSH connection keeps the activity window, filter, page and captured events. An active stream keeps running, even if you then close the original shell. A paused view stays paused. This also works for Compose project and service activity. **Back** reloads the appropriate container list and restores its filter. Switching to a separate login closes the stream and clears the view.

Choose **Processes** in **Container details** to snapshot the processes in the selected container. Sort by lifetime CPU, resident memory, or PID and filter by process name, PID, or parent PID. The IDs come from the Docker daemon’s host. **Refresh container processes** reads the same full container ID again and retains the previous snapshot if the container changes mid-read. [Docker top](https://docs.docker.com/reference/cli/docker/container/top/) · [procps CPU and RSS definitions](https://gitlab.com/procps-ng/procps/-/blob/master/man/ps.1)

Choose **Files changed** in **Container details** to see the selected container’s writable-layer changes. Search paths or filter Added, Modified, and Deleted entries. The read uses the Docker CLI’s configured daemon over a separate SSH tools channel and verifies the full container ID. **Refresh filesystem changes** keeps the previous snapshot if Docker fails to respond or the output exceeds the inspection limit. [Docker filesystem changes](https://docs.docker.com/reference/cli/docker/container/diff/)

Use the save icon beside an added or modified path to save its current contents to Windows. The export accepts a single regular file up to 64 MiB, including from a stopped container, and marks the saved copy as a download on filesystems that support it. Choose a new destination in the Save dialog. [Docker file copy](https://docs.docker.com/reference/cli/docker/container/cp/)

Choose **Open container shell** in the details of a running container to open `/bin/sh` in a new tab. The shell uses the container’s configured user and a separate PTY on the existing SSH connection. Docker verifies that the full container ID is still running before launch. Use `exit` to end the container shell or switch back to the original SSH tab. Images need to supply `/bin/sh`. The Files drawer and SSH Health continue to address the SSH host. [Docker interactive exec](https://docs.docker.com/reference/cli/docker/container/exec/)

Choose **Inspect network** under **Networks** in **Container details** to see the attached network’s driver, scope, subnets, gateways, and endpoints reported by Docker. Filter by endpoint name, address, or ID. Open another container from its endpoint and use **Back to network details** to return to the same results. **Refresh Docker network** reads the same network ID over a background SSH channel and keeps the previous snapshot if the request fails. [Docker network inspect](https://docs.docker.com/reference/cli/docker/network/inspect/)

Choose **Networks** in the Docker container list to browse all networks the daemon reports, including unused networks. Filter by name, ID, driver, scope, or Compose project and open any row to inspect its exact network ID. **Refresh Docker networks** keeps the last list and filter if a read fails. Back navigation restores both network and container filters. [Docker network list](https://docs.docker.com/reference/cli/docker/network/ls/)

Choose **Start live usage** in the inspector to read the selected container’s CPU, memory, network and block I/O, and process and thread counts. Each reading shows when it arrived in Windows local time. The next request starts five seconds after the current one finishes. A failed refresh keeps the last reading with its timestamp and shows the error. **Pause live usage** keeps the displayed reading and its charts, and leaving the inspector ends sampling. [Docker live container statistics](https://docs.docker.com/reference/cli/docker/container/stats/)

If you opened **Container details** from the Docker or Compose container list, switching shells on the same SSH connection keeps the selected container, charts, and live or paused state. An in-progress usage read is canceled and live sampling resumes after the usual interval. **Back** reloads the list with your filters. A separate login to the same host gets its own view.

The charts show recent CPU and memory-limit usage from oldest to newest. CPU readings can exceed 100% on multicore hosts. A dot marks a missing reading, and the chart tooltip lists the readings in order. **Logs around peak** opens a five-minute window for the same container and highlights the closest timestamped line to the selected CPU or memory peak. **Back to container details** restores the charts and their sampling state.

## Capture and compare usage

Choose **Usage** in the Docker, Compose project, or Compose service container list to compare the containers matching its current filter across all pages. Sort by CPU, memory used, or share of the container’s memory limit. The view uses Docker’s reported values and shows how many containers returned readings. Containers without a reading stay in the list. Filter to 32 containers or fewer before collecting a snapshot. **Refresh Docker usage** samples the same full IDs again and keeps the previous snapshot if the request fails. Use the inspect icon to drill into an individual container. [Docker stats columns](https://docs.docker.com/reference/cli/docker/container/stats/)

Choose **Start live** in **Docker container usage** to refresh the same scope and sort order. The next request starts five seconds after the current one finishes. **Pause live** cancels a pending read and keeps the last snapshot. Live refresh waits while you inspect a container and resumes when you return. Leaving the comparison ends it.

Switching between shells on the same SSH connection keeps the comparison, its sort order, and the live or paused setting. If you switch while inspecting a container, **Back to Docker usage** returns to those same results. **Back to containers** reloads the filtered inventory. A separate login starts with its own container list.

Use the save icon in **Docker container usage** to write the displayed result to a versioned JSON file. It includes the verified SSH endpoint, Windows-local sample time and offset, the filter and Compose scope, and containers in the displayed order. Measurements use basis points for percentages and estimated bytes for Docker’s rounded memory values. Missing readings are `null`. A failed refresh marks the retained snapshot as stale. Live updates continue while the Save dialog is open.

Open a Docker usage JSON file with **Open saved diagnostic…** in **Diagnostics**. The viewer works offline and shows the original SSH endpoint and capture scope. It opens in the saved order and can filter by container name or full ID, or re-sort by the available metrics. Diagnostics keeps the report in its recent files.

Use **Compare saved diagnostics…** to compare two Docker usage snapshots from the same recorded SSH endpoint. Containers match by full ID, including when their names changed. Sort by the size of the CPU, memory, or memory-limit change. The comparison shows each capture’s scope and separates containers present in only one snapshot. Changes require a reading for the metric in both snapshots.

Select **Changes only** to keep renames, containers present in only one snapshot, and changes in CPU, memory, or reading availability. Under **Export Docker usage comparison**, choose **Export comparison as Markdown…** to save the displayed rows, with their full IDs, readings, and signed changes. The export includes both snapshot names, capture scopes, and Windows-local sample times with their offsets.

Choose **Save reopenable Docker usage comparison…** from the same menu to save both complete snapshots in one JSON file. Open it through **Open saved diagnostic…** or recent diagnostics after the source files move. It restores the Before and After order, sort, filter, and **Changes only** selection.

Run `w11term-cli compare-docker-usage BEFORE AFTER` or pass a single comparison archive to produce the same Markdown without opening a terminal window. Use `--filter`, `--sort`, or `--changes-only` to select the rows, and `--archive` to produce a portable comparison file. [Docker usage comparison options](../control/docker.md#compare-saved-docker-usage)

Use `w11term-cli check-docker-usage` to enforce per-container CPU, memory, and memory-limit budgets from the same saved inputs. The JSON verdict includes reading coverage and the largest measured increase for each budget. [Docker usage budget options](../control/docker.md#check-docker-usage-budgets)

Use `w11term-cli ssh-docker-usage-snapshot --pane ID --output-file capture.json` to collect a fresh snapshot from an existing SSH connection, including background panes. [Live Docker capture options](../control/docker.md#capture-a-docker-usage-snapshot)

Use `w11term-cli ssh-docker-usage-record --pane ID --seconds 30 --output-file incident.json` to collect a timed series. The offline summary reports coverage and per-container peaks, and you can extract a successful sample for comparison. [Timed Docker recording options](../control/docker.md#record-docker-usage-over-time)

Use `w11term-cli check-docker-usage-recording` to enforce peak CPU, memory, and memory-limit budgets across the whole recording. The verdict includes the sample offset and actual timestamp of each peak. [Recording budget options](../control/docker.md#check-peak-docker-usage-in-a-recording)

## Record usage over time

In **Health → Docker containers → Usage**, open **Record Docker usage** and choose a duration. The recording samples at the start and every five seconds, keeping the current Compose scope, inventory filter, and sort. Health shows progress and lets you cancel while the SSH shell stays usable. When it finishes, inspect the samples immediately or save the recording as JSON for later review in Diagnostics.

Reopen the recording in **Diagnostics → Open saved diagnostic…** to navigate scheduled samples and gaps. Filter by container name or ID, use **Show peaks** to jump to a container’s peak by metric, or save the selected sample for a separate comparison.

Use the trend icon beside a container in a sample or the peaks list to chart its CPU, memory, or memory-limit readings. The chart follows the full container ID through renames and gives each scheduled slot a column. Gaps and unavailable readings have their own markers. Captured slots show when the reading was taken in the viewing PC’s time zone. Choose a slot and use **Open selected sample** to inspect its saved reading.

Use the log icon beside a captured container to view its logs for the five minutes centered on that sample’s actual timestamp. The nearest timestamped entry shows its offset from the sample, including differences under one second. w11term uses the full recorded container ID and a live SSH pane with the same host, user, and port. It uses the active pane when it matches or the only matching background pane. **Back to Docker recording** restores the selected sample and review controls.

Use **Events around sample** for retained Docker lifecycle activity in the same window. The view can include events from a container that Docker has since removed. For a fresh capture, **Refresh container events** can pick up activity that arrives later in the window. [Docker event retention and timestamps](https://docs.docker.com/reference/cli/docker/system/events/)

Expand **Docker peak budgets** to set optional CPU, memory, and memory-limit ceilings for the recording. The check follows the container filter across recorded names and IDs. Open a metric’s peak sample to inspect the reading, or save the same JSON verdict the CLI produces.

Use `w11term-cli compare-docker-usage-recordings BEFORE AFTER` to compare per-container peaks and capture coverage across two runs. For a deployment that recreates containers, `--match-replacements-by-name` pairs clearly identified replacements and records both IDs. [Compare Docker recordings](../control/docker.md#compare-peaks-across-docker-recordings)

Use `w11term-cli check-docker-usage-recordings` to gate peak increases between two captures or from a comparison archive. The verdict includes each container’s measured change and coverage. [Recording regression checks](../control/docker.md#check-peak-regressions-between-docker-recordings)

Use `w11term-cli ssh-check-docker-usage-repeat` to repeat a saved baseline’s scope and schedule on a matching SSH pane and check the new recording. One archive keeps both recordings, the limits, and the verdict. [Repeat a Docker baseline](../control/docker.md#repeat-a-docker-baseline-and-check-its-budget)

From a Docker recording comparison, save the full **Before** or **After** recording from the export menu. The offline CLI can also extract either side of an archive, including a candidate you want to use as the next baseline. [Extract a full Docker recording](../control/docker.md#extract-a-full-docker-recording)

Expand **Docker peak increase budgets** in a Docker recording comparison to evaluate those limits with the current filter and matching mode. Use **Open Before** or **Open After** below a verdict’s example to inspect the exact sample behind an observed peak. **Back to recording comparison** restores the budget and filters. You can also save the same JSON the CLI produces.

When the example has observed peaks on both sides, **Compare peak logs** and **Compare peak events** use a matching SSH pane to read five minutes around each peak’s actual capture time. Each side uses its own recorded container ID and time, including when the peaks occurred at different offsets. **Back to regression verdict** restores the budget review.

The evidence view and its exports retain the selected container’s original budget verdict, limit, observed increase, and any reason the verdict was inconclusive. If you swap Before and After, the cards label their original verdict roles.

Use `w11term-cli compare-ssh-docker-peak-evidence` to capture the logs or events for two exact container peaks through a background SSH pane and save them with the budget verdict for offline review. [Capture Docker peak evidence from a script](../control/docker.md#capture-docker-peak-evidence-from-a-script)

In Diagnostics, use **Compare saved diagnostics…** to choose two Docker recordings. Filter the containers, switch between CPU and memory metrics, and open a Before or After peak at its recorded sample. Use **Match replacements by name** for unambiguous replacements. The export menu saves either the JSON report or a reopenable archive with both complete recordings and the current comparison settings.

Use **Compare trends** on a matched container to see Before and After on the same scale. The charts align by scheduled time since each recording began. A shorter run shows where its schedule ends, and a failed capture shows as a gap. Select an offset to see each actual capture time, the change when both sides have a reading, and links to the exact saved samples.

When both sides captured that container at the selected offset, use **Compare logs** or **Compare events** on a matching SSH connection. Each comparison reads five minutes around each side’s actual capture time and uses each side’s full container ID. The event comparison shows differences in lifecycle actions, exit codes, and signals and can include retained events for removed containers. **Back to trend comparison** restores the same offset and metric.

Docker log and event comparison cards show the recording filename, metric, observed value, and sample offset and time. Reports and reopenable log comparisons retain these details so they can be read without the source recordings.

Choose **Set baseline** on a captured sample, select another captured sample, and choose **Compare with baseline**. Diagnostics uses the baseline as Before and the selected sample as After, in either time order. The comparison supports Markdown and archive export. **Back to recording** restores your place in the recording.

## Container controls

From the selected container, choose **Start**, **Stop**, or **Restart**. Review the SSH endpoint, container name, and full ID before confirming. w11term checks the ID again before submitting the action using the SSH account’s Docker permissions. The container state refreshes after the request returns. If the connection ends without an exit status, check the state before retrying. [Docker start](https://docs.docker.com/reference/cli/docker/container/start/) · [Docker stop](https://docs.docker.com/reference/cli/docker/container/stop/) · [Docker restart](https://docs.docker.com/reference/cli/docker/container/restart/)

In **Container details**, choose **Change restart policy** to select **Never**, **On failure**, **Always**, or **Unless stopped**. Leave the On failure retry limit blank or enter zero for unlimited retries. The review shows the old and new policies, SSH endpoint, and full container ID. w11term checks the previous policy and auto-removal setting before applying the change, then rereads the container. Docker applies the new policy immediately. [Docker restart policies](https://docs.docker.com/engine/containers/start-containers-automatically/) · [Docker update](https://docs.docker.com/reference/cli/docker/container/update/)
