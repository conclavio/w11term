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
$null = & $Cli compare-linux-triage $before $after --scope summary --query $filter --format bundle --output-file $bundle
if ($LASTEXITCODE -ne 0) { throw 'Could not create the filtered comparison bundle' }

function Test-CpuView {
    $field = Find-Element 'Filter triage comparisons' $edit
    $field -and $field.GetCurrentPattern($value).Current.Value -ceq $filter -and
        (Find-Element 'Triage report changes') -and
        (Test-TriageReading 'r b us sy id' '1 0 10 2 88') -and
        (Test-TriageReading 'r b us sy id' '1 0 20 4 76')
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles', ('"' + $profiles + '"'), '--demo', '--cols', '150', '--rows', '40') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-AnalysisWindow
    $windowId = ((Control @('list-windows')).windows | Select-Object -First 1).window_id
    $null = Control @('open-diagnostic','--window',"$windowId",'--kind','triage-comparison-bundle','--file',$bundle)
    $null = Wait-Until 'the saved summary shows only the CPU readings' { Test-CpuView }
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
    $null = Wait-Until 'the breach opens both original iostat peaks from different intervals' {
        (Find-Element 'Back to budget results' $button) -and
            (Find-Element 'Inspect Before iostat stdout line 6' $button) -and
            (Find-Element 'Inspect After iostat stdout line 3' $button) -and
            (Test-TriageReading 'Device rkB/s wkB/s' 'sda 10 4') -and
            (Test-TriageReading 'Device rkB/s wkB/s' 'sda 16 2')
    }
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

    Click 'Swap reports'
    $null = Wait-Until 'swapping reverses the CPU readings and invalidates the directional verdict' {
        $saveButton = Find-Element $save $button
        (Find-Element "Before$($dot)24% user + system") -and (Find-Element "After$($dot)12% user + system") -and
            !(Find-Element $verdict) -and !(Find-Element 'Inspect budget 1' $button) -and (!$saveButton -or !$saveButton.Current.IsEnabled)
    }
} finally {
    Close-FixtureApp $app
}
