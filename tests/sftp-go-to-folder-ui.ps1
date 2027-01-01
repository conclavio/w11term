param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'support/native-ui.ps1')
$env:W11TERM_DATA_DIR = Join-Path $State 'data'
$env:W11TERM_SETTINGS_PATH = Join-Path $State 'appearance.json'
$env:W11TERM_TEST_COPY_FILE = Join-Path $State 'copied-path.txt'
$profiles = Join-Path $State 'profiles.json'
$button = [System.Windows.Automation.ControlType]::Button
$edit = [System.Windows.Automation.ControlType]::Edit
$folderAction = 'Go to folder' + [char]0x2026
$parent = '/Pilot''s $Logs [2026]'
$child = 'year 1 ' + [char]0x96ea

function Click([string]$Name) {
    Invoke-Button (Wait-Until "enabled '$Name' button" {
        $b = Find-Element $Name $button
        if ($b -and $b.Current.IsEnabled) { $b }
    })
}
function Enter-Path([string]$Path, [string]$Action = 'Open') {
    Click $folderAction
    $field = Wait-Until 'remote folder editor' { Find-Element 'Remote folder path' $edit }
    $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue($Path)
    Click $Action
    $null = Wait-Until 'folder editor closed' { !(Find-Element 'Remote folder path' $edit) }
}
function Listing([string]$Directory, [string]$Entry) {
    $null = Wait-Until "listing for $Directory" { (Find-Element $Directory) -and (Find-Element $Entry $button) }
}
function History-Buttons([bool]$CanGoBack, [bool]$CanGoForward) {
    $null = Wait-Until "history controls Back=$CanGoBack, Forward=$CanGoForward" {
        $back = Find-Element 'Back' $button
        $forward = Find-Element 'Forward' $button
        $back -and $forward -and ($back.Current.IsEnabled -eq $CanGoBack) -and ($forward.Current.IsEnabled -eq $CanGoForward)
    }
}
function Folder-Filter([string]$Expected, [string]$NewValue = '') {
    Click ('Filter filenames' + [char]0x2026)
    $field = Wait-Until 'filename filter editor' { Find-Element 'Filter filenames' $edit }
    $value = $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern)
    if ($value.Current.Value -cne $Expected) { throw "Expected folder filter '$Expected', saw '$($value.Current.Value)'" }
    if ($NewValue) {
        $value.SetValue($NewValue)
        $null = Wait-Until 'one filtered entry' { Find-Element '1 match' }
    }
    Click 'Done'
}
function Wait-FolderError([string]$Path) {
    $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
    $text = [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::ControlTypeProperty,
        [System.Windows.Automation.ControlType]::Text)
    $null = Wait-Until "remote error for folder $Path" {
        foreach ($element in $root.FindAll([System.Windows.Automation.TreeScope]::Descendants,$text)) {
            if ($element.Current.Name.StartsWith("Could not open folder ${Path}:")) { return $true }
        }
    }
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'fixture control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $pane = ((Control @('list')).sessions | Where-Object label -eq 'palette-ssh').id
    $null = Control @('wait-for-text','--pane',"$pane",'--timeout','15','src/trace.rs')
    # The shell has reported its cwd. Another actor moves it before the drawer opens.
    $null = Control @('sftp','--pane',"$pane",'rename','/shell directory','/moved')
    Run-Palette 'Open files here'
    Enter-Path $parent
    Listing $parent "$child/"
    History-Buttons $false $false
    Folder-Filter '' 'year'
    Click "$child/"
    Enter-Path $child
    Listing "$parent/$child" 'witness.txt'
    History-Buttons $true $false
    Folder-Filter '' 'witness'
    Click 'witness.txt'
    $quoted = "'/Pilot'\''s " + '$Logs [2026]/' + $child
    Invoke-NativeMenuAction 'Folder navigation' 'Current folder' -Submenu 'Copy for shell'
    $null = Wait-Until 'quoted folder is one argument' { (Read-ClipboardFixture) -ceq ($quoted + "'") }
    Invoke-NativeMenuAction 'Folder navigation' 'Selected entry' -Submenu 'Copy for shell'
    $null = Wait-Until 'quoted file is one argument' { (Read-ClipboardFixture) -ceq ($quoted + "/witness.txt'") }
    Invoke-SftpEntryAction 'Copy selected path'
    $null = Wait-Until 'plain copy still preserves the literal file path' {
        (Read-ClipboardFixture) -ceq "$parent/$child/witness.txt"
    }

    # Keep an edited command across Esc. Neither path should reach the SSH
    # keyboard trace or replace the plain clipboard value from the last copy.
    $fileArg = $quoted + "/witness.txt'"
    $value = [System.Windows.Automation.ValuePattern]::Pattern
    Invoke-NativeMenuAction 'Folder navigation' 'Append selected entry' -Submenu 'Command draft'
    $editor = Wait-PickerEditor 'Command draft' 'draft the selected remote file'
    $line = $editor.GetCurrentPattern($value)
    if ($line.Current.Value -cne "ls -ld -- $fileArg") { throw 'The selected file was not one literal argument' }
    $line.SetValue("stat -- $fileArg")
    $null = Press-FocusedKey 27
    $null = Wait-Until 'Esc keeps the edited file draft' { !(Find-Element 'Command draft' $edit) }

    Invoke-NativeMenuAction 'Folder navigation' 'Append current folder' -Submenu 'Command draft'
    $editor = Wait-PickerEditor 'Command draft' 'append the folder to the edited file draft'
    if ($editor.GetCurrentPattern($value).Current.Value -cne "stat -- $fileArg $quoted'") {
        throw 'Appending the folder replaced the edited draft or changed the quoted paths'
    }
    $editor.GetCurrentPattern($value).SetValue('')
    $null = Press-FocusedKey 27
    $null = Wait-Until 'Esc returns to the listing' { !(Find-Element 'Command draft' $edit) }
    if ((Read-ClipboardFixture) -cne "$parent/$child/witness.txt") { throw 'Composing remote paths changed the clipboard' }

    Enter-Path 'never-requested' 'Cancel'
    Enter-Path 'missing'
    Wait-FolderError 'missing'
    Listing "$parent/$child" 'witness.txt'
    if (!(Find-Element 'Selected entry actions' $button).Current.IsEnabled) { throw 'Failed navigation cleared the selection' }
    Click 'Back'
    Listing $parent "$child/"
    History-Buttons $false $true
    Folder-Filter 'year'
    if (!(Find-Element 'Open folder' $button).Current.IsEnabled) { throw 'Back lost the selected child' }

    # A previously visited destination can disappear. Restore it and retry the same history entry.
    $null = Control @('sftp','--pane',"$pane",'rename',"$parent/$child",'/held-child')
    Click 'Forward'
    Wait-FolderError "$parent/$child"
    Listing $parent "$child/"
    History-Buttons $false $true
    $null = Control @('sftp','--pane',"$pane",'rename','/held-child',"$parent/$child")
    Send-NavigationButton Forward
    Listing "$parent/$child" 'witness.txt'
    History-Buttons $true $false
    Folder-Filter 'witness'
    if (!(Find-Element 'Selected entry actions' $button).Current.IsEnabled) { throw 'Forward lost the selected file' }

    # Observe a new server row so this cannot pass by reading the old listing.
    $null = Control @('sftp','--pane',"$pane",'mkdir',"$parent/$child/witness-new")
    Click 'Refresh'
    Listing "$parent/$child" 'witness-new/'
    History-Buttons $true $false
    Folder-Filter 'witness'
    if (!(Find-Element 'Selected entry actions' $button).Current.IsEnabled) { throw 'Refresh dropped the selected file' }
    if ((Find-Element 'Open folder' $button).Current.IsEnabled) { throw 'Refresh selected the new directory' }

    $dot = ' ' + [char]0xb7 + ' '
    Invoke-NativeMenuAction 'Folder navigation' ("Up 2" + $dot + '/')
    Listing '/' 'moved/'
    $null = Wait-Until 'jump to root selects the ancestor on the path to the old folder' {
        (Find-Element 'Open folder' $button).Current.IsEnabled -and (Find-Element 'Folder navigation' $button)
    }
    Invoke-NativeMenuAction 'Folder navigation' ("Back 2" + $dot + $parent + $dot + 'Filter year') -Submenu 'Back history'
    Listing $parent "$child/"
    History-Buttons $false $true
    Folder-Filter 'year'
    if (!(Find-Element 'Open folder' $button).Current.IsEnabled) { throw 'History jump lost the selected folder' }
    Invoke-NativeMenuAction 'Folder navigation' ('Forward 2' + $dot + '/') -Submenu 'Forward history'
    Listing '/' 'moved/'
    History-Buttons $true $false
    Send-NavigationButton Back
    Listing "$parent/$child" 'witness.txt'
    History-Buttons $true $true
    Folder-Filter 'witness'
    if (!(Find-Element 'Selected entry actions' $button).Current.IsEnabled) { throw 'Back from the ancestor lost the selection' }

    Send-NavigationButton Back
    Listing $parent "$child/"
    Enter-Path '/'
    Listing '/' 'moved/'
    History-Buttons $true $false
    Click 'Back'
    Listing $parent "$child/"
    History-Buttons $false $true
    Click 'Forward'
    Listing '/' 'moved/'
    Run-Palette 'SFTP files'
    $null = Wait-Until 'drawer closed' { !(Find-Element $folderAction $button) }
    Run-Palette ('Find visited SFTP folder' + [char]0x2026) -Enter
    $visited = Wait-PickerEditor 'Search visited SFTP folders' 'opening the visited folder picker'
    $value = [System.Windows.Automation.ValuePattern]::Pattern
    $visited.GetCurrentPattern($value).SetValue('missing')
    $null = Wait-Until 'the failed path is missing from visited folders' {
        Find-Element 'No matching visited folders'
    }
    $visited.GetCurrentPattern($value).SetValue('^/ yr1 !missing')
    $null = Wait-Until 'the child from the abandoned branch matches its abbreviation' {
        Find-Element "$parent/$child" $button
    }
    Press-Key 13
    Listing "$parent/$child" 'witness.txt'
    History-Buttons $true $false
    Folder-Filter ''
    if ((Find-Element 'Selected entry actions' $button).Current.IsEnabled) { throw 'A fresh visit reused state from the old branch' }
    Click 'Up'
    Listing $parent "$child/"
    $null = Wait-Until 'Up selects the directory just exited' { (Find-Element 'Open folder' $button).Current.IsEnabled }
    Click 'Back'
    Listing "$parent/$child" 'witness.txt'
    Click 'Back'
    Listing '/' 'moved/'
    Run-Palette 'SFTP files'
    $null = Wait-Until 'drawer closes after revisiting a folder' { !(Find-Element $folderAction $button) }
    foreach ($c in 'after-navigation'.ToCharArray()) { Post-Key 0x102 ([uint32]$c) }
    $null = Control @('wait-for-text','--pane',"$pane",'--timeout','10','after-navigation')
} finally {
    Close-FixtureApp $app
}
