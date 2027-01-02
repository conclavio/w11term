[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'support/native-ui.ps1')
$env:W11TERM_DATA_DIR = Join-Path $State 'data'
$env:W11TERM_SETTINGS_PATH = Join-Path $State 'appearance.json'
[IO.File]::WriteAllText($env:W11TERM_SETTINGS_PATH, '{"shortcuts":{"command_palette":"F7","rotate_split":"F8","split_auto":"F13","zoom_pane":"F6","focus_mode":"F14"}}')
$profiles = Join-Path $State 'profiles.json'
$recipes = Join-Path $env:W11TERM_DATA_DIR 'workspaces.json'
$rotate = 'Rotate split    F8'
$button = [System.Windows.Automation.ControlType]::Button

function Three-Panes {
    $sessions = @((Control @('list')).sessions)
    if ($sessions.Count -ne 3 -or @($sessions.tab_id | Select-Object -Unique).Count -ne 1) { return }
    $panes = @{}
    foreach ($s in $sessions) {
        if (!$s.visible -or $s.connection_generation -lt 1) { return }
        $panes[$s.label] = $s
    }
    if ($panes['palette-ssh'].active -and $panes['Inner PowerShell'] -and $panes['Outer PowerShell']) { $panes }
}
function Same-Grid($A, $B) { $A.rows -eq $B.rows -and $A.cols -eq $B.cols }
function Wait-Geometry([bool]$Rotated) {
    $null = Wait-Until "stable nested grid, rotated=$Rotated" {
        $now = Three-Panes
        if (!$now) { return }
        foreach ($name in $baseline.Keys) {
            $old = $baseline[$name]
            $p = $now[$name]
            if ($old.id -ne $p.id -or $old.connection_generation -ne $p.connection_generation -or
                $old.window_id -ne $p.window_id -or $old.tab_id -ne $p.tab_id) { return }
        }
        $a = $now['palette-ssh']
        $b = $now['Inner PowerShell']
        $outer = $now['Outer PowerShell']
        if (!(Same-Grid $outer $baseline['Outer PowerShell'])) { return }
        if (!$Rotated) { return (Same-Grid $a $baseline['palette-ssh']) -and (Same-Grid $b $baseline['Inner PowerShell']) }
        # Only the right-hand branch changes from stacked rows into columns.
        # The SSH child is the smaller, first side of the asymmetric divider.
        $fraction = $a.cols / ($a.cols + $b.cols)
        $a.rows -eq $outer.rows -and $b.rows -eq $outer.rows -and
            $a.cols -lt $b.cols -and [Math]::Abs($fraction - 0.3125) -lt 0.07
    }
}
function Stamp([int]$Pane, [string]$Marker, [switch]$Init) {
    $cmd = if ($Init) { '$global:rotatePid=$PID; ' } else { '' }
    $cmd += "'" + $Marker + "=' + " + '$PID + "/" + $rotatePid' + [char]13
    $null = Control @('send-text','--pane',"$Pane",'--no-paste','--base64',[Convert]::ToBase64String([Text.Encoding]::UTF8.GetBytes($cmd)))
    $expression = "$Marker=(\d+)/(\d+)"
    $reply = Control @('wait-for-text','--pane',"$Pane",'--timeout','15','--regex',$expression)
    $m = [regex]::Match($reply.text, $expression)
    if (!$m.Success -or $m.Groups[1].Value -ne $m.Groups[2].Value) { throw "PowerShell session state changed in pane $Pane" }
    $m.Groups[1].Value
}
function Type-Ssh([string]$Marker) {
    Wait-Focus $ssh
    foreach ($c in $Marker.ToCharArray()) { Post-Key 0x102 ([uint32]$c) }
    $null = Control @('wait-for-text','--pane',"$ssh",'--timeout','15',$Marker)
}
function Test-AutomaticSplit {
    # The whole tab is wide, but either half has more room for rows than columns.
    $null = Control @('resize','--pane',"$solo",'--cols','96','--rows','22')
    $soloPid = Stamp $solo autoLeft -Init
    Run-Palette 'Split automatically    F13'
    $right = Wait-Until 'the palette splits the wide shell to the right and focuses its new pane' {
        $view = Control @('get-tab-layout','--pane',"$solo")
        $tree = $view.layout
        if ($view.selected -and !$view.zoomed -and $tree.Count -eq 3 -and $tree[0].axis -ceq 'columns' -and
            $tree[$tree[0].first].pane -eq $solo -and $tree[$tree[0].second].pane -eq $view.focused_pane) {
            $view.focused_pane
        }
    }
    Wait-Focus $right
    $null = Control @('wait-for-text','--pane',"$right",'--timeout','15','PS ')
    $rightPid = Stamp $right autoRight -Init

    Press-Key 0x75 # F6 zooms the new pane.
    $null = Wait-Until 'right shell fills the zoomed tab' {
        $p = (Control @('list')).sessions | Where-Object id -eq $right
        $p.active -and $p.cols -ge 90 -and (Control @('get-tab-layout','--pane',"$right")).zoomed
    }
    Press-Key 0x7c # F13 must not split the zoomed view.
    Press-Key 0x75
    $null = Wait-Until 'both halves restored with the right shell still focused' {
        $p = (Control @('list')).sessions | Where-Object id -eq $right
        $p.active -and $p.cols -ge 40 -and $p.cols -lt 50 -and $p.rows -ge 21
    }
    $view = Control @('get-tab-layout','--pane',"$right")
    if ($view.zoomed -or $view.layout.Count -ne 3) { throw 'F13 changed the layout while zoomed' }

    Press-Key 0x7c
    $lower = Wait-Until 'F13 splits only the narrow right leaf below and focuses its new shell' {
        $view = Control @('get-tab-layout','--pane',"$solo")
        $tree = $view.layout
        if (!$view.selected -or $view.zoomed -or $view.tab_id -ne $single.tab_id -or
            $view.window_id -ne $single.window_id -or $tree.Count -ne 5) { return }
        $branch = $tree[$tree[0].second]
        if ($tree[0].axis -ceq 'columns' -and $tree[$tree[0].first].pane -eq $solo -and
            $branch.axis -ceq 'rows' -and $tree[$branch.first].pane -eq $right -and
            $tree[$branch.second].pane -eq $view.focused_pane) { $view.focused_pane }
    }
    Wait-Focus $lower
    $null = Control @('wait-for-text','--pane',"$lower",'--timeout','15','PS ')
    if ($rightPid -eq $soloPid -or (Stamp $solo keptLeft) -ne $soloPid -or (Stamp $right keptRight) -ne $rightPid) {
        throw 'Automatic splitting replaced an existing PowerShell session'
    }
    Wait-Focus $lower
    $null = Control @('close-pane','--pane',"$lower")
    $null = Control @('close-pane','--pane',"$right")
    Wait-Focus $solo
}
function Expect-Disabled {
    $field = Open-Palette 'Rotate split'
    $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('Rotate split')
    $null = Wait-Until 'rotation disabled for this pane' {
        $entry = Find-Element $rotate $button
        $entry -and !$entry.Current.IsEnabled
    }
    Press-Key 27
    $null = Wait-Until 'palette dismissed' { !(Find-Element 'Search commands') }
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--workspace','original','--cols','154','--rows','38') -PassThru -WindowStyle Hidden -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $baseline = Wait-Until 'initial asymmetric layout' {
        $p = Three-Panes
        if ($p -and $p['palette-ssh'].cols -eq $p['Inner PowerShell'].cols -and
            $p['palette-ssh'].rows -lt $p['Inner PowerShell'].rows -and $p['Outer PowerShell'].rows -gt $p['Inner PowerShell'].rows) { $p }
    }
    $ssh = $baseline['palette-ssh'].id
    $inner = $baseline['Inner PowerShell'].id
    $outer = $baseline['Outer PowerShell'].id
    $null = Control @('wait-for-text','--pane',"$ssh",'--timeout','15','ready')
    foreach ($id in @($inner,$outer)) { $null = Control @('wait-for-text','--pane',"$id",'--timeout','15','PS ') }
    $innerPid = Stamp $inner initialInner -Init
    $outerPid = Stamp $outer initialOuter -Init
    if ($innerPid -eq $outerPid) { throw 'Expected two independent PowerShell processes' }

    Type-Ssh 'before/'
    Press-Key 0x75
    $null = Wait-Until 'only focused SSH visible when zoomed' { @((Control @('list')).sessions | Where-Object visible).Count -eq 1 }
    Expect-Disabled
    Press-Key 0x75
    Wait-Geometry $false
    Invoke-NativeMenuAction 'Pane layout' $rotate
    Wait-Geometry $true
    Type-Ssh 'rotated/'
    Run-Palette ('Workspaces' + [char]0x2026)
    $nameField = Wait-Until 'workspace name' { Find-Element 'Workspace name' ([System.Windows.Automation.ControlType]::Edit) }
    $nameField.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('rotated')
    Invoke-Button (Wait-Until 'Save workspace' {
        $save = Find-Element 'Save workspace' $button
        if ($save -and $save.Current.IsEnabled) { $save }
    })
    $null = Wait-Until 'saved rotated workspace' { Find-Element 'Saved rotated' }
    $tab = ([IO.File]::ReadAllText($recipes) | ConvertFrom-Json).workspaces.rotated.tabs[0]
    $root = $tab.layout
    $branch = $root.second
    if ($root.axis -cne 'columns' -or $root.ratio -ne 0.375 -or $branch.axis -cne 'columns' -or $branch.ratio -ne 0.3125 -or
        $root.first.source.value.name -cne 'Outer PowerShell' -or $branch.first.source.value -cne 'palette-ssh' -or
        $branch.second.source.value.name -cne 'Inner PowerShell' -or $tab.focused -ne $branch.first.slot) {
        throw "Unexpected persisted tree: $($tab | ConvertTo-Json -Depth 12 -Compress)"
    }
    Picker-Query 'palette-ssh'
    Press-Key 13
    Wait-Focus $ssh
    Press-Key 0x77
    Wait-Geometry $false
    Type-Ssh 'restored/'
    if ((Stamp $inner finalInner) -ne $innerPid -or (Stamp $outer finalOuter) -ne $outerPid) { throw 'Rotation restarted PowerShell' }
    $solo = (Control @('open','--profile','Palette PowerShell','--activate')).pane
    Wait-Focus $solo
    Expect-Disabled
    Press-Key 0x7d # F14, Focus mode
    $null = Wait-Until 'focus mode hides the tab menu while there is only one pane in this tab' {
        (Find-Element 'Exit focus mode' $button -Visible) -and !(Find-Element 'Tab menu' $button -Visible)
    }
    $single = Control @('get-tab-layout','--pane',"$solo")
    if (!$single.selected -or $single.focused_pane -ne $solo -or $single.layout.Count -ne 1) {
        throw 'Expected to enter focus mode on a single-pane tab'
    }
    $child = (Control @('split-pane','--pane',"$solo",'--profile','Palette PowerShell','--axis','columns','--activate')).pane
    Wait-Focus $child
    foreach ($id in @($solo,$child)) { $null = Control @('wait-for-text','--pane',"$id",'--timeout','15','PS ') }
    $split = Control @('get-tab-layout','--pane',"$child")
    if ($split.layout[0].axis -cne 'columns') { throw 'Expected a side-by-side split in focus mode' }
    Press-Key 0x77 # F8, Rotate split
    $null = Wait-Until 'F8 rotates the newly created split and keeps its focused pane in focus mode' {
        $tabLayout = Control @('get-tab-layout','--pane',"$child")
        $rootNode = $tabLayout.layout[0]
        $tabLayout.selected -and $tabLayout.focused_pane -eq $child -and
            $tabLayout.tab_id -eq $single.tab_id -and $tabLayout.window_id -eq $single.window_id -and
            $tabLayout.layout.Count -eq 3 -and $rootNode.kind -ceq 'split' -and $rootNode.axis -ceq 'rows' -and
            $tabLayout.layout[$rootNode.first].pane -eq $solo -and $tabLayout.layout[$rootNode.second].pane -eq $child -and
            (Find-Element 'Exit focus mode' $button -Visible)
    }
    $null = Control @('close-pane','--pane',"$child")
    Wait-Focus $solo
    Press-Key 0x7d # F14, leave Focus mode
    Expect-Disabled
    Test-AutomaticSplit
    $null = Get-PaneLayoutAction 'Copy pane as image'
    if (Find-Element $rotate ([System.Windows.Automation.ControlType]::MenuItem)) {
        throw 'Solo Pane layout still offers rotation'
    }
} catch {
    throw "$_ at $($_.ScriptStackTrace)"
} finally {
    Close-FixtureApp $app
}
