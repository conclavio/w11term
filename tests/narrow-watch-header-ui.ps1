[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'support/native-ui.ps1')
$env:W11TERM_DATA_DIR = Join-Path $State 'data'
$env:W11TERM_SETTINGS_PATH = Join-Path $State 'appearance.json'
[IO.File]::WriteAllText($env:W11TERM_SETTINGS_PATH, '{"ssh_health_width":272}')
$profiles = Join-Path $State 'profiles.json'
[IO.File]::WriteAllText($profiles, '{"profiles":{}}')
$button = [System.Windows.Automation.ControlType]::Button
$launch = @('--demo','--profiles',('"' + $profiles + '"'),'--cols','100','--rows','24')
$app = Start-Process -FilePath $Gui -ArgumentList $launch -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control manifest' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $owner = ((Control @('list-windows')).windows | Select-Object -First 1).window_id
    $null = Control @('open-diagnostic','--window',"$owner",'--kind','group-health-watch-comparison','--file',(Join-Path $State 'comparison.json'))
    $title = 'SSH group Health watch comparison'
    $last = @{ size = 'not arranged' }
    try {
        $null = Wait-Until 'a readable title with space for the results' {
            $heading = Find-Element $title ([System.Windows.Automation.ControlType]::Text)
            $back = Find-Element 'Return to diagnostics overview' $button -Visible
            $close = Find-Element 'Close saved SSH group Health' $button -Visible
            $row = Find-Element 'Showing 3 of 3 hosts'
            if (!$heading -or !$back -or !$row) { return }
            $bounds = $heading.Current.BoundingRectangle
            $unit = $back.Current.BoundingRectangle.Height
            $panel = Find-NativeVerticalScroll $row
            $last.size = "heading=$bounds, button height=$unit, visible=$($panel.Current.VerticalViewSize)%"
            $close -and !$heading.Current.IsOffscreen -and $unit -gt 0 -and
                $bounds.Width -ge 3 * $unit -and $bounds.Height -le 2 * $unit -and
                (!$panel -or $panel.Current.VerticalViewSize -gt 0)
        } 6
    } catch { throw "$_ $($last.size)" }
    Select-NativeComboItem 'Filter watch host evidence' 'Regressed' -Close
    $null = Wait-Until 'filtered results' { Find-Element 'Showing 1 of 3 hosts' }
    $name = "Compare watch history for Private amber $([char]0xb7) ops@private-amber:2201"
    $search = @{ scroll = $null }
    $history = Wait-Until 'reachable host history button' {
        $row = Find-Element $name $button
        if ($row -and !$row.Current.IsOffscreen -and $row.Current.IsEnabled) { return $row }
        Move-NativeControlIntoView $row $search
    }
    Invoke-Button $history
    $null = Wait-Until 'entered the visible host history' { Find-Element 'Back to watch comparison' $button -Visible }
} finally {
    Close-FixtureApp $app
}
