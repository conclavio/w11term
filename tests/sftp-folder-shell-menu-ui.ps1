param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
Add-Type -Path (Join-Path $PSScriptRoot 'support/save-dialog.cs')
$target = "/Pilot's Work"
$link = Join-Path $State 'Project.lnk'
function Click-Entry([string]$Label) {
    Invoke-Button (Wait-Until $Label {
        $item = Find-Element $Label $button
        if ($item -and $item.Current.IsEnabled) { $item }
    })
}
function Wait-Listing {
    $null = Wait-Until 'project folder in the original SFTP drawer' {
        (Find-Element $target ([System.Windows.Automation.ControlType]::Text)) -and
            (Find-Element 'listing.txt' $button)
    }
}
function Invoke-FolderShell([string]$Label) {
    Invoke-Button (Get-NativeMenuAction 'More folder actions' $Label -Submenu 'Shell in this folder' -VisibleItem)
    $null = Wait-Until "closed folder menu after $Label" {
        !(Find-Element 'Shell in this folder' ([System.Windows.Automation.ControlType]::MenuItem) -Visible)
    }
}
$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh','--cols','128','--rows','32') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $source = Sessions | Where-Object label -eq 'palette-ssh'
    Wait-Text $source.id 'ready'
    Run-Palette 'SFTP files'
    Click-Entry "Pilot's Work/"
    Click-Entry 'Open folder'
    Wait-Listing
    $before = [IO.File]::ReadAllText($profiles)
    Invoke-FolderShell ('Duplicate profile' + [char]0x2026)
    $null = Wait-Until 'review the listed folder without a shell directory report' {
        $field = Find-Element 'Remote starting directory' ([System.Windows.Automation.ControlType]::Edit)
        $field -and $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value -ceq $target
    }
    Click-Entry 'Cancel'
    Wait-Focus $source.id
    Wait-Listing
    if ([IO.File]::ReadAllText($profiles) -cne $before) { throw 'Cancelling wrote a profile' }
    foreach ($action in 'New tab','Split right','Split below') {
        Wait-Listing
        Invoke-FolderShell $action
        $child = Wait-Until "layout after $action" {
            $all = @(Sessions)
            $a = $all | Where-Object id -eq $source.id
            $b = $all | Where-Object id -ne $source.id
            if ($all.Count -ne 2 -or !$a -or !$b.active -or !$b.visible -or
                $a.connection_generation -ne $source.connection_generation) { return }
            if ($action -eq 'New tab') {
                if (!$a.visible -and $a.tab_id -ne $b.tab_id) { $b }
            } elseif ($a.visible -and $a.tab_id -eq $b.tab_id) {
                if ($action -eq 'Split right' -and $a.cols -lt $source.cols -and
                    [Math]::Abs($a.rows - $b.rows) -le 1) { $b }
                if ($action -eq 'Split below' -and $a.rows -lt $source.rows -and
                    [Math]::Abs($a.cols - $b.cols) -le 1) { $b }
            }
        }
        Wait-Text $child.id 'workspace-command-started'
        $closed = Control @('close-pane','--pane',"$($child.id)")
        if ($closed.tab_closed -ne ($action -eq 'New tab')) { throw "Unexpected close after $action" }
        Wait-Focus $source.id
    }
    Wait-Listing
    Invoke-FolderShell ('Save Windows shortcut' + [char]0x2026)
    Save-ComparisonDialog 'Save Windows shortcut' $link
    $null = Wait-Until 'SFTP project shortcut' { [IO.File]::Exists($link) }
    Wait-Listing
    if (@(Sessions).Count -ne 1 -or (Control @('get-text','--pane',"$($source.id)")).text.Contains('workspace-command-started')) {
        throw 'Opening project shells affected the original session'
    }
} finally {
    Close-FixtureApp $app
}
$shortcut = (New-Object -ComObject WScript.Shell).CreateShortcut($link)
if (![FixtureDialog]::SameFile($shortcut.TargetPath, $Gui)) { throw 'Unexpected shortcut target' }
$app = Start-Process -FilePath $link -WindowStyle Hidden -PassThru
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'shortcut control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $fresh = Wait-Until 'fresh profile pane' { Sessions | Where-Object label -eq 'palette-ssh' }
    Wait-Text $fresh.id 'workspace-command-started'
} finally {
    Close-FixtureApp $app
}
