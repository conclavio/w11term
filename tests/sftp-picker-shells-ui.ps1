param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
$env:W11TERM_TEST_COPY_FILE = Join-Path $State 'copied-path.txt'
$project = "/Pilot's Work"
$menu = 'More folder actions'
function Click-Item([string]$Label) {
    Invoke-Button (Wait-Until "enabled $Label" {
        $item = Find-Element $Label $button -Visible
        if ($item -and $item.Current.IsEnabled) { $item }
    })
}
function Find-Project([switch]$Visited) {
    $action = if ($Visited) { 'Find visited SFTP folder' } else { 'Find SFTP bookmark' }
    $field = if ($Visited) { 'Search visited SFTP folders' } else { 'Search SFTP bookmarks' }
    Run-Palette ($action + [char]0x2026) -Enter
    $box = Wait-PickerEditor $field 'find the project'
    $box.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('^/ pltwrk')
    $caption = if ($Visited) { "$project    Bookmarked" } else { $project }
    $null = Wait-Until 'selected project' { Find-Element $caption $button -Visible }
}
function Confirm-Root {
    $null = Wait-Until 'root folder listing' { Find-Element "Pilot's Work/" $button -Visible }
}
$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh','--cols','128','--rows','32') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $pane = (Sessions | Where-Object label -eq 'palette-ssh').id
    Wait-Text $pane 'ready'
    $source = Sessions | Where-Object id -eq $pane
    Run-Palette 'SFTP files'
    Click-Item "Pilot's Work/"
    Click-Item 'Open folder'
    $null = Wait-Until 'project listing' { Find-Element 'listing.txt' $button }
    Invoke-SftpFolderAction ('Bookmarks' + [char]0x2026)
    Click-Item 'Bookmark this folder'
    $null = Wait-Until 'saved bookmark' { Find-Element "Open bookmark $project" $button }
    Click-Item 'Back to files'
    Click-Item 'Back'
    Confirm-Root

    foreach ($layout in 'right split','lower split','new shell tab') {
        $tab = $layout -eq 'new shell tab'
        if ($tab) {
            Run-Palette 'SFTP files'
            $null = Wait-Until 'closed drawer' { !(Find-Element $menu $button) }
        }
        Find-Project -Visited:($layout -eq 'right split')
        Click-Item "Open folder in $layout"
        $child = Wait-Until "new shell in $layout" {
            $all = @(Sessions)
            $a = $all | Where-Object id -eq $pane
            $b = $all | Where-Object id -ne $pane
            if ($all.Count -ne 2 -or !$b.active -or !$b.visible -or !$a -or
                $a.connection_generation -ne $source.connection_generation) { return }
            if ($tab) {
                if (!$a.visible -and $a.tab_id -ne $b.tab_id) { $b }
            } elseif ($a.visible -and $a.tab_id -eq $b.tab_id) {
                if ($layout -eq 'right split' -and [Math]::Abs($a.rows - $b.rows) -le 1 -and $a.cols -lt $source.cols) { $b }
                if ($layout -eq 'lower split' -and $a.rows -lt $source.rows) { $b }
            }
        }
        Wait-Text $child.id 'workspace-command-started'
        $null = Control @('close-pane','--pane',"$($child.id)")
        Wait-Focus $pane
        if ($tab) {
            if (Find-Element $menu $button) { throw 'The picker opened the drawer' }
        } else { Confirm-Root }
    }

    # Simulate removing the bookmark in another window while the result is selected.
    $original = [IO.File]::ReadAllText($profiles)
    $catalog = $original | ConvertFrom-Json
    $catalog.profiles.'palette-ssh'.PSObject.Properties.Remove('sftp_bookmarks')
    [IO.File]::WriteAllText($env:W11TERM_TEST_COPY_FILE, 'untouched')
    foreach ($action in 'Copy selected remote path','Open folder in new shell tab') {
        [IO.File]::WriteAllText($profiles, $original)
        Find-Project
        [IO.File]::WriteAllText($profiles, ($catalog | ConvertTo-Json -Depth 16))
        Click-Item $action
        $null = Wait-Until 'reject a removed bookmark' { Find-Element 'This path is no longer in the list. Reopen the search.' }
        Press-Key 27
        $null = Wait-Until 'bookmark search closed' { !(Find-Element 'Search SFTP bookmarks') }
        Wait-Focus $pane
    }
    if ((Read-ClipboardFixture) -cne 'untouched') { throw 'Copied a removed bookmark' }
    if (@(Sessions).Count -ne 1) { throw 'Unexpected shell for stale bookmark' }
} finally {
    Close-FixtureApp $app
}
