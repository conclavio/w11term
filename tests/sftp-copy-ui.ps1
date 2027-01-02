[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'support/native-ui.ps1')
$env:W11TERM_DATA_DIR = Join-Path $State 'data'
$env:W11TERM_SETTINGS_PATH = Join-Path $State 'appearance.json'
$env:W11TERM_TEST_COPY_FILE = Join-Path $State 'copied-arguments.txt'
$profiles = Join-Path $State 'profiles.json'
$button = [System.Windows.Automation.ControlType]::Button
$edit = [System.Windows.Automation.ControlType]::Edit
$value = [System.Windows.Automation.ValuePattern]::Pattern
$parent = '/shell directory'
$copy = 'Copy to folder' + [char]0x2026
$duplicate = 'Duplicate as' + [char]0x2026
$batchCopy = 'Copy marked files' + [char]0x2026
$on = [System.Windows.Automation.ToggleState]::On
$off = [System.Windows.Automation.ToggleState]::Off
$peerRoot = [IO.File]::ReadAllText((Join-Path $State 'fixture-root'))
$renameGate = Join-Path $peerRoot 'hold-rename-reply'
$searchDestination = Join-Path $peerRoot 'shell directory/scan-copy-01.bin'
$queuedDestination = Join-Path $peerRoot 'shell directory/scan-copy-02.bin'

function Click([string]$Name) {
    Invoke-Button (Wait-Until "enabled '$Name'" {
        $item = Find-Element $Name $button
        if ($item -and $item.Current.IsEnabled) { $item }
    })
}

function Test-SearchDraft([string]$Name, [string]$Expected, [string]$Keep = '') {
    $clipboard = Read-ClipboardFixture
    Click $Name
    $field = Wait-PickerEditor 'Command draft' $Name
    $draft = $field.GetCurrentPattern($value)
    if ($draft.Current.Value -cne $Expected) { throw "Unexpected command line from '$Name'" }
    $draft.SetValue($Keep)
    $null = Press-FocusedKey 27
    $null = Wait-Until "Esc returns to the search after '$Name'" {
        !(Find-Element 'Command draft' $edit) -and (Find-Element 'Filter search results' $edit)
    }
    if ((Read-ClipboardFixture) -cne $clipboard) { throw "'$Name' changed the clipboard" }
}

function Drawer-Status([string]$Id) {
    $condition = [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::AutomationIdProperty, $Id)
    $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
    $status = $root.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $condition)
    if ($status) { $status.Current.Name -replace '\s+', ' ' }
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'fixture control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $pane = ((Control @('list')).sessions | Where-Object label -eq 'palette-ssh').id
    $null = Control @('wait-for-text','--pane',"$pane",'--timeout','15','src/trace.rs')
    Run-Palette 'Open files here'
    Click 'archive/'
    if ((Get-SftpEntryAction $copy -AllowDisabled).Current.IsEnabled) { throw 'A folder offered the regular-file copy action' }
    $menu = [System.Windows.Automation.ControlType]::MenuItem
    Invoke-Button (Wait-Until 'Properties for the selected archive folder' { Find-Element ('Properties' + [char]0x2026) $menu })
    Click 'Close properties'
    Click 'copy-first.bin'
    Invoke-SftpEntryAction $copy
    $null = Wait-Until 'the copy dialog shows the original file and destination editor' {
        (Find-Element 'Remote copy source') -and (Find-Element 'Destination folder' $edit)
    }
    Click ('Browse folders' + [char]0x2026)
    Click 'Browse folder archive'
    Click 'Use this folder'
    $null = Wait-Until 'the chosen folder is ready to review' {
        $destination = Find-Element 'Destination folder' $edit
        $destination -and $destination.GetCurrentPattern($value).Current.Value -ceq "$parent/archive"
    }
    Click 'Copy'
    $null = Wait-Until 'copy completes while keeping the original listed' {
        (Find-Element "Copied copy-first.bin to $parent/archive") -and (Find-Element 'copy-first.bin' $button)
    }

    Click ('Find files' + [char]0x2026)
    $query = Wait-SftpSearchFocus 'recursive filename query'
    $query.GetCurrentPattern($value).SetValue('copy-nested.bin')
    Click 'Search'
    $sourcePath = "$parent/sub/copy-nested.bin"
    $indicator = 'Pinned for copy ' + [char]0xb7 + " $sourcePath"
    $resultFilter = Wait-Until 'filter nested results' { Find-Element 'Filter search results' $edit }
    $resultFilter.GetCurrentPattern($value).SetValue('^sub/')
    $null = Wait-Until 'nested match remains in the filter' {
        (Find-Element 'Clear result filter' $button) -and (Find-Element "Reveal $sourcePath" $button)
    }
    Click "Pin file for copy $sourcePath"
    $null = Wait-Until 'pinning keeps the original search and its result' {
        (Find-Element $indicator) -and (Find-Element "Clear pinned file $sourcePath" $button) -and
            (Find-Element "Reveal $sourcePath" $button) -and
            (Find-Element 'Filter search results' $edit).GetCurrentPattern($value).Current.Value -ceq '^sub/' -and
            (Find-Element 'Filename contains' $edit).GetCurrentPattern($value).Current.Value -ceq 'copy-nested.bin'
    }
    Click "Clear pinned file $sourcePath"
    $null = Wait-Until 'clearing a search pin leaves its result available' {
        !(Find-Element $indicator) -and (Find-Element "Pin file for copy $sourcePath" $button) -and
            (Find-Element 'Filter search results' $edit).GetCurrentPattern($value).Current.Value -ceq '^sub/'
    }
    Click "Pin file for copy $sourcePath"
    $null = Wait-Until 'pinned again before copy' { Find-Element $indicator }
    Click 'Clear result filter'
    $null = Wait-Until 'the pin survives clearing the filter' {
        !(Find-Element 'Clear result filter' $button) -and (Find-Element "Clear pinned file $sourcePath" $button)
    }
    Click "Copy to folder $parent/sub/copy-nested.bin"
    $destination = Wait-Until 'copy from search shows the destination editor' {
        $field = Find-Element 'Destination folder' $edit
        if ($field -and (Find-Element 'Remote copy source')) { $field }
    }
    $destination.GetCurrentPattern($value).SetValue($parent)
    Click 'Copy'
    $null = Wait-Until 'the search refresh finds the original and its copy' {
        (Find-Element "Copied copy-nested.bin to $parent. 2 matches in 3 folders") -and
            (Find-Element "Clear pinned file $sourcePath" $button) -and
            (Find-Element "Pin file for copy $parent/copy-nested.bin" $button) -and
            (Find-Element "Reveal $parent/sub/copy-nested.bin" $button) -and
            (Find-Element "Reveal $parent/copy-nested.bin" $button)
    }
    Click 'Back to files'
    $null = Wait-Until 'the cached listing contains the copy' { Find-Element 'copy-nested.bin' $button }
    Invoke-SftpFolderAction ('Copy pinned file here' + [char]0x2026)
    $null = Wait-Until 'review identifies the nested source and the current folder' {
        $labels = Get-NativeTextLabels
        ($labels -like "From  * $sourcePath") -and ($labels -like "To  * $parent/copy-nested.bin")
    }
    Click 'Cancel'
    $null = Wait-Until 'cancel returns to the listing' { !(Find-Element 'Copy file' $button) -and (Find-Element $indicator) }
    Invoke-SftpFolderAction 'Clear pinned file'
    $null = Wait-Until 'clear the pin made in search' { Find-Element 'File pin cleared' }

    Click ('Select entries' + [char]0x2026)
    (Wait-CheckBox 'Mark archive/' $off).Toggle()
    $null = Wait-CheckBox 'Mark archive/' $on
    $null = Wait-Until 'a folder mark disables batch copy' {
        $item = Find-Element $batchCopy $button
        $item -and !$item.Current.IsEnabled
    }
    Click 'Clear marks'
    foreach ($name in 'batch-01.bin','batch-02.bin','batch-03.bin') {
        (Wait-CheckBox "Mark $name" $off).Toggle()
        $null = Wait-CheckBox "Mark $name" $on
    }
    $keyboard = Join-Path $peerRoot 'keyboard-input.bin'
    [IO.File]::WriteAllBytes($keyboard, [byte[]]@())
    [IO.File]::WriteAllText($env:W11TERM_TEST_COPY_FILE, 'before draft')
    Invoke-NativeMenuAction 'Folder navigation' 'Append marked entries (3)' -Submenu 'Command draft'
    $editor = Wait-PickerEditor 'Command draft' 'draft all three marked paths'
    $arguments = "'$parent/batch-01.bin' '$parent/batch-02.bin' '$parent/batch-03.bin'"
    if ($editor.GetCurrentPattern($value).Current.Value -cne "ls -ld -- $arguments") {
        throw 'The draft did not preserve all three marked paths as separate arguments in listing order'
    }
    $editor.GetCurrentPattern($value).SetValue('')
    $null = Press-FocusedKey 27
    $null = Wait-Until 'Esc returns to the marked listing' { !(Find-Element 'Command draft' $edit) }
    if ((Read-ClipboardFixture) -cne 'before draft') { throw 'Drafting marked paths changed the clipboard' }
    Invoke-NativeMenuAction 'Folder navigation' 'Marked entries (3)' -Submenu 'Copy for shell'
    $null = Wait-Until 'each marked entry is a separate shell argument' {
        (Read-ClipboardFixture) -ceq $arguments
    }
    Click $batchCopy
    $destination = Wait-Until 'the listing review contains all three file names' {
        $field = Find-Element 'Destination folder' $edit
        $names = @('batch-01.bin','batch-02.bin','batch-03.bin') -join [char]10
        if ($field -and (Find-Element $names)) { $field }
    }
    $destination.GetCurrentPattern($value).SetValue("$parent/archive")
    Click 'Copy'
    $null = Wait-Until 'a collision stops the listing batch after one confirmed copy' {
        $status = Drawer-Status 'sftp-listing-status'
        $status -and $status.StartsWith("Copied 1 of 3 marked files to $parent/archive. Stopped at $parent/batch-02.bin.") -and
            $status.Contains("An entry already exists at $parent/archive/batch-02.bin")
    }
    foreach ($name in 'batch-01.bin','batch-02.bin','batch-03.bin') {
        $null = Wait-CheckBox "Mark $name" $on
    }
    Click 'Exit selection'

    Click ('Find files' + [char]0x2026)
    $query = Wait-SftpSearchFocus 'batch filename query'
    $query.GetCurrentPattern($value).SetValue('scan-copy-')
    Click 'Search'
    $firstHit = "$parent/archive/scan-copy-01.bin"
    $secondHit = "$parent/sub/scan-copy-02.bin"
    $null = Wait-Until 'both search rows are ready' {
        (Find-Element "Reveal $firstHit" $button) -and (Find-Element "Reveal $secondHit" $button)
    }
    Click 'Copy all paths'
    $null = Wait-Until 'plain copy keeps both unquoted paths on separate lines' {
        (Read-ClipboardFixture) -ceq "$firstHit`r`n$secondHit"
    }
    Test-SearchDraft "Draft path $secondHit" "ls -ld -- '$secondHit'" 'stat --'
    Test-SearchDraft 'Draft all paths (2)' "stat -- '$firstHit' '$secondHit'"

    Click ('Select results' + [char]0x2026)
    Click 'Mark all results'
    $null = Wait-CheckBox "Mark $firstHit" $on
    $null = Wait-CheckBox "Mark $secondHit" $on
    $resultFilter = Find-Element 'Filter search results' $edit
    $resultFilter.GetCurrentPattern($value).SetValue('^sub/')
    $null = Wait-Until 'one of the two marked results is hidden by the filter' {
        (Find-Element '1 of 2 results shown') -and (Find-Element '1 mark outside the result filter') -and
            (Find-Element "Reveal $secondHit" $button)
    }
    Click 'Copy filtered paths'
    $null = Wait-Until 'plain filtered copy includes only the visible path' {
        (Read-ClipboardFixture) -ceq $secondHit
    }
    Test-SearchDraft 'Draft filtered paths (1)' "ls -ld -- '$secondHit'"
    Test-SearchDraft 'Draft marked paths (2)' "ls -ld -- '$firstHit' '$secondHit'"
    $null = Wait-Until 'drafting hidden marks keeps the original result filter' {
        $field = Find-Element 'Filter search results' $edit
        $field -and $field.GetCurrentPattern($value).Current.Value -ceq '^sub/' -and
            (Find-Element '1 mark outside the result filter') -and !(Find-Element "Reveal $firstHit" $button)
    }
    Click 'Clear result filter'
    $null = Wait-CheckBox "Mark $firstHit" $on
    $null = Wait-CheckBox "Mark $secondHit" $on
    Click $batchCopy
    $destination = Wait-Until 'the search batch offers the destination editor' {
        $field = Find-Element 'Destination folder' $edit
        if ($field -and (Find-Element "Copy marked files")) { $field }
    }
    $destination.GetCurrentPattern($value).SetValue($parent)
    [IO.File]::WriteAllBytes($renameGate, [byte[]]@())
    Click 'Copy'
    $null = Wait-Until 'the first copy is published and its acknowledgement is held' {
        [IO.File]::Exists($searchDestination)
    }
    Click 'Stop after current copy'
    $null = Wait-Until 'the copy batch is stopping' {
        $stopping = Find-Element ('Stopping after current copy' + [char]0x2026) $button
        $stopping -and !$stopping.Current.IsEnabled
    }
    [IO.File]::Delete($renameGate)
    $null = Wait-Until 'the stopped batch reports one completed copy and refreshes the search' {
        (Drawer-Status 'sftp-search-status') -ceq "Copied 1 of 2 marked files to $parent. Stopped after the current copy. 3 matches in 3 folders"
    }
    if ([IO.File]::Exists($queuedDestination)) { throw 'The queued copy ran after Stop' }
    $null = Wait-CheckBox "Mark $parent/archive/scan-copy-01.bin" $on
    $null = Wait-CheckBox "Mark $parent/sub/scan-copy-02.bin" $on
    $null = Wait-CheckBox "Mark $parent/scan-copy-01.bin" $off
    (Wait-CheckBox "Mark $parent/archive/scan-copy-01.bin" $on).Toggle()
    $null = Wait-CheckBox "Mark $parent/archive/scan-copy-01.bin" $off
    Click $batchCopy
    $destination = Wait-Until 'the remaining search file can be copied in a new batch' {
        Find-Element 'Destination folder' $edit
    }
    $destination.GetCurrentPattern($value).SetValue($parent)
    Click 'Copy'
    $null = Wait-Until 'the new search batch completes' {
        (Drawer-Status 'sftp-search-status') -ceq "Copied 1 of 1 marked file to $parent. 4 matches in 3 folders"
    }
    Click "Duplicate as $parent/sub/scan-copy-02.bin"
    $name = Wait-Until 'the duplicate dialog offers a suggested sibling name' {
        $field = Find-Element 'New name' $edit
        if ($field -and $field.GetCurrentPattern($value).Current.Value -ceq 'scan-copy-02 copy.bin') { $field }
    }
    $name.GetCurrentPattern($value).SetValue('scan-copy-search duplicate.bin')
    Click 'Duplicate'
    $null = Wait-Until 'the refreshed search shows the duplicate and its source' {
        (Drawer-Status 'sftp-search-status') -ceq "Copied scan-copy-search duplicate.bin to $parent/sub. 5 matches in 3 folders" -and
            (Find-Element "Reveal $parent/sub/scan-copy-search duplicate.bin" $button) -and
            (Find-Element "Reveal $parent/sub/scan-copy-02.bin" $button)
    }
    $null = Wait-CheckBox "Mark $parent/sub/scan-copy-02.bin" $on
    Click 'Back to files'
    $null = Wait-Until 'the cached listing includes both search copies' {
        (Find-Element 'scan-copy-01.bin' $button) -and (Find-Element 'scan-copy-02.bin' $button)
    }
    Click 'scan-copy-01.bin'
    Invoke-SftpEntryAction $duplicate
    $name = Wait-Until 'the listing duplicate dialog is open' { Find-Element 'New name' $edit }
    $name.GetCurrentPattern($value).SetValue('scan-copy-02.bin')
    Click 'Duplicate'
    $null = Wait-Until 'duplicate reports an occupied name in the same folder' {
        (Drawer-Status 'sftp-listing-status') -like "*An entry already exists at $parent/scan-copy-02.bin*"
    }
    Invoke-SftpEntryAction $duplicate
    $null = Wait-Until 'the listing offers the original default again' {
        $field = Find-Element 'New name' $edit
        $field -and $field.GetCurrentPattern($value).Current.Value -ceq 'scan-copy-01 copy.bin'
    }
    Click 'Duplicate'
    $null = Wait-Until 'the listing shows both files after duplication' {
        (Drawer-Status 'sftp-listing-status') -ceq "Copied scan-copy-01 copy.bin to $parent" -and
            (Find-Element 'scan-copy-01 copy.bin' $button) -and
            (Find-Element 'scan-copy-01.bin' $button)
    }
    if ((Get-Item -LiteralPath $keyboard).Length -ne 0) { throw 'Drafting marked paths sent input to the shell' }
} catch {
    $status = if ($window -and !$app.HasExited) {
        Drawer-Status 'sftp-listing-status'
        Drawer-Status 'sftp-search-status'
    }
    throw "$($_.Exception.Message)`nDrawer status: $status`n$($_.ScriptStackTrace)"
} finally {
    [IO.File]::Delete($renameGate)
    Close-FixtureApp $app
}
