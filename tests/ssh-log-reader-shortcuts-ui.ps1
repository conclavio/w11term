[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'support/native-ui.ps1')
. (Join-Path $PSScriptRoot 'support/profile-controls.ps1')
. (Join-Path $PSScriptRoot 'support/ssh-log-follow.ps1')
. (Join-Path $PSScriptRoot 'support/log-snapshot.ps1')
$env:W11TERM_DATA_DIR = Join-Path $State 'data'
$env:W11TERM_SETTINGS_PATH = Join-Path $State 'appearance.json'
$log = Join-Path $State 'offline-journal.txt'
$dot = ' ' + [char]0xb7 + ' '
$dash = [char]0x2013
$lines = @(
    'w11term SSH log snapshot', 'SSH test@example:2222', 'System journal',
    'Recent entries', 'Original log timestamps', '',
    'event start', 'event warming up', 'event needle one', 'event intervening context',
    'event running', 'event needle two', 'event finished', ''
)
[IO.File]::WriteAllText($log, ($lines -join [char]10))

function Press-ReaderKey([uint32]$Key) {
    # Two top-level windows share the process. Only post to the focused
    # input HWND if it belongs to this reader, never the main window.
    $target = Wait-Until 'keyboard focus inside the detached reader' {
        try {
            $field = Find-ReaderItem 'Filter log snapshot'
            if (!$field) { return }
            if (!$field.Current.HasKeyboardFocus) { $field.SetFocus(); return }
            $focused = [FixtureMessages]::FocusedWindow($readerWindow, $app.Id)
            if ($focused -ne [IntPtr]::Zero -and [FixtureMessages]::WindowRoot($focused) -eq $readerWindow) {
                return $focused
            }
        } catch {
            if (!(Test-RetiredNativeProvider $_)) { throw }
        }
    }
    foreach ($message in 0x100,0x101) {
        if (![FixtureMessages]::PostKey($target, $message, $Key)) { throw "Failed to post $Key to the reader" }
    }
}

function Invoke-ReaderAction([string]$Name) {
    $null = Wait-Until "invoke '$Name' in the detached reader" {
        try {
            $action = Find-ReaderItem $Name
            if (!$action -or !$action.Current.IsEnabled) { return }
            Invoke-Button $action
            $true
        } catch {
            if (!(Test-RetiredNativeProvider $_)) { throw }
        }
    }
}

function Wait-ReaderPage([string]$Footer, [string]$Rows, [string]$Query = 'needle') {
    Wait-Until "reader shows $Footer with original rows $Rows" {
        try {
            $field = Find-ReaderItem 'Filter log snapshot'
            if (!$field -or !(Find-ReaderItem $Footer)) { return }
            if ($field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value -cne $Query) { return }
            $body = Read-DisplayedHealthLog $readerWindow
            if (!$body) { return }
            $numbers = [regex]::Matches($body, '(\d+)\s+event ') | ForEach-Object { $_.Groups[1].Value }
            if (($numbers -join ',') -ceq $Rows) { return $body }
        } catch {
            if (!(Test-RetiredNativeProvider $_)) { throw }
        }
    }
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--open-health-log',('"' + $log + '"')) -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'offline diagnostic control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    if ((Control @('list')).sessions.Count -ne 0) { throw 'Opening an offline log started a terminal' }
    $original = Wait-Until 'the source window shows the full log before detaching' {
        $body = Read-DisplayedHealthLog $window
        if ($body -like '*event finished*') { $body }
    }
    $null = Wait-ProfileControl 'Pop out log snapshot' ([System.Windows.Automation.ControlType]::Button) -Invoke
    $reader = Wait-LogSnapshot '*' 'event finished'
    try {
        $readerWindow = [IntPtr]$reader.Current.NativeWindowHandle
        $all = Wait-ReaderPage "Lines 1${dash}7 of 7" '1,2,3,4,5,6,7' ''
        Set-ReaderFilter 'needle'
        $results = Wait-ReaderPage "Matches 1${dash}2 of 2" '3,6'
        Assert-ReaderContrast $reader -CheckSearchHighlight

        $jump = Find-ReaderItem 'Log line number or timestamp'
        $jump.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('#3')
        Invoke-ReaderAction 'Go to match'
        $null = Wait-Until 'an invalid match explains the valid range' { Find-ReaderItem 'Enter a match from #1 to #2.' }
        $null = Wait-ReaderPage "Matches 1${dash}2 of 2" '3,6'
        $jump = Find-ReaderItem 'Log line number or timestamp'
        $jump.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('#2')
        Invoke-ReaderAction 'Go to match'
        $second = Wait-ReaderPage "Match 2 of 2${dot}Line 6" '4,5,6,7'
        Send-NavigationButton Back -Target $readerWindow
        if ((Wait-ReaderPage "Matches 1${dash}2 of 2" '3,6') -cne $results) { throw 'Back lost the result page' }
        Send-NavigationButton Forward -Target $readerWindow
        if ((Wait-ReaderPage "Match 2 of 2${dot}Line 6" '4,5,6,7') -cne $second) { throw 'Forward lost the match jump' }
        Press-ReaderKey 0x1b
        $null = Wait-ReaderPage "Matches 1${dash}2 of 2" '3,6'

        Press-ReaderKey 0x72 # F3
        $first = Wait-ReaderPage "Match 1 of 2${dot}Line 3" '1,2,3,4,5,6,7'
        Press-ReaderKey 0x72
        $null = Wait-ReaderPage "Match 2 of 2${dot}Line 6" '4,5,6,7'
        Press-ReaderKey 0x72
        if ((Wait-ReaderPage "Match 1 of 2${dot}Line 3" '1,2,3,4,5,6,7') -cne $first) { throw 'F3 did not wrap to the first match' }

        $jump = Find-ReaderItem 'Log line number or timestamp'
        $jump.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('6')
        Invoke-ReaderAction 'Go to line'
        $lineSix = Wait-ReaderPage "Line 6${dot}Showing 4${dash}7 of 7" '4,5,6,7' ''
        Send-NavigationButton Back -Target $readerWindow
        if ((Wait-ReaderPage "Match 1 of 2${dot}Line 3" '1,2,3,4,5,6,7') -cne $first) {
            throw 'Back lost the filtered match context'
        }
        Assert-ReaderContrast $reader -CheckSearchHighlight
        Send-NavigationButton Forward -Target $readerWindow
        if ((Wait-ReaderPage "Line 6${dot}Showing 4${dash}7 of 7" '4,5,6,7' '') -cne $lineSix) {
            throw 'Forward lost the unfiltered jump destination'
        }
        Invoke-ReaderAction 'Back to previous log location'
        if ((Wait-ReaderPage "Match 1 of 2${dot}Line 3" '1,2,3,4,5,6,7') -cne $first) {
            throw 'Back did not return to the first match after Forward'
        }

        Press-ReaderKey 0x1b # Esc
        if ((Wait-ReaderPage "Matches 1${dash}2 of 2" '3,6') -cne $results) { throw 'Esc did not restore the filtered results' }
        Press-ReaderKey 0x1b
        if ((Wait-ReaderPage "Lines 1${dash}7 of 7" '1,2,3,4,5,6,7' '') -cne $all) { throw 'Esc did not clear the filter' }
        if ((Control @('list')).sessions.Count -ne 0) { throw 'Reader navigation opened a terminal' }
        if ((Read-DisplayedHealthLog $window) -cne $original) { throw 'Detached navigation changed the source window' }
    } finally {
        $reader.GetCurrentPattern([System.Windows.Automation.WindowPattern]::Pattern).Close()
    }

    $field = Wait-Until 'source snapshot search' { Find-Element 'Find in ssh log snapshot' }
    $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('needle')
    Submit-LogField 'Find in ssh log snapshot'
    $null = Wait-Until 'first source match' { Find-Element "Match 1 of 2${dot}line 3" }
    Submit-LogField 'Find in ssh log snapshot'
    $selected = Wait-Until 'second source match with the original neighboring lines' {
        $body = Read-DisplayedHealthLog $window
        if ((Find-Element "Match 2 of 2${dot}line 6") -and $body -like '*event needle two*' -and $body -notlike '*event start*') { $body }
    }
    $null = Wait-ProfileControl 'Pop out log snapshot' ([System.Windows.Automation.ControlType]::Button) -Invoke
    $reader = Wait-LogSnapshot '*' 'event needle two'
    try {
        $readerWindow = [IntPtr]$reader.Current.NativeWindowHandle
        $null = Wait-ReaderPage "Match 2 of 2${dot}Line 6" '3,4,5,6,7'
        Assert-ReaderContrast $reader -CheckSearchHighlight
        Press-ReaderKey 0x72
        $null = Wait-ReaderPage "Match 1 of 2${dot}Line 3" '1,2,3,4,5,6,7'
        Press-ReaderKey 0x1b
        $null = Wait-ReaderPage "Matches 1${dash}2 of 2" '3,6'
        Press-ReaderKey 0x1b
        $null = Wait-ReaderPage "Lines 3${dash}7 of 7" '3,4,5,6,7' ''
        if ((Read-DisplayedHealthLog $window) -cne $selected -or !(Find-Element "Match 2 of 2${dot}line 6")) {
            throw 'The reader changed the original search or selected line'
        }
    } finally {
        $reader.GetCurrentPattern([System.Windows.Automation.WindowPattern]::Pattern).Close()
    }
} finally {
    Close-FixtureApp $app
}
