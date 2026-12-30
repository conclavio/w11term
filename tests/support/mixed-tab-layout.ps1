$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'native-ui.ps1')
$env:W11TERM_DATA_DIR = Join-Path $State 'data'
$env:W11TERM_SETTINGS_PATH = Join-Path $State 'appearance.json'
$profiles = Join-Path $State 'profiles.json'
$keymap = @{ shortcuts = @{
    command_palette='F7'; select_tab_1='F8'; select_tab_2='F9'; close_tab='F10'
    zoom_pane='F6'; focus_left='F4'; focus_right='F2'
} }
[IO.File]::WriteAllText($env:W11TERM_SETTINGS_PATH, ($keymap | ConvertTo-Json))
$button = [System.Windows.Automation.ControlType]::Button

function Assert-ProcessToolRow {
    $dpi = [FixtureMessages]::GetDpiForWindow($window)
    if ($dpi -eq 0) { throw 'Could not read the process toolbar window DPI' }
    $scale = $dpi / 96.0
    $tools = @('Open files and handles', 'Inspect process memory', 'Inspect process threads',
               'Inspect process I/O', 'Open working directory in Files', 'Open shell in working directory')
    $null = Wait-Until 'process icons share one row at the window DPI' {
        $profile = Find-Element 'Profile this process' $button -Visible
        if (!$profile -or !$profile.Current.IsEnabled) { return }
        $capture = $profile.Current.BoundingRectangle
        if ([Math]::Abs($capture.Width - 36 * $scale) -gt 2 -or
            [Math]::Abs($capture.Height - 36 * $scale) -gt 2) { return }
        $traceButton = Find-Element 'Trace this process' $button -Visible
        if (!$traceButton -or !$traceButton.Current.IsEnabled) { return }
        $syscalls = $traceButton.Current.BoundingRectangle
        if ($syscalls.Left -lt $capture.Right -or [Math]::Abs($syscalls.Top - $capture.Top) -gt 2 -or
            [Math]::Abs($syscalls.Width - 36 * $scale) -gt 2 -or [Math]::Abs($syscalls.Height - 36 * $scale) -gt 2) { return }
        if (Find-Element 'Back to processes' $button) {
            $journal = Find-Element 'Open process service journal' $button -Visible
            if (!$journal) { return }
            $log = $journal.Current.BoundingRectangle
            if ($log.Left -lt $syscalls.Right -or [Math]::Abs($log.Top - $capture.Top) -gt 2 -or
                [Math]::Abs($log.Width - 36 * $scale) -gt 2 -or [Math]::Abs($log.Height - 36 * $scale) -gt 2) { return }
        }
        $first = $null
        $previous = $null
        foreach ($label in $tools) {
            $item = Find-Element $label $button -Visible
            if (!$item) { return }
            $box = $item.Current.BoundingRectangle
            if ([Math]::Abs($box.Width - 36 * $scale) -gt 2 -or
                [Math]::Abs($box.Height - 36 * $scale) -gt 2 -or
                ($previous -and ($box.Left -lt $previous.Right -or [Math]::Abs($box.Top - $first.Top) -gt 2))) {
                return
            }
            if (!$first) { $first = $box }
            $previous = $box
        }
        ($previous.Right - $first.Left) -le 228 * $scale -and $capture.Bottom -le ($first.Top + 2)
    }
    return $dpi
}

function Choose-DiagnosticFileAction([string]$Filename, [string]$Action) {
    $triggerName = "File actions for $Filename"
    $menu = [System.Windows.Automation.ControlType]::MenuItem
    $search = @{ scroll = $null; invoked = $false; retryAt = [DateTime]::MinValue }
    $null = Wait-Until "'$Action' in '$triggerName'" {
        try {
            if ($search.invoked) {
                $item = Find-Element $Action $menu -Visible
                if ($item -and $item.Current.IsEnabled) {
                    Invoke-Button $item
                    return $true
                }
            }
            if ([DateTime]::UtcNow -lt $search.retryAt -or (Find-Element 'Forget' $menu -Visible)) { return }
            $trigger = Find-Element $triggerName $button
            if (!$trigger -or !$trigger.Current.IsEnabled) { return }
            if ($trigger.Current.IsOffscreen) {
                Move-NativeControlIntoView $trigger $search -HalfPage
                return
            }
            Invoke-Button $trigger
            # Leave time for the flyout's provider to appear before retrying an invocation.
            $search.invoked = $true
            $search.retryAt = [DateTime]::UtcNow.AddMilliseconds(750)
        } catch {
            if (!(Test-RetiredNativeProvider $_)) { throw }
        }
    }
    if ($Action -eq 'Use as baseline') {
        # Invoke returns before the selection updates the other files' menus.
        # Opening the next flyout too early leaves Compare disabled.
        $null = Wait-Until "baseline selected for $Filename" {
            (Find-Element "Baseline $([char]0xb7) $Filename") -and !(Find-Element 'Forget' $menu -Visible)
        }
    }
}

function Sessions { (Control @('list')).sessions }
function Type-Text([string]$Text) { foreach ($char in $Text.ToCharArray()) { Post-Key 0x102 ([uint32]$char) } }
function Type-Line([string]$Text) { Type-Text $Text; Press-Key 13 }
function Wait-Text([int]$Pane, [string]$Text) { $null = Control @('wait-for-text','--pane',"$Pane",'--timeout','15',$Text) }
function Wait-DiagnosticArtifact([string]$Title, [string]$ExpectedFile, [string]$StopReason = '') {
    $text = [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::ControlTypeProperty,
        [System.Windows.Automation.ControlType]::Text)
    $observed = @{ Summary = '(missing)' }
    try {
        $null = Wait-Until "diagnostics activity shows '$Title' for the selected file" {
            $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
            foreach ($item in $root.FindAll([System.Windows.Automation.TreeScope]::Descendants, $text)) {
                $summary = $item.Current.Name
                $lines = $summary -split '\r\n|\n|\r'
                if ($lines[0] -cne $Title) { continue }
                $observed.Summary = $summary
                if ($lines.Count -ge 2 -and (!$StopReason -or $lines -ccontains $StopReason) -and
                    [FixtureDialog]::SameFile($ExpectedFile, $lines[-1])) { return $true }
            }
        }
    } catch {
        throw "$_ Expected file [$ExpectedFile]. Last activity [$($observed.Summary)]."
    }
}
function Send-Remote([int]$Pane, [string]$Text) {
    $bytes = [Convert]::ToBase64String([Text.Encoding]::UTF8.GetBytes($Text))
    $null = Control @('send-text','--pane',"$Pane",'--no-paste','--base64',$bytes)
    Wait-Text $Pane $Text
}
function Identity([int]$Pane, [string]$Marker, [string]$Setup) {
    # Only evaluated PowerShell output can match the numerical PID and value.
    Type-Line ($Setup + "'$Marker=' + " + '$PID + "/" + $global:DupValue')
    $pattern = "$Marker=([0-9]+)/([a-z]+)"
    $screen = (Control @('wait-for-text','--pane',"$Pane",'--timeout','15','--regex',$pattern)).text
    return [regex]::Match($screen, $pattern).Groups
}
function Read-PaneHistory([int]$Pane) {
    $file = Join-Path $State ([guid]::NewGuid().ToString() + '.txt')
    $null = Control @('save-text','--pane',"$Pane",$file)
    return [IO.File]::ReadAllText($file)
}
function Check-History([int]$Pane, [string]$Own, [string]$Other) {
    $history = Read-PaneHistory $Pane
    if (!$history.Contains($Own) -or $history.Contains($Other)) {
        throw "Pane $Pane history did not isolate '$Own' from '$Other'"
    }
}
function Wait-Zoom([int]$PowerShellPane, [int]$SshPane) {
    $null = Wait-Until "zoomed PowerShell pane $PowerShellPane" {
        $all = @(Sessions)
        $local = $all | Where-Object id -eq $PowerShellPane
        $ssh = $all | Where-Object id -eq $SshPane
        $local.active -and $local.visible -and $local.cols -gt $sourceShell.cols -and $ssh -and !$ssh.visible
    }
}
function Wait-MixedSplit {
    Wait-Until 'asymmetric SSH and PowerShell split' {
        $rows = @(Sessions)
        $a = $rows | Where-Object label -eq 'palette-ssh'
        $b = $rows | Where-Object label -eq 'Palette PowerShell'
        if ($rows.Count -eq 2 -and $a.visible -and $b.active -and $a.tab_id -eq $b.tab_id -and
            $a.rows -eq $b.rows -and $b.cols -gt $a.cols -and
            [Math]::Abs($a.cols / ($a.cols + $b.cols) - 0.375) -lt 0.03) { $rows }
    }
}
function Wait-Split([int]$PowerShellPane, [int]$SshPane) {
    $null = Wait-Until 'both split panes to take the exact original cell boxes' {
        $all = @(Sessions)
        $local = $all | Where-Object id -eq $PowerShellPane
        $ssh = $all | Where-Object id -eq $SshPane
        $local.visible -and $ssh.visible -and $local.cols -eq $sourceShell.cols -and
            $local.rows -eq $sourceShell.rows -and $ssh.cols -eq $sourceSsh.cols -and $ssh.rows -eq $sourceSsh.rows
    }
}
