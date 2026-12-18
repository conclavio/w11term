[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
Add-Type -Path (Join-Path $PSScriptRoot 'support/save-dialog.cs')

$trace = Join-Path $State 'code-trace'
$env:W11TERM_TEST_CODE_TRACE = $trace
$remote = [IO.File]::ReadAllText((Join-Path $State 'remote-file'))
$original = [IO.File]::ReadAllBytes((Join-Path $State 'original-copy'))
$original64 = [Convert]::ToBase64String($original)
$current = [IO.File]::ReadAllBytes((Join-Path $State 'current-copy'))
$current64 = [Convert]::ToBase64String($current)
$refreshed = [IO.File]::ReadAllBytes((Join-Path $State 'refreshed-copy'))
$refreshed64 = [Convert]::ToBase64String($refreshed)
$utf8 = [Text.UTF8Encoding]::new($false)
$name = 'deploy [' + [char]0x96ea + '].sh'
$notes = 'notes.txt'
$listItem = [System.Windows.Automation.ControlType]::ListItem
$selectionItem = [System.Windows.Automation.SelectionItemPattern]::Pattern

function Read-CodeTrace {
    # The test launcher can overwrite the trace while UI Automation polls it.
    try {
        $stream = [IO.File]::Open($trace, [IO.FileMode]::Open, [IO.FileAccess]::Read, [IO.FileShare]::ReadWrite)
    } catch [IO.FileNotFoundException] { return }
    $reader = [IO.StreamReader]::new($stream)
    try { $reader.ReadToEnd() } finally { $reader.Dispose() }
}

function Click-Work([string]$Name) {
    Invoke-Button (Wait-Until "enabled '$Name'" {
        $item = Find-Element $Name $button
        if ($item -and $item.Current.IsEnabled) { $item }
    })
}
function Text-In([string]$Name, [string]$Text) {
    $item = Find-Element $Name
    if ($item) {
        $item.GetCurrentPattern([System.Windows.Automation.TextPattern]::Pattern).DocumentRange.GetText(-1).Contains($Text)
    }
}
function Editor-Status {
    $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
    $condition = [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::AutomationIdProperty, 'sftp-editor-status')
    $item = $root.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $condition)
    if ($item) { $item.Current.Name }
}

function Start-EditorFixture([string]$Log, [string]$Profile = 'palette-ssh') {
    Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile',('"' + $Profile + '"')) -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State $Log)
}

function Wait-EditorConnection {
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $pane = (Control @('list')).sessions[0].id
    $null = Control @('wait-for-text','--pane',"$pane",'--timeout','15','src/trace.rs')
}

function Wait-ReviewedUpload([string]$ExpectedBase64, [string]$Description) {
    $null = Wait-Until $Description {
        if (Find-Element 'Close editor' $button) { return }
        try {
            [Convert]::ToBase64String([IO.File]::ReadAllBytes($remote)) -ceq $ExpectedBase64
        } catch [IO.IOException] {
            # The loopback SFTP peer can still be releasing the file after the editor closes.
            $cause = $_.Exception.GetBaseException()
            if (($cause.HResult -band 0xffff) -in 32,33) { return }
            throw
        }
    }
}

function Open-EditorDrawer {
    Wait-EditorConnection
    Run-Palette 'Open files here'
}

function Open-RemoteEditor([string]$FileName = $name) {
    Click-Work $FileName
    Invoke-SftpEntryAction ('Preview text' + [char]0x2026)
    Click-Work 'Edit'
}

function Choose-SavedPath([string]$FileName) {
    $item = Wait-Until 'the saved path is in the list' {
        Find-Element "/shell directory/$FileName" $listItem
    }
    $item.GetCurrentPattern($selectionItem).Select()
}

function Open-LocalCopies {
    Choose-SavedPath $name
    Click-Work ('Local copies' + [char]0x2026)
}

function Review-Version([ValidateSet('Named','Archived')][string]$Mode = 'Named') {
    Select-NativeComboItem 'Saved copy view' "$Mode versions" -Close
    $label = "Filter $($Mode.ToLowerInvariant()) versions"
    $query = '^/shell bef ' + [char]0x96ea
    $wanted = "$versionName $dot /shell directory/$name"
    $byType = [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::ControlTypeProperty, $listItem)
    $stateInfo = @{ last = 'waiting for the filter' }
    try {
        $null = Wait-Until "the $Mode version and its remote path are among the results" {
            try {
                $filter = Find-Element $label ([System.Windows.Automation.ControlType]::Edit)
                if (!$filter -or !$filter.Current.IsEnabled) { return }
                $inputValue = $filter.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern)
                if ($inputValue.Current.Value -cne $query) {
                    $stateInfo.last = 'waiting for the search text to be applied'
                    $inputValue.SetValue($query)
                    return
                }
                # Filtering replaces the list. Select the named copy in the
                # current results even if a sibling was enumerated first.
                $list = Find-Element "$Mode version results" ([System.Windows.Automation.ControlType]::List)
                if (!$list) {
                    $stateInfo.last = if (Find-Element "No matching $($Mode.ToLowerInvariant()) versions.") {
                        'no matching versions'
                    } else { 'results list unavailable' }
                    return
                }
                $items = $list.FindAll([System.Windows.Automation.TreeScope]::Descendants, $byType)
                $stateInfo.last = "result count $($items.Count)"
                foreach ($row in $items) {
                    $title = $row.Current.Name
                    if ($title -cne $wanted -and !$title.StartsWith("$wanted $dot ", [StringComparison]::Ordinal)) { continue }
                    $choice = $row.GetCurrentPattern($selectionItem)
                    if ($choice.Current.IsSelected) { return $true }
                    $stateInfo.last = 'waiting for the matching version to become selected'
                    $choice.Select()
                    return
                }
            } catch {
                if (!(Test-RetiredNativeProvider $_)) { throw }
                $stateInfo.last = 'results replaced while filtering'
            }
        }
    } catch {
        throw "$_ Picker state was $($stateInfo.last)."
    }
    Click-Work ('Review version' + [char]0x2026)
}

function Select-SavedFile {
    Choose-SavedPath $name
    Click-Work ('Open remote file' + [char]0x2026)
    $null = Wait-Until 'opening from the saved list lands in the working-copy selector' {
        Find-Element 'Saved VS Code copies' ([System.Windows.Automation.ControlType]::ComboBox)
    }
}

function Browse-WorkingCopy([string]$Path) {
    Click-Work ('Browse' + [char]0x2026)
    $picker = Wait-OwnedDialog 'Recover VS Code working copy'
    Enter-OpenDialogPath $picker $Path
    $null = Wait-Until 'choose the saved local working copy' { [FixtureDialog]::ClickButton($picker, 1) }
}

function Complete-LocalVersionImport([string]$Path) {
    $picker = Wait-OwnedDialog 'Import local version'
    Enter-OpenDialogPath $picker $Path
    $null = Wait-Until 'import the selected local file' { [FixtureDialog]::ClickButton($picker, 1) }
}

function Wait-ImportedFormatReview([string]$Description) {
    $separator = [char]0xb7
    Wait-Until $Description {
        $upload = Find-Element 'Upload reviewed changes' $button
        if ($upload -and $upload.Current.IsEnabled -and
            (Text-In 'Reviewed text differences' "Removed line 1 $separator [UTF-8 BOM] #!/bin/sh [CRLF]") -and
            (Text-In 'Reviewed text differences' "Added line 1 $separator #!/bin/sh [LF]") -and
            (Text-In 'Reviewed text differences' "Added line 3 $separator last [LF]")) {
            $local = Find-Element 'VS Code working copy'
            if ($local) {
                $path = $local.GetCurrentPattern([System.Windows.Automation.TextPattern]::Pattern).DocumentRange.GetText(-1)
                if ([IO.File]::Exists($path)) { $path }
            }
        }
    }
}

function Click-VersionAction([string]$Name) {
    $toggle = Wait-Until 'version actions can be expanded' {
        $item = Find-Element 'Version actions'
        if ($item -and $item.Current.IsEnabled) {
            $item.GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern)
        }
    }
    if ($toggle.Current.ToggleState -ne [System.Windows.Automation.ToggleState]::On) {
        $toggle.Toggle()
    }
    Click-Work $Name
}

function WorkingCopy-Label([string]$Path) {
    $modified = [IO.File]::GetLastWriteTime($Path).ToString('yyyy-MM-dd HH:mm:ss zzz', [Globalization.CultureInfo]::InvariantCulture)
    $size = (Get-Item -LiteralPath $Path).Length
    $dot = ' ' + [char]0xb7 + ' '
    "${modified}${dot}$size B"
}

function Select-WorkingCopy([string]$Path, [switch]$Stale) {
    $label = WorkingCopy-Label $Path
    if ($Stale) { $label += ' ' + [char]0xb7 + ' Remote file changed' }
    Select-NativeComboItem 'Saved VS Code copies' $label -Close
    $null = Wait-Until 'selected copy shows its exact local path' {
        Text-In 'Saved VS Code copy path' $Path
    }
}

function Find-CopyExportAction([string]$Copy) {
    $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
    $buttons = [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::ControlTypeProperty, $button)
    $prefix = 'Save local copy '
    $suffix = ' as'
    foreach ($action in $root.FindAll([System.Windows.Automation.TreeScope]::Descendants, $buttons)) {
        $label = $action.Current.Name
        if ($label.StartsWith($prefix, [StringComparison]::Ordinal) -and
            $label.EndsWith($suffix, [StringComparison]::Ordinal) -and $action.Current.IsEnabled) {
            # Windows can spell the indexed working copy and the enumerated file differently.
            $source = $label.Substring($prefix.Length, $label.Length - $prefix.Length - $suffix.Length)
            if ([FixtureDialog]::SameFile($Copy, $source)) { return $action }
        }
    }
}

function Wait-LocalExport([string]$Exported, [string]$SavedPrefix) {
    $statusId = [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::AutomationIdProperty, 'sftp-saved-copy-status')
    $observed = @{ Status = '(missing)' }
    try {
        $null = Wait-Until 'the exported file is saved and reported' {
            $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
            $status = $root.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $statusId)
            if (!$status) { return }
            $observed.Status = $status.Current.Name
            # The Shell may expand a short path or normalize its casing.
            $observed.Status.StartsWith($savedPrefix, [StringComparison]::Ordinal) -and
                [FixtureDialog]::SameFile($exported, $observed.Status.Substring($savedPrefix.Length))
        }
    } catch {
        $exists = [IO.File]::Exists($exported)
        $visible = [FixtureDialog]::DescribeWindows($app.Id)
        throw "$_ Destination [$exported] exists [$exists]. Last status [$($observed.Status)]. Windows [$visible]."
    }
}

function Export-WorkingCopy([string]$Copy, [string]$Exported, [switch]$CheckCancel, [string]$ExpectedBase64) {
    Invoke-Button (Wait-Until "the enabled Save as action for $Copy" { Find-CopyExportAction $Copy })
    $exportDialog = Wait-OwnedDialog 'Save local editor copy'
    if ($CheckCancel) {
        Enter-OpenDialogPath $exportDialog $exported
        $null = Wait-Until 'cancel the local export' { [FixtureDialog]::ClickButton($exportDialog, 2) }
        $null = Wait-Until 'the cancelled export releases the save action' {
            !(Find-OwnedDialog 'Save local editor copy') -and (Find-CopyExportAction $Copy)
        }
        if ([IO.File]::Exists($exported)) { throw 'Cancelling created a destination file' }
        Invoke-Button (Find-CopyExportAction $Copy)
        $exportDialog = Wait-OwnedDialog 'Save local editor copy'
    }
    $null = Wait-Until 'enter the new path using the local working filename as the suggestion' {
        [FixtureDialog]::SetCommonDialogFilename($exportDialog, $exported) -or
            [FixtureDialog]::SetFilename($exportDialog, $exported, $name)
    }
    $null = Wait-Until 'confirm the local export' { [FixtureDialog]::ClickButton($exportDialog, 1) }
    Wait-LocalExport $Exported 'Saved local copy to '
    if (!$PSBoundParameters.ContainsKey('ExpectedBase64')) {
        $ExpectedBase64 = [Convert]::ToBase64String([IO.File]::ReadAllBytes($copy))
    }
    if ([Convert]::ToBase64String([IO.File]::ReadAllBytes($exported)) -cne $ExpectedBase64) {
        throw 'The exported copy differs from the selected saved version'
    }
}

function Save-Comparison([string]$Path) {
    Click-Work ('Save comparison as text' + [char]0x2026)
    $dialog = Wait-OwnedDialog 'Save file comparison as text'
    Enter-OpenDialogPath $dialog $Path
    $null = Wait-Until 'confirm the comparison export' { [FixtureDialog]::ClickButton($dialog, 1) }
}

function Wait-NewWorkingCopy([string]$Prefix) {
    Wait-Until 'the new working copy is registered' {
        foreach ($label in Get-NativeTextLabels) {
            if ($label.StartsWith($Prefix, [StringComparison]::Ordinal)) {
                $path = $label.Substring($Prefix.Length)
                if ([IO.File]::Exists($path)) { return $path }
            }
        }
    }
}

$app = Start-EditorFixture 'gui.log'
try {
    $window = Wait-InteractiveFixtureWindow
    Open-EditorDrawer
    Open-RemoteEditor $notes
    Click-Work 'Open in VS Code'
    $notesCopy = Wait-Until 'the second remote path has its own saved copy' {
        $path = Read-CodeTrace
        if ([IO.Path]::GetFileName($path) -ceq $notes -and [IO.File]::Exists($path)) { $path }
    }
    Click-Work 'Back to editor'
    Click-Work ('Discard draft' + [char]0x2026)
    Click-Work 'Discard draft'
    Open-RemoteEditor
    $connectedSource = Join-Path $State 'existing Windows file.txt'
    $connectedText = $utf8.GetString($original).TrimStart([char]0xfeff).Replace("`r`n", "`n")
    $connectedBytes = $utf8.GetBytes($connectedText)
    [IO.File]::WriteAllBytes($connectedSource, $connectedBytes)
    Click-Work ('Recover VS Code copy' + [char]0x2026)
    $null = Wait-Until 'the initial recovery list has no copy of this remote file' {
        Find-Element 'No saved VS Code copies found for this file.'
    }
    Click-Work ('Import local version' + [char]0x2026)
    Complete-LocalVersionImport $connectedSource
    $connectedImport = Wait-ImportedFormatReview 'the initial import offers to upload the BOM and line-ending changes'
    Click-Work 'Back'
    Click-Work 'Review saved changes'
    if ((Wait-ImportedFormatReview 're-review preserves the imported byte-format changes') -cne $connectedImport) {
        throw 'Re-review opened a different working copy'
    }
    Click-Work 'Back'
    Click-Work 'Back to editor'
    Click-Work ('Recover VS Code copy' + [char]0x2026)
    Select-WorkingCopy $connectedImport
    Click-Work 'Review copy'
    if ((Wait-ImportedFormatReview 'recovery preserves the imported byte-format changes') -cne $connectedImport) {
        throw 'Recovery opened a different working copy'
    }
    $connected64 = [Convert]::ToBase64String($connectedBytes)
    if ($connectedImport -ceq $connectedSource -or [IO.Path]::GetFileName($connectedImport) -cne $name -or
        [Convert]::ToBase64String([IO.File]::ReadAllBytes($connectedImport)) -cne $connected64 -or
        [Convert]::ToBase64String([IO.File]::ReadAllBytes($connectedSource)) -cne $connected64 -or
        [Convert]::ToBase64String([IO.File]::ReadAllBytes($remote)) -cne $original64 -or
        (Read-CodeTrace) -cne $notesCopy) {
        throw 'Connected import changed the source or remote file, lost the draft bytes, or launched VS Code'
    }
    Click-Work 'Use in editor'
    Click-Work ('Discard draft' + [char]0x2026)
    Click-Work 'Discard draft'
    Open-RemoteEditor
    Click-Work 'Open in VS Code'
    $copy = Wait-Until 'the VS Code launcher received a local working file' {
        $path = Read-CodeTrace
        if ($path -cne $notesCopy -and [IO.File]::Exists($path)) { $path }
    }
    if (![IO.Path]::GetFileName($copy).Equals($name) -or [Convert]::ToBase64String([IO.File]::ReadAllBytes($copy)) -cne $original64) {
        throw 'The working copy lost the remote name or original bytes'
    }
    Click-Work 'Close editor'
    Click-Work 'Resume draft'
    [IO.File]::WriteAllText($copy, "#!/bin/sh`nreviewed command`nlast`n", $utf8)
    Click-Work 'Review saved changes'
    $null = Wait-Until 'the same-process review shows the old and new lines' {
        (Text-In 'Reviewed text differences' 'old command') -and (Text-In 'Reviewed text differences' 'reviewed command')
    }
    Click-Work 'Use in editor'
    Click-Work 'Open in VS Code'
    $other = Wait-Until 'the second VS Code handoff creates a distinct copy' {
        $path = Read-CodeTrace
        if ($path -cne $copy -and [IO.File]::Exists($path)) { $path }
    }
    $newerText = ([char]0xfeff).ToString() + "#!/bin/sh`r`ndifferent newer edit`nlast`r`n"
    [IO.File]::WriteAllText($other, $newerText, $utf8)
    $now = [DateTime]::UtcNow
    [IO.File]::SetLastWriteTimeUtc($copy, $now.AddDays(-2))
    [IO.File]::SetLastWriteTimeUtc($other, $now.AddDays(-1))
    [IO.File]::SetLastWriteTimeUtc($notesCopy, $now.AddDays(-3))

    Close-FixtureApp $app
    $app = $null
    $fixture = ([IO.File]::ReadAllText($profiles) | ConvertFrom-Json).profiles.'palette-ssh'
    $wire = Join-Path ([IO.Path]::GetDirectoryName([IO.Path]::GetDirectoryName($remote))) 'transfer-trace'
    $listingTrace = Join-Path ([IO.Path]::GetDirectoryName([IO.Path]::GetDirectoryName($remote))) 'listing-trace'
    $offlineTransfers = [IO.File]::ReadAllText($wire)
    $offlineListings = [IO.File]::ReadAllText($listingTrace)
    $app = Start-EditorFixture 'gui-offline.log' 'Palette PowerShell'
    $window = Wait-InteractiveFixtureWindow
    $null = Wait-Until 'local control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $localPane = (Sessions | Where-Object label -ceq 'Palette PowerShell').id
    Wait-Text $localPane 'PS '
    Run-Palette ('Recover SFTP copies offline' + [char]0x2026) -Enter
    $offlineFilter = Wait-Until 'the offline filter gains keyboard focus' {
        $item = Find-Element 'Filter by saved path or SSH destination' ([System.Windows.Automation.ControlType]::Edit)
        if ($item -and $item.Current.HasKeyboardFocus) { $item }
    }
    $null = Wait-Until 'the offline list loads copies from the previous process' {
        $texts = @(Get-NativeTextLabels)
        $texts -ccontains "/shell directory/$name" -and $texts -ccontains "/shell directory/$notes"
    }
    $offlineFilter.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue("$($fixture.host) dply")
    $null = Wait-Until 'offline search matches both destination and path' {
        $texts = @(Get-NativeTextLabels)
        ($texts -ccontains "/shell directory/$name") -and
            !($texts -ccontains "/shell directory/$notes") -and
            ($texts -like "$($fixture.user)@$($fixture.host):$($fixture.port)*")
    }
    if (Find-Element ('Open remote file' + [char]0x2026) $button) {
        throw 'Offline recovery offered to open the remote file'
    }
    Click-Work ('Local copies' + [char]0x2026)
    Click-Work "Review local copy $copy"
    $dot = [char]0xb7
    $null = Wait-Until 'offline review shows the captured original and the chosen local edits' {
        (Text-In 'Local working-copy differences' "Removed line 2 $dot old command") -and
            (Text-In 'Local working-copy differences' "Added line 2 $dot reviewed command")
    }
    $copyBytes = [IO.File]::ReadAllBytes($copy)
    $otherBytes = [IO.File]::ReadAllBytes($other)
    $copyTime = [IO.File]::GetLastWriteTimeUtc($copy)
    $otherTime = [IO.File]::GetLastWriteTimeUtc($other)
    [IO.File]::WriteAllText($copy, "#!/bin/sh`nsaved while review was open`nlast`n", $utf8)
    Select-NativeComboItem 'Compare against' (WorkingCopy-Label $other) -Close
    $null = Wait-Until 'switching the baseline preserves the reviewed selection' {
        (Text-In 'Local working-copy differences' "Removed line 2 $dot different newer edit") -and
            (Text-In 'Local working-copy differences' "Added line 2 $dot reviewed command") -and
            !(Text-In 'Local working-copy differences' 'saved while review was open')
    }
    [IO.File]::WriteAllText($other, "#!/bin/sh`nnew comparison save`nlast`n", $utf8)
    Click-Work 'Refresh review'
    $null = Wait-Until 'an explicit refresh adopts both saved versions' {
        if (!(Find-Element 'Refreshed the review from the saved files.')) { return }
        $picker = Find-Element 'Compare against' ([System.Windows.Automation.ControlType]::ComboBox)
        if (!$picker) { return }
        $selectedBaseline = $picker.GetCurrentPattern(
            [System.Windows.Automation.SelectionPattern]::Pattern).Current.GetSelection()
        ($selectedBaseline -and $selectedBaseline.Current.Name -ceq (WorkingCopy-Label $other)) -and
            (Text-In 'Local working-copy differences' 'new comparison save') -and
            (Text-In 'Local working-copy differences' 'saved while review was open')
    }
    [IO.File]::WriteAllBytes($other, [byte[]](65, 0, 66))
    Click-Work 'Refresh review'
    $null = Wait-Until 'a failed refresh keeps the previous pair visible' {
        (Text-In 'Local working-copy differences' 'new comparison save') -and
            (Text-In 'Local working-copy differences' 'saved while review was open') -and
            ((Get-NativeTextLabels) -like 'Could not refresh the review. The previous snapshot is still shown.*')
    }
    [IO.File]::WriteAllBytes($copy, $copyBytes)
    [IO.File]::WriteAllBytes($other, $otherBytes)
    [IO.File]::SetLastWriteTimeUtc($copy, $copyTime)
    [IO.File]::SetLastWriteTimeUtc($other, $otherTime)
    Click-Work 'Refresh review'
    $null = Wait-Until 'refresh returns to the restored files' {
        (Text-In 'Local working-copy differences' "Removed line 2 $dot different newer edit") -and
            (Text-In 'Local working-copy differences' "Added line 2 $dot reviewed command")
    }
    Select-NativeComboItem 'Compare against' 'Original SSH file' -Close
    $null = Wait-Until 'the comparison switches back to the captured SSH original' {
        (Text-In 'Local working-copy differences' "Removed line 2 $dot old command") -and
            !(Text-In 'Local working-copy differences' 'different newer edit')
    }
    if (Find-Element ('Restore to SSH' + [char]0x2026) $button) {
        throw 'Offline recovery offered to write to SSH'
    }
    if (Find-Element ('Review on SSH' + [char]0x2026) $button) {
        throw 'Offline recovery offered to read the SSH file'
    }
    $originalDiff = Join-Path $State 'original comparison.txt'
    Save-Comparison $originalDiff
    Wait-LocalExport $originalDiff 'Saved comparison to '
    $report = [IO.File]::ReadAllText($originalDiff)
    if (!$report.Contains('Removed lines: "Original SSH file"') -or
        !$report.Contains("Removed line 2 $dot old command") -or
        !$report.Contains("Added line 2 $dot reviewed command")) {
        throw 'The offline export did not compare the selected copy to its captured original'
    }
    $existingDiff = Join-Path $State 'existing comparison.txt'
    [IO.File]::WriteAllText($existingDiff, 'preserve this file', $utf8)
    Save-Comparison $existingDiff
    $null = Wait-Until 'comparison export keeps an existing destination' {
        Find-Element 'Choose a new file name. The existing file was kept.'
    }
    if ([IO.File]::ReadAllText($existingDiff) -cne 'preserve this file') {
        throw 'Export overwrote an existing report'
    }
    Export-WorkingCopy $copy (Join-Path $State 'offline working copy.sh')
    Click-Work "Open local copy $copy in VS Code"
    $null = Wait-Until 'the offline action opens the registered local file' {
        ((Read-CodeTrace) -ceq $copy) -and
            (Find-Element 'Opened in VS Code. Choose Refresh review after saving.')
    }
    $copyBeforeMerge = [IO.File]::ReadAllText($copy)
    $otherBeforeMerge = [IO.File]::ReadAllText($other)
    Select-NativeComboItem 'Compare against' (WorkingCopy-Label $other) -Close
    try {
        $null = Wait-Until 'the two versions finish comparing before they change on disk' {
            (Text-In 'Local working-copy differences' "Removed line 2 $dot different newer edit") -and
                (Text-In 'Local working-copy differences' "Added line 2 $dot reviewed command")
        }
    } catch {
        $labels = (Get-NativeTextLabels) -join ' | '
        $picker = Find-Element 'Compare against' ([System.Windows.Automation.ControlType]::ComboBox)
        $choice = if ($picker) {
            $picker.GetCurrentPattern([System.Windows.Automation.SelectionPattern]::Pattern).Current.GetSelection() |
                ForEach-Object { $_.Current.Name }
        }
        $diff = Find-Element 'Local working-copy differences'
        $displayed = if ($diff) {
            $diff.GetCurrentPattern([System.Windows.Automation.TextPattern]::Pattern).DocumentRange.GetText(512)
        }
        throw "$_ Selected baseline [$choice]. GUI labels [$labels]. Diff [$displayed]."
    }
    [IO.File]::WriteAllText($copy, 'unreviewed selected edit', $utf8)
    [IO.File]::WriteAllText($other, 'unreviewed comparison edit', $utf8)
    $localDiffPath = Join-Path $State 'saved comparison.txt'
    Save-Comparison $localDiffPath
    Wait-LocalExport $localDiffPath 'Saved comparison to '
    $report = [IO.File]::ReadAllText($localDiffPath)
    if (!$report.Contains("Removed line 2 $dot different newer edit") -or
        !$report.Contains("Added line 2 $dot reviewed command") -or $report.Contains('unreviewed')) {
        throw 'Export read newer local bytes outside the displayed comparison'
    }
    Click-Work ('Merge these copies' + [char]0x2026)
    $null = Wait-Until 'the offline resolver uses the two snapshots that were compared' {
        (Text-In 'Selected copy conflict text' 'reviewed command') -and
            (Text-In 'Comparison copy conflict text' 'different newer edit')
    }
    if ([IO.File]::ReadAllText($copy) -cne 'unreviewed selected edit' -or
        [IO.File]::ReadAllText($other) -cne 'unreviewed comparison edit') {
        throw 'Planning the merge changed an input file'
    }
    [IO.File]::WriteAllBytes($copy, $copyBytes)
    [IO.File]::WriteAllBytes($other, $otherBytes)
    [IO.File]::SetLastWriteTimeUtc($copy, $copyTime)
    [IO.File]::SetLastWriteTimeUtc($other, $otherTime)
    $reviewMerge = Find-Element 'Review merged copy' $button
    if (!$reviewMerge -or $reviewMerge.Current.IsEnabled) {
        throw 'The review action was enabled before choosing a conflict version'
    }
    Click-Work 'Use comparison copy'
    Click-Work 'Review merged copy'
    $null = Wait-Until 'the merge is reviewed against the shared original' {
        (Text-In 'Merged working-copy differences' "Removed line 2 $dot old command") -and
            (Text-In 'Merged working-copy differences' "Added line 2 $dot different newer edit") -and
            !(Text-In 'Merged working-copy differences' 'reviewed command')
    }
    Click-Work 'Back to conflicts'
    $null = Wait-Until 'the conflict choice survives returning from review' {
        Find-Element 'Comparison copy chosen'
    }
    Click-Work 'Review merged copy'
    Click-Work 'Save merged copy'
    $mergedCopy = Wait-NewWorkingCopy 'Saved merged copy to '
    if ($mergedCopy -ceq $copy -or $mergedCopy -ceq $other -or
        [IO.File]::ReadAllText($mergedCopy) -cne $otherBeforeMerge -or
        [IO.File]::ReadAllText($copy) -cne $copyBeforeMerge -or
        [IO.File]::ReadAllText($other) -cne $otherBeforeMerge) {
        throw 'The offline merge changed a source copy or saved the wrong resolution'
    }
    Click-Work ('Edit copy' + [char]0x2026)
    $value = [System.Windows.Automation.ValuePattern]::Pattern
    $expectedText = "#!/bin/sh`ndifferent newer edit`nlast`n"
    $field = Wait-Until 'the local editor loads all lines of the selected copy offline' {
        $input = Find-Element 'Local copy text' ([System.Windows.Automation.ControlType]::Edit)
        if ($input -and $input.Current.IsEnabled -and
            $input.GetCurrentPattern($value).Current.Value.Replace("`r`n", "`n").Replace("`r", "`n") -ceq $expectedText) {
            $input
        }
    }
    $save = Find-Element 'Save as new copy' $button
    if (!$save -or $save.Current.IsEnabled) { throw 'An unchanged copy could already be saved as an edit' }
    $changedText = $expectedText.Replace('different newer edit', 'offline correction')
    $field.GetCurrentPattern($value).SetValue($changedText.Replace("`n", "`r"))
    $null = Wait-Until 'the editor receives the working-copy edit' {
        $save = Find-Element 'Save as new copy' $button
        $save -and $save.Current.IsEnabled
    }
    Click-Work 'Close saved copies'
    $null = Wait-Until 'closing the picker asks before discarding the edited copy' {
        Find-Element 'Discard the changes to this draft?'
    }
    Click-Work 'Keep editing'
    $null = Wait-Until 'the saved-copy editor retains the unsaved text after declining to discard' {
        $input = Find-Element 'Local copy text' ([System.Windows.Automation.ControlType]::Edit)
        $input -and $input.Current.IsEnabled -and
            $input.GetCurrentPattern($value).Current.Value.Replace("`r`n", "`n").Replace("`r", "`n") -ceq $changedText
    }
    Click-Work 'Save as new copy'
    $editedCopy = Wait-NewWorkingCopy 'Saved edited copy to '
    $expectedBytes = [Text.Encoding]::UTF8.GetBytes($newerText.Replace('different newer edit', 'offline correction'))
    if ($editedCopy -ceq $mergedCopy -or
        [Convert]::ToBase64String([IO.File]::ReadAllBytes($editedCopy)) -cne [Convert]::ToBase64String($expectedBytes) -or
        [IO.File]::ReadAllText($mergedCopy) -cne $otherBeforeMerge) {
        throw 'Offline editing changed the source or lost the selected BOM and line endings'
    }
    $null = Wait-Until 'the new version is reviewed against the original SSH file' {
        (Text-In 'Local working-copy differences' "Removed line 2 $dot old command") -and
            (Text-In 'Local working-copy differences' "Added line 2 $dot offline correction")
    }
    $versionName = 'Before deploy [' + [char]0x96ea + ']'
    $versionLabel = $versionName + ' ' + $dot + ' ' + (WorkingCopy-Label $editedCopy)
    Click-VersionAction ('Name version' + [char]0x2026)
    $nameField = Wait-Until 'offline version name input' {
        Find-Element 'Version name' ([System.Windows.Automation.ControlType]::Edit)
    }
    $nameField.GetCurrentPattern($value).SetValue("  $versionName  ")
    Click-Work 'Save name'
    $null = Wait-Until 'the name appears on the selected version' {
        (Find-Element 'Version name saved.') -and (Find-Element $versionLabel)
    }
    if ([Convert]::ToBase64String([IO.File]::ReadAllBytes($editedCopy)) -cne
        [Convert]::ToBase64String($expectedBytes)) {
        throw 'Naming the version changed the saved text'
    }
    Click-Work 'Back to local copies'
    Click-Work 'Back to saved files'
    Review-Version
    $null = Wait-Until 'named search opens the exact version directly' {
        Text-In 'Local working-copy differences' "Added line 2 $dot offline correction"
    }
    Click-VersionAction 'Archive version'
    $null = Wait-Until 'the version leaves active named results' {
        (Find-Element 'Version archived. Find it under Archived versions.') -and
            (Find-Element 'No matching named versions.')
    }
    Review-Version Archived
    $null = Wait-Until 'the archived copy still has its name and original diff' {
        (Find-Element $versionLabel) -and
            (Text-In 'Local working-copy differences' "Added line 2 $dot offline correction")
    }
    $archivedDraft = (Get-Item -LiteralPath $editedCopy).Directory.Parent
    $index = Join-Path $env:W11TERM_DATA_DIR 'editor-work/recent'
    $markers = @(Get-ChildItem -LiteralPath $index -Filter '*.json' -Recurse -File | Where-Object {
        if ($_.Name -ne 'peer.json') {
            $record = [IO.File]::ReadAllText($_.FullName) | ConvertFrom-Json
            $record.draft -ceq $archivedDraft.Name -and $record.path -ceq "/shell directory/$name"
        }
    })
    if ($markers.Count -ne 1) { throw 'Expected one index entry for the selected archived draft' }
    $archivedMarker = $markers[0].FullName
    Click-VersionAction ('Delete archived version' + [char]0x2026)
    Click-Work 'Keep archived version'
    $null = Wait-Until 'cancel returns to the archived review' {
        !(Find-Element 'Keep archived version' $button) -and
            (Find-Element $versionLabel) -and
            (Text-In 'Local working-copy differences' "Added line 2 $dot offline correction")
    }
    if (![IO.File]::Exists($archivedMarker) -or
        [Convert]::ToBase64String([IO.File]::ReadAllBytes($editedCopy)) -cne [Convert]::ToBase64String($expectedBytes)) {
        throw 'Cancelling deletion changed the archived draft or its index entry'
    }
    Click-VersionAction 'Return to active copies'
    $null = Wait-Until 'the returned version leaves the archive' {
        (Find-Element 'Version returned to active copies.') -and
            (Find-Element 'No matching archived versions.')
    }
    Review-Version
    $null = Wait-Until 'the returned version is discoverable again' {
        Text-In 'Local working-copy differences' "Added line 2 $dot offline correction"
    }
    if ([Convert]::ToBase64String([IO.File]::ReadAllBytes($editedCopy)) -cne
        [Convert]::ToBase64String($expectedBytes)) {
        throw 'Archiving or returning the version changed the saved bytes'
    }
    Click-VersionAction ('Import local version' + [char]0x2026)
    $importPicker = Wait-OwnedDialog 'Import local version'
    $null = Wait-Until 'cancel the local import' { [FixtureDialog]::ClickButton($importPicker, 2) }
    $null = Wait-Until 'cancelling keeps the original saved version in review' {
        $action = Find-Element ('Import local version' + [char]0x2026) $button
        $action -and $action.Current.IsEnabled -and
            (Text-In 'Local working-copy differences' "Added line 2 $dot offline correction")
    }
    $offlineSource = Join-Path $State 'offline Windows file.txt'
    $offlineText = ([char]0xfeff).ToString() + "#!/bin/sh`r`nimported while disconnected`nlast`r`n"
    $offlineBytes = $utf8.GetBytes($offlineText)
    [IO.File]::WriteAllBytes($offlineSource, $offlineBytes)
    Click-VersionAction ('Import local version' + [char]0x2026)
    Complete-LocalVersionImport $offlineSource
    $offlineImport = Wait-NewWorkingCopy 'Imported local version to '
    $null = Wait-Until 'offline import uses the selected version captured SSH original' {
        (Text-In 'Local working-copy differences' "Removed line 2 $dot old command") -and
            (Text-In 'Local working-copy differences' "Added line 2 $dot imported while disconnected")
    }
    $offline64 = [Convert]::ToBase64String($offlineBytes)
    if ($offlineImport -ceq $editedCopy -or $offlineImport -ceq $offlineSource -or
        [Convert]::ToBase64String([IO.File]::ReadAllBytes($offlineImport)) -cne $offline64 -or
        [Convert]::ToBase64String([IO.File]::ReadAllBytes($offlineSource)) -cne $offline64 -or
        [Convert]::ToBase64String([IO.File]::ReadAllBytes($editedCopy)) -cne
            [Convert]::ToBase64String($expectedBytes)) {
        throw 'Offline import changed a source file or failed to preserve its bytes in the new draft'
    }
    Click-Work 'Close saved copies'
    $shortcut = @{ RetryAt = [DateTime]::MinValue }
    $null = Wait-Until 'keyboard shortcuts return when the offline picker finishes closing' {
        $field = Find-Element 'Search commands' ([System.Windows.Automation.ControlType]::Edit)
        if ($field -and $field.Current.HasKeyboardFocus) { return $true }
        # The Close button can disappear before WinUI delivers the Closed event.
        if (!$field -and [DateTime]::UtcNow -ge $shortcut.RetryAt) {
            Press-Key 0x76
            $shortcut.RetryAt = [DateTime]::UtcNow.AddMilliseconds(700)
        }
    }
    Press-Key 0x1b
    $null = Wait-Until 'the command palette closes after Escape' {
        !(Find-Element 'Search commands')
    }
    if ([IO.File]::ReadAllText($wire) -cne $offlineTransfers -or
        [IO.File]::ReadAllText($listingTrace) -cne $offlineListings) {
        throw 'Offline recovery used the SFTP connection'
    }
    Close-FixtureApp $app
    $app = $null
    [IO.File]::WriteAllText($remote, "competing edit before recovery`n", $utf8)
    $app = Start-EditorFixture 'gui-restarted.log'
    $window = Wait-InteractiveFixtureWindow
    Wait-EditorConnection
    $beforePalette = [IO.File]::ReadAllText($listingTrace)
    Run-Palette ('Find saved SFTP copies' + [char]0x2026) -Enter
    $paletteFilter = Wait-Until 'the saved-copy filter gains keyboard focus' {
        $item = Find-Element 'Filter saved file paths' ([System.Windows.Automation.ControlType]::Edit)
        if ($item -and $item.Current.HasKeyboardFocus) { $item }
    }
    $paletteFilter.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('^/shell')
    $null = Wait-Until 'both saved paths are available before listing a remote directory' {
        (Find-Element "/shell directory/$name" $listItem) -and (Find-Element "/shell directory/$notes" $listItem)
    }
    Press-Key 9
    $null = Wait-Until 'Tab takes focus to the most recent saved path' {
        $item = Find-Element "/shell directory/$name" $listItem
        $item -and $item.Current.HasKeyboardFocus
    }
    Press-Key 0x28
    $null = Wait-Until 'the down arrow selects the second saved path' {
        $item = Find-Element "/shell directory/$notes" $listItem
        $item -and $item.GetCurrentPattern($selectionItem).Current.IsSelected
    }
    Press-Key 9
    $null = Wait-Until 'Tab moves from the list to Local copies' {
        $action = Find-Element ('Local copies' + [char]0x2026) $button
        $action -and $action.Current.HasKeyboardFocus
    }
    $focusedWindow = Wait-Until 'the native action has a focused keyboard window' {
        $target = [FixtureMessages]::FocusedWindow($window, $app.Id)
        if ($target -ne [IntPtr]::Zero) { $target }
    }
    if (![FixtureMessages]::PostKey($focusedWindow, 0x100, 13) -or
        ![FixtureMessages]::PostKey($focusedWindow, 0x101, 13)) {
        throw 'Could not send Enter to the focused action'
    }
    try {
        $null = Wait-Until 'Enter opens local copies for the keyboard-selected path' {
            Find-Element "Review local copy $notesCopy" $button
        }
    } catch {
        $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
        $visible = @($root.FindAll(
            [System.Windows.Automation.TreeScope]::Descendants,
            [System.Windows.Automation.Condition]::TrueCondition
        ) | ForEach-Object { $_.Current.Name } | Where-Object {
            $_ -match 'saved|Local copies|review|shell directory'
        })
        throw "$_ Saved-copy controls: $($visible -join ' | ')"
    }
    if ([IO.File]::ReadAllText($listingTrace) -cne $beforePalette) {
        throw 'Opening saved copies from the palette listed a remote directory'
    }
    Click-Work 'Close saved copies'
    $null = Wait-Until 'the saved-copy dialog releases the Files drawer' {
        $go = Find-Element ('Go to folder' + [char]0x2026) $button
        !(Find-Element 'Filter saved file paths') -and $go -and $go.Current.IsEnabled
    }
    Open-EditorDrawer
    Click-Work ('Go to folder' + [char]0x2026)
    $folderPath = Wait-Until 'the folder navigation dialog accepts a path' {
        Find-Element 'Remote folder path' ([System.Windows.Automation.ControlType]::Edit)
    }
    $folderPath.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('/')
    Click-Work 'Open'
    $null = Wait-Until 'the Files drawer is outside the recovered file directory' {
        (Find-Element 'shell directory/' $button) -and !(Find-Element $name $button)
    }
    $wireBefore = [IO.File]::ReadAllText($wire)
    [IO.File]::Delete($remote)
    Invoke-SftpFolderAction ('Saved VS Code copies' + [char]0x2026)
    $filterValue = [System.Windows.Automation.ValuePattern]::Pattern
    $filter = Wait-Until 'saved paths can be filtered' {
        Find-Element 'Filter saved file paths' ([System.Windows.Automation.ControlType]::Edit)
    }
    $filter.GetCurrentPattern($filterValue).SetValue('^/missing')
    $null = Wait-Until 'a filter with no matches hides the saved file' {
        (Find-Element 'No matching saved files.') -and
            !(Find-Element "/shell directory/$name" $listItem)
    }
    $filter.GetCurrentPattern($filterValue).SetValue('^/shell dply')
    Open-LocalCopies
    Click-Work 'Back to saved files'
    $null = Wait-Until 'returning to the file list keeps the filter' {
        $restoredFilter = Find-Element 'Filter saved file paths' ([System.Windows.Automation.ControlType]::Edit)
        $restoredFilter -and $restoredFilter.GetCurrentPattern($filterValue).Current.Value -ceq '^/shell dply'
    }
    Open-LocalCopies
    $null = Wait-Until 'the reconnected picker lists the drafts saved and edited offline' {
        (Find-Element "Review local copy $mergedCopy" $button) -and
            (Find-Element "Review local copy $editedCopy" $button) -and
            (Find-Element "Review local copy $connectedImport" $button) -and
            (Find-Element "Review local copy $offlineImport" $button)
    }
    Click-Work "Review local copy $copy"
    $dot = [char]0xb7
    $null = Wait-Until 'the selected version is compared against its saved original' {
        (Text-In 'Local working-copy differences' "Removed line 2 $dot old command") -and
            (Text-In 'Local working-copy differences' "Added line 2 $dot reviewed command") -and
            !(Text-In 'Local working-copy differences' 'different newer edit')
    }
    Select-NativeComboItem 'Compare against' $versionLabel -Close
    $null = Wait-Until 'the named offline version is available as a comparison baseline after reconnecting' {
        (Text-In 'Local working-copy differences' "Removed line 2 $dot offline correction") -and
            (Text-In 'Local working-copy differences' "Added line 2 $dot reviewed command")
    }
    Select-NativeComboItem 'Compare against' 'Original SSH file' -Close
    Export-WorkingCopy $copy (Join-Path $State 'recovered copy.sh') -CheckCancel
    [IO.File]::Delete($trace)
    Click-Work "Open local copy $copy in VS Code"
    $null = Wait-Until 'the original local copy reopens even though the remote file is absent' {
        (Read-CodeTrace) -ceq $copy
    }
    Click-Work 'Back to local copies'
    Click-Work "Review local copy $other"
    $null = Wait-Until 'switching versions refreshes the comparison' {
        (Text-In 'Local working-copy differences' "Added line 2 $dot different newer edit") -and
            !(Text-In 'Local working-copy differences' "Added line 2 $dot reviewed command")
    }
    Select-NativeComboItem 'Compare against' (WorkingCopy-Label $copy) -Close
    $null = Wait-Until 'the reviewed SSH restore version can be compared against an older local copy' {
        (Text-In 'Local working-copy differences' "Removed line 2 $dot reviewed command") -and
            (Text-In 'Local working-copy differences' "Added line 2 $dot different newer edit") -and
            !(Text-In 'Local working-copy differences' 'old command')
    }
    Click-Work "Open local copy $other in VS Code"
    $null = Wait-Until 'the next local copy reopens independently' {
        (Read-CodeTrace) -ceq $other
    }
    if ([IO.File]::Exists($remote) -or [IO.File]::ReadAllText($wire) -cne $wireBefore) {
        throw 'Using a local working copy contacted the remote file'
    }

    $reviewedBytes = [IO.File]::ReadAllBytes($other)
    $originalDirectory = [IO.Path]::GetDirectoryName($remote)
    $serverRoot = [IO.Path]::GetDirectoryName($originalDirectory)
    $movedDirectory = Join-Path $serverRoot 'moved original'
    [IO.Directory]::Move($originalDirectory, $movedDirectory)
    $destination = Join-Path $serverRoot 'recovery destination'
    $null = [IO.Directory]::CreateDirectory($destination)
    $occupied = Join-Path $destination 'occupied-restore.sh'
    $restoredName = 'restored [' + [char]0x96ea + '].sh'
    $restored = Join-Path $destination $restoredName
    [IO.File]::WriteAllText($occupied, 'keep these remote bytes', $utf8)
    [IO.File]::WriteAllText($other, 'edited locally after review', $utf8)
    Click-Work ('Restore to SSH' + [char]0x2026)
    $value = [System.Windows.Automation.ValuePattern]::Pattern
    $null = Wait-Until 'restore initially offers the original directory' {
        $path = Find-Element 'Destination folder' ([System.Windows.Automation.ControlType]::Edit)
        $path -and $path.GetCurrentPattern($value).Current.Value -ceq '/shell directory'
    }
    Click-Work ('Browse folders' + [char]0x2026)
    $null = Wait-Until 'the folder picker reports the missing original directory' {
        Find-Element 'Destination browsing error'
    }
    Click-Work 'Server root'
    Click-Work 'Browse folder recovery destination'
    Click-Work 'Use this folder'
    $null = Wait-Until 'the selected folder is the restore destination' {
        $path = Find-Element 'Destination folder' ([System.Windows.Automation.ControlType]::Edit)
        $path -and $path.GetCurrentPattern($value).Current.Value -ceq '/recovery destination'
    }
    Click-Work 'Open restore draft'
    $field = Wait-Until 'the new SSH editor opens with the reviewed snapshot' {
        $text = Find-Element 'File text' ([System.Windows.Automation.ControlType]::Edit)
        $nameField = Find-Element 'New filename' ([System.Windows.Automation.ControlType]::Edit)
        if ($text -and $text.Current.IsEnabled -and $nameField) {
            $draft = $text.GetCurrentPattern($value).Current.Value.Replace("`r`n", "`n").Replace("`r", "`n")
            if ($draft -ceq "#!/bin/sh`ndifferent newer edit`nlast`n") { $nameField }
        }
    }
    if ([IO.File]::Exists($remote) -or [IO.File]::Exists($restored) -or
        [IO.File]::ReadAllText($wire) -cne $wireBefore) {
        throw 'Opening the restore editor wrote to the remote server'
    }
    $field.GetCurrentPattern($value).SetValue('occupied-restore.sh')
    Click-Work 'Create file'
    $null = Wait-Until 'an occupied remote destination is refused' {
        (Editor-Status) -like '*entry already exists*'
    }
    if ([IO.File]::ReadAllText($occupied) -cne 'keep these remote bytes') {
        throw 'Restore changed an existing destination'
    }
    $field = Find-Element 'New filename' ([System.Windows.Automation.ControlType]::Edit)
    $field.GetCurrentPattern($value).SetValue($restoredName)
    Click-Work 'Create file'
    $null = Wait-Until 'the reviewed draft is created under the new SSH name' {
        (Find-Element "Created $restoredName") -and [IO.File]::Exists($restored)
    }
    if ([IO.File]::Exists($remote) -or
        [Convert]::ToBase64String([IO.File]::ReadAllBytes($restored)) -cne [Convert]::ToBase64String($reviewedBytes) -or
        [IO.File]::ReadAllText($other) -cne 'edited locally after review') {
        throw 'Restore changed a source file or published bytes from after the review'
    }
    [IO.File]::WriteAllBytes($other, $reviewedBytes)
    [IO.Directory]::Move($movedDirectory, $originalDirectory)
    [IO.File]::WriteAllText($remote, "competing edit before recovery`n", $utf8)
    Invoke-SftpFolderAction ('Saved VS Code copies' + [char]0x2026)
    Select-SavedFile
    Select-WorkingCopy $copy -Stale
    Click-Work ('Merge copy' + [char]0x2026)
    $null = Wait-Until 'overlapping changes open the resolver for the saved copy' {
        (Find-Element 'Use draft' $button) -and !(Find-Element 'Upload reviewed changes' $button)
    }
    Click-Work 'Cancel merge'
    Browse-WorkingCopy $copy
    Click-Work 'Use remote'
    Click-Work 'Review resolved changes'
    $null = Wait-Until 'using the current remote version offers no upload' {
        $upload = Find-Element 'Upload reviewed changes' $button
        (Find-Element 'The merge leaves the current remote file unchanged.') -and $upload -and !$upload.Current.IsEnabled
    }
    if ([IO.File]::ReadAllText($remote) -cne "competing edit before recovery`n" -or
        [IO.File]::ReadAllText($copy) -cne "#!/bin/sh`nreviewed command`nlast`n") {
        throw 'Resolving the working copy modified one of the input files'
    }

    Click-Work 'Use in editor'
    Click-Work ('Discard draft' + [char]0x2026)
    Click-Work 'Discard draft'
    [IO.File]::WriteAllBytes($remote, $current)
    Open-EditorDrawer
    Open-RemoteEditor
    Click-Work ('Recover VS Code copy' + [char]0x2026)
    Select-WorkingCopy $other -Stale
    Select-WorkingCopy $copy -Stale
    Click-Work ('Merge copy' + [char]0x2026)
    $null = Wait-Until 'the older selected copy merges its own changes after restart' {
        (Editor-Status) -like 'Merged changes*' -and
        (Text-In 'Reviewed text differences' 'old command') -and
            (Text-In 'Reviewed text differences' 'reviewed command') -and
            !(Text-In 'Reviewed text differences' 'different newer edit') -and
            !(Text-In 'Reviewed text differences' 'latest remote ending')
    }
    [IO.File]::WriteAllText((Join-Path $State 'recovered-copy'), $copy, $utf8)
    if ([Convert]::ToBase64String([IO.File]::ReadAllBytes($remote)) -cne $current64) {
        throw 'Review wrote to the remote before the upload was approved'
    }

    Click-Work 'Close editor'
    Click-Work 'Resume draft'
    $null = Wait-Until 'resuming a dismissed merge restores the frozen review' {
        (Find-Element 'Upload reviewed changes' $button) -and
            (Text-In 'Reviewed text differences' 'reviewed command') -and
            !(Text-In 'Reviewed text differences' 'different newer edit')
    }
    Click-Work 'Use in editor'
    Click-Work ('Discard draft' + [char]0x2026)
    Click-Work 'Discard draft'
    Run-PaletteAfterDialog ('Find saved SFTP copies' + [char]0x2026)
    Review-Version
    $null = Wait-Until 'the working copy created offline is ready for SSH review' {
        Text-In 'Local working-copy differences' 'offline correction'
    }
    [IO.File]::WriteAllText($editedCopy, "unscreened local edit after choosing the snapshot`n", $utf8)
    Click-Work ('Review on SSH' + [char]0x2026)
    $null = Wait-Until 'the SSH review uses the selected snapshot and merges independent changes' {
        (Editor-Status) -like 'Merged changes*' -and
            (Text-In 'Reviewed text differences' "Added line 2 $dot offline correction") -and
            !(Text-In 'Reviewed text differences' 'unscreened') -and
            !(Text-In 'Reviewed text differences' 'latest remote ending')
    }
    if ([Convert]::ToBase64String([IO.File]::ReadAllBytes($remote)) -cne $current64) {
        throw 'Opening the selected SSH review modified the remote file'
    }

    [IO.File]::WriteAllBytes($remote, $refreshed)
    (Wait-CheckBox 'Keep deployed version' Off).Toggle()
    $null = Wait-CheckBox 'Keep deployed version' On
    Click-Work 'Upload reviewed changes'
    $null = Wait-Until 'the conflict is shown in the still-open review' {
        (Editor-Status) -like '*changed*' -and (Text-In 'Reviewed text differences' 'offline correction')
    }
    if ([Convert]::ToBase64String([IO.File]::ReadAllBytes($remote)) -cne $refreshed64) {
        throw 'The conflict check overwrote another edit'
    }
    if (Get-ChildItem -LiteralPath (Join-Path $env:W11TERM_DATA_DIR 'editor-work') -Filter 'deployed.json' -Recurse -File) {
        throw 'A rejected upload was marked deployed'
    }

    [IO.File]::WriteAllText($copy, "#!/bin/sh`nlater unscreened edit`nlast`n", $utf8)
    Invoke-Button (Wait-Until 'the refresh action for the open review' {
        $action = Find-Element ('Refresh and merge' + [char]0x2026)
        if ($action -and $action.Current.IsEnabled) { $action }
    })
    $null = Wait-Until 'the refreshed remote file is reviewed with the frozen draft' {
        (Editor-Status) -like 'Refreshed the remote file*' -and
            (Text-In 'Reviewed text differences' 'offline correction') -and
            !(Text-In 'Reviewed text differences' 'unscreened')
    }
    if ([Convert]::ToBase64String([IO.File]::ReadAllBytes($remote)) -cne $refreshed64) {
        throw 'Refreshing the review modified the remote file'
    }
    $wireBeforeSaveReview = [IO.File]::ReadAllText($wire)
    Invoke-Button (Wait-Until 'the local save action for the refreshed review' {
        $action = Find-Element 'Save review locally'
        if ($action -and $action.Current.IsEnabled) { $action }
    })
    $savedReview = Wait-NewWorkingCopy 'Saved reviewed copy to '
    $reviewedBytes = [IO.File]::ReadAllBytes($savedReview)
    $savedText = $utf8.GetString($reviewedBytes)
    $savedBytes = [Convert]::ToBase64String($reviewedBytes)
    $draftFolder = [IO.Path]::GetDirectoryName([IO.Path]::GetDirectoryName($savedReview))
    $savedOriginal = [Convert]::ToBase64String([IO.File]::ReadAllBytes((Join-Path $draftFolder 'original.txt')))
    if ($savedReview -ceq $editedCopy -or !$savedText.Contains('offline correction') -or
        !$savedText.Contains('newer remote ending') -or $savedText.Contains('unscreened') -or
        $savedOriginal -cne $refreshed64 -or
        [IO.File]::ReadAllText($wire) -cne $wireBeforeSaveReview -or
        [Convert]::ToBase64String([IO.File]::ReadAllBytes($remote)) -cne $refreshed64) {
        throw 'Saving the review must preserve its exact draft and current original on Windows without using SFTP'
    }
    Close-FixtureApp $app
    $app = $null
    $app = Start-EditorFixture 'gui-review-saved.log'
    $window = Wait-InteractiveFixtureWindow
    Wait-EditorConnection
    Run-Palette ('Find saved SFTP copies' + [char]0x2026)
    Open-LocalCopies
    Click-Work "Review local copy $savedReview"
    $null = Wait-Until 'the saved review is registered and compared to the captured SSH version after a restart' {
        (Text-In 'Local working-copy differences' 'offline correction') -and
            !(Text-In 'Local working-copy differences' 'newer remote ending')
    }
    Click-Work ('Review on SSH' + [char]0x2026)
    $null = Wait-Until 'the saved review is ready for approval against the unchanged remote file' {
        (Editor-Status) -like 'Reviewing the saved copy*' -and
            (Text-In 'Reviewed text differences' 'offline correction')
    }
    (Wait-CheckBox 'Keep deployed version' Off).Toggle()
    $null = Wait-CheckBox 'Keep deployed version' On
    Click-Work 'Upload reviewed changes'
    Wait-ReviewedUpload $savedBytes 'explicit upload commits the reviewed snapshot'
    $deployment = @(Get-ChildItem -LiteralPath (Join-Path $env:W11TERM_DATA_DIR 'editor-work') -Filter 'deployed.json' -Recurse -File)
    if ($deployment.Count -ne 1) {
        throw 'The successful upload did not create exactly one deployment receipt'
    }
    $deployedFolder = $deployment[0].DirectoryName
    $deployedWork = Join-Path (Join-Path $deployedFolder 'work') $name
    [IO.File]::WriteAllText($deployedWork, 'the mutable copy changed after the deployment', $utf8)
    Run-PaletteAfterDialog ('Find saved SFTP copies' + [char]0x2026)
    Select-NativeComboItem 'Saved copy view' 'Deployed versions' -Close
    $null = Wait-Until 'the acknowledged upload appears in the deployed versions view' {
        Find-Element "/shell directory/$name" $listItem
    }
    Click-Work ('Review version' + [char]0x2026)
    $null = Wait-Until 'the deployed version is reviewed from the local library' {
        (Text-In 'Local working-copy differences' "Added line 2 $dot offline correction") -and
            !(Text-In 'Local working-copy differences' 'the mutable copy changed')
    }
    Export-WorkingCopy $deployedWork (Join-Path $State 'deployed export.sh') -ExpectedBase64 $savedBytes
    Click-Work 'Back to local copies'
    Click-Work "Review local copy $savedReview"
    Select-NativeComboItem 'Compare against' 'Current SSH file' -Close
    $null = Wait-Until 'the current SSH snapshot identifies a distinct recorded deployment' {
        (Get-NativeTextLabels) -like 'Matching deployment *'
    }
    $matchDiff = Join-Path $State 'matching deployment.txt'
    $wireAtMatch = [IO.File]::ReadAllText($wire)
    Save-Comparison $matchDiff
    Wait-LocalExport $matchDiff 'Saved comparison to '
    if (![IO.File]::ReadAllText($matchDiff).Contains('Matching deployment: ')) {
        throw 'The live comparison export did not identify the matching deployment'
    }
    Click-Work 'Review matching deployment'
    $null = Wait-Until 'the matching deployment opens as the exact saved version' {
        (Find-CopyExportAction $deployedWork) -and (Text-In 'Local working-copy differences' 'offline correction')
    }
    if ([IO.File]::ReadAllText($wire) -cne $wireAtMatch) {
        throw 'Opening or exporting the matched deployment contacted SSH'
    }
    $writeCount = [regex]::Matches([IO.File]::ReadAllText($wire), '(?m)^WRITE ').Count
    Select-NativeComboItem 'Compare against' 'Current SSH file' -Close
    $null = Wait-Until 'the live comparison matches the protected deployment snapshot' {
        (Find-Element 'The current SSH file matches this saved version.') -and
            (@(Get-NativeTextLabels) -like 'Matching deployment *') -and
            !(Find-Element 'Review matching deployment' $button)
    }
    if ((Find-Element ('Review on SSH' + [char]0x2026) $button) -or (Find-Element 'Close editor' $button)) {
        throw 'The live comparison opened an editor or offered to apply the saved version'
    }
    $liveAfterDeploy = $savedText.Replace('newer remote ending', 'server ending after deployment')
    $liveAfterDeployBytes = $utf8.GetBytes($liveAfterDeploy)
    [IO.File]::WriteAllBytes($remote, $liveAfterDeployBytes)
    Click-Work 'Refresh SSH comparison'
    $liveDiff = 'Changes from saved version to current SSH file'
    $null = Wait-Until 'refresh shows only the later server-side change' {
        (Text-In $liveDiff "Removed line 3 $dot newer remote ending") -and
            (Text-In $liveDiff "Added line 3 $dot server ending after deployment") -and
            !(Text-In $liveDiff 'the mutable copy changed') -and !(Text-In $liveDiff 'offline correction') -and
            (Find-Element 'No recorded deployment matches this SSH snapshot.')
    }
    $missing = "$remote.unavailable"
    [IO.File]::Move($remote, $missing)
    try {
        Click-Work 'Refresh SSH comparison'
        $null = Wait-Until 'a failed SSH read keeps the previous live difference' {
            (@(Get-NativeTextLabels) -like 'Could not refresh the SSH comparison. The previous comparison is still shown.*') -and
                (Text-In $liveDiff 'server ending after deployment')
        }
    } finally {
        [IO.File]::Move($missing, $remote)
    }
    if ([Convert]::ToBase64String([IO.File]::ReadAllBytes($remote)) -cne [Convert]::ToBase64String($liveAfterDeployBytes) -or
        [regex]::Matches([IO.File]::ReadAllText($wire), '(?m)^WRITE ').Count -ne $writeCount) {
        throw 'Live comparison wrote to the SSH file'
    }
    $liveDiffPath = Join-Path $State 'live comparison.txt'
    $wireBeforeExport = [IO.File]::ReadAllText($wire)
    [IO.File]::WriteAllBytes($remote, $reviewedBytes)
    Save-Comparison $liveDiffPath
    Wait-LocalExport $liveDiffPath 'Saved comparison to '
    $report = [IO.File]::ReadAllText($liveDiffPath)
    $zone = Get-Content -LiteralPath $liveDiffPath -Stream Zone.Identifier -Raw
    if (!$report.Contains('Added lines: "SSH file captured for the comparison"') -or
        !$report.Contains("Removed line 3 $dot newer remote ending") -or
        !$report.Contains("Added line 3 $dot server ending after deployment") -or
        !$zone.Contains('ZoneId=3') -or [IO.File]::ReadAllText($wire) -cne $wireBeforeExport -or
        [Convert]::ToBase64String([IO.File]::ReadAllBytes($remote)) -cne $savedBytes) {
        throw 'Live export should use the displayed snapshots and write only a marked Windows report'
    }
    Click-Work 'Save SSH snapshot'
    $captured = Wait-NewWorkingCopy 'Saved SSH snapshot to '
    $captureFolder = [IO.Path]::GetDirectoryName([IO.Path]::GetDirectoryName($captured))
    $captureBytes = [Convert]::ToBase64String($liveAfterDeployBytes)
    if ([Convert]::ToBase64String([IO.File]::ReadAllBytes($captured)) -cne $captureBytes -or
        [Convert]::ToBase64String([IO.File]::ReadAllBytes((Join-Path $captureFolder 'original.txt'))) -cne $captureBytes -or
        [IO.File]::Exists((Join-Path $captureFolder 'deployed.json')) -or
        [IO.File]::ReadAllText($wire) -cne $wireBeforeExport -or
        [Convert]::ToBase64String([IO.File]::ReadAllBytes($remote)) -cne $savedBytes) {
        throw 'Saving the SSH snapshot should keep the last captured bytes as an ordinary local version'
    }
    Click-Work 'Back to local copies'
    Click-Work 'Back to saved files'
    Click-Work ('Review version' + [char]0x2026)
    $null = Wait-Until 'returning to the saved original restores the deployment review' {
        Text-In 'Local working-copy differences' "Added line 2 $dot offline correction"
    }
    $wireBeforeRollback = [IO.File]::ReadAllText($wire)
    Click-VersionAction 'Create rollback version'
    $rollback = Wait-NewWorkingCopy 'Saved rollback copy to '
    $rollbackOriginal = Join-Path ([IO.Path]::GetDirectoryName([IO.Path]::GetDirectoryName($rollback))) 'original.txt'
    if ($rollback -ceq $deployedWork -or
        [IO.File]::ReadAllText($deployedWork) -cne 'the mutable copy changed after the deployment' -or
        [Convert]::ToBase64String([IO.File]::ReadAllBytes($rollback)) -cne $refreshed64 -or
        [Convert]::ToBase64String([IO.File]::ReadAllBytes($rollbackOriginal)) -cne $savedBytes -or
        [Convert]::ToBase64String([IO.File]::ReadAllBytes($remote)) -cne $savedBytes -or
        [IO.File]::ReadAllText($wire) -cne $wireBeforeRollback) {
        throw 'A rollback must register the reversed review locally without writing either source or SSH'
    }
    $null = Wait-Until 'the rollback reverses the exact reviewed change' {
        (Text-In 'Local working-copy differences' "Removed line 2 $dot offline correction") -and
            (Text-In 'Local working-copy differences' "Added line 2 $dot old command")
    }
    Click-Work 'Back to local copies'
    Click-Work "Review local copy $rollback"
    $null = Wait-Until 'the reopened rollback identifies the saved baseline' {
        $picker = Find-Element 'Compare against' ([System.Windows.Automation.ControlType]::ComboBox)
        if (!$picker) { return }
        $selection = $picker.GetCurrentPattern(
            [System.Windows.Automation.SelectionPattern]::Pattern).Current.GetSelection()
        $selection -and $selection.Current.Name -ceq 'Version to roll back'
    }
    [IO.File]::WriteAllBytes($remote, $liveAfterDeployBytes)
    Click-Work ('Review on SSH' + [char]0x2026)
    $null = Wait-Until 'SSH rollback review preserves an independent change after deployment' {
        (Editor-Status) -like 'Merged changes*' -and
            (Text-In 'Reviewed text differences' "Removed line 2 $dot offline correction") -and
            (Text-In 'Reviewed text differences' "Added line 2 $dot old command") -and
            !(Text-In 'Reviewed text differences' 'server ending after deployment')
    }
    if ([Convert]::ToBase64String([IO.File]::ReadAllBytes($remote)) -cne
        [Convert]::ToBase64String($liveAfterDeployBytes)) {
        throw 'Reviewing the rollback modified the remote file'
    }
    $expectedRollback = $liveAfterDeploy.Replace('offline correction', 'old command')
    Click-Work 'Upload reviewed changes'
    Wait-ReviewedUpload ([Convert]::ToBase64String($utf8.GetBytes($expectedRollback))) `
        'the approved rollback reverses the deployment and keeps the newer remote edit'

    Run-PaletteAfterDialog ('Find saved SFTP copies' + [char]0x2026)
    Review-Version
    Click-VersionAction 'Archive version'
    $null = Wait-Until 'the version is archived for deletion' {
        Find-Element 'Version archived. Find it under Archived versions.'
    }
    Review-Version Archived
    $siblingBeforeDeletion = [Convert]::ToBase64String([IO.File]::ReadAllBytes($savedReview))
    $wireBeforeDeletion = [IO.File]::ReadAllText($wire)
    Click-VersionAction ('Delete archived version' + [char]0x2026)
    Click-Work 'Delete archived version'
    $null = Wait-Until 'deletion removes the selected version from archived results' {
        (Find-Element 'Archived version deleted.') -and (Find-Element 'No matching archived versions.')
    }
    if ((Test-Path -LiteralPath $archivedDraft.FullName) -or (Test-Path -LiteralPath $archivedMarker)) {
        throw 'Deleting the archived version left its draft folder or index entry on disk'
    }
    if ([Convert]::ToBase64String([IO.File]::ReadAllBytes($savedReview)) -cne $siblingBeforeDeletion) {
        throw 'Deleting one archived version changed a sibling version of the same SSH file'
    }
    if ([IO.File]::ReadAllText($wire) -cne $wireBeforeDeletion) {
        throw 'Deleting the archived version used SFTP'
    }
} catch {
    $details = foreach ($log in 'gui.log','gui-offline.log','gui-restarted.log','gui-review-saved.log','data/startup.log') {
        $path = Join-Path $State $log
        if (Test-Path -LiteralPath $path) {
            "$log"
            Get-Content -LiteralPath $path -Tail 16
        }
    }
    throw "$($_.Exception.Message)$([char]10)$($_.ScriptStackTrace)$([char]10)$($details -join [char]10)"
} finally {
    if ($app) { Close-FixtureApp $app }
}
