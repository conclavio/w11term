param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/analysis.ps1')
. (Join-Path $PSScriptRoot 'support/triage-reading.ps1')
Add-Type -Path (Join-Path $PSScriptRoot 'support/save-dialog.cs')
$edit = [System.Windows.Automation.ControlType]::Edit
$value = [System.Windows.Automation.ValuePattern]::Pattern
$providerKey = 'sk-or-v1-w11term-fixture'
$env:W11TERM_OPENROUTER_FIXTURE_PORT = [IO.File]::ReadAllText((Join-Path $State 'port'))
$dot = ' ' + [char]0xb7 + ' '
$ellipsis = [char]0x2026
$review = "Review budget verdict with OpenRouter$ellipsis"
$verdict = "Budget verdict${dot}Exceeded"
$citations = "Cited evidence${dot}2"
$filter = 'Filter triage comparisons'
$bundle = Join-Path $State 'private-cpu.w11triage'
$env:W11TERM_TRIAGE_FLEET_BUDGET_PICKER_SMOKE_DIR = Join-Path $State 'private-settings'
$null = [IO.Directory]::CreateDirectory($env:W11TERM_TRIAGE_FLEET_BUDGET_PICKER_SMOKE_DIR)
$settings = Join-Path $env:W11TERM_TRIAGE_FLEET_BUDGET_PICKER_SMOKE_DIR 'private-limits.json'
$limit = '--max-disk-throughput-increase-kib-per-second'
$limits = @($limit,'sda=1',$limit,'sdb=1',$limit,'sdc=1',
    '--max-disk-write-increase-kib-per-second','sda=100',
    '--max-disk-iops-increase','missing=1','--max-cpu-busy-increase-pp','12')
$null = & $Cli save-linux-triage-budget-settings @limits --output-file $settings
if ($LASTEXITCODE -ne 0) { throw 'Could not create the disk and CPU limits' }
$before = Join-Path $State 'before.json'
$after = Join-Path $State 'after.json'
$null = & $Cli compare-linux-triage $before $after --scope summary --query 'Peak CPU busy' --format bundle --output-file $bundle
if ($LASTEXITCODE -ne 0) { throw 'Could not create the CPU-filtered comparison' }

function Load-Budget {
    Click "Check comparison budgets$ellipsis"
    $dialog = Wait-OwnedDialog 'Choose Linux triage budget settings'
    Enter-OpenDialogPath $dialog $settings
    $null = Wait-Until 'accept the saved limits' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'the full verdict is available beside the filtered comparison' {
        (Find-Element $verdict) -and (Find-Element $review $button) -and
            (Find-Element 'Inspect budget 1' $button) -and !(Find-Element 'Inspect budget 6' $button)
    }
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles', ('"' + $profiles + '"'), '--demo', '--cols', '150', '--rows', '40') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-AnalysisWindow
    $windowId = ((Control @('list-windows')).windows | Select-Object -First 1).window_id
    $null = Control @('open-diagnostic','--window',"$windowId",'--kind','triage-comparison-bundle','--file',$bundle)
    $null = Wait-Until 'the saved comparison initially shows CPU without a budget' {
        (Read-AnalysisField $filter) -ceq 'Peak CPU busy' -and !(Find-Element $review $button)
    }
    Load-Budget
    Click $review
    $preview = Wait-Until 'review includes the last budget on the next page' {
        $text = Read-AnalysisField 'OpenRouter request preview'
        if ($text -match '\[triage:6\] vmstat .*Passed') { $text }
    }
    if (!$preview.StartsWith("Linux performance budget verdict${dot}Exceeded") -or
        $preview -notmatch '\[triage:1\] iostat .*Disk 1 .*Exceeded' -or
        $preview -match 'private-|SHA256:fixture|\bsd[abc]\b|1 0 20 4 76|Device rkB/s' -or
        (Find-Element 'Send reviewed request' $button)) {
        throw 'The editable review must cover both budget pages without identifying the host, drives or raw samples'
    }
    Set-MaskedKey
    Click 'Save OpenRouter key'
    $null = Wait-Until 'fixture key saved' { Find-Element 'OpenRouter API key saved' }
    Set-Field 'OpenRouter model ID' 'fixture/model'
    Set-Field 'Question or context (optional)' 'Which limits need attention?'
    Click 'Review OpenRouter request'
    $null = Wait-Until 'verdict review awaiting approval' { Find-Element 'Send reviewed request' $button }
    [IO.File]::WriteAllText((Join-Path $State 'approved-0'), ($preview -replace '\r\n?', [char]10))
    Click 'Send reviewed request'
    $null = Wait-Until 'only two cited limits have readings' { Find-Element $citations }
    Set-NativeExpansion 'Cited evidence' $true
    $null = Wait-Until 'the absent disk has no citation target' {
        (Find-Element 'Inspect budget limit 1' $button) -and (Find-Element 'Inspect budget limit 6' $button) -and
            !(Find-Element 'Inspect budget limit 5' $button)
    }
    Click 'Inspect budget limit 1'
    $null = Wait-Until 'off-filter disk citation opens the peaks from different intervals' {
        (Find-Element 'Back to budget results' $button) -and
            (Find-Element 'Inspect Before iostat stdout line 6' $button) -and
            (Find-Element 'Inspect After iostat stdout line 3' $button) -and
            (Test-TriageReading 'Device rkB/s wkB/s' 'sda 10 4') -and
            (Test-TriageReading 'Device rkB/s wkB/s' 'sda 16 2')
    }
    Click 'Back to budget results'
    $null = Wait-Until 'Back restores the CPU filter and budget citations' {
        (Find-Element $verdict) -and (Find-Element $citations) -and (Read-AnalysisField $filter) -ceq 'Peak CPU busy'
    }
    Set-NativeExpansion 'Cited evidence' $true
    Click 'Inspect budget limit 6'
    $null = Wait-Until 'the limit on page two opens its actual vmstat columns' {
        (Find-Element 'Back to budget results' $button) -and
            (Find-Element "us${dot}Before 10${dot}After 20${dot}Change +10 pp") -and
            (Find-Element "sy${dot}Before 2${dot}After 4${dot}Change +2 pp")
    }
    Click 'Back to budget results'
    Click 'Dismiss budget results'
    $null = Wait-Until 'dismissal retires the reviewed verdict' {
        !(Find-Element $review $button) -and !(Find-Element $citations) -and !(Find-Element 'Inspect budget limit 1' $button)
    }
    Load-Budget
    if (Find-Element $citations) { throw 'Reloading the same settings revived stale citations' }
} finally {
    Close-FixtureApp $app
}
