param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/analysis.ps1')
$edit = [System.Windows.Automation.ControlType]::Edit
$value = [System.Windows.Automation.ValuePattern]::Pattern
$dot = ' ' + [char]0xb7 + ' '

function Wait-ChildList {
    $null = Wait-Until 'PID 124 alone in the original filtered list' {
        $field = Find-Element 'Filter processes' $edit
        $field -and $field.GetCurrentPattern($value).Current.Value -ceq '124' -and
            (Find-Element '1 of 28 processes') -and (Find-Element 'Inspect PID 124' $button) -and
            !(Find-Element 'Inspect PID 222' $button) -and !(Find-Element 'Inspect PID 42' $button)
    }
}

function Wait-FilteredArguments {
    $null = Wait-Until 'the child keeps its own argument filter' {
        $field = Find-Element 'Filter command arguments' $edit
        $field -and $field.GetCurrentPattern($value).Current.Value -ceq '#2' -and
            (Find-Element 'Copy argument 2' $button) -and !(Find-Element 'Copy argument 0' $button)
    }
}

function Wait-ParentPage {
    $null = Wait-Until 'the parent keeps its second argument page' {
        (Find-Element 'Page 2 of 2') -and (Find-Element 'Copy argument 8' $button) -and
            !(Find-Element 'Copy argument 0' $button)
    }
}

function Wait-ProcessDetails([string]$Title, [string]$Back, [string]$Parent) {
    $null = Wait-Until "loaded $Title with '$Back'" {
        (Find-Element $Title) -and (Find-Element $Back $button) -and
            (Find-Element 'Inspect process I/O' $button) -and
            (!$Parent -or (Find-Element $Parent $button))
    }
    if (!$Parent) {
        $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
        $buttons = [System.Windows.Automation.PropertyCondition]::new(
            [System.Windows.Automation.AutomationElement]::ControlTypeProperty, $button)
        foreach ($element in $root.FindAll([System.Windows.Automation.TreeScope]::Descendants, $buttons)) {
            if ($element.Current.Name -like 'Inspect parent PID *') { throw 'PID 42 has no sampled parent' }
        }
    }
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh','--cols','140','--rows','24') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $first = (Control @('list')).sessions[0].id
    $generation = (Control @('wait-ssh-connected','--pane',"$first",'--timeout','15')).connection_generation
    Invoke-NativeMenuAction 'Tab menu' 'SSH Health'
    Click 'Processes'
    $null = Wait-Until 'the complete process sample' { Find-Element '28 of 28 processes' }
    Set-Field 'Filter processes' '124'
    Wait-ChildList
    Click 'Inspect PID 124'
    Wait-ProcessDetails "Late audit task$($dot)PID 124" 'Back to processes' 'Inspect parent PID 222'
    Set-Field 'Filter command arguments' '#2'
    Wait-FilteredArguments
    Click 'Review process checks in SSH scratchpad'
    $null = Wait-Until 'two reviewed checks for the inspected PID and start tick' {
        $status = Read-AnalysisField 'Scratchpad command'
        $io = Read-AnalysisField 'Scratchpad command 2'
        foreach ($command in @($status, $io)) {
            if (!$command.Contains('cd /proc/124') -or !$command.Contains('[ "${20}" = "15" ]') -or
                $command.Contains('worker') -or $command.Contains('--label')) { return $false }
        }
        $status.Contains('VmRSS') -and $io.Contains('sleep 1') -and (Find-Element 'Run 2 together' $button)
    }
    $peerRoot = [IO.File]::ReadAllText((Join-Path $State 'process-check-peer'))
    [IO.File]::WriteAllText((Join-Path $peerRoot 'approve-process-checks'), '')
    Click 'Run 2 together'
    $summaries = 'Include local summaries only'
    Click $summaries
    $null = Wait-Until 'the reviewed summaries give the readings without local identifiers or raw output' {
        $text = Read-AnalysisField 'Scratchpad results'
        $text.Contains('Result 1' + $dot + 'Local summary' + $dot + 'Process RSS 4.0 MiB') -and
            $text.Contains('Peak RSS 12.0 MiB') -and $text.Contains('Threads 3') -and
            $text.Contains('Result 2' + $dot + 'Local summary' + $dot + 'Process I/O change') -and
            $text.Contains('Storage reads 4.0 KiB') -and $text.Contains('Read calls 3') -and
            $text -notmatch '124|PID|/proc|75311|read_bytes|private|VmRSS|cat io' -and
            !(Find-Element 'Send reviewed request' $button)
    }
    Click 'Remove scratchpad results'
    Click 'Edit scratchpad result 1'
    Set-Field 'Scratchpad result 1' '[edited]'
    $null = Wait-Until 'editing drops the original summary' {
        !(Find-Element $summaries $button) -and (Find-Element 'Include scratchpad results' $button)
    }
    Click 'Go back in active view'
    Wait-Focus $first
    Wait-ProcessDetails "Late audit task$($dot)PID 124" 'Back to processes' 'Inspect parent PID 222'
    Wait-FilteredArguments
    # Return to this scratchpad both ways. Neither visit submits a command.
    Run-Palette ('Open SSH scratchpad' + [char]0x2026)
    $null = Wait-Until 'the scratchpad still owns the edited results and the Back action' {
        (Find-Element 'Include scratchpad results' $button) -and
            !(Find-Element 'Filter command arguments' $edit) -and
            (Find-Element 'Go back in active view' $button).Current.IsEnabled
    }
    Click 'Go back in active view'
    Wait-Focus $first
    Wait-ProcessDetails "Late audit task$($dot)PID 124" 'Back to processes' 'Inspect parent PID 222'
    Wait-FilteredArguments
    $scratch = Wait-Until 'the existing scratchpad tab' {
        Find-Element 'OpenRouter assistance' ([System.Windows.Automation.ControlType]::TabItem)
    }
    $scratch.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern).Select()
    $null = Wait-Until 'selecting the scratchpad tab covers the same inspector' {
        (Find-Element 'Include scratchpad results' $button) -and
            !(Find-Element 'Filter command arguments' $edit)
    }
    $null = Control @('focus-pane','--pane',"$first")
    Wait-Focus $first
    Wait-ProcessDetails "Late audit task$($dot)PID 124" 'Back to processes' 'Inspect parent PID 222'
    Wait-FilteredArguments
    Click 'Inspect parent PID 222'
    Wait-ProcessDetails "worker beta$($dot)PID 222" 'Back to PID 124' 'Inspect parent PID 42'
    Click 'Next arguments'
    Wait-ParentPage

    # Both parents are outside the filter. Follow the second link on a sibling shell.
    $peer = (Control @('open-ssh-shell','--pane',"$first",'--connection-generation',"$generation",'--axis','columns','--activate')).pane
    $null = Control @('wait-ssh-connected','--pane',"$peer",'--timeout','15')
    Wait-Focus $peer
    Wait-ProcessDetails "worker beta$($dot)PID 222" 'Back to PID 124' 'Inspect parent PID 42'
    Wait-ParentPage
    Click 'Inspect parent PID 42'
    Wait-ProcessDetails "worker alpha$($dot)PID 42" 'Back to PID 222' ''
    $null = Control @('focus-pane','--pane',"$first")
    Wait-Focus $first
    Wait-ProcessDetails "worker alpha$($dot)PID 42" 'Back to PID 222' ''
    Click 'Back to PID 222'
    Wait-ProcessDetails "worker beta$($dot)PID 222" 'Back to PID 124' 'Inspect parent PID 42'
    Wait-ParentPage
    Click 'Back to PID 124'
    Wait-ProcessDetails "Late audit task$($dot)PID 124" 'Back to processes' 'Inspect parent PID 222'
    Wait-FilteredArguments
    # Moving a cached forward branch to another shell must update its
    # connection identity. Force each step to work without another lookup.
    $null = Control @('focus-pane','--pane',"$peer")
    Wait-Focus $peer
    $null = Wait-Until 'the first forward step on the sibling shell' {
        Find-Element 'Forward to PID 222' $button
    }
    Send-NavigationButton Forward
    Wait-ProcessDetails "worker beta$($dot)PID 222" 'Back to PID 124' 'Inspect parent PID 42'
    Wait-ParentPage
    Click 'Forward to PID 42'
    Wait-ProcessDetails "worker alpha$($dot)PID 42" 'Back to PID 222' ''
    if (Find-Element 'Forward to PID 42' $button) { throw 'Forward survived the end of history' }
    Send-NavigationButton Back
    Wait-ProcessDetails "worker beta$($dot)PID 222" 'Back to PID 124' 'Inspect parent PID 42'
    Click 'Back to PID 124'
    Wait-ProcessDetails "Late audit task$($dot)PID 124" 'Back to processes' 'Inspect parent PID 222'
    $null = Control @('focus-pane','--pane',"$first")
    Wait-Focus $first
    $null = Wait-Until 'forward history returns to the original shell' { Find-Element 'Forward to PID 222' $button }
    Click 'Back to processes'
    Wait-ChildList
    Send-NavigationButton Forward
    Wait-ChildList

    # Inspect children outside the current list filter. Going back should
    # restore each expanded, filtered level without another details request.
    Set-Field 'Filter processes' '42'
    Click 'Inspect PID 42'
    Wait-ProcessDetails "worker alpha$($dot)PID 42" 'Back to processes' ''
    Set-NativeExpansion 'Child processes' $true
    Set-Field 'Filter child processes' 'missing'
    $null = Wait-Until 'a separate child filter' {
        (Find-Element 'No matching child processes') -and !(Find-Element 'Inspect child PID 222')
    }
    Set-Field 'Filter child processes' 'BeTa'
    Click 'Inspect child PID 222'
    Wait-ProcessDetails "worker beta$($dot)PID 222" 'Back to PID 42' ''
    Set-NativeExpansion 'Child processes' $true
    Click 'Inspect child PID 124'
    Wait-ProcessDetails "Late audit task$($dot)PID 124" 'Back to PID 222' ''
    $null = Wait-Until 'a new inspection of the same PID starts unfiltered' {
        (Find-Element 'Page 1 of 2') -and (Find-Element 'Copy argument 0' $button)
    }
    Click 'Go back in active view'
    $null = Wait-Until 'the child page restores on Back' {
        (Find-Element 'Inspect child PID 124' $button) -and (Find-Element 'Back to PID 42' $button)
    }
    Click 'Back to PID 42'
    $null = Wait-Until 'the supervisor keeps its own filter after the nested visit' {
        $field = Find-Element 'Filter child processes' $edit
        $field -and $field.GetCurrentPattern($value).Current.Value -ceq 'BeTa' -and
            (Find-Element 'Inspect child PID 222' $button)
    }
    Click 'Back to processes'
    $null = Wait-Until 'the main filter remains independent of child filters' {
        $field = Find-Element 'Filter processes' $edit
        $field -and $field.GetCurrentPattern($value).Current.Value -ceq '42' -and
            (Find-Element 'Inspect PID 42' $button) -and !(Find-Element 'Inspect PID 222' $button)
    }
    # Jump back past an ancestor to an offscreen row on page two.
    Set-Field 'Filter processes' ''
    Select-NativeComboItem 'Process order' 'PID' -Close
    Click 'Next page'
    $null = Wait-Until 'original process on the second page' {
        (Find-Element '2 / 2') -and (Find-Element 'Inspect PID 124' $button)
    }
    Click 'Inspect PID 124'
    if (Find-Element 'Jump back to process' $button) { throw 'History was visible without a prior PID' }
    Click 'Inspect parent PID 222'
    Click 'Inspect parent PID 42'
    Wait-ProcessDetails "worker alpha$($dot)PID 42" 'Back to PID 222' ''
    $jump = Get-ScrollableMenuAction 'Jump back to process' "PID 124$($dot)Late audit task" -VisibleItem
    Invoke-Button $jump
    Wait-ProcessDetails "Late audit task$($dot)PID 124" 'Back to processes' 'Inspect parent PID 222'
    if (Find-Element 'Jump back to process' $button) { throw 'Jump kept a discarded PID' }
    $null = Wait-Until 'jump preserves the intervening PIDs in forward order' { Find-Element 'Forward to PID 222' $button }
    Click 'Inspect parent PID 222'
    Wait-ProcessDetails "worker beta$($dot)PID 222" 'Back to PID 124' 'Inspect parent PID 42'
    if (Find-Element 'Forward to PID 42' $button) { throw 'Fresh inspection kept the previous branch' }
    $origin = Get-ScrollableMenuAction 'Jump back to process' 'Back to processes' -VisibleItem
    Invoke-Button $origin
    $null = Wait-Until 'jump to the original PID on page two without manually scrolling' {
        (Find-Element '2 / 2') -and (Find-Element 'Inspect PID 124' $button -Visible)
    }
    Set-Field 'Filter processes' '124'
    Wait-ChildList
    Click 'Inspect PID 124'
    Click 'Inspect parent PID 222'
    Wait-ProcessDetails "worker beta$($dot)PID 222" 'Back to PID 124' 'Inspect parent PID 42'
    $other = (Control @('open','--profile','palette-ssh','--activate')).pane
    $null = Control @('wait-ssh-connected','--pane',"$other",'--timeout','15')
    Wait-Focus $other
    $null = Wait-Until 'an independent login starts with an unfiltered process list and no parent path' {
        $field = Find-Element 'Filter processes' $edit
        $field -and $field.GetCurrentPattern($value).Current.Value -ceq '' -and
            (Find-Element '28 of 28 processes') -and !(Find-Element 'Back to PID 124' $button) -and
            !(Find-Element 'Inspect parent PID 42' $button)
    }
} finally {
    Close-FixtureApp $app
}
