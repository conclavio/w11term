param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
$env:W11TERM_TEST_COPY_FILE = Join-Path $State 'copied-path.txt'
$project = "/Pilot's Work"
$visited = 'Search visited SFTP folders'
$bookmarks = 'Search SFTP bookmarks'
function Click-Item([string]$Label) {
    Invoke-Button (Wait-Until "enabled $Label" {
        $item = Find-Element $Label $button -Visible
        if ($item -and $item.Current.IsEnabled) { $item }
    })
}
function Close-Search([string]$Name) {
    Press-Key 27
    $null = Wait-Until "closed $Name" { !(Find-Element $Name) }
}
function Check-Bookmark([bool]$Saved) {
    $peer = ([IO.File]::ReadAllText($profiles) | ConvertFrom-Json).profiles.'palette-ssh'
    if ($Saved) {
        if (@($peer.sftp_bookmarks).Count -ne 1 -or
            ($peer.sftp_bookmarks[0].directories -join '|') -cne $project) { throw 'Wrong folder or peer count' }
    } elseif ($peer.PSObject.Properties['sftp_bookmarks']) { throw 'Expected no saved bookmarks' }
}
$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh','--cols','128','--rows','32') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $pane = (Sessions | Where-Object label -eq 'palette-ssh').id
    Wait-Text $pane 'ready'
    Run-Palette 'SFTP files'
    Click-Item "Pilot's Work/"
    Click-Item 'Open folder'
    $null = Wait-Until 'project listing' { Find-Element 'listing.txt' $button }
    Click-Item 'Back'
    $null = Wait-Until 'root listing' { Find-Element "Pilot's Work/" $button }
    Invoke-SftpFolderAction ('Bookmarks' + [char]0x2026)
    $null = Wait-Until 'empty bookmark panel' { Find-Element 'No bookmarked folders' }

    Run-Palette ('Find visited SFTP folder' + [char]0x2026) -Enter
    $box = Wait-PickerEditor $visited 'find a previously visited project'
    $value = $box.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern)
    $value.SetValue('pltwrk')
    $null = Wait-Until 'selected project' { Find-Element $project $button -Visible }
    Assert-SftpPickerCopy $box $project
    foreach ($save in $true,$false,$true) {
        $action = if ($save) { 'Bookmark folder' } else { 'Remove folder bookmark' }
        $after = if ($save) { 'Remove folder bookmark' } else { 'Bookmark folder' }
        $row = if ($save) { "$project    Bookmarked" } else { $project }
        Click-Item $action
        $null = Wait-Until "same filter and changed bookmark $save" {
            (Find-Element $after $button -Visible) -and (Find-Element $row $button -Visible) -and
                $value.Current.Value -ceq 'pltwrk'
        }
        Check-Bookmark $save
    }
    Close-Search $visited
    $null = Wait-Until 'new bookmark in the open drawer' { Find-Element "Open bookmark $project" $button }
    Run-Palette ('Find SFTP bookmark' + [char]0x2026) -Enter
    $saved = Wait-PickerEditor $bookmarks 'find the saved project'
    Assert-SftpPickerCopy $saved $project
    Click-Item 'Remove folder bookmark'
    $null = Wait-Until 'empty bookmark picker' { Find-Element 'No bookmarked folders for this SSH connection' }
    if ((Find-Element 'Copy selected remote path' $button).Current.IsEnabled) {
        throw 'Copy remained available with no bookmark selected'
    }
    Check-Bookmark $false
    Close-Search $bookmarks
    $null = Wait-Until 'drawer reflects removal' { Find-Element 'No bookmarked folders' }
    Click-Item 'Back to files'
    $null = Wait-Until 'still browsing the root' { Find-Element "Pilot's Work/" $button }
    Wait-Focus $pane
} finally {
    Close-FixtureApp $app
}
