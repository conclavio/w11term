[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/storage-analysis.ps1')
Add-Type -Path (Join-Path $PSScriptRoot 'support/save-dialog.cs')
$env:W11TERM_EXPORT_SMOKE_DIR = $State

$before = Join-Path $State 'before.json'
$after = Join-Path $State 'after.json'
$beforeEndpoint = 'fixture\u{1b}@before\u{202e}.example:22'
$dot = ' ' + [char]0xb7 + ' '
$readLimit = 'Max read peak increase (B/s)'
$writeLimit = 'Max write peak increase (B/s)'
$minimum = 'Minimum measured buckets per capture'

function Set-Budget([string]$Name, [string]$Value) {
    $edit = [System.Windows.Automation.ControlType]::Edit
    # The comparison can scroll horizontally. ValuePattern works for either column without scrolling.
    $field = Wait-Until "the '$Name' field is available" { Find-Element $Name $edit }
    $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue($Value)
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--demo','--cols','100') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-AnalysisWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $windowId = ((Control @('list-windows')).windows | Select-Object -First 1).window_id
    $opened = Control @('open-diagnostic','--window',"$windowId",'--kind','health-process-storage-history',
        '--file',$before,'--compare-with',$after)
    if (!$opened.comparison) { throw 'Control did not report a storage history comparison' }
    $null = Wait-Until 'the paired viewer shows side-by-side charts, measured coverage and interval data' {
        $beforeRead = Find-Element "Before storage read rate history${dot}Peak 1.0 KiB/s"
        $afterRead = Find-Element "After storage read rate history${dot}Peak 8.0 KiB/s"
        $texts = @(Get-NativeTextLabels)
        $summary = $texts | Where-Object {
            $_.Contains("Before 1.0 KiB/s${dot}2 of 24 buckets measured") -and
                $_.Contains("After 8.0 KiB/s${dot}2 of 24 buckets measured") -and
                $_.Contains('Observed peak change +7.0 KiB/s')
        }
        $beforeRead -and $afterRead -and
            $beforeRead.Current.BoundingRectangle.Left -lt $afterRead.Current.BoundingRectangle.Left -and
            $summary -and
            (Find-Element ('Shared chart scale' + $dot + '0' + [char]0x2013 + '8.0 KiB/s')) -and
            (Find-Element $beforeEndpoint) -and
            (Find-Element 'fixture@after.example:22') -and
            (Find-Element "PID 42${dot}Start time 7 ticks") -and
            (Find-Element "PID 84${dot}Start time 71 ticks") -and
            (Find-Element "Before storage write rate history${dot}Peak 3.0 KiB/s") -and
            (Find-Element "After storage write rate history${dot}Peak 2.0 KiB/s") -and
            (Find-Element '5-second buckets aligned by age within each history') -and
            ($texts | Where-Object { $_.Contains("Read unavailable${dot}Write 0 B/s over 5.00 s") })
    }
    Set-NativeExpansion 'Peak budgets' $true
    Set-Budget $readLimit '7168'
    Set-Budget $writeLimit '0'
    $null = Wait-Until 'both directional budgets pass at the limit' {
        (Find-Element 'Budgets passed') -and (Find-Element "Read${dot}Passed") -and (Find-Element "Write${dot}Passed")
    }
    Set-Budget $readLimit '7167'
    $null = Wait-Until 'a one-byte increase over the budget is a regression' {
        (Find-Element 'Budget exceeded') -and (Find-Element "Read${dot}Exceeded") -and
            (Find-Element "Increase 7168 B/s${dot}Limit 7167 B/s${dot}Before 2 measured${dot}After 2 measured")
    }
    $saveBudget = 'Save budget report' + [char]0x2026
    $guiReport = Join-Path $State 'gui-budget.json'
    $cliReport = Join-Path $State 'cli-budget.json'
    Invoke-Button (Wait-Until 'save the budget result' { Find-Element $saveBudget $button })
    $dialog = Wait-OwnedDialog 'Save process storage I/O budget report'
    $null = Wait-Until 'enter the budget report path' {
        [FixtureDialog]::SetCommonDialogFilename($dialog, $guiReport) -or
            [FixtureDialog]::SetTimestampedFilename($dialog, $guiReport, 'process-storage-budget-check.json')
    }
    $null = Wait-Until 'confirm the budget report path' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'the budget report is written and the result is still visible' {
        [IO.File]::Exists($guiReport) -and (Find-Element 'Budget exceeded')
    }
    $checkArgs = @('check-ssh-process-storage-history', $before, $after, '--max-read-peak-increase-bps', '7167',
        '--max-write-peak-increase-bps', '0', '--output-file', $cliReport)
    $null = & $Cli @checkArgs
    if ($LASTEXITCODE -ne 2) { throw 'The CLI did not report an exceeded budget' }
    $guiBytes = [Convert]::ToBase64String([IO.File]::ReadAllBytes($guiReport))
    $cliBytes = [Convert]::ToBase64String([IO.File]::ReadAllBytes($cliReport))
    if ($guiBytes -cne $cliBytes) {
        throw 'The Diagnostics export differs from the CLI budget report'
    }
    Set-Budget $minimum '3'
    $null = Wait-Until 'insufficient coverage is inconclusive even with an observed increase' {
        (Find-Element 'Budget check inconclusive') -and (Find-Element "Read${dot}Inconclusive")
    }
    Set-Budget $minimum '25'
    $null = Wait-Until 'invalid minimum clears the previous result' {
        (Find-Element 'Minimum measured buckets must be from 1 to 24.') -and
            !(Find-Element 'Budget check inconclusive')
    }
    Set-Budget $minimum '2'
    Set-Budget $readLimit '-1'
    $null = Wait-Until 'a negative rate is rejected' {
        (Find-Element 'Read limit must be a nonnegative whole number of bytes per second.') -and
            !(Find-Element 'Budgets passed') -and !(Find-Element $saveBudget $button)
    }
    Set-NativeExpansion 'Peak budgets' $false
    $save = 'Save reopenable process storage comparison' + [char]0x2026
    Invoke-Button (Wait-Until 'save the two-file comparison' { Find-Element $save $button -Visible })
    $archive = Join-Path $State 'portable pair.json'
    $dialog = Wait-OwnedDialog 'Save process storage I/O comparison'
    $null = Wait-Until 'enter the portable pair path' {
        [FixtureDialog]::SetCommonDialogFilename($dialog, $archive) -or
            [FixtureDialog]::SetTimestampedFilename($dialog, $archive, 'process-storage-comparison.json')
    }
    $null = Wait-Until 'save the two loaded histories' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'the comparison archive is written' { [IO.File]::Exists($archive) }
    $pair = [IO.File]::ReadAllText($archive) | ConvertFrom-Json
    if ($pair.before.name -cne 'before.json' -or $pair.after.name -cne 'after.json' -or
        $pair.before.history.process.pid -ne 42 -or $pair.after.history.process.pid -ne 84) {
        throw 'The archive did not preserve the two saved histories in their displayed order'
    }
    if ($pair.before.history.endpoint.host -cne "before$([char]0x202e).example" -or
        $pair.before.history.endpoint.user -cne "fixture$([char]0x1b)") {
        throw 'The archive changed the original endpoint used by the saved history'
    }
    $opened = Control @('open-diagnostic','--window',"$windowId",'--kind','health-process-storage-comparison','--file',$archive)
    if (!$opened.comparison) { throw 'Control did not reopen the exported comparison' }
    $null = Wait-Until 'the archive comparison still escapes the original endpoint' {
        (Find-Element 'before.json') -and (Find-Element $beforeEndpoint)
    }
    Set-NativeExpansion 'Peak budgets' $true
    $null = Wait-Until 'the reopened archive has fresh budget fields' { Find-Element 'Enter a read or write limit.' }
    Set-Budget $readLimit '7168'
    $null = Wait-Until 'the archive can be checked offline in the GUI' { Find-Element 'Budgets passed' }
    Click ('Review storage comparison with OpenRouter' + [char]0x2026)
    $text = Read-AnalysisField 'OpenRouter request preview'
    if (!$text.Contains('Different recorded SSH endpoints') -or !$text.Contains('Read peak change +7168 B/s') -or
        !$text.Contains('Before [sample:24] 0 s | 5 | 0 | 3072') -or
        !$text.Contains('After [sample:23] 5 s | 5 | ? | 0') -or
        !$text.Contains('After [sample:24] 0 s | 5 | 8192 | 1024') -or
        $text -match 'fixture|\.example|\.json|2026-11|portable pair' -or (Find-Element 'Send reviewed request' $button)) {
        throw 'The archive preview lost measurement order or coverage, included private identifiers, or skipped review'
    }
    Submit-StorageReview 2
    $beforeTime = [DateTimeOffset]::Parse('2026-11-01T01:00:10-08:00').ToLocalTime()
    $format = 'yyyy-MM-dd HH:mm:ss'
    $culture = [cultureinfo]::InvariantCulture
    Assert-StorageCitation 'Before storage sample 24' "Read 0 B/s${dot}Write 3072 B/s" ($beforeTime.ToString($format, $culture))
    Assert-StorageCitation 'After storage sample 23' "Read unavailable${dot}Write 0 B/s" ($beforeTime.AddSeconds(-5).ToString($format, $culture))
    foreach ($invalid in 'Before storage sample 23', 'Before storage sample 22', 'After storage sample 22', 'storage sample 22') {
        if (Find-Element "Inspect $invalid" $button) { throw "Linked gap or ambiguous citation $invalid" }
    }
} catch {
    throw "$($_.Exception.Message)$([char]10)$($_.ScriptStackTrace)"
} finally {
    Close-FixtureApp $app
}
