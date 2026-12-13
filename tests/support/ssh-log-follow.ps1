function Open-LongestLogGap([string]$Duration, [string]$End, [int]$Line) {
    Set-NativeExpansion 'Longest gaps between matches' $true
    $scroll = @{ scroll = $null }
    Invoke-Button (Wait-Until "open $End of longest gap at line $Line" {
        $link = Find-Element "Open $End of gap 1 at line $Line" ([System.Windows.Automation.ControlType]::Hyperlink)
        if (!$link -or !$link.Current.IsEnabled -or !(Find-Element $Duration)) { return }
        if ($link.Current.IsOffscreen) { Move-NativeControlIntoView $link $scroll; return }
        $link
    })
}

function Submit-LogField([string]$Label) {
    $scroll = @{ scroll = $null }
    $null = Wait-Until "keyboard focus in '$Label'" {
        $field = Find-Element $Label ([System.Windows.Automation.ControlType]::Edit)
        if (!$field -or !$field.Current.IsEnabled) { return }
        if ($field.Current.IsOffscreen) { Move-NativeControlIntoView $field $scroll; return }
        if (!$field.Current.HasKeyboardFocus) { $field.SetFocus(); return }
        $true
    }
    $null = Press-FocusedKey 13
}

function Search-LogBookmarks([string]$Query) {
    Run-PaletteAfterDialog ('Find saved log bookmark' + [char]0x2026)
    $field = Wait-PickerEditor 'Search saved log bookmarks' 'open the saved log bookmark picker'
    $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue($Query)
}

function Read-LiveLogTrace([string]$Trace) {
    $stream = [IO.File]::Open($Trace, [IO.FileMode]::Open, [IO.FileAccess]::Read, [IO.FileShare]::ReadWrite)
    $reader = [IO.StreamReader]::new($stream)
    try {
        $events = $reader.ReadToEnd() -split '\r?\n'
        if ($events.Length -gt 1) { $events[0..($events.Length - 2)] }
    } finally { $reader.Dispose() }
}

function Wait-LiveLogChannel([string]$Trace, [int]$Count) {
    Wait-Until "follow channel $Count opened" {
        $runs = @((Read-LiveLogTrace $Trace) | Where-Object { $_ -like 'follow *' })
        if ($runs.Count -eq $Count) { $runs[-1].Split(' ')[1] }
    }
}

function Wait-LiveLogClose([string]$Trace, [string]$Channel) {
    $null = Wait-Until "TERM and close on follow channel $Channel" {
        $events = Read-LiveLogTrace $Trace
        ($events -ccontains "term $Channel") -and ($events -ccontains "close $Channel")
    }
}

function Local-LogTimestamp([string]$Timestamp, [string]$Fraction = '') {
    $invariant = [Globalization.CultureInfo]::InvariantCulture
    $localTime = [DateTimeOffset]::Parse($Timestamp, $invariant).ToLocalTime()
    $localTime.ToString('yyyy-MM-ddTHH:mm:ss', $invariant) + $Fraction + $localTime.ToString('zzz', $invariant)
}

function Read-DisplayedHealthLog([IntPtr]$Window) {
    $root = [System.Windows.Automation.AutomationElement]::FromHandle($Window)
    $byId = [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::AutomationIdProperty, 'ssh-inventory-log')
    Read-NativeDocumentText ($root.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $byId))
}
