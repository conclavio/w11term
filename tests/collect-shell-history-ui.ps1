param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/analysis.ps1')
$edit = [System.Windows.Automation.ControlType]::Edit
$value = [System.Windows.Automation.ValuePattern]::Pattern
$env:W11TERM_OPENROUTER_FIXTURE_PORT = [IO.File]::ReadAllText((Join-Path $State 'port'))
$env:W11TERM_UI_SMOKE = '1'
$env:W11TERM_WORD_SELECTION_SMOKE = $State
$providerKey = 'sk-or-v1-w11term-fixture'
$preview = 'OpenRouter request preview'
$send = 'Send reviewed request'
$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh','--cols','120','--rows','30') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-AnalysisWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $pane = (Sessions | Where-Object label -eq 'palette-ssh').id
    Wait-Focus $pane
    Wait-Text $pane 'shell-history-ready'
    # Point at the older of two visible commands, then go back to the same pane.
    $request = Join-Path $State 'middle-click'
    [IO.File]::WriteAllText("$request.tmp", 'baseline reading 412')
    [IO.File]::Move("$request.tmp", $request)
    $null = Wait-Until 'middle-click selects the older visible command directly' {
        !(Test-Path -LiteralPath $request) -and
            (Find-Element ("Selected, check-before --private-alpha " + [char]0xb7 + " exit 7") $button)
    }
    Click 'Return to pane'
    Wait-Focus $pane
    Run-Palette 'Explain visible pane with OpenRouter' -Enter
    $null = Wait-Until 'the pane preview includes the unedited reading' {
        (Read-AnalysisField $preview).Contains('baseline reading 412')
    }
    Set-Field $preview 'Reviewed pane excerpt'
    Set-Field 'Question or context (optional)' 'What changed on retry?'
    Set-MaskedKey
    Click 'Save OpenRouter key'
    $null = Wait-Until 'saved fixture key' { Find-Element 'OpenRouter API key saved' }
    Set-Field 'OpenRouter model ID' 'fixture/model'

    Click 'Collect shell output'
    $null = Wait-Until 'empty selection cannot be added' {
        $add = Find-Element 'Add to scratchpad' $button
        $add -and !$add.Current.IsEnabled -and (Find-Element 'Cancel' $button)
    }
    Set-Field 'Search shell commands' 'chkaftr'
    $null = Wait-Until 'the abbreviated search matches only the retry' {
        (Find-Element 'Collect shell command 1') -and !(Find-Element 'Collect shell command 2')
    }
    (Wait-CheckBox 'Collect shell command 1' Off).Toggle()
    $null = Wait-CheckBox 'Collect shell command 1' On
    Set-Field 'Search shell commands' ''
    (Wait-CheckBox 'Failed only' Off).Toggle()
    $null = Wait-Until 'failed filter hides the selected successful retry' {
        (Find-Element 'Collect shell command 2') -and !(Find-Element 'Collect shell command 1') -and
            ((Get-NativeTextLabels) -join ' ').Contains('1 hidden')
    }
    (Wait-CheckBox 'Collect shell command 2' Off).Toggle()
    $null = Wait-CheckBox 'Collect shell command 2' On
    $null = Wait-CheckBox 'Include command lines' Off
    Click 'Add to scratchpad'
    $null = Wait-Until 'both results are local and no evidence is attached' {
        (Find-Element 'View result' $button) -and (Find-Element '2 results') -and
            !(Find-Element 'Scratchpad results' $edit) -and !(Find-Element $send $button)
    }
    Invoke-Button (Get-ScrollableMenuAction 'Select scratchpad results' 'Select failed results')
    $null = Wait-CheckBox 'Include scratchpad result 1' On
    $null = Wait-CheckBox 'Include scratchpad result 2' Off
    Invoke-Button (Get-ScrollableMenuAction 'Select scratchpad results' 'Clear selection')
    $null = Wait-CheckBox 'Include scratchpad result 1' Off
    $null = Wait-CheckBox 'Include scratchpad result 2' Off
    Invoke-Button (Get-ScrollableMenuAction 'Select scratchpad results' 'Select finished results')
    $nameField = 'Local name for scratchpad result 1'
    $localName = 'Confidential preflight sample'
    foreach ($n in 1..2) {
        $null = Wait-CheckBox "Include scratchpad result $n" On
        Click "Edit scratchpad result $n"
        $row = Read-AnalysisField "Scratchpad result $n"
        $reading = if ($n -eq 1) { 'baseline reading 412' } else { 'retry reading 208' }
        $status = if ($n -eq 1) { 'exit 7' } else { 'exit 0' }
        if (!$row.Contains($reading) -or !$row.Contains($status) -or
            $row -match 'private-|check-before|check-after|shell-history-ready' -or
            (Find-Element "Review scratchpad check $n again" $button)) {
            throw "Unexpected shell output or replay action for result $n"
        }
        if ($n -eq 1) {
            Set-Field $nameField $localName
            $edited = $row.Replace($reading, "$reading checked")
            Set-Field 'Scratchpad result 1' $edited
            Click 'Edit scratchpad result 1'
            $null = Wait-Until 'collapsed result shows the local name and original exit status' {
                !(Find-Element $nameField $edit) -and ((Get-NativeTextLabels) -like "*$localName*exit 7*")
            }
            Click 'Edit scratchpad result 1'
            $null = Wait-Until 'the local name and edited output survive reopening' {
                (Read-AnalysisField $nameField) -ceq $localName -and
                    (Read-AnalysisField 'Scratchpad result 1') -ceq $edited
            }
        }
    }
    Click 'Include scratchpad results'
    $copy = Read-AnalysisField 'Scratchpad results'
    if ($copy.Contains($localName) -or !$copy.Contains('baseline reading 412 checked')) {
        throw 'The attachment must include the edited reading without its local name'
    }
    $masked = $copy.Replace('baseline reading 412', 'baseline reading [masked]')
    Set-Field 'Scratchpad results' $masked
    Invoke-Button (Get-ScrollableMenuAction 'Select scratchpad results' 'Clear selection')
    $null = Wait-CheckBox 'Include scratchpad result 1' Off
    $null = Wait-CheckBox 'Include scratchpad result 2' Off
    if ((Read-AnalysisField 'Scratchpad results') -cne $masked) {
        throw 'Changing the local selection replaced the already edited attachment'
    }
    Click 'Review OpenRouter request'
    $null = Wait-Until 'review contains both readings with the edit applied' {
        $labels = (Get-NativeTextLabels) -join ' '
        $labels.Contains('baseline reading [masked] checked') -and $labels.Contains('retry reading 208') -and
            (Find-Element $send $button)
    }
    [IO.File]::WriteAllText((Join-Path $State 'approved-0'), 'yes')
    Click $send
    $null = Wait-Until 'the provider received just the reviewed question' { Find-Element 'Readings compared' }

    # Find one older reading from the full history UI, without retyping a search
    # or treating any OSC-reported command as an executable draft.
    $null = Control @('focus-pane','--pane',"$pane")
    Wait-Focus $pane
    Run-Palette 'Command history' -Enter
    $dot = ' ' + [char]0xb7 + ' '
    $original = "check-before --private-alpha${dot}exit 7"
    $collect = 'Collect output in SSH scratchpad'
    Click $original
    $null = Wait-Until 'the older failed command is selected' { Find-Element "Selected, $original" $button }
    Click $collect
    $null = Wait-CheckBox 'Collect shell command 2' On
    $null = Wait-CheckBox 'Collect shell command 1' Off
    $null = Wait-CheckBox 'Include command lines' Off
    $null = Wait-Until 'the selected older capture appears first for local review' {
        $first = Find-Element 'Collect shell command 2'
        $second = Find-Element 'Collect shell command 1'
        $first -and $second -and $first.Current.BoundingRectangle.Top -lt $second.Current.BoundingRectangle.Top -and
            !(Find-Element 'Scratchpad command' $edit) -and !(Find-Element $send $button)
    }
    Click 'Cancel'
    Click 'Go back in active view'
    $null = Wait-Until 'cancel returns to the original selection' { Find-Element "Selected, $original" $button }
    Click $collect
    $null = Wait-CheckBox 'Collect shell command 2' On
    Click 'Add to scratchpad'
    Click 'Edit scratchpad result 1'
    $row = Read-AnalysisField 'Scratchpad result 1'
    if (!$row.Contains('baseline reading 412') -or !$row.Contains('exit 7') -or
        $row -match 'retry reading|check-before|private-|checked' -or
        (Find-Element 'Edit scratchpad result 2' $button) -or (Find-Element 'Review scratchpad check 1 again' $button) -or
        (Find-Element 'Scratchpad results' $edit) -or (Find-Element $send $button)) {
        throw 'The history shortcut must import only the original selected output and status'
    }
    $scrubbed = $row.Replace('baseline reading 412', 'masked measurement')
    Set-Field 'Scratchpad result 1' $scrubbed
    Set-Field 'Local name for scratchpad result 1' 'Reviewed baseline'
    (Wait-CheckBox 'Include scratchpad result 1' On).Toggle()
    $null = Wait-CheckBox 'Include scratchpad result 1' Off
    Click 'Edit scratchpad result 1'
    $null = Wait-Until 'the edited copy is collapsed' { !(Find-Element 'Scratchpad result 1' $edit) }
    Click 'Go back in active view'
    $null = Wait-Until 'the command stays selected after collection' { Find-Element "Selected, $original" $button }
    $revisit = 'View collected output in SSH scratchpad'
    Click $revisit
    $null = Wait-Until 'history reveals the same local copy without importing again' {
        (Find-Element 'Scratchpad result 1' $edit -Visible) -and
            (Read-AnalysisField 'Scratchpad result 1') -ceq $scrubbed -and
            (Read-AnalysisField 'Local name for scratchpad result 1') -ceq 'Reviewed baseline' -and
            !(Find-Element 'Add to scratchpad' $button) -and !(Find-Element 'Edit scratchpad result 2' $button)
    }
    $null = Wait-CheckBox 'Include scratchpad result 1' Off
    Click 'View original output for scratchpad result 1'
    $null = Wait-Until 'the retained capture is displayed separately from the scrubbed result' {
        (Find-Element 'baseline reading 412') -and
            (Find-Element "Original output${dot}Pane $pane${dot}exit 7${dot}Read only") -and
            (Read-AnalysisField 'Scratchpad result 1') -ceq $scrubbed -and
            !(Find-Element 'Review scratchpad check 1 again' $button)
    }
    Click 'Go back in active view'
    $null = Wait-Until 'Back closes only the original and preserves the name and edit' {
        !(Find-Element 'baseline reading 412') -and
            (Read-AnalysisField 'Scratchpad result 1') -ceq $scrubbed -and
            (Read-AnalysisField 'Local name for scratchpad result 1') -ceq 'Reviewed baseline'
    }
    $null = Wait-CheckBox 'Include scratchpad result 1' Off
    Click 'Remove scratchpad result 1'
    $null = Wait-Until 'the result was removed' { !(Find-Element 'Edit scratchpad result 1' $button) }
    Click 'Go back in active view'
    $null = Wait-Until 'removal restores the collection action' {
        (Find-Element $collect $button) -and !(Find-Element $revisit $button)
    }
} finally { Close-FixtureApp $app }
