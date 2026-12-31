[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'support/native-ui.ps1')
$env:W11TERM_DATA_DIR = Join-Path $State 'data'
$env:W11TERM_SETTINGS_PATH = Join-Path $State 'appearance.json'
$profiles = Join-Path $State 'profiles.json'
$workspaces = Join-Path $env:W11TERM_DATA_DIR 'workspaces.json'
[IO.File]::WriteAllText($env:W11TERM_SETTINGS_PATH, '{"shortcuts":{"command_palette":"F7","swap_pane_up":"F8","focus_right":"F9","focus_down":"F10","focus_up":"F4","focus_left":"F6","focus_next_split":"F13","focus_previous_split":"F14","choose_split":"F15","swap_with_split":"F16","swap_with_largest_split":"F17"}}')

function Read-Layout {
    $panes = @((Control @('list')).sessions)
    if ($panes.Count -ne 3 -or @($panes.tab_id | Sort-Object -Unique).Count -ne 1) { return }
    $byLabel = @{}
    foreach ($pane in $panes) {
        if (!$pane.visible -or $pane.connection_generation -le 0) { return }
        $byLabel[$pane.label] = $pane
    }
    if ($byLabel.ContainsKey('palette-ssh') -and $byLabel.ContainsKey('Upper PowerShell') -and
        $byLabel.ContainsKey('Lower PowerShell')) { return $byLabel }
}
function Focused-Rectangle([int]$Pane) {
    Wait-Focus $Pane
    $condition = [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::AutomationIdProperty, "w11term-pane-$Pane")
    return Wait-Until "accessible terminal bounds for focused pane $Pane" {
        $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
        $view = $root.FindFirst([System.Windows.Automation.TreeScope]::Descendants,$condition)
        if ($view) {
            $rect = $view.Current.BoundingRectangle
            if (!$rect.IsEmpty -and $rect.Width -gt 0 -and $rect.Height -gt 0) { $rect }
        }
    }
}
function Measure-Positions($Panes, [string]$AtLeft, [string]$AtTop, [string]$AtBottom) {
    # w11term exposes its focused terminal to UI Automation. Visit all three
    # native rectangles and restore the original SSH focus after measuring.
    Wait-Focus $Panes['palette-ssh'].id
    if ($AtLeft -ne 'palette-ssh') { Press-Key 0x75 } # F6 left
    $left = Focused-Rectangle $Panes[$AtLeft].id
    Press-Key 0x78 # F9 right selects the longest shared edge
    $bottom = Focused-Rectangle $Panes[$AtBottom].id
    Press-Key 0x73 # F4 up
    $top = Focused-Rectangle $Panes[$AtTop].id
    if ($AtLeft -eq 'palette-ssh') { Press-Key 0x75 }
    if ($AtBottom -eq 'palette-ssh') { Press-Key 0x79 } # F10 down
    Wait-Focus $Panes['palette-ssh'].id
    if (!($left.Right -le $top.Left -and $top.Bottom -le $bottom.Top -and
            $top.Left -eq $bottom.Left -and $bottom.Height -gt $top.Height)) {
        throw "Unexpected native pane rectangles: $left / $top / $bottom"
    }
    return @($left,$top,$bottom)
}
function Describe-Panes($Panes) {
    @($Panes | Sort-Object label | Select-Object label,id,tab_id,window_id,connection_generation,active,visible,cols,rows) |
        ConvertTo-Json -Compress
}
function Same-Grid($Actual, $Expected) {
    $Actual.cols -eq $Expected.cols -and $Actual.rows -eq $Expected.rows
}
function Wait-Layout([string]$AtLeft, [string]$AtTop, [string]$AtBottom, $Before = $null, [switch]$AfterSwap) {
    try {
        Wait-Until "the three panes at $AtLeft / $AtTop / $AtBottom" {
            $now = Read-Layout
            if (!$now -or !$now['palette-ssh'].active) { return }
            foreach ($name in $Before.Keys) {
                $a = $Before[$name]
                $b = $now[$name]
                if ($a.id -ne $b.id -or $a.tab_id -ne $b.tab_id -or $a.window_id -ne $b.window_id -or
                    $a.connection_generation -ne $b.connection_generation) { return }
            }
            # PTY resize acknowledgement is asynchronous. Compare the current
            # grids with the slot shapes, including the equal-width right column.
            $left = $now[$AtLeft]
            $top = $now[$AtTop]
            $bottom = $now[$AtBottom]
            if ($AfterSwap -and !((Same-Grid $left $Before['palette-ssh']) -and
                    (Same-Grid $top $Before['Upper PowerShell']) -and (Same-Grid $bottom $Before['Lower PowerShell']))) { return }
            if ($left.cols -lt $top.cols -and $top.cols -eq $bottom.cols -and
                $left.rows -gt $bottom.rows -and $bottom.rows -gt $top.rows) { $now }
        }
    } catch {
        $reason = $_
        $observed = try { Describe-Panes (Control @('list')).sessions } catch { "control list failed: $_" }
        throw "$reason. Original panes: $(Describe-Panes $Before.Values). Current panes: $observed"
    }
}
function Wait-Swap([string]$AtLeft, [string]$AtTop, [string]$AtBottom) {
    $result = Wait-Layout $AtLeft $AtTop $AtBottom $original -AfterSwap
    $positions = Measure-Positions $result $AtLeft $AtTop $AtBottom
    for ($i = 0; $i -lt 3; $i++) {
        if (!$positions[$i].Equals($baseline[$i])) { throw "Slot $i changed from $($baseline[$i]) to $($positions[$i])" }
    }
}
function Send-FocusedSsh([int]$Pane, [string]$Text) {
    Wait-Focus $Pane
    foreach ($char in $Text.ToCharArray()) { Post-Key 0x102 ([uint32]$char) }
    $null = Control @('wait-for-text','--pane',"$Pane",'--timeout','15',$Text)
}
function Shell-Identity([int]$Pane, [string]$Marker, [string]$Value, [switch]$Initialize) {
    $command = if ($Initialize) { '$global:SwapValue="' + $Value + '"; ' } else { '' }
    $command += "'" + $Marker + "=' + " + '$PID + "/" + $global:SwapValue' + [char]13
    $bytes = [Convert]::ToBase64String([Text.Encoding]::UTF8.GetBytes($command))
    $null = Control @('send-text','--pane',"$Pane",'--no-paste','--base64',$bytes)
    $pattern = "$Marker=([0-9]+)/$Value"
    $text = (Control @('wait-for-text','--pane',"$Pane",'--timeout','15','--regex',$pattern)).text
    return [regex]::Match($text,$pattern).Groups[1].Value
}
function Wait-SplitFocus([int]$Pane, [switch]$Zoomed) {
    Wait-Focus $Pane
    $tab = Control @('get-tab-layout','--pane',"$ssh")
    if (!$tab.selected -or $tab.focused_pane -ne $Pane -or $tab.zoomed -ne $Zoomed.IsPresent) {
        throw "Unexpected tab, focus or zoom after cycling to pane ${Pane}: $($tab | ConvertTo-Json -Compress -Depth 5)"
    }
}
function Wait-SplitMap([int]$Selected, [switch]$ClickFirst) {
    # The first swap puts Lower on the left, Upper above SSH on the right.
    $titles = @('Lower PowerShell','Upper PowerShell','palette-ssh')
    $status = if ($Selected) { "Split $Selected of 3" } else { 'No split 7' }
    $null = Wait-Until "visible nested split map with $status" {
        try {
            if (!(Find-Element $status ([System.Windows.Automation.ControlType]::Text) -Visible)) { return }
            $bounds = ([System.Windows.Automation.AutomationElement]::FromHandle($window)).Current.BoundingRectangle
            $tiles = @()
            foreach ($n in 1..3) {
                $name = "Split $n $([char]0xb7) $($titles[$n-1])"
                $tile = Find-Element $name ([System.Windows.Automation.ControlType]::Button) -Visible
                if (!$tile -or !$tile.Current.IsEnabled -or $tile.Current.AutomationId -cne "split-map-$n" -or
                    ($n -eq $Selected -and $tile.Current.ItemStatus -cne 'Selected')) { return }
                $rect = $tile.Current.BoundingRectangle
                if ($rect.Width -le 0 -or $rect.Height -le 0 -or !$bounds.Contains($rect)) { return }
                $tiles += $tile
            }
            $left,$top,$bottom = $tiles | ForEach-Object { $_.Current.BoundingRectangle }
            if ($left.Right -gt $top.Left -or $left.Right -gt $bottom.Left -or $top.Bottom -gt $bottom.Top -or
                [Math]::Abs($top.Left - $bottom.Left) -gt 2 -or [Math]::Abs($top.Right - $bottom.Right) -gt 2 -or
                [Math]::Abs($left.Top - $top.Top) -gt 2 -or [Math]::Abs($left.Bottom - $bottom.Bottom) -gt 2) { return }
            # Allow for the tile gutters and pixel rounding at different DPIs.
            if ([Math]::Abs($left.Width / ($left.Width + $top.Width) - 0.375) -gt 0.04 -or
                [Math]::Abs($top.Height / ($top.Height + $bottom.Height) - 0.3125) -gt 0.04) { return }
            if ($ClickFirst) { Invoke-Button $tiles[0] }
            $true
        } catch {
            if (!(Test-RetiredNativeProvider $_)) { throw }
        }
    }
}
function Preview-LeftSplit {
    # Start at SSH (3). Left skips Upper (2), and Right returns via the longer shared edge.
    Press-Key 0x25
    $null = Wait-Until 'Left reaches the full-height split' { Find-Element 'Split 1 of 3' }
    Press-Key 0x27
    $null = Wait-Until 'Right picks the taller SSH split' { Find-Element 'Split 3 of 3' }
    # Up can only reach Upper if Right stayed at the edge instead of wrapping to 1.
    Press-Key 0x27
    Press-Key 0x26
    $null = Wait-Until 'Right stays at the edge and Up reaches Upper' { Find-Element 'Split 2 of 3' }
    Press-Key 0x28
    $null = Wait-Until 'Down returns to SSH' { Find-Element 'Split 3 of 3' }
    Press-Key 0x09
    $null = Wait-Until 'Tab still wraps to the left' { Find-Element 'Split 1 of 3' }
}
function Assert-NoLeftNeighbor {
    $label = 'Swap pane left'
    $field = Open-Palette $label
    $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue($label)
    $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
    $buttons = [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::ControlTypeProperty,
        [System.Windows.Automation.ControlType]::Button)
    $null = Wait-Until 'disabled left swap at the edge of the tab' {
        foreach ($row in $root.FindAll([System.Windows.Automation.TreeScope]::Descendants,$buttons)) {
            if ($row.Current.Name.StartsWith($label) -and !$row.Current.IsEnabled) { return $true }
        }
    }
    Press-Key 27
    $null = Wait-Until 'command palette dismissed' { !(Find-Element 'Search commands') }
}

foreach ($recipe in @('original','swapped')) {
    $app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--workspace',$recipe,'--cols','154','--rows','38') -PassThru -WindowStyle Hidden -RedirectStandardError (Join-Path $State 'gui.log')
    try {
        $window = Wait-InputWindow
        $null = Wait-Until 'fixture control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
        $layout = if ($recipe -eq 'original') {
            Wait-Layout 'palette-ssh' 'Upper PowerShell' 'Lower PowerShell'
        } else {
            Wait-Layout 'Lower PowerShell' 'palette-ssh' 'Upper PowerShell'
        }
        $ssh = $layout['palette-ssh'].id
        $null = Control @('wait-for-text','--pane',"$ssh",'--timeout','15','ready')
        if ($recipe -eq 'swapped') {
            $null = Measure-Positions $layout 'Lower PowerShell' 'palette-ssh' 'Upper PowerShell'
            Send-FocusedSsh $ssh 'reopened/'
            continue
        }
        $upper = $layout['Upper PowerShell'].id
        $lower = $layout['Lower PowerShell'].id
        foreach ($shell in @($upper,$lower)) {
            $null = Control @('wait-for-text','--pane',"$shell",'--timeout','15','PS ')
        }
        $upperPid = Shell-Identity $upper 'InitA' 'upper' -Initialize
        $lowerPid = Shell-Identity $lower 'InitB' 'lower' -Initialize
        if ($upperPid -eq $lowerPid) { throw 'Expected separate PowerShell processes' }
        Send-FocusedSsh $ssh 'before/'
        Assert-NoLeftNeighbor
        $baseline = Measure-Positions $layout 'palette-ssh' 'Upper PowerShell' 'Lower PowerShell'
        # Initial worker frames can still report their startup grid. Freeze the
        # exact slot sizes only after the live shells and UIA canvases are ready.
        $original = Wait-Layout 'palette-ssh' 'Upper PowerShell' 'Lower PowerShell' $layout
        # Lower right covers 43% of the tab, more than the full-height SSH pane (37.5%).
        Run-Palette 'Swap with largest split    F17'
        Wait-Swap 'Lower PowerShell' 'Upper PowerShell' 'palette-ssh'
        Run-Palette 'Undo pane layout'
        Wait-Swap 'palette-ssh' 'Upper PowerShell' 'Lower PowerShell'

        # Both right-hand cells touch SSH. The lower pane has the larger shared edge.
        Run-Palette 'Swap pane right'
        Wait-Swap 'Lower PowerShell' 'Upper PowerShell' 'palette-ssh'
        Send-FocusedSsh $ssh 'right/'

        # SSH is split 3. Preview the left slot twice, cancelling the first time.
        $prior = Control @('get-tab-layout','--pane',"$ssh")
        foreach ($cancel in $true,$false) {
            if ($cancel) { Run-Palette 'Swap with split visually    F16' }
            else { Press-Key 0x7f } # F16
            $null = Wait-Until 'the swap picker starts on SSH' {
                (Find-Element 'Swap with split visually' ([System.Windows.Automation.ControlType]::Text)) -and
                    (Find-Element 'Cancel split swap') -and (Find-Element 'Split 3 of 3')
            }
            if ($cancel) { Preview-LeftSplit } else { Press-Key 0x31 }
            $null = Wait-Until 'split 1 is previewed' { Find-Element 'Split 1 of 3' }
            Wait-SplitFocus $ssh
            if ((Control @('get-tab-layout','--pane',"$ssh")).layout_revision -ne $prior.layout_revision) {
                throw 'Previewing a swap changed the layout'
            }
            if ($cancel) { Press-Key 0x1b } else { Press-Key 0x0d }
            $null = Wait-Until 'the swap picker closes' { !(Find-Element 'Cancel split swap') }
            Wait-SplitFocus $ssh
            if ($cancel -and (Control @('get-tab-layout','--pane',"$ssh")).layout_revision -ne $prior.layout_revision) {
                throw 'Escape changed the layout'
            }
        }
        Wait-Swap 'palette-ssh' 'Upper PowerShell' 'Lower PowerShell'
        Run-Palette 'Undo pane layout'
        Wait-Swap 'Lower PowerShell' 'Upper PowerShell' 'palette-ssh'
        Wait-SplitFocus $ssh
        $restored = Control @('get-tab-layout','--pane',"$ssh")
        if (!$restored.can_redo -or ($restored.layout | ConvertTo-Json -Compress) -cne ($prior.layout | ConvertTo-Json -Compress)) {
            throw 'Undo did not restore the previous split tree in one step'
        }

        # After the swap, layout order is Lower, Upper, SSH. Wrap within
        # this tab even with another shell open immediately after it.
        $background = (Control @('open','--profile','Palette PowerShell')).pane
        $null = Control @('wait-for-text','--pane',"$background",'--timeout','15','PS ')
        Wait-SplitFocus $ssh
        Run-Palette 'Focus next split    F13'
        Wait-SplitFocus $lower
        Press-Key 0x7c # F13
        Wait-SplitFocus $upper
        Press-Key 0x7c
        Wait-SplitFocus $ssh

        # Preview on SSH so the fixture's exact input trace also catches any
        # arrows, digits, Enter or Escape accidentally delivered to the shell.
        Run-Palette 'Choose split visually    F15'
        Wait-SplitMap 3
        Press-Key 0x26 # Up previews Upper without moving focus.
        Wait-SplitMap 2
        Wait-SplitFocus $ssh
        Press-Key 0x0d
        Wait-SplitFocus $upper
        Press-Key 0x7c # F13 returns to SSH
        Wait-SplitFocus $ssh

        Press-Key 0x7e # F15
        Wait-SplitMap 3
        Press-Key 0x37
        Wait-SplitMap 0
        Press-Key 0x0d # No split 7. Keep the picker open.
        Wait-SplitFocus $ssh
        Wait-SplitMap 0
        Press-Key 0x08
        Wait-SplitMap 3
        Press-Key 0x31
        Wait-SplitMap 1
        Wait-SplitFocus $ssh
        Press-Key 0x1b
        $null = Wait-Until 'Escape dismisses the map' { !(Find-Element 'Cancel split selection') }
        Wait-SplitFocus $ssh

        # Zoom follows each split, including the reverse wrap from Lower to SSH.
        $null = Control @('zoom-pane','--pane',"$ssh",'--on')
        Wait-SplitFocus $ssh -Zoomed
        Press-Key 0x7e
        Wait-SplitMap 3
        Preview-LeftSplit
        Wait-SplitFocus $ssh -Zoomed
        Press-Key 0x27 # Return to SSH using the underlying layout even while zoomed.
        Wait-SplitMap 3 -ClickFirst # The other panes remain selectable while zoomed.
        Wait-SplitFocus $lower -Zoomed
        Press-Key 0x7d # F14 wraps to SSH without leaving zoom.
        Wait-SplitFocus $ssh -Zoomed
        Run-Palette 'Focus previous split    F14'
        Wait-SplitFocus $upper -Zoomed
        Press-Key 0x7d # F14
        Wait-SplitFocus $lower -Zoomed
        Press-Key 0x7d
        Wait-SplitFocus $ssh -Zoomed
        $null = Control @('zoom-pane','--pane',"$ssh",'--off')
        $closed = Control @('close-pane','--pane',"$background")
        if (!$closed.tab_closed) { throw 'Expected the extra shell in its own tab' }
        $null = Wait-Layout 'Lower PowerShell' 'Upper PowerShell' 'palette-ssh' $original -AfterSwap

        Press-Key 0x77 # remapped F8 swaps the now-focused bottom-right SSH pane up
        Wait-Swap 'Lower PowerShell' 'palette-ssh' 'Upper PowerShell'
        # From the smallest slot, the shortcut must pick the lower right, not the left.
        Press-Key 0x80 # F17
        Wait-Swap 'Lower PowerShell' 'Upper PowerShell' 'palette-ssh'
        Run-Palette 'Undo pane layout'
        Wait-Swap 'Lower PowerShell' 'palette-ssh' 'Upper PowerShell'
        Send-FocusedSsh $ssh 'up/'
        if ((Shell-Identity $upper 'AfterA' 'upper') -ne $upperPid -or
            (Shell-Identity $lower 'AfterB' 'lower') -ne $lowerPid) {
            throw 'Swapping lost a PowerShell process or its live variables'
        }

        Run-Palette ('Workspaces' + [char]0x2026)
        $field = Wait-Until 'workspace name field' { Find-Element 'Workspace name' ([System.Windows.Automation.ControlType]::Edit) }
        $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('swapped')
        Invoke-Button (Wait-Until 'enabled Save workspace' {
            $save = Find-Element 'Save workspace' ([System.Windows.Automation.ControlType]::Button)
            if ($save -and $save.Current.IsEnabled) { $save }
        })
        $null = Wait-Until 'workspace saved with the swapped split tree' { Find-Element 'Saved swapped' }
        $saved = (Get-Content $workspaces -Raw | ConvertFrom-Json).workspaces.swapped.tabs[0]
        if ($saved.layout.ratio -ne 0.375 -or $saved.layout.second.ratio -ne 0.3125 -or
            $saved.focused -ne $saved.layout.second.first.slot) { throw 'Saved divider ratios or focused slot changed' }
    } finally {
        Close-FixtureApp $app
    }
}
