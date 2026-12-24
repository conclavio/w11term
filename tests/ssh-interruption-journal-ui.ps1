[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'support/native-ui.ps1')
$env:W11TERM_DATA_DIR = Join-Path $State 'data'
$env:W11TERM_SETTINGS_PATH = Join-Path $State 'appearance.json'
$profiles = Join-Path $State 'profiles.json'
$peer = [IO.File]::ReadAllText((Join-Path $State 'fixture-root'))
$button = [System.Windows.Automation.ControlType]::Button
$menu = 'Logs around SSH interruption'
$culture = [Globalization.CultureInfo]::InvariantCulture
$format = 'yyyy-MM-dd HH:mm:ss zzz'

function Set-JournalWindow([int]$Index, [DateTimeOffset]$At, [string]$Suffix, [string]$Marker) {
    $seconds = $At.ToUnixTimeSeconds()
    $iso = 'yyyy-MM-ddTHH:mm:ss'
    $early = $At.AddSeconds(-20).ToString($iso, $culture)
    $match = $At.ToString($iso, $culture)
    $lines = @("$early+0000 fixture: older entry", "$match+0000 fixture: $Marker")
    [IO.File]::WriteAllText((Join-Path $peer "log-history-journal-window-$Index"), (($lines -join [char]10) + [char]10))
    "--since=@$($seconds - 150) --until=@$($seconds + 149).999999 $Suffix"
}

function Test-Journal([string]$Scope, [string]$Event, [DateTimeOffset]$At, [string]$Marker) {
    Invoke-Button (Get-NativeMenuAction $menu "$Scope at $Event" -VisibleItem)
    $from = $At.AddSeconds(-150).ToLocalTime().ToString($format, $culture)
    $before = $At.AddSeconds(150).ToLocalTime().ToString($format, $culture)
    $null = Wait-Until "$Scope focused on the entry at $Event" {
        $log = Find-Element $Scope
        $log -and (Find-Element "From $from $([char]0xb7) Before $before") -and
            (Find-Element 'Showing line 2') -and (Find-Element 'Back to SSH Health' $button) -and
            $log.GetCurrentPattern([System.Windows.Automation.TextPattern]::Pattern).DocumentRange.GetText(-1).Contains($Marker)
    }
    Invoke-Button (Find-Element 'Go back in active view' $button)
    $null = Wait-Until 'return to the same Health overview' { Find-Element $menu $button }
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh','--cols','118','--rows','38') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $pane = (Control @('list')).sessions[0].id
    $generation = (Control @('wait-ssh-connected','--pane',"$pane",'--timeout','20')).connection_generation
    Run-Palette 'SSH Health'
    $null = Wait-Until 'initial Health sample' { Find-Element 'Memory' }
    if (Find-Element $menu $button) { throw 'Healthy pane offered a past interruption' }
    Invoke-Button (Find-Element 'Close SSH Health' $button)
    $null = Wait-Until 'Health has closed' { !(Find-Element 'Close SSH Health' $button) }

    $null = Control @('disconnect-ssh-shell','--pane',"$pane",'--connection-generation',"$generation")
    $null = Wait-Until 'restartable SSH session' { (Control @('list')).sessions[0].restart_token }
    # Distinguish the two boundaries even on a very fast runner.
    $second = [DateTimeOffset]::UtcNow.ToUnixTimeSeconds()
    $null = Wait-Until 'distinct journal seconds' { [DateTimeOffset]::UtcNow.ToUnixTimeSeconds() -gt $second }
    Run-Palette 'Restart exited pane'
    $null = Wait-Until 'new connection in the original pane' {
        $p = (Control @('list')).sessions[0]
        $p.id -eq $pane -and $p.ssh_connection.phase -ceq 'connected' -and $p.connection_generation -gt $generation
    }
    $events = (Control @('events','--pane',"$pane")).journal.events | Where-Object kind -eq 'ssh-connection'
    $lost = [DateTimeOffset]::FromUnixTimeMilliseconds(@($events | Where-Object { $_.data.phase -eq 'disconnected' })[0].timestamp_ms)
    $restored = [DateTimeOffset]::FromUnixTimeMilliseconds(@($events | Where-Object { $_.data.phase -eq 'connected' })[-1].timestamp_ms)
    if ($lost.ToUnixTimeSeconds() -ge $restored.ToUnixTimeSeconds()) { throw 'Expected separate journal times' }
    $queries = @(
        Set-JournalWindow 0 $lost '--system' 'before-link-returned'
        Set-JournalWindow 1 $restored '--system -- _TRANSPORT=kernel' 'after-link-returned'
    )
    [IO.File]::WriteAllLines((Join-Path $peer 'log-history-journal-windows'), [string[]]$queries)

    Run-Palette 'SSH Health'
    $trigger = Wait-Until 'last interruption in Health' { Find-Element $menu $button }
    foreach ($at in @($lost, $restored)) {
        if (!$trigger.Current.HelpText.Contains($at.ToLocalTime().ToString($format, $culture))) {
            throw 'Missing observed Windows time in the journal menu'
        }
    }
    if ((Get-Item -LiteralPath (Join-Path $peer 'log-history-trace')).Length) { throw 'Journal requested before selection' }
    Test-Journal 'System journal' 'disconnect' $lost 'before-link-returned'
    Test-Journal 'Kernel journal' 'recovery' $restored 'after-link-returned'

    Invoke-Button (Find-Element 'Close SSH Health' $button)
    $null = Wait-Until 'Health has closed' { !(Find-Element 'Close SSH Health' $button) }
    Invoke-NativeMenuAction 'Tab menu' 'Terminal inspector: Off' -Submenu 'Terminal'
    $null = Wait-Until 'inspector exposes both observed timestamps' {
        $label = Get-NativeTextLabels | Where-Object { $_ -like "Disconnects   1 $([char]0xb7) Last interruption *" } | Select-Object -First 1
        if (!$label) { return }
        $line = Find-Element $label
        $line -and $line.Current.HelpText.Contains($lost.ToLocalTime().ToString($format, $culture)) -and
            $line.Current.HelpText.Contains($restored.ToLocalTime().ToString($format, $culture))
    }
} finally {
    Close-FixtureApp $app
}
