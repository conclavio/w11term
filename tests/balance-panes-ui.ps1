[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'support/native-ui.ps1')
$env:W11TERM_DATA_DIR = Join-Path $State 'data'
$env:W11TERM_SETTINGS_PATH = Join-Path $State 'appearance.json'
[IO.File]::WriteAllText($env:W11TERM_SETTINGS_PATH, '{"shortcuts":{"command_palette":"F7","zoom_pane":"F6","arrange_panes_rows":"F8","undo_pane_layout":"F9"}}')
$profiles = Join-Path $State 'profiles.json'
$balance = 'Balance panes'
$grid = 'Arrange panes in a grid'
$undo = 'Undo pane layout    F9'
$redo = 'Redo pane layout'
$button = [System.Windows.Automation.ControlType]::Button

function Assert-LayoutCommandsDisabled([string[]]$Commands = @($balance, $grid, $undo, $redo)) {
    $field = Open-Palette $Commands[0]
    foreach ($command in $Commands) {
        $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue($command)
        $null = Wait-Until "disabled '$command' command" {
            $item = Find-Element $command $button
            $item -and !$item.Current.IsEnabled
        }
    }
    Press-Key 27
    $null = Wait-Until 'command palette dismissed' { !(Find-Element 'Search commands') }
}
function Send-Bytes([int]$Pane, [string]$Text) {
    $encoded = [Convert]::ToBase64String([Text.Encoding]::UTF8.GetBytes($Text))
    $null = Control @('send-text','--pane',"$Pane",'--no-paste','--base64',$encoded)
}
function Shell-Proof([int]$Pane, [string]$Tag, [switch]$Init) {
    $cmd = if ($Init) { '$global:balancePid = $PID; ' } else { '' }
    $cmd += "'" + $Tag + "=' + " + '$PID + "/" + $global:balancePid' + [char]13
    Send-Bytes $Pane $cmd
    $pattern = "$Tag=(\d+)/(\d+)"
    $frame = Control @('wait-for-text','--pane',"$Pane",'--timeout','15','--regex',$pattern)
    $m = [regex]::Match($frame.text, $pattern)
    if (!$m.Success -or $m.Groups[1].Value -cne $m.Groups[2].Value) { throw "PowerShell state lost for $Tag" }
    return $m.Groups[1].Value
}
function Three-Panes {
    $panes = @((Control @('list')).sessions | Sort-Object id)
    if ($panes.Count -eq 3 -and @($panes | Where-Object { !$_.visible -or $_.connection_generation -lt 1 }).Count -eq 0 -and
        @($panes.tab_id | Select-Object -Unique).Count -eq 1 -and $panes[2].active) { $panes }
}
function Wait-LiveGeometry([string]$Mode) {
    $splitWidth = ($before.cols | Measure-Object -Sum).Sum
    $fullHeight = $before[0].rows
    $null = Wait-Until "three original panes in $Mode with the same active PowerShell" {
        $p = @(Three-Panes)
        if ($p.Count -ne 3) { return $false }
        for ($i = 0; $i -lt 3; $i++) {
            $old = $before[$i]
            $new = $p[$i]
            if ($new.id -ne $old.id -or $new.tab_id -ne $old.tab_id -or $new.window_id -ne $old.window_id -or
                $new.active -ne $old.active -or $new.connection_generation -ne $old.connection_generation) { return $false }
        }
        $widths = $p.cols | Measure-Object -Minimum -Maximum -Sum
        $heights = $p.rows | Measure-Object -Minimum -Maximum -Sum
        switch ($Mode) {
            'custom' {
                $heights.Minimum -eq $fullHeight -and $heights.Maximum -eq $fullHeight -and
                    [Math]::Abs($widths.Sum - $splitWidth) -le 2 -and
                    $p[0].cols -gt $p[1].cols + 10 -and [Math]::Abs($p[1].cols - $p[2].cols) -le 1
            }
            'columns' {
                $heights.Minimum -eq $fullHeight -and $heights.Maximum -eq $fullHeight -and
                    $widths.Maximum - $widths.Minimum -le 1 -and [Math]::Abs($widths.Sum - $splitWidth) -le 2
            }
            'grid' {
                # SSH and the middle PowerShell share the top row. The focused shell spans the bottom.
                $heights.Maximum - $heights.Minimum -le 1 -and [Math]::Abs($p[0].rows + $p[2].rows + $cost.Rows - $fullHeight) -le 2 -and
                    [Math]::Abs($p[0].cols - $p[1].cols) -le 1 -and [Math]::Abs($p[0].cols + $p[1].cols + $cost.Columns - $fullWidth) -le 2 -and
                    [Math]::Abs($p[2].cols - $fullWidth) -le 1
            }
            'rows' {
                $widths.Minimum -eq $widths.Maximum -and [Math]::Abs($widths.Maximum - $fullWidth) -le 1 -and
                    $heights.Maximum - $heights.Minimum -le 1 -and [Math]::Abs($heights.Sum + 2 * $cost.Rows - $fullHeight) -le 3
            }
            'main-left' {
                [Math]::Abs($p[1].cols - 0.6 * $fullWidth) -le 3 -and $p[1].rows -eq $fullHeight -and
                    $p[0].cols -eq $p[2].cols -and [Math]::Abs($p[0].rows - $p[2].rows) -le 1 -and
                    [Math]::Abs($p[0].rows + $p[2].rows + $cost.Rows - $fullHeight) -le 2
            }
            'main-top' {
                [Math]::Abs($p[1].rows - 0.6 * $fullHeight) -le 3 -and [Math]::Abs($p[1].cols - $fullWidth) -le 1 -and
                    $p[0].rows -eq $p[2].rows -and [Math]::Abs($p[0].cols - $p[2].cols) -le 1 -and
                    [Math]::Abs($p[0].cols + $p[2].cols + $cost.Columns - $fullWidth) -le 2
            }
        }
    }
}
function Assert-CustomColumns {
    Wait-LiveGeometry 'custom'
    $tab = Control @('get-tab-layout','--pane',"$right")
    if (!$tab.selected -or $tab.zoomed -or $tab.focused_pane -ne $right -or
        ($tab.layout | ConvertTo-Json -Compress) -cne $customTree) {
        throw 'Pane layout history lost the custom divider, pane order or selection'
    }
}
function Assert-HistoryReply($Reply, [string]$Direction, $Prior) {
    if ($Reply.pane -ne $mid -or $Reply.direction -cne $Direction -or
        $Reply.window_id -ne $Prior.window_id -or $Reply.tab_id -ne $Prior.tab_id -or
        $Reply.layout_revision -le 0 -or $Reply.layout_revision -eq $Prior.layout_revision) {
        throw "Unexpected $Direction reply: $($Reply | ConvertTo-Json -Compress)"
    }
}
function Assert-LiveArrangement([string]$Mode, [string]$Probe) {
    Wait-LiveGeometry $Mode
    $tab = Control @('get-tab-layout','--pane',"$right")
    $nodes = $tab.layout
    $root = $nodes[0]
    $expected = "$ssh,$mid,$right"
    if ($Mode -eq 'grid') {
        $pair = $nodes[$root.first]
        $order = @($nodes[$pair.first].pane, $nodes[$pair.second].pane, $nodes[$root.second].pane)
        $axes = $root.axis -eq 'rows' -and $pair.axis -eq 'columns'
    } else {
        $pair = $nodes[$root.second]
        $order = @($nodes[$root.first].pane, $nodes[$pair.first].pane, $nodes[$pair.second].pane)
        if ($Mode -in 'main-left','main-top') {
            $expected = "$mid,$ssh,$right"
            $axis = if ($Mode -eq 'main-left') { 'columns' } else { 'rows' }
            $axes = $root.axis -eq $axis -and $pair.axis -ne $axis -and $root.ratio -eq 0.6 -and $pair.ratio -eq 0.5
        } else {
            $axes = $root.axis -eq $Mode -and $pair.axis -eq $Mode
        }
    }
    if (!$tab.selected -or $tab.zoomed -or $tab.focused_pane -ne $right -or !$axes -or
        ($order -join ',') -ne $expected) { throw "Wrong layout, order or focus after arranging in $Mode" }
    # A previous echo can move into scrollback as the SSH pane shrinks.
    # Require a fresh round trip on the original channel after every change.
    Send-Bytes $ssh "`r`n$Probe"
    $null = Control @('wait-for-text','--pane',"$ssh",'--timeout','15',$Probe)
}
function New-ShellSplit([int[]]$Existing) {
    Run-Palette 'Split right with Palette PowerShell'
    $pane = Wait-Until 'new active local shell in the original split tab' {
        $p = (Control @('list')).sessions | Where-Object { $_.id -notin $Existing -and $_.active -and $_.label -ceq 'Palette PowerShell' }
        if ($p) { $p.id }
    }
    $null = Control @('wait-for-text','--pane',"$pane",'--timeout','15','PS ')
    return $pane
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh','--cols','177','--rows','35') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'fixture control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $ssh = (Control @('list')).sessions[0].id
    $null = Control @('wait-for-text','--pane',"$ssh",'--timeout','15','ready')
    Assert-LayoutCommandsDisabled
    $fullWidth = (Control @('list')).sessions[0].cols
    $mid = New-ShellSplit @($ssh)
    $right = New-ShellSplit @($ssh,$mid)
    $before = @(Wait-Until 'three uneven columns with stable PTY measurements' {
        $p = @(Three-Panes)
        if ($p.Count -eq 3 -and @($p.rows | Select-Object -Unique).Count -eq 1 -and
            $p[0].cols -gt $p[1].cols + 10 -and [Math]::Abs($p[1].cols - $p[2].cols) -le 1) { $p }
    })
    $cost = Wait-Until 'measured cell size at this DPI' { Get-PaneSplitCost $ssh }
    $middlePid = Shell-Proof $mid midBefore -Init
    $rightPid = Shell-Proof $right rightBefore -Init
    if ($middlePid -eq $rightPid) { throw 'Expected distinct PowerShell processes' }

    Press-Key 0x75 # F6 toggles zoom in this fixture.
    $null = Wait-Until 'only the right-hand PowerShell is visible while zoomed' {
        $p = @((Control @('list')).sessions | Where-Object visible)
        $p.Count -eq 1 -and $p[0].id -eq $right
    }
    Assert-LayoutCommandsDisabled
    Press-Key 0x75
    $null = Wait-Until 'uneven columns restored after zoom' {
        $p = @(Three-Panes)
        $p.Count -eq 3 -and $p[0].cols -eq $before[0].cols -and $p[1].cols -eq $before[1].cols -and $p[2].cols -eq $before[2].cols
    }

    Invoke-NativeMenuAction 'Pane layout' $balance
    Wait-LiveGeometry 'columns'
    if ((Shell-Proof $mid midAfter) -cne $middlePid -or (Shell-Proof $right rightAfter) -cne $rightPid) {
        throw 'Balancing restarted a PowerShell process'
    }
    Send-Bytes $ssh 'balance-ssh-live'
    $null = Control @('wait-for-text','--pane',"$ssh",'--timeout','15','balance-ssh-live')
    Wait-Focus $right

    Run-Palette $grid
    Assert-LiveArrangement 'grid' 'ui-grid'
    Press-Key 0x77 # F8 in this fixture.
    Assert-LiveArrangement 'rows' 'ui-rows'
    Invoke-NativeMenuAction 'Pane layout' 'Arrange panes in columns' -Submenu 'Arrange panes'
    Assert-LiveArrangement 'columns' 'ui-columns'

    # A control client names a nonfocused pane, leaving the right shell active.
    $check = @('get-tab-layout','--pane',"$mid")
    foreach ($layout in @('main-left', 'main-top', 'grid', 'rows', 'columns', 'balance')) {
        if ($layout -eq 'balance') {
            $null = Control @('resize-split','--pane',"$ssh",'--target-pane',"$mid",'--percent','43.75')
            Wait-LiveGeometry 'custom'
            $custom = (Control @('get-tab-layout','--pane',"$right")).layout
            if ($custom[0].ratio -ne 0.4375) { throw 'The custom divider was not applied' }
            $customTree = $custom | ConvertTo-Json -Compress
        }
        $argsForLayout = @('arrange-panes','--pane',"$mid",'--layout',$layout)
        $result = Control $argsForLayout
        if (!$result.changed -or $result.layout -cne $layout -or $result.pane -ne $mid -or
            $result.window_id -ne $before[0].window_id -or $result.tab_id -ne $before[0].tab_id) {
            throw "Unexpected layout edit reply for $layout"
        }
        $mode = if ($layout -eq 'balance') { 'columns' } else { $layout }
        Assert-LiveArrangement $mode "cli-$layout"
        $prior = Control $check
        $changed = (Control $argsForLayout).changed
        $next = Control $check
        if ($changed -ne $false -or $prior.layout_revision -le 0 -or $next.layout_revision -ne $prior.layout_revision) {
            $measurements = foreach ($id in $ssh,$mid,$right) { Control @('inspect','--pane',"$id") | Select-Object dpi,pixel_width,pixel_height }
            throw "Repeating $layout changed the layout again. $($prior | ConvertTo-Json -Depth 4 -Compress) -> $($next | ConvertTo-Json -Depth 4 -Compress) $($measurements | ConvertTo-Json -Compress)"
        }
        if ($layout -in 'main-left','main-top') {
            $restore = Control @('undo-pane-layout','--pane',"$mid",'--layout-revision',"$($prior.layout_revision)")
            Assert-HistoryReply $restore 'undo' $prior
            Assert-LiveArrangement 'columns' "undo-$layout"
        }
    }
    # The repeated balance request must not add a history entry. Undo the
    # balance, then the resize, and redo just the resize through the menu.
    Run-Palette $undo
    Assert-CustomColumns
    Press-Key 0x78 # F9 in this fixture.
    Assert-LiveArrangement 'columns' 'undo-resize'
    Invoke-NativeMenuAction 'Pane layout' $redo -Submenu 'Arrange panes'
    Assert-CustomColumns

    # Branch away from the pending balance and exercise both axes of the grid.
    Run-Palette $grid
    Assert-LiveArrangement 'grid' 'new-grid'
    Assert-LayoutCommandsDisabled @($redo)
    Press-Key 0x78
    Assert-CustomColumns
    Run-Palette $redo
    Assert-LiveArrangement 'grid' 'redo-grid'

    # Retrying a stale undo must not apply a second, otherwise valid undo.
    $start = Control $check
    if ($start.layout_revision -le 0 -or $start.can_undo -ne $true -or $start.can_redo -ne $false) {
        throw 'The new grid did not expose the expected layout history'
    }
    $undoArgs = @('undo-pane-layout','--pane',"$mid",'--layout-revision',"$($start.layout_revision)")
    $undone = Control $undoArgs
    Assert-HistoryReply $undone 'undo' $start
    Assert-CustomColumns
    $restored = Control $check
    if ($restored.layout_revision -ne $undone.layout_revision -or $restored.can_undo -ne $true -or $restored.can_redo -ne $true) {
        throw 'Expected both directions to be available after undo'
    }
    $rejected = & $Cli --pid $app.Id @undoArgs | ConvertFrom-Json
    if ($LASTEXITCODE -eq 0 -or $rejected.ok -or $rejected.error -notlike '*revision*') {
        throw 'Replaying an undo with a stale layout revision was not rejected as stale'
    }
    $unchanged = Control $check
    if ($unchanged.layout_revision -ne $restored.layout_revision -or ($unchanged.layout | ConvertTo-Json -Compress) -cne $customTree) {
        throw 'A stale undo request changed the layout or its revision'
    }
    $redone = Control @('redo-pane-layout','--pane',"$mid",'--layout-revision',"$($restored.layout_revision)")
    Assert-HistoryReply $redone 'redo' $restored
    Wait-LiveGeometry 'grid'
    $final = Control $check
    if ($final.layout_revision -ne $redone.layout_revision -or $final.layout_revision -eq $start.layout_revision -or
        $final.can_undo -ne $true -or $final.can_redo -ne $false -or $final.focused_pane -ne $right -or
        ($final.layout | ConvertTo-Json -Compress) -cne ($start.layout | ConvertTo-Json -Compress)) {
        throw 'Redo did not restore the exact grid and selection at a fresh revision'
    }
    if ((Shell-Proof $mid midArranged) -cne $middlePid -or (Shell-Proof $right rightArranged) -cne $rightPid) {
        throw 'Arranging panes restarted a PowerShell process'
    }
    Wait-Focus $right
} catch {
    $observed = try { (Control @('list')).sessions | Select-Object id,active,visible,cols,rows,tab_id,connection_generation | ConvertTo-Json -Compress } catch {}
    throw "$_ at $($_.ScriptStackTrace). Pane grids: $observed"
} finally {
    Close-FixtureApp $app
}
