[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'support/native-ui.ps1')
$env:W11TERM_DATA_DIR = Join-Path $State 'data'
$env:W11TERM_SETTINGS_PATH = Join-Path $State 'appearance.json'
$profiles = Join-Path $State 'profiles.json'
$command = 'Apply pane layout' + [char]0x2026
$editor = 'Search pane layouts'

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
function New-LocalSplit([long]$Pane, [string]$Axis = 'columns') {
    $id = (Control @('split-pane','--pane',"$Pane",'--profile','Palette PowerShell','--axis',$Axis,'--activate')).pane
    $null = Control @('wait-for-text','--pane',"$id",'--timeout','15','PS ')
    $id
}
function Wait-Template([string]$Pattern, [bool]$Enabled) {
    $buttons = [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::ControlTypeProperty, [System.Windows.Automation.ControlType]::Button)
    $null = Wait-Until "one matching layout '$Pattern' (enabled=$Enabled)" {
        try {
            $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
            $rows = @($root.FindAll([System.Windows.Automation.TreeScope]::Descendants, $buttons) |
                Where-Object { $_.Current.Name -match '^(Benchlight|Alternate|Open . Tab |Main pane on )' })
            $rows.Count -eq 1 -and $rows[0].Current.Name -like $Pattern -and $rows[0].Current.IsEnabled -eq $Enabled
        } catch {
            if (!(Test-RetiredNativeProvider $_)) { throw }
        }
    }
}
function Find-Template([string]$Query = 'Benchlight', [string]$Pattern = 'Benchlight*Cutover*') {
    $field = Wait-PickerEditor $editor 'pane layout picker'
    $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue($Query)
    Wait-Template $Pattern $true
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
function Copy-Dividers($Destination, $From, [long]$SourcePane, [string]$ExpectedFailure) {
    $reply = & $Cli --pid $app.Id copy-tab-layout --pane $mid --layout-revision $Destination.layout_revision --source-pane $SourcePane --source-layout-revision $From.layout_revision | ConvertFrom-Json
    if ($ExpectedFailure) {
        if ($LASTEXITCODE -eq 0 -or $reply.ok -or $reply.error -notlike "*$ExpectedFailure*") {
            throw "Expected copy rejection for $ExpectedFailure, got $($reply | ConvertTo-Json -Compress)"
        }
        return
    }
    if ($LASTEXITCODE -ne 0 -or !$reply.ok) { throw "Could not copy layout: $($reply.error)" }
    $reply = $reply.result
    if ($reply.pane -ne $mid -or $reply.source_pane -ne $SourcePane -or
        $reply.tab_id -ne $Destination.tab_id -or $reply.source_tab_id -ne $From.tab_id -or
        $reply.window_id -ne $Destination.window_id -or $reply.source_layout_revision -ne $From.layout_revision -or
        $reply.changed -isnot [bool] -or $reply.layout_revision -le 0) {
        throw "Unexpected copied layout reply: $($reply | ConvertTo-Json -Compress)"
    }
    $reply
}
function Get-LivePanes {
    $p = @((Control @('list')).sessions | Where-Object { $_.tab_id -ne $sourceTab } | Sort-Object id)
    if ($p.Count -eq 3 -and ($p.id -join ',') -eq "$ssh,$mid,$right" -and $p[2].active -and
        @($p.tab_id | Select-Object -Unique).Count -eq 1 -and
        @($p | Where-Object { !$_.visible -or $_.connection_generation -lt 1 }).Count -eq 0) { $p }
}
function Assert-LivePanes([switch]$Original, [double]$Top = 0.625, [double]$Left = 0.375, [string]$Main) {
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
        if ($Main -eq 'left') {
            return [Math]::Abs($p[2].cols - 0.6 * $full.cols) -le 3 -and
                [Math]::Abs($p[2].rows - $full.rows) -le 1 -and $p[0].cols -eq $p[1].cols -and
                [Math]::Abs($p[0].cols + $p[2].cols + $cost.Columns - $full.cols) -le 2 -and
                [Math]::Abs($p[0].rows - $p[1].rows) -le 1 -and
                [Math]::Abs($p[0].rows + $p[1].rows + $cost.Rows - $full.rows) -le 2
        }
        if ($Main -eq 'top') {
            return [Math]::Abs($p[2].rows - 0.6 * $full.rows) -le 3 -and
                [Math]::Abs($p[2].cols - $full.cols) -le 1 -and $p[0].rows -eq $p[1].rows -and
                [Math]::Abs($p[0].rows + $p[2].rows + $cost.Rows - $full.rows) -le 2 -and
                [Math]::Abs($p[0].cols - $p[1].cols) -le 1 -and
                [Math]::Abs($p[0].cols + $p[1].cols + $cost.Columns - $full.cols) -le 2
        }
        # The bottom shell spans the full width. Allow for the new divider and per-pane chrome.
        $p[0].rows -eq $p[1].rows -and $p[0].rows -gt $p[2].rows -and
            [Math]::Abs($p[0].rows + $p[2].rows + $cost.Rows - $full.rows) -le 2 -and
            [Math]::Abs($p[0].rows - $Top * $full.rows) -le 3 -and
            [Math]::Abs($p[0].cols + $p[1].cols + $cost.Columns - $full.cols) -le 2 -and
            [Math]::Abs($p[0].cols - $Left * $full.cols) -le 3 -and
            [Math]::Abs($p[2].cols - $full.cols) -le 1
    }
}

function Test-MainPreset([string]$Side, [string]$OuterAxis, [string]$InnerAxis) {
    # The focused PowerShell is last in traversal order. It becomes the
    # large pane while SSH and the other shell retain their relative order.
    Run-Palette $command
    Find-Template "is:preset $Side" "Main pane on $Side*"
    Press-Key 13
    $null = Wait-Until "Enter applies main pane on $Side" { !(Find-Element $editor) }
    Assert-LivePanes -Main $Side
    $tab = Get-Split
    $nodes = $tab.layout
    $outer = $nodes[0]
    $inner = $nodes[$outer.second]
    $order = @($nodes[$outer.first].pane, $nodes[$inner.first].pane, $nodes[$inner.second].pane)
    if (!$tab.selected -or $tab.zoomed -or !$tab.can_undo -or $tab.can_redo -or $tab.focused_pane -ne $right -or
        $outer.axis -cne $OuterAxis -or $outer.ratio -ne 0.6 -or $inner.axis -cne $InnerAxis -or
        $inner.ratio -ne 0.5 -or ($order -join ',') -ne "$right,$ssh,$mid") {
        throw "Wrong main pane on $Side layout or focus: $($tab | ConvertTo-Json -Depth 5 -Compress)"
    }
    if ((Shell-Identity $mid "mid$Side") -cne $firstPid -or (Shell-Identity $right "right$Side") -cne $secondPid) {
        throw "Main pane on $Side replaced a live shell"
    }
    Run-Palette 'Undo pane layout'
    Assert-LivePanes -Original
    $restored = Get-Split
    if (!$restored.can_redo -or $restored.focused_pane -ne $right -or ($restored.layout | ConvertTo-Json -Compress) -cne $tree) {
        throw "Undo of main pane on $Side did not restore the exact split and focus in one step"
    }
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh','--cols','177','--rows','35') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $sourceTab = $null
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

    Test-MainPreset 'left' 'columns' 'rows'
    Test-MainPreset 'top' 'rows' 'columns'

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

    # Give a second, unsaved tab a split that neither workspace contains.
    # Its top-right pane has focus. The destination must keep its bottom pane focused.
    $source = (Control @('open','--profile','Palette PowerShell','--activate')).pane
    $null = Control @('wait-for-text','--pane',"$source",'--timeout','15','PS ')
    $bottom = New-LocalSplit $source 'rows'
    $upper = New-LocalSplit $source
    $sourcePid = Shell-Identity $upper sourceBefore -Init
    $divider = Control @('resize-split','--pane',"$source",'--target-pane',"$bottom",'--percent','59')
    $sourceTab = $divider.tab_id
    $null = Control @('rename-tab','--window',"$($divider.window_id)",'--tab',"$sourceTab",'--name','Canary')
    $null = Control @('focus-pane','--pane',"$right")
    Assert-LivePanes -Original
    $hidden = Control @('get-tab-layout','--pane',"$source")
    if ($hidden.selected -or $hidden.focused_pane -ne $upper -or $hidden.layout[0].ratio -ne 0.59) {
        throw 'The source split did not retain its focus and geometry'
    }

    $pattern = 'Open * Tab 2 * Canary*'
    Run-Palette $command
    Find-Template '^open Canary' $pattern
    Press-Key 13
    $null = Wait-Until 'Enter applies the open tab layout' { !(Find-Element $editor) }
    Assert-LivePanes -Top 0.59 -Left 0.5
    $copied = Get-Split
    $nodes = $copied.layout
    $outer = $nodes[0]
    $inner = $nodes[$outer.first]
    $order = @($nodes[$inner.first].pane, $nodes[$inner.second].pane, $nodes[$outer.second].pane)
    if (!$copied.can_undo -or $copied.can_redo -or $copied.focused_pane -ne $right -or
        $outer.axis -cne 'rows' -or $outer.ratio -ne 0.59 -or $inner.axis -cne 'columns' -or
        $inner.ratio -ne 0.5 -or ($order -join ',') -ne "$ssh,$mid,$right") {
        throw 'Copying a live split changed divider proportions, pane order or focus'
    }
    if ((Shell-Identity $mid midOpen) -cne $firstPid -or (Shell-Identity $right rightOpen) -cne $secondPid -or
        (Shell-Identity $upper sourceAfter) -cne $sourcePid) {
        throw 'Copying an open layout restarted a shell'
    }
    Run-Palette 'Undo pane layout'
    Assert-LivePanes -Original
    $reverted = Get-Split
    if (!$reverted.can_redo -or ($reverted.layout | ConvertTo-Json -Compress) -cne $tree) {
        throw 'Copying an open layout took more than one undo step'
    }
    $after = Control @('get-tab-layout','--pane',"$source")
    if (($hidden | ConvertTo-Json -Depth 5 -Compress) -cne ($after | ConvertTo-Json -Depth 5 -Compress)) {
        throw 'Copy or undo changed the hidden source tab'
    }

    # The CLI checks both revisions even when copying the same tree again.
    Copy-Dividers $reverted $reverted $right 'different tabs'
    Assert-SameSplit $reverted 'Copying a layout from the same tab'
    $copy = Copy-Dividers $reverted $hidden $source
    Assert-LivePanes -Top 0.59 -Left 0.5
    $applied = Get-Split
    if (!$copy.changed -or $copy.layout_revision -ne $applied.layout_revision -or
        $copy.layout_revision -eq $reverted.layout_revision -or !$applied.can_undo -or $applied.can_redo -or
        ($applied.layout | ConvertTo-Json -Compress) -cne ($copied.layout | ConvertTo-Json -Compress)) {
        throw 'CLI did not copy the same split as the picker'
    }
    Copy-Dividers $reverted $hidden $source 'revision'
    $again = Copy-Dividers $applied $hidden $upper
    if ($again.changed -or $again.layout_revision -ne $applied.layout_revision) { throw 'Copy was not idempotent' }
    Assert-SameSplit $applied 'Reapplying the same split'
    $null = Control @('undo-pane-layout','--pane',"$mid",'--layout-revision',"$($copy.layout_revision)")
    Assert-LivePanes -Original
    $reverted = Get-Split
    if (!$reverted.can_redo -or ($reverted.layout | ConvertTo-Json -Compress) -cne $tree) {
        throw 'Copying via CLI did not undo exactly once'
    }
    $after = Control @('get-tab-layout','--pane',"$source")
    if (($hidden | ConvertTo-Json -Depth 5 -Compress) -cne ($after | ConvertTo-Json -Depth 5 -Compress)) {
        throw 'CLI changed the hidden source tab'
    }

    # Invalidate the selected result while the picker owns keyboard focus.
    Run-Palette $command
    Find-Template '^open Canary' $pattern
    $null = Control @('close-pane','--pane',"$bottom")
    Wait-Template $pattern $false
    Press-Key 13
    Press-Key 27
    $null = Wait-Until 'Esc closes the stale picker' { !(Find-Element $editor) }
    Assert-SameSplit $reverted 'Enter on a stale open layout'
    Copy-Dividers $reverted $hidden $source 'source layout revision'
    $smaller = Control @('get-tab-layout','--pane',"$source")
    Copy-Dividers $reverted $smaller $source 'same number of panes'
    Assert-SameSplit $reverted 'Copying a stale or smaller source'
    if ((Shell-Identity $mid midCopy) -cne $firstPid -or (Shell-Identity $right rightCopy) -cne $secondPid -or
        (Shell-Identity $upper sourceCopy) -cne $sourcePid) { throw 'CLI replaced a shell' }
    Send-Bytes $ssh ([Environment]::NewLine + 'layout-undone')
    $null = Control @('wait-for-text','--pane',"$ssh",'--timeout','15','layout-undone')
    Wait-Focus $right
} catch {
    $observed = try { (Control @('list')).sessions | Select-Object id,active,visible,cols,rows,tab_id,connection_generation | ConvertTo-Json -Compress } catch {}
    throw "$_ at $($_.ScriptStackTrace). Pane grids: $observed"
} finally {
    Close-FixtureApp $app
}
