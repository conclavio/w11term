param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/cursor-cell.ps1')
. (Join-Path $PSScriptRoot 'support/tab-context.ps1')
$keymap.interaction = @{tabSidebar=$true; restoreWindowOnTabSwitch=$false}
$keymap.shortcuts.split_right = 'F13'
$keymap.shortcuts.mark_source_read = 'F14'
$keymap.shortcuts.show_pane_alerts = 'F15'
$keymap.shortcuts.find_tab = 'F16'
$keymap.shortcuts.find_unread_panes = 'F17'
$keymap.shortcuts.find_alert = 'F18'
[IO.File]::WriteAllText($env:W11TERM_SETTINGS_PATH, ($keymap | ConvertTo-Json))
$dot = " $([char]0xb7) "
$esc = [string][char]27

function Send-Notices([int]$Pane, [string]$Text) {
    $bytes = [Text.Encoding]::UTF8.GetBytes("notification-fixture:$Text")
    $null = Control @('send-text','--pane',"$Pane",'--no-paste','--base64',[Convert]::ToBase64String($bytes))
}
function Assert-UnreadCounts([int]$LeftCount, [int]$RightCount, [int]$FirstTab, [int]$SecondTab) {
    $sessions = @(Sessions)
    $win = (Control @('list-windows')).windows[0]
    $tabs = (Control @('list-tabs','--window',"$($win.window_id)")).tabs
    if ($win.unread_alerts -ne ($FirstTab + $SecondTab) -or
        $tabs[0].unread_alerts -ne $FirstTab -or $tabs[1].unread_alerts -ne $SecondTab -or
        ($sessions | Where-Object id -eq $left).unread_alerts -ne $LeftCount -or
        ($sessions | Where-Object id -eq $right).unread_alerts -ne $RightCount -or
        ($sessions | Where-Object id -eq $localPane).unread_alerts -ne 0) {
        throw "Unexpected alert counts for panes $left, $right and $localPane in window $($win.window_id)"
    }
}
function Wait-Badge([int]$Pane, [string]$Status) {
    $name = "Sidebar pane $Pane" + $dot + 'palette-ssh'
    Wait-Until "$name with status '$Status'" {
        $row = Find-Element $name $button -Visible
        if ($row -and $row.Current.ItemStatus -ceq $Status) { $row }
    }
}
function Expand-Panes([int]$Number) {
    Invoke-Button (Wait-Until "expand split $Number" {
        Find-Element "Show 2 panes in tab $Number" $button -Visible
    })
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh','--cols','110','--rows','25') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $left = (Wait-Until 'first SSH shell' { Sessions | Where-Object active }).id
    Wait-Text $left 'ready'
    $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
    $scale = [FixtureMessages]::GetDpiForWindow($window) / 96.0
    $root.GetCurrentPattern([System.Windows.Automation.TransformPattern]::Pattern).Resize(1130 * $scale, 510 * $scale)
    Press-Key 0x7c
    $right = (Wait-Until 'second SSH shell' { Sessions | Where-Object { $_.active -and $_.id -ne $left } }).id
    Wait-Text $right 'ready'
    $null = Control @('zoom-pane','--pane',"$right",'--on')
    $localPane = (Control @('open','--profile','Palette PowerShell','--activate')).pane
    Wait-Focus $localPane
    Press-Key 0x7f
    $query = Wait-PickerEditor 'Search tabs' 'find an unread background split'
    $value = $query.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern)
    $value.SetValue('is:unread is:split is:zoomed !is:pinned')
    $null = Wait-Until 'no unread tabs before the first notice' { Find-Element 'No matching tabs' }
    Send-Notices $left "$esc]99;i=one:a=report;Alpha$esc\$esc]99;i=two:a=report;Beta$esc\"
    Send-Notices $right "$esc]99;i=one:a=report;Gamma$esc\"
    $match = 'palette-ssh    Tab 1' + $dot + 'Unread' + $dot + 'Split' + $dot + 'Zoomed'
    $null = Wait-Until 'unread split search reports the zoomed SSH group' { Find-Element $match $button }
    $value.SetValue('is:unread !is:zoomed')
    $null = Wait-Until 'excluding the zoomed tab removes the only unread match' { Find-Element 'No matching tabs' }
    Press-Key 27
    $null = Wait-Until 'tab search leaves all alerts unread' {
        !(Find-Element 'Search tabs') -and (Find-Element 'Attention inbox, 3 unread' $button)
    }
    Wait-Focus $localPane
    Assert-UnreadCounts 2 1 3 0
    Press-Key 0x81 # F18
    $alertEditor = Wait-PickerEditor 'Search alerts' 'find an alert without responding'
    $alertFilter = $alertEditor.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern)
    $alertFilter.SetValue("type:notification is:unread pane:$left")
    $null = Wait-Until 'alert results are newest first for just the hidden split' {
        $hits = @(Get-PickerRows '^(Unread|Read) .*Pane [0-9]+')
        $hits.Count -eq 2 -and $hits[0].Contains('Beta') -and $hits[1].Contains('Alpha') -and
            $hits[0].Contains("Pane $left")
    }
    Press-Key 0x70
    $null = Wait-Until 'F1 explains the alert filters' { Find-Element 'Alert search syntax' }
    Press-Key 0x70
    $null = Wait-Until 'F1 closes alert help' { !(Find-Element 'Alert search syntax') }
    Press-Key 0x75 # F6 marks Beta read and keeps the filter active.
    $null = Wait-Until 'only the selected alert leaves the unread filter' {
        $hits = @(Get-PickerRows '^(Unread|Read) .*Pane [0-9]+')
        $hits.Count -eq 1 -and $hits[0].Contains('Alpha') -and
            (Find-Element 'Attention inbox, 2 unread' $button)
    }
    Assert-UnreadCounts 1 1 2 0
    $alertFilter.SetValue("is:read pane:$left")
    $null = Wait-Until 'read alert can be selected again' {
        $hits = @(Get-PickerRows '^Read .*Pane [0-9]+')
        $hits.Count -eq 1 -and $hits[0].Contains('Beta')
    }
    Press-Key 0x75
    $null = Wait-Until 'marking Beta unread restores badges without changing panes' {
        (Find-Element 'No matching alerts') -and (Find-Element 'Attention inbox, 3 unread' $button)
    }
    Press-Key 27
    $null = Wait-Until 'Escape dismisses alert search' { !(Find-Element 'Search alerts') }
    Wait-Focus $localPane
    Assert-UnreadCounts 2 1 3 0
    $owner = (Control @('list-windows')).windows[0].window_id
    $alerts = (Control @('list-alerts','--window',"$owner",'--unread','--pane',"$left")).alerts
    if ($alerts.Count -ne 2 -or $alerts[0].pane -ne $left -or
        $alerts[0].PSObject.Properties['message'] -or $alerts[0].PSObject.Properties['source']) {
        throw 'Pane listing returned unrelated alerts or unsolicited message text'
    }
    Wait-Focus $localPane
    Press-Key 0x80 # F17 opens the unread pane search.
    $search = Wait-PickerEditor 'Find pane' 'shortcut opens unread panes'
    $field = $search.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern)
    if ($field.Current.Value.Trim() -cne 'is:unread') { throw 'Unread search was not prefilled' }
    $field.SetValue('is:unread Tab 1')
    $null = Wait-Until 'unread pane results separate the hidden pane from the zoomed pane' {
        $hits = @(Get-PickerRows)
        $hits.Count -eq 2 -and ($hits -like '*2 unread alerts*Tab 1 / pane 1') -and
            ($hits -like '*1 unread alert*Tab 1 / pane 2')
    }
    Press-Key 27
    $null = Wait-Until 'closing pane search keeps alerts unread' {
        !(Find-Element 'Find pane') -and (Find-Element 'Attention inbox, 3 unread' $button)
    }
    Wait-Focus $localPane
    Expand-Panes 1
    $null = Wait-Badge $right 'Last focused, zoomed, 1 unread alert'
    $null = Wait-Badge $left '2 unread alerts'
    Wait-Focus $localPane
    Show-CursorWindow
    $gamma = @('Unread','palette-ssh',"Pane $right",'Gamma') -join $dot
    $alpha = @('Unread','palette-ssh',"Pane $left",'Alpha') -join $dot
    $beta = @('Unread','palette-ssh',"Pane $left",'Beta') -join $dot
    $header = "Sidebar tab 1" + $dot + 'palette-ssh'
    Invoke-Button (Open-Context $header 'Show tab alerts' -SidebarButton)
    $null = Wait-Until 'sidebar tab context shows alerts from both panes' {
        (Find-Element $gamma $button) -and (Find-Element $alpha $button) -and (Find-Element 'Mark tab read' $button)
    }
    $paneButton = "Sidebar pane $right" + $dot + 'palette-ssh'
    Invoke-Button (Open-Context $paneButton 'Show pane alerts' -SidebarButton)
    $null = Wait-Until 'only the chosen pane is visible in the inbox' {
        (Find-Element $gamma $button) -and !(Find-Element $alpha $button) -and
            (Find-Element 'Mark pane read' $button) -and (Find-Element 'Attention inbox, 3 unread' $button)
    }
    Invoke-Button (Find-Element 'Show all alerts' $button)
    $null = Wait-Until 'all three alerts are visible again' {
        (Find-Element $gamma $button) -and (Find-Element $alpha $button) -and (Find-Element $beta $button)
    }
    $stamp = [DateTimeOffset]::FromUnixTimeMilliseconds([long]$alerts[0].timestamp_ms).ToLocalTime()
    $localStamp = $stamp.ToString('yyyy-MM-dd HH:mm:ss.fff zzz', [Globalization.CultureInfo]::InvariantCulture)
    $help = (Find-Element $beta $button).Current.HelpText
    if ($help -cne "Received $localStamp") { throw "Expected local time $localStamp, got '$help'" }
    $field = Find-Element 'Filter alerts' ([System.Windows.Automation.ControlType]::Edit)
    $query = $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern)
    $query.SetValue("pane:$left type:bell")
    $null = Wait-Until 'Kitty notifications are excluded from bell results' { Find-Element 'No matching alerts' }
    $query.SetValue("pane:$left type:notification on:$($localStamp.Substring(0,10)) is:unread Beta")
    $null = Wait-Until 'an exact pane and local date can be combined with text' {
        (Find-Element $beta $button) -and !(Find-Element $gamma $button) -and !(Find-Element $alpha $button)
    }
    $found = (Control @('list-alerts','--window',"$owner",'--filter',$query.Current.Value,'--after-arrival',"$($alerts[1].arrival_id)")).alerts
    if ($found.Count -ne 1 -or $found[0].arrival_id -ne $alerts[0].arrival_id -or
        $found[0].PSObject.Properties['message'] -or $found[0].PSObject.Properties['source']) {
        throw 'CLI filters should match the same alert as the inbox without returning its text'
    }
    $again = (Control @('list-alerts','--window',"$owner",'--pane',"$left",'--after-arrival',"$($found[0].arrival_id)")).alerts
    if ($again.Count -ne 0) { throw 'The last seen arrival ID was included again' }
    $query.SetValue('type:notification !pane:' + $left)
    $null = Wait-Until 'excluding one split keeps its sibling alert' {
        (Find-Element $gamma $button) -and !(Find-Element $alpha $button) -and !(Find-Element $beta $button)
    }
    $query.SetValue('')
    Invoke-Button (Wait-Badge $left '2 unread alerts')
    Wait-Focus $left
    $null = Wait-Badge $left 'Selected, zoomed, 2 unread alerts'
    if (Find-Element 'Show pane alerts' ([System.Windows.Automation.ControlType]::MenuItem) -Visible) {
        throw 'Primary click opened a context menu'
    }
    $null = Control @('zoom-pane','--pane',"$left",'--off')
    $null = Control @('focus-pane','--pane',"$localPane")
    $null = Control @('move-pane','--pane',"$left",'--target-pane',"$localPane",'--direction','left')
    Expand-Panes 2
    Invoke-Button (Wait-Badge $left '2 unread alerts')
    Wait-Focus $left
    Assert-UnreadCounts 2 1 1 2
    $movedTab = (Sessions | Where-Object id -eq $left).tab_id
    $moved = (Control @('list-alerts','--window',"$owner",'--tab',"$movedTab",'--unread','--include-text')).alerts
    if ($moved.Count -ne 2 -or $alerts[0].tab_id -eq $movedTab -or
        $moved[0].arrival_id -ne $alerts[0].arrival_id -or $moved[1].arrival_id -ne $alerts[1].arrival_id -or
        $moved[0].timestamp_ms -ne $alerts[0].timestamp_ms -or $moved[1].timestamp_ms -ne $alerts[1].timestamp_ms -or
        $moved[0].message -cne 'Beta' -or $moved[1].message -cne 'Alpha') {
        throw 'Moving a pane should preserve the identities and order of its notices'
    }
    Run-Palette 'Show pane alerts    F15' -Enter
    $null = Wait-Until 'the palette follows the moved pane' {
        (Find-Element $alpha $button) -and (Find-Element $beta $button) -and !(Find-Element $gamma $button)
    }
    $filter = Find-Element 'Filter alerts' ([System.Windows.Automation.ControlType]::Edit)
    $filter.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('is:unread type:notification Alpha')
    $null = Wait-Until 'one match before marking read' { (Find-Element $alpha $button) -and !(Find-Element $beta $button) }
    Invoke-Button (Wait-Until 'mark one filtered notice read' { Find-Element 'Mark matches read' $button -Visible })
    $null = Wait-Until 'marking the match removes it from unread results' { Find-Element 'No matching alerts' }
    $filter.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('is:read')
    $alphaRead = @('Read','palette-ssh',"Pane $left",'Alpha') -join $dot
    $null = Wait-Until 'filter for already read notices' { (Find-Element $alphaRead $button) -and !(Find-Element $beta $button) }
    Invoke-Button (Wait-Badge $left 'Last focused, 1 unread alert')
    Wait-Focus $left
    Press-Key 0x7e # Show pane alerts.
    Invoke-Button (Wait-Until 'mark the whole pane read' { Find-Element 'Mark pane read' $button -Visible })
    $null = Wait-Badge $left 'Last focused'
    $null = Wait-Until 'the other pane still has an unread alert' {
        Find-Element 'Attention inbox, 1 unread' $button
    }
    Assert-UnreadCounts 0 1 1 0
    $remaining = (Control @('list-alerts','--window',"$owner",'--unread')).alerts
    if ($remaining.Count -ne 1 -or $remaining[0].pane -ne $right) {
        throw 'The CLI unread filter disagrees with the pane badges'
    }
    Invoke-Button (Wait-Badge $left 'Last focused')
    Wait-Focus $left
    Run-Palette 'Find panes with unread alerts    F17' -Enter
    $null = Wait-Until 'only the other pane is still unread after moving and marking the source read' {
        $hits = @(Get-PickerRows)
        $hits.Count -eq 1 -and $hits[0].Contains('1 unread alert') -and $hits[0].Contains('Tab 1 / pane 1')
    }
    Press-Key 13
    Wait-Focus $right
    $null = Wait-Until 'focusing the unread pane leaves the inbox untouched' {
        Find-Element 'Attention inbox, 1 unread' $button
    }
    $ack = @('mark-alerts-read','--window',"$owner",'--arrival',"$($remaining[0].arrival_id)",'--arrival',"$($moved[0].arrival_id)")
    if ((Control $ack).marked -ne 1) { throw 'Expected one newly read alert' }
    $null = Wait-Until 'the CLI acknowledgement updates the window badge' {
        Find-Element 'Attention inbox, 0 unread' $button
    }
    if ((Control $ack).marked -ne 0) { throw 'A repeat acknowledgement changed the inbox' }
    Assert-UnreadCounts 0 0 0 0
    Wait-Focus $right
} finally {
    Close-FixtureApp $app
}
