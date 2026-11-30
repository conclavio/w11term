[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
Add-Type -Path (Join-Path $PSScriptRoot 'support/save-dialog.cs')
$env:W11TERM_HEALTH_PICKER_SMOKE_DIR = $State
$before = Join-Path $State 'before-log.txt'
$after = Join-Path $State 'after-log.txt'
$dot = ' ' + [char]0xb7 + ' '
$dash = [char]0x2013
$minus = [char]0x2212
$arrow = [char]0x2192
$summary = "25 new${dot}1 missing${dot}1 frequency changes${dot}1 unchanged"

function Click-Comparison([string]$Name) {
    $scroll = @{ scroll = $null }
    Invoke-Button (Wait-Until "enabled '$Name'" {
        $item = Find-Element $Name $button
        if (!$item -or !$item.Current.IsEnabled) { return }
        if ($item.Current.IsOffscreen) { Move-NativeControlIntoView $item $scroll }
        else { $item }
    })
}

function Wait-Comparison {
    $null = Wait-Until 'both sources and the comparison counts are visible' {
        (Find-Element 'SSH log comparison') -and (Find-Element $summary) -and
            (Find-Element "Before${dot}before-log.txt") -and (Find-Element "After${dot}after-log.txt")
    }
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--open-health-log',('"' + $before + '"'),
      '--compare-with',('"' + $after + '"')) -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    Wait-Comparison
    $null = Wait-Until 'the comparison retains the source and capture coverage' {
        (Find-Element 'SSH before@example:22') -and (Find-Element 'SSH after@example:2222') -and
            (Find-Element "3 lines compared${dot}2 earlier lines dropped") -and
            (Find-Element "Messages 1${dash}20 of 25")
    }
    Click-Comparison 'Next page'
    $null = Wait-Until 'all new messages are reachable' {
        (Find-Element "Messages 21${dash}25 of 25") -and (Find-Element 'special final alert')
    }
    $filter = Wait-Until 'message filter' { Find-Element 'Filter log messages' }
    $filter.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('FINAL ALERT')
    Click-Comparison 'Apply message filter'
    $null = Wait-Until 'the filter searches the whole category' {
        (Find-Element "Messages 1${dash}1 of 1") -and (Find-Element 'special final alert') -and
            !(Find-Element 'new message 23')
    }
    $filter = Wait-Until 'message filter after searching' { Find-Element 'Filter log messages' }
    $filter.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('')
    Click-Comparison 'Apply message filter'
    $null = Wait-Until 'clearing the filter restores the new messages' { Find-Element "Messages 1${dash}20 of 25" }

    Select-NativeComboItem 'Log change category' 'Missing messages' -Close
    $null = Wait-Until 'the missing message is reported' {
        (Find-Element 'missing response') -and (Find-Element "Before 1${dot}After 0${dot}Change ${minus}1")
    }
    Select-NativeComboItem 'Log change category' 'Frequency changes' -Close
    $null = Wait-Until 'different time formats still group the same message' {
        (Find-Element 'retry operation') -and (Find-Element "Before 1${dot}After 2${dot}Change +1")
    }
    Set-NativeExpansion 'retry operation' $true
    $null = Wait-Until 'the first source line numbers are retained' {
        Find-Element "First entry${dot}Before line 5${dot}After line 2"
    }
    Click-Comparison 'Swap Before and After logs'
    $null = Wait-Until 'swap reverses sources and frequency deltas' {
        (Find-Element "Before${dot}after-log.txt") -and (Find-Element "After${dot}before-log.txt") -and
            (Find-Element "Before 2${dot}After 1${dot}Change ${minus}1")
    }

    Click-Comparison 'Return to diagnostics overview'
    Click-Comparison "Reopen comparison SSH log snapshots${dot}before-log.txt $arrow after-log.txt"
    Wait-Comparison

    Click-Comparison 'Return to diagnostics overview'
    Invoke-NativeMenuAction 'More diagnostic file actions' ('Compare saved diagnostics' + [char]0x2026)
    foreach ($source in @(@{ Title = 'Choose baseline diagnostic'; Path = $before },
                          @{ Title = 'Choose after SSH log snapshot'; Path = $after })) {
        $picker = Wait-OwnedDialog $source.Title
        $null = Wait-Until "enter the $($source.Title) path" {
            [FixtureDialog]::SetFilename($picker, $source.Path, '') -or
                [FixtureDialog]::SetCommonDialogFilename($picker, $source.Path)
        }
        $null = Wait-Until "select the $($source.Title) file" { [FixtureDialog]::ClickButton($picker, 1) }
    }
    Wait-Comparison

    $windowId = ((Control @('list-windows')).windows | Select-Object -First 1).window_id
    $reply = Control @('open-diagnostic','--window',"$windowId",'--kind','health-log','--file',$before,'--compare-with',$after)
    if ($reply.kind -cne 'health-log' -or !$reply.comparison) { throw 'The control pipe did not report the log comparison' }
    Wait-Comparison
    if ((Control @('list')).sessions.Count -ne 0) { throw 'Comparing saved logs started a terminal session' }
} catch {
    throw "$($_.Exception.Message)$([char]10)$($_.ScriptStackTrace)"
} finally {
    Close-FixtureApp $app
}
