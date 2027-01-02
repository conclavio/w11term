[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'support/native-ui.ps1')
$env:W11TERM_DATA_DIR = Join-Path $State 'data'
$env:W11TERM_SETTINGS_PATH = Join-Path $State 'appearance.json'
$env:W11TERM_UI_SMOKE = '1'
$env:W11TERM_SCROLLBAR_SMOKE = $State
$gate = [IO.File]::ReadAllText((Join-Path $State 'output-gate'))
$profiles = Join-Path $State 'profiles.json'
[IO.File]::WriteAllText($env:W11TERM_SETTINGS_PATH, '{"shortcuts":{"command_palette":"F7","focus_left":"F6","focus_right":"F8","scroll_up_line":"F9","scroll_down_line":"F10"},"interaction":{"copyOnSelect":false}}')
$esc = [char]27
$no = [System.Windows.Automation.ScrollAmount]::NoAmount

function Reader([string]$Name) {
    Wait-Until "native terminal document for '$Name'" {
        Find-Element ('Terminal ' + [char]0xb7 + ' ' + $Name) ([System.Windows.Automation.ControlType]::Document)
    }
}
function Visible($Document) {
    $pattern = $Document.GetCurrentPattern([System.Windows.Automation.TextPattern]::Pattern)
    $pattern.GetVisibleRanges()[0].GetText(-1)
}
function Top-WireRow($Document) {
    $content = Visible $Document
    if ($content -notmatch '^wire-(\d{3})') { throw "No numbered top row in '$content'" }
    [int]$Matches[1]
}
function Live-Jump {
    Find-Element 'Jump to live output' ([System.Windows.Automation.ControlType]::Button) -Visible
}
function Get-EnabledHistoryJump([string]$Direction) {
    $item = Find-Element "Jump $Direction in scrollback" ([System.Windows.Automation.ControlType]::Button) -Visible
    if ($item -and $item.Current.IsEnabled) { $item }
}
function Set-ScrollbackPositionQuery([string]$Query, [int]$Below) {
    $editor = Wait-PickerEditor 'Go to scrollback position' "enter '$Query'"
    $editor.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue($Query)
    $null = Wait-Until "preview $Below rows above live for '$Query'" {
        $row = Find-Element "$Below rows above live    Enter" ([System.Windows.Automation.ControlType]::Button)
        $row -and $row.Current.IsEnabled
    }
}
function Wait-LiveJump([int]$Below) {
    $label = [char]0x2193 + ' Live ' + [char]0xb7 + " $Below"
    Wait-Until "enabled footer '$label'" {
        try {
            $jump = Live-Jump
            if ($jump -and $jump.Current.IsEnabled -and
                (Find-Element $label ([System.Windows.Automation.ControlType]::Text))) { $jump }
        } catch {
            if (!(Test-RetiredNativeProvider $_)) { throw }
        }
    }
}
function Send-To([int]$Pane, [string]$Text) {
    $b64 = [Convert]::ToBase64String([Text.Encoding]::UTF8.GetBytes($Text))
    $null = Control @('send-text','--pane',"$Pane",'--no-paste','--base64',$b64)
}
function Gesture([int]$Pane, [string]$Gesture) {
    $pending = Join-Path $State 'staged-pointer'
    $request = Join-Path $State 'rail-pointer'
    [IO.File]::WriteAllText($pending, "$Pane $Gesture")
    [IO.File]::Move($pending, $request)
    $null = Wait-Until "completion of '$Gesture' on pane $Pane" { ![IO.File]::Exists($request) }
}
function Geometry {
    $items = (Control @('list')).sessions | Sort-Object id | Select-Object id,tab_id,window_id,cols,rows,connection_generation
    $items | ConvertTo-Json -Compress
}

# Only the focused pane has a UIA document. Check focus before switching to
# inspect its neighbor, then reacquire the document after each switch.
function Focus-Reader([int]$Pane) {
    if ($Pane -eq $ssh) { Press-Key 0x75 } else { Press-Key 0x77 }
    Wait-Focus $Pane
    if ($Pane -eq $ssh) { Reader 'palette-ssh' } else { Reader 'Palette PowerShell' }
}
function Test-LinkedPages([switch]$Alternate) {
    $page = ((Control @('list')).sessions | Where-Object id -eq $ssh).rows - 1
    if ($localBefore -notmatch '^local-row-(\d{3})') { throw 'Expected numbered PowerShell output' }
    $expected = 'local-row-{0:D3}' -f ([int]$Matches[1] - $page)
    $left = Reader 'palette-ssh'
    Gesture $ssh 'linked-page-up'
    Wait-Focus $ssh
    if (!$Alternate) {
        $null = Wait-Until 'SSH clamps independently at its first row' { (Top-WireRow $left) -eq 0 }
    }
    $right = Focus-Reader $local
    $null = Wait-Until 'PowerShell moves a full keyboard page despite the SSH boundary' {
        (Visible $right).StartsWith($expected)
    }
    $left = Focus-Reader $ssh
    Gesture $ssh 'linked-page-down'
    Wait-Focus $ssh
    if ($Alternate) {
        if (!(Visible $left).Contains('alternate-proof')) { throw 'Linked paging disturbed the SSH alternate screen' }
    } else {
        $null = Wait-Until 'SSH pages down from its clamped position' { (Top-WireRow $left) -eq $page }
    }
    $right = Focus-Reader $local
    $null = Wait-Until 'linked page down restores PowerShell' { (Visible $right) -ceq $localBefore }
    if ($Alternate) {
        # The exact SSH byte check also guards against a wheel-to-arrow fallback.
        Gesture $local 'enter'
        Gesture $local 'linked-wheel-up'
        Gesture $local 'linked-wheel-down'
        Gesture $local 'leave'
        Wait-Focus $local
    }
    Focus-Reader $ssh
}
function Test-LinkedWheel([int]$Top) {
    Add-Type -AssemblyName System.Windows.Forms
    $lines = [System.Windows.Forms.SystemInformation]::MouseWheelScrollLines
    if ($lines -eq -1) { $lines = ((Control @('list')).sessions | Where-Object id -eq $local).rows - 1 }
    if (!$lines) { return (Reader 'palette-ssh') } # Wheel scrolling disabled in Windows.
    $right = Focus-Reader $local
    Gesture $local 'enter'
    # Plain WM_MOUSEWHEEL to the fixture HWND only. The linked gesture must
    # move the hovered pane by this same amount and scroll SSH as well.
    if (![FixtureMessages]::PostMessage($window, 0x20A, [UIntPtr]::new([uint32](120 -shl 16)), [IntPtr]::Zero)) {
        throw 'Could not post the unmodified wheel notch'
    }
    $plain = Wait-Until 'ordinary wheel scrolls PowerShell' {
        $text = Visible $right
        if ($text -cne $localBefore) { $text }
    }
    Wait-Focus $local
    $right.GetCurrentPattern([System.Windows.Automation.ScrollPattern]::Pattern).SetScrollPercent(-1, 100)
    $null = Wait-Until 'restore PowerShell to live for the linked notch' { (Visible $right) -ceq $localBefore }
    $left = Focus-Reader $ssh
    if ((Top-WireRow $left) -ne $Top) { throw 'Ordinary PowerShell wheel scrolled SSH' }
    $right = Focus-Reader $local
    Gesture $local 'enter'
    Gesture $local 'linked-wheel-up'
    Wait-Focus $local
    $null = Wait-Until 'linked wheel respects the usual PowerShell notch' { (Visible $right) -ceq $plain }
    $left = Focus-Reader $ssh
    $null = Wait-Until 'SSH scrolls the same number of rows' { (Top-WireRow $left) -eq [Math]::Max(0, $Top - $lines) }
    $right = Focus-Reader $local
    Gesture $local 'enter'
    Gesture $local 'linked-wheel-down'
    Gesture $local 'leave'
    Wait-Focus $local
    $null = Wait-Until 'linked wheel returns PowerShell to live' { (Visible $right) -ceq $localBefore }
    $left = Focus-Reader $ssh
    $null = Wait-Until 'linked wheel returns SSH to live' { (Top-WireRow $left) -eq $Top }
    $left
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh','--cols','124','--rows','24') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $ssh = ((Control @('list')).sessions | Where-Object label -eq 'palette-ssh').id
    $null = Control @('wait-for-text','--pane',"$ssh",'--timeout','15','wire-199')
    Run-Palette 'Split right with Palette PowerShell'
    $local = Wait-Until 'neighboring PowerShell' { ((Control @('list')).sessions | Where-Object label -eq 'Palette PowerShell').id }
    Wait-Focus $local
    $null = Control @('wait-for-text','--pane',"$local",'--timeout','15','PS ')
    Send-To $local ('function global:prompt { "PS fixture> " }; $global:railPid=$PID; 1..160 | % { "local-row-{0:D3}" -f $_ }; "local-end-"+"ready"' + [char]13)
    $null = Control @('wait-for-text','--pane',"$local",'--regex','--timeout','15','local-end-ready *\r?\nPS fixture>')
    $localBefore = Visible (Reader 'Palette PowerShell')
    Press-Key 0x75
    Wait-Focus $ssh
    $document = Reader 'palette-ssh'
    $scroll = $document.GetCurrentPattern([System.Windows.Automation.ScrollPattern]::Pattern)
    $null = Wait-Until 'live scrollable SSH viewport' {
        $scroll.Current.VerticallyScrollable -and $scroll.Current.VerticalScrollPercent -eq 100 -and (Visible $document).Contains('wire-199')
    }
    if ($scroll.Current.HorizontallyScrollable -or $scroll.Current.HorizontalScrollPercent -ne -1 -or
        $scroll.Current.VerticalViewSize -le 0 -or $scroll.Current.VerticalViewSize -ge 100) { throw 'Unexpected scroll range on primary screen' }
    $geometry = Geometry
    $initialLiveTop = Top-WireRow $document
    $scroll.SetScrollPercent(-1, 0)
    $null = Wait-Until 'oldest retained numbered row' { (Top-WireRow $document) -eq 0 -and $scroll.Current.VerticalScrollPercent -eq 0 }
    $scroll.Scroll($no, [System.Windows.Automation.ScrollAmount]::SmallIncrement)
    $null = Wait-Until 'one row below the oldest' { (Top-WireRow $document) -eq 1 }
    $document = Test-LinkedPages
    $scroll = $document.GetCurrentPattern([System.Windows.Automation.ScrollPattern]::Pattern)
    $scroll.SetScrollPercent(-1, 50)
    $null = Wait-Until 'middle of SSH history' {
        $top = Top-WireRow $document
        $top -gt 60 -and $top -lt 130 -and [Math]::Abs($scroll.Current.VerticalScrollPercent - 50) -le 1
    }
    $middle = Top-WireRow $document
    Press-Key 0x78 # F9 scrolls the focused pane up one line.
    $null = Wait-Until 'SSH moves up exactly one row' { (Top-WireRow $document) -eq ($middle - 1) }

    Press-Key 0x77
    Wait-Focus $local
    $localDoc = Reader 'Palette PowerShell'
    if ((Visible $localDoc) -cne $localBefore) { throw 'SSH line scrolling moved PowerShell' }
    if ($localBefore -notmatch '^local-row-(\d{3})') { throw 'Expected a numbered PowerShell row' }
    $previous = 'local-row-{0:D3}' -f ([int]$Matches[1] - 1)
    Press-Key 0x78
    $null = Wait-Until 'PowerShell moves up exactly one row' { (Visible $localDoc).StartsWith($previous) }

    Press-Key 0x75
    Wait-Focus $ssh
    $document = Reader 'palette-ssh'
    if ((Top-WireRow $document) -ne ($middle - 1)) { throw 'PowerShell line scrolling moved SSH' }
    Run-Palette 'Scroll down one line    F10'
    Wait-Focus $ssh
    $document = Reader 'palette-ssh'
    $null = Wait-Until 'palette restores the original SSH row' { (Top-WireRow $document) -eq $middle }

    Press-Key 0x77
    Wait-Focus $local
    $localDoc = Reader 'Palette PowerShell'
    if (!(Visible $localDoc).StartsWith($previous)) { throw 'SSH palette action moved PowerShell' }
    Press-Key 0x79 # F10 returns to live PowerShell output.
    $null = Wait-Until 'live PowerShell hides the jump for the scrolled SSH neighbor' {
        (Visible $localDoc) -ceq $localBefore -and !(Live-Jump)
    }
    # Leave PowerShell one row back so a jump affecting both splits would be observable.
    Press-Key 0x78
    $null = Wait-Until 'PowerShell parked above its tail' { (Visible $localDoc).StartsWith($previous) }
    $parked = Visible $localDoc
    Press-Key 0x75
    Wait-Focus $ssh
    $document = Reader 'palette-ssh'
    $scroll = $document.GetCurrentPattern([System.Windows.Automation.ScrollPattern]::Pattern)
    if ((Top-WireRow $document) -ne $middle) { throw 'PowerShell line down moved SSH' }

    $contextLabel = 'Jump to command output ' + [char]0xb7 + ' fixture build'
    $contextButton = [System.Windows.Automation.ControlType]::Button
    Invoke-Button (Wait-Until 'command context for the numbered output' {
        Find-Element $contextLabel $contextButton
    })
    $null = Wait-Until 'command context jumps to the beginning without changing the grid' {
        (Top-WireRow $document) -eq 0 -and !(Find-Element $contextLabel $contextButton)
    }
    if ((Geometry) -cne $geometry) { throw 'Command context resized or moved a pane' }
    $scroll.SetScrollPercent(-1, 90)
    $null = Wait-Until 'viewport beyond the completed command has no header' {
        (Top-WireRow $document) -gt 145 -and !(Find-Element $contextLabel $contextButton)
    }
    $scroll.SetScrollPercent(-1, 50)
    $null = Wait-Until 'scrolled command context is restored' {
        [Math]::Abs($scroll.Current.VerticalScrollPercent - 50) -le 1 -and
            (Find-Element $contextLabel $contextButton)
    }
    $anchored = Visible $document
    $below = $initialLiveTop - (Top-WireRow $document)
    $null = Wait-LiveJump $below
    [IO.File]::Delete($gate)
    $null = Control @('wait-for-text','--pane',"$ssh",'--timeout','15','wire-202')
    if ((Visible $document) -cne $anchored) { throw 'Unsolicited SSH output moved the scrolled viewport' }
    # The gate releases exactly three more rows, wire-200 through wire-202.
    Invoke-Button (Wait-LiveJump ($below + 3))
    $null = Wait-Until 'footer jump returns to the new live SSH tail and disappears' {
        (Visible $document).Contains('wire-202') -and $scroll.Current.VerticalScrollPercent -eq 100 -and !(Live-Jump)
    }
    Wait-Focus $ssh
    Invoke-Button (Wait-Until 'Back is available at the live edge' {
        $back = Get-EnabledHistoryJump 'back'
        if ($back -and !(Get-EnabledHistoryJump 'forward') -and
            $back.Current.HelpText -like "*$($below + 3) rows above live output") { $back }
    })
    $null = Wait-Until 'Back restores the exact SSH viewport from before the live jump' {
        (Visible $document) -ceq $anchored -and (Live-Jump)
    }
    Wait-Focus $ssh
    Invoke-Button (Wait-Until 'Forward is available beside Live in history' {
        $forward = Get-EnabledHistoryJump 'forward'
        if ($forward -and $forward.Current.HelpText -like '*Live output') { $forward }
    })
    $null = Wait-Until 'Forward follows the new live tail and leaves only Back enabled' {
        (Visible $document).Contains('wire-202') -and $scroll.Current.VerticalScrollPercent -eq 100 -and
            (Get-EnabledHistoryJump 'back') -and !(Live-Jump) -and !(Get-EnabledHistoryJump 'forward')
    }
    Wait-Focus $ssh
    if ((Geometry) -cne $geometry) { throw 'Footer navigation changed pane geometry or sessions' }

    # Use the actual live top after the three gated rows arrived.
    $tail = Top-WireRow $document
    $position = 'Go to scrollback position'
    $go = $position + [char]0x2026
    $edit = [System.Windows.Automation.ControlType]::Edit
    Run-Palette $go
    Set-ScrollbackPositionQuery '19' 19
    $field = Wait-PickerEditor $position 'replace a valid preview with an out-of-range value'
    $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('99999')
    $null = Wait-Until 'out-of-range input clears the previous target' {
        !(Find-Element '19 rows above live    Enter' $contextButton)
    }
    Press-Key 13
    Set-ScrollbackPositionQuery '27' 27
    Press-Key 13
    $null = Wait-Until 'absolute position is measured from live output' {
        !(Find-Element $position $edit) -and (Top-WireRow (Reader 'palette-ssh')) -eq ($tail - 27)
    }
    Wait-Focus $ssh
    Run-Palette $go
    Set-ScrollbackPositionQuery '12' 12
    Press-Key 27
    $null = Wait-Until 'Esc leaves the exact SSH row in place' {
        !(Find-Element $position $edit) -and (Top-WireRow (Reader 'palette-ssh')) -eq ($tail - 27)
    }
    Run-Palette $go
    Set-ScrollbackPositionQuery '+5' 22
    Press-Key 13
    $null = Wait-Until 'positive distance moves down five rows from the current viewport' {
        !(Find-Element $position $edit) -and (Top-WireRow (Reader 'palette-ssh')) -eq ($tail - 22)
    }
    $document = Reader 'palette-ssh'
    Invoke-Button (Wait-Until 'Back after a relative jump' {
        $back = Get-EnabledHistoryJump 'back'
        if ($back -and $back.Current.HelpText -like '*27 rows above live output') { $back }
    })
    $null = Wait-Until 'Back restores the absolute target' { (Top-WireRow $document) -eq ($tail - 27) }
    Invoke-Button (Wait-Until 'Back after an absolute jump' {
        $back = Get-EnabledHistoryJump 'back'
        if ($back -and $back.Current.HelpText -like '*Live output') { $back }
    })
    $null = Wait-Until 'only the two committed jumps were recorded' {
        (Top-WireRow $document) -eq $tail -and !(Live-Jump)
    }
    Wait-Focus $ssh
    if ((Geometry) -cne $geometry) { throw 'Position jumps changed pane geometry or sessions' }
    $localDoc = Focus-Reader $local
    if ((Visible $localDoc) -cne $parked) { throw 'SSH footer navigation moved the PowerShell viewport' }
    $null = Wait-Until 'the focused PowerShell split has its own Live button and no SSH history actions' {
        (Live-Jump) -and !(Get-EnabledHistoryJump 'back') -and !(Get-EnabledHistoryJump 'forward')
    }
    $localDoc.GetCurrentPattern([System.Windows.Automation.ScrollPattern]::Pattern).SetScrollPercent(-1, 100)
    $null = Wait-Until 'PowerShell restored after SSH jump' { (Visible $localDoc) -ceq $localBefore }
    $document = Focus-Reader $ssh
    $scroll = $document.GetCurrentPattern([System.Windows.Automation.ScrollPattern]::Pattern)
    Gesture $ssh 'drag-up'
    $null = Wait-Until 'thumb drag to oldest row' { (Top-WireRow $document) -eq 0 }
    Gesture $ssh 'drag-down'
    $null = Wait-Until 'thumb drag to live output' { (Visible $document).Contains('wire-202') }
    $liveTop = Top-WireRow $document
    $rows = ((Control @('list')).sessions | Where-Object id -eq $ssh).rows
    Gesture $ssh 'page-up'
    $null = Wait-Until 'one track click scrolls up a page' {
        (Top-WireRow $document) -eq ($liveTop - $rows) -and $scroll.Current.VerticalScrollPercent -lt 100
    }
    $scroll.SetScrollPercent(-1, 0)
    $null = Wait-Until 'SSH thumb at oldest before clicking in background' { (Top-WireRow $document) -eq 0 }
    Press-Key 0x77
    Wait-Focus $local
    $localDoc = Reader 'Palette PowerShell'
    if ((Visible $localDoc) -cne $localBefore) { throw 'Scrolling SSH moved the PowerShell viewport' }
    Gesture $ssh 'drag-down'
    Wait-Focus $local
    if ((Visible $localDoc) -cne $localBefore) { throw 'Background SSH scrollbar changed the focused pane' }
    Press-Key 0x75
    Wait-Focus $ssh
    $document = Reader 'palette-ssh'
    $scroll = $document.GetCurrentPattern([System.Windows.Automation.ScrollPattern]::Pattern)
    $null = Wait-Until 'background thumb brought only SSH back to live' {
        $scroll.Current.VerticalScrollPercent -eq 100 -and (Visible $document).Contains('wire-202')
    }
    $document = Test-LinkedWheel $liveTop
    $scroll = $document.GetCurrentPattern([System.Windows.Automation.ScrollPattern]::Pattern)
    Press-Key 0x78
    $null = Wait-LiveJump 1
    Send-To $ssh ($esc + '[?1049h' + $esc + '[Halternate-proof')
    $null = Wait-Until 'alternate screen exposes no scrollable history' {
        (Visible $document).Contains('alternate-proof') -and !$scroll.Current.VerticallyScrollable -and
            $scroll.Current.VerticalScrollPercent -eq -1 -and $scroll.Current.VerticalViewSize -eq 100 -and
            !(Live-Jump) -and !(Get-EnabledHistoryJump 'back') -and !(Get-EnabledHistoryJump 'forward')
    }
    # The fixture checks the exact SSH input stream, including here where scrolling is unavailable.
    Press-Key 0x78
    Press-Key 0x79
    $document = Test-LinkedPages -Alternate
    $scroll = $document.GetCurrentPattern([System.Windows.Automation.ScrollPattern]::Pattern)
    $refused = $false
    try { $scroll.SetScrollPercent(-1, 0) } catch [System.Management.Automation.MethodInvocationException] { $refused = $true }
    if (!$refused -or !(Visible $document).Contains('alternate-proof')) { throw 'Alternate screen accepted a scrollback request' }
    Send-To $ssh ($esc + '[?1049l')
    $null = Wait-Until 'restored primary scroll position' {
        $scroll.Current.VerticallyScrollable -and (Top-WireRow $document) -eq ($liveTop - 1)
    }
    Invoke-Button (Wait-LiveJump 1)
    $null = Wait-Until 'live after returning from alternate screen' {
        $scroll.Current.VerticalScrollPercent -eq 100 -and (Visible $document).Contains('wire-202') -and !(Live-Jump)
    }
    if ((Geometry) -cne $geometry) { throw 'The rail changed pane geometry, IDs or SSH generation' }
    Press-Key 0x77
    Wait-Focus $local
    Send-To $local ('"same-local-" + ($railPid -eq $PID)' + [char]13)
    $null = Control @('wait-for-text','--pane',"$local",'--regex','--timeout','15','same-local-True *\r?\nPS fixture>')

    Press-Key 0x75
    Wait-Focus $ssh
    Run-Palette 'SFTP files'
    $button = [System.Windows.Automation.ControlType]::Button
    $edit = [System.Windows.Automation.ControlType]::Edit
    $null = Wait-Until 'remote directory listing' { Find-Element 'knot.txt' $button }
    Invoke-Button (Wait-Until 'filter action' { Find-Element ('Filter filenames' + [char]0x2026) $button })
    $field = Wait-Until 'filename filter receives keyboard focus' {
        $item = Find-Element 'Filter filenames' $edit
        if ($item -and $item.Current.HasKeyboardFocus) { $item }
    }
    $value = $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern)
    $null = Press-FocusedKey 0x4b
    $null = Wait-Until 'first typed character filters filenames' {
        $value.Current.Value -ieq 'k' -and (Find-Element 'knot.txt' $button) -and (Find-Element 'kept.txt' $button)
    }
    Gesture $local 'page-up'
    $null = Press-FocusedKey 0x45
    $null = Wait-Until 'filename filter keeps focus and receives the next character' {
        $field.Current.HasKeyboardFocus -and $value.Current.Value -ieq 'ke' -and
            (Find-Element 'kept.txt' $button) -and !(Find-Element 'knot.txt' $button)
    }
    Wait-Focus $ssh
    if ((Control @('get-text','--pane',"$local")).text -match 'PS fixture> *[kKeE]+ *(\r?\n|$)') {
        throw 'Filename-filter keystrokes appeared in PowerShell'
    }
    Invoke-Button (Wait-Until 'Done editing the filter' { Find-Element 'Done' $button })
    $null = Wait-Until 'filename editor closed' { !(Find-Element 'Filter filenames' $edit) }
    Press-Key 0x77
    Wait-Focus $local
    $localDoc = Reader 'Palette PowerShell'
    $localScroll = $localDoc.GetCurrentPattern([System.Windows.Automation.ScrollPattern]::Pattern)
    if ($localScroll.Current.VerticalScrollPercent -ge 100) { throw 'Clicking the background rail did not scroll PowerShell' }
} catch {
    throw "$_ at $($_.ScriptStackTrace)"
} finally {
    [IO.File]::Delete($gate)
    Close-FixtureApp $app
}
