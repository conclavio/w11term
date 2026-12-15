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
function Assert-LiveArrangement([string]$Mode, [string]$Probe) {
    Wait-LiveGeometry $Mode
    $tab = Control @('get-tab-layout','--pane',"$right")
    $nodes = $tab.layout
    $root = $nodes[0]
    if ($Mode -eq 'grid') {
        $pair = $nodes[$root.first]
        $order = @($nodes[$pair.first].pane, $nodes[$pair.second].pane, $nodes[$root.second].pane)
        $axes = $root.axis -eq 'rows' -and $pair.axis -eq 'columns'
    } else {
        $pair = $nodes[$root.second]
        $order = @($nodes[$root.first].pane, $nodes[$pair.first].pane, $nodes[$pair.second].pane)
        $axes = $root.axis -eq $Mode -and $pair.axis -eq $Mode
    }
    if (!$tab.selected -or $tab.zoomed -or $tab.focused_pane -ne $right -or !$axes -or
        ($order -join ',') -ne "$ssh,$mid,$right") { throw "Wrong layout, order or focus after arranging in $Mode" }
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
    foreach ($layout in @('grid', 'rows', 'columns', 'balance')) {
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
        $check = @('get-tab-layout','--pane',"$mid")
        $prior = (Control $check).layout | ConvertTo-Json -Compress
        if ((Control $argsForLayout).changed -ne $false) {
            $next = (Control $check).layout | ConvertTo-Json -Compress
            $measurements = foreach ($id in $ssh,$mid,$right) { Control @('inspect','--pane',"$id") | Select-Object dpi,pixel_width,pixel_height }
            throw "Repeating $layout changed the layout again. $prior -> $next $($measurements | ConvertTo-Json -Compress)"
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
