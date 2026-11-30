[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/ssh-log-follow.ps1')
Add-Type -Path (Join-Path $PSScriptRoot 'support/save-dialog.cs')
$env:W11TERM_HEALTH_PICKER_SMOKE_DIR = $State
$saved = Join-Path $State 'saved-journal.txt'
$checkbox = [System.Windows.Automation.ControlType]::CheckBox
$dot = ' ' + [char]0xb7 + ' '
$dash = [char]0x2013
$invariant = [Globalization.CultureInfo]::InvariantCulture

function Click-Snapshot([string]$Name) {
    $search = @{ scroll = $null }
    Invoke-Button (Wait-Until "enabled '$Name'" {
        $target = Find-Element $Name $button
        if (!$target -or !$target.Current.IsEnabled) { return }
        if ($target.Current.IsOffscreen) { Move-NativeControlIntoView $target $search }
        else { $target }
    })
}

function Open-SnapshotInPicker {
    Click-Snapshot 'Return to diagnostics overview'
    Click-Snapshot ('Open saved diagnostic' + [char]0x2026)
    $picker = Wait-OwnedDialog 'Open saved diagnostic'
    $null = Wait-Until 'enter the log snapshot path' {
        [FixtureDialog]::SetFilename($picker, $saved, '') -or [FixtureDialog]::SetCommonDialogFilename($picker, $saved)
    }
    $null = Wait-Until 'choose the log snapshot' { [FixtureDialog]::ClickButton($picker, 1) }
}

function Check-LastPage {
    $null = Wait-Until 'the saved log is indexed through the final entry' {
        (Find-Element 'Saved SSH log snapshot') -and
            (Find-Element "Lines 19970${dash}20001 of 20001") -and
            (Read-DisplayedHealthLog $window) -like '*last archived event*'
    }
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--open-health-log',('"' + $saved + '"')) -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    Check-LastPage
    $format = 'yyyy-MM-dd HH:mm:ss zzz'
    $from = [DateTimeOffset]::Parse('2026-01-01T00:05:00Z', $invariant).ToLocalTime().ToString($format, $invariant)
    $before = [DateTimeOffset]::Parse('2026-01-01T00:10:00Z', $invariant).ToLocalTime().ToString($format, $invariant)
    $null = Wait-Until 'source and historical bounds are visible offline' {
        (Find-Element 'SSH test@example:2222') -and (Find-Element 'Systemd journal for worker.service') -and
            (Find-Element "From $from${dot}Before $before")
    }
    Click-Snapshot 'First log page'
    $first = Local-LogTimestamp '2026-01-01T00:05:00Z' '.123'
    $null = Wait-Until 'first page shows Windows local timestamps' {
        (Find-Element "Lines 1${dash}32 of 20001") -and (Read-DisplayedHealthLog $window) -like "*$first INFO first archived event*"
    }
    $clock = Wait-Until 'local timestamp toggle' { Find-Element 'Windows local timestamps' $checkbox }
    $clock.GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern).Toggle()
    $null = Wait-Until 'the snapshot shows its saved timestamps when local conversion is off' {
        (Read-DisplayedHealthLog $window) -like '*2026-01-01T00:05:00.123Z INFO first archived event*'
    }
    $field = Wait-Until 'saved log search field' { Find-Element 'Find in ssh log snapshot' }
    $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('archived event')
    Click-Snapshot 'Find'
    $null = Wait-Until 'search reaches both ends of the capture' { Find-Element "Match 1 of 2${dot}line 1" }
    Click-Snapshot 'Next match'
    $null = Wait-Until 'search jumps from the first page to the last match' {
        (Find-Element "Match 2 of 2${dot}line 20001") -and (Read-DisplayedHealthLog $window) -like '*last archived event*'
    }

    Open-SnapshotInPicker
    Check-LastPage
    Click-Snapshot 'Return to diagnostics overview'
    Click-Snapshot 'Reopen saved-journal.txt'
    Check-LastPage

    $windowId = ((Control @('list-windows')).windows | Select-Object -First 1).window_id
    $invalid = Join-Path $State 'invalid-log.txt'
    $rejected = & $Cli --pid $app.Id open-diagnostic --window $windowId --kind health-log --file $invalid | ConvertFrom-Json
    if ($LASTEXITCODE -eq 0 -or $rejected.ok -or $rejected.error -notmatch 'SSH log header') {
        throw "The control surface accepted a malformed log snapshot"
    }
    $opened = Control @('open-diagnostic','--window',"$windowId",'--kind','health-log','--file',$saved)
    if ($opened.kind -cne 'health-log' -or $opened.comparison) { throw 'The control surface misidentified the saved log' }
    Check-LastPage
    if ((Control @('list')).sessions.Count -ne 0) { throw 'Opening saved logs created a terminal session' }
} catch {
    throw "$($_.Exception.Message)$([char]10)$($_.ScriptStackTrace)"
} finally {
    Close-FixtureApp $app
}
