[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/triage-reading.ps1')
$env:W11TERM_TEST_COPY_FILE = Join-Path $State 'host-table.txt'
Add-Type -Path (Join-Path $PSScriptRoot 'support/save-dialog.cs')
$env:W11TERM_TRIAGE_BATCH_PICKER_SMOKE_DIR = Join-Path $State 'after batch inputs'
$null = [IO.Directory]::CreateDirectory($env:W11TERM_TRIAGE_BATCH_PICKER_SMOKE_DIR)
$env:W11TERM_TRIAGE_FLEET_BUDGET_PICKER_SMOKE_DIR = Join-Path $State 'fleet budget settings'
$null = [IO.Directory]::CreateDirectory($env:W11TERM_TRIAGE_FLEET_BUDGET_PICKER_SMOKE_DIR)
$budgetSettings = Join-Path $env:W11TERM_TRIAGE_FLEET_BUDGET_PICKER_SMOKE_DIR 'cpu settings.json'
[IO.File]::WriteAllText($budgetSettings, (@{
    schema_version = 1; options = @{ limits = @(@{ metric = 'cpu_busy'; maximum = '10.00' }) }
} | ConvertTo-Json -Depth 6))

$commandTrace = [IO.File]::ReadAllText((Join-Path $State 'triage-command-path'))
$configured = ([IO.File]::ReadAllText($profiles) | ConvertFrom-Json).profiles
$output = Join-Path $State 'fleet triage output'
$summaryPath = Join-Path $output 'summary.json'
$reportPath = Join-Path $output 'host-01.json'
$staleOutput = Join-Path $State 'stale fleet output'
$existing = Join-Path $State 'existing fleet output'
$null = [IO.Directory]::CreateDirectory($existing)
$witness = Join-Path $existing 'keep.txt'
[IO.File]::WriteAllText($witness, 'existing evidence')

function Test-SavedBatchRows([string[]]$Endpoints, [string]$FailureText) {
    $labels = @(Get-NativeTextLabels)
    $positions = @($Endpoints | ForEach-Object { [Array]::IndexOf($labels, $_) })
    $positions[0] -ge 0 -and $positions[0] -lt $positions[1] -and $positions[1] -lt $positions[2] -and
        ($labels -ccontains $FailureText) -and ($labels -ccontains ('Partial ' + [char]0xb7 + ' 2 of 3 reports collected')) -and
        @($labels | Where-Object { $_ -ceq 'Collected' }).Count -eq 2 -and ($labels -ccontains 'Failed')
}

function Get-BatchCpuActions {
    $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
    $kind = [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::ControlTypeProperty, $button)
    foreach ($item in $root.FindAll([System.Windows.Automation.TreeScope]::Descendants, $kind)) {
        $name = $item.Current.Name
        if ($name -clike 'Peak CPU busy for *') { $name }
    }
}

function Test-ComparedBatchRows([hashtable[]]$Expected) {
    $labels = @(Get-NativeTextLabels)
    $positions = @($Expected | ForEach-Object { [Array]::IndexOf($labels, $_.Endpoint) })
    if ($positions -contains -1) { return $false }
    $separator = ' ' + [char]0xb7 + ' '
    for ($i = 0; $i -lt $Expected.Count; $i++) {
        $target = $Expected[$i]
        $position = $positions[$i]
        $next = if ($i + 1 -lt $Expected.Count) { $positions[$i + 1] } else { $labels.Count }
        if ($next -le $position) { return $false }
        $before = [Array]::IndexOf($labels, "Before${separator}$($target.Before)", $position + 1)
        $after = [Array]::IndexOf($labels, "After${separator}$($target.After)", $position + 1)
        if ($before -lt 0 -or $after -le $before -or $after -ge $next) { return $false }
        if ($target.Budget) {
            $budget = [Array]::IndexOf($labels, "Budget${separator}$($target.Budget)", $position + 1)
            if ($budget -lt 0 -or $budget -ge $next) { return $false }
        }
        if (@($labels | Where-Object { $_ -ceq $target.Endpoint }).Count -ne 1) { return $false }
        $action = Find-Element "Compare reports for $($target.Endpoint)" $button
        if ($target.Before -ceq 'Collected' -and $target.After -ceq 'Collected') {
            if (!$action -or !$action.Current.IsEnabled) { return $false }
        } elseif ($action) {
            return $false
        }
    }
    return $true
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),
    '--profile','"Palette PowerShell"') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
$oldNativePreference = $PSNativeCommandUseErrorActionPreference
$savedLimits = $null
try {
    $PSNativeCommandUseErrorActionPreference = $false
    $window = Wait-InputWindow
    $null = Wait-Until 'the fleet fixture has a control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $local = ((Sessions | Where-Object label -eq 'Palette PowerShell').id)
    if (!$local) { throw 'The initial PowerShell pane did not open' }
    $healthy = (Control @('open','--profile','healthy-ssh','--activate')).pane
    $healthyLink = Control @('wait-ssh-connected','--pane',"$healthy",'--timeout','15')
    $refused = (Control @('open','--profile','refused-ssh','--activate')).pane
    $refusedLink = Control @('wait-ssh-connected','--pane',"$refused",'--timeout','15')
    $requested = @(
        @{ Pane = $healthy; Generation = $healthyLink.connection_generation; Profile = $configured.'healthy-ssh'; Status = 'collected' },
        @{ Pane = $refused; Generation = $refusedLink.connection_generation; Profile = $configured.'refused-ssh'; Status = 'failed' }
    )
    $targets = @('--target', "$($healthy):$($requested[0].Generation)", '--target', "$($refused):$($requested[1].Generation)")
    $null = Control @('focus-pane','--pane',"$local")
    Wait-Focus $local

    $stale = & $Cli --pid $app.Id linux-triage-many --target "$($healthy):$($requested[0].Generation)" `
        --target "$($refused):$($requested[1].Generation + 1)" --output-directory $staleOutput | ConvertFrom-Json
    if ($LASTEXITCODE -ne 1 -or $stale.ok -or [IO.Directory]::Exists($staleOutput) -or [IO.File]::Exists($commandTrace)) {
        throw 'A stale second generation started triage or published an output directory'
    }
    $collision = & $Cli --pid $app.Id linux-triage-many @targets --output-directory $existing | ConvertFrom-Json
    if ($LASTEXITCODE -ne 1 -or $collision.ok -or [IO.File]::Exists($commandTrace) -or
        [IO.File]::ReadAllText($witness) -cne 'existing evidence' -or @([IO.Directory]::GetFileSystemEntries($existing)).Count -ne 1) {
        throw 'An existing destination started triage or altered existing evidence'
    }

    $reply = & $Cli --pid $app.Id linux-triage-many @targets --output-directory $output | ConvertFrom-Json
    $result = $reply.result
    if ($LASTEXITCODE -ne 2 -or !$reply.ok -or $result.outcome -cne 'partial' -or
        $result.path -cne $output -or $result.summary_path -cne $summaryPath -or ![IO.File]::Exists($commandTrace)) {
        throw "The partial fleet receipt lost its outcome or evidence paths: $($reply | ConvertTo-Json -Depth 8 -Compress)"
    }
    $entries = @(Get-ChildItem -LiteralPath $output -Force | ForEach-Object Name | Sort-Object)
    if (($entries -join ',') -cne 'host-01.json,summary.json') {
        throw "The fleet published unexpected artifacts: $($entries -join ', ')"
    }
    $summary = [IO.File]::ReadAllText($summaryPath) | ConvertFrom-Json
    if ($summary.kind -cne 'w11term-linux-triage-batch' -or $summary.schema_version -ne 1 -or $summary.outcome -cne 'partial') {
        throw 'The saved summary did not retain the partial fleet result'
    }
    foreach ($capture in @($result, $summary)) {
        if ($capture.targets.Count -ne 2) { throw 'The fleet did not retain both requested rows' }
        for ($i = 0; $i -lt 2; $i++) {
            $row = $capture.targets[$i]
            $expected = $requested[$i]
            $endpoint = "$($expected.Profile.user)@$($expected.Profile.host):$($expected.Profile.port)"
            if ($row.pane -ne $expected.Pane -or $row.connection_generation -ne $expected.Generation -or
                $row.endpoint -cne $endpoint -or $row.status -cne $expected.Status) {
                throw "The fleet changed the requested order or verified connection for row $i"
            }
        }
        if ($capture.targets[0].report -cne 'host-01.json' -or $capture.targets[0].error -or
            $capture.targets[1].report -or [string]::IsNullOrWhiteSpace($capture.targets[1].error)) {
            throw 'The collected report and refused exec were not represented separately'
        }
    }
    $report = [IO.File]::ReadAllText($reportPath) | ConvertFrom-Json
    $peer = $requested[0].Profile
    $kernel = $report.collection.samples | Where-Object id -ceq 'dmesg'
    if ($report.version -ne 1 -or $report.target.connection_generation -ne $requested[0].Generation -or
        $report.target.host -cne $peer.host -or $report.target.user -cne $peer.user -or $report.target.port -ne $peer.port -or
        $report.target.host_key_fingerprint -cne $peer.host_key -or $report.collection.samples.Count -ne 10 -or
        $kernel.status -cne 'permission-denied') {
        throw 'The collected artifact was not the standard report for the verified healthy endpoint'
    }
    Wait-Focus $local
    foreach ($pane in @($healthy, $refused)) {
        $marker = "fleet-shell-$($pane)-kept"
        $null = Control @('send-text','--pane',"$pane",'--no-paste',$marker)
        Wait-Text $pane $marker
        $null = Control @('close-pane','--pane',"$pane")
    }
    Wait-Focus $local
    $windowId = ((Control @('list-windows')).windows | Select-Object -First 1).window_id
    $null = Control @('open-diagnostic','--window',"$windowId",'--kind','triage-report','--file',$reportPath)
    $null = Wait-Until 'the fleet report opens after both SSH panes are closed' {
        Find-Element 'Opened Linux triage report'
    }

    $relocatedBatch = Join-Path $State 'relocated saved fleet batch'
    $null = [IO.Directory]::CreateDirectory($relocatedBatch)
    $firstReport = Join-Path $relocatedBatch 'host-01.json'
    [IO.File]::Copy($reportPath, $firstReport)
    $thirdReport = [IO.File]::ReadAllText($reportPath) | ConvertFrom-Json
    $thirdReport.target.host = 'offline-third.example'
    $thirdReport.target.user = 'ops'
    $thirdReport.target.port = 2222
    $thirdReport.target.connection_generation = $requested[0].Generation + 100
    $thirdEndpoint = 'ops@offline-third.example:2222'
    $thirdPath = Join-Path $relocatedBatch 'host-03.json'
    $originalThird = $thirdReport | ConvertTo-Json -Depth 12
    $beforeEvidence = '3 0 0 8 40 12 46 1 1'
    $peerEvidence = '3 0 0 8 63 10 25 1 1'
    if (!$originalThird.Contains($beforeEvidence)) { throw 'The peer fixture needs its original vmstat row' }
    $memory = $thirdReport.collection.samples | Where-Object id -ceq 'free'
    $memory.status = 'output-limit'
    $memory.stdout.text = " total used free shared buff/cache available`nMem: 2048 1400 40 0 608 320`nSwap: 0"
    $memory.stdout.at_byte_limit = $true
    $previewThird = $thirdReport | ConvertTo-Json -Depth 12
    [IO.File]::WriteAllText($thirdPath, $previewThird.Replace($beforeEvidence, $peerEvidence))
    $summary.targets = @($summary.targets) + @(@{
        pane = $refused + 100; connection_generation = $thirdReport.target.connection_generation
        endpoint = $thirdEndpoint; status = 'collected'; report = 'host-03.json'
    })
    $savedSummary = Join-Path $relocatedBatch 'summary.json'
    [IO.File]::WriteAllText($savedSummary, ($summary | ConvertTo-Json -Depth 8))
    $endpoints = @($summary.targets | ForEach-Object endpoint)
    $failureText = $summary.targets[1].error
    $batchReply = Control @('open-diagnostic','--window',"$windowId",'--kind','triage-batch','--file',$savedSummary)
    if ($batchReply.kind -cne 'triage-batch' -or $batchReply.comparison) {
        throw 'Control did not identify the saved triage batch'
    }
    $null = Wait-Until 'the relocated batch shows both reports and the failed endpoint in capture order' {
        (Find-Element 'Opened Linux triage batch') -and (Test-SavedBatchRows $endpoints $failureText) -and
            (Find-Element "Open report for $($endpoints[0])" $button) -and
            !(Find-Element "Open report for $($endpoints[1])" $button) -and
            (Find-Element "Open report for $thirdEndpoint" $button)
    }
    $thirdReportEndpoint = "$thirdEndpoint`nHost key $($thirdReport.target.host_key_fingerprint)"
    $thirdReportOpened = {
        (Find-Element 'Opened Linux triage report') -and (Find-Element $thirdReportEndpoint) -and
            (Find-Element 'Back to batch' $button)
    }
    Invoke-Button (Find-Element "Open report for $thirdEndpoint" $button)
    $null = Wait-Until 'the third batch row opens its own Linux triage report' $thirdReportOpened
    Invoke-Button (Find-Element 'Back to batch' $button)
    $null = Wait-Until 'Back restores the same saved batch and target order' {
        (Find-Element 'Opened Linux triage batch') -and (Test-SavedBatchRows $endpoints $failureText)
    }

    # Both SSH panes are closed. Compare the two saved readings and make
    # sure the failed endpoint between them never acquires a numeric action.
    $separator = ' ' + [char]0xb7 + ' '
    $firstCpu = "Peak CPU busy for $($endpoints[0])${separator}52% user + system"
    $thirdCpu = "Peak CPU busy for ${thirdEndpoint}${separator}73% user + system"
    $peerOverview = {
        if (!(Find-Element 'Hide host metrics' $button) -or !(Find-Element $failureText)) { return $false }
        $actions = @(Get-BatchCpuActions)
        $actions.Count -eq 2 -and $actions -ccontains $firstCpu -and $actions -ccontains $thirdCpu
    }
    Invoke-Button (Wait-Until 'the saved batch offers host metrics' {
        $toggle = Find-Element 'Show host metrics' $button
        if ($toggle -and $toggle.Current.IsEnabled) { $toggle }
    })
    $null = Wait-Until 'each available host has its own peak CPU value' $peerOverview
    # Drill-down must use the same validated report even after a file change.
    [IO.File]::WriteAllText($thirdPath, $originalThird)
    Invoke-Button (Find-Element $thirdCpu $button)
    $null = Wait-Until 'peer CPU opens the correct saved finding with its column headers and evidence' {
        (Find-Element $thirdReportEndpoint) -and (Find-Element 'Back to batch' $button) -and
            (Find-Element "Selected finding${separator}Peak CPU busy") -and
            (Find-Element "Evidence${separator}vmstat output line 3") -and
            (Test-TriageReading 'r b si so us sy id wa st' $peerEvidence)
    }
    Invoke-Button (Find-Element 'Back to batch' $button)
    $null = Wait-Until 'Back returns to the expanded host metrics' $peerOverview
    $partial = "Available memory for ${thirdEndpoint}${separator}320 of 2048 MiB${separator}Partial"
    Invoke-Button (Find-Element 'Copy host metrics' $button)
    $null = Wait-Until 'copied Markdown preserves the partial warning without the raw endpoint or failure' {
        if (![IO.File]::Exists($env:W11TERM_TEST_COPY_FILE)) { return }
        $copied = [IO.File]::ReadAllText($env:W11TERM_TEST_COPY_FILE)
        (Find-Element 'Copied host metrics as Markdown') -and
            $copied.Contains("320 of 2048 MiB${separator}Partial") -and $copied.Contains('73% user + system') -and
            !$copied.Contains($thirdEndpoint) -and !$copied.Contains($failureText)
    }
    Invoke-Button (Wait-Until 'partial free sample keeps its warning' { Find-Element $partial $button })
    $null = Wait-Until 'memory selects the reading above the torn last row' {
        (Find-Element $thirdReportEndpoint) -and (Find-Element "Selected finding${separator}Available memory") -and
            (Find-Element "Evidence${separator}free output line 2") -and
            (Test-TriageReading 'Memory total used free shared buff/cache available' 'Mem: 2048 1400 40 0 608 320')
    }
    Invoke-Button (Find-Element 'Back to batch' $button)
    $null = Wait-Until 'memory returns to the same host metrics' $peerOverview
    Invoke-Button (Find-Element 'Hide host metrics' $button)
    $showMetrics = Wait-Until 'collapse hides the metric actions' {
        $toggle = Find-Element 'Show host metrics' $button
        if ($toggle -and $toggle.Current.IsEnabled -and @(Get-BatchCpuActions).Count -eq 0) { $toggle }
    }

    # Reopening must reread both changed and missing siblings.
    [IO.File]::Move($firstReport, "$firstReport.moved")
    Invoke-Button $showMetrics
    $null = Wait-Until 'missing and failed rows stay visible beside the refreshed third report' {
        if (!(Find-Element 'Report unavailable') -or !(Find-Element $endpoints[0]) -or
            !(Find-Element $failureText) -or !(Find-Element $endpoints[1])) { return $false }
        $actions = @(Get-BatchCpuActions)
        $actions.Count -eq 1 -and $actions[0] -ceq "Peak CPU busy for ${thirdEndpoint}${separator}52% user + system"
    }
    Invoke-Button (Find-Element 'Hide host metrics' $button)
    $null = Wait-Until 'collapse restores ordinary batch actions' {
        (Find-Element 'Show host metrics' $button) -and (Test-SavedBatchRows $endpoints $failureText)
    }
    Invoke-Button (Find-Element "Open report for $($endpoints[0])" $button)
    $null = Wait-Until 'a missing report shows an error and leaves the other batch rows accessible' {
        $available = Find-Element "Open report for $thirdEndpoint" $button
        $reports = @(Get-NativeTextLabels)
        ($reports -contains 'The Linux triage report is missing from its batch folder') -and
            (Test-SavedBatchRows $endpoints $failureText) -and $available -and $available.Current.IsEnabled
    }
    Invoke-Button (Find-Element "Open report for $thirdEndpoint" $button)
    $null = Wait-Until 'the third report still opens after the missing sibling error' $thirdReportOpened

    [IO.File]::Move("$firstReport.moved", $firstReport)
    $afterFolder = $env:W11TERM_TRIAGE_BATCH_PICKER_SMOKE_DIR
    $afterThird = [IO.File]::ReadAllText((Join-Path $relocatedBatch 'host-03.json')) | ConvertFrom-Json
    $afterThird.target.host = $afterThird.target.host.ToUpperInvariant()
    $afterThird.target.connection_generation += 10
    $afterThirdEndpoint = "$($afterThird.target.user)@$($afterThird.target.host):$($afterThird.target.port)"
    $afterEvidence = '3 0 0 8 70 14 14 1 1'
    $vmstat = $afterThird.collection.samples | Where-Object id -ceq 'vmstat'
    if (!$vmstat.stdout.text.Contains($beforeEvidence)) { throw 'The saved host fixture has no distinct CPU evidence to compare' }
    $vmstat.stdout.text = $vmstat.stdout.text.Replace($beforeEvidence, $afterEvidence)
    [IO.File]::WriteAllText((Join-Path $afterFolder 'host-01.json'), ($afterThird | ConvertTo-Json -Depth 12))
    $rotated = [IO.File]::ReadAllText($firstReport) | ConvertFrom-Json
    $rotated.target.host_key_fingerprint = 'SHA256:' + [Convert]::ToBase64String([byte[]](1..32)).TrimEnd('=')
    $rotated.target.connection_generation += 20
    [IO.File]::WriteAllText((Join-Path $afterFolder 'host-02.json'), ($rotated | ConvertTo-Json -Depth 12))
    $afterOnly = 'ops@after-only.example:2223'
    $afterFailure = 'The After-only host did not answer'
    $afterSummary = @{
        kind = 'w11term-linux-triage-batch'; schema_version = 1; outcome = 'partial'
        targets = @(
            @{ pane = $refused + 200; connection_generation = $afterThird.target.connection_generation
               endpoint = $afterThirdEndpoint; status = 'collected'; report = 'host-01.json' },
            @{ pane = $refused + 201; connection_generation = $rotated.target.connection_generation
               endpoint = $endpoints[0]; status = 'collected'; report = 'host-02.json' },
            @{ pane = $refused + 202; connection_generation = 100; endpoint = $afterOnly; status = 'failed'; error = $afterFailure }
        )
    }
    $afterSummaryPath = Join-Path $afterFolder 'summary.json'
    [IO.File]::WriteAllText($afterSummaryPath, ($afterSummary | ConvertTo-Json -Depth 8))
    $null = Control @('open-diagnostic','--window',"$windowId",'--kind','triage-batch','--file',$savedSummary)
    $ellipsis = [char]0x2026
    Invoke-Button (Wait-Until 'the opened Before batch offers comparison' {
        $action = Find-Element "Compare with batch$ellipsis" $button
        if ($action -and $action.Current.IsEnabled) { $action }
    })
    $dialog = Wait-OwnedDialog 'Choose after Linux triage batch'
    Enter-OpenDialogPath $dialog $afterSummaryPath
    $null = Wait-Until 'accept the After batch' { [FixtureDialog]::ClickButton($dialog, 1) }
    $expectedRows = @(
        @{ Endpoint = $endpoints[0]; Before = 'Collected'; After = 'Collected' },
        @{ Endpoint = $endpoints[1]; Before = 'Failed'; After = 'Absent' },
        @{ Endpoint = $thirdEndpoint; Before = 'Collected'; After = 'Collected' },
        @{ Endpoint = $afterOnly; Before = 'Absent'; After = 'Failed' }
    )
    $compared = {
        (Find-Element 'Compared Linux triage batches') -and (Test-ComparedBatchRows $expectedRows) -and
            (@(Get-NativeTextLabels) -cnotcontains $afterThirdEndpoint) -and
            (Find-Element $failureText) -and (Find-Element $afterFailure)
    }
    $null = Wait-Until 'the batch comparison joins reordered generations by normalized endpoint' $compared

    # Compare the same two summary.json files in reverse via the pipe. Before
    # determines both the host order and the spelling of the matched endpoint.
    $pairReply = Control @('open-diagnostic','--window',"$windowId",'--kind','triage-batch',
        '--file',$afterSummaryPath,'--compare-with',$savedSummary)
    if ($pairReply.kind -cne 'triage-batch' -or !$pairReply.comparison) {
        throw 'The control pipe did not confirm opening the saved batch pair'
    }
    $reverseRows = @(
        @{ Endpoint = $afterThirdEndpoint; Before = 'Collected'; After = 'Collected' },
        @{ Endpoint = $endpoints[0]; Before = 'Collected'; After = 'Collected' },
        @{ Endpoint = $afterOnly; Before = 'Failed'; After = 'Absent' },
        @{ Endpoint = $endpoints[1]; Before = 'Absent'; After = 'Failed' }
    )
    $null = Wait-Until 'the pipe preserves the reversed batch order' {
        (Find-Element 'Compared Linux triage batches') -and (Test-ComparedBatchRows $reverseRows)
    }
    Wait-Focus $local
    Invoke-Button (Find-Element 'Back to batch' $button)
    $null = Wait-Until 'Back opens the Before batch supplied by the pipe' {
        (Find-Element 'Opened Linux triage batch') -and (Find-Element $afterFailure) -and
            (Find-Element "Open report for $afterThirdEndpoint" $button)
    }
    Invoke-Button (Find-Element 'Return to diagnostics overview' $button)
    $beforeLabel = "relocated saved fleet batch${separator}summary.json"
    $afterLabel = "after batch inputs${separator}summary.json"
    $reopen = "Reopen comparison Linux triage batches$separator"
    $arrow = [char]0x2192
    Invoke-Button (Wait-Until 'Recent comparisons distinguishes both batch folders and directions' {
        $forward = Find-Element "$reopen$beforeLabel $arrow $afterLabel" $button
        $reverse = Find-Element "$reopen$afterLabel $arrow $beforeLabel" $button
        if ($forward -and $forward.Current.IsEnabled -and $reverse -and $reverse.Current.IsEnabled) { $forward }
    })
    $null = Wait-Until 'Recent comparisons restores the original batch order' $compared
    Wait-Focus $local

    Invoke-NativeMenuAction 'Batch budget actions' "Check budgets$ellipsis"
    try {
        $dialog = Wait-OwnedDialog 'Choose Linux triage budget settings'
    } catch {
        throw "$_ Fleet comparison labels: $((Get-NativeTextLabels) -join ' | ')"
    }
    Enter-OpenDialogPath $dialog $budgetSettings
    $null = Wait-Until 'accept the saved CPU budget' { [FixtureDialog]::ClickButton($dialog, 1) }
    $outcomes = @('Inconclusive', 'Inconclusive', 'Exceeded', 'Inconclusive')
    for ($i = 0; $i -lt $expectedRows.Count; $i++) {
        $expectedRows[$i].Budget = $outcomes[$i]
    }
    $verdictCaption = "Fleet budget verdict${separator}Exceeded"
    $verdictVisible = {
        (Find-Element $verdictCaption) -and (Test-ComparedBatchRows $expectedRows)
    }
    $null = Wait-Until 'the verified CPU breach and inconclusive rows show in the same fleet verdict' $verdictVisible
    Invoke-NativeMenuAction 'Batch budget actions' "Save verdict$ellipsis"
    $nativeVerdict = Join-Path $State 'native fleet budget verdict.json'
    $dialog = Wait-OwnedDialog 'Save fleet budget verdict'
    $null = Wait-Until 'enter the fleet verdict destination' {
        [FixtureDialog]::SetCommonDialogFilename($dialog, $nativeVerdict) -or
            [FixtureDialog]::SetTimestampedFilename($dialog, $nativeVerdict, 'fleet-budget-verdict.json')
    }
    $null = Wait-Until 'save the fleet verdict' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'the verdict file is published' { [IO.File]::Exists($nativeVerdict) }
    $nativeResult = [IO.File]::ReadAllText($nativeVerdict) | ConvertFrom-Json
    $nativeBefore = $nativeResult.before.path
    $nativeAfter = $nativeResult.after.path
    if (![FixtureDialog]::SameFile($nativeBefore, $savedSummary) -or
        ![FixtureDialog]::SameFile($nativeAfter, $afterSummaryPath)) {
        throw 'The saved Diagnostics verdict identifies a different batch summary'
    }
    $cliVerdict = Join-Path $State 'cli fleet budget verdict.json'
    # The Shell can expand a short runner temp path. Use its spelling after checking file identity.
    $null = & $Cli check-linux-triage-batches $nativeBefore $nativeAfter --settings-file $budgetSettings --output-file $cliVerdict
    if ($LASTEXITCODE -ne 2 -or ![IO.File]::Exists($cliVerdict)) {
        throw "The CLI did not publish a fleet budget breach verdict (exit $LASTEXITCODE)"
    }
    if ([Convert]::ToBase64String([IO.File]::ReadAllBytes($nativeVerdict)) -cne
        [Convert]::ToBase64String([IO.File]::ReadAllBytes($cliVerdict))) {
        throw 'The saved Diagnostics fleet verdict differs from the CLI for the same settings and batch files'
    }

    # Drilling into a checked host must use the limits that produced the verdict.
    $savedLimits = [IO.File]::ReadAllBytes($budgetSettings)
    [IO.File]::Delete($budgetSettings)
    Invoke-Button (Wait-Until 'the matched reports remain available after saving the verdict' {
        $action = Find-Element "Compare reports for $thirdEndpoint" $button
        if ($action -and $action.Current.IsEnabled) { $action }
    })
    $null = Wait-Until 'the matched host compares its original and reordered report filenames' {
        (Find-Element "Compared Linux triage reports for $thirdEndpoint") -and
            (Find-Element "Before${separator}host-03.json") -and (Find-Element "After${separator}host-01.json") -and
            (Find-Element 'Back to batch comparison' $button)
    }
    $change = Wait-Until 'the matched host shows its measured CPU change' {
        Find-Element "Peak CPU busy${separator}+32.0 pp" ([System.Windows.Automation.ControlType]::ListItem)
    }
    $change.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern).Select()
    $null = Wait-Until 'the drill-down shows the distinct original and After evidence' {
        (Find-Element "Before${separator}52% user + system") -and (Find-Element "After${separator}84% user + system") -and
            (Test-TriageReading 'r b si so us sy id wa st' $beforeEvidence) -and
            (Test-TriageReading 'r b si so us sy id wa st' $afterEvidence)
    }
    $hostVerdict = {
        (Find-Element "Budget verdict${separator}Exceeded") -and
            ((Get-NativeTextLabels) -like "Exceeded${separator}Peak CPU busy increase*32 pp${separator}limit 10 pp") -and
            (Find-Element 'Inspect budget 1' $button).Current.IsEnabled -and
            !(Find-Element 'Inspect budget 2' $button)
    }
    $null = Wait-Until 'the host retains the original 10 pp CPU limit without its settings file' $hostVerdict
    $scroll = @{ scroll = $null }
    $null = Wait-Until 'the checked host offers verdict review without contacting a provider' {
        $review = Find-Element "Review budget verdict with OpenRouter$ellipsis" $button
        if (!$review -or !$review.Current.IsEnabled) { return }
        if ($review.Current.IsOffscreen) {
            Move-NativeControlIntoView $review $scroll -HalfPage
            return
        }
        return $true
    }
    Invoke-Button (Find-Element 'Inspect budget 1' $button)
    $null = Wait-Until 'inspecting the host limit opens the matching vmstat readings' {
        (Find-Element 'Back to budget results' $button) -and
            (Find-Element 'Inspect Before vmstat stdout line 3' $button) -and
            (Find-Element 'Inspect After vmstat stdout line 3' $button) -and
            (Test-TriageReading 'r b si so us sy id wa st' $beforeEvidence) -and
            (Test-TriageReading 'r b si so us sy id wa st' $afterEvidence)
    }
    Invoke-Button (Find-Element 'Back to budget results' $button)
    $null = Wait-Until 'Back from limit inspection restores the checked host before leaving it' {
        (Find-Element 'Back to batch comparison' $button) -and (& $hostVerdict)
    }
    Invoke-Button (Find-Element 'Back to batch comparison' $button)
    $null = Wait-Until 'Back restores the normalized batch union and its budget verdict' {
        (& $compared) -and (Find-Element $verdictCaption)
    }

    # Change only a valid reading, keeping the same endpoint, file length and breach outcome.
    $checkedPath = Join-Path $afterFolder 'host-01.json'
    $checkedBytes = [IO.File]::ReadAllBytes($checkedPath)
    $checkedText = [IO.File]::ReadAllText($checkedPath)
    if (!$checkedText.Contains($afterEvidence)) { throw 'The checked report lost its CPU row' }
    try {
        [IO.File]::WriteAllText($checkedPath, $checkedText.Replace($afterEvidence, '3 0 0 8 71 14 13 1 1'))
        Invoke-Button (Find-Element "Compare reports for $thirdEndpoint" $button)
        $null = Wait-Until 'the fleet rejects a changed reading for the same host and keeps its checked summary' {
            ((Get-NativeTextLabels) -like '*Reports changed since the fleet budget check*') -and
                (& $verdictVisible) -and !(Find-Element 'Back to batch comparison' $button)
        }
    } finally {
        [IO.File]::WriteAllBytes($checkedPath, $checkedBytes)
    }
    Invoke-Button (Find-Element "Compare reports for $($endpoints[0])" $button)
    $null = Wait-Until 'a rotated host key is refused without losing the fleet comparison' {
        $labels = @(Get-NativeTextLabels)
        ($labels -like '*The Before and After Linux triage reports have different SSH endpoints or host keys*') -and
            (& $verdictVisible) -and !(Find-Element 'Back to batch comparison' $button)
    }
    Invoke-Button (Find-Element 'Back to batch' $button)
    $null = Wait-Until 'Back from the fleet comparison restores the original Before batch' {
        (Find-Element 'Opened Linux triage batch') -and (Test-SavedBatchRows $endpoints $failureText)
    }
    $sessions = @(Sessions)
    if ($sessions.Count -ne 1 -or $sessions[0].id -ne $local -or !$sessions[0].active) {
        throw 'Collecting or opening fleet evidence changed the active PowerShell pane'
    }

    # Both SSH panes are closed. Only the local grid retains host identities
    # and failure details while the editable draft uses numbered columns.
    Invoke-Button (Wait-Until 'expand the restored batch' {
        $show = Find-Element 'Show host metrics' $button
        if ($show -and $show.Current.IsEnabled) { $show }
    })
    Invoke-Button (Wait-Until 'review the expanded batch without a model request' {
        $review = Find-Element 'Review host metrics' $button
        if ($review -and $review.Current.IsEnabled) { $review }
    })
    $cpuRow = "| Peak CPU busy | 52% user + system | $([char]0x2014) | 52% user + system |"
    $draft = Wait-Until 'the editable peer summary keeps the failed slot and the local grid' {
        $field = Find-Element 'OpenRouter request preview' ([System.Windows.Automation.ControlType]::Edit)
        if (!$field -or !$field.Current.IsEnabled) { return }
        $text = $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value
        if ($text.Contains('| Metric | Host 1 | Host 2 | Host 3 |') -and $text.Contains($cpuRow) -and
            $text.Contains('Collection failed') -and (Find-Element 'Compare host metrics') -and
            (Find-Element 'Hide host metrics' $button) -and (Find-Element $firstCpu $button) -and
            (Find-Element $failureText)) { $text }
    }
    foreach ($private in ($endpoints + @($peer.host_key, $thirdReport.target.host_key_fingerprint,
        $thirdReport.target.host, $failureText, $beforeEvidence, 'r b si so us sy id wa st', $savedSummary))) {
        if ($draft.Contains($private)) { throw 'The host review included identifying details or raw output' }
    }
    if (Find-Element 'Send reviewed request' $button) { throw 'Opening host metrics approved the model request' }
} finally {
    $PSNativeCommandUseErrorActionPreference = $oldNativePreference
    Close-FixtureApp $app
    if ($null -ne $savedLimits) { [IO.File]::WriteAllBytes($budgetSettings, $savedLimits) }
}
