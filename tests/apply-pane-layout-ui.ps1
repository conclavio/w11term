[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'support/native-ui.ps1')
$env:W11TERM_DATA_DIR = Join-Path $State 'data'
$env:W11TERM_SETTINGS_PATH = Join-Path $State 'appearance.json'
$profiles = Join-Path $State 'profiles.json'
$command = 'Apply saved pane layout' + [char]0x2026
$editor = 'Search saved pane layouts'

function Send-Bytes([long]$Pane, [string]$Text) {
    $bytes = [Convert]::ToBase64String([Text.Encoding]::UTF8.GetBytes($Text))
    $null = Control @('send-text','--pane',"$Pane",'--no-paste','--base64',$bytes)
}
function Shell-Identity([long]$Pane, [string]$Tag, [switch]$Init) {
    $line = if ($Init) { '$global:layoutPid=$PID;' } else { '' }
    Send-Bytes $Pane ($line + "'" + $Tag + "='+" + '$PID+"/"+$global:layoutPid' + [char]13)
    $pattern = "$Tag=(\d+)/(\d+)"
    $frame = Control @('wait-for-text','--pane',"$Pane",'--timeout','15','--regex',$pattern)
    $match = [regex]::Match($frame.text, $pattern)
    if (!$match.Success -or $match.Groups[1].Value -cne $match.Groups[2].Value) { throw "PowerShell state lost for $Tag" }
    $match.Groups[1].Value
}
function New-LocalSplit([long]$Pane) {
    $id = (Control @('split-pane','--pane',"$Pane",'--profile','Palette PowerShell','--axis','columns','--activate')).pane
    $null = Control @('wait-for-text','--pane',"$id",'--timeout','15','PS ')
    $id
}
function Find-Template {
    $field = Wait-PickerEditor $editor 'saved layout picker'
    $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('Benchlight')
    $buttons = [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::ControlTypeProperty, [System.Windows.Automation.ControlType]::Button)
    $null = Wait-Until 'one matching three-pane tab from Benchlight' {
        try {
            $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
            $rows = @($root.FindAll([System.Windows.Automation.TreeScope]::Descendants, $buttons) |
                Where-Object { $_.Current.Name -match '^(Benchlight|Alternate)' -and $_.Current.IsEnabled })
            $rows.Count -eq 1 -and $rows[0].Current.Name -like 'Benchlight*Cutover*'
        } catch {
            if (!(Test-RetiredNativeProvider $_)) { throw }
        }
    }
}
function Get-Split { Control @('get-tab-layout','--pane',"$ssh") }
function Assert-SameSplit($Expected, [string]$Reason) {
    $current = Get-Split
    if ($current.layout_revision -ne $Expected.layout_revision -or $current.focused_pane -ne $right -or
        !$current.selected -or $current.zoomed -or $current.can_undo -ne $Expected.can_undo -or
        $current.can_redo -ne $Expected.can_redo -or
        ($current.layout | ConvertTo-Json -Compress) -cne ($Expected.layout | ConvertTo-Json -Compress)) {
        throw "$Reason changed the layout, focus or history"
    }
}
function Invoke-SavedLayout($Prior, [bool]$Changed) {
    $reply = Control @('apply-workspace-layout','--pane',"$mid",'--layout-revision',"$($Prior.layout_revision)",
        '--name','Benchlight','--tab-index','1')
    if ($reply.pane -ne $mid -or $reply.window_id -ne $Prior.window_id -or $reply.tab_id -ne $Prior.tab_id -or
        $reply.name -cne 'Benchlight' -or $reply.tab_index -ne 1 -or $reply.changed -isnot [bool] -or
        $reply.changed -ne $Changed -or $reply.layout_revision -le 0 -or
        ($reply.layout_revision -ne $Prior.layout_revision) -ne $Changed) {
        throw "Unexpected saved layout reply: $($reply | ConvertTo-Json -Compress)"
    }
    $reply.layout_revision
}
function Get-LivePanes {
    $p = @((Control @('list')).sessions | Sort-Object id)
    if ($p.Count -eq 3 -and ($p.id -join ',') -eq "$ssh,$mid,$right" -and $p[2].active -and
        @($p.tab_id | Select-Object -Unique).Count -eq 1 -and
        @($p | Where-Object { !$_.visible -or $_.connection_generation -lt 1 }).Count -eq 0) { $p }
}
function Assert-LivePanes([switch]$Original) {
    $null = Wait-Until 'original sessions, focus and measured PTY dimensions' {
        $p = @(Get-LivePanes)
        if ($p.Count -ne 3) { return $false }
        for ($i = 0; $i -lt 3; $i++) {
            $old = $before[$i]
            $new = $p[$i]
            if ($old.window_id -ne $new.window_id -or $old.tab_id -ne $new.tab_id -or
                $old.connection_generation -ne $new.connection_generation -or $old.label -cne $new.label -or
                $old.active -ne $new.active) { return $false }
            if ($Original -and ($old.cols -ne $new.cols -or $old.rows -ne $new.rows)) { return $false }
        }
        if ($Original) { return $true }
        # The two upper panes split the width 3:5. The bottom shell spans
        # the full width. Allow for the new divider and per-pane chrome.
        $p[0].rows -eq $p[1].rows -and $p[0].rows -gt $p[2].rows -and
            [Math]::Abs($p[0].rows + $p[2].rows + $cost.Rows - $full.rows) -le 2 -and
            [Math]::Abs($p[0].rows - 0.625 * $full.rows) -le 3 -and
            [Math]::Abs($p[0].cols + $p[1].cols + $cost.Columns - $full.cols) -le 2 -and
            [Math]::Abs($p[0].cols - 0.375 * $full.cols) -le 3 -and
            [Math]::Abs($p[2].cols - $full.cols) -le 1
    }
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh','--cols','177','--rows','35') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'fixture control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $ssh = (Control @('list')).sessions[0].id
    $null = Control @('wait-for-text','--pane',"$ssh",'--timeout','15','ready')
    $full = (Control @('list')).sessions[0]
    $mid = New-LocalSplit $ssh
    $right = New-LocalSplit $mid
    $before = @(Wait-Until 'three measured columns' {
        $p = @(Get-LivePanes)
        if ($p.Count -eq 3 -and @($p.rows | Select-Object -Unique).Count -eq 1 -and
            $p[0].cols -gt $p[1].cols + 10 -and [Math]::Abs($p[1].cols - $p[2].cols) -le 1) { $p }
    })
    $cost = Wait-Until 'physical cell size' { Get-PaneSplitCost $ssh }
    $firstPid = Shell-Identity $mid midBefore -Init
    $secondPid = Shell-Identity $right rightBefore -Init
    if ($firstPid -eq $secondPid) { throw 'Expected distinct PowerShell sessions' }
    $initial = Get-Split
    $tree = $initial.layout | ConvertTo-Json -Compress

    Invoke-NativeMenuAction 'Pane layout' $command -Submenu 'Arrange panes'
    Find-Template
    Press-Key 27
    $null = Wait-Until 'Esc closes the saved layout picker' { !(Find-Element $editor) }
    Assert-LivePanes -Original
    $cancelled = Get-Split
    if ($cancelled.layout_revision -ne $initial.layout_revision -or ($cancelled.layout | ConvertTo-Json -Compress) -cne $tree) {
        throw 'Cancelling the picker changed the split'
    }

    Run-Palette $command
    Find-Template
    Press-Key 13
    $null = Wait-Until 'Enter applies the selected layout' { !(Find-Element $editor) }
    Assert-LivePanes
    $tab = Get-Split
    $nodes = $tab.layout
    $outer = $nodes[0]
    $inner = $nodes[$outer.first]
    $order = @($nodes[$inner.first].pane, $nodes[$inner.second].pane, $nodes[$outer.second].pane)
    if (!$tab.selected -or $tab.zoomed -or !$tab.can_undo -or $tab.focused_pane -ne $right -or
        $outer.axis -cne 'rows' -or $outer.ratio -ne 0.625 -or $inner.axis -cne 'columns' -or
        $inner.ratio -ne 0.375 -or ($order -join ',') -ne "$ssh,$mid,$right") {
        throw "Wrong saved divider geometry, order or focus: $($tab | ConvertTo-Json -Depth 5 -Compress)"
    }
    Send-Bytes $ssh 'layout-live'
    $null = Control @('wait-for-text','--pane',"$ssh",'--timeout','15','layout-live')
    if ((Shell-Identity $mid midAfter) -cne $firstPid -or (Shell-Identity $right rightAfter) -cne $secondPid) {
        throw 'Applying a saved layout replaced a shell'
    }
    Run-Palette 'Undo pane layout'
    Assert-LivePanes -Original
    $restored = Get-Split
    if (!$restored.can_redo -or ($restored.layout | ConvertTo-Json -Compress) -cne $tree) {
        throw 'Undo did not restore the original dividers in a single step'
    }

    # Target a nonfocused pane. The first saved tab has only one leaf.
    $wrong = & $Cli --pid $app.Id apply-workspace-layout --pane $mid --layout-revision $restored.layout_revision --name Benchlight --tab-index 0 | ConvertFrom-Json
    if ($LASTEXITCODE -eq 0 -or $wrong.ok -or !$wrong.error) { throw 'Accepted a saved tab with a different pane count' }
    Assert-SameSplit $restored 'A mismatched tab'

    $revision = Invoke-SavedLayout $restored $true
    Assert-LivePanes
    $applied = Get-Split
    if (!$applied.selected -or $applied.zoomed -or $applied.focused_pane -ne $right -or !$applied.can_undo -or
        $applied.can_redo -or $applied.layout_revision -ne $revision -or
        ($applied.layout | ConvertTo-Json -Compress) -cne ($tab.layout | ConvertTo-Json -Compress)) {
        throw 'The control command did not reproduce the exact picker layout, order and focus'
    }
    # Alternate has the right pane count but a different outer ratio. A stale
    # command must not apply it, even though it would fit the same live tab.
    $stale = & $Cli --pid $app.Id apply-workspace-layout --pane $mid --layout-revision $restored.layout_revision --name Alternate --tab-index 1 | ConvertFrom-Json
    if ($LASTEXITCODE -eq 0 -or $stale.ok -or $stale.error -notlike '*revision*') { throw 'Expected stale layout revision rejection' }
    Assert-SameSplit $applied 'A stale request'
    $latest = Invoke-SavedLayout $applied $false
    Assert-SameSplit $applied 'Reapplying the same saved layout'
    if ((Shell-Identity $mid midCli) -cne $firstPid -or (Shell-Identity $right rightCli) -cne $secondPid) {
        throw 'The control command replaced a live PowerShell process'
    }
    $undo = Control @('undo-pane-layout','--pane',"$mid",'--layout-revision',"$latest")
    Assert-LivePanes -Original
    $final = Get-Split
    if ($final.layout_revision -ne $undo.layout_revision -or $final.layout_revision -eq $latest -or
        !$final.can_redo -or $final.focused_pane -ne $right -or ($final.layout | ConvertTo-Json -Compress) -cne $tree) {
        throw 'Undo of the control command did not restore the original layout in one step'
    }
    Send-Bytes $ssh ([Environment]::NewLine + 'layout-undone')
    $null = Control @('wait-for-text','--pane',"$ssh",'--timeout','15','layout-undone')
    Wait-Focus $right
} catch {
    $observed = try { (Control @('list')).sessions | Select-Object id,active,visible,cols,rows,tab_id,connection_generation | ConvertTo-Json -Compress } catch {}
    throw "$_ at $($_.ScriptStackTrace). Pane grids: $observed"
} finally {
    Close-FixtureApp $app
}
