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
    $null = Wait-ProfileControl 'Pop out log snapshot' ([System.Windows.Automation.ControlType]::Button) -Invoke
    $reader = Wait-LogSnapshot '*' 'event finished'
    try {
        $readerWindow = [IntPtr]$reader.Current.NativeWindowHandle
        $all = Wait-ReaderPage "Lines 1${dash}7 of 7" '1,2,3,4,5,6,7' ''
        Set-ReaderFilter 'needle'
        $results = Wait-ReaderPage "Matches 1${dash}2 of 2" '3,6'

        Press-ReaderKey 0x72 # F3
        $first = Wait-ReaderPage "Match 1 of 2${dot}Line 3" '1,2,3,4,5,6,7'
        Press-ReaderKey 0x72
        $null = Wait-ReaderPage "Match 2 of 2${dot}Line 6" '4,5,6,7'
        Press-ReaderKey 0x72
        if ((Wait-ReaderPage "Match 1 of 2${dot}Line 3" '1,2,3,4,5,6,7') -cne $first) { throw 'F3 did not wrap to the first match' }

        Press-ReaderKey 0x1b # Esc
        if ((Wait-ReaderPage "Matches 1${dash}2 of 2" '3,6') -cne $results) { throw 'Esc did not restore the filtered results' }
        Press-ReaderKey 0x1b
        if ((Wait-ReaderPage "Lines 1${dash}7 of 7" '1,2,3,4,5,6,7' '') -cne $all) { throw 'Esc did not clear the filter' }
        if ((Control @('list')).sessions.Count -ne 0) { throw 'Reader navigation opened a terminal' }
    } finally {
        $reader.GetCurrentPattern([System.Windows.Automation.WindowPattern]::Pattern).Close()
    }
} finally {
    Close-FixtureApp $app
}
