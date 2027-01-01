param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
$keymap.shortcuts.compose_command = 'F13'
[IO.File]::WriteAllText($env:W11TERM_SETTINGS_PATH, ($keymap | ConvertTo-Json))
$edit = [System.Windows.Automation.ControlType]::Edit
$value = [System.Windows.Automation.ValuePattern]::Pattern
$secret = 'private-draft-5891'
$line = "  printf '%s'  '$secret'  "

function Click([string]$Name) {
    Invoke-Button (Wait-Until "enabled $Name" {
        $item = Find-Element $Name $button -Visible
        if ($item -and $item.Current.IsEnabled) { $item }
    })
}
function Hide-Draft {
    $null = Press-FocusedKey 27
    $null = Wait-Until 'draft editor dismissed' { !(Find-Element 'Command draft' $edit) }
    Wait-Focus $remote
}
function Check-Review([switch]$WithFile) {
    $null = Wait-Until 'close review counts the hidden command without displaying it' {
        $labels = (Get-NativeTextLabels) -join ' '
        (Find-Element 'Discard and close' $button -Visible) -and $labels.Contains('1 unsaved command draft') -and
            (!$WithFile -or $labels.Contains('1 unsaved SFTP draft'))
    }
    if (((Get-NativeTextLabels) -join ' ').Contains($secret)) { throw 'Close review exposed the command' }
}
function Check-Resume {
    $field = Wait-PickerEditor 'Command draft' 'resume command in the original SSH pane'
    Wait-Focus $remote
    if ($field.GetCurrentPattern($value).Current.Value -cne $line) { throw 'Resume changed the command draft' }
    Hide-Draft
}

$launch = @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh','--cols','145','--rows','36')
$app = Start-Process -FilePath $Gui -ArgumentList $launch -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $remote = @(Sessions)[0].id
    Wait-Text $remote 'src/trace.rs'
    Press-Key 0x7c
    $field = Wait-PickerEditor 'Command draft' 'compose on SSH'
    $field.GetCurrentPattern($value).SetValue($line)
    Hide-Draft
    Run-Palette 'Split right with Palette PowerShell'
    $local = Wait-Until 'neighboring PowerShell' { (Sessions | Where-Object label -eq 'Palette PowerShell').id }
    Wait-Focus $local
    $refused = & $Cli --pid $app.Id close-pane --pane "$remote" | ConvertFrom-Json
    if ($LASTEXITCODE -eq 0 -or $refused.ok -or $refused.error -notlike '*command draft*' -or
            $refused.error.Contains($secret)) {
        throw 'Control close-pane did not protect the hidden command'
    }
    Run-Palette 'Close tab    F10'
    Check-Review
    Click 'Cancel'
    $null = Wait-Until 'cancel leaves both panes open' { !(Find-Element 'Discard and close' $button) -and @(Sessions).Count -eq 2 }
    Wait-Focus $local
    Run-PaletteAfterDialog 'Close tab    F10'
    Check-Review
    Click 'Resume draft'
    Check-Resume

    # The same SSH pane can own both an unsaved file and an unsent command.
    Run-Palette 'Open files here'
    Invoke-SftpFolderAction ('New text file' + [char]0x2026)
    $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
    $byId = [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::AutomationIdProperty, 'sftp-editor-filename')
    $filename = Wait-Until 'new file name' {
        $field = $root.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $byId)
        if ($field -and $field.Current.IsEnabled) { $field.GetCurrentPattern($value) }
    }
    $filename.SetValue('pending.txt')
    Click 'Close editor'
    Run-PaletteAfterDialog 'SFTP files'
    $null = Wait-Until 'drawer with retained draft closed' { !(Find-Element 'Resume draft' $button) }
    $app.Refresh()
    if ($app.MainWindowHandle -ne $window -or
        ![FixtureMessages]::PostMessage($window, 0x10, [UIntPtr]::Zero, [IntPtr]::Zero)) {
        throw 'Could not request window close'
    }
    Check-Review -WithFile
    Click 'Find drafts'
    $field = Wait-PickerEditor 'Search unsaved drafts' 'review both drafts from the window close'
    $sep = ' ' + [char]0xb7 + ' '
    $command = "Resume command draft${sep}palette-ssh${sep}pane $remote"
    $file = "Resume SFTP draft${sep}pending.txt${sep}palette-ssh${sep}pane $remote"
    $null = Wait-Until 'both drafts listed separately' { (Find-Element $command $button) -and (Find-Element $file $button) }
    $field.GetCurrentPattern($value).SetValue($secret)
    $null = Wait-Until 'draft contents excluded from search' { Find-Element 'No matching unsaved drafts' }
    $field.GetCurrentPattern($value).SetValue('command draft')
    Invoke-PaletteResult $command -Enter
    Check-Resume

    Run-Palette 'Close pane    Ctrl+Alt+Shift+W'
    Check-Review -WithFile
    Click 'Discard and close'
    Wait-Focus $local
    if (@(Sessions).Count -ne 1) { throw 'Explicit discard did not close only the SSH split' }
} finally {
    Close-FixtureApp $app
}
