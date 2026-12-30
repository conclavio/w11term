[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'support/native-ui.ps1')
Add-Type -Path (Join-Path $PSScriptRoot 'support/save-dialog.cs')
$env:W11TERM_EXPORT_SMOKE_DIR = $State
$env:W11TERM_DATA_DIR = Join-Path $State 'data'
$env:W11TERM_SETTINGS_PATH = Join-Path $State 'appearance.json'
$profiles = Join-Path $State 'profiles.json'
$setup = Join-Path $State 'staging rollout.json'
$launch = @('--profiles', ('"' + $profiles + '"'), '--demo', '--cols', '95','--rows','32')
$app = Start-Process -FilePath $Gui -ArgumentList $launch -WindowStyle Hidden -PassThru `
    -RedirectStandardError (Join-Path $State 'gui.log')
$watch = $null
function Wait-RolloutButton([string]$Description, [string]$Name, [switch]$Scroll,
        [string]$ScrollFrom, [scriptblock]$Ready) {
    $button = [System.Windows.Automation.ControlType]::Button
    $search = @{ scroll = $null; next = 0.0; clock = [Diagnostics.Stopwatch]::new() }
    Wait-Until $Description {
        try {
            if ($Ready -and !(& $Ready)) { return }
            # UI Automation can invoke an enabled row action as soon as WinUI realizes it.
            $item = Find-Element $Name $button -Visible:(!$ScrollFrom)
            if ($item -and $item.Current.IsEnabled) { return $item }
            if ($ScrollFrom) {
                # A virtualized host row may not have a provider until its viewport moves.
                if (!$search.scroll) {
                    $anchor = Find-Element $ScrollFrom
                    if ($anchor) { $search.scroll = Find-NativeVerticalScroll $anchor }
                }
                if ($search.scroll -and $search.next -le 100 -and
                    (!$search.clock.IsRunning -or $search.clock.ElapsedMilliseconds -ge 200)) {
                    $search.scroll.SetScrollPercent([System.Windows.Automation.ScrollPattern]::NoScroll, $search.next)
                    $step = [Math]::Max(1.0, $search.scroll.Current.VerticalViewSize / 2.0)
                    $search.next = if ($search.next -eq 100) { 101 } else { [Math]::Min(100.0, $search.next + $step) }
                    $search.clock.Restart()
                }
            } elseif ($Scroll) {
                Move-NativeControlIntoView (Find-Element $Name $button) $search
            }
        } catch {
            if (!(Test-RetiredNativeProvider $_)) { throw }
            $search.scroll = $null
            $search.next = 0.0
        }
    }
}

function Invoke-RolloutButton([string]$Name, [switch]$Scroll, [string]$ScrollFrom) {
    $target = Wait-RolloutButton "the '$Name' button is ready" $Name -Scroll:$Scroll -ScrollFrom $ScrollFrom
    Invoke-Button $target
}

function Open-WatchProfileReview([string]$WindowId, [string]$Archive) {
    $null = Control @('open-diagnostic','--window',$WindowId,'--kind','group-health-watch','--file',$Archive)
    $ellipsis = [char]0x2026
    Invoke-RolloutButton "Repeat watch$ellipsis"
    Invoke-RolloutButton "Open new watch group$ellipsis"
}

function Set-WatchHostSearch([string]$Query) {
    $search = Wait-Until 'the watch comparison search field' {
        Find-Element 'Find watch comparison hosts' ([System.Windows.Automation.ControlType]::Edit)
    }
    $search.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue($Query)
}

function Read-RolloutTrace([string]$Path) {
    $reader = Open-PeerTraceReader $Path
    try { [Text.Encoding]::UTF8.GetString((Read-PeerTrace $reader)) }
    finally { $reader.Dispose() }
}

try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $initial = (Control @('list')).sessions | Where-Object active
    $owner = "$($initial.window_id)"
    $foreground = [FixtureMessages]::GetForegroundWindow()
    $command = @('open-ssh-group-health-rollout-setup','--window',$owner,'--setup',$setup)

    $originalCatalog = [IO.File]::ReadAllText($profiles)
    $edited = $originalCatalog | ConvertFrom-Json
    $edited.profiles.PSObject.Properties.Remove('East')
    [IO.File]::WriteAllText($profiles, ($edited | ConvertTo-Json -Depth 20))
    $preview = Control ($command + @('--dry-run'))
    if (!$preview.dry_run -or $preview.launchable -or $preview.name -cne 'CLI rollout fixture' -or
        $preview.policy.name -cne 'Fixture load policy' -or $preview.policy.limits.load_increase_thousandths -ne 125 -or
        $preview.hosts.Count -ne 2 -or ($preview.hosts[0].candidates -join ',') -cne 'West,West backup' -or
        $preview.hosts[0].profile -or $preview.hosts[1].profile -or $preview.hosts[1].candidates.Count -ne 0) {
        throw "The dry run did not report the ambiguous and missing profiles: $($preview | ConvertTo-Json -Depth 8 -Compress)"
    }
    [IO.File]::WriteAllText($profiles, $originalCatalog)
    $unresolved = & $Cli --pid $app.Id @command | ConvertFrom-Json
    if ($LASTEXITCODE -eq 0 -or $unresolved.ok -or
        $unresolved.error -notlike '*Choose one SSH profile for test@*') {
        throw 'Launching with ambiguous profiles must fail'
    }
    $invalid = & $Cli --pid $app.Id @command --profile West --profile 'West backup' | ConvertFrom-Json
    if ($LASTEXITCODE -eq 0 -or $invalid.ok -or
        $invalid.error -notlike '*Specify only one SSH profile for test@*') {
        throw 'Conflicting explicit profiles must fail'
    }
    $resolved = Control ($command + @('--profile','West backup','--dry-run'))
    $before = (Control @('list-ssh-groups')).windows | Where-Object window_id -eq $owner
    if (!$resolved.launchable -or ($resolved.hosts.profile -join ',') -cne 'West backup,East' -or
        $before.groups.Count -ne 0 -or @((Control @('list')).sessions).Count -ne 1) {
        throw 'Review or a rejected launch opened sessions, or the resolved preview chose the wrong profiles'
    }

    $opened = Control ($command + @('--profile','West backup'))
    if ($opened.window_id -ne $owner -or !$opened.tab_id -or
        ($opened.members.profile -join ',') -cne 'West backup,East' -or
        ($opened.members.endpoint -join ',') -cne ($resolved.hosts.endpoint -join ',') -or
        @($opened.members | Where-Object { !$_.pane_id -or !$_.tab_id }).Count -or
        @($opened.members.pane_id | Sort-Object -Unique).Count -ne 2) {
        throw 'Launch did not return the matched addresses and pane IDs in setup order'
    }
    foreach ($entry in $opened.members) {
        $null = Control @('wait-ssh-connected','--pane',"$($entry.pane_id)",'--timeout','15')
    }
    $scope = @('--window',$owner,'--tab',"$($opened.tab_id)")
    $roster = (Control (@('get-ssh-group-roster') + $scope)).roster
    if ($roster.scope -cne 'group' -or $roster.counts.checked_shown -ne 2 -or
        ($roster.hosts.pane_id -join ',') -cne ($opened.members.pane_id -join ',') -or
        ((Control @('list')).sessions | Where-Object active).id -ne $initial.id -or
        [FixtureMessages]::GetForegroundWindow() -ne $foreground) {
        throw 'The CLI changed focus or returned a different roster from the group it opened'
    }
    foreach ($name in 'West','East') {
        $trace = [IO.File]::ReadAllText((Join-Path $State "$name-trace"))
        if ((Read-RolloutTrace $trace) -match '(?m)^probe ') {
            throw 'Opening or previewing the rollout sent a Health probe'
        }
    }
    [IO.File]::Move($setup, (Join-Path $State 'moved-staging-rollout.json'))
    $checkFile = Join-Path $State 'retained-check.json'
    $checkArgs = @('check-live-ssh-group-health') + $scope + @('--retained-setup','--timeout','8')
    $reply = & $Cli --pid $app.Id @checkArgs --output-file $checkFile | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0 -or !$reply.ok) {
        throw 'The check did not use the retained setup after the original file moved'
    }
    $check = [IO.File]::ReadAllText($checkFile) | ConvertFrom-Json
    if ($check.outcome -cne 'passed' -or $check.baseline.group -cne 'CLI rollout fixture' -or
        $check.limits.load_increase_thousandths -ne 125 -or
        ($check.hosts.outcome -join ',') -cne 'passed,passed' -or
        ((Control @('list')).sessions | Where-Object active).id -ne $initial.id -or
        [FixtureMessages]::GetForegroundWindow() -ne $foreground) {
        throw 'The retained check used different inputs, measured different hosts, or changed focus'
    }

    $tab = Wait-Until 'the open rollout group tab' {
        Find-Element $roster.label ([System.Windows.Automation.ControlType]::TabItem)
    }
    $tab.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern).Select()
    $dot = [char]0xb7
    $null = Wait-Until 'the group shows the attached baseline and policy after manual selection' {
        $labels = @(Get-NativeTextLabels)
        ($labels -like "Rollout baseline $dot CLI rollout fixture*2 of 2 hosts sampled") -and
            ($labels -contains "Rollout policy $dot Fixture load policy")
    }
    $output = Join-Path $State 'retained watch rounds'
    $evidence = Join-Path $State 'retained watch.json'
    $watchArgs = @('--pid',"$($app.Id)",'watch-live-ssh-group-health') + $scope +
        @('--retained-setup','--samples','2','--interval','12','--timeout','8',
          '--output-directory', ('"' + $output + '"'), '--evidence-file', ('"' + $evidence + '"'))
    $watchStart = [Diagnostics.ProcessStartInfo]::new($Cli)
    $watchStart.Arguments = $watchArgs -join ' '
    $watchStart.UseShellExecute = $false
    $watchStart.CreateNoWindow = $true
    $watchStart.RedirectStandardOutput = $true
    $watchStart.RedirectStandardError = $true
    $watch = [Diagnostics.Process]::Start($watchStart)
    $watchOutput = $watch.StandardOutput.ReadToEndAsync()
    $watchError = $watch.StandardError.ReadToEndAsync()
    $null = Wait-Until 'the retained watch saves its first round' {
        [IO.File]::Exists((Join-Path $output 'sample-01.json'))
    }
    $filter = Wait-Until 'the group roster filter' {
        Find-Element 'Host filter' ([System.Windows.Automation.ControlType]::Edit) -Visible
    }
    $filter.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('East')
    $null = Wait-Until 'exactly one checked host remains visible' {
        (Control (@('get-ssh-group-roster') + $scope)).roster.counts.checked_shown -eq 1
    }
    if (!$watch.WaitForExit(25000)) {
        throw 'The retained watch did not exit after the checked, shown roster changed'
    }
    if ($watch.ExitCode -ne 1) {
        throw "The retained watch exited $($watch.ExitCode) instead of 1. Output $($watchOutput.Result) Error $($watchError.Result)"
    }
    $events = @($watchOutput.Result -split '\r?\n' | Where-Object { $_ } | ForEach-Object { ConvertFrom-Json $_ })
    if (($events.type -join ',') -cne 'sample,finished' -or
        $events[0].report.outcome -cne 'passed' -or $events[0].report.limits.load_increase_thousandths -ne 125 -or
        $events[-1].samples_completed -ne 1 -or $events[-1].reason -cne 'snapshot_failed' -or
        $events[-1].error -notlike '*checked, shown SSH group roster changed*') {
        throw "The retained watch did not preserve the completed round and roster failure: $($events | ConvertTo-Json -Depth 8 -Compress)"
    }
    $archive = & $Cli summarize-ssh-group-health-watch $evidence | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0 -or !$archive.ok -or
        $archive.result.watch.policy -cne 'Fixture load policy' -or !$archive.result.baseline_embedded) {
        throw 'The retained baseline or policy is missing from saved watch evidence'
    }

    $retryArgs = @('watch-live-ssh-group-health') + $scope + @('--repeat-watch')
    $rejectedRepeat = @(& $Cli --pid $app.Id @retryArgs $evidence | ForEach-Object { ConvertFrom-Json $_ })
    if ($LASTEXITCODE -ne 1 -or $rejectedRepeat.Count -ne 1 -or $rejectedRepeat[0].samples_completed -ne 0 -or
        $rejectedRepeat[0].reason -cne 'snapshot_failed' -or
        $rejectedRepeat[0].error -notlike '*checked, shown hosts must have the same SSH addresses*') {
        throw 'Repeating a watch against the wrong roster did not stop before sampling'
    }

    $blocked = Join-Path $State 'blocked-check.json'
    $blockedError = Join-Path $State 'blocked-check.stderr'
    $blockedArgs = @('--pid',"$($app.Id)") + $checkArgs + @('--output-file', ('"' + $blocked + '"'))
    $rejected = Start-Process -FilePath $Cli -ArgumentList $blockedArgs -WindowStyle Hidden -PassThru -Wait `
        -RedirectStandardError $blockedError
    $failure = [IO.File]::ReadAllText($blockedError) | ConvertFrom-Json
    if ($rejected.ExitCode -ne 1 -or $failure.ok -or
        $failure.error -notlike '*checked, shown SSH hosts differ from the retained rollout baseline*' -or
        [IO.File]::Exists($blocked)) {
        throw 'A fresh retained check accepted a roster that differs from its loaded baseline'
    }

    $singleWatch = Join-Path $State 'east-only-watch.json'
    $singleArgs = @('watch-live-ssh-group-health') + $scope + @(
        '--baseline', (Join-Path $State 'rollout-baseline.json'), '--max-load-increase','0.125',
        '--samples','2','--interval','1','--timeout','8','--evidence-file',$singleWatch)
    $single = @(& $Cli --pid $app.Id @singleArgs | ForEach-Object { ConvertFrom-Json $_ })
    $westAddress,$eastAddress = $opened.members.endpoint
    if ($LASTEXITCODE -ne 1 -or $single[-1].samples_completed -ne 2 -or
        $single[-1].outcome -cne 'inconclusive' -or
        ($single[0].report.hosts | Where-Object endpoint -eq $westAddress).status -cne 'only_in_baseline' -or
        ($single[0].report.hosts | Where-Object endpoint -eq $eastAddress).status -cne 'compared') {
        throw 'The scoped watch fixture must measure only East against the two-host baseline'
    }

    $ellipsis = [char]0x2026
    $null = Control @('open-diagnostic','--window',$owner,'--kind','group-health-watch','--file',$singleWatch)
    Invoke-RolloutButton "Repeat watch$ellipsis"
    $null = Wait-Until 'the single scoped host already matches the archived watch' {
        $start = Find-Element 'Start repeated watch' ([System.Windows.Automation.ControlType]::Button) -Visible
        $start -and $start.Current.IsEnabled -and
            (@(Get-NativeTextLabels) -contains '1 checked SSH address matches the archived watch.')
    }

    $null = Control @('open-diagnostic','--window',$owner,'--kind','group-health-watch','--file',$evidence)
    Invoke-RolloutButton "Repeat watch$ellipsis"
    $null = Wait-Until 'the repeat review previews clearing the filter' {
        @(Get-NativeTextLabels) -contains "Select 2 watch hosts $dot Clear roster filters."
    }
    if ((Control (@('get-ssh-group-roster') + $scope)).roster.counts.checked_shown -ne 1) {
        throw 'Reviewing a repeat changed the filter before approval'
    }
    Invoke-RolloutButton 'Close watch review'
    $save = Wait-Until 'the saved watch offers rollout setup export' {
        Find-Element ("Save rollout setup" + [char]0x2026) ([System.Windows.Automation.ControlType]::Button) -Visible
    }
    Invoke-Button $save
    $dialog = Wait-OwnedDialog 'Save SSH group Health rollout setup'
    $restored = Join-Path $State 'ssh-group-health-rollout-setup.json'
    Set-ExportFixtureName $dialog ([IO.Path]::GetFileName($restored))
    $null = Wait-Until 'save the watch baseline and policy as a rollout setup' {
        [FixtureDialog]::ClickButton($dialog, 1)
    }
    $null = Wait-Until 'the exported rollout setup exists' { [IO.File]::Exists($restored) }
    $restoredSetup = & $Cli inspect-ssh-group-health-rollout-setup $restored | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0 -or !$restoredSetup.ok -or
        $restoredSetup.result.baseline_sha256 -cne $check.baseline_sha256 -or
        $restoredSetup.result.policy.name -cne 'Fixture load policy' -or
        $restoredSetup.result.policy.limits.load_increase_thousandths -ne 125) {
        throw 'The saved watch exported different baseline readings or policy inputs'
    }
    [IO.File]::Move($restored, (Join-Path $State 'moved-exported-setup.json'))
    $movedWatch = Join-Path $State 'moved-retained-watch.json'
    [IO.File]::Move($evidence, $movedWatch)
    Invoke-RolloutButton "Review rollout setup$ellipsis"
    $null = Wait-Until 'the loaded watch provides its baseline and policy without rereading a file' {
        $labels = @(Get-NativeTextLabels)
        ($labels -contains 'Saved SSH group Health rollout setup') -and
            ($labels -like "Baseline $dot CLI rollout fixture*2 of 2 hosts sampled") -and
            ($labels -contains "Policy $dot Fixture load policy") -and
            ($labels -contains "Limits $dot 1 min load 0.125")
    }
    Invoke-RolloutButton 'Back to saved watch'
    $null = Wait-Until 'Back restores the open watch and its round' {
        $labels = @(Get-NativeTextLabels)
        ($labels -contains 'Saved SSH group Health watch') -and
            ($labels -contains "Policy result $dot Passed") -and
            ($labels -like '*1 of 2 rounds*')
    }
    Invoke-RolloutButton "Review rollout setup$ellipsis"
    Invoke-RolloutButton "Use in SSH group$ellipsis"
    $null = Wait-Until 'the review previews revealing both archived hosts' {
        @(Get-NativeTextLabels) -like "Select 2 setup hosts $dot Clear roster filters*"
    }
    if ((Control (@('get-ssh-group-roster') + $scope)).roster.counts.checked_shown -ne 1) {
        throw 'Reviewing a rollout from a watch changed the live group before approval'
    }
    Invoke-RolloutButton 'Match roster and apply setup'
    $null = Wait-Until 'approval applies the archived policy to the original panes' {
        $applied = (Control (@('get-ssh-group-roster') + $scope)).roster
        $labels = @(Get-NativeTextLabels)
        $applied.counts.checked_shown -eq 2 -and !$applied.filter.query -and
            ($applied.hosts.pane_id -join ',') -ceq ($opened.members.pane_id -join ',') -and
            ($labels -contains "Rollout policy $dot Fixture load policy")
    }
    $repeatArchive = Join-Path $State 'repeated watch evidence.json'
    $repeatComparison = Join-Path $State 'repeated watch comparison.json'
    $originalWatchBytes = [IO.File]::ReadAllText($movedWatch)
    $repeated = @(& $Cli --pid $app.Id @retryArgs $movedWatch --evidence-file $repeatArchive --comparison-file $repeatComparison |
        ForEach-Object { ConvertFrom-Json $_ })
    if ($LASTEXITCODE -ne 0 -or ($repeated.type -join ',') -cne 'sample,sample,finished' -or
        $repeated[-1].samples_requested -ne 2 -or $repeated[-1].samples_completed -ne 2 -or
        $repeated[-1].outcome -cne 'passed' -or
        $repeated[-1].comparison_path -cne $repeatComparison -or
        ($repeated[0..1].report.baseline_sha256 -join ',') -cne "$($check.baseline_sha256),$($check.baseline_sha256)" -or
        [IO.File]::ReadAllText($movedWatch) -cne $originalWatchBytes) {
        throw "The repeated watch lost its baseline, used the completed count instead of the original schedule, or changed its archive: $($repeated | ConvertTo-Json -Depth 8 -Compress)"
    }
    $newEvidence = & $Cli summarize-ssh-group-health-watch $repeatArchive | ConvertFrom-Json
    $settings = $newEvidence.result.watch
    if ($LASTEXITCODE -ne 0 -or !$newEvidence.ok -or
        $settings.interval_seconds -ne 12 -or $settings.timeout_seconds -ne 8 -or
        $settings.policy -cne 'Fixture load policy' -or $settings.limits.load_increase_thousandths -ne 125) {
        throw 'The repeated evidence did not retain the archived interval, timeout or policy'
    }
    $comparisonSide = Join-Path $State 'existing-group-comparison-after.json'
    $null = & $Cli extract-ssh-group-health-watch $repeatComparison --side after --output-file $comparisonSide
    if ($LASTEXITCODE -ne 0 -or
        [IO.File]::ReadAllText($comparisonSide).Trim() -cne [IO.File]::ReadAllText($repeatArchive).Trim()) {
        throw 'The existing-group comparison did not preserve the same repeated evidence it published'
    }

    $filter = Wait-Until 'the current roster filter after the setup review' {
        Find-Element 'Host filter' ([System.Windows.Automation.ControlType]::Edit) -Visible
    }
    $filter.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('East')
    $null = Wait-Until 'the restored group is filtered again' {
        (Control (@('get-ssh-group-roster') + $scope)).roster.counts.checked_shown -eq 1
    }
    $null = Control @('open-diagnostic','--window',$owner,'--kind','group-health-watch','--file',$movedWatch)
    Invoke-RolloutButton "Repeat watch$ellipsis"
    $null = Wait-Until 'the repeat preview offers to restore both archived hosts' {
        @(Get-NativeTextLabels) -contains "Select 2 watch hosts $dot Clear roster filters."
    }
    Invoke-RolloutButton 'Match roster and repeat'
    $null = Wait-Until 'the new watch completes both originally scheduled rounds' {
        $labels = @(Get-NativeTextLabels)
        ($labels -contains 'SSH group Health watch') -and
            ($labels -contains "Watch finished $dot 2 of 2 rounds $dot Passed") -and
            ($labels -contains "Policy $dot Fixture load policy")
    } 30
    $heldOriginal = Join-Path $State 'original-held-during-compare.json'
    [IO.File]::Move($movedWatch, $heldOriginal)
    Invoke-RolloutButton "Compare with original$ellipsis"
    $null = Wait-Until 'the comparison shows the retained original and the new watch' {
        $labels = @(Get-NativeTextLabels)
        ($labels -contains 'SSH group Health watch comparison') -and
            ($labels -contains "Matching baseline SHA-256 $dot Matching limits") -and
            ($labels -contains "Repeat gate $dot Passed") -and
            (@($labels -like "Before $dot *1 of 2 rounds $dot moved-retained-watch.json").Count -eq 1) -and
            (@($labels -like "After $dot *2 of 2 rounds $dot Repeated watch").Count -eq 1)
    }
    $originalArchive = $originalWatchBytes | ConvertFrom-Json
    $originalHost = $originalArchive.rounds[0].hosts | Where-Object endpoint -eq $eastAddress
    $otherHost = $originalArchive.rounds[0].hosts | Where-Object endpoint -eq $westAddress
    $targetTitle = "$($originalHost.name) $dot $eastAddress"
    $westTitle = "$($otherHost.name) $dot $westAddress"
    $eastQuery = "$($originalHost.name.ToUpperInvariant()) $eastAddress"
    $watchSearch = 'Find watch comparison hosts'
    $eastHistory = "Compare watch history for $targetTitle"
    $westHistory = "Compare watch history for $westTitle"
    Set-WatchHostSearch $eastQuery
    $null = Wait-RolloutButton 'search combines the case-insensitive host label with the SSH endpoint' $eastHistory -ScrollFrom $watchSearch -Ready {
        (@(Get-NativeTextLabels) -contains 'Showing 1 of 2 hosts') -and
            !(Find-Element $westHistory)
    }
    $sharedPolicyPath = Join-Path $State 'comparison-policy.json'
    $null = & $Cli save-ssh-group-health-policy --max-load-increase 0.010 --output-file $sharedPolicyPath
    if ($LASTEXITCODE -ne 0) { throw 'Could not create the shared comparison policy' }
    $evidenceFilter = 'Filter watch host evidence'
    Select-NativeComboItem $evidenceFilter 'Gaps in Before' -Close
    $null = Wait-Until 'the stopped Before watch has a verdict in every recorded round' {
        @(Get-NativeTextLabels) -contains 'Showing 0 of 2 hosts'
    }
    Select-NativeComboItem $evidenceFilter 'Any observed breach' -Close
    $null = Wait-Until 'the recorded policies find no breaches' {
        @(Get-NativeTextLabels) -contains 'Showing 0 of 2 hosts'
    }
    Invoke-RolloutButton "Choose shared policy$ellipsis"
    $sharedDialog = Wait-OwnedDialog 'Open SSH group Health policy'
    Enter-OpenDialogPath $sharedDialog $sharedPolicyPath
    $null = Wait-Until 'apply the same policy to both watches' { [FixtureDialog]::ClickButton($sharedDialog, 1) }
    $null = Wait-RolloutButton 'the shared policy keeps the host search and reveals its breach' $eastHistory -ScrollFrom $watchSearch -Ready {
        $labels = @(Get-NativeTextLabels)
        ($labels -contains "Shared policy $dot comparison-policy.json $dot 1 min load 0.010") -and
            ($labels -contains "Repeat gate $dot Exceeded") -and ($labels -contains 'Showing 1 of 2 hosts')
    }
    Select-NativeComboItem $evidenceFilter 'Breaches in After only' -Close
    $null = Wait-Until 'a host breaching in both watches is hidden by the After-only filter' {
        @(Get-NativeTextLabels) -contains 'Showing 0 of 2 hosts'
    }
    Select-NativeComboItem $evidenceFilter 'Breaches in both watches' -Close
    $null = Wait-RolloutButton 'the same host appears under the filter for breaches in both watches' $eastHistory -ScrollFrom $watchSearch -Ready {
        @(Get-NativeTextLabels) -contains 'Showing 1 of 2 hosts'
    }
    Set-WatchHostSearch $westAddress
    $null = Wait-RolloutButton 'a different one-host search replaces the visible history link' $westHistory -ScrollFrom $watchSearch -Ready {
        (@(Get-NativeTextLabels) -contains 'Showing 1 of 2 hosts') -and
            !(Find-Element $eastHistory)
    }
    Set-WatchHostSearch 'not-a-fixture-host'
    $null = Wait-Until 'the search reports an empty result' {
        $labels = @(Get-NativeTextLabels)
        ($labels -contains 'Showing 0 of 2 hosts') -and ($labels -contains 'No hosts match these filters')
    }
    Set-WatchHostSearch '   '
    $null = Wait-Until 'a blank query restores all breached hosts' {
        @(Get-NativeTextLabels) -contains 'Showing 2 of 2 hosts'
    }
    Set-WatchHostSearch $eastQuery
    $null = Wait-Until 'the East-only search is restored' {
        @(Get-NativeTextLabels) -contains 'Showing 1 of 2 hosts'
    }
    Invoke-RolloutButton $eastHistory -ScrollFrom $watchSearch
    $null = Wait-Until 'both host histories are plotted against the active shared limits' {
        $labels = @(Get-NativeTextLabels)
        ($labels -contains 'Watch host history comparison') -and
            ($labels -contains $targetTitle) -and
            ($labels -contains "Before policy $dot comparison-policy.json") -and
            ($labels -contains "After policy $dot comparison-policy.json") -and
            (@($labels -eq "Policy limit $dot +0.010").Count -eq 2) -and
            (Find-Element 'Before 1 min load change by watch round') -and
            (Find-Element 'After 1 min load change by watch round')
    }
    Select-NativeComboItem 'Compared watch history round' 'Round 2' -Close
    $null = Wait-Until 'selecting a round distinguishes a missing Before round from a measured After breach' {
        $labels = @(Get-NativeTextLabels)
        ($labels -contains "Before $dot Round 2 was not recorded") -and
            (@($labels -like "After $dot Round 2 $dot * $dot Exceeded").Count -eq 1)
    }
    Select-NativeComboItem 'Watch history alignment' 'Elapsed time' -Close
    $null = Wait-Until 'elapsed alignment retains the selected After round without inventing a Before round' {
        $labels = @(Get-NativeTextLabels)
        ($labels -contains "Before $dot No round at this elapsed time") -and
            (@($labels -like "After $dot Round 2 $dot * $dot Exceeded").Count -eq 1) -and
            (Find-Element 'Before 1 min load change by elapsed time') -and
            (Find-Element 'After 1 min load change by elapsed time') -and
            !(Find-Element 'Inspect Before round 2')
    }
    Select-NativeComboItem 'Compared watch history metric' 'RAM used' -Close
    Invoke-RolloutButton 'Inspect After round 2' -Scroll
    $selectionPattern = [System.Windows.Automation.SelectionPattern]::Pattern
    $comboType = [System.Windows.Automation.ControlType]::ComboBox
    $null = Wait-Until 'the selected After reading opens its exact round with the shared policy' {
        $combo = Find-Element 'Rechecked Health watch round' $comboType
        if ($combo) {
            $selection = $combo.GetCurrentPattern($selectionPattern).Current.GetSelection()
            $labels = @(Get-NativeTextLabels)
            $selection.Count -eq 1 -and $selection[0].Current.Name -ceq "Round 2 $dot Exceeded" -and
                ($labels -contains "Checked policy $dot comparison-policy.json") -and ($labels -contains $targetTitle)
        }
    }
    Invoke-RolloutButton 'Back to saved watch'
    $null = Wait-Until 'the original After round keeps its own saved verdict' {
        $combo = Find-Element 'Saved Health watch round' $comboType
        if ($combo) {
            $selection = $combo.GetCurrentPattern($selectionPattern).Current.GetSelection()
            $selection.Count -eq 1 -and $selection[0].Current.Name -ceq "Round 2 $dot Passed"
        }
    }
    Invoke-RolloutButton 'Back to host history comparison'
    $null = Wait-Until 'returning restores the metric and elapsed-time selection' {
        $labels = @(Get-NativeTextLabels)
        ($labels -contains "Before $dot No round at this elapsed time") -and
            (@($labels -like "After $dot Round 2 $dot * $dot Exceeded").Count -eq 1) -and
            (Find-Element 'After RAM used change by elapsed time')
    }
    Select-NativeComboItem 'Compared watch history metric' '1 min load' -Close
    Select-NativeComboItem 'Compared watch history time' '0 s' -Close
    $null = Wait-Until 'time zero selects the first recorded round on both sides' {
        $labels = @(Get-NativeTextLabels)
        (@($labels -like "Before $dot Round 1 $dot *").Count -eq 1) -and
            (@($labels -like "After $dot Round 1 $dot * $dot Exceeded").Count -eq 1)
    }
    Select-NativeComboItem 'Watch history alignment' 'Round number' -Close
    Select-NativeComboItem 'Compared watch history metric' 'RAM used' -Close
    $null = Wait-Until 'the same metric selector updates both plots' {
        (Find-Element 'Before RAM used change by watch round') -and
            (Find-Element 'After RAM used change by watch round') -and
            (@(@(Get-NativeTextLabels) -eq 'No policy limit for this metric').Count -eq 2)
    }
    Invoke-RolloutButton "Save host comparison as JSON$ellipsis"
    $dialog = Wait-OwnedDialog 'Save SSH group Health watch host comparison'
    Set-ExportFixtureName $dialog 'ssh-group-health-watch-host-comparison.json'
    $null = Wait-Until 'save the host history comparison JSON' { [FixtureDialog]::ClickButton($dialog, 1) }
    $hostHistoryJson = Join-Path $State 'ssh-group-health-watch-host-comparison.json'
    $null = Wait-Until 'the host history report is written' { [IO.File]::Exists($hostHistoryJson) }
    $rendered = [IO.File]::ReadAllText($hostHistoryJson) | ConvertFrom-Json
    if ($rendered.endpoint -cne $eastAddress -or $rendered.shared_policy.name -cne 'comparison-policy.json' -or
        $rendered.before.rounds.Count -ne 1 -or $rendered.after.rounds.Count -ne 2 -or
        $rendered.after.rounds[1].host.outcome -cne 'exceeded' -or
        $rendered.after.rounds[1].recorded_outcome -cne 'passed') {
        throw 'The Windows export lost a watch, its active policy, or its recorded verdict'
    }
    Invoke-RolloutButton 'Back to watch comparison'
    $null = Wait-Until 'the host search, breach filter, and shared verdicts survive the history review' {
        $labels = @(Get-NativeTextLabels)
        $filter = Find-Element $evidenceFilter $comboType
        $search = Find-Element 'Find watch comparison hosts' ([System.Windows.Automation.ControlType]::Edit)
        if (!$filter) { return }
        $selectedEvidenceFilter = $filter.GetCurrentPattern($selectionPattern).Current.GetSelection()
        ($labels -contains "Shared policy $dot comparison-policy.json $dot 1 min load 0.010") -and
            ($labels -contains 'Showing 1 of 2 hosts') -and
            $search -and ($search.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value -ceq $eastQuery) -and
            $selectedEvidenceFilter.Count -eq 1 -and
            $selectedEvidenceFilter[0].Current.Name -ceq 'Breaches in both watches'
    }
    Invoke-RolloutButton "Inspect After breach in round 1 for $targetTitle" -ScrollFrom $watchSearch
    $null = Wait-Until 'the breach selects its rechecked round and host' {
        $labels = @(Get-NativeTextLabels)
        $combo = Find-Element 'Rechecked Health watch round' ([System.Windows.Automation.ControlType]::ComboBox)
        if ($combo) {
            $selection = $combo.GetCurrentPattern([System.Windows.Automation.SelectionPattern]::Pattern).Current.GetSelection()
            $selection.Count -eq 1 -and $selection[0].Current.Name -ceq "Round 1 $dot Exceeded" -and
                ($labels -contains "Checked policy $dot comparison-policy.json") -and
                ($labels -contains "Policy result $dot Exceeded") -and ($labels -contains $targetTitle)
        }
    }
    Invoke-RolloutButton "Show watch history for $targetTitle" -Scroll
    $null = Wait-Until 'the host history retains both verdicts under the shared policy' {
        $labels = @(Get-NativeTextLabels)
        ($labels -contains 'SSH Health watch host history') -and
            ($labels -contains $targetTitle) -and
            ($labels -contains "Policy $dot comparison-policy.json") -and
            ($labels -contains '2 of 2 rounds recorded') -and
            ($labels -contains "Policy limit $dot +0.010") -and
            (Find-Element '1 min load change by watch round') -and
            (@($labels -like "Round 1 $dot * $dot Exceeded").Count -eq 1) -and
            (@($labels -like "Round 2 $dot * $dot Exceeded").Count -eq 1) -and
            (@($labels -like "CPU * $dot RAM * used $dot 1 min load *").Count -ge 2)
    }
    Select-NativeComboItem 'SSH Health history metric' 'RAM used' -Close
    $null = Wait-Until 'the chart switches to RAM and drops the load policy limit' {
        (Find-Element 'RAM used change by watch round') -and
            (@(Get-NativeTextLabels) -contains 'No policy limit for this metric')
    }
    Invoke-RolloutButton 'Back to watch round'
    $null = Wait-Until 'leaving the host history keeps the current rechecked round' {
        $combo = Find-Element 'Rechecked Health watch round' ([System.Windows.Automation.ControlType]::ComboBox)
        if ($combo) {
            $selection = $combo.GetCurrentPattern([System.Windows.Automation.SelectionPattern]::Pattern).Current.GetSelection()
            $selection.Count -eq 1 -and $selection[0].Current.Name -ceq "Round 1 $dot Exceeded"
        }
    }
    Invoke-RolloutButton "Show watch history for $targetTitle" -Scroll
    Invoke-RolloutButton 'Inspect watch round 2' -Scroll
    $null = Wait-Until 'selecting a history row opens its host in the matching rechecked round' {
        $combo = Find-Element 'Rechecked Health watch round' ([System.Windows.Automation.ControlType]::ComboBox)
        if ($combo) {
            $selection = $combo.GetCurrentPattern([System.Windows.Automation.SelectionPattern]::Pattern).Current.GetSelection()
            $selection.Count -eq 1 -and $selection[0].Current.Name -ceq "Round 2 $dot Exceeded" -and
                (@(Get-NativeTextLabels) -contains $targetTitle)
        }
    }
    Invoke-RolloutButton 'Back to saved watch'
    $null = Wait-Until 'the recorded watch still passes at the same round' {
        $labels = @(Get-NativeTextLabels)
        ($labels -contains "Policy $dot Fixture load policy") -and
            ($labels -contains "Overall result $dot Passed")
    }
    Invoke-RolloutButton "Show watch history for $targetTitle" -Scroll
    $null = Wait-Until 'the same history shows the recorded verdicts after leaving the recheck' {
        $labels = @(Get-NativeTextLabels)
        ($labels -contains "Policy $dot Fixture load policy") -and
            ($labels -contains "Policy limit $dot +0.125") -and
            (Find-Element '1 min load change by watch round') -and
            (@($labels -like "Round 1 $dot * $dot Passed").Count -eq 1) -and
            (@($labels -like "Round 2 $dot * $dot Passed").Count -eq 1)
    }
    Invoke-RolloutButton 'Back to watch round'
    Invoke-RolloutButton 'Back to watch comparison'
    $comparisonArchive = Join-Path $State 'ssh-group-health-watch-comparison.json'
    $sharedArchive = Join-Path $State 'shared-policy-comparison.json'
    Invoke-NativeMenuAction 'Export watch comparison' "Save watch comparison$ellipsis"
    $dialog = Wait-OwnedDialog 'Save SSH group Health watch comparison'
    Set-ExportFixtureName $dialog ([IO.Path]::GetFileName($comparisonArchive))
    $null = Wait-Until 'save the comparison with a shared policy' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'the shared policy comparison archive is written' { [IO.File]::Exists($comparisonArchive) }
    [IO.File]::Move($comparisonArchive, $sharedArchive)
    $sharedBundle = [IO.File]::ReadAllText($sharedArchive) | ConvertFrom-Json
    if ($sharedBundle.schema_version -ne 2 -or $sharedBundle.shared_policy.name -cne 'comparison-policy.json' -or
        $sharedBundle.shared_policy.limits.load_increase_thousandths -ne 10 -or
        $sharedBundle.before.watch.policy -cne 'Fixture load policy' -or
        $sharedBundle.after.watch.policy -cne 'Fixture load policy') {
        throw 'Saving the shared policy comparison did not preserve the selected and recorded policies'
    }
    $cliHostHistoryJson = Join-Path $State 'cli-host-history-comparison.json'
    $null = & $Cli compare-ssh-group-health-watches $sharedArchive --host $eastAddress --output-file $cliHostHistoryJson
    if ($LASTEXITCODE -ne 0 -or
        [IO.File]::ReadAllText($cliHostHistoryJson) -cne [IO.File]::ReadAllText($hostHistoryJson)) {
        throw 'Windows and CLI exported different histories for the same comparison and host'
    }
    Invoke-RolloutButton 'Swap Before and After watches'
    $null = Wait-Until 'swapping reassesses the repeat gate and keeps the shared policy and host filter' {
        $labels = @(Get-NativeTextLabels)
        (@($labels -like "Before $dot *2 of 2 rounds $dot Repeated watch").Count -eq 1) -and
            (@($labels -like "After $dot *1 of 2 rounds $dot moved-retained-watch.json").Count -eq 1) -and
            ($labels -like "Repeat gate $dot Inconclusive*After contains rounds at or before the end of Before*") -and
            ($labels -contains "Shared policy $dot comparison-policy.json $dot 1 min load 0.010") -and
            ($labels -contains 'Showing 1 of 2 hosts')
    }
    Invoke-RolloutButton 'Use recorded policies'
    $null = Wait-Until 'restoring recorded policies keeps the swapped order' {
        $labels = @(Get-NativeTextLabels)
        (@($labels -like "Before $dot *2 of 2 rounds $dot Repeated watch").Count -eq 1) -and
            ($labels -contains 'Showing 0 of 2 hosts') -and
            !(Find-Element 'Use recorded policies' ([System.Windows.Automation.ControlType]::Button))
    }
    Invoke-RolloutButton 'Swap Before and After watches'
    $null = Wait-Until 'restore both recorded policies and the current filter' {
        $labels = @(Get-NativeTextLabels)
        ($labels -contains "Repeat gate $dot Passed") -and ($labels -contains 'Showing 0 of 2 hosts')
    }
    Select-NativeComboItem $evidenceFilter 'No observed breach' -Close
    $null = Wait-Until 'no observed breach can include a host from an incomplete watch' {
        $labels = @(Get-NativeTextLabels)
        ($labels -contains 'Showing 1 of 2 hosts') -and
            (@($labels -like "Before $dot *1 of 2 rounds*").Count -eq 1)
    }
    Select-NativeComboItem $evidenceFilter 'All hosts' -Close
    Invoke-RolloutButton 'Inspect Before watch'
    $null = Wait-Until 'inspect the original round without its source file' {
        (Find-Element 'Saved Health watch round' ([System.Windows.Automation.ControlType]::ComboBox)) -and
            (@(Get-NativeTextLabels) -contains "Before watch $dot moved-retained-watch.json")
    }
    Invoke-RolloutButton "Check with another policy$ellipsis"
    $candidatePath = Join-Path $State 'recheck-policy.json'
    $null = & $Cli save-ssh-group-health-policy --max-load-increase 0.200 --output-file $candidatePath
    if ($LASTEXITCODE -ne 0) { throw 'Could not create a fixture recheck policy' }
    Invoke-RolloutButton "Open policy$ellipsis" -Scroll
    $dialog = Wait-OwnedDialog 'Open SSH group Health policy'
    Enter-OpenDialogPath $dialog $candidatePath
    $null = Wait-Until 'load the saved recheck limits' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'the chosen policy is ready to check' {
        @(Get-NativeTextLabels) -contains "Limits from $dot recheck-policy.json"
    }
    Invoke-RolloutButton 'Check recorded rounds' -Scroll
    $null = Wait-Until 'a looser policy cannot fill in missing rounds' {
        @(Get-NativeTextLabels) -contains "Recheck $dot Inconclusive $dot 1 of 2 rounds $dot The recorded watch is missing requested rounds"
    }
    Invoke-RolloutButton 'Back to saved watch'
    $null = Wait-Until 'return to the recorded Before policy' {
        $labels = @(Get-NativeTextLabels)
        ($labels -contains "Policy $dot Fixture load policy") -and
            ($labels -contains "Before watch $dot moved-retained-watch.json")
    }
    Invoke-RolloutButton 'Back to watch comparison'
    Invoke-RolloutButton 'Inspect After watch'
    Select-NativeComboItem 'Saved Health watch round' "Round 1 $dot Passed" -Close
    Invoke-RolloutButton "Check with another policy$ellipsis"
    $limit = Wait-Until 'the recheck limit input is available' {
        Find-Element 'One-minute load increase limit' ([System.Windows.Automation.ControlType]::Edit)
    }
    $limit.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('0.010')
    Invoke-RolloutButton 'Check recorded rounds' -Scroll
    $null = Wait-Until 'a tighter policy reports the first recorded breach' {
        $labels = @(Get-NativeTextLabels)
        ($labels -contains "Recheck $dot Exceeded $dot 2 of 2 rounds $dot First breach in round 1") -and
            ($labels -contains "Policy result $dot Exceeded")
    }
    Select-NativeComboItem 'Rechecked Health watch round' "Round 2 $dot Exceeded" -Close
    Invoke-RolloutButton "Save recheck report$ellipsis" -Scroll
    $dialog = Wait-OwnedDialog 'Save SSH group Health watch recheck'
    $recheckFile = Join-Path $State 'ssh-group-health-watch-recheck.json'
    Set-ExportFixtureName $dialog ([IO.Path]::GetFileName($recheckFile))
    $null = Wait-Until 'save the native recheck report' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'the native recheck report is written' { [IO.File]::Exists($recheckFile) }
    $recheck = [IO.File]::ReadAllText($recheckFile) | ConvertFrom-Json
    if ($recheck.first_breach_round -ne 1 -or $recheck.watch.policy -cne 'Fixture load policy' -or
        $recheck.watch.outcome -cne 'passed' -or $recheck.policy.limits.load_increase_thousandths -ne 10 -or
        ($recheck.rounds.report.outcome -join ',') -cne 'exceeded,exceeded') {
        throw 'The native recheck did not preserve the recorded policy and both recalculated verdicts'
    }
    Invoke-RolloutButton "Repeat with this policy$ellipsis" -Scroll
    $null = Wait-Until 'the roster review shows the edited policy before starting' {
        $labels = @(Get-NativeTextLabels)
        ($labels -contains 'Repeat with revised policy') -and
            ($labels -contains "Policy $dot Edited limits") -and
            ($labels -contains "Limits $dot 1 min load 0.010")
    }
    Invoke-RolloutButton 'Close watch review'
    $null = Wait-Until 'canceling the repeat restores the checked round' {
        $combo = Find-Element 'Rechecked Health watch round' ([System.Windows.Automation.ControlType]::ComboBox)
        if ($combo) {
            $selection = $combo.GetCurrentPattern([System.Windows.Automation.SelectionPattern]::Pattern).Current.GetSelection()
            $selection.Count -eq 1 -and $selection[0].Current.Name -ceq "Round 2 $dot Exceeded"
        }
    }
    Invoke-RolloutButton 'Back to saved watch' -Scroll
    $null = Wait-Until 'the recorded After round remains selected' {
        $combo = Find-Element 'Saved Health watch round' ([System.Windows.Automation.ControlType]::ComboBox)
        if ($combo) {
            $selection = $combo.GetCurrentPattern([System.Windows.Automation.SelectionPattern]::Pattern).Current.GetSelection()
            $selection.Count -eq 1 -and $selection[0].Current.Name -ceq "Round 1 $dot Passed"
        }
    }
    Invoke-RolloutButton 'Back to watch comparison'
    Invoke-NativeMenuAction 'Export watch comparison' "Save watch comparison$ellipsis"
    $dialog = Wait-OwnedDialog 'Save SSH group Health watch comparison'
    Set-ExportFixtureName $dialog ([IO.Path]::GetFileName($comparisonArchive))
    $null = Wait-Until 'save the comparison archive' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'the comparison archive is written' { [IO.File]::Exists($comparisonArchive) }
    $comparison = [IO.File]::ReadAllText($comparisonArchive) | ConvertFrom-Json
    if ($comparison.before.rounds.Count -ne 1 -or $comparison.after.rounds.Count -ne 2 -or
        $comparison.before.watch.baseline_sha256 -cne $comparison.after.watch.baseline_sha256 -or
        $comparison.after.watch.timeout_seconds -ne 8) {
        throw 'The comparison archive did not contain both watches with their expected inputs'
    }
    $extracted = Join-Path $State 'extracted-original-watch.json'
    $null = & $Cli extract-ssh-group-health-watch $comparisonArchive --side before --output-file $extracted
    if ($LASTEXITCODE -ne 0 -or [IO.File]::ReadAllText($extracted).Trim() -cne $originalWatchBytes.Trim()) {
        throw 'The comparison archive did not preserve the original watch JSON'
    }
    Invoke-RolloutButton 'Back to repeated watch'
    [IO.File]::Move($heldOriginal, $movedWatch)
    Invoke-RolloutButton "Save watch$ellipsis"
    $dialog = Wait-OwnedDialog 'Save SSH group Health watch'
    $nativeArchive = Join-Path $State 'ssh-group-health-watch.json'
    Set-ExportFixtureName $dialog ([IO.Path]::GetFileName($nativeArchive))
    $null = Wait-Until 'save the repeated Windows watch' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'the Windows repeat evidence is written' { [IO.File]::Exists($nativeArchive) }
    $native = [IO.File]::ReadAllText($nativeArchive) | ConvertFrom-Json
    if ($native.rounds.Count -ne 2 -or $native.watch.outcome -cne 'passed' -or
        $native.watch.samples_requested -ne 2 -or $native.watch.baseline_sha256 -cne $check.baseline_sha256 -or
        $native.watch.interval_seconds -ne 12 -or $native.watch.timeout_seconds -ne 8 -or
        $native.watch.policy -cne 'Fixture load policy' -or $native.watch.limits.load_increase_thousandths -ne 125 -or
        [IO.File]::ReadAllText($movedWatch) -cne $originalWatchBytes) {
        throw 'The Windows repeat did not preserve the archived schedule, inputs or original evidence'
    }
    Invoke-RolloutButton 'Back to host group'
    $null = Wait-Until 'return to the matched roster with its retained rollout policy' {
        $after = (Control (@('get-ssh-group-roster') + $scope)).roster
        $after.counts.checked_shown -eq 2 -and !$after.filter.query -and
            ($after.hosts.pane_id -join ',') -ceq ($opened.members.pane_id -join ',') -and
            (@(Get-NativeTextLabels) -contains "Rollout policy $dot Fixture load policy")
    }

    $strictPolicyPath = Join-Path $State 'revised-watch-policy.json'
    $null = & $Cli save-ssh-group-health-policy --max-load-increase 0.010 --output-file $strictPolicyPath
    if ($LASTEXITCODE -ne 0) { throw 'Could not save a revised Health watch policy' }
    $archivePreviewArgs = @('watch-live-ssh-group-health','--window',$owner,'--repeat-watch',$sharedArchive,
        '--side','after','--open-group','--dry-run','--profile','West backup')
    $recordedPreview = & $Cli --pid $app.Id @archivePreviewArgs | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0 -or !$recordedPreview.launchable -or
        $recordedPreview.policy.name -cne 'Fixture load policy' -or
        $recordedPreview.policy.limits.load_increase_thousandths -ne 125) {
        throw 'Repeating a comparison side did not default to its recorded limits'
    }
    $overridePreview = & $Cli --pid $app.Id @archivePreviewArgs --repeat-policy $strictPolicyPath | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0 -or !$overridePreview.launchable -or
        $overridePreview.policy.name -cne 'revised-watch-policy.json' -or
        $overridePreview.policy.limits.load_increase_thousandths -ne 10) {
        throw 'A repeat policy file did not override the selected watch policy'
    }
    $revisedArchive = Join-Path $State 'revised-watch-comparison.json'
    $revised = @(& $Cli --pid $app.Id @retryArgs $sharedArchive --side after --use-shared-policy --comparison-file $revisedArchive |
        ForEach-Object { ConvertFrom-Json $_ })
    if ($LASTEXITCODE -ne 2 -or ($revised.type -join ',') -cne 'sample,finished' -or
        $revised[-1].samples_completed -ne 1 -or $revised[-1].samples_requested -ne 2) {
        throw 'Repeating the archived After watch did not breach on its first round or keep the archived schedule'
    }
    $revisedEvidence = [IO.File]::ReadAllText($revisedArchive) | ConvertFrom-Json
    if ($revisedEvidence.schema_version -ne 2 -or $revisedEvidence.shared_policy.name -cne 'comparison-policy.json' -or
        $revisedEvidence.shared_policy.limits.load_increase_thousandths -ne 10 -or
        $revisedEvidence.before.watch.limits.load_increase_thousandths -ne 125 -or
        $revisedEvidence.after.watch.policy -cne 'comparison-policy.json' -or
        $revisedEvidence.after.watch.limits.load_increase_thousandths -ne 10 -or
        $revisedEvidence.after.watch.baseline_sha256 -cne $check.baseline_sha256 -or
        $revisedEvidence.after.watch.interval_seconds -ne 12 -or $revisedEvidence.after.watch.timeout_seconds -ne 8) {
        throw 'The revised CLI repeat changed inputs other than its policy'
    }
    $selectedOriginal = Join-Path $State 'selected-after-watch.json'
    $retainedOriginal = Join-Path $State 'repeated-comparison-before.json'
    $null = & $Cli extract-ssh-group-health-watch $sharedArchive --side after --output-file $selectedOriginal
    if ($LASTEXITCODE -ne 0) { throw 'Could not extract the selected After watch' }
    $null = & $Cli extract-ssh-group-health-watch $revisedArchive --side before --output-file $retainedOriginal
    if ($LASTEXITCODE -ne 0 -or [IO.File]::ReadAllText($selectedOriginal) -cne [IO.File]::ReadAllText($retainedOriginal)) {
        throw 'The revised comparison did not preserve the exact After watch as its Before evidence'
    }
    $common = & $Cli compare-ssh-group-health-watches $revisedArchive --max-load-increase 0.125 --require-passing-repeat |
        ConvertFrom-Json
    if ($LASTEXITCODE -ne 1 -or $common.limits_match -or
        $common.before.policy_recheck.outcome -cne 'passed' -or
        $common.after.watch.outcome -cne 'exceeded' -or
        $common.after.policy_recheck.reason -cne 'missing_rounds' -or
        ($common.repeat_gate.issues -join ',') -cne 'after_incomplete') {
        throw 'The shared policy did not distinguish the recorded breach from the incomplete recheck'
    }

    $null = Control @('open-diagnostic','--window',$owner,'--kind','group-health-watch-comparison','--file',$revisedArchive)
    Invoke-RolloutButton 'Use recorded policies'
    $null = Wait-Until 'the reopened archive switches to both recorded policies' {
        !(Find-Element 'Use recorded policies' ([System.Windows.Automation.ControlType]::Button))
    }
    Invoke-RolloutButton $eastHistory -ScrollFrom $watchSearch
    $null = Wait-Until 'history from the archive preserves a different recorded limit for each side' {
        $labels = @(Get-NativeTextLabels)
        ($labels -contains "Before policy $dot Fixture load policy") -and
            ($labels -contains "After policy $dot comparison-policy.json") -and
            ($labels -contains "Policy limit $dot +0.125") -and
            ($labels -contains "Policy limit $dot +0.010")
    }
    Invoke-RolloutButton 'Back to watch comparison'

    $null = Control @('open-diagnostic','--window',$owner,'--kind','group-health-watch-comparison','--file',$sharedArchive)
    $null = Wait-Until 'restore the shared policy from the comparison archive' {
        $labels = @(Get-NativeTextLabels)
        ($labels -contains "Shared policy $dot comparison-policy.json $dot 1 min load 0.010") -and
            ($labels -contains "Repeat gate $dot Exceeded")
    }
    Invoke-RolloutButton 'Use recorded policies'
    $null = Wait-Until 'reconstruct the recorded verdicts from the same archive' {
        $labels = @(Get-NativeTextLabels)
        ($labels -contains "Repeat gate $dot Passed") -and
            ($labels -notcontains "Shared policy $dot comparison-policy.json $dot 1 min load 0.010")
    }
    Invoke-Button (Get-ScrollableMenuAction 'Repeat watch' "Repeat Before watch$ellipsis")
    $null = Wait-Until 'the Before repeat review uses its recorded policy' {
        $labels = @(Get-NativeTextLabels)
        ($labels -contains 'Review repeated watch') -and
            ($labels -contains "Before watch $dot moved-retained-watch.json") -and
            ($labels -contains "Policy $dot Fixture load policy") -and
            ($labels -contains "Limits $dot 1 min load 0.125")
    }
    Invoke-RolloutButton "Open new watch group$ellipsis"
    $null = Wait-Until 'the Before repeat can review profiles for its archived roster' {
        @(Get-NativeTextLabels) -contains 'Review local SSH profiles for 2 watch hosts.'
    }
    Invoke-RolloutButton 'Back to repeat review' -Scroll
    Invoke-RolloutButton 'Close watch review'
    $null = Wait-Until 'closing the repeat review preserves the recorded comparison' {
        @(Get-NativeTextLabels) -contains "Repeat gate $dot Passed"
    }
    $null = Control @('open-diagnostic','--window',$owner,'--kind','group-health-watch-comparison','--file',$sharedArchive)
    $null = Wait-Until 'reopen the shared comparison for a repeat' {
        @(Get-NativeTextLabels) -contains "Shared policy $dot comparison-policy.json $dot 1 min load 0.010"
    }
    Invoke-Button (Get-ScrollableMenuAction 'Repeat watch' "Repeat After watch$ellipsis")
    $null = Wait-Until 'the After repeat review uses the active shared policy' {
        $labels = @(Get-NativeTextLabels)
        ($labels -contains "After watch $dot Repeated watch") -and
            ($labels -contains "Policy $dot comparison-policy.json") -and
            ($labels -contains "Limits $dot 1 min load 0.010") -and
            ($labels -contains "2 rounds $dot 12 s between rounds $dot 8 s round timeout")
    }
    [IO.File]::Move($sharedArchive, (Join-Path $State 'moved-shared-policy-comparison.json'))
    Invoke-RolloutButton 'Start repeated watch'
    $null = Wait-Until 'the comparison repeat runs under the shared limits' {
        $labels = @(Get-NativeTextLabels)
        ($labels -contains "Watch finished $dot 1 of 2 rounds $dot Exceeded") -and
            ($labels -contains "Policy $dot comparison-policy.json")
    }
    Invoke-RolloutButton "Compare with original$ellipsis"
    $null = Wait-Until 'the new comparison keeps the shared policy and the selected source' {
        $labels = @(Get-NativeTextLabels)
        ($labels -contains "Shared policy $dot comparison-policy.json $dot 1 min load 0.010") -and
            ($labels -contains "Repeat gate $dot Exceeded") -and
            (@($labels -like "Before $dot *2 of 2 rounds $dot Repeated watch").Count -eq 1)
    }
    [IO.File]::Move($comparisonArchive, (Join-Path $State 'recorded-policy-comparison.json'))
    Invoke-NativeMenuAction 'Export watch comparison' "Save watch comparison$ellipsis"
    $dialog = Wait-OwnedDialog 'Save SSH group Health watch comparison'
    Set-ExportFixtureName $dialog ([IO.Path]::GetFileName($comparisonArchive))
    $null = Wait-Until 'save the new shared policy comparison' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'the new shared policy comparison is written' { [IO.File]::Exists($comparisonArchive) }
    $savedDirect = [IO.File]::ReadAllText($comparisonArchive) | ConvertFrom-Json
    $directBefore = Join-Path $State 'direct-comparison-before.json'
    $null = & $Cli extract-ssh-group-health-watch $comparisonArchive --side before --output-file $directBefore
    if ($LASTEXITCODE -ne 0 -or $savedDirect.schema_version -ne 2 -or
        $savedDirect.shared_policy.name -cne 'comparison-policy.json' -or
        [IO.File]::ReadAllText($directBefore) -cne [IO.File]::ReadAllText($selectedOriginal)) {
        throw 'The saved comparison lost the shared policy or changed the selected After evidence'
    }
    Invoke-RolloutButton 'Back to repeated watch'
    Invoke-RolloutButton 'Back to host group'

    $null = Control @('open-diagnostic','--window',$owner,'--kind','group-health-watch','--file',$nativeArchive)
    Invoke-RolloutButton "Check with another policy$ellipsis"
    Invoke-RolloutButton "Open policy$ellipsis" -Scroll
    $dialog = Wait-OwnedDialog 'Open SSH group Health policy'
    Enter-OpenDialogPath $dialog $strictPolicyPath
    $null = Wait-Until 'open the revised repeat policy' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'show the revised repeat policy' {
        @(Get-NativeTextLabels) -contains "Limits from $dot revised-watch-policy.json"
    }
    Invoke-RolloutButton 'Check recorded rounds' -Scroll
    Invoke-RolloutButton "Repeat with this policy$ellipsis" -Scroll
    Invoke-RolloutButton 'Start repeated watch' -Scroll
    $null = Wait-Until 'the Windows repeat uses the checked policy' {
        $labels = @(Get-NativeTextLabels)
        ($labels -contains "Watch finished $dot 1 of 2 rounds $dot Exceeded") -and
            ($labels -contains "Policy $dot revised-watch-policy.json")
    }
    Invoke-RolloutButton 'Back to host group'
    $null = Wait-Until 'the revised repeat leaves the retained rollout policy intact' {
        @(Get-NativeTextLabels) -contains "Rollout policy $dot Fixture load policy"
    }

    $null = Control @('open-diagnostic','--window',$owner,'--kind','group-health-watch','--file',$singleWatch)
    Invoke-RolloutButton "Repeat watch$ellipsis"
    $null = Wait-Until 'the repeat preview uses the observed roster and proposes unchecking West' {
        @(Get-NativeTextLabels) -contains "Select 1 watch host $dot Uncheck 1."
    }
    if ((Control (@('get-ssh-group-roster') + $scope)).roster.counts.checked_shown -ne 2) {
        throw 'Reviewing a scoped repeat unchecked a host before approval'
    }
    Invoke-RolloutButton 'Match roster and repeat'
    $null = Wait-Until 'the observed one-host watch completes against the original two-host baseline' {
        @(Get-NativeTextLabels) -contains "Watch finished $dot 2 of 2 rounds $dot Inconclusive"
    }
    Invoke-RolloutButton 'Back to host group'
    $null = Wait-Until 'West remains a member and only East is checked' {
        $after = (Control (@('get-ssh-group-roster') + $scope)).roster
        $checked = @($after.hosts | Where-Object checked)
        $after.hosts.Count -eq 2 -and $checked.Count -eq 1 -and $checked[0].address -ceq $eastAddress -and
            !$after.filter.query -and (@(Get-NativeTextLabels) -contains "Rollout policy $dot Fixture load policy")
    }

    Close-FixtureApp $app
    $app = Start-Process -FilePath $Gui -ArgumentList $launch -WindowStyle Hidden -PassThru `
        -RedirectStandardError (Join-Path $State 'reopened-gui.log')
    $window = Wait-InputWindow
    $null = Wait-Until 'the restarted control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $demo = (Control @('list')).sessions | Where-Object active
    $owner = "$($demo.window_id)"
    $gate = [IO.File]::ReadAllText((Join-Path $State 'East-gate'))
    $eastTrace = [IO.File]::ReadAllText((Join-Path $State 'East-trace'))
    $beforeLaunch = Read-RolloutTrace $eastTrace
    Open-WatchProfileReview $owner $singleWatch
    $null = Wait-Until 'only the East profile is offered for the archived roster' {
        $labels = @(Get-NativeTextLabels)
        ($labels -contains 'Review local SSH profiles for 1 watch host.') -and
            ($labels -contains "$eastAddress $dot East")
    }

    $changed = $originalCatalog | ConvertFrom-Json
    $changed.profiles.East | Add-Member -NotePropertyName host_key_alias -NotePropertyValue 'changed-after-review' -Force
    [IO.File]::WriteAllText($profiles, ($changed | ConvertTo-Json -Depth 20))
    Invoke-RolloutButton 'Open group and repeat'
    $null = Wait-Until 'the changed profile invalidates the watch launch' {
        @(Get-NativeTextLabels) -like '*Matching SSH profiles changed*'
    }
    if (((Control @('list-ssh-groups')).windows | Where-Object window_id -eq $owner).groups.Count -ne 0 -or
        @((Control @('list')).sessions).Count -ne 1) {
        throw 'A stale profile review opened a group or an SSH session'
    }
    [IO.File]::WriteAllText($profiles, $originalCatalog)
    Invoke-RolloutButton 'Refresh local profiles'

    [IO.File]::WriteAllBytes($gate, @())
    Invoke-RolloutButton 'Open group and repeat'
    $null = Wait-Until 'the queued watch waits on the SSH shell' {
        @(Get-NativeTextLabels) -contains 'Waiting for SSH connections before starting the archived Health watch.'
    }
    $canceled = ((Control @('list-ssh-groups')).windows | Where-Object window_id -eq $owner).groups
    $cancelScope = @('--window',$owner,'--tab',"$($canceled.tab_id)")
    $canceledRoster = (Control (@('get-ssh-group-roster') + $cancelScope)).roster
    if ($canceledRoster.hosts.Count -ne 1 -or $canceledRoster.hosts[0].address -cne $eastAddress) {
        throw 'Opening the archived watch group included a host that the watch did not sample'
    }
    Invoke-RolloutButton 'Cancel queued watch'
    [IO.File]::Delete($gate)
    $null = Control @('wait-ssh-connected','--pane',"$($canceledRoster.hosts[0].pane_id)",'--timeout','15')
    if ((Read-RolloutTrace $eastTrace) -cne $beforeLaunch) {
        throw 'The canceled queued watch sent probes'
    }

    [IO.File]::WriteAllBytes($gate, @())
    Open-WatchProfileReview $owner $singleWatch
    Invoke-RolloutButton 'Open group and repeat'
    $null = Wait-Until 'the fresh group waits before opening Health channels' {
        @(Get-NativeTextLabels) -contains 'Waiting for SSH connections before starting the archived Health watch.'
    }
    $running = ((Control @('list-ssh-groups')).windows | Where-Object window_id -eq $owner).groups |
        Where-Object tab_id -ne $canceled.tab_id
    if (!$running -or (Read-RolloutTrace $eastTrace) -cne $beforeLaunch) {
        throw 'The archived watch sampled before its SSH connection was ready'
    }
    $null = Control @('focus-pane','--pane',"$($demo.id)")
    [IO.File]::Delete($gate)
    $initialProbes = [regex]::Matches($beforeLaunch, '(?m)^probe ').Count
    $null = Wait-Until 'both rounds run while the demo pane remains active' {
        [regex]::Matches((Read-RolloutTrace $eastTrace), '(?m)^probe ').Count -eq ($initialProbes + 4)
    }
    if (((Control @('list')).sessions | Where-Object active).id -ne $demo.id) {
        throw 'The queued watch stole the active tab when the SSH connection became ready'
    }
    $groupTab = Wait-Until 'the restarted watch group tab' {
        Find-Element $running.label ([System.Windows.Automation.ControlType]::TabItem)
    }
    $groupTab.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern).Select()
    $null = Wait-Until 'the restarted watch finishes against the archived baseline' {
        @(Get-NativeTextLabels) -contains "Watch finished $dot 2 of 2 rounds $dot Inconclusive"
    }

    $null = Control @('focus-pane','--pane',"$($demo.id)")
    $freshArgs = @('watch-live-ssh-group-health','--window',$owner,'--repeat-watch',$singleWatch,'--open-group')
    $groupsBeforeCli = ((Control @('list-ssh-groups')).windows | Where-Object window_id -eq $owner).groups.Count
    $previewOutput = Join-Path $State 'dry-run-comparison.json'
    $plan = & $Cli --pid $app.Id @freshArgs --dry-run --repeat-policy $strictPolicyPath --comparison-file $previewOutput | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0 -or $plan.type -cne 'group_plan' -or !$plan.launchable -or
        [IO.File]::Exists($previewOutput) -or
        $plan.policy.name -cne 'revised-watch-policy.json' -or $plan.policy.limits.load_increase_thousandths -ne 10 -or
        $plan.hosts.Count -ne 1 -or $plan.hosts[0].endpoint -cne $eastAddress -or $plan.hosts[0].profile -cne 'East') {
        throw 'The CLI preview did not match the sampled East host to its local profile'
    }
    $rejectedError = Join-Path $State 'rejected-open-watch.stderr'
    $rejectedArgs = @('--pid',"$($app.Id)") + $freshArgs + @('--evidence-file',$singleWatch)
    $rejected = Start-Process -FilePath $Cli -ArgumentList ($rejectedArgs | ForEach-Object { '"' + $_ + '"' }) `
        -WindowStyle Hidden -PassThru -Wait -RedirectStandardError $rejectedError
    if ($rejected.ExitCode -ne 1 -or
        ([IO.File]::ReadAllText($rejectedError) | ConvertFrom-Json).error -notlike '*evidence destination already exists*' -or
        ((Control @('list-ssh-groups')).windows | Where-Object window_id -eq $owner).groups.Count -ne $groupsBeforeCli) {
        throw 'A CLI preview or a rejected evidence path opened an SSH group'
    }

    [IO.File]::WriteAllBytes($gate, @())
    $beforeCli = Read-RolloutTrace $eastTrace
    $connectFailure = Join-Path $State 'cli-connection-timeout.json'
    $timedOut = @(& $Cli --pid $app.Id @freshArgs --connect-timeout 1 --comparison-file $connectFailure |
        ForEach-Object { ConvertFrom-Json $_ })
    if ($LASTEXITCODE -ne 1 -or ($timedOut.type -join ',') -cne 'group_opened,finished' -or
        $timedOut[-1].samples_completed -ne 0 -or $timedOut[-1].reason -cne 'snapshot_failed' -or
        $timedOut[-1].comparison_path -cne $connectFailure -or $timedOut[-1].evidence_path -or
        $timedOut[-1].error -notlike '*Timed out waiting for all SSH Health connections*' -or
        (Read-RolloutTrace $eastTrace) -cne $beforeCli) {
        throw "The CLI connection timeout sent probes or lost its group details: $($timedOut | ConvertTo-Json -Depth 8 -Compress)"
    }
    $timeoutComparison = [IO.File]::ReadAllText($connectFailure) | ConvertFrom-Json
    if ($timeoutComparison.before.watch.baseline_sha256 -cne $check.baseline_sha256 -or
        $timeoutComparison.after.watch.status -cne 'failed' -or $timeoutComparison.after.rounds.Count -ne 0 -or
        $timeoutComparison.after.watch.timeout_seconds -ne 8) {
        throw 'The connection timeout comparison did not preserve the original and zero-round repeat'
    }
    [IO.File]::Delete($gate)
    $null = Control @('wait-ssh-connected','--pane',"$($timedOut[0].members[0].pane_id)",'--timeout','15')

    [IO.File]::WriteAllBytes($gate, @())
    $cliEvidence = Join-Path $State 'cli-fresh-watch.json'
    $cliComparison = Join-Path $State 'cli-fresh-watch-comparison.json'
    $cliStart = [Diagnostics.ProcessStartInfo]::new($Cli)
    $cliArgs = @('--pid',"$($app.Id)",'watch-live-ssh-group-health','--window',$owner,
        '--repeat-watch',$connectFailure,'--side','before','--open-group','--profile','East',
        '--connect-timeout','8','--evidence-file',$cliEvidence,'--comparison-file',$cliComparison)
    $cliStart.Arguments = ($cliArgs | ForEach-Object { '"' + $_ + '"' }) -join ' '
    $cliStart.UseShellExecute = $false
    $cliStart.CreateNoWindow = $true
    $cliStart.RedirectStandardOutput = $true
    $cliStart.RedirectStandardError = $true
    $cliRepeat = [Diagnostics.Process]::Start($cliStart)
    $cliError = $cliRepeat.StandardError.ReadToEndAsync()
    $firstLine = $cliRepeat.StandardOutput.ReadLineAsync()
    $null = Wait-Until 'the CLI announces its new group while the shell is held' { $firstLine.IsCompleted }
    if (!$firstLine.Result) { throw "The CLI did not announce the new group: $($cliError.Result)" }
    $fresh = $firstLine.Result | ConvertFrom-Json
    if ($fresh.type -cne 'group_opened' -or !$fresh.tab_id -or $fresh.members.Count -ne 1 -or
        $fresh.members[0].profile -cne 'East' -or $fresh.members[0].endpoint -cne $eastAddress -or
        (Read-RolloutTrace $eastTrace) -cne $beforeCli) {
        throw 'The CLI opened unexpected SSH panes or probed before the connection was ready'
    }
    $remaining = $cliRepeat.StandardOutput.ReadToEndAsync()
    $relocated = Join-Path $State 'relocated-fresh-watch-comparison.json'
    [IO.File]::Move($connectFailure, $relocated)
    [IO.File]::Delete($gate)
    if (!$cliRepeat.WaitForExit(25000)) { throw 'The fresh CLI watch did not complete' }
    $results = @($remaining.Result -split '\r?\n' | Where-Object { $_ } | ForEach-Object { ConvertFrom-Json $_ })
    $freshArchive = [IO.File]::ReadAllText($cliEvidence) | ConvertFrom-Json
    if ($cliRepeat.ExitCode -ne 1 -or ($results.type -join ',') -cne 'sample,sample,finished' -or
        $results[-1].reason -cne 'all_samples' -or $results[-1].outcome -cne 'inconclusive' -or
        $results[-1].comparison_path -cne $cliComparison -or
        $freshArchive.watch.baseline_sha256 -cne $check.baseline_sha256 -or
        $freshArchive.watch.timeout_seconds -ne 8 -or $freshArchive.watch.interval_seconds -ne 1 -or
        ((Control @('list')).sessions | Where-Object active).id -ne $demo.id) {
        throw "The fresh CLI repeat lost its archived inputs, completion, or focus: $($cliError.Result)"
    }
    $freshBefore = Join-Path $State 'fresh-group-comparison-before.json'
    $null = & $Cli extract-ssh-group-health-watch $cliComparison --side before --output-file $freshBefore
    if ($LASTEXITCODE -ne 0 -or
        [IO.File]::ReadAllText($freshBefore).Trim() -cne [IO.File]::ReadAllText($singleWatch).Trim()) {
        throw 'The fresh-group comparison did not preserve the selected Before watch when the archive moved'
    }
} catch {
    $problem = $_
    $labels = try { (@(Get-NativeTextLabels) | Select-Object -First 90) -join ' | ' } catch { '' }
    $historyActions = try {
        $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
        $buttonType = [System.Windows.Automation.PropertyCondition]::new(
            [System.Windows.Automation.AutomationElement]::ControlTypeProperty, [System.Windows.Automation.ControlType]::Button)
        @($root.FindAll([System.Windows.Automation.TreeScope]::Descendants, $buttonType) | ForEach-Object {
            $current = $_.Current
            if ($current.Name -like '*history*') { "$($current.Name) [enabled=$($current.IsEnabled), offscreen=$($current.IsOffscreen)]" }
        }) -join ' | '
    } catch { '' }
    throw "$problem at $($problem.ScriptStackTrace). Labels: $labels. History actions: $historyActions"
} finally {
    if ($gate -and [IO.File]::Exists($gate)) { [IO.File]::Delete($gate) }
    if ($cliRepeat) { Close-FixtureApp $cliRepeat }
    if ($watch) { Close-FixtureApp $watch }
    Close-FixtureApp $app
}
