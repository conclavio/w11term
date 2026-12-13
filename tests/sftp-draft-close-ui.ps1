param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
$keymap.shortcuts.find_unsaved_drafts = 'F13'
[IO.File]::WriteAllText($env:W11TERM_SETTINGS_PATH, ($keymap | ConvertTo-Json))

function Request-FixtureClose {
    $app.Refresh()
    if ($app.MainWindowHandle -ne $window -or
        ![FixtureMessages]::PostMessage($window, 0x10, [UIntPtr]::Zero, [IntPtr]::Zero)) {
        throw 'Could not send WM_CLOSE to the fixture window'
    }
    Wait-Until 'window confirmation for the hidden SFTP draft' {
        Find-Element 'Discard and close' $button -Visible
    }
}

function Wait-Filename {
    $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
    $byId = [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::AutomationIdProperty, 'sftp-editor-filename')
    Wait-Until 'new file name editor' {
        $field = $root.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $byId)
        if ($field -and $field.Current.IsEnabled) {
            $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern)
        }
    }
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh','--cols','145','--rows','36') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    # Keep the process handle open for the Windows PowerShell exit-code check.
    $null = $app.Handle
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $ssh = @(Sessions)[0]
    Wait-Text $ssh.id 'src/trace.rs'
    $findDrafts = 'Find unsaved drafts' + [char]0x2026
    Run-Palette "$findDrafts    F13"
    $null = Wait-PickerEditor 'Search unsaved drafts' 'open an empty draft finder'
    $null = Wait-Until 'window has no pending work' { Find-Element 'No unsaved drafts in this window' }
    Press-Key 27
    $null = Wait-Until 'dismiss the empty finder' { !(Find-Element 'No unsaved drafts in this window') }
    Wait-Focus $ssh.id
    Run-Palette 'Pin tab'
    $null = Wait-Until 'pinned SSH tab' { Find-Element 'Pinned: palette-ssh' ([System.Windows.Automation.ControlType]::TabItem) }
    Run-Palette 'Open files here'
    Invoke-SftpFolderAction ('New text file' + [char]0x2026)
    (Wait-Filename).SetValue('still-editing.txt')
    Invoke-Button (Wait-Until 'stash file' { Find-Element 'Close editor' $button })
    Run-PaletteAfterDialog 'SFTP files'
    $null = Wait-Until 'drawer closed' { !(Find-Element 'Resume draft' $button) }
    $local = (Control @('open','--profile','Palette PowerShell','--activate')).pane
    Wait-Focus $local
    $field = Open-Palette 'hidden SFTP draft'
    $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('still-editing.txt')
    $sep = ' ' + [char]0xb7 + ' '
    Invoke-PaletteResult ("Resume SFTP draft" + $sep + 'still-editing.txt' + $sep + 'palette-ssh' + $sep + "pane $($ssh.id)") -Enter
    Wait-Focus $ssh.id
    if ((Wait-Filename).Current.Value -cne 'still-editing.txt') { throw 'Palette selected the wrong draft' }
    Invoke-Button (Wait-Until 'stash resumed file' { Find-Element 'Close editor' $button })
    Run-PaletteAfterDialog 'SFTP files'
    $null = Wait-Until 'drawer closed after palette resume' { !(Find-Element 'Resume draft' $button) }
    $null = Control @('focus-pane','--pane',"$local")
    Wait-Focus $local
    $null = Request-FixtureClose
    Invoke-Button (Wait-Until 'cancel window close' { Find-Element 'Cancel' $button -Visible })
    $null = Wait-Until 'window still open' { !(Find-Element 'Discard and close' $button) }
    Wait-Focus $local
    # Wait for the modal to finish closing and resume from a non-terminal tab.
    Run-PaletteAfterDialog 'Settings'
    $null = Wait-Until 'Settings selected' { Find-Element 'Settings' ([System.Windows.Automation.ControlType]::TabItem) }
    $null = Request-FixtureClose
    Invoke-Button (Wait-Until 'resume the pinned draft from the close dialog' { Find-Element 'Resume draft' $button -Visible })
    Wait-Focus $ssh.id
    if ((Wait-Filename).Current.Value -cne 'still-editing.txt') { throw 'Window close lost the draft' }
    Invoke-Button (Wait-Until 'stash again' { Find-Element 'Close editor' $button })
    Run-PaletteAfterDialog 'SFTP files'
    $null = Wait-Until 'file drawer closed again' { !(Find-Element 'Resume draft' $button) }

    # Same profile and independent editor serials. Choose the correct pane.
    $second = (Control @('open','--profile','palette-ssh','--activate')).pane
    Wait-Focus $second
    Wait-Text $second 'src/trace.rs'
    Run-Palette 'Open files here'
    Invoke-SftpFolderAction ('New text file' + [char]0x2026)
    (Wait-Filename).SetValue('second.txt')
    Invoke-Button (Wait-Until 'stash second file' { Find-Element 'Close editor' $button })
    Run-PaletteAfterDialog 'SFTP files'
    $null = Wait-Until 'second drawer closed' { !(Find-Element 'Resume draft' $button) }
    $null = Control @('focus-pane','--pane',"$local")
    Wait-Focus $local
    $firstRow = "Resume SFTP draft" + $sep + 'still-editing.txt' + $sep + 'palette-ssh' + $sep + "pane $($ssh.id)"
    $secondRow = "Resume SFTP draft" + $sep + 'second.txt' + $sep + 'palette-ssh' + $sep + "pane $second"
    foreach ($cancel in $true, $false) {
        $null = Request-FixtureClose
        Invoke-Button (Wait-Until 'choose which draft to resume' { Find-Element 'Find drafts' $button -Visible })
        $field = Wait-PickerEditor 'Search unsaved drafts' 'review the closing editors'
        $null = Wait-Until 'both pending files' { (Find-Element $firstRow $button) -and (Find-Element $secondRow $button) }
        if ($cancel) {
            Press-Key 27
            $null = Wait-Until 'draft search cancelled' { !(Find-Element $firstRow $button) }
            Wait-Focus $local
        } else {
            $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('second.txt')
            $null = Wait-Until 'filtered to the second file' { !(Find-Element $firstRow $button) }
            Invoke-PaletteResult $secondRow -Enter
            Wait-Focus $second
            if ((Wait-Filename).Current.Value -cne 'second.txt') { throw 'Wrong editor after draft search' }
        }
    }
    Invoke-Button (Wait-Until 'stash second file again' { Find-Element 'Close editor' $button })
    Run-PaletteAfterDialog 'SFTP files'
    $null = Wait-Until 'second drawer closed again' { !(Find-Element 'Resume draft' $button) }
    Run-Palette ('Quick connect' + [char]0x2026)
    $edit = [System.Windows.Automation.ControlType]::Edit
    $address = Wait-Until 'new Quick Connect form' { Find-Element 'SSH destination' $edit }
    $partial = 'ssh -J unfinished@'
    $address.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue($partial)
    $null = Control @('focus-pane','--pane',"$local")
    Wait-Focus $local
    Press-Key 0x7c # F13 from a terminal
    $field = Wait-PickerEditor 'Search unsaved drafts' 'find forms and files from PowerShell'
    $quickRow = 'Resume Quick Connect' + $sep + 'tab 5'
    $null = Wait-Until 'one form and two files available' {
        (Find-Element $quickRow $button) -and (Find-Element $firstRow $button) -and (Find-Element $secondRow $button)
    }
    $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('unfinished@')
    $null = Wait-Until 'a pending command is not searchable by its contents' { Find-Element 'No matching unsaved drafts' }
    Press-Key 27
    $null = Wait-Until 'draft search escaped' { !(Find-Element 'Search unsaved drafts' $edit) }
    Wait-Focus $local
    $null = Request-FixtureClose
    Invoke-Button (Wait-Until 'find pending forms and files' { Find-Element 'Find drafts' $button -Visible })
    $field = Wait-PickerEditor 'Search unsaved drafts' 'reviewing files and Quick Connect'
    $null = Wait-Until 'both files survive alongside the draft form' { (Find-Element $firstRow $button) -and (Find-Element $secondRow $button) }
    $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('Quick Connect')
    Invoke-PaletteResult ('Resume Quick Connect' + $sep + 'tab 5') -Enter
    $address = Wait-Until 'recovered Quick Connect form' { Find-Element 'SSH destination' $edit }
    if ($address.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value -cne $partial) {
        throw 'Mixed close review lost the unfinished command'
    }
    Press-Key 0x7c # F13 from the Quick Connect form
    $field = Wait-PickerEditor 'Search unsaved drafts' 'return to draft search from a form'
    $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('Quick Connect')
    Invoke-PaletteResult $quickRow -Enter
    $null = Wait-Until 'the shortcut returns to the same form without submitting it' {
        $address = Find-Element 'SSH destination' $edit
        $address -and !(Find-Element 'Search unsaved drafts' $edit) -and
            $address.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value -ceq $partial
    }
    Invoke-Button (Wait-Until 'explicitly cancel Quick Connect' { Find-Element 'Cancel' $button })
    $null = Wait-Until 'explicit Cancel dismissed Quick Connect' { !(Find-Element 'SSH destination' $edit) }
    Invoke-Button (Request-FixtureClose)
    if (!$app.WaitForExit(10000)) { throw 'Confirmed window close did not exit' }
    if ($app.ExitCode -ne 0) { throw "Confirmed window close exited with code [$($app.ExitCode)]" }
} finally {
    Close-FixtureApp $app
}
