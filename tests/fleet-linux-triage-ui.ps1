[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')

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

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),
    '--profile','"Palette PowerShell"') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
$oldNativePreference = $PSNativeCommandUseErrorActionPreference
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
    [IO.File]::WriteAllText((Join-Path $relocatedBatch 'host-03.json'), ($thirdReport | ConvertTo-Json -Depth 12))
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

    [IO.File]::Move($firstReport, "$firstReport.moved")
    Invoke-Button (Find-Element "Open report for $($endpoints[0])" $button)
    $null = Wait-Until 'a missing report shows an error and leaves the other batch rows accessible' {
        $available = Find-Element "Open report for $thirdEndpoint" $button
        $reports = @(Get-NativeTextLabels)
        ($reports -like 'Locating the Linux triage report beside its summary*') -and
            (Test-SavedBatchRows $endpoints $failureText) -and $available -and $available.Current.IsEnabled
    }
    Invoke-Button (Find-Element "Open report for $thirdEndpoint" $button)
    $null = Wait-Until 'the third report still opens after the missing sibling error' $thirdReportOpened
    $sessions = @(Sessions)
    if ($sessions.Count -ne 1 -or $sessions[0].id -ne $local -or !$sessions[0].active) {
        throw 'Collecting or opening fleet evidence changed the active PowerShell pane'
    }
} finally {
    $PSNativeCommandUseErrorActionPreference = $oldNativePreference
    Close-FixtureApp $app
}
