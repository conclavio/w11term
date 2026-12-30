param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/analysis.ps1')
. (Join-Path $PSScriptRoot 'support/triage-reading.ps1')
Add-Type -Path (Join-Path $PSScriptRoot 'support/save-dialog.cs')
$edit = [System.Windows.Automation.ControlType]::Edit
$value = [System.Windows.Automation.ValuePattern]::Pattern
$dot = ' ' + [char]0xb7 + ' '
$ellipsis = [char]0x2026
$verdict = "Budget verdict$($dot)Exceeded"
$save = "Save budget verdict$ellipsis"
$saveChecked = "Save bundle with limits$ellipsis"
$filter = 'Peak CPU busy'
$bundle = Join-Path $State 'cpu view.w11triage'
$before = Join-Path $State 'before.json'
$after = Join-Path $State 'after.json'
$env:W11TERM_TRIAGE_FLEET_BUDGET_PICKER_SMOKE_DIR = Join-Path $State 'budget settings'
$null = [IO.Directory]::CreateDirectory($env:W11TERM_TRIAGE_FLEET_BUDGET_PICKER_SMOKE_DIR)
$settings = Join-Path $env:W11TERM_TRIAGE_FLEET_BUDGET_PICKER_SMOKE_DIR 'disk limits.json'
$limit = '--max-disk-throughput-increase-kib-per-second'
$null = & $Cli save-linux-triage-budget-settings $limit 'sda=1' $limit 'sdb=1' $limit 'sdc=1' `
    --max-disk-write-increase-kib-per-second 'sda=100' --max-disk-iops-increase 'missing=1' --output-file $settings
if ($LASTEXITCODE -ne 0) { throw 'Could not create the saved disk budgets' }
$originalSettings = [Convert]::ToBase64String([IO.File]::ReadAllBytes($settings))
$null = & $Cli compare-linux-triage $before $after --scope summary --query $filter --format bundle --output-file $bundle
if ($LASTEXITCODE -ne 0) { throw 'Could not create the filtered comparison bundle' }

function Test-CpuView {
    $field = Find-Element 'Filter triage comparisons' $edit
    $field -and $field.GetCurrentPattern($value).Current.Value -ceq $filter -and
        (Find-Element 'Triage report changes') -and
        (Test-TriageReading 'r b us sy id' '1 0 10 2 88') -and
        (Test-TriageReading 'r b us sy id' '1 0 20 4 76')
}

function Use-ObservedLimit([string]$Expected) {
    Click 'Use observed change'
    $null = Wait-Until "observed change fills $Expected without applying and previews a pass" {
        $field = Find-Element $maximum $edit
        $field -and $field.GetCurrentPattern($value).Current.Value -ceq $Expected -and
            ((Get-NativeTextLabels) -like 'This limit would pass.*')
    }
}

function Open-BudgetEditor([int]$Index, [string]$Expected) {
    Click "Edit budget $Index"
    $null = Wait-Until "budget $Index opens with its saved limit $Expected and a removal action" {
        $field = Find-Element $maximum $edit
        $remove = Find-Element 'Remove limit' $button
        $field -and $field.GetCurrentPattern($value).Current.Value -ceq $Expected -and
            $remove -and $remove.Current.IsEnabled
    }
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles', ('"' + $profiles + '"'), '--demo', '--cols', '150', '--rows', '40') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-AnalysisWindow
    $windowId = ((Control @('list-windows')).windows | Select-Object -First 1).window_id
    $null = Control @('open-diagnostic','--window',"$windowId",'--kind','triage-comparison-bundle','--file',$bundle)
    $null = Wait-Until 'the saved summary shows only the CPU readings' { Test-CpuView }

    $setBudget = 'Set budget for selected measurement'
    $maximum = 'Maximum change'
    $passed = "Budget verdict$($dot)Passed"
    Click $setBudget
    Set-Field $maximum '101'
    $null = Wait-Until 'an impossible CPU change explains the 100 point ceiling and blocks Apply' {
        $apply = Find-Element 'Apply limit' $button
        $apply -and !$apply.Current.IsEnabled -and ((Get-NativeTextLabels) -like '*0 to 100*')
    }
    Click 'Cancel limit'
    $null = Wait-Until 'cancel leaves the filtered measurement without a verdict' {
        (Test-CpuView) -and !(Find-Element $maximum $edit) -and !(Find-Element 'Dismiss budget results' $button)
    }
    Click $setBudget
    Set-Field $maximum '11.99'
    $null = Wait-Until 'the background reading leaves the draft intact and previews the breach' {
        (Find-Element "Observed change$($dot)12.00 pp") -and
            ((Get-NativeTextLabels) -like 'This limit would be exceeded.*')
    }
    Click 'Apply limit'
    $null = Wait-Until 'the 12 point increase breaches an 11.99 point budget' {
        (Find-Element $verdict) -and (Test-CpuView)
    }
    Click $setBudget
    $null = Wait-Until 'editing the same measurement restores the existing limit' {
        $field = Find-Element $maximum $edit
        $field -and $field.GetCurrentPattern($value).Current.Value -ceq '11.99'
    }
    Use-ObservedLimit '12.00'
    Click 'Apply limit'
    $null = Wait-Until 'the inclusive limit replaces the breach without adding another row' {
        (Find-Element $passed) -and (Find-Element 'Inspect budget 1' $button) -and
            !(Find-Element 'Inspect budget 2' $button) -and (Test-CpuView)
    }
    $cpuSettings = Join-Path $State 'authored CPU settings.json'
    Click "Save budget settings$ellipsis"
    Save-ComparisonDialog 'Save triage budget settings' $cpuSettings
    $null = Wait-Until 'the CPU settings file is published' { [IO.File]::Exists($cpuSettings) }
    $cliSettings = Join-Path $State 'CLI CPU settings.json'
    $null = & $Cli save-linux-triage-budget-settings --max-cpu-busy-increase-pp 12 --output-file $cliSettings
    if ($LASTEXITCODE -ne 0 -or [Convert]::ToBase64String([IO.File]::ReadAllBytes($cpuSettings)) -cne
        [Convert]::ToBase64String([IO.File]::ReadAllBytes($cliSettings))) {
        throw 'The authored CPU budget differs from the CLI settings'
    }
    $replayPath = Join-Path $State 'CPU replay.json'
    $null = & $Cli check-linux-triage $bundle --settings-file $cpuSettings --output-file $replayPath
    if ($LASTEXITCODE -ne 0) { throw "Expected a passing CPU budget, got exit $LASTEXITCODE" }
    $replay = [IO.File]::ReadAllText($replayPath) | ConvertFrom-Json
    if ($replay.outcome -cne 'passed' -or $replay.limits.Count -ne 1 -or
        $replay.limits[0].metric -cne 'cpu_busy' -or $replay.limits[0].observed -ne 12) {
        throw 'The CLI could not reproduce the passing 12 point CPU verdict from the authored settings'
    }

    $null = Select-NativeComboItem 'Triage comparison view' 'Disk devices' -Close
    Set-Field 'Filter triage comparisons' 'sda throughput'
    $null = Wait-Until 'the named disk is selected with the original CPU verdict still available' {
        (Find-Element $passed) -and (Find-Element "Before$($dot)14.00 KiB/s") -and
            (Find-Element "After$($dot)18.00 KiB/s")
    }
    Click $setBudget
    Set-Field $maximum '3.99'
    if (Find-Element 'Remove limit' $button) { throw 'A new disk limit offered to remove an existing budget' }
    Click 'Apply limit'
    $null = Wait-Until 'the new named disk breach coexists with the passing CPU budget' {
        $labels = Get-NativeTextLabels
        (Find-Element $verdict) -and (Find-Element 'Inspect budget 2' $button) -and
            ($labels -like "Passed$($dot)Peak CPU busy*") -and
            ($labels -like "Exceeded$($dot)Peak disk throughput increase$($dot)sda*")
    }
    Click 'Dismiss budget results'
    $null = Wait-Until 'dismiss removes the authored results' {
        !(Find-Element $verdict) -and !(Find-Element 'Inspect budget 1' $button)
    }
    $null = Select-NativeComboItem 'Triage comparison view' 'Summary changes' -Close
    Set-Field 'Filter triage comparisons' $filter
    $null = Wait-Until 'the CPU filter is ready for saved external budgets' { Test-CpuView }

    Click "Check comparison budgets$ellipsis"
    $dialog = Wait-OwnedDialog 'Choose Linux triage budget settings'
    Enter-OpenDialogPath $dialog $settings
    $null = Wait-Until 'accept the disk budgets' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'a disk breach outside the CPU filter is visible without disturbing the view' {
        (Find-Element $verdict) -and (Test-CpuView)
    }
    Click 'Next budgets'
    $null = Wait-Until 'a device absent on both sides cannot open unrelated evidence' {
        $missing = Find-Element 'Inspect budget 5' $button
        $missing -and !$missing.Current.IsEnabled -and !(Find-Element 'Inspect budget 1' $button)
    }
    Click 'Previous budgets'
    Click 'Inspect budget 1'
    $sdaPeaks = {
        (Find-Element 'Back to budget results' $button) -and
            (Find-Element 'Inspect Before iostat stdout line 6' $button) -and
            (Find-Element 'Inspect After iostat stdout line 3' $button) -and
            (Test-TriageReading 'Device rkB/s wkB/s' 'sda 10 4') -and
            (Test-TriageReading 'Device rkB/s wkB/s' 'sda 16 2')
    }
    $null = Wait-Until 'the breach opens both original iostat peaks from different intervals' $sdaPeaks
    Click 'Back to budget results'
    $null = Wait-Until 'Back restores the summary filter, original readings and budget verdict' {
        (Find-Element $verdict) -and (Find-Element 'Inspect budget 1' $button) -and (Test-CpuView)
    }

    $nativePath = Join-Path $State 'saved verdict.json'
    Click $save
    Save-ComparisonDialog 'Save triage budget verdict' $nativePath
    $null = Wait-Until 'the GUI publishes the saved verdict' { [IO.File]::Exists($nativePath) }
    $native = [IO.File]::ReadAllText($nativePath) | ConvertFrom-Json
    if ($native.outcome -cne 'exceeded' -or $native.limits.Count -ne 5 -or
        $native.limits[0].metric -cne 'disk_throughput' -or $native.limits[0].device -cne 'sda' -or
        $native.limits[1].device -cne 'sdb' -or $native.limits[2].device -cne 'sdc' -or $native.limits[0].outcome -cne 'exceeded' -or
        $native.limits[0].observed -ne 4 -or $native.limits[0].before.stdout_line -ne 6 -or
        $native.limits[0].after.stdout_line -ne 3 -or $native.limits[1].outcome -cne 'passed' -or
        $native.limits[1].observed -ne 1 -or $native.limits[2].outcome -cne 'inconclusive' -or
        $native.limits[2].reason -cne 'device_not_observed') {
        throw 'The saved verdict lost a peak, an inclusive limit, or a missing device'
    }
    $cliPath = Join-Path $State 'cli verdict.json'
    $null = & $Cli check-linux-triage $bundle --settings-file $settings --output-file $cliPath
    if ($LASTEXITCODE -ne 2) { throw "Expected CLI budget breach, got exit $LASTEXITCODE" }
    $expected = [IO.File]::ReadAllText($cliPath) | ConvertFrom-Json
    # The bundle can use different source file labels. Compare every limit including its evidence.
    if ($native.kind -cne $expected.kind -or $native.version -ne $expected.version -or
        $native.same_endpoint -ne $expected.same_endpoint -or $native.outcome -cne $expected.outcome -or
        ($native.limits | ConvertTo-Json -Depth 8 -Compress) -cne ($expected.limits | ConvertTo-Json -Depth 8 -Compress)) {
        throw 'The saved comparison budgets differ from the CLI for the same bundle and settings'
    }

    Click 'Next budgets'
    $null = Wait-Until 'a missing resource is editable without an inspection target' {
        $missing = Find-Element 'Inspect budget 5' $button
        $missing -and !$missing.Current.IsEnabled -and (Find-Element 'Edit budget 5' $button)
    }
    Open-BudgetEditor 5 '1.00'
    $null = Wait-Until 'missing evidence cannot be used as a zero limit' {
        $use = Find-Element 'Use observed change' $button
        $use -and !$use.Current.IsEnabled -and ((Get-NativeTextLabels) -like 'Observed change unavailable*')
    }
    Set-Field $maximum '2.50'
    Click 'Apply limit'
    $null = Wait-Until 'editing the missing device stays on the second page' {
        $missing = Find-Element 'Inspect budget 5' $button
        $missing -and !$missing.Current.IsEnabled -and (Find-Element 'Previous budgets' $button) -and
            !(Find-Element 'Edit budget 1' $button) -and !(Find-Element $maximum $edit)
    }
    Open-BudgetEditor 5 '2.50'
    $null = Wait-Until 'the edit preserved the missing device and the IOPS metric' {
        Find-Element "Peak disk IOPS increase$($dot)missing"
    }
    Click 'Remove limit'
    $null = Wait-Until 'removing the last item on page two returns to all four remaining limits' {
        (Find-Element $verdict) -and (Find-Element 'Edit budget 1' $button) -and
            (Find-Element 'Edit budget 4' $button) -and !(Find-Element 'Next budgets' $button) -and
            !(Find-Element 'Edit budget 5' $button) -and (Test-CpuView)
    }
    Open-BudgetEditor 1 '1.00'
    Use-ObservedLimit '4.00'
    Click 'Apply limit'
    $inconclusive = "Budget verdict$($dot)Inconclusive"
    $null = Wait-Until 'allowing the sda increase leaves only the missing sdc reading inconclusive' {
        $labels = Get-NativeTextLabels
        (Find-Element $inconclusive) -and ($labels -like "Passed$($dot)Peak disk throughput increase$($dot)sda*") -and
            ($labels -like "Inconclusive$($dot)Peak disk throughput increase$($dot)sdc*") -and (Test-CpuView)
    }
    # Save both variants while the revised limits exist only in memory.
    $checked = Join-Path $State 'checked cpu view.w11triage'
    Click $saveChecked
    Save-ComparisonDialog 'Save Linux triage bundle' $checked
    $null = Wait-Until 'the bundle with edited limits is published' { [IO.File]::Exists($checked) }
    $plain = Join-Path $State 'plain cpu view.w11triage'
    Click "Save bundle$ellipsis"
    Save-ComparisonDialog 'Save Linux triage bundle' $plain
    $null = Wait-Until 'the ordinary bundle is published' { [IO.File]::Exists($plain) }
    if (([IO.File]::ReadAllText($plain) | ConvertFrom-Json).PSObject.Properties.Name -contains 'budget_settings') {
        throw 'Ordinary Save bundle included budget settings'
    }
    $revised = Join-Path $State 'revised disk settings.json'
    Click "Save budget settings$ellipsis"
    Save-ComparisonDialog 'Save triage budget settings' $revised
    $null = Wait-Until 'the revised disk settings are saved separately' { [IO.File]::Exists($revised) }
    $reference = Join-Path $State 'CLI revised disk settings.json'
    $null = & $Cli save-linux-triage-budget-settings $limit 'sda=4' $limit 'sdb=1' $limit 'sdc=1' `
        --max-disk-write-increase-kib-per-second 'sda=100' --output-file $reference
    if ($LASTEXITCODE -ne 0 -or [Convert]::ToBase64String([IO.File]::ReadAllBytes($revised)) -cne
        [Convert]::ToBase64String([IO.File]::ReadAllBytes($reference))) {
        throw 'The edited settings changed a different limit or reordered the survivors'
    }
    if ([Convert]::ToBase64String([IO.File]::ReadAllBytes($settings)) -cne $originalSettings) {
        throw 'Editing the verdict modified the original settings file'
    }
    $checkedText = [IO.File]::ReadAllText($checked)
    $embedded = ($checkedText | ConvertFrom-Json).budget_settings
    $saved = [IO.File]::ReadAllText($revised) | ConvertFrom-Json
    # Compare this fixture's disk limits in settings order, ignoring JSON field order.
    if ($embedded.schema_version -ne $saved.schema_version -or $embedded.options.limits.Count -ne 4 -or
        ($embedded.options.limits | Select-Object metric,device,maximum | ConvertTo-Json -Compress) -cne
        ($saved.options.limits | Select-Object metric,device,maximum | ConvertTo-Json -Compress) -or
        $checkedText -match 'disk limits\.json|[a-z]:[\\/]|"[^"]*path"\s*:') {
        throw 'The bundle lost the edited limits or retained a local path'
    }

    Click 'Swap reports'
    $null = Wait-Until 'swapping reverses the CPU readings and invalidates the directional verdict' {
        $saveButton = Find-Element $save $button
        (Find-Element "Before$($dot)24% user + system") -and (Find-Element "After$($dot)12% user + system") -and
            !(Find-Element $inconclusive) -and !(Find-Element 'Inspect budget 1' $button) -and
            !(Find-Element $saveChecked $button) -and (!$saveButton -or !$saveButton.Current.IsEnabled)
    }
    Click $setBudget
    Use-ObservedLimit '0.00'
    Click 'Apply limit'
    $null = Wait-Until 'the swapped pair has one new CPU budget' {
        (Find-Element $passed) -and (Find-Element 'Edit budget 1' $button) -and !(Find-Element 'Edit budget 2' $button)
    }
    Open-BudgetEditor 1 '0.00'
    Click 'Remove limit'
    $null = Wait-Until 'removing the final limit clears the verdict and leaves the comparison open' {
        (Test-CpuView) -and !(Find-Element $maximum $edit) -and !(Find-Element $passed) -and
            !(Find-Element 'Dismiss budget results' $button) -and !(Find-Element 'Edit budget 1' $button) -and
            !(Find-Element "Save budget settings$ellipsis" $button) -and !(Find-Element $saveChecked $button)
    }

    $restored = {
        $labels = Get-NativeTextLabels
        (Find-Element "Budget settings$($dot)Included in bundle") -and (Find-Element $inconclusive) -and
            ($labels -like "Passed$($dot)Peak disk throughput increase$($dot)sda*4 KiB/s$($dot)limit 4 KiB/s") -and
            ($labels -like "Passed$($dot)Peak disk throughput increase$($dot)sdb*1 KiB/s$($dot)limit 1 KiB/s") -and
            ($labels -like "Inconclusive$($dot)Peak disk throughput increase$($dot)sdc*") -and
            ($labels -like "Passed$($dot)Peak disk write rate increase$($dot)sda*12 KiB/s$($dot)limit 100 KiB/s") -and
            (Find-Element 'Inspect budget 4' $button) -and !(Find-Element 'Next budgets' $button) -and (Test-CpuView)
    }
    [IO.File]::Move($settings, "$settings.moved")
    try {
        $null = Control @('open-diagnostic','--window',"$windowId",'--kind','triage-comparison-bundle','--file',$checked)
        $null = Wait-Until 'the bundle restores the CPU filter and reevaluates all four embedded limits' $restored
        Click 'Inspect budget 1'
        $null = Wait-Until 'the passing bundled limit still points to both original iostat peaks' $sdaPeaks
        Click 'Back to budget results'
        $null = Wait-Until 'Back restores the bundled limits and original CPU filter' $restored
    } finally {
        [IO.File]::Move("$settings.moved", $settings)
    }
} finally {
    Close-FixtureApp $app
}
