[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'support/native-ui.ps1')
. (Join-Path $PSScriptRoot 'support/cursor-cell.ps1')
. (Join-Path $PSScriptRoot 'support/tab-context.ps1')
$env:W11TERM_DATA_DIR = Join-Path $State 'data'
$env:W11TERM_TEST_COPY_FILE = Join-Path $State 'copied-alert.txt'
$env:W11TERM_SETTINGS_PATH = Join-Path $State 'appearance.json'
[IO.File]::WriteAllText($env:W11TERM_SETTINGS_PATH, '{"shortcuts":{"split_right":"F8","command_palette":"F7","focus_next_unread":"F6","focus_previous_unread":"F4","mark_source_read":"F2","find_alert":"F13"}}')
$profiles = Join-Path $State 'profiles.json'
$peer = [IO.File]::ReadAllText((Join-Path $State 'peer-root'))
$traceDir = Join-Path $peer 'split-inputs'
$esc = [string][char]27
$st = $esc + '\'
$nl = [Environment]::NewLine
$button = [System.Windows.Automation.ControlType]::Button
$text = [System.Windows.Automation.ControlType]::Text
$tabItem = [System.Windows.Automation.ControlType]::TabItem
$dot = " $([char]0xb7) "

function Send-Output([int]$Pane, [string]$Output) {
    $data = [Convert]::ToBase64String([Text.Encoding]::UTF8.GetBytes("notification-fixture:$Output"))
    $null = Control @('send-text','--pane',"$Pane",'--no-paste','--base64',$data)
}
function Notice([string]$Meta, [string]$Body) { "$esc]99;$Meta;$Body$st" }
function Read-Trace([string]$Path) {
    $reader = Open-PeerTraceReader $Path
    try { [Text.Encoding]::UTF8.GetString((Read-PeerTrace $reader)) }
    finally { $reader.Dispose() }
}
function Has-Reply([string]$Path,[string]$Expected) {
    (Read-Trace $Path).Contains($Expected)
}
function Find-Trace([string]$Marker) {
    Wait-Until "SSH channel for $Marker" {
        Get-ChildItem -LiteralPath $traceDir -File | Where-Object {
            (Read-Trace $_.FullName).Contains("notification-fixture:$Marker")
        } | Select-Object -First 1 -ExpandProperty FullName
    }
}
function Open-Inbox([int]$Count) {
    $inbox = Wait-Until "inbox with $Count unread" { Find-Element "Attention inbox, $Count unread" $button }
    Invoke-Button $inbox
    $null = Wait-Until 'native Attention inbox' { Find-Element 'Attention inbox' $text -Visible }
}
function Wait-TabAlerts([string]$Title, [string]$Status) {
    $last = @{ Status = '(tab unavailable)' }
    try {
        $null = Wait-Until "tab '$Title' alert status '$Status'" {
            $tab = Find-Element $Title $tabItem
            if ($tab) {
                $last.Status = $tab.Current.ItemStatus
                return $last.Status -ceq $Status
            }
        }
    } catch { throw "$_ Last tab status: '$($last.Status)'" }
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $left = ((Control @('list')).sessions | Where-Object active).id
    $null = Control @('wait-for-text','--pane',"$left",'--timeout','15','ready')
    Show-CursorWindow
    Press-Key 0x77
    $right = Wait-Until 'focused right SSH split' { ((Control @('list')).sessions | Where-Object { $_.id -ne $left -and $_.active }).id }
    $null = Control @('wait-for-text','--pane',"$right",'--timeout','15','ready')
    Send-Output $left "left-channel$nl"
    Send-Output $right "right-channel$nl"
    $leftTrace = Find-Trace 'left-channel'
    $rightTrace = Find-Trace 'right-channel'
    if ($leftTrace -eq $rightTrace) { throw 'The two panes share a trace file' }

    Send-Output $left (Notice 'i=probe:p=?' '')
    $capability = Notice 'i=probe:p=?' 'a=focus,report:c=1:o=always,unfocused,invisible:p=title,body,buttons,close,alive,?:w=1'
    $null = Wait-Until 'OSC 99 capability reply on the left SSH channel' { Has-Reply $leftTrace $capability }

    Send-Output $left ((Notice 'i=overflow:d=0' 'Never commit') + (Notice 'i=overflow:p=body' ('x' * 4097)) +
        (Notice 'i=overflow:p=close' '') + "overflow-marker$nl")
    $null = Control @('wait-for-text','--pane',"$left",'--timeout','15','overflow-marker')
    Send-Output $left ((Notice 'i=job:d=0:a=-focus,report:c=1' 'Left; build') + "partial-marker$nl")
    $null = Control @('wait-for-text','--pane',"$left",'--timeout','15','partial-marker')
    $null = Wait-Until 'draft has no unread alert' { Find-Element 'Attention inbox, 0 unread' $button }
    Wait-TabAlerts 'palette-ssh' ''
    $local = (Control @('open','--profile','Palette PowerShell','--activate')).pane
    Wait-Focus $local
    Send-Output $right (Notice 'i=job:a=report:c=1' 'Right build')
    $sep = [string][char]0x2028
    $snow = [string][char]0x96ea
    $encoded = [Convert]::ToBase64String([Text.Encoding]::UTF8.GetBytes("Done $snow"))
    Send-Output $left ((Notice 'i=job:p=body:d=0:e=1' $encoded.Substring(0,5)) +
        (Notice 'i=job:p=body:d=0:e=1' $encoded.Substring(5).TrimEnd('=')) +
        (Notice 'i=job:p=buttons' "Open$($sep)Archive job"))
    Wait-TabAlerts 'palette-ssh' '2 unread alerts'
    Wait-TabAlerts 'Palette PowerShell' ''
    Wait-Focus $local
    Run-Palette 'Find alert    F13' -Enter
    $editor = Wait-PickerEditor 'Search alerts' 'search for the left notification'
    $editor.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue("pane:$left type:notification")
    $null = Wait-Until 'search separates notifications with identical Kitty IDs' {
        $hits = @(Get-PickerRows '^(Unread|Read) .*Pane [0-9]+')
        $hits.Count -eq 1 -and $hits[0].Contains('Left') -and $hits[0].Contains("Pane $left")
    }
    $summary = @('Left; build',"Done $snow") -join $dot
    Invoke-Button (Wait-Until 'copy the selected alert' { Find-Element 'Copy selected alert message' $button -Visible })
    $null = Wait-Until 'copy only the summary and return to the same filter' {
        (Read-ClipboardFixture) -ceq $summary -and $editor.Current.HasKeyboardFocus -and
            $editor.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value -ceq "pane:$left type:notification"
    }
    Wait-Focus $local
    Press-Key 13
    Wait-Focus $left
    Wait-TabAlerts 'palette-ssh' '2 unread alerts'
    if ((Has-Reply $leftTrace (Notice 'i=job' '')) -or (Has-Reply $leftTrace (Notice 'i=job:p=close' ''))) {
        throw 'Alert search activated or dismissed a Kitty notification'
    }
    $null = Control @('focus-pane','--pane',"$local")
    Wait-Focus $local
    # Both alerts belong to splits in the background tab. Neither action
    # should acknowledge or activate an OSC 99 notification.
    Run-Palette 'Focus next unread source    F6' -Enter
    Wait-Focus $left
    Press-Key 0x75
    Wait-Focus $right
    Press-Key 0x73
    Wait-Focus $left
    Wait-TabAlerts 'palette-ssh' '2 unread alerts'
    if ((Has-Reply $leftTrace (Notice 'i=job' '')) -or (Has-Reply $rightTrace (Notice 'i=job' ''))) {
        throw 'Focusing an unread source activated its Kitty notification'
    }
    $null = Control @('focus-pane','--pane',"$local")
    Wait-Focus $local
    $null = Control @('move-pane','--pane',"$left",'--target-pane',"$local",'--direction','left')
    Wait-Focus $local
    Wait-TabAlerts 'palette-ssh' '1 unread alert'
    Wait-TabAlerts 'Palette PowerShell' '1 unread alert'
    Open-Inbox 2
    $leftLabel = @('Unread','palette-ssh',"Pane $left",'Left; build',"Done $snow") -join $dot
    $null = Wait-Until 'assembled left notification' { Find-Element $leftLabel $button -Visible }
    [IO.File]::WriteAllText($env:W11TERM_TEST_COPY_FILE, 'before-copy')
    Invoke-Button (Open-Context $leftLabel 'Copy message' -SidebarButton)
    $null = Wait-Until 'inbox copy uses the same summary without changing read state' {
        (Read-ClipboardFixture) -ceq $summary -and (Find-Element $leftLabel $button -Visible) -and
            (Find-Element 'Attention inbox, 2 unread' $button)
    }
    $readLabel = @('Read','palette-ssh',"Pane $left",'Left; build',"Done $snow") -join $dot
    Invoke-Button (Open-Context $leftLabel 'Mark as read' -SidebarButton)
    $null = Wait-Until 'only the left alert changes to read in place' {
        (Find-Element $readLabel $button -Visible) -and (Find-Element 'Attention inbox, 1 unread' $button)
    }
    Wait-TabAlerts 'Palette PowerShell' ''
    Wait-TabAlerts 'palette-ssh' '1 unread alert'
    Invoke-Button (Open-Context $readLabel 'Mark as unread' -SidebarButton)
    $null = Wait-Until 'the same alert is unread again without leaving the inbox' {
        (Find-Element $leftLabel $button -Visible) -and (Find-Element 'Attention inbox, 2 unread' $button)
    }
    Wait-TabAlerts 'Palette PowerShell' '1 unread alert'
    foreach ($trace in $leftTrace,$rightTrace) {
        if ((Has-Reply $trace (Notice 'i=job' '')) -or (Has-Reply $trace (Notice 'i=job:p=close' ''))) {
            throw 'Changing an alert read state activated or dismissed an SSH notification'
        }
    }
    $archive = Wait-Until 'second notification button' { Find-Element "Archive job for Pane $left" $button }
    Invoke-Button $archive
    $leftWire = (Notice 'i=job' '2') + (Notice 'i=job:p=close' '')
    $null = Wait-Until 'activation and close on the left SSH channel' { Has-Reply $leftTrace $leftWire }
    $null = Wait-Until 'inbox stays open with -focus' { Find-Element 'Attention inbox' $text -Visible }
    Wait-TabAlerts 'Palette PowerShell' ''
    Wait-TabAlerts 'palette-ssh' '1 unread alert'
    if (Has-Reply $rightTrace $leftWire) { throw 'Left action reached right shell' }

    $rightLabel = @('Unread','palette-ssh',"Pane $right",'Right build') -join $dot
    $rightRow = Wait-Until 'right notification with the same identifier' { Find-Element $rightLabel $button -Visible }
    Invoke-Button $rightRow
    Wait-Focus $right
    $rightWire = (Notice 'i=job' '') + (Notice 'i=job:p=close' '')
    $null = Wait-Until 'activation and close on the right SSH channel' { Has-Reply $rightTrace $rightWire }
    Wait-TabAlerts 'palette-ssh' ''

    Send-Output $right (Notice 'i=fast:c=1:w=100' 'Expiring notice')
    $null = Wait-Until 'expiry close on the right SSH channel' { Has-Reply $rightTrace (Notice 'i=fast:p=close' '') }
    Send-Output $left (Notice 'i=left-alive:p=alive' '')
    $null = Wait-Until 'left pane has no retained active ids' { Has-Reply $leftTrace (Notice 'i=left-alive:p=alive' '') }

    Send-Output $left (Notice 'i=left-read' 'Left ready')
    Send-Output $right (Notice 'i=right-read' 'Right ready')
    Wait-TabAlerts 'Palette PowerShell' '1 unread alert'
    Wait-TabAlerts 'palette-ssh' '1 unread alert'
    Wait-Focus $right
    $leftUnread = @('Unread','palette-ssh',"Pane $left",'Left ready') -join $dot
    $leftRead = @('Read','palette-ssh',"Pane $left",'Left ready') -join $dot
    $rightUnread = @('Unread','palette-ssh',"Pane $right",'Right ready') -join $dot
    $scopeTitle = 'Alerts for Palette PowerShell'
    Invoke-Button (Open-Context 'Palette PowerShell' 'Show tab alerts')
    $null = Wait-Until 'the clicked background tab owns the scoped inbox' {
        (Find-Element $scopeTitle $text -Visible) -and (Find-Element $leftUnread $button -Visible) -and
            !(Find-Element $rightUnread $button) -and !(Find-Element 'Clear inbox' $button)
    }
    Invoke-Button (Wait-Until 'mark the displayed tab read' { Find-Element 'Mark tab read' $button -Visible })
    Wait-TabAlerts 'Palette PowerShell' ''
    Wait-TabAlerts 'palette-ssh' '1 unread alert'
    $null = Wait-Until 'marking a tab read keeps its alert in history' { Find-Element $leftRead $button -Visible }

    Invoke-Button (Find-Element 'Show all alerts' $button -Visible)
    $null = Wait-Until 'the all-alerts view restores notices from both tabs' {
        !(Find-Element $scopeTitle $text) -and (Find-Element $leftRead $button -Visible) -and
            (Find-Element $rightUnread $button -Visible)
    }

    $field = Wait-Until 'inbox filter' { Find-Element 'Filter alerts' ([System.Windows.Automation.ControlType]::Edit) -Visible }
    $value = $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern)
    $value.SetValue('plttssh rdy !right')
    $null = Wait-Until 'source, fuzzy message and exclusion keep only the left alert' {
        (Find-Element $leftRead $button -Visible) -and !(Find-Element $rightUnread $button) -and
            !(Find-Element 'Clear inbox' $button) -and !(Find-Element 'Mark all read' $button)
    }
    (Wait-CheckBox 'Unread only' 'Off').Toggle()
    $null = Wait-Until 'read alert drops out of the unread filter' { Find-Element 'No matching alerts' $text -Visible }
    Send-Output $left (Notice 'i=left-next' 'Left ready again')
    $incoming = @('Unread','palette-ssh',"Pane $left",'Left ready again') -join $dot
    $null = Wait-Until 'new matching alert appears without losing filters' {
        (Find-Element $incoming $button -Visible) -and !(Find-Element $rightUnread $button) -and !(Find-Element $leftRead $button)
    }
    Invoke-Button (Find-Element 'Mark matches read' $button -Visible)
    Wait-TabAlerts 'Palette PowerShell' ''
    Wait-TabAlerts 'palette-ssh' '1 unread alert'
    $null = Wait-Until 'only the displayed message was marked read' { Find-Element 'No matching alerts' $text -Visible }
    Invoke-Button (Find-Element 'Reset filters' $button -Visible)
    $null = Wait-Until 'reset restores read and unread alerts and the inbox actions' {
        (Find-Element $leftRead $button -Visible) -and (Find-Element $rightUnread $button -Visible) -and
            (Find-Element 'Clear inbox' $button -Visible) -and $value.Current.Value -ceq ''
    }
    $null = Wait-CheckBox 'Unread only' 'Off'

    Invoke-Button (Open-Context 'Palette PowerShell' 'Show tab alerts')
    $null = Wait-Until 'the PowerShell tab scope reopens' { Find-Element $scopeTitle $text -Visible }
    $null = Control @('move-pane','--pane',"$left",'--target-pane',"$right",'--direction','left')
    $null = Wait-Until 'a moved pane leaves its previous alert scope' {
        (Find-Element $scopeTitle $text -Visible) -and (Find-Element 'No alerts for this tab' $text -Visible) -and
            !(Find-Element $leftRead $button)
    }
    Invoke-Button (Find-Element 'Show all alerts' $button -Visible)
    Invoke-Button (Wait-Until 'mark all inbox alerts as read' { Find-Element 'Mark all read' $button -Visible })
    Wait-TabAlerts 'Palette PowerShell' ''
    Wait-TabAlerts 'palette-ssh' ''

    Send-Output $left ((Notice 'i=read-left:a=report:c=1' 'Left queue') + (Notice 'i=read-left-2' 'Left again'))
    Send-Output $right (Notice 'i=read-right:a=report:c=1' 'Right queue')
    Wait-TabAlerts 'palette-ssh' '3 unread alerts'
    $null = Control @('focus-pane','--pane',"$left")
    Wait-Focus $left
    Run-Palette 'Mark current source read    F2' -Enter
    Wait-Focus $left
    Wait-TabAlerts 'palette-ssh' '1 unread alert'
    Press-Key 0x75
    Wait-Focus $right
    Press-Key 0x71
    Wait-TabAlerts 'palette-ssh' ''
    Wait-Focus $right
    if ((Has-Reply $leftTrace (Notice 'i=read-left' '')) -or (Has-Reply $rightTrace (Notice 'i=read-right' ''))) {
        throw 'Marking a source read activated a remote action'
    }
    Open-Inbox 0
    foreach ($label in @("Pane $left${dot}Left queue", "Pane $right${dot}Right queue")) {
        $null = Wait-Until "acknowledged alert remains in history for $label" {
            Find-Element "Read${dot}palette-ssh${dot}$label" $button
        }
    }
} finally {
    Close-FixtureApp $app
}
