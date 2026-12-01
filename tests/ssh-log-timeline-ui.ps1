[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/ssh-log-follow.ps1')
Add-Type -Path (Join-Path $PSScriptRoot 'support/save-dialog.cs')
$env:W11TERM_HEALTH_PICKER_SMOKE_DIR = $State
$journal = Join-Path $State 'journal.txt'
$source = Join-Path $State 'application.txt'
$report = Join-Path $State 'incident.w11timeline'
$dash = [char]0x2013

function Click-Timeline([string]$Name) {
    $scroll = @{ scroll = $null }
    Invoke-Button (Wait-Until "enabled '$Name'" {
        $item = Find-Element $Name $button
        if (!$item -or !$item.Current.IsEnabled) { return }
        if ($item.Current.IsOffscreen) { Move-NativeControlIntoView $item $scroll }
        else { $item }
    })
}

$saved = & $Cli search-ssh-logs $journal $source --timeline --context 1 --output-file $report ERROR | ConvertFrom-Json
if ($LASTEXITCODE -ne 0 -or !$saved.ok -or ![FixtureDialog]::SameFile($report, $saved.result.path)) {
    throw 'CLI did not save the timeline at the requested path'
}
$app = Start-Process -FilePath $Gui -ArgumentList @('--open-health-log-timeline',('"' + $report + '"')) -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'the offline timeline has two pages' {
        (Find-Element 'Saved SSH log timeline') -and (Find-Element "Entries 1${dash}12 of 13 saved")
    }
    $null = Wait-Until 'the control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    if ((Control @('list')).sessions.Count -ne 0) { throw 'Opening a timeline created a terminal session' }

    Click-Timeline 'Next timeline page'
    $null = Wait-Until 'the last hit is on page two' { Find-Element "Entries 13${dash}13 of 13 saved" }
    Click-Timeline 'Inspect timeline entry 13'
    $null = Wait-Until 'the SFTP hit shows its captured context' {
        (Read-NativeDocumentText (Find-Element 'Timeline source context')) -like '*untimestamped source context*application failure*retry detail*'
    }
    Click-Timeline 'Open original log line'
    $null = Wait-Until 'the original SFTP log opens at line two' {
        (Find-Element 'Saved SSH log snapshot') -and (Find-Element 'Opened at line 2') -and
            (Read-DisplayedHealthLog $window) -like '*application failure*'
    }
    Click-Timeline 'Return to SSH log timeline'
    $null = Wait-Until 'return restores the same page and selected hit' {
        (Find-Element "Entries 13${dash}13 of 13 saved") -and (Find-Element 'Open original log line' $button)
    }
    $original = [IO.File]::ReadAllText($source)
    [IO.File]::WriteAllText($source, $original.Replace('10:30:12Z', '10:30:13Z'), [Text.UTF8Encoding]::new($false))
    Click-Timeline 'Open original log line'
    $null = Wait-Until 'a replaced entry is rejected' { Find-Element 'The source entry no longer matches the timeline timestamp' }
    Click-Timeline 'Return to SSH log timeline'

    Click-Timeline 'Return to diagnostics overview'
    Click-Timeline ('Open saved diagnostic' + [char]0x2026)
    $picker = Wait-OwnedDialog 'Open saved diagnostic'
    $null = Wait-Until 'choose the timeline from the picker' {
        [FixtureDialog]::SetCommonDialogFilename($picker, $report) -or [FixtureDialog]::SetFilename($picker, $report, '')
    }
    $null = Wait-Until 'open the picked report' { [FixtureDialog]::ClickButton($picker, 1) }
    $null = Wait-Until 'the diagnostic picker reopens the timeline' {
        (Find-Element 'Saved SSH log timeline') -and (Find-Element "Entries 1${dash}12 of 13 saved")
    }
} catch {
    throw "$($_.Exception.Message)$([char]10)$($_.ScriptStackTrace)"
} finally {
    Close-FixtureApp $app
}
