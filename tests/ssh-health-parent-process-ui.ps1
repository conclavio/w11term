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

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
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
    Click 'Inspect parent PID 222'
    Wait-ProcessDetails "worker beta$($dot)PID 222" 'Back to PID 124' 'Inspect parent PID 42'

    # Both parents are outside the filter. Follow the second link on a sibling shell.
    $peer = (Control @('open-ssh-shell','--pane',"$first",'--connection-generation',"$generation",'--axis','columns','--activate')).pane
    $null = Control @('wait-ssh-connected','--pane',"$peer",'--timeout','15')
    Wait-Focus $peer
    Wait-ProcessDetails "worker beta$($dot)PID 222" 'Back to PID 124' 'Inspect parent PID 42'
    Click 'Inspect parent PID 42'
    Wait-ProcessDetails "worker alpha$($dot)PID 42" 'Back to PID 222' ''
    $null = Control @('focus-pane','--pane',"$first")
    Wait-Focus $first
    Wait-ProcessDetails "worker alpha$($dot)PID 42" 'Back to PID 222' ''
    Click 'Back to PID 222'
    Wait-ProcessDetails "worker beta$($dot)PID 222" 'Back to PID 124' 'Inspect parent PID 42'
    Click 'Back to PID 124'
    Wait-ProcessDetails "Late audit task$($dot)PID 124" 'Back to processes' 'Inspect parent PID 222'
    Click 'Back to processes'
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
