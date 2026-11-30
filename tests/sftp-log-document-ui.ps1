[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'support/native-ui.ps1')
$env:W11TERM_DATA_DIR = Join-Path $State 'data'
$env:W11TERM_SETTINGS_PATH = Join-Path $State 'appearance.json'
$profiles = Join-Path $State 'profiles.json'
$button = [System.Windows.Automation.ControlType]::Button
$fixture = [IO.File]::ReadAllText((Join-Path $State 'fixture-root'))
$disk = Join-Path (Join-Path $fixture 'shell directory') 'server.log'
$utf8 = [Text.UTF8Encoding]::new($false)
$invariant = [Globalization.CultureInfo]::InvariantCulture
$winter = '2026-01-01T00:05:00.001020300Z'
$summer = '2026-07-01T00:05:00.001020300Z'

function Shown-Time([string]$Stamp) {
    $instant = [DateTimeOffset]::Parse($Stamp.Substring(0, 19) + 'Z', $invariant)
    $local = $instant.ToLocalTime()
    $local.ToString("yyyy-MM-dd'T'HH:mm:ss", $invariant) +
        $Stamp.Substring(19, 10) + $local.ToString('zzz', $invariant)
}

function Click([string]$Name) {
    Invoke-Button (Wait-Until "enabled '$Name'" {
        $b = Find-Element $Name $button
        if ($b -and $b.Current.IsEnabled) { $b }
    })
}

function Wait-Log([string]$Marker) {
    $null = Wait-Until "log lines include '$Marker'" {
        $field = Find-Element 'Log lines'
        if ($field -and $field.Current.AutomationId -eq 'sftp-log-lines') {
            $text = $field.GetCurrentPattern([System.Windows.Automation.TextPattern]::Pattern).DocumentRange.GetText(-1)
            $text.Contains($Marker)
        }
    }
}

function Expect-LogStyle {
    $field = Wait-Until 'selectable log text' { Find-Element 'Log lines' }
    $document = $field.GetCurrentPattern([System.Windows.Automation.TextPattern]::Pattern).DocumentRange
    $font = $document.GetAttributeValue([System.Windows.Automation.TextPattern]::FontNameAttribute)
    if ($font -cne 'Consolas') { throw "Unexpected log font: $font" }
    $foreground = $document.GetAttributeValue([System.Windows.Automation.TextPattern]::ForegroundColorAttribute)
    if ($foreground -ne [System.Windows.Automation.TextPattern]::MixedAttributeValue) {
        throw "Expected different foreground colors in the log runs, got $foreground"
    }
}
function Search([string]$Text) {
    $field = Wait-Until 'log query field' { Find-Element 'Find in log snapshot' }
    $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue($Text)
    Click 'Find'
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $pane = (Control @('list')).sessions[0]
    $null = Control @('wait-for-text','--pane',"$($pane.id)",'--timeout','15','src/trace.rs')
    Invoke-Button (Get-NativeMenuAction 'Tab menu' 'Open files here' -Submenu 'Panes')
    Click 'server.log'
    Invoke-SftpEntryAction ('Open full log' + [char]0x2026)
    Wait-Log 'end-of-log'
    Wait-Log ((Shown-Time $summer) + ' ERROR [redacted] late marker')
    Expect-LogStyle
    $null = Wait-Until 'last page has 10,000 lines' { Find-Element ("Lines 9985" + [char]0x2013 + "10000 of 10000") }
    Search (Shown-Time $winter)
    $null = Wait-Until 'search uses the displayed winter offset and date' { Find-Element 'Match on line 1' }
    Wait-Log ((Shown-Time $winter) + ' ERROR [redacted] early marker')
    $clock = Wait-Until 'Windows timestamp checkbox' {
        Find-Element 'Windows local timestamps' ([System.Windows.Automation.ControlType]::CheckBox)
    }
    $clock.GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern).Toggle()
    Wait-Log "$winter ERROR [redacted] early marker"
    $null = Wait-Until 'the old search result is cleared' { !(Find-Element 'Match on line 1') }
    Search $winter
    $null = Wait-Until 'search uses the original timestamp while local time is off' { Find-Element 'Match on line 1' }
    $clock = Find-Element 'Windows local timestamps' ([System.Windows.Automation.ControlType]::CheckBox)
    $clock.GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern).Toggle()
    Wait-Log ((Shown-Time $winter) + ' ERROR [redacted] early marker')
    Search '[redacted]'
    $null = Wait-Until 'whole-file match on first line' { Find-Element 'Match on line 1' }
    Wait-Log 'early marker'
    Click 'Next match'
    $null = Wait-Until 'next match on later page' { Find-Element 'Match on line 9999' }
    Wait-Log 'late marker'
    Click 'Previous match'
    Wait-Log 'early marker'
    Click 'Next page'
    Wait-Log 'heartbeat number 49'
    Click 'Last page'
    Wait-Log 'end-of-log'
    Click 'First page'
    Wait-Log 'early marker'
    $delta = (1..26 | ForEach-Object { "$summer live append $_" }) -join "`n"
    [IO.File]::AppendAllText($disk, "$delta`n", $utf8)
    $notice = 'New log output (' + $utf8.GetByteCount("$delta`n") + ' bytes). Follow to see it.'
    $null = Wait-Until 'paused log notices new bytes' { Find-Element $notice }
    Wait-Log 'early marker'
    if (Find-Element 'Pause follow' $button) { throw 'The log started following while paused' }

    Click 'Follow log'
    Wait-Log ((Shown-Time $summer) + ' live append 26')
    $null = Wait-Until 'the last line was brought into the viewport' {
        $field = Find-Element 'Log lines'
        if ($field) {
            $scroll = Find-NativeVerticalScroll $field
            $scroll -and $scroll.Current.VerticalScrollPercent -ge 99.5
        }
    }
    Click 'Pause follow'
    Click 'First page'
    Wait-Log 'early marker'
    [IO.File]::WriteAllText($disk, "new log file`n", $utf8)
    $null = Wait-Until 'shorter file while paused' {
        Find-Element 'The remote log became shorter. Follow to open the current log.'
    }
    Wait-Log 'early marker'
    Click 'Follow log'
    Wait-Log 'new log file'
    $null = Wait-Until 'truncation marker' {
        Find-Element 'Log became shorter. Line numbering restarted.'
    }

    # A different file with the same length must reset the document, too.
    [IO.File]::Move($disk, "$disk.previous")
    [IO.File]::WriteAllText($disk, "same size ok`n", $utf8)
    Wait-Log 'same size ok'
    $null = Wait-Until 'replacement marker' {
        Find-Element 'Log was replaced or rewritten. Line numbering restarted.'
    }
    Click 'Close log'
    $null = Wait-Until 'return to file list' { Find-Element 'server.log' $button }
    $current = (Control @('list')).sessions | Where-Object id -eq $pane.id
    if (!$current.active -or $current.connection_generation -ne $pane.connection_generation) {
        throw 'The log viewer changed the selected SSH connection'
    }
} catch {
    throw "$($_.Exception.Message)$([char]10)$($_.ScriptStackTrace)"
} finally {
    Close-FixtureApp $app
}
