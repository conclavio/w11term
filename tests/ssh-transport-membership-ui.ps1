[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'support/native-ui.ps1')
$env:W11TERM_DATA_DIR = Join-Path $State 'data'
$env:W11TERM_SETTINGS_PATH = Join-Path $State 'appearance.json'
[IO.File]::WriteAllText($env:W11TERM_SETTINGS_PATH, '{"shortcuts":{"command_palette":"F7","split_right":"F6","find_tab":"F10","find_all_panes":"F16","new_tab_on_ssh_connection":"F13","split_right_on_ssh_connection":"F14","split_below_on_ssh_connection":"F15"}}')
$profiles = Join-Path $State 'profiles.json'
$catalog = [IO.File]::ReadAllText($profiles) | ConvertFrom-Json
$catalog.profiles | Add-Member -NotePropertyName 'other-ssh' -NotePropertyValue $catalog.profiles.'palette-ssh'
[IO.File]::WriteAllText($profiles, ($catalog | ConvertTo-Json -Depth 12))

function Get-Pane([uint64]$Pane) { (Control @('list')).sessions | Where-Object id -eq $Pane }
function Wait-TextHits([string]$Expected) {
    $null = Wait-Until "scrollback matches only in panes $Expected" {
        $ids = @(Get-PickerRows | ForEach-Object {
            if ($_ -match '^Pane ([0-9]+) .*scope-marker') { $Matches[1] }
        })
        ($ids -join ',') -ceq $Expected
    }
}
function Open-TabQuery([string]$Query) {
    Press-Key 0x79
    $field = Wait-PickerEditor 'Search tabs' 'F10 on a shared login'
    $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue($Query)
}
function Inspect-Transport([uint64]$Pane) { (Control @('inspect','--pane',"$Pane")).ssh_transport }
function Wait-Transport([uint64]$Pane, [string]$Members) {
    Wait-Until "pane $Pane to report transport members $Members" {
        $transport = Inspect-Transport $Pane
        if ($transport.id -gt 0 -and ($transport.pane_ids -join ',') -ceq $Members -and
            (Get-Pane $Pane).ssh_transport_id -eq $transport.id) { $transport }
    }
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $original = Wait-Until 'original SSH pane' { ((Control @('list')).sessions | Where-Object label -eq 'palette-ssh').id }
    $first = Wait-Transport $original "$original"
    Invoke-NativeMenuAction 'Tab menu' 'Terminal inspector: Off' -Submenu 'Terminal'
    $null = Wait-Until 'the inspector shows the original transport and its sole member' {
        (Find-Element "SSH transport   #$($first.id)") -and (Find-Element 'Other panes   None')
    }

    Press-Key 0x75 # F6 splits the active pane with its current SSH connection.
    $child = Wait-Until 'new SSH split' {
        $entries = @((Control @('list')).sessions)
        if ($entries.Count -eq 2) { ($entries | Where-Object id -ne $original).id }
    }
    Wait-Focus $child
    $expected = (@($original, $child) | Sort-Object) -join ','
    $shared = Wait-Transport $child $expected
    if ($shared.id -ne $first.id -or (Wait-Transport $original $expected).id -ne $first.id) {
        throw 'Split current shell changed the transport instead of sharing it'
    }
    $null = Wait-Until 'the inspector follows the split and identifies its sibling pane' {
        (Find-Element "Terminal inspector $([char]0xb7) Pane $child") -and
            (Find-Element "SSH transport   #$($shared.id)") -and (Find-Element "Other panes   $original")
    }

    $other = (Control @('open','--profile','other-ssh')).pane
    $independent = Wait-Transport $other "$other"
    if ($independent.id -eq $shared.id) { throw 'Opening another profile should use its own transport' }
    Wait-Focus $child
    Open-PickerQuery 'ssh:here ^test@127.0.0.1'
    $null = Wait-Until 'Find pane excludes the independent login at the same address' {
        $rows = @(Get-PickerRows)
        $rows.Count -eq 2 -and @($rows | Where-Object { $_ -match 'Tab 1 / pane [12]' }).Count -eq 2
    }
    $generation = (Get-Pane $original).connection_generation
    $null = Control @('disconnect-ssh-shell','--pane',"$original",'--connection-generation',"$generation")
    $exit = Wait-Until 'the original pane disconnected and lost its transport' {
        $pane = Get-Pane $original
        if ($pane.restart_token -and !$pane.ssh_transport_id -and !(Inspect-Transport $original)) { $pane.restart_token }
    }
    if ((Wait-Transport $child "$child").id -ne $shared.id) { throw 'Disconnect changed the child transport' }
    $null = Wait-Until 'the open picker drops the disconnected pane without another keystroke' {
        $rows = @(Get-PickerRows)
        $rows.Count -eq 1 -and $rows[0] -match 'Tab 1 / pane 2'
    }
    Press-Key 27
    $null = Wait-Until 'Escape dismisses the scoped search' { !(Find-Element 'Find pane') }
    Wait-Focus $child
    $null = Wait-Until 'the still-focused inspector drops the retired member' {
        (Find-Element "SSH transport   #$($shared.id)") -and (Find-Element 'Other panes   None')
    }

    $null = Control @('restart','--pane',"$original",'--exit-token',"$exit")
    $replacement = Wait-Transport $original "$original"
    if ($replacement.id -in @($shared.id,$independent.id)) { throw 'A manual restart should allocate a fresh transport' }
    if ((Wait-Transport $child "$child").id -ne $shared.id) { throw 'Restart changed the child transport' }
    Wait-Focus $child
    $null = Control @('send-text','--pane',"$child",'--no-paste','child-still-live/')
    $null = Control @('wait-for-text','--pane',"$child",'--timeout','15','child-still-live/')

    Run-Palette 'Split below on this SSH connection    F15'
    $lower = Wait-Until 'new shared-only SSH pane' {
        ((Control @('list')).sessions | Where-Object { $_.id -notin @($original, $child, $other) }).id
    }
    Wait-Focus $lower
    $siblings = (@($child, $lower) | Sort-Object) -join ','
    if ((Wait-Transport $lower $siblings).id -ne $shared.id) {
        throw 'The explicit SSH split opened a separate transport'
    }
    $nodes = (Control @('get-tab-layout','--pane',"$lower")).layout
    $branch = $nodes[$nodes[0].second]
    if ($nodes[0].axis -cne 'columns' -or $branch.axis -cne 'rows' -or
        $nodes[$branch.first].pane -ne $child -or $nodes[$branch.second].pane -ne $lower) {
        throw 'The shared-only shell did not open below its source pane'
    }
    $null = Control @('send-text','--pane',"$lower",'--no-paste','shared-only-shell/')
    $null = Control @('wait-for-text','--pane',"$lower",'--timeout','15','shared-only-shell/')

    Run-Palette 'New tab on this SSH connection    F13'
    $newTab = Wait-Until 'a separate tab opens on the existing SSH login' {
        $pane = (Control @('list')).sessions | Where-Object { $_.active -and $_.id -notin @($original, $other, $lower, $child) }
        if ($pane -and $pane.tab_id -ne (Get-Pane $lower).tab_id) { $pane.id }
    }
    $members = (@($child, $lower, $newTab) | Sort-Object) -join ','
    if ((Wait-Transport $newTab $members).id -ne $shared.id) { throw 'The new tab opened another SSH login' }
    $layout = (Control @('get-tab-layout','--pane',"$newTab")).layout
    if ($layout.Count -ne 1 -or $layout[0].pane -ne $newTab) { throw 'Expected a single shell in the new tab' }
    $null = Control @('send-text','--pane',"$newTab",'--no-paste','shared-tab-shell/')
    $null = Control @('wait-for-text','--pane',"$newTab",'--timeout','15','shared-tab-shell/')
    if ((Control @('get-text','--pane',"$lower")).text.Contains('shared-tab-shell/')) { throw 'Tab input leaked into the source shell' }
    $null = Control @('close-pane','--pane',"$lower")
    if ((Wait-Transport $newTab ((@($child, $newTab) | Sort-Object) -join ',')).id -ne $shared.id) {
        throw 'Closing the source pane replaced the shared login'
    }
    Open-PickerQuery 'ssh:here'
    $null = Wait-Until 'the separate tab and the remaining split share the login' {
        $rows = @(Get-PickerRows)
        $rows.Count -eq 2 -and $rows[0] -match 'Tab 1 / pane 2' -and $rows[1] -match 'Tab 3 / pane 1'
    }
    Press-Key 13
    Wait-Focus $child
    Open-PickerQuery 'ssh:here ^tab\ 3$'
    $null = Wait-Until 'the login filter combines with an exact tab term' {
        $rows = @(Get-PickerRows)
        $rows.Count -eq 1 -and $rows[0] -match 'Tab 3 / pane 1'
    }
    Press-Key 13
    Wait-Focus $newTab
    $null = Control @('send-text','--pane',"$newTab",'--no-paste','tab-still-live/')
    $null = Control @('wait-for-text','--pane',"$newTab",'--timeout','15','tab-still-live/')
    # Three identical titles and addresses, but only the first and third tabs
    # contain members of our login. The first also holds a restarted shell.
    foreach ($id in $child, $other, $newTab) {
        $info = Get-Pane $id
        $null = Control @('rename-tab','--window',"$($info.window_id)",'--tab',"$($info.tab_id)",'--name','Build')
    }
    $button = [System.Windows.Automation.ControlType]::Button
    $dot = " $([char]0xb7) "
    $null = Control @('rename-pane','--pane',"$original",'--name','Restarted')
    Open-TabQuery 'addr:here ^build$'
    $null = Wait-Until 'all three tabs include the same SSH user, host and port' {
        (Find-Element 'Build    Tab 1' $button) -and
            (Find-Element 'Build    Tab 2' $button) -and
            (Find-Element "Build    Tab 3$($dot)Current" $button)
    }
    Press-Key 0x73
    $field = Wait-PickerEditor 'Find pane' 'F4 on a tab with independent logins'
    $null = Wait-Until 'the address includes both the restarted pane and the original split' {
        $rows = @(Get-PickerRows)
        $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value.Trim() -ceq 'addr:here' -and
            $rows.Count -eq 2 -and $rows[0] -match 'Tab 1 / pane 1' -and $rows[1] -match 'Tab 1 / pane 2'
    }
    Press-Key 27
    $editor = Wait-PickerEditor 'Search tabs' 'return from SSH address search'
    $editor.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('ssh:here ^Restarted$')
    $null = Wait-Until 'a split on the restarted login cannot supply the pane name' {
        Find-Element 'No matching tabs on the current SSH connection'
    }
    $editor = Wait-PickerEditor 'Search tabs' 'scoped search for the original login'
    $editor.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('ssh:here ^build$')
    $null = Wait-Until 'Find tab keeps strip numbers and excludes the independent login' {
        (Find-Element 'Build    Tab 1' $button) -and
            (Find-Element "Build    Tab 3$($dot)Current" $button) -and
            !(Find-Element 'Build    Tab 2' $button)
    }
    Press-Key 0x73
    $field = Wait-PickerEditor 'Find pane' 'F4 on the mixed-login tab'
    $filter = $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern)
    $null = Wait-Until 'the nested picker starts on the same login' {
        $rows = @(Get-PickerRows)
        $filter.Current.Value.Trim() -ceq 'ssh:here' -and $rows.Count -eq 1 -and
            $rows[0] -match 'Tab 1 / pane 2'
    }
    $filter.SetValue('')
    $null = Wait-Until 'clearing ssh:here still limits results to the selected tab' {
        $rows = @(Get-PickerRows)
        $rows.Count -eq 2 -and $rows[0] -match 'Tab 1 / pane 1' -and $rows[1] -match 'Tab 1 / pane 2'
    }
    Press-Key 27
    $editor = Wait-PickerEditor 'Search tabs' 'restore the original login query'
    $null = Wait-Until 'the original ssh:here query and selection survive the detour' {
        $editor.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value -ceq 'ssh:here ^build$' -and
            (Find-Element 'Build    Tab 1' $button) -and !(Find-Element 'Build    Tab 2' $button)
    }
    Press-Key 13
    Wait-Focus $child
    Open-TabQuery 'ssh:here ^tab\ 3$'
    $null = Wait-Until 'the numbered third tab on the shared connection' { Find-Element 'Build    Tab 3' $button }
    Press-Key 13
    Wait-Focus $newTab
    $current = $newTab
    $members = @($child, $newTab)
    foreach ($key in 0x7c,0x7d,0x7e) {
        $before = Get-Pane $current
        Press-Key $key
        $next = Wait-Until "a shared shell opens from key $key" {
            (Control @('list')).sessions | Where-Object { $_.active -and $_.id -ne $before.id }
        }
        $current = $next.id
        $members += $current
        if ((Wait-Transport $current (($members | Sort-Object) -join ',')).id -ne $shared.id) {
            throw "Key $key did not reuse the original SSH connection"
        }
        if ($key -eq 0x7c) {
            if ($next.tab_id -eq $before.tab_id) { throw 'F13 did not open a separate tab' }
        } else {
            $expectedAxis = if ($key -eq 0x7d) { 'columns' } else { 'rows' }
            $nodes = (Control @('get-tab-layout','--pane',"$current")).layout
            $match = $nodes | Where-Object {
                $_.axis -ceq $expectedAxis -and $nodes[$_.first].pane -eq $before.id -and $nodes[$_.second].pane -eq $current
            }
            if ($next.tab_id -ne $before.tab_id -or !$match) { throw "Unexpected layout for key $key" }
        }
    }
    Open-TabQuery 'ssh:here ^tab\ 3$'
    $null = Wait-Until 'the background shared tab before disconnection' { Find-Element 'Build    Tab 3' $button }
    $generation = (Get-Pane $newTab).connection_generation
    $null = Control @('disconnect-ssh-shell','--pane',"$newTab",'--connection-generation',"$generation")
    $null = Wait-Until 'the search drops a disconnected tab without another keystroke' {
        (Find-Element 'No matching tabs on the current SSH connection') -and !(Find-Element 'Build    Tab 3' $button)
    }
    Press-Key 27
    Wait-Focus $current

    # Start with the same named profile on two logins and an unrelated
    # PowerShell pane. Give the other SSH profile a hit after the first scan.
    $sibling = $before.id
    $local = (Control @('open','--profile','Palette PowerShell')).pane
    $null = Control @('wait-for-text','--pane',"$local",'--timeout','15','PS ')
    Wait-Focus $current
    Open-PickerQuery 'addr:here ^tab\ 2$'
    $null = Wait-Until 'the address includes a separate profile on the second tab' {
        $rows = @(Get-PickerRows)
        $rows.Count -eq 1 -and $rows[0] -match 'Tab 2 / pane 1'
    }
    $field = Wait-PickerEditor 'Find pane' 'search by the SSH address'
    $filter = $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern)
    $filter.SetValue('^tab\ 5$')
    $null = Wait-Until 'the fifth tab contains a local shell' {
        $rows = @(Get-PickerRows)
        $rows.Count -eq 1 -and $rows[0] -match 'PowerShell'
    }
    $filter.SetValue('addr:here ^tab\ 5$')
    $null = Wait-Until 'the address excludes the local shell' {
        Find-Element 'No matching panes at this SSH address'
    }
    Press-Key 27
    Wait-Focus $current
    $named = @($original,$child,$sibling,$current)
    $all = $named + $local
    foreach ($id in $all) {
        $null = Control @('send-text','--pane',"$id",'--no-paste','scope-marker/')
        $null = Control @('wait-for-text','--pane',"$id",'--timeout','15','scope-marker/')
    }
    Press-Key 0x7f
    $field = Wait-PickerEditor 'Find in all panes' 'F16 on a shared login'
    $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('scope-marker')
    Wait-TextHits ($all -join ',')
    Select-NativeComboItem 'Pane search scope' 'This tab' -Close
    Wait-TextHits "$sibling,$current"
    Press-Key 0x76 # F7 narrows This tab to the focused split first.
    Wait-TextHits "$current"
    Wait-Focus $current
    Press-Key 0x76 # This SSH login includes the sibling and the other shared tab.
    Wait-TextHits "$child,$sibling,$current"
    Press-Key 0x76 # This SSH address also includes the restarted login.
    Wait-TextHits ($named -join ',')
    $null = Control @('send-text','--pane',"$other",'--no-paste','scope-marker/')
    $null = Control @('wait-for-text','--pane',"$other",'--timeout','15','scope-marker/')
    Press-Key 0x74 # F5 adds the other profile at this address and still excludes PowerShell.
    Wait-TextHits "$original,$child,$other,$sibling,$current"
    Press-Key 0x76 # This profile excludes the other profile at the same address.
    Wait-TextHits ($named -join ',')
    Select-NativeComboItem 'Pane search scope' 'This SSH address' -Close
    Wait-TextHits "$original,$child,$other,$sibling,$current"
    $generation = (Get-Pane $original).connection_generation
    $null = Control @('disconnect-ssh-shell','--pane',"$original",'--connection-generation',"$generation")
    $null = Wait-Until 'the address result loses its shell' { (Get-Pane $original).restart_token }
    Press-Key 13
    $null = Wait-Until 'a stale address result leaves the picker open' {
        Find-Element 'The match changed or the pane is unavailable. Refresh to search again.'
    }
    Wait-Focus $current
    Select-NativeComboItem 'Pane search scope' 'This SSH login' -Close
    Wait-TextHits "$child,$sibling,$current"
    Wait-Focus $current

    $generation = (Get-Pane $child).connection_generation
    $null = Control @('disconnect-ssh-shell','--pane',"$child",'--connection-generation',"$generation")
    $null = Wait-Until 'the selected result leaves the shared login' {
        $login = Inspect-Transport $current
        $login.id -eq $shared.id -and $child -notin $login.pane_ids
    }
    Press-Key 13
    $null = Wait-Until 'a stale result stays in the search' {
        Find-Element 'The match changed or the pane is unavailable. Refresh to search again.'
    }
    Wait-Focus $current
    Invoke-Button (Find-Element 'Refresh pane search' $button)
    Wait-TextHits "$sibling,$current"
    Press-Key 13
    Wait-Focus $sibling
    $field = Wait-PickerEditor 'Find in scrollback' 'opening a member on the same SSH login'
    if ($field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value -cne 'scope-marker') {
        throw 'The scoped search changed the query'
    }
} catch {
    throw "$_ at $($_.ScriptStackTrace)"
} finally {
    Close-FixtureApp $app
}
