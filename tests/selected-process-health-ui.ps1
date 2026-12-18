param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')

$edit = [System.Windows.Automation.ControlType]::Edit
$value = [System.Windows.Automation.ValuePattern]::Pattern
$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles', ('"' + $profiles + '"'), '--profile','palette-ssh','--cols','160') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $remote = (Sessions | Where-Object label -eq 'palette-ssh').id
    Wait-Text $remote 'selected-pid-ready'
    Wait-Focus $remote
    Select-NativeTerminalText 'palette-ssh' '42'
    Run-Palette 'Find selected PID in SSH Health'

    $null = Wait-Until 'only the exact selected PID appears in the process list' {
        $field = Find-Element 'Filter processes' $edit
        $field -and $field.GetCurrentPattern($value).Current.Value -ceq '42' -and
            (Find-Element '1 of 3 processes') -and (Find-Element 'PID 42') -and
            (Find-Element 'Inspect PID 42' $button) -and !(Find-Element 'Back to processes' $button) -and
            !(Find-Element 'PID 142') -and !(Find-Element 'PID 222')
    }

    $null = Wait-Until 'clearing the PID filter restores the other processes from the sample' {
        $field = Find-Element 'Filter processes' $edit
        if (!$field) { return }
        $entry = $field.GetCurrentPattern($value)
        if ($entry.Current.Value -cne '') {
            $entry.SetValue('')
            return
        }
        (Find-Element '3 of 3 processes') -and (Find-Element 'PID 42') -and
            (Find-Element 'PID 142') -and (Find-Element 'PID 222')
    }
    Select-NativeComboItem 'Process order' 'Threads' -Close
    $dot = " " + [char]0xB7 + " "
    $null = Wait-Until 'thread counts and ordering use the current process sample' {
        $many = Find-Element "Threads for PID 142${dot}24 threads"
        $some = Find-Element "Threads for PID 222${dot}8 threads"
        $one = Find-Element "Threads for PID 42${dot}1 thread"
        $many -and $some -and $one -and
            $many.Current.BoundingRectangle.Top -lt $some.Current.BoundingRectangle.Top -and
            $some.Current.BoundingRectangle.Top -lt $one.Current.BoundingRectangle.Top
    }
    Select-NativeComboItem 'Process order' 'Newest first' -Close
    $null = Wait-Until 'newest first uses the remote process start time' {
        $newest = Find-Element "Age for PID 142${dot}Age 2s"
        $middle = Find-Element "Age for PID 222${dot}Age 1m 0s"
        $oldest = Find-Element "Age for PID 42${dot}Age 1m 40s"
        $newest -and $middle -and $oldest -and
            $newest.Current.BoundingRectangle.Top -lt $middle.Current.BoundingRectangle.Top -and
            $middle.Current.BoundingRectangle.Top -lt $oldest.Current.BoundingRectangle.Top
    }
    $null = Wait-Until 'age under one minute excludes a process exactly one minute old' {
        $field = Find-Element 'Filter processes' $edit
        if (!$field) { return }
        $entry = $field.GetCurrentPattern($value)
        if ($entry.Current.Value -cne 'age:<1m') {
            $entry.SetValue('age:<1m')
            return
        }
        (Find-Element '1 of 3 processes') -and (Find-Element 'PID 142') -and
            !(Find-Element 'PID 42') -and !(Find-Element 'PID 222')
    }
    Select-NativeComboItem 'Process order' 'PID' -Close
    $null = Wait-Until 'memory and thread filters show counts outside the Threads ordering' {
        $field = Find-Element 'Filter processes' $edit
        if (!$field) { return }
        $entry = $field.GetCurrentPattern($value)
        if ($entry.Current.Value -cne 'threads:>=8 rss:<2MiB') {
            $entry.SetValue('threads:>=8 rss:<2MiB')
            return
        }
        (Find-Element '1 of 3 processes') -and (Find-Element 'PID 222') -and
            (Find-Element "Threads for PID 222${dot}8 threads") -and
            !(Find-Element 'PID 42') -and !(Find-Element 'PID 142')
    }
    $null = Wait-Until 'process states can be combined with parent and name filters' {
        $field = Find-Element 'Filter processes' $edit
        if (!$field) { return }
        $entry = $field.GetCurrentPattern($value)
        if ($entry.Current.Value -cne 'state:blocked ppid:42 help') {
            $entry.SetValue('state:blocked ppid:42 help')
            return
        }
        (Find-Element '1 of 3 processes') -and (Find-Element 'PID 222') -and
            (Find-Element "D${dot}Blocked") -and !(Find-Element 'PID 42') -and !(Find-Element 'PID 142')
    }
    Invoke-Button (Find-Element 'Close SSH Health' $button)
    $null = Wait-Until 'process list closed' { !(Find-Element 'Close SSH Health' $button) }
    Wait-Focus $remote
    Select-NativeTerminalText 'palette-ssh' '42'
    Run-Palette 'Find children of selected PID in SSH Health'
    $null = Wait-Until 'the direct child of the selected PID is the only match' {
        $field = Find-Element 'Filter processes' $edit
        $field -and $field.GetCurrentPattern($value).Current.Value -ceq 'ppid:42' -and
            (Find-Element '1 of 3 processes') -and (Find-Element 'PID 222') -and
            (Find-Element 'Inspect PID 222' $button) -and !(Find-Element 'Back to processes' $button) -and
            !(Find-Element 'PID 42') -and !(Find-Element 'PID 142')
    }
} finally {
    Close-FixtureApp $app
}
