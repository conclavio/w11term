[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
$ErrorActionPreference = 'Stop'
# The CLI writes UTF-8 JSON. Windows PowerShell otherwise decodes the tab
# label using the console code page before comparing it with the WinUI name.
[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
. (Join-Path $PSScriptRoot 'support/native-ui.ps1')
Add-Type -Path (Join-Path $PSScriptRoot 'support/save-dialog.cs')
$env:W11TERM_DATA_DIR = Join-Path $State 'data'
$env:W11TERM_SETTINGS_PATH = Join-Path $State 'appearance.json'
$env:W11TERM_SFTP_PICKER_SMOKE_DIR = Join-Path $State 'picker'
$guiEvidence = Join-Path $env:W11TERM_SFTP_PICKER_SMOKE_DIR 'gui evidence'
$null = [IO.Directory]::CreateDirectory($guiEvidence)
$profiles = Join-Path $State 'profiles.json'
$launch = @('--profiles',('"' + $profiles + '"'),'--demo','--cols','95','--rows','32')
$app = Start-Process -FilePath $Gui -ArgumentList $launch -WindowStyle Hidden -PassThru `
    -RedirectStandardError (Join-Path $State 'gui.log')
function Choose-DeploymentFile([string]$ButtonName, [string]$DialogTitle, [string]$Path) {
    $dialog = Open-VerifiedPicker $ButtonName $DialogTitle -Visible -Ready {
        $root = Find-Element 'Deployment remote folder' ([System.Windows.Automation.ControlType]::Edit) -Visible
        $root -and $root.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value -ceq '/deployment'
    }
    # Let Shell finish applying filename suggestions before posting one click.
    # The picker can expand a short TEMP path such as RUNNER~1 on hosted Windows.
    try {
        $null = Wait-Until "accept '$Path'" {
            (Find-OwnedDialog $DialogTitle) -eq $dialog -and
                [FixtureDialog]::ConfirmDialogFilename($dialog, $Path) -and
                [FixtureDialog]::ClickButton($dialog, 1)
        }
        $null = Wait-Until "the roster shows the selected file '$Path'" {
            !(Find-OwnedDialog $DialogTitle) -and (Test-DeploymentFileLabel '' $Path)
        }
    } catch {
        $windows = [FixtureDialog]::DescribeWindows($app.Id)
        throw "$_ Windows $windows. Review labels $((Get-NativeTextLabels) -join ' | ')"
    }
}
function Open-DeploymentComparison([string]$Before, [string]$After) {
    Run-PaletteAfterDialog "Compare deployment evidence$ellipsis"
    foreach ($choice in @(@('before', $Before), @('after', $After))) {
        $dialog = Wait-OwnedDialog "Choose $($choice[0]) deployment evidence ZIP"
        Enter-OpenDialogPath $dialog $choice[1]
        $null = Wait-Until "open the $($choice[0]) deployment archive" { [FixtureDialog]::ClickButton($dialog, 1) }
    }
}
function Choose-EarlierDeployment([string]$Path) {
    Invoke-Button (Get-NativeMenuAction 'Evidence output' "Choose earlier deployment ZIP$ellipsis")
    $dialog = Wait-OwnedDialog 'Choose before deployment evidence ZIP'
    Enter-OpenDialogPath $dialog $Path
    $null = Wait-Until 'accept the earlier rollout archive' { [FixtureDialog]::ClickButton($dialog, 1) }
    Wait-EarlierDeployment $Path
}
function Open-DeploymentSettingsPackage([string]$Path) {
    Invoke-Button (Get-NativeMenuAction 'Deployment settings' "Restore settings package$ellipsis")
    $dialog = Wait-OwnedDialog 'Open deployment settings package'
    Enter-OpenDialogPath $dialog $Path
    $null = Wait-Until 'open the deployment settings package' { [FixtureDialog]::ClickButton($dialog, 1) }
    Wait-OwnedDialog 'Choose a parent folder for restored deployment settings'
}
function Open-ReviewedCandidateRestore([string]$Action) {
    $scroll = @{ scroll = $null }
    Invoke-Button (Wait-Until 'choose the verified candidate directly from the comparison' {
        $restore = Find-Element $Action $button
        if ($restore -and !$restore.Current.IsOffscreen) { return $restore }
        Move-NativeControlIntoView $restore $scroll
    })
    Wait-OwnedDialog 'Choose a parent folder for restored deployment settings'
}
function Wait-EarlierDeployment([string]$Path) {
    try {
        $null = Wait-Until 'display the selected earlier run' {
            Test-DeploymentFileLabel 'Earlier run  ' $Path
        }
    } catch {
        throw "$_ Expected $Path. Review labels $((Get-NativeTextLabels) -join ' | ')"
    }
}
function Test-DeploymentFileLabel([string]$Prefix, [string]$Path) {
    foreach ($label in (Get-NativeTextLabels) -like "$Prefix*") {
        if ([FixtureDialog]::SameFile($Path, $label.Substring($Prefix.Length))) { return $true }
    }
    return $false
}
function Get-DeploymentZipHash([string]$Path) {
    $hasher = [Security.Cryptography.SHA256]::Create()
    try {
        [BitConverter]::ToString($hasher.ComputeHash([IO.File]::ReadAllBytes($Path))).Replace('-', '').ToLowerInvariant()
    } finally { $hasher.Dispose() }
}
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'the fixture control pipe' {
        Test-Path -LiteralPath (Get-ControlManifestPath $app.Id)
    }
    $initial = (Control @('list')).sessions | Where-Object active
    if (!$initial -or !$initial.window_id) { throw 'The initial terminal pane has no window ID' }
    $owner = "$($initial.window_id)"
    $foreground = [FixtureMessages]::GetForegroundWindow()
    $discover = @('list-saved-ssh-groups','--window',$owner)
    $saved = Control $discover
    $fleet = $saved.groups | Where-Object name -ceq 'Fleet Ops'
    $broken = $saved.groups | Where-Object name -ceq 'Broken Ops'
    if ($saved.window_id -ne $owner -or ($saved.groups.name -join ',') -cne 'Broken Ops,Fleet Ops' -or
        !$fleet.launchable -or $null -ne $fleet.launch_error -or
        ($fleet.members.profile -join ',') -cne 'West,East' -or @($fleet.members | Where-Object available).Count -ne 2 -or
        $fleet.defaults.login_limit -cne 'one' -or !$fleet.defaults.require_all_ready -or
        $broken.launchable -or $broken.launch_error -notlike '*SSH profile not-in-catalog is unavailable*' -or
        ($broken.members.profile -join ',') -cne 'West,not-in-catalog' -or
        !$broken.members[0].available -or $broken.members[1].available) {
        throw "The CLI catalog lost saved group names, member order, defaults, or availability: $($saved | ConvertTo-Json -Depth 8 -Compress)"
    }

    $updated = [IO.File]::ReadAllText($profiles) | ConvertFrom-Json
    $updated.ssh_host_groups | Add-Member -NotePropertyName 'Late Shift' -NotePropertyValue @('East')
    $updatedText = $updated | ConvertTo-Json -Depth 30
    [IO.File]::WriteAllText($profiles, $updatedText)
    $fresh = (Control $discover).groups | Where-Object name -ceq 'Late Shift'
    if (!$fresh.launchable -or $fresh.members.Count -ne 1 -or $fresh.members[0].profile -cne 'East' -or
        [IO.File]::ReadAllText($profiles) -cne $updatedText -or
        [FixtureMessages]::GetForegroundWindow() -ne $foreground) {
        throw 'Discovery missed a live catalog edit, rewrote the file, or changed the foreground window'
    }
    $openArgs = @('open-ssh-group','--window',$owner,'--name')
    foreach ($failure in @(@('Missing Ops', '*Unknown saved SSH group*'), @('Broken Ops', '*SSH profile not-in-catalog is unavailable*'))) {
        $rejected = & $Cli --pid $app.Id @openArgs $failure[0] | ConvertFrom-Json
        if ($LASTEXITCODE -eq 0 -or $rejected.ok -or $rejected.error -notlike $failure[1]) {
            throw "A failed group launch was not reported: $($rejected | ConvertTo-Json -Compress)"
        }
    }
    $before = (Control @('list-ssh-groups')).windows | Where-Object window_id -eq $owner
    if ($before.groups.Count -ne 0 -or @((Control @('list')).sessions).Count -ne 1) {
        throw 'A failed launch created a tab or partial sessions'
    }

    $opened = Control ($openArgs + @($fleet.name))
    if ($opened.window_id -ne $owner -or !$opened.tab_id -or $opened.name -cne 'Fleet Ops' -or
        ($opened.members.profile -join ',') -cne 'West,East' -or
        @($opened.members.tab_id | Sort-Object -Unique).Count -ne 2 -or
        @($opened.members | Where-Object { !$_.pane_id -or !$_.tab_id -or $_.tab_id -eq $opened.tab_id }).Count) {
        throw "The CLI lost the group or its ordered member IDs: $($opened | ConvertTo-Json -Depth 6 -Compress)"
    }
    $argsForGroup = @('--window',$owner,'--tab',"$($opened.tab_id)")
    $queued = Wait-Until 'the saved login limit holds one SSH pane in the queue' {
        $roster = (Control (@('get-ssh-group-roster') + $argsForGroup)).roster
        if (($roster.hosts.state | Sort-Object) -join ',' -ceq 'connecting,queued') { $roster }
    }
    if ($queued.scope -cne 'group' -or !$queued.require_all_ready -or $queued.counts.checked -ne 2) {
        throw 'The CLI launch lost the saved roster defaults or its selected members'
    }
    foreach ($name in 'West','East') {
        $gate = [IO.File]::ReadAllText((Join-Path $State "$name-gate"))
        Remove-Item -LiteralPath $gate
    }
    $ready = (Control (@('wait-ssh-group-ready') + $argsForGroup + @('--timeout','15'))).roster
    if ($ready.label -cne "SSH group $([char]0xb7) Fleet Ops") {
        throw 'Expected the UTF-8 group label from the CLI before selecting the tab'
    }
    if ($ready.counts.ready_checked_shown -ne 2 -or !$ready.selection_ready -or
        ($ready.hosts.pane_id -join ',') -cne ($opened.members.pane_id -join ',')) {
        throw 'The returned group ID or pane IDs did not resolve to the verified ready roster'
    }

    $west = ($opened.members | Where-Object profile -ceq 'West').pane_id
    $east = ($opened.members | Where-Object profile -ceq 'East').pane_id
    $baseline = Join-Path $State 'fleet baseline.w11folder'
    $policy = Join-Path $State 'fleet policy.json'
    $cliSettings = Join-Path $State 'fleet settings.json'
    $guiSettings = Join-Path $State 'gui deployment settings.json'
    $evidence = Join-Path $State 'fleet evidence'
    $null = Control @('save-sftp-folder-reference','--pane',"$west",'--root','/deployment',
        '--verify-sha256','verify.txt','--output-file',$baseline)
    $null = & $Cli save-sftp-folder-check-policy --require-matching-sha256 verify.txt --output-file $policy
    if ($LASTEXITCODE -ne 0) { throw 'Could not save the fleet policy' }
    $null = & $Cli save-sftp-deployment-settings --reference-file $baseline --policy $policy --current-root /deployment --timeout 15 --output-file $cliSettings
    if ($LASTEXITCODE -ne 0) { throw 'Could not save deployment settings from the CLI' }
    $null = [IO.Directory]::CreateDirectory($evidence)
    $batchArgs = @('check-sftp-deployments','--reference-file',$baseline,'--policy',$policy,
        '--current-root','/deployment','--timeout','15') + $argsForGroup
    $settingsArgs = @('check-sftp-deployments','--settings',$cliSettings) + $argsForGroup
    $batch = & $Cli --pid $app.Id @settingsArgs --report-directory $evidence | ConvertFrom-Json
    $rows = $batch.result.targets
    if ($LASTEXITCODE -ne 2 -or !$batch.ok -or $batch.result.status -cne 'exceeded' -or
        $batch.result.roster.window_id -ne $owner -or $batch.result.roster.tab_id -ne $opened.tab_id -or
        $batch.result.roster.label -cne $ready.label -or
        ($rows.pane -join ',') -cne "$west,$east" -or
        ($rows.check.status -join ',') -cne 'passed,exceeded') {
        throw "The fleet check lost the selected roster, member order, or policy outcomes: $($batch | ConvertTo-Json -Depth 12 -Compress)"
    }
    foreach ($row in $rows) {
        if (!$row.requested_generation -or $row.current.connection_generation -ne $row.requested_generation -or
            ![IO.File]::Exists((Join-Path $evidence "pane-$($row.pane).json"))) {
            throw 'The fleet check should pin each SSH connection and save its evidence'
        }
    }
    if (((Control @('list')).sessions | Where-Object active).id -ne $initial.id -or
        [FixtureMessages]::GetForegroundWindow() -ne $foreground) {
        throw 'The fleet check changed the active tab or foreground window'
    }

    $directPackage = Join-Path $State 'direct input.w11rollout'
    $packed = & $Cli bundle-sftp-deployment-settings $cliSettings --output-file $directPackage | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0 -or !$packed.ok -or !$packed.result.check.ready) {
        throw 'Could not package the deployment inputs for direct execution'
    }
    $singleFromPackage = & $Cli --pid $app.Id check-sftp-deployment --settings-package $directPackage --current-pane $west | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0 -or !$singleFromPackage.ok -or
        $singleFromPackage.result.check.status -cne 'passed' -or
        $singleFromPackage.result.current.path -cne '/deployment') {
        throw 'The single-pane deployment check should run directly from the package'
    }
    $panesFromPackage = & $Cli --pid $app.Id check-sftp-deployments --settings-package $directPackage `
        --current-pane $east --current-pane $west | ConvertFrom-Json
    if ($LASTEXITCODE -ne 2 -or !$panesFromPackage.ok -or
        ($panesFromPackage.result.targets.pane -join ',') -cne "$east,$west" -or
        ($panesFromPackage.result.targets.check.status -join ',') -cne 'exceeded,passed') {
        throw 'The explicit-pane deployment batch should use the package and preserve pane order'
    }
    $bundlePath = Join-Path $State 'deployment evidence.zip'
    $missingPane = 900001
    $bundleArgs = @('check-sftp-deployments','--settings',$cliSettings,
        '--current-pane',"$missingPane",'--current-pane',"$west",'--current-pane',"$east",
        '--evidence-bundle',$bundlePath)
    $bundled = & $Cli --pid $app.Id @bundleArgs | ConvertFrom-Json
    if ($LASTEXITCODE -ne 2 -or !$bundled.ok -or $bundled.result.evidence_bundle -cne $bundlePath -or
        $bundled.result.evidence_bundle_error -or @($bundled.result.targets | Where-Object report_path).Count) {
        throw "The bundled check should publish one ZIP without returning temporary report paths: $($bundled | ConvertTo-Json -Depth 12 -Compress)"
    }
    $copiedBundle = Join-Path $State 'copied deployment evidence.zip'
    [IO.File]::Copy($bundlePath, $copiedBundle)
    $summary = & $Cli summarize-sftp-deployment-evidence $copiedBundle | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0 -or $summary.status -cne 'exceeded' -or
        ($summary.targets.pane -join ',') -cne "$missingPane,$west,$east" -or
        !$summary.targets[0].error -or $null -ne $summary.targets[0].report -or
        ($summary.targets[1..2].check.status -join ',') -cne 'passed,exceeded' -or
        $summary.reference.PSObject.Properties.Name -contains 'file') {
        throw 'The portable evidence must retain target order, unavailable panes, and verified outcomes'
    }
    $originalReport = Join-Path $evidence "pane-$east.json"
    $extracted = Join-Path $State 'extracted East deployment.json'
    $null = & $Cli extract-sftp-deployment-report $copiedBundle --pane $east --output-file $extracted
    if ($LASTEXITCODE -ne 0) { throw 'Could not extract the verified deployment report' }
    $replayed = & $Cli check-sftp-folder-comparison $extracted | ConvertFrom-Json
    $replayExit = $LASTEXITCODE
    $original = [IO.File]::ReadAllText($originalReport) | ConvertFrom-Json
    $copy = [IO.File]::ReadAllText($extracted) | ConvertFrom-Json
    $recorded = $summary.targets[2].report.sha256
    $sha256 = [Security.Cryptography.SHA256]::Create()
    try { $actual = [BitConverter]::ToString($sha256.ComputeHash([IO.File]::ReadAllBytes($extracted))).Replace('-', '').ToLowerInvariant() }
    finally { $sha256.Dispose() }
    if ($replayExit -ne 2 -or $replayed.status -cne 'exceeded' -or $recorded -cne $actual -or
        $copy.current.ssh_destination -cne $original.current.ssh_destination) {
        throw 'The extracted report must match its archived digest, destination, and recorded policy'
    }

    $tabItem = [System.Windows.Automation.ControlType]::TabItem
    $edit = [System.Windows.Automation.ControlType]::Edit
    $button = [System.Windows.Automation.ControlType]::Button
    $groupTab = Wait-Until 'Fleet Ops tab' { Find-Element $ready.label $tabItem }
    $groupTab.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern).Select()
    $ellipsis = [char]0x2026
    $dot = ' ' + [char]0xb7 + ' '
    Invoke-Button (Get-NativeMenuAction 'Roster actions' "Check deployments$ellipsis")
    $remote = Wait-Until 'deployment review' { Find-Element 'Deployment remote folder' $edit -Visible }
    $remote.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('/deployment')
    Choose-DeploymentFile "Choose baseline$ellipsis" 'Open saved folder reference' $baseline
    Choose-DeploymentFile "Choose policy$ellipsis" 'Open folder check policy' $policy
    $valuePattern = [System.Windows.Automation.ValuePattern]::Pattern
    $timeout = Wait-Until 'deployment timeout is editable after choosing the policy' {
        $field = Find-Element 'Deployment timeout' $edit -Visible
        if ($field -and $field.Current.IsEnabled) { $field }
    }
    $timeout.GetCurrentPattern($valuePattern).SetValue('27')
    Invoke-Button (Get-NativeMenuAction 'Deployment settings' "Save settings$ellipsis")
    $dialog = Wait-OwnedDialog 'Save deployment check settings'
    Enter-OpenDialogPath $dialog $guiSettings
    $null = Wait-Until 'save the settings file' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'the roster saved deployment settings' { Test-Path -LiteralPath $guiSettings }
    $settings = ([IO.File]::ReadAllText($guiSettings) | ConvertFrom-Json).options
    if ($settings.timeout_seconds -ne 27 -or $settings.current_root -cne '/deployment' -or
        $settings.reference_file -cne 'fleet baseline.w11folder' -or $settings.policy_file -cne 'fleet policy.json') {
        throw 'The GUI should save the reviewed timeout, root, and colocated inputs'
    }
    $fromGui = Control @('check-sftp-deployment','--settings',$guiSettings,'--current-pane',"$west")
    if ($fromGui.check.status -cne 'passed') { throw 'The CLI did not apply the settings saved by the GUI' }
    Invoke-Button (Wait-Until 'return to the roster before loading settings' {
        Find-Element 'Back to host group' $button -Visible
    })
    Invoke-Button (Get-NativeMenuAction 'Roster actions' "Check deployments$ellipsis")
    Invoke-Button (Get-NativeMenuAction 'Deployment settings' "Load settings$ellipsis")
    $dialog = Wait-OwnedDialog 'Open deployment check settings'
    Enter-OpenDialogPath $dialog $cliSettings
    $null = Wait-Until 'load the settings created in the CLI' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'settings populate a fresh review without submitting it' {
        $rootField = Find-Element 'Deployment remote folder' $edit -Visible
        $timeoutField = Find-Element 'Deployment timeout' $edit -Visible
        $run = Find-Element 'Run deployment check' $button -Visible
        $rootField -and $timeoutField -and $run -and $run.Current.IsEnabled -and
            $rootField.GetCurrentPattern($valuePattern).Current.Value -ceq '/deployment' -and
            $timeoutField.GetCurrentPattern($valuePattern).Current.Value -ceq '15' -and
            (Find-Element 'Settings loaded. Review the hosts and inputs before running.') -and
            !(Find-Element 'Deployment policy exceeded')
    }
    Invoke-Button (Get-NativeMenuAction 'Evidence output' "Choose evidence folder$ellipsis")
    $dialog = Wait-OwnedDialog 'Choose a folder for deployment evidence'
    Select-DialogItem $dialog 'gui evidence'
    $null = Wait-Until 'accept the evidence folder' { [FixtureDialog]::ClickButton($dialog, 1) }
    $evidenceFolderLabel = Wait-Until 'show the selected evidence folder' {
        (Get-NativeTextLabels) -like 'Folder *\gui evidence'
    }
    Choose-EarlierDeployment $copiedBundle
    $westRoot = [IO.Path]::GetDirectoryName([IO.File]::ReadAllText((Join-Path $State 'West-gate')))
    $eastRoot = [IO.Path]::GetDirectoryName([IO.File]::ReadAllText((Join-Path $State 'East-gate')))
    $deploymentRoots = @($westRoot, $eastRoot)
    try {
        foreach ($fixtureRoot in $deploymentRoots) {
            [IO.File]::Delete((Join-Path $fixtureRoot 'opendir-paused'))
            [IO.File]::WriteAllText((Join-Path $fixtureRoot 'hold-opendir'), '/deployment')
        }
        Invoke-Button (Wait-Until 'deployment review is ready to run' {
            $run = Find-Element 'Run deployment check' $button -Visible
            if ($run -and $run.Current.IsEnabled) { $run }
        })
        $null = Wait-Until 'both deployment scans are paused on the SSH fixture' {
            foreach ($fixtureRoot in $deploymentRoots) {
                $paused = Join-Path $fixtureRoot 'opendir-paused'
                if (![IO.File]::Exists($paused) -or [IO.File]::ReadAllText($paused) -cne '/deployment') {
                    return
                }
            }
            $true
        }
        Invoke-Button (Wait-Until 'cancel the held deployment check' {
            Find-Element 'Cancel check' $button -Visible
        })
        $null = Wait-Until 'cancelling keeps the deployment review and enables retry' {
            $rootField = Find-Element 'Deployment remote folder' $edit -Visible
            $timeoutField = Find-Element 'Deployment timeout' $edit -Visible
            $run = Find-Element 'Run deployment check' $button -Visible
            $rootField -and $rootField.Current.IsEnabled -and $timeoutField -and $timeoutField.Current.IsEnabled -and
                $run -and $run.Current.IsEnabled -and
                (Find-Element 'Deployment check cancelled.') -and
                $rootField.GetCurrentPattern($valuePattern).Current.Value -ceq '/deployment' -and
                $timeoutField.GetCurrentPattern($valuePattern).Current.Value -ceq '15' -and
                (Test-DeploymentFileLabel '' $baseline) -and (Test-DeploymentFileLabel '' $policy) -and
                ((Get-NativeTextLabels) -ccontains $evidenceFolderLabel) -and
                (Test-DeploymentFileLabel 'Earlier run  ' $copiedBundle)
        }
        if (@([IO.Directory]::EnumerateFileSystemEntries($guiEvidence)).Count) {
            throw 'The cancelled deployment check published evidence before finishing its scans'
        }
    } finally {
        foreach ($fixtureRoot in $deploymentRoots) {
            [IO.File]::Delete((Join-Path $fixtureRoot 'hold-opendir'))
        }
    }
    $unresolvedGate = "Regression gate  Inconclusive${dot}Verified pairs  2${dot}Regressions  0${dot}Unresolved  1"
    Invoke-Button (Wait-Until 'deployment review is ready to retry after releasing the fixture' {
        $run = Find-Element 'Run deployment check' $button -Visible
        if ($run -and $run.Current.IsEnabled) { $run }
    })
    $null = Wait-Until 'the folder export and comparison settle together' {
        (Find-Element 'Deployment policy exceeded') -and (Find-Element $unresolvedGate)
    }
    $westHost = $ready.hosts | Where-Object pane_id -eq $west
    $eastHost = $ready.hosts | Where-Object pane_id -eq $east
    $westLabel = "$($westHost.name)$dot$($westHost.address)${dot}Pane $west"
    $eastLabel = "$($eastHost.name)$dot$($eastHost.address)${dot}Pane $east"
    $null = Wait-Until 'West passed and East exceeded the policy in roster order' {
        $first = Find-Element "$westLabel${dot}Passed" -Visible
        $second = Find-Element "$eastLabel${dot}Policy exceeded" -Visible
        $first -and $second -and $first.Current.BoundingRectangle.Y -lt $second.Current.BoundingRectangle.Y
    }
    foreach ($expected in @(@($west, 0, 'passed'), @($east, 2, 'exceeded'))) {
        $report = Join-Path $guiEvidence "pane-$($expected[0]).json"
        $replay = & $Cli check-sftp-folder-comparison $report | ConvertFrom-Json
        if ($LASTEXITCODE -ne $expected[1] -or $replay.status -cne $expected[2]) {
            throw 'The native check did not save self-contained per-host evidence'
        }
    }
    Invoke-Button (Wait-Until 'the East findings action' {
        Find-Element "Review findings for $eastLabel" $button -Visible
    })
    $null = Wait-Until 'East findings prioritize a mismatch and bound the list' {
        (Find-Element "SHA-256 differs${dot}verify.txt" -Visible) -and
            (Find-Element 'Showing the first 64 findings.')
    }
    Invoke-Button (Wait-Until 'open the recorded evidence from East' {
        Find-Element 'Open saved evidence' $button -Visible
    })
    $null = Wait-Until 'the full evidence opens for the original East destination' {
        (Find-Element 'Close saved report' $button -Visible) -and
            (Find-Element "Current folder  $($eastHost.address)$dot/deployment")
    }
    Invoke-Button (Find-Element 'Close saved report' $button -Visible)
    $null = Wait-Until 'the same host findings remain after closing the full report' {
        !(Find-Element 'Close saved report' $button) -and (Find-Element "SHA-256 differs${dot}verify.txt" -Visible)
    }
    Invoke-Button (Wait-Until 'return to results' {
        Find-Element 'Back to deployment results' $button -Visible
    })
    $guiBundle = Join-Path $State 'native rollout.zip'
    Invoke-Button (Get-NativeMenuAction 'Evidence output' "Choose evidence ZIP$ellipsis")
    $dialog = Wait-OwnedDialog 'Save deployment evidence ZIP'
    Enter-OpenDialogPath $dialog $guiBundle
    $null = Wait-Until 'choose a destination for the ZIP' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'show the ZIP destination for the reviewed run' {
        (Get-NativeTextLabels) -like 'ZIP *\native rollout.zip'
    }
    Invoke-Button (Wait-Until 'run with the ZIP instead of the report folder' {
        $run = Find-Element 'Run deployment check' $button -Visible
        if ($run -and $run.Current.IsEnabled) { $run }
    })
    Invoke-Button (Wait-Until 'the roster ZIP was published' {
        Find-Element 'Open evidence ZIP' $button -Visible
    })
    $null = Wait-Until 'show the same roster and both outcomes in the captured ZIP' {
        (Find-Element $ready.label -Visible) -and
            (Find-Element "Pane $west${dot}Passed" -Visible) -and
            (Find-Element "Pane $east${dot}Policy exceeded" -Visible) -and
            (Find-Element 'Close deployment evidence' $button -Visible)
    }
    Invoke-Button (Find-Element 'Close deployment evidence' $button -Visible)
    $null = Wait-Until 'closing the ZIP restores the live results' {
        !(Find-Element 'Close deployment evidence' $button) -and (Find-Element $unresolvedGate) -and
            (Find-Element "$eastLabel${dot}Policy exceeded" -Visible)
    }
    $verifiedInputs = 'Local inputs verified'
    $inputsAttention = 'Local inputs need attention'
    Invoke-Button (Get-NativeMenuAction 'Deployment settings' 'Verify local inputs')
    Set-NativeExpansion $verifiedInputs $true
    $null = Wait-Until 'local verification reports eligible earlier hosts and preserves the live result' {
        (Find-Element 'Eligible earlier reports  2' -Visible) -and (Find-Element $unresolvedGate)
    }
    Set-NativeExpansion $verifiedInputs $false
    $guiSummary = & $Cli summarize-sftp-deployment-evidence $guiBundle | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0 -or $guiSummary.roster -cne $ready.label -or
        ($guiSummary.targets.check.status -join ',') -cne 'passed,exceeded') {
        throw 'The CLI could not verify evidence written by the roster'
    }
    $recordedPath = Wait-Until 'the rollout ZIP appears in Diagnostics history' {
        $listed = & $Cli list-saved-diagnostics --kind deployment-evidence --path-contains 'native rollout.zip' | ConvertFrom-Json
        if ($LASTEXITCODE -ne 0 -or !$listed.ok) { throw 'Could not read deployment history' }
        $listed.result.entries | Where-Object { [FixtureDialog]::SameFile($guiBundle, $_.paths[0]) } |
            ForEach-Object { $_.paths[0] }
    }
    $historyMenu = "Choose earlier ZIP from Diagnostics$ellipsis"
    $historySearch = 'Search earlier deployment ZIPs'
    Invoke-Button (Get-NativeMenuAction 'Evidence output' $historyMenu)
    $null = Wait-PickerEditor $historySearch 'search earlier deployment evidence'
    Press-Key 27
    $null = Wait-Until 'Escape preserves the selected earlier ZIP and finished results' {
        !(Find-Element $historySearch $edit) -and (Test-DeploymentFileLabel 'Earlier run  ' $copiedBundle) -and
            (Find-Element $unresolvedGate -Visible)
    }
    Invoke-Button (Get-NativeMenuAction 'Evidence output' $historyMenu)
    $earlierSearch = Wait-PickerEditor $historySearch 'find the earlier rollout ZIP in history'
    $earlierSearch.GetCurrentPattern($valuePattern).SetValue('^native\ rollout.zip$')
    Invoke-Button (Wait-Until 'the saved rollout ZIP matches the search' {
        Find-Element "native rollout.zip    Deployment evidence${dot}Recent${dot}$recordedPath" $button -Visible
    })
    Wait-EarlierDeployment $guiBundle
    if ((Find-Element $historySearch $edit) -or (Find-Element $unresolvedGate) -or
        (Get-NativeExpanderElement $verifiedInputs)) {
        throw 'Choosing an earlier ZIP should clear results for the old inputs without starting a new check'
    }
    $guiComparisonSettings = Join-Path $State 'native deployment comparison.json'
    Invoke-Button (Get-NativeMenuAction 'Deployment settings' "Save settings$ellipsis")
    $dialog = Wait-OwnedDialog 'Save deployment check settings'
    Enter-OpenDialogPath $dialog $guiComparisonSettings
    $null = Wait-Until 'save the settings with earlier evidence' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'the settings include the earlier rollout ZIP' { Test-Path -LiteralPath $guiComparisonSettings }
    $savedComparison = [IO.File]::ReadAllText($guiComparisonSettings) | ConvertFrom-Json
    $archiveHash = Get-DeploymentZipHash $guiBundle
    if ($savedComparison.schema_version -ne 3 -or $savedComparison.options.earlier_evidence.path -cne 'native rollout.zip' -or
        $savedComparison.options.earlier_evidence.sha256 -cne $archiveHash) {
        throw 'The native settings should record the earlier ZIP as a relative path and an exact SHA-256'
    }
    $preflight = & $Cli verify-sftp-deployment-settings $guiComparisonSettings | ConvertFrom-Json
    $localCheck = $preflight.result.check
    if ($LASTEXITCODE -ne 0 -or !$preflight.ok -or !$localCheck.ready -or
        $localCheck.baseline.archive_sha256 -cne $guiSummary.reference.archive_sha256 -or
        $localCheck.earlier_comparison.baseline_match -cne 'same' -or
        $localCheck.earlier_comparison.policy_match -cne 'same' -or
        $localCheck.earlier_comparison.eligible_reports -ne 2) {
        throw 'The exported settings should verify with the same deployment inputs before connecting'
    }
    $portableSettings = Join-Path $State 'portable fleet.w11rollout'
    Invoke-Button (Get-NativeMenuAction 'Deployment settings' "Save settings package$ellipsis")
    $dialog = Wait-OwnedDialog 'Save deployment settings package'
    Enter-OpenDialogPath $dialog $portableSettings
    $null = Wait-Until 'save the deployment settings package' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'verified package is available' {
        (Test-Path -LiteralPath $portableSettings) -and (Get-NativeExpanderElement 'Settings package saved')
    }
    $packageEntry = Wait-Until 'saving the package records it in Diagnostics' {
        $packages = & $Cli list-saved-diagnostics --kind deployment-settings-package | ConvertFrom-Json
        if ($LASTEXITCODE -ne 0 -or !$packages.ok) { throw 'Could not read deployment settings packages' }
        $packages.result.entries | Where-Object { [FixtureDialog]::SameFile($portableSettings, $_.paths[0]) }
    }
    $packageName = [IO.Path]::GetFileName($portableSettings)
    $restoreParent = Join-Path $env:W11TERM_SFTP_PICKER_SMOKE_DIR 'imported settings'
    $null = [IO.Directory]::CreateDirectory($restoreParent)
    $restoredFolder = Join-Path $restoreParent 'portable fleet-settings'
    $restoredSettings = Join-Path $restoredFolder 'deployment-settings.json'
    $rootField = Find-Element 'Deployment remote folder' $edit -Visible
    $rootField.GetCurrentPattern($valuePattern).SetValue('/preflight-unmatched')
    Invoke-Button (Get-NativeMenuAction 'Deployment settings' 'Verify local inputs')
    Set-NativeExpansion $inputsAttention $true
    $null = Wait-Until 'preflight flags the folder that has no earlier report' {
        Find-Element 'No eligible earlier reports for this folder and policy' -Visible
    }
    $dialog = Open-DeploymentSettingsPackage $portableSettings
    $null = Wait-Until 'cancel choosing a settings parent' { [FixtureDialog]::ClickButton($dialog, 2) }
    $null = Wait-Until 'cancelling restore leaves the current draft and preflight in place' {
        $field = Find-Element 'Deployment remote folder' $edit -Visible
        $field -and $field.Current.IsEnabled -and
            $field.GetCurrentPattern($valuePattern).Current.Value -ceq '/preflight-unmatched' -and
            (Get-NativeExpanderElement $inputsAttention) -and !(Test-Path -LiteralPath $restoredFolder)
    }
    $restoreHistoryMenu = "Restore package from Diagnostics$ellipsis"
    $packageSearchLabel = 'Search deployment settings packages'
    Invoke-Button (Get-NativeMenuAction 'Deployment settings' $restoreHistoryMenu)
    $packageSearch = Wait-PickerEditor $packageSearchLabel 'search for packages to restore'
    $packageSearch.GetCurrentPattern($valuePattern).SetValue('.zip$')
    $null = Wait-Until 'the settings package picker excludes rollout evidence ZIPs' {
        Find-Element 'No matching deployment settings packages' -Visible
    }
    Press-Key 27
    $null = Wait-Until 'canceling the history picker preserves the draft and preflight' {
        $field = Find-Element 'Deployment remote folder' $edit -Visible
        !(Find-Element $packageSearchLabel $edit) -and $field -and
            $field.GetCurrentPattern($valuePattern).Current.Value -ceq '/preflight-unmatched' -and
            (Get-NativeExpanderElement $inputsAttention) -and !(Test-Path -LiteralPath $restoredFolder)
    }
    Invoke-Button (Get-NativeMenuAction 'Deployment settings' $restoreHistoryMenu)
    $packageSearch = Wait-PickerEditor $packageSearchLabel 'find the portable package'
    $packageSearch.GetCurrentPattern($valuePattern).SetValue('^portable\ fleet.w11rollout$')
    Invoke-Button (Wait-Until 'select the package from Diagnostics' {
        Find-Element "$packageName    Deployment settings package${dot}Recent${dot}$($packageEntry.paths[0])" $button -Visible
    })
    $dialog = Wait-OwnedDialog 'Choose a parent folder for restored deployment settings'
    Select-DialogItem $dialog 'imported settings'
    $null = Wait-Until 'accept the restore parent folder' { [FixtureDialog]::ClickButton($dialog, 1) }
    $restoredCaption = 'Settings package restored'
    $null = Wait-Until 'the verified package replaces the draft and keeps the two hosts selected' {
        $field = Find-Element 'Deployment remote folder' $edit -Visible
        $field -and $field.GetCurrentPattern($valuePattern).Current.Value -ceq '/deployment' -and
            (Get-NativeExpanderElement $restoredCaption) -and !(Get-NativeExpanderElement $inputsAttention) -and
            (Find-Element "$westLabel${dot}Selected" -Visible) -and (Find-Element "$eastLabel${dot}Selected" -Visible)
    }
    Wait-EarlierDeployment (Join-Path $restoredFolder 'earlier.zip')
    Set-NativeExpansion $restoredCaption $true
    $null = Wait-Until 'restored preflight displays two eligible reports' {
        Find-Element 'Eligible earlier reports  2' -Visible
    }
    Set-NativeExpansion $restoredCaption $false
    $unpacked = & $Cli verify-sftp-deployment-settings $restoredSettings | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0 -or !$unpacked.ok -or !$unpacked.result.check.ready -or
        $unpacked.result.check.earlier_comparison.eligible_reports -ne 2 -or
        $unpacked.result.check.baseline.archive_sha256 -cne $guiSummary.reference.archive_sha256) {
        throw 'Windows restore should write independently verifiable inputs and earlier evidence'
    }
    $otherPolicy = Join-Path $State 'revised fleet policy.json'
    $otherSettings = Join-Path $State 'revised fleet settings.json'
    $revised = [IO.File]::ReadAllText($policy) | ConvertFrom-Json
    $revised.criteria.max_changed_paths += 1
    [IO.File]::WriteAllText($otherPolicy, ($revised | ConvertTo-Json -Depth 10))
    $savedComparison.options.policy_file = [IO.Path]::GetFileName($otherPolicy)
    [IO.File]::WriteAllText($otherSettings, ($savedComparison | ConvertTo-Json -Depth 10))
    $incompatible = & $Cli verify-sftp-deployment-settings $otherSettings | ConvertFrom-Json
    if ($LASTEXITCODE -ne 2 -or !$incompatible.ok -or $incompatible.result.check.ready -or
        $incompatible.result.check.earlier_comparison.policy_match -cne 'different') {
        throw 'Preflight should flag a changed policy before submitting a comparison'
    }
    $restoredArgs = @('check-sftp-deployments','--settings',$restoredSettings) + $argsForGroup
    $sameLive = & $Cli --pid $app.Id @restoredArgs --require-no-regressions | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0 -or !$sameLive.ok -or $sameLive.result.status -cne 'exceeded' -or
        $sameLive.result.comparison.regression_gate.status -cne 'passed' -or
        $sameLive.result.comparison.regression_gate.verified_pairs -ne 2 -or
        @($sameLive.result.targets | Where-Object report_path).Count -or $sameLive.result.evidence_bundle) {
        throw 'A complete live gate should exit 0 on unchanged policy outcomes and keep transient paths private'
    }
    $directZip = Join-Path $State 'direct package evidence.zip'
    $directArgs = @('check-sftp-deployments','--settings-package',$portableSettings) + $argsForGroup
    $temporary = Join-Path $State 'direct package staging'
    $null = [IO.Directory]::CreateDirectory($temporary)
    $originalTemp = $env:TEMP
    $originalTmp = $env:TMP
    try {
        $env:TEMP = $temporary
        $env:TMP = $temporary
        $directLive = & $Cli --pid $app.Id @directArgs --require-no-regressions --evidence-bundle $directZip | ConvertFrom-Json
        if ($LASTEXITCODE -ne 0 -or !$directLive.ok -or $directLive.result.status -cne 'exceeded' -or
            $directLive.result.comparison.regression_gate.status -cne 'passed' -or
            $directLive.result.comparison.regression_gate.verified_pairs -ne 2 -or
            $directLive.result.evidence_bundle -cne $directZip -or
            @($directLive.result.targets | Where-Object report_path).Count -or
            @(Get-ChildItem -LiteralPath $temporary -Force).Count -or
            ![IO.File]::Exists($directZip)) {
            throw 'The packaged roster check should use its earlier ZIP, publish evidence, and remove temporary inputs'
        }
    } finally {
        $env:TEMP = $originalTemp
        $env:TMP = $originalTmp
    }
    $infoLive = & $Cli --pid $app.Id @directArgs --compare-with $copiedBundle | ConvertFrom-Json
    if ($LASTEXITCODE -ne 2 -or !$infoLive.ok -or $infoLive.result.comparison.regression_gate.status -cne 'inconclusive' -or
        $infoLive.result.comparison.regression_gate.unresolved_entries -ne 1) {
        throw 'An explicit earlier ZIP should override the packaged evidence while preserving the informational exit code'
    }
    $singleWithEarlier = & $Cli --pid $app.Id check-sftp-deployment --settings $guiComparisonSettings --current-pane $west | ConvertFrom-Json
    if ($LASTEXITCODE -ne 1 -or $singleWithEarlier.ok -or $singleWithEarlier.error -cnotlike '*Use check-sftp-deployments*') {
        throw 'The single deployment command should reject settings whose comparison it cannot apply'
    }
    $singleFromComparisonPackage = & $Cli --pid $app.Id check-sftp-deployment --settings-package $portableSettings --current-pane $west | ConvertFrom-Json
    if ($LASTEXITCODE -ne 1 -or $singleFromComparisonPackage.ok -or
        $singleFromComparisonPackage.error -cnotlike '*Use check-sftp-deployments*') {
        throw 'The single deployment command should reject a package that includes earlier evidence'
    }
    $cliComparisonSettings = Join-Path $State 'scripted deployment comparison.json'
    $pinnedEarlier = Join-Path $State 'pinned earlier deployment.zip'
    [IO.File]::Copy($guiBundle, $pinnedEarlier)
    $saveGateArgs = @('save-sftp-deployment-settings','--reference-file',$baseline,'--policy',$policy,
        '--current-root','/deployment','--timeout','15','--compare-with',$pinnedEarlier,'--output-file',$cliComparisonSettings)
    $savedFromCli = & $Cli @saveGateArgs | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0 -or $savedFromCli.file -cne $cliComparisonSettings) {
        throw 'The CLI could not save deployment settings with earlier evidence'
    }
    Invoke-Button (Get-NativeMenuAction 'Deployment settings' "Load settings$ellipsis")
    $dialog = Wait-OwnedDialog 'Open deployment check settings'
    Enter-OpenDialogPath $dialog $cliSettings
    $null = Wait-Until 'load the original settings without earlier evidence' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'loading plain settings clears the previous earlier ZIP' {
        (Find-Element 'Settings loaded. Review the hosts and inputs before running.') -and
            !(Test-DeploymentFileLabel 'Earlier run  ' $guiBundle)
    }
    Invoke-Button (Get-NativeMenuAction 'Evidence output' 'Clear evidence destination')
    $null = Wait-Until 'the next run has no evidence destination' {
        Find-Element 'Optional evidence destination' -Visible
    }
    Invoke-Button (Wait-Until 'run again without an evidence destination' {
        $run = Find-Element 'Run deployment check' $button -Visible
        if ($run -and $run.Current.IsEnabled) { $run }
    })
    Invoke-Button (Wait-Until 'West findings are available without exporting evidence' {
        Find-Element "Review findings for $westLabel" $button -Visible
    })
    $null = Wait-Until 'West shows a matching digest without a saved evidence action' {
        (Find-Element "SHA-256 matches${dot}verify.txt" -Visible) -and
            !(Find-Element 'Open saved evidence' $button)
    }
    Invoke-Button (Wait-Until 'return to the unexported results' {
        Find-Element 'Back to deployment results' $button -Visible
    })
    Invoke-Button (Wait-Until 'return to the roster' { Find-Element 'Back to host group' $button -Visible })
    $filter = Wait-Until 'host filter editor' { Find-Element 'Host filter' $edit -Visible }
    $filter.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('West')
    $null = Wait-Until 'only West matches the roster filter' {
        $roster = (Control (@('get-ssh-group-roster') + $argsForGroup)).roster
        $roster.counts.checked -eq 2 -and $roster.counts.ready_checked_shown -eq 1
    }
    $filtered = Control $batchArgs
    if (@($filtered.targets).Count -ne 1 -or $filtered.targets[0].pane -ne $west -or
        $filtered.status -cne 'passed') {
        throw 'A checked host hidden by the roster filter must be excluded from the batch'
    }
    Invoke-Button (Wait-Until 'Deselect shown button' { Find-Element 'Deselect shown' $button -Visible })
    $null = Wait-Until 'only the hidden host is still checked' {
        $roster = (Control (@('get-ssh-group-roster') + $argsForGroup)).roster
        $roster.counts.checked -eq 1 -and $roster.counts.ready_checked_shown -eq 0
    }
    $empty = & $Cli --pid $app.Id @batchArgs | ConvertFrom-Json
    if ($LASTEXITCODE -ne 1 -or $empty.ok -or $empty.error -cnotlike '*No checked, shown SSH hosts*') {
        throw 'The batch should reject a roster with no checked hosts shown'
    }
    $westFile = Join-Path $westRoot 'deployment/verify.txt'
    $eastFile = Join-Path $eastRoot 'deployment/verify.txt'
    $baselineTime = [IO.File]::GetLastWriteTimeUtc($westFile)
    [IO.File]::WriteAllText($westFile, 'new')
    [IO.File]::WriteAllText($eastFile, 'old')
    [IO.File]::SetLastWriteTimeUtc($westFile, $baselineTime)
    [IO.File]::SetLastWriteTimeUtc($eastFile, $baselineTime)
    foreach ($index in 0..65) {
        [IO.File]::Delete((Join-Path $eastRoot ('deployment/extra-{0:00}.txt' -f $index)))
    }

    $filter = Wait-Until 'restore the complete roster filter' { Find-Element 'Host filter' $edit -Visible }
    $filter.GetCurrentPattern($valuePattern).SetValue('')
    $null = Wait-Until 'both hosts are shown again' {
        $roster = (Control (@('get-ssh-group-roster') + $argsForGroup)).roster
        $roster.counts.checked -eq 1 -and $roster.counts.ready_checked_shown -eq 1
    }
    Invoke-Button (Wait-Until 'select both shown hosts' { Find-Element 'Select shown' $button -Visible })
    $null = Wait-Until 'both original hosts are checked and shown' {
        $roster = (Control (@('get-ssh-group-roster') + $argsForGroup)).roster
        $roster.counts.ready_checked_shown -eq 2
    }
    Invoke-Button (Get-NativeMenuAction 'Roster actions' "Check deployments$ellipsis")
    Invoke-Button (Get-NativeMenuAction 'Deployment settings' "Load settings$ellipsis")
    $dialog = Wait-OwnedDialog 'Open deployment check settings'
    Enter-OpenDialogPath $dialog $cliSettings
    $null = Wait-Until 'load settings for the live regression' { [FixtureDialog]::ClickButton($dialog, 1) }
    $invalidEarlier = Join-Path $State 'invalid earlier deployment.zip'
    [IO.File]::WriteAllText($invalidEarlier, 'not a ZIP')
    $invalidDestination = Join-Path $State 'should not capture deployment.zip'
    $invalidCompare = & $Cli --pid $app.Id @settingsArgs --compare-with $invalidEarlier --evidence-bundle $invalidDestination | ConvertFrom-Json
    if ($LASTEXITCODE -ne 1 -or $invalidCompare.ok -or
        $invalidCompare.error -cnotlike '*Opening the earlier deployment evidence*' -or
        (Test-Path -LiteralPath $invalidDestination)) {
        throw 'Invalid earlier evidence should fail before the CLI captures a new bundle'
    }
    Choose-EarlierDeployment $invalidEarlier
    Invoke-Button (Wait-Until 'the reviewed check can validate the selected archive' {
        $run = Find-Element 'Run deployment check' $button -Visible
        if ($run -and $run.Current.IsEnabled) { $run }
    })
    $null = Wait-Until 'reject invalid earlier evidence without publishing a gate' {
        ((Get-NativeTextLabels) -like 'Opening the earlier deployment evidence*') -and
            !(Find-Element 'Review deployment comparison' $button)
    }
    [IO.File]::Copy($copiedBundle, $pinnedEarlier, $true)
    $replacedArgs = @('check-sftp-deployments','--settings',$cliComparisonSettings) + $argsForGroup
    $replaced = & $Cli --pid $app.Id @replacedArgs --require-no-regressions --evidence-bundle $invalidDestination | ConvertFrom-Json
    if ($LASTEXITCODE -ne 1 -or $replaced.ok -or
        $replaced.error -cnotlike '*Earlier deployment evidence SHA-256 differs from the saved settings*' -or
        (Test-Path -LiteralPath $invalidDestination)) {
        throw 'Replacing the saved earlier ZIP with another valid run should stop the CLI gate before capture'
    }
    Invoke-Button (Get-NativeMenuAction 'Deployment settings' "Load settings$ellipsis")
    $dialog = Wait-OwnedDialog 'Open deployment check settings'
    Enter-OpenDialogPath $dialog $cliComparisonSettings
    $null = Wait-Until 'load the live comparison settings saved by the CLI' { [FixtureDialog]::ClickButton($dialog, 1) }
    Wait-EarlierDeployment $pinnedEarlier
    Invoke-Button (Wait-Until 'attempt the gated check with a replacement ZIP' {
        $run = Find-Element 'Run deployment check' $button -Visible
        if ($run -and $run.Current.IsEnabled) { $run }
    })
    $null = Wait-Until 'the native gate rejects the replacement without a comparison' {
        ((Get-NativeTextLabels) -like '*Earlier deployment evidence SHA-256 differs from the saved settings*') -and
            !(Find-Element 'Review deployment comparison' $button)
    }
    [IO.File]::Copy($guiBundle, $pinnedEarlier, $true)
    Invoke-Button (Wait-Until 'check the latest roster against the earlier run' {
        $run = Find-Element 'Run deployment check' $button -Visible
        if ($run -and $run.Current.IsEnabled) { $run }
    })
    $liveGate = "Regression gate  Regressed${dot}Verified pairs  2${dot}Regressions  1${dot}Unresolved  0"
    $null = Wait-Until 'show the live regression without a saved ZIP' {
        (Find-Element $liveGate) -and !(Find-Element 'Open evidence ZIP' $button)
    }
    Invoke-Button (Wait-Until 'open both captured sides from the live comparison' {
        Find-Element 'Review deployment comparison' $button -Visible
    })
    $null = Wait-Until 'identify the two live outcomes and the temporary capture' {
        (Find-Element "Regressed$dot$($westHost.address)") -and
            (Find-Element "Recovered$dot$($eastHost.address)") -and
            (Find-Element "After${dot}Current roster check")
    }
    $nativePair = Join-Path $State 'native live comparison.w11deployment'
    Invoke-Button (Wait-Until 'find the export for the live comparison' {
        Find-Element "Save comparison bundle$ellipsis" $button -Visible
    })
    $dialog = Wait-OwnedDialog 'Save deployment comparison bundle'
    Enter-OpenDialogPath $dialog $nativePair
    $null = Wait-Until 'save both sides of the live comparison' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'the archive exists after export' {
        Test-DeploymentFileLabel 'Saved comparison bundle  ' $nativePair
    }
    Invoke-Button (Wait-Until 'open the captured current West report' {
        Find-Element "Open after deployment report for pane $west" $button
    })
    $null = Wait-Until 'the current report replays the failing policy' {
        (Find-Element "Policy exceeded${dot}fleet policy.json") -and
            (Find-Element "Current folder  $($westHost.address)$dot/deployment")
    }
    Invoke-Button (Wait-Until 'close the live comparison from the report' {
        Find-Element 'Close deployment comparison' $button -Visible
    })
    $null = Wait-Until 'the same live result remains after comparison' {
        !(Find-Element 'Close deployment comparison' $button) -and (Find-Element $liveGate)
    }
    Invoke-Button (Wait-Until 'return to the roster after the live check' {
        Find-Element 'Back to host group' $button -Visible
    })
    $null = Control @('focus-pane','--pane',"$($initial.id)")
    Wait-Focus $initial.id
    $foreground = [FixtureMessages]::GetForegroundWindow()

    $again = Control ($openArgs + @('Fleet Ops'))
    if ($again.tab_id -eq $opened.tab_id -or
        @($again.members | Where-Object { $_.pane_id -in $opened.members.pane_id }).Count) {
        throw 'Opening the same saved group reused an existing group or SSH pane'
    }
    $null = Control @('wait-ssh-group-ready','--window',$owner,'--tab',"$($again.tab_id)",'--timeout','15')
    $sessions = @((Control @('list')).sessions)
    $listed = (Control @('list-ssh-groups')).windows | Where-Object window_id -eq $owner
    if ($sessions.Count -ne 5 -or ($sessions | Where-Object active).id -ne $initial.id -or
        @($sessions | Where-Object window_id -ne $owner).Count -or
        $opened.tab_id -notin $listed.groups.tab_id -or $again.tab_id -notin $listed.groups.tab_id -or
        [FixtureMessages]::GetForegroundWindow() -ne $foreground) {
        throw 'Opening the groups changed the active tab, changed Windows focus, or created panes in another window'
    }

    $afterBundle = Join-Path $State 'later deployment.zip'
    $afterArgs = @('check-sftp-deployments','--settings',$cliComparisonSettings,'--window',$owner,
        '--tab',"$($again.tab_id)",'--evidence-bundle',$afterBundle)
    $after = & $Cli --pid $app.Id @afterArgs --require-no-regressions | ConvertFrom-Json
    if ($LASTEXITCODE -ne 2 -or !$after.ok -or ($after.result.targets.check.status -join ',') -cne 'exceeded,passed' -or
        $after.result.evidence_bundle -cne $afterBundle -or
        $after.result.comparison.regression_gate.status -cne 'regressed' -or
        $after.result.comparison.regression_gate.verified_pairs -ne 2 -or
        $after.result.comparison.regression_gate.regressions -ne 1) {
        throw 'The later roster should record a West regression and an East recovery'
    }
    $laterWest = ($again.members | Where-Object profile -ceq 'West').pane_id
    $laterEast = ($again.members | Where-Object profile -ceq 'East').pane_id
    $partialFolder = Join-Path $State 'partial live reports'
    $null = [IO.Directory]::CreateDirectory($partialFolder)
    $partialArgs = @('check-sftp-deployments','--settings',$cliSettings,'--current-pane',"$laterEast",
        '--compare-with',$guiBundle,'--require-no-regressions','--report-directory',$partialFolder)
    $partialLive = & $Cli --pid $app.Id @partialArgs | ConvertFrom-Json
    if ($LASTEXITCODE -ne 1 -or !$partialLive.ok -or $partialLive.result.status -cne 'passed' -or
        $partialLive.result.comparison.regression_gate.status -cne 'inconclusive' -or
        $partialLive.result.comparison.regression_gate.unresolved_entries -ne 1 -or
        !(Test-Path -LiteralPath $partialLive.result.targets[0].report_path) -or
        $partialLive.result.evidence_bundle) {
        throw 'An incomplete live comparison should exit 1 and retain the explicit per-host report'
    }
    $candidateBaseline = Join-Path $State 'candidate baseline.w11folder'
    foreach ($index in 1..13) {
        $relative = 'artifact-{0:00}[candidate].txt' -f $index
        [IO.File]::WriteAllText((Join-Path $westRoot "deployment/$relative"), 'candidate')
    }
    $null = Control @('save-sftp-folder-reference','--pane',"$laterWest",'--root','/deployment',
        '--verify-sha256','verify.txt','--output-file',$candidateBaseline)
    foreach ($member in @($opened.members) + @($again.members)) {
        $pane = $sessions | Where-Object id -eq $member.pane_id
        if ($pane.tab_id -ne $member.tab_id -or $pane.label -cne $member.profile) {
            throw 'A returned member ID did not match the published terminal tab'
        }
        $null = Control @('close-pane','--pane',"$($member.pane_id)")
    }
    $null = Wait-Until 'the demo is the only pane before opening evidence' {
        $remaining = @((Control @('list')).sessions)
        $remaining.Count -eq 1 -and $remaining[0].id -eq $initial.id
    }
    $packedLive = & $Cli compare-sftp-deployment-evidence --archive $nativePair --require-no-regressions | ConvertFrom-Json
    if ($LASTEXITCODE -ne 2 -or $packedLive.regression_gate.status -cne 'regressed' -or
        @($packedLive.rows | Where-Object change -ceq 'recovered').Count -ne 1) {
        throw 'The archive saved from a live comparison should reproduce the gate after leaving the roster'
    }
    $comparison = & $Cli compare-sftp-deployment-evidence $copiedBundle $afterBundle --changes-only | ConvertFrom-Json
    $regressed = $comparison.rows | Where-Object change -ceq 'regressed'
    $recovered = $comparison.rows | Where-Object change -ceq 'recovered'
    if ($LASTEXITCODE -ne 0 -or $null -ne $comparison.regression_gate -or
        $comparison.baseline_match -cne 'same' -or $comparison.policy_match -cne 'same' -or
        @($comparison.rows).Count -ne 2 -or $regressed.ssh_destination -cne $westHost.address -or
        $regressed.before[0].pane -ne $west -or $regressed.after[0].pane -ne $laterWest -or
        $recovered.ssh_destination -cne $eastHost.address -or
        $recovered.before[0].pane -ne $east -or $recovered.after[0].pane -ne $laterEast -or
        $comparison.unidentified.before[0].pane -ne $missingPane) {
        throw 'The offline comparison must pair verified destinations across pane IDs and keep unknown hosts separate'
    }
    $comparisonText = & $Cli compare-sftp-deployment-evidence $copiedBundle $afterBundle --format text
    if ($LASTEXITCODE -ne 0 -or !($comparisonText -like "Regressed*$($westHost.address)*") -or
        !($comparisonText -like "Recovered*$($eastHost.address)*")) {
        throw 'The text report should identify West and East by their recorded destinations'
    }
    $gatePath = Join-Path $State 'deployment regression gate.json'
    $gateReply = & $Cli compare-sftp-deployment-evidence $copiedBundle $afterBundle --require-no-regressions --output-file $gatePath | ConvertFrom-Json
    $gateExit = $LASTEXITCODE
    $gate = ([IO.File]::ReadAllText($gatePath) | ConvertFrom-Json).regression_gate
    if ($gateExit -ne 2 -or !$gateReply.ok -or $gate.status -cne 'regressed' -or
        $gate.verified_pairs -ne 2 -or $gate.regressions -ne 1 -or $gate.unresolved_entries -ne 1) {
        throw 'A confirmed regression should exit 2 and still write the full report, including unresolved entries'
    }
    $incomplete = & $Cli compare-sftp-deployment-evidence $copiedBundle $guiBundle --changes-only --require-no-regressions --format text
    if ($LASTEXITCODE -ne 1 -or !($incomplete -like 'Regression gate  Inconclusive*Unresolved  1')) {
        throw 'An unidentified pane should leave the comparison gate inconclusive with its output intact'
    }
    $passing = & $Cli compare-sftp-deployment-evidence $guiBundle $guiBundle --changes-only --require-no-regressions | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0 -or $passing.regression_gate.status -cne 'passed' -or
        $passing.regression_gate.verified_pairs -ne 2 -or $passing.rows.Count -ne 0) {
        throw 'Hiding unchanged results should leave their verified pairs in a passing gate'
    }
    Wait-Focus $initial.id
    Run-Palette "Open deployment evidence$ellipsis"
    $dialog = Wait-OwnedDialog 'Open deployment evidence ZIP'
    Enter-OpenDialogPath $dialog $copiedBundle
    $null = Wait-Until 'open the copied ZIP offline' { [FixtureDialog]::ClickButton($dialog, 1) }
    $completed = [DateTimeOffset]::FromUnixTimeSeconds([long]$summary.completed_unix_seconds).ToLocalTime()
    $expectedTime = $completed.ToString('yyyy-MM-dd HH:mm:ss zzz', [Globalization.CultureInfo]::InvariantCulture)
    $null = Wait-Until 'the evidence shows local time and preserves all outcome rows in order' {
        $unavailable = Find-Element "Pane $missingPane${dot}Could not check" -Visible
        $passed = Find-Element "Pane $west${dot}Passed" -Visible
        $exceeded = Find-Element "Pane $east${dot}Policy exceeded" -Visible
        $unavailable -and $passed -and $exceeded -and
            $unavailable.Current.BoundingRectangle.Y -lt $passed.Current.BoundingRectangle.Y -and
            $passed.Current.BoundingRectangle.Y -lt $exceeded.Current.BoundingRectangle.Y -and
            (Find-Element "Completed  $expectedTime") -and
            !(Find-Element "Open deployment report for pane $missingPane" $button)
    }
    Invoke-Button (Wait-Until 'open the captured East report from the ZIP' {
        Find-Element "Open deployment report for pane $east" $button -Visible
    })
    $null = Wait-Until 'East report shows the recorded policy and SSH destination' {
        (Find-Element "Policy exceeded${dot}fleet policy.json") -and
            (Find-Element "Current folder  $($eastHost.address)$dot/deployment")
    }
    Invoke-Button (Wait-Until 'return to saved deployment evidence' {
        Find-Element 'Back to deployment evidence' $button -Visible
    })
    Invoke-Button (Wait-Until 'open the captured West report after returning' {
        Find-Element "Open deployment report for pane $west" $button -Visible
    })
    $null = Wait-Until 'West report replays its own passing policy' {
        (Find-Element "Policy passed${dot}fleet policy.json") -and
            (Find-Element "Current folder  $($westHost.address)$dot/deployment")
    }
    Invoke-Button (Wait-Until 'close the evidence dialog from the report' {
        Find-Element 'Close deployment evidence' $button -Visible
    })
    $null = Wait-Until 'closing the report dismissed its evidence dialog' {
        !(Find-Element 'Close deployment evidence' $button)
    }
    Wait-Focus $initial.id
    Open-DeploymentComparison $copiedBundle $afterBundle
    $null = Wait-Until 'the offline comparison pairs targets and identifies the inputs' {
        (Find-Element "Regressed$dot$($westHost.address)") -and
            (Find-Element "Recovered$dot$($eastHost.address)") -and
            (Find-Element "Before pane $missingPane${dot}Destination unavailable") -and
            (Find-Element "Baseline archive  Same${dot}Policy criteria  Same") -and
            (Find-Element "Regression gate  Regressed${dot}Verified pairs  2${dot}Regressions  1${dot}Unresolved  1") -and
            (Find-Element $expectedTime)
    }
    Invoke-Button (Wait-Until 'open the after report for East' {
        Find-Element "Open after deployment report for pane $laterEast" $button
    })
    $null = Wait-Until 'the after report shows the recovered policy' {
        (Find-Element "Policy passed${dot}fleet policy.json") -and
            (Find-Element "Current folder  $($eastHost.address)$dot/deployment")
    }
    Invoke-Button (Wait-Until 'return to the comparison' {
        Find-Element 'Back to deployment comparison' $button -Visible
    })
    Invoke-Button (Wait-Until 'open the before report for East' {
        Find-Element "Open before deployment report for pane $east" $button
    })
    $null = Wait-Until 'the before report shows the original failed policy' {
        Find-Element "Policy exceeded${dot}fleet policy.json"
    }
    Invoke-Button (Wait-Until 'close the comparison from the captured report' {
        Find-Element 'Close deployment comparison' $button -Visible
    })
    $null = Wait-Until 'closing the report dismissed the deployment comparison' {
        !(Find-Element 'Close deployment comparison' $button)
    }
    Wait-Focus $initial.id
    Open-DeploymentComparison $copiedBundle $copiedBundle
    $changesOnly = Wait-Until 'Changes only hides unchanged targets by default' {
        $toggle = Find-Element 'Changes only' ([System.Windows.Automation.ControlType]::CheckBox) -Visible
        if ($toggle -and (Find-Element "Before pane $missingPane${dot}Destination unavailable") -and
            !(Find-Element "Unchanged$dot$($westHost.address)")) { $toggle }
    }
    $togglePattern = $changesOnly.GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern)
    $togglePattern.Toggle()
    $null = Wait-Until 'turning Changes only off restores unchanged targets' {
        Find-Element "Unchanged$dot$($westHost.address)"
    }
    Invoke-Button (Wait-Until 'close the unchanged comparison' {
        Find-Element 'Close deployment comparison' $button -Visible
    })
    Wait-Focus $initial.id
    $portableBefore = Join-Path $State 'portable before.zip'
    $portableAfter = Join-Path $State 'portable after.zip'
    $portablePair = Join-Path $State 'portable deployment comparison.w11deployment'
    [IO.File]::Copy($copiedBundle, $portableBefore)
    [IO.File]::Copy($afterBundle, $portableAfter)
    $packReply = & $Cli compare-sftp-deployment-evidence $portableBefore $portableAfter --format archive --output-file $portablePair --require-no-regressions | ConvertFrom-Json
    if ($LASTEXITCODE -ne 2 -or !$packReply.ok -or $packReply.result.path -cne $portablePair) {
        throw 'The CLI should retain both reports and the confirmed gate exit when packaging'
    }
    [IO.File]::Move($portableBefore, ($portableBefore + '.moved'))
    [IO.File]::Move($portableAfter, ($portableAfter + '.moved'))
    $restoredBefore = Join-Path $State 'restored before.zip'
    $extract = & $Cli extract-sftp-deployment-run $portablePair --side before --output-file $restoredBefore | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0 -or !$extract.ok -or $extract.result.file -cne $restoredBefore -or
        $extract.result.side -cne 'before' -or
        (Get-DeploymentZipHash $restoredBefore) -cne (Get-DeploymentZipHash ($portableBefore + '.moved'))) {
        throw 'The CLI did not extract the exact Before ZIP from the portable comparison'
    }
    Run-PaletteAfterDialog "Open deployment comparison bundle$ellipsis"
    $dialog = Wait-OwnedDialog 'Open deployment comparison bundle'
    Enter-OpenDialogPath $dialog $portablePair
    $null = Wait-Until 'open the portable comparison without either input path' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'restore the original before and after labels and outcomes' {
        (Find-Element "Before${dot}portable before.zip") -and
            (Find-Element "After${dot}portable after.zip") -and
            (Find-Element "Regressed$dot$($westHost.address)") -and
            (Find-Element "Recovered$dot$($eastHost.address)")
    }
    $restoredAfter = Join-Path $State 'restored after.zip'
    Invoke-Button (Wait-Until 'find the export beside the After run' {
        Find-Element "Save after evidence ZIP$ellipsis" $button -Visible
    })
    $dialog = Wait-OwnedDialog 'Save deployment evidence ZIP'
    Enter-OpenDialogPath $dialog $restoredAfter
    $null = Wait-Until 'save the bundled After ZIP' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'the After ZIP has been exported' {
        Test-DeploymentFileLabel 'Saved evidence ZIP  ' $restoredAfter
    }
    if ((Get-DeploymentZipHash $restoredAfter) -cne (Get-DeploymentZipHash ($portableAfter + '.moved'))) {
        throw 'The GUI did not export the exact After ZIP from the portable comparison'
    }
    $null = Wait-Until 'the exported evidence is available in Diagnostics history' {
        $listed = & $Cli list-saved-diagnostics --kind deployment-evidence --path-contains 'restored after.zip' | ConvertFrom-Json
        if ($LASTEXITCODE -eq 0 -and $listed.ok) {
            $listed.result.entries | Where-Object { [FixtureDialog]::SameFile($restoredAfter, $_.paths[0]) }
        }
    }
    Invoke-Button (Wait-Until 'open the bundled after report for East' {
        Find-Element "Open after deployment report for pane $laterEast" $button
    })
    $null = Wait-Until 'the bundled East report reproduces the original result' {
        (Find-Element "Policy passed${dot}fleet policy.json") -and
            (Find-Element "Current folder  $($eastHost.address)$dot/deployment")
    }
    Invoke-Button (Wait-Until 'close the portable comparison' {
        Find-Element 'Close deployment comparison' $button -Visible
    })
    Wait-Focus $initial.id
    Run-PaletteAfterDialog 'Diagnostics overview'
    $historyEvidence = Join-Path $State 'history opened deployment.zip'
    [IO.File]::Copy($copiedBundle, $historyEvidence)
    Invoke-Button (Wait-Until 'browse for an evidence ZIP from Diagnostics' {
        Find-Element "Open saved diagnostic$ellipsis" $button -Visible
    })
    $dialog = Wait-OwnedDialog 'Open saved diagnostic'
    Enter-OpenDialogPath $dialog $historyEvidence
    $null = Wait-Until 'accept the deployment evidence in the generic chooser' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'the generic chooser routes the deployment ZIP to its viewer' {
        (Find-Element "Pane $missingPane${dot}Could not check") -and
            (Find-Element 'Close deployment evidence' $button -Visible)
    }
    Invoke-Button (Find-Element 'Close deployment evidence' $button -Visible)
    # The history file may already contain this entry while the modal is still
    # closing. Do not invoke controls on the underlying drawer during that time.
    $null = Wait-Until 'return to Diagnostics after viewing the deployment ZIP' {
        !(Find-Element 'Close deployment evidence' $button) -and
            (Find-Element "Open saved diagnostic$ellipsis" $button -Visible)
    }
    $recents = Join-Path $env:W11TERM_DATA_DIR 'recent-diagnostics.json'
    $null = Wait-Until 'the history stores validated files and the before/after pair' {
        $catalog = Read-AtomicFixtureJson $recents
        if (!$catalog) { return }
        ($catalog.entries | Where-Object { $_.kind -ceq 'deployment-evidence' -and
            [FixtureDialog]::SameFile($historyEvidence, $_.paths[0]) }) -and
            ($catalog.entries | Where-Object { $_.kind -ceq 'deployment-comparison-bundle' -and
                [FixtureDialog]::SameFile($portablePair, $_.paths[0]) }) -and
            ($catalog.comparisons | Where-Object { $_.kind -ceq 'deployment-evidence' -and
                [FixtureDialog]::SameFile($copiedBundle, $_.sides[0][0]) -and
                [FixtureDialog]::SameFile($afterBundle, $_.sides[1][0]) })
    }
    $pairName = [IO.Path]::GetFileName($portablePair)
    $pinScroll = @{ scroll = $null }
    Invoke-Button (Get-NativeMenuAction "File actions for $pairName" 'Pin' -Reveal {
        $trigger = Find-Element "File actions for $pairName" $button
        if ($trigger -and $trigger.Current.IsOffscreen) { Move-NativeControlIntoView $trigger $pinScroll }
    })
    $pinnedEntry = Wait-Until 'the bundle is pinned in the saved catalog' {
        $catalog = Read-AtomicFixtureJson $recents
        if (!$catalog) { return }
        $catalog.entries | Where-Object { $_.pinned -and [FixtureDialog]::SameFile($portablePair, $_.paths[0]) }
    }
    $listedPins = & $Cli list-saved-diagnostics --section pinned --kind deployment-comparison-bundle | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0 -or !$listedPins.ok -or $listedPins.result.entries.Count -ne 1 -or
        !$listedPins.result.entries[0].pinned -or
        ![FixtureDialog]::SameFile($portablePair, $listedPins.result.entries[0].paths[0])) {
        throw 'The CLI did not list the pinned bundle from Diagnostics'
    }
    $listedPairs = & $Cli list-saved-diagnostics --section comparisons --kind deployment-evidence | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0 -or !$listedPairs.ok -or !($listedPairs.result.comparisons | Where-Object {
        [FixtureDialog]::SameFile($copiedBundle, $_.sides[0][0]) -and
            [FixtureDialog]::SameFile($afterBundle, $_.sides[1][0])
    })) {
        throw 'The CLI did not preserve the saved deployment comparison order'
    }
    $pairCaption = "Deployment evidence${dot}$([IO.Path]::GetFileName($copiedBundle)) $([char]0x2192) $([IO.Path]::GetFileName($afterBundle))"
    $comparisonScroll = @{ scroll = $null }
    Invoke-Button (Wait-Until 'open the earlier and later ZIPs from Recent comparisons' {
        $row = Find-Element "Reopen comparison $pairCaption" $button
        if ($row -and $row.Current.IsEnabled -and !$row.Current.IsOffscreen) { return $row }
        Move-NativeControlIntoView $row $comparisonScroll
    })
    try {
        $null = Wait-Until 'restore the earlier and later order from history' {
            (Find-Element "Regressed$dot$($westHost.address)") -and (Find-Element "Recovered$dot$($eastHost.address)")
        }
    } catch {
        throw "$_ Review labels $((Get-NativeTextLabels) -join ' | ')"
    }
    Invoke-Button (Find-Element 'Close deployment comparison' $button -Visible)
    Run-PaletteAfterDialog "Find saved diagnostic$ellipsis"
    $searchSaved = Wait-PickerEditor 'Search saved diagnostics' 'find the pinned deployment bundle'
    $searchSaved.GetCurrentPattern($valuePattern).SetValue('pinned .w11deployment$')
    Invoke-Button (Wait-Until 'show the pinned deployment comparison in the palette' {
        Find-Element "$pairName    Deployment comparison bundle${dot}Pinned${dot}$($pinnedEntry.paths[0])" $button
    })
    $null = Wait-Until 'reopen the verified comparison through the palette' {
        Find-Element "After${dot}portable after.zip"
    }
    Invoke-Button (Find-Element 'Close deployment comparison' $button -Visible)
    Run-PaletteAfterDialog 'Diagnostics overview'
    Run-PaletteAfterDialog "Find saved diagnostic$ellipsis"
    $searchSaved = Wait-PickerEditor 'Search saved diagnostics' 'find the saved deployment package'
    $searchSaved.GetCurrentPattern($valuePattern).SetValue('^portable\ fleet.w11rollout$')
    Invoke-Button (Wait-Until 'the saved package appears in Diagnostics search' {
        Find-Element "$packageName    Deployment settings package${dot}Recent${dot}$($packageEntry.paths[0])" $button
    })
    $closePackage = 'Close deployment settings package'
    $null = Wait-Until 'preview checks the package without a deployment review' {
        (Find-Element 'Package inputs verified') -and (Find-Element 'Remote folder  /deployment') -and
            (Find-Element 'Eligible earlier reports  2') -and (Find-Element $closePackage $button)
    }
    Invoke-Button (Find-Element $closePackage $button -Visible)
    $foregroundBeforeOpen = [FixtureMessages]::GetForegroundWindow()
    $settingsReceipt = Control @('open-diagnostic','--window',$owner,'--kind','deployment-settings-package','--file',$portableSettings)
    if ($settingsReceipt.kind -cne 'deployment-settings-package' -or $settingsReceipt.comparison -or
        !$settingsReceipt.ready -or $settingsReceipt.window_id -ne $owner -or
        [FixtureMessages]::GetForegroundWindow() -ne $foregroundBeforeOpen) {
        throw 'Opening the package from the control pipe should verify it without taking focus'
    }
    Invoke-Button (Wait-Until 'close the control-opened package' { Find-Element $closePackage $button -Visible })
    $brokenPackage = Join-Path $State 'invalid inputs.w11rollout'
    [IO.File]::WriteAllText($brokenPackage, 'not a ZIP')
    $failedPreview = & $Cli --pid $app.Id open-diagnostic --window $owner --kind deployment-settings-package --file $brokenPackage | ConvertFrom-Json
    if ($LASTEXITCODE -ne 1 -or $failedPreview.ok -or $failedPreview.error -cnotlike '*Reading the deployment settings bundle ZIP*') {
        throw 'The control response should report the package verification error'
    }
    $packages = & $Cli list-saved-diagnostics --kind deployment-settings-package | ConvertFrom-Json
    if (!$packages.ok -or ($packages.result.entries | Where-Object { [FixtureDialog]::SameFile($brokenPackage, $_.paths[0]) })) {
        throw 'An unreadable package must be omitted from Diagnostics'
    }
    Invoke-Button (Wait-Until 'close the package verification error' { Find-Element $closePackage $button -Visible })
    $candidateSettings = Join-Path $State 'candidate settings.json'
    $candidatePackage = Join-Path $State 'candidate fleet.w11rollout'
    $candidatePolicy = Join-Path $State 'candidate policy.json'
    $candidate = [IO.File]::ReadAllText($otherSettings) | ConvertFrom-Json
    $candidateOptions = [IO.File]::ReadAllText($otherPolicy) | ConvertFrom-Json
    $candidateOptions.criteria.require_matching_sha256 += @(1..13 | ForEach-Object { 'version-proof-{0:00}.txt' -f $_ })
    $candidateOptions.criteria | Add-Member -NotePropertyName current -NotePropertyValue @{ root = '/candidate-deployment' }
    [IO.File]::WriteAllText($candidatePolicy, ($candidateOptions | ConvertTo-Json -Depth 10))
    $candidate.options.policy_file = [IO.Path]::GetFileName($candidatePolicy)
    $candidate.options.reference_file = [IO.Path]::GetFileName($candidateBaseline)
    $candidate.options.current_root = '/candidate-deployment'
    $candidate.options.timeout_seconds = 27
    [IO.File]::WriteAllText($candidateSettings, ($candidate | ConvertTo-Json -Depth 10))
    $candidateResult = & $Cli bundle-sftp-deployment-settings $candidateSettings --output-file $candidatePackage | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0 -or !$candidateResult.ok -or $candidateResult.result.check.ready) {
        throw 'The candidate package should carry the revised policy and report its preflight finding'
    }
    $candidateDiff = & $Cli compare-sftp-deployment-settings-packages $portableSettings $candidatePackage | ConvertFrom-Json
    $digestChange = $candidateDiff.result.baseline_changes.paths | Where-Object path -ceq 'verify.txt'
    if ($LASTEXITCODE -ne 2 -or !$candidateDiff.ok -or !$digestChange.sha256_change -or $digestChange.entry_change) {
        throw "The reference fixture should change the recorded digest with unchanged metadata. $($digestChange | ConvertTo-Json -Depth 6 -Compress)"
    }
    $foregroundBeforeOpen = [FixtureMessages]::GetForegroundWindow()
    $packagePair = Control @('open-diagnostic','--window',$owner,'--kind','deployment-settings-package',
        '--file',$portableSettings,'--compare-with',$candidatePackage)
    if (!$packagePair.comparison -or $packagePair.identical -or !$packagePair.before_ready -or
        $packagePair.policy_preserved -ne $false -or
        $packagePair.after_ready -or [FixtureMessages]::GetForegroundWindow() -ne $foregroundBeforeOpen) {
        throw 'The package comparison should report both verified sides without taking focus'
    }
    $closePackageComparison = 'Close deployment settings comparison'
    $null = Wait-Until 'the comparison shows settings changes and separate preflight results' {
        (Find-Element 'Package inputs differ') -and
            (Find-Element "Remote folder  /deployment $([char]0x2192) /candidate-deployment") -and
            (Find-Element 'Baseline archive  Changed') -and
            (Find-Element 'Policy criteria  Changed') -and
            (Find-Element 'Policy checks weakened') -and
            (Find-Element 'Earlier evidence  Same') -and
            (Get-NativeExpanderElement 'Before preflight  Ready') -and
            (Get-NativeExpanderElement 'After preflight  Needs attention')
    }
    $saveReviewScroll = @{ scroll = $null }
    Invoke-Button (Wait-Until 'the verified comparison can be saved as Markdown' {
        $save = Find-Element "Save comparison as Markdown$ellipsis" $button
        if ($save -and !$save.Current.IsOffscreen) { return $save }
        Move-NativeControlIntoView $save $saveReviewScroll
    })
    $dialog = Wait-OwnedDialog 'Save deployment settings comparison'
    $reviewName = 'deployment settings review.md'
    $reviewMarkdown = Join-Path $env:W11TERM_SFTP_PICKER_SMOKE_DIR $reviewName
    $null = Wait-Until 'enter the review name in the Markdown save dialog' {
        [FixtureDialog]::SetTimestampedFilename($dialog, $reviewName, 'deployment-settings-comparison.md')
    }
    $null = Wait-Until 'save the package comparison Markdown' { [FixtureDialog]::ClickButton($dialog, 1) }
    try {
        $null = Wait-Until 'the comparison reports its saved Markdown location' {
            (Test-Path -LiteralPath $reviewMarkdown) -and
                (Test-DeploymentFileLabel 'Saved Markdown comparison  ' $reviewMarkdown)
        }
    } catch {
        $labels = (Get-NativeTextLabels) -match 'Markdown|Save deployment settings'
        $files = Get-ChildItem -LiteralPath $env:W11TERM_SFTP_PICKER_SMOKE_DIR -Name
        throw "$_ Expected $reviewMarkdown. Review labels $($labels -join ' | '). Picker files $($files -join ' | ')"
    }
    $cliMarkdown = Join-Path $State 'deployment settings CLI review.md'
    $markdownReceipt = & $Cli compare-sftp-deployment-settings-packages $portableSettings $candidatePackage --format markdown --output-file $cliMarkdown | ConvertFrom-Json
    if ($LASTEXITCODE -ne 2 -or !$markdownReceipt.ok -or
        [Convert]::ToBase64String([IO.File]::ReadAllBytes($reviewMarkdown)) -cne
        [Convert]::ToBase64String([IO.File]::ReadAllBytes($cliMarkdown))) {
        throw 'Diagnostics and CLI should export the same complete verified report'
    }
    $markdownText = [IO.File]::ReadAllText($reviewMarkdown)
    if (!$markdownText.Contains('artifact-13[candidate].txt') -or
        !$markdownText.Contains('version-proof-13.txt') -or
        !$markdownText.Contains($digestChange.sha256_change.before) -or
        !$markdownText.Contains($digestChange.sha256_change.after) -or
        !$markdownText.Contains('Policy checks weakened.') -or
        !$markdownText.Contains('**Needs attention**') -or
        $markdownText.Contains($State)) {
        throw 'The exported review should include all findings without local package directories'
    }
    $baselineChanges = 'Baseline inventory changes'
    Set-NativeExpansion $baselineChanges $true
    $baselinePathFilter = 'Filter baseline paths'
    $baselineTypeFilter = 'Baseline change filter'
    $baselineCount = @($candidateDiff.result.baseline_changes.paths).Count
    $filter = Wait-Until 'the candidate baseline spans multiple result pages' {
        if ($baselineCount -gt 12 -and !(Find-Element 'verify.txt  SHA-256 changed')) {
            Find-Element $baselinePathFilter $edit -Visible
        }
    }
    $filter.GetCurrentPattern($valuePattern).SetValue('VERIFY.TXT')
    try {
        $null = Wait-Until 'the baseline inventory shows the changed digest despite unchanged metadata' {
            (Find-Element 'verify.txt  SHA-256 changed') -and
                (Find-Element "1 of $baselineCount path changes") -and
                (Find-Element "Recorded SHA-256  1 changed${dot}0 added${dot}0 removed")
        }
    } catch {
        throw "$_ Visible labels $((Get-NativeTextLabels) -join ' | ')"
    }
    Select-NativeComboItem $baselineTypeFilter 'Added paths' -Close
    $null = Wait-Until 'the change type and current search must both match' {
        Find-Element 'No matching baseline paths'
    }
    $filter = Find-Element $baselinePathFilter $edit -Visible
    $filter.GetCurrentPattern($valuePattern).SetValue('13[CANDIDATE].TXT')
    $null = Wait-Until 'literal search finds a later added path' {
        (Find-Element 'artifact-13[candidate].txt  Added') -and
            (Find-Element "1 of $baselineCount path changes")
    }
    $baselineScroll = @{ scroll = $null }
    Invoke-Button (Wait-Until 'the added path can be inspected' {
        $path = Find-Element 'Inspect baseline path artifact-13[candidate].txt' $button
        if ($path -and !$path.Current.IsOffscreen) { return $path }
        Move-NativeControlIntoView $path $baselineScroll
    })
    $null = Wait-Until 'an added path shows only the recorded side' {
        (Find-Element 'Before  Path absent') -and
            (Find-Element 'After  File') -and
            (Find-Element 'After SHA-256  Unrecorded')
    }
    Invoke-Button (Wait-Until 'return from the added path' {
        Find-Element 'Back to baseline paths' $button -Visible
    })
    Select-NativeComboItem $baselineTypeFilter 'SHA-256 changed' -Close
    $filter = Find-Element $baselinePathFilter $edit -Visible
    $filter.GetCurrentPattern($valuePattern).SetValue('VERIFY')
    $null = Wait-Until 'the hash filter isolates changes to recorded SHA-256 values' {
        (Find-Element 'verify.txt  SHA-256 changed') -and
            !(Find-Element 'artifact-13[candidate].txt  Added')
    }
    $baselineScroll = @{ scroll = $null }
    Invoke-Button (Wait-Until 'the hash change can be inspected' {
        $path = Find-Element 'Inspect baseline path verify.txt' $button
        if ($path -and !$path.Current.IsOffscreen) { return $path }
        Move-NativeControlIntoView $path $baselineScroll
    })
    $modified = [DateTimeOffset]::FromUnixTimeSeconds($digestChange.before.mtime).ToLocalTime().ToString(
        'yyyy-MM-dd HH:mm:ss zzz', [Globalization.CultureInfo]::InvariantCulture)
    $null = Wait-Until 'the file details expose both exact digests and the client-local modified time' {
        (Find-Element "Before SHA-256  $($digestChange.sha256_change.before)") -and
            (Find-Element "After SHA-256  $($digestChange.sha256_change.after)") -and
            (Find-Element "Before size  $($digestChange.before.size) B") -and
            (Find-Element "Before modified  $modified") -and
            (Find-Element "After modified  $modified")
    }
    Invoke-Button (Wait-Until 'return from the digest comparison' {
        Find-Element 'Back to baseline paths' $button -Visible
    })
    $filter = Wait-Until 'returning to the list preserves the case-insensitive query and active change type' {
        $filter = Find-Element $baselinePathFilter $edit -Visible
        if ($filter -and $filter.GetCurrentPattern($valuePattern).Current.Value -ceq 'VERIFY' -and
            (Find-Element 'verify.txt  SHA-256 changed') -and (Find-Element "1 of $baselineCount path changes")) {
            $filter
        }
    }
    $filter.GetCurrentPattern($valuePattern).SetValue('')
    $null = Wait-Until 'the preserved change type still excludes the added paths after clearing the query' {
        (Find-Element 'verify.txt  SHA-256 changed') -and (Find-Element "1 of $baselineCount path changes")
    }
    Set-NativeExpansion $baselineChanges $false
    $ruleChanges = 'Policy rule changes'
    Set-NativeExpansion $ruleChanges $true
    $arrow = [char]0x2192
    $priorLimit = $candidateOptions.criteria.max_changed_paths - 1
    $null = Wait-Until 'the expanded policy shows the exact threshold and source change' {
        (Find-Element "Maximum changed paths increased from $priorLimit to $($candidateOptions.criteria.max_changed_paths)") -and
            (Find-Element "Maximum changed paths  $priorLimit $arrow $($candidateOptions.criteria.max_changed_paths)") -and
            (Find-Element "Current root  Any $arrow /candidate-deployment") -and
            (Find-Element 'SHA-256 requirement added  version-proof-01.txt') -and
            !(Find-Element 'SHA-256 requirement added  version-proof-13.txt')
    }
    $policyPagerScroll = @{ scroll = $null }
    Invoke-Button (Wait-Until 'the policy rules have a second page' {
        $next = Find-Element 'Next policy changes page' $button
        if ($next -and !$next.Current.IsOffscreen) { return $next }
        Move-NativeControlIntoView $next $policyPagerScroll -HalfPage
    })
    $null = Wait-Until 'the final page shows the last added SHA-256 requirement' {
        (Find-Element 'SHA-256 requirement added  version-proof-13.txt') -and
            !(Find-Element 'SHA-256 requirement added  version-proof-01.txt')
    }
    Set-NativeExpansion $ruleChanges $false
    $policyCloseScroll = @{ scroll = $null }
    Invoke-Button (Wait-Until 'close the package comparison after reviewing the rule changes' {
        $close = Find-Element $closePackageComparison $button
        if ($close -and !$close.Current.IsOffscreen) { return $close }
        Move-NativeControlIntoView $close $policyCloseScroll
    })
    $null = Wait-Until 'package comparison history records the ordered files' {
        $packageHistory = & $Cli list-saved-diagnostics --section comparisons --kind deployment-settings-package | ConvertFrom-Json
        if (!$packageHistory.ok) { throw 'Could not list saved settings package comparisons' }
        $packageHistory.result.comparisons | Where-Object {
            [FixtureDialog]::SameFile($portableSettings, $_.sides[0][0]) -and
                [FixtureDialog]::SameFile($candidatePackage, $_.sides[1][0])
        }
    }
    Run-PaletteAfterDialog "Compare from Diagnostics history$ellipsis"
    $baselineSearch = Wait-PickerEditor 'Search diagnostic baseline' 'find the before settings package'
    $baselineSearch.GetCurrentPattern($valuePattern).SetValue('^portable\ fleet.w11rollout$')
    Invoke-Button (Wait-Until 'choose the before settings package from Diagnostics' {
        Find-Element "$packageName    Deployment settings package${dot}Recent${dot}$($packageEntry.paths[0])" $button
    })
    $candidateSearch = Wait-PickerEditor 'Search diagnostic candidate' 'find the after settings package'
    $candidateSearch.GetCurrentPattern($valuePattern).SetValue('^candidate\ fleet.w11rollout$')
    Invoke-Button (Wait-Until 'choose the after settings package from Diagnostics' {
        Find-Element "candidate fleet.w11rollout    Deployment settings package${dot}Recent${dot}$candidatePackage" $button
    })
    $null = Wait-Until 'the saved files reopen in the selected order' {
        Find-Element "Remote folder  /deployment $([char]0x2192) /candidate-deployment"
    }
    $restoreGroup = Control ($openArgs + @($fleet.name))
    $restoreRoster = (Control @('wait-ssh-group-ready','--window',$owner,'--tab',"$($restoreGroup.tab_id)",'--timeout','15')).roster
    if ($restoreRoster.counts.ready_checked_shown -ne 2) {
        throw 'The reviewed restore needs a group with both hosts selected'
    }
    $restoreHosts = @($restoreRoster.hosts | ForEach-Object {
        "$($_.name)$dot$($_.address)${dot}Pane $($_.pane_id)${dot}Selected"
    })
    $groupTab = Wait-Until 'select a live group for the reviewed candidate' {
        Find-Element $restoreRoster.label $tabItem
    }
    $groupTab.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern).Select()
    Invoke-Button (Get-NativeMenuAction 'Roster actions' "Check deployments$ellipsis")
    $draftRoot = '/existing-draft'
    $field = Wait-Until 'the SSH group has an editable deployment review' {
        Find-Element 'Deployment remote folder' $edit -Visible
    }
    $field.GetCurrentPattern($valuePattern).SetValue($draftRoot)
    $reviewedParent = Join-Path $env:W11TERM_SFTP_PICKER_SMOKE_DIR 'reviewed package restore'
    $null = [IO.Directory]::CreateDirectory($reviewedParent)
    $reviewedFolder = Join-Path $reviewedParent 'candidate fleet-settings'
    $restoreReviewed = "Restore reviewed candidate$ellipsis"
    $dialog = Open-ReviewedCandidateRestore $restoreReviewed
    $null = Wait-Until 'cancel the reviewed candidate restore' { [FixtureDialog]::ClickButton($dialog, 2) }
    $null = Wait-Until 'cancel leaves the draft and verified comparison intact' {
        $field = Find-Element 'Deployment remote folder' $edit -Visible
        $field -and $field.Current.IsEnabled -and
            $field.GetCurrentPattern($valuePattern).Current.Value -ceq $draftRoot -and
            (Find-Element $restoreReviewed $button) -and !(Test-Path -LiteralPath $reviewedFolder)
    }
    $reviewedBackup = Join-Path $State 'reviewed candidate backup.w11rollout'
    [IO.File]::Copy($candidatePackage, $reviewedBackup)
    try {
        [IO.File]::Copy($portableSettings, $candidatePackage, $true)
        $dialog = Open-ReviewedCandidateRestore $restoreReviewed
        Select-DialogItem $dialog 'reviewed package restore'
        $null = Wait-Until 'accept the parent for a replaced candidate' { [FixtureDialog]::ClickButton($dialog, 1) }
        $null = Wait-Until 'a replaced package leaves the draft untouched and writes no destination' {
            $field = Find-Element 'Deployment remote folder' $edit -Visible
            $field -and $field.Current.IsEnabled -and
                $field.GetCurrentPattern($valuePattern).Current.Value -ceq $draftRoot -and
                ((Get-NativeTextLabels) -match 'The settings package changed since it was reviewed') -and
                !(Test-Path -LiteralPath $reviewedFolder)
        }
    } finally {
        [IO.File]::Copy($reviewedBackup, $candidatePackage, $true)
    }
    $dialog = Open-ReviewedCandidateRestore $restoreReviewed
    Select-DialogItem $dialog 'reviewed package restore'
    $null = Wait-Until 'accept the verified candidate restore' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'the restored candidate fills the draft and retains the selected SSH hosts' {
        $field = Find-Element 'Deployment remote folder' $edit -Visible
        $timeout = Find-Element 'Deployment timeout' $edit -Visible
        $field -and $timeout -and
            $field.GetCurrentPattern($valuePattern).Current.Value -ceq '/candidate-deployment' -and
            $timeout.GetCurrentPattern($valuePattern).Current.Value -ceq '27' -and
            (Find-Element $restoreHosts[0] -Visible) -and (Find-Element $restoreHosts[1] -Visible) -and
            (Test-Path -LiteralPath (Join-Path $reviewedFolder 'deployment-settings.json'))
    }
    $reviewCloseScroll = @{ scroll = $null }
    Invoke-Button (Wait-Until 'close the completed candidate comparison' {
        $close = Find-Element $closePackageComparison $button
        if ($close -and !$close.Current.IsOffscreen) { return $close }
        Move-NativeControlIntoView $close $reviewCloseScroll
    })
    Invoke-Button (Wait-Until 'return to the roster after restoring the reviewed candidate' {
        Find-Element 'Back to host group' $button -Visible
    })
    $null = Control @('focus-pane','--pane',"$($initial.id)")
    Wait-Focus $initial.id
    foreach ($member in $restoreGroup.members) {
        $null = Control @('close-pane','--pane',"$($member.pane_id)")
    }
    $foregroundBeforeOpen = [FixtureMessages]::GetForegroundWindow()
    $receipt = Control @('open-diagnostic','--window',$owner,'--kind','deployment-comparison-bundle','--file',$portablePair)
    if ($receipt.kind -cne 'deployment-comparison-bundle' -or !$receipt.comparison -or $receipt.window_id -ne $owner -or
        [FixtureMessages]::GetForegroundWindow() -ne $foregroundBeforeOpen) {
        throw 'The control command must acknowledge the verified bundle in the selected window'
    }
    $null = Wait-Until 'show the control-opened bundle' { Find-Element "Before${dot}portable before.zip" }
    Invoke-Button (Find-Element 'Close deployment comparison' $button -Visible)
    Run-PaletteAfterDialog 'Diagnostics overview'
    $comparedReceipt = Control @('open-diagnostic','--window',$owner,'--kind','deployment-evidence',
        '--file',$copiedBundle,'--compare-with',$afterBundle)
    if ($comparedReceipt.kind -cne 'deployment-evidence' -or !$comparedReceipt.comparison) {
        throw 'The control response must identify a verified pair of evidence ZIPs'
    }
    $null = Wait-Until 'show the pair opened by the control surface' {
        Find-Element "Recovered$dot$($eastHost.address)"
    }
    Invoke-Button (Find-Element 'Close deployment comparison' $button -Visible)
    Run-PaletteAfterDialog 'Diagnostics overview'
    $failure = & $Cli --pid $app.Id open-diagnostic --window $owner --kind deployment-evidence --file $invalidEarlier | ConvertFrom-Json
    if ($LASTEXITCODE -ne 1 -or $failure.ok -or $failure.error -cnotlike '*Reading the deployment evidence ZIP*') {
        throw 'The deployment diagnostic control response must wait for the reader error'
    }
    $null = Wait-Until 'verify that the invalid ZIP was not remembered' {
        $catalog = Read-AtomicFixtureJson $recents
        if (!$catalog) { return }
        !($catalog.entries | Where-Object { [FixtureDialog]::SameFile($invalidEarlier, $_.paths[0]) })
    }
    $null = Wait-Until 'close the invalid deployment evidence viewer after it appears' {
        try {
            $close = Find-Element 'Close deployment evidence' $button -Visible
            if ($close -and $close.Current.IsEnabled) {
                Invoke-Button $close
                $true
            }
        } catch {
            if (!(Test-RetiredNativeProvider $_)) { throw }
        }
    }
    Close-FixtureApp $app
    $app = $null
    $openBundle = @('--profiles',('"' + $profiles + '"'),'--open-deployment-comparison',('"' + $portablePair + '"'))
    $app = Start-Process -FilePath $Gui -ArgumentList $openBundle -WindowStyle Hidden -PassThru `
        -RedirectStandardError (Join-Path $State 'deployment-launch.log')
    $null = $app.Handle
    $window = Wait-InputWindow
    $null = Wait-Until 'the launched bundle opens with its verified reports' {
        Find-Element "After${dot}portable after.zip"
    }
    if (@((Control @('list')).sessions).Count -ne 0) {
        throw 'Opening a deployment bundle directly should leave terminal panes closed'
    }
    Invoke-Button (Find-Element 'Close deployment comparison' $button -Visible)
    $closed = $app.WaitForExit(15000)
    if (!$closed -or ($null -ne $app.ExitCode -and $app.ExitCode -ne 0)) {
        $launchLog = [IO.File]::ReadAllText((Join-Path $State 'deployment-launch.log'))
        throw "The standalone deployment window did not close cleanly. Exited=$closed Code=$($app.ExitCode). $launchLog"
    }
} catch {
    throw "$($_.Exception.Message)`n$($_.ScriptStackTrace)"
} finally {
    if ($app) { Close-FixtureApp $app }
}
