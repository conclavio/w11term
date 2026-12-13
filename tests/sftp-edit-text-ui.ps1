[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'support/native-ui.ps1')
$env:W11TERM_DATA_DIR = Join-Path $State 'data'
$env:W11TERM_SETTINGS_PATH = Join-Path $State 'appearance.json'
$profiles = Join-Path $State 'profiles.json'
$folder = [IO.File]::ReadAllText((Join-Path $State 'fixture-folder'))
$snow = [char]0x96ea
$name = "pilot $snow.ini"
$copy = "draft $snow.ini"
$file = Join-Path $folder $name
$preview = 'Preview text' + [char]0x2026
$saveAs = 'Save as' + [char]0x2026
$newTextFile = 'New text file' + [char]0x2026
$button = [System.Windows.Automation.ControlType]::Button
$getValue = [System.Windows.Automation.ValuePattern]::Pattern

function Click([string]$Name) {
    Invoke-Button (Wait-Until "enabled '$Name'" {
        $item = Find-Element $Name $button
        if ($item -and $item.Current.IsEnabled) { $item }
    })
}
function By-Id([string]$Id) {
    $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
    $condition = [System.Windows.Automation.PropertyCondition]::new([System.Windows.Automation.AutomationElement]::AutomationIdProperty, $Id)
    $root.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $condition)
}
function Wait-Draft([string]$Expected, [string]$Step) {
    try {
        Wait-Until 'editable draft with the expected contents' {
            $field = Find-Element 'File text' ([System.Windows.Automation.ControlType]::Edit)
            if ($field -and $field.Current.IsEnabled -and $field.Current.AutomationId -eq 'sftp-editor-text') {
                $value = $field.GetCurrentPattern($getValue)
                if (!$value.Current.IsReadOnly -and
                    $value.Current.Value.Replace("`r`n", "`n").Replace("`r", "`n") -ceq $Expected) { $value }
            }
        }
    } catch {
        $field = Find-Element 'File text'
        $observed = if ($field) { $field.GetCurrentPattern($getValue).Current.Value } else { '<no File text control>' }
        $text = $null
        $range = if ($field -and $field.TryGetCurrentPattern([System.Windows.Automation.TextPattern]::Pattern, [ref]$text)) { $text.DocumentRange.GetText(-1) }
        $details = [pscustomobject]@{ Expected = $Expected; Actual = $observed; TextRange = $range; ControlType = $field.Current.ControlType.ProgrammaticName; Name = $field.Current.Name; Open = [bool](Find-Element 'Close editor' $button); Draft = [bool](Find-Element 'Resume draft' $button) }
        throw "Editor draft did not match during $Step. $($details | ConvertTo-Json -Compress)"
    }
}
function Open-Editor {
    Click $name
    Invoke-SftpEntryAction $preview
    Click 'Edit'
}
function Refresh-Editor {
    Invoke-Button (Wait-Until 'the refresh and merge action' {
        $action = Find-Element ('Refresh and merge' + [char]0x2026)
        if ($action -and $action.Current.IsEnabled) { $action }
    })
}
function Replace-Word([string]$Old, [string]$New) {
    $edit = Find-Element 'File text' ([System.Windows.Automation.ControlType]::Edit)
    $edit.SetFocus()
    $document = $edit.GetCurrentPattern([System.Windows.Automation.TextPattern]::Pattern).DocumentRange
    $word = $document.FindText($Old, $false, $false)
    if (!$word) { throw "Could not select '$Old' in the editable document" }
    $word.Select()
    $target = Wait-Until 'focused editor input HWND' {
        $hwnd = [FixtureMessages]::FocusedWindow($window, $app.Id)
        if ($hwnd -ne [IntPtr]::Zero) { $hwnd }
    }
    foreach ($ch in $New.ToCharArray()) {
        if (![FixtureMessages]::PostKey($target, 0x102, [uint32]$ch)) { throw 'Could not type into the editor' }
    }
}
function Check-File([string]$Path, [string]$Expected) {
    # Check bytes. ReadAllText consumes the BOM and cannot detect its removal.
    $actual = [Convert]::ToBase64String([IO.File]::ReadAllBytes($Path))
    $wanted = [Convert]::ToBase64String([Text.Encoding]::UTF8.GetBytes($Expected))
    if ($actual -cne $wanted) { throw "Unexpected bytes in $Path" }
}
function Type-Line([string]$Line) {
    foreach ($ch in $Line.ToCharArray()) { Post-Key 0x102 ([uint32]$ch) }
    Press-Key 13
}

$original = "pilot=one`nspeed=slow`nlabel=$snow"
$saved = $original.Replace('slow','fast')
$draft = $saved.Replace('one','two')
$external = $saved.Replace('fast','peer')
$merged = $external.Replace('peer','next').Replace('one','two')
$originalBytes = ([char]0xfeff).ToString() + "pilot=one`r`nspeed=slow`nlabel=$snow"
$savedBytes = $originalBytes.Replace('slow','fast')
$externalBytes = $savedBytes.Replace('fast','peer')
$overlapBytes = $externalBytes.Replace('one','peer').Replace("label=$snow", 'label=remote')
$conflictDraft = $draft.Replace("label=$snow", 'label=local')
$resolvedBytes = $overlapBytes.Replace('pilot=peer','pilot=two')
$resolved = $resolvedBytes.TrimStart([char]0xfeff).Replace("`r`n", "`n")
$latestBytes = $externalBytes.Replace('peer','next')
$mergedBytes = $latestBytes.Replace('one','two')

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh','--cols','160','--rows','40') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $remote = ((Control @('list')).sessions | Where-Object label -eq 'palette-ssh').id
    $null = Control @('wait-for-text','--pane',"$remote",'--timeout','15','src/trace.rs')
    $ssh = ((Control @('list')).sessions | Where-Object id -eq $remote)
    Run-Palette 'Split right with Palette PowerShell'
    $localPane = Wait-Until 'neighboring PowerShell' { ((Control @('list')).sessions | Where-Object label -eq 'Palette PowerShell').id }
    Wait-Focus $localPane
    $null = Control @('wait-for-text','--pane',"$localPane",'--timeout','15','PS ')
    Type-Line '$editorPid = $PID; "ps-edit-" + "ready"'
    $null = Control @('wait-for-text','--pane',"$localPane",'--timeout','15','ps-edit-ready')
    Picker-Query 'palette-ssh'
    Press-Key 13
    Wait-Focus $remote
    Run-Palette 'Open files here'

    Open-Editor
    $null = Wait-Draft $original 'initial load'
    Replace-Word 'slow' 'fast'
    $null = Wait-Draft $saved 'first edit'
    Click 'Close editor'
    $null = Wait-Until 'closed editor with a retained draft' { (Find-Element 'Resume draft' $button) -and !(By-Id 'sftp-editor-text') }
    Check-File $file $originalBytes

    # The focused pane in this tab is local. Its hidden SSH neighbor owns the draft.
    Run-PaletteAfterDialog 'SFTP files'
    $null = Wait-Until 'drawer closed with the pending file' { !(Find-Element 'Resume draft' $button) }
    $null = Control @('focus-pane','--pane',"$localPane")
    Wait-Focus $localPane
    $refused = & $Cli --pid $app.Id close-pane --pane "$remote" | ConvertFrom-Json
    if ($LASTEXITCODE -eq 0 -or $refused.ok -or $refused.error -notlike '*unsaved SFTP draft*') {
        throw 'Control close-pane did not protect the hidden draft'
    }
    Wait-Focus $localPane
    Click 'Close Tab'
    $null = Wait-Until 'tab close includes the hidden SSH draft' { Find-Element 'Discard and close' $button }
    Click 'Cancel'
    Wait-Focus $localPane
    Run-PaletteAfterDialog 'Close tab    Ctrl+Shift+W'
    Click 'Resume draft'
    Wait-Focus $remote
    $null = Wait-Draft $saved 'resuming the hidden SSH draft from tab close'
    Check-File $file $originalBytes
    Click 'Close editor'
    Run-PaletteAfterDialog 'SFTP files'
    $null = Wait-Until 'drawer closed after resuming' { !(Find-Element 'Resume draft' $button) }
    $null = Control @('focus-pane','--pane',"$localPane")
    Wait-Focus $localPane
    Run-Palette 'Settings'
    $tab = [System.Windows.Automation.ControlType]::TabItem
    $null = Wait-Until 'a second target with no draft' { Find-Element 'Settings' $tab }
    $anchor = (Control @('open','--profile','Palette PowerShell','--activate')).pane
    Wait-Focus $anchor
    Run-Palette 'Close other tabs'
    Click 'Keep editors'
    $null = Wait-Until 'only Settings closed' {
        !(Find-Element 'Settings' $tab) -and !(Find-Element 'Keep editors' $button)
    }
    Wait-Focus $anchor
    $null = Control @('focus-pane','--pane',"$remote")
    Wait-Focus $remote
    $null = Control @('close-pane','--pane',"$anchor")
    Check-File $file $originalBytes
    Run-Palette 'SFTP files'
    Click 'Resume draft'
    $null = Wait-Draft $saved 'resuming draft'
    Click 'Save'
    $null = Wait-Until 'successful save in the original folder' { (Find-Element "Saved $name") -and !(By-Id 'sftp-editor-text') }
    Check-File $file $savedBytes

    Open-Editor
    $null = Wait-Draft $saved 'opening saved file'
    Replace-Word 'one' 'two'
    $null = Wait-Draft $draft 'second edit'
    # A second writer changes the bytes without changing the size or timestamp.
    $mtime = [IO.File]::GetLastWriteTimeUtc($file)
    [IO.File]::WriteAllBytes($file, [Text.Encoding]::UTF8.GetBytes($externalBytes))
    [IO.File]::SetLastWriteTimeUtc($file, $mtime)
    Click 'Save'
    $null = Wait-Until 'conflict reported with the draft still open' {
        $status = By-Id 'sftp-editor-status'
        $status -and $status.Current.Name.Contains('remote file changed')
    }
    $null = Wait-Draft $draft 'save conflict'
    Check-File $file $externalBytes

    Replace-Word "$snow" 'local'
    $null = Wait-Draft $conflictDraft 'editing both conflicting lines'
    [IO.File]::WriteAllBytes($file, [Text.Encoding]::UTF8.GetBytes($overlapBytes))
    Refresh-Editor
    $null = Wait-Until 'the two conflicts require explicit choices' {
        $review = Find-Element 'Review resolved changes' $button
        (Find-Element "Conflict 1 of 2 $([char]0xb7) original line 1") -and
            (Find-Element 'Draft conflict text') -and (Find-Element 'Remote conflict text') -and
            $review -and !$review.Current.IsEnabled -and
            !(Find-Element 'Upload reviewed changes' $button)
    }
    Click 'Cancel merge'
    $null = Wait-Draft $conflictDraft 'cancelling a conflict keeps the original draft'
    Check-File $file $overlapBytes

    Refresh-Editor
    Click 'Use draft'
    $null = Wait-Until 'the first choice leaves the other conflict unresolved' {
        $review = Find-Element 'Review resolved changes' $button
        (Find-Element 'Draft selected') -and $review -and !$review.Current.IsEnabled
    }
    Click 'Close editor'
    Click 'Resume draft'
    $null = Wait-Until 'resuming keeps the selected conflict version' { Find-Element 'Draft selected' }
    Click 'Next conflict'
    Click 'Use remote'
    Click 'Review resolved changes'
    $null = Wait-Until 'both choices enter the standard review' { Find-Element 'Reviewed text differences' }
    Check-File $file $overlapBytes
    Click 'Use in editor'
    $null = Wait-Draft $resolved 'using the resolved review in the editor'
    Click $saveAs
    $field = Wait-Until 'new remote filename' { By-Id 'sftp-editor-filename' }
    $field.GetCurrentPattern($getValue).SetValue($copy)
    Click 'Create file'
    $null = Wait-Until 'new file in refreshed listing' { (Find-Element "Created $copy") -and (Find-Element $copy $button) }
    Check-File $file $overlapBytes
    Check-File (Join-Path $folder $copy) $resolvedBytes
    [IO.File]::WriteAllBytes($file, [Text.Encoding]::UTF8.GetBytes($externalBytes))

    Open-Editor
    $null = Wait-Draft $external 'opening the peer version'
    Replace-Word 'one' 'two'
    $null = Wait-Draft ($external.Replace('one','two')) 'editing the peer version'
    [IO.File]::WriteAllBytes($file, [Text.Encoding]::UTF8.GetBytes($latestBytes))
    Refresh-Editor
    $null = Wait-Until 'refresh shows a review for the merged draft' {
        $status = By-Id 'sftp-editor-status'
        $status -and $status.Current.Name.StartsWith('Refreshed the remote file') -and
            (Find-Element 'Reviewed text differences')
    }
    Check-File $file $latestBytes
    Click 'Use in editor'
    $null = Wait-Draft $merged 'editing the refreshed draft'
    Click 'Save'
    $null = Wait-Until 'saving the merged draft' { (Find-Element "Saved $name") -and !(By-Id 'sftp-editor-text') }
    Check-File $file $mergedBytes

    Click ('Find files' + [char]0x2026)
    $search = Wait-Until 'recursive search query' {
        Find-Element 'Filename contains' ([System.Windows.Automation.ControlType]::Edit)
    }
    $search.GetCurrentPattern($getValue).SetValue($name)
    Click 'Search'
    $remoteFile = "/shell directory/generated/$name"
    $searchPreview = "Preview text $remoteFile"
    $matched = Join-Path (Join-Path $folder 'generated') $name
    Click $searchPreview
    $readOnly = Wait-Until 'selectable search preview' { By-Id 'sftp-preview-text' }
    $contents = $readOnly.GetCurrentPattern([System.Windows.Automation.TextPattern]::Pattern).DocumentRange.GetText(-1)
    if (!$contents.Contains('speed=slow')) { throw 'The preview opened the same filename in the wrong folder' }
    Click 'Close preview'
    Click $searchPreview
    Click 'Edit'
    $null = Wait-Draft $original 'editable search result'
    Replace-Word 'slow' 'fast'
    $null = Wait-Draft $saved 'editing search result'
    Click 'Close editor'
    Check-File $matched $originalBytes
    Click 'Resume draft'
    $null = Wait-Draft $saved 'resuming draft from search'
    Click 'Save'
    $null = Wait-Until 'original search results after saving' {
        $query = Find-Element 'Filename contains' ([System.Windows.Automation.ControlType]::Edit)
        $query -and $query.GetCurrentPattern($getValue).Current.Value -ceq $name -and
            (Find-Element $searchPreview $button) -and (Find-Element "Saved $name") -and !(By-Id 'sftp-editor-text')
    }
    Check-File $matched $savedBytes
    Check-File $file $mergedBytes
    Click 'Back to files'

    Invoke-SftpFolderAction $newTextFile
    $newDraft = Wait-Draft '' 'blank new file'
    $field = Wait-Until 'new file name editor' { By-Id 'sftp-editor-filename' }
    $field.GetCurrentPattern($getValue).SetValue($name)
    $newText = "new=first`nlabel=$snow"
    $newDraft.SetValue($newText)
    $null = Wait-Draft $newText 'new multiline text'
    Click 'Create file'
    $null = Wait-Until 'an existing name keeps the new draft open' {
        $status = By-Id 'sftp-editor-status'
        $status -and $status.Current.Name.Contains('already exists')
    }
    Check-File $file $mergedBytes
    $null = Wait-Draft $newText 'new file collision'

    $newName = "new $snow.txt"
    $newPath = Join-Path $folder $newName
    $field = Wait-Until 'rename the new draft' { By-Id 'sftp-editor-filename' }
    $field.GetCurrentPattern($getValue).SetValue($newName)
    Click 'Close editor'
    $null = Wait-Until 'new file draft is stashed' {
        (Find-Element 'Resume draft' $button) -and !(By-Id 'sftp-editor-text')
    }
    if ([IO.File]::Exists($newPath)) { throw 'Closing the draft created the remote file' }
    Click 'Resume draft'
    $null = Wait-Draft $newText 'resumed new file draft'
    $null = Wait-Until 'the resumed draft keeps its filename' {
        $field = By-Id 'sftp-editor-filename'
        $field -and $field.GetCurrentPattern($getValue).Current.Value -ceq $newName
    }
    Click 'Create file'
    $null = Wait-Until 'new text file is visible in the drawer' {
        (Find-Element "Created $newName") -and (Find-Element $newName $button)
    }
    Check-File $newPath $newText

    Invoke-SftpFolderAction $newTextFile
    $null = Wait-Draft '' 'empty new file'
    $emptyName = 'empty.txt'
    $field = Wait-Until 'empty file name editor' { By-Id 'sftp-editor-filename' }
    $field.GetCurrentPattern($getValue).SetValue($emptyName)
    Click 'Create file'
    $null = Wait-Until 'the empty file appears in the refreshed drawer' {
        (Find-Element "Created $emptyName") -and (Find-Element $emptyName $button)
    }
    Check-File (Join-Path $folder $emptyName) ''

    Run-Palette 'SFTP files'
    $null = Wait-Until 'drawer closed' { !(Find-Element 'Selected entry actions' $button) }
    foreach ($ch in 'after-editor'.ToCharArray()) { Post-Key 0x102 ([uint32]$ch) }
    $null = Control @('wait-for-text','--pane',"$remote",'--timeout','15','after-editor')
    $session = (Control @('list')).sessions | Where-Object id -eq $remote
    if (!$session.active -or $session.connection_generation -ne $ssh.connection_generation -or $session.tab_id -ne $ssh.tab_id) {
        throw 'Editor changed the SSH pane or connection'
    }
    Picker-Query 'Palette PowerShell'
    Press-Key 13
    Wait-Focus $localPane
    Type-Line 'if ($editorPid -eq $PID) { "ps-edit-" + "still-alive" }'
    $null = Control @('wait-for-text','--pane',"$localPane",'--timeout','15','ps-edit-still-alive')

    # Closing the SSH split with explicit consent must leave PowerShell alive
    # and never create the unsaved remote file.
    $null = Control @('focus-pane','--pane',"$remote")
    Wait-Focus $remote
    Run-Palette 'Open files here'
    Invoke-SftpFolderAction $newTextFile
    $field = Wait-Until 'new draft to discard' { By-Id 'sftp-editor-filename' }
    $field.GetCurrentPattern($getValue).SetValue('discard-me.txt')
    Click 'Close editor'
    $null = Wait-Until 'pending named draft' { (Find-Element 'Resume draft' $button) -and !(By-Id 'sftp-editor-text') }
    Run-PaletteAfterDialog 'Close pane    Ctrl+Alt+Shift+W'
    Click 'Discard and close'
    Wait-Focus $localPane
    $remaining = @((Control @('list')).sessions)
    if ($remaining.Count -ne 1 -or $remaining[0].id -ne $localPane -or [IO.File]::Exists((Join-Path $folder 'discard-me.txt'))) {
        throw 'Discarding an SSH draft changed the wrong pane or wrote the file'
    }
} finally {
    Close-FixtureApp $app
}
