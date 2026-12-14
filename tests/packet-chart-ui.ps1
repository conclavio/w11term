param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/analysis.ps1')
. (Join-Path $PSScriptRoot 'support/sidebar-divider.ps1')
$combo = [System.Windows.Automation.ControlType]::ComboBox
$dot = ' ' + [char]0xb7 + ' '

function Get-Boundary([string]$Name) {
    $control = Find-Element $Name $combo
    if ($control) {
        $items = @($control.GetCurrentPattern([System.Windows.Automation.SelectionPattern]::Pattern).Current.GetSelection())
        if ($items.Count -eq 1) { $items[0].Current.Name }
    }
}

function Select-ChartRange([string]$Name, [int]$From, [int]$To) {
    # The synthetic captures span 62 bins of 32.768 ms. Resolve the bar
    # centers from physical UIA bounds so display scaling can vary.
    $scale = [FixtureMessages]::GetDpiForWindow($window) / 96.0
    $layoutCheck = @{ ready = [Diagnostics.Stopwatch]::new(); previous = '' }
    $box = Wait-Until "fully visible $Name chart" {
        $chart = Find-Element "$Name packet timeline chart"
        if (!$chart) { return }
        $rect = $chart.Current.BoundingRectangle
        $pane = Find-NativeVerticalScroll $chart
        if (!$pane) { return }
        $script:chartInfo = "$Name $rect, scale $scale, scroll $($pane.Current.VerticalScrollPercent)"
        if ($chart.Current.IsOffscreen -or $rect.Height -lt 67*$scale) {
            if ($layoutCheck.previous -ne 'scroll') {
                $pane.SetScrollPercent(-1, 0)
                $layoutCheck.previous = 'scroll'
            } elseif ($pane.Current.VerticalScrollPercent -lt 100) {
                $pane.Scroll([System.Windows.Automation.ScrollAmount]::NoAmount, [System.Windows.Automation.ScrollAmount]::SmallIncrement)
            }
            return
        }
        $signature = "$([int]$rect.Left),$([int]$rect.Top),$([int]$rect.Width)"
        if ($layoutCheck.previous -ne $signature) {
            $layoutCheck.previous = $signature
            $layoutCheck.ready.Restart()
            return
        }
        if ($layoutCheck.ready.ElapsedMilliseconds -lt 300) { return }
        $pixels = [CursorCellProbe]::TryReadVisiblePixels($window, [int]$rect.Left+1, [int]($rect.Top+0.65*$rect.Height), 24, 1)
        if ($pixels -and @($pixels | Sort-Object -Unique).Count -ge 2) { $rect }
    }
    $y = [int]($box.Top + 0.65 * $box.Height)
    $x = [int]($box.Left + ($From + 0.5) * $box.Width / 62)
    $end = [int]($box.Left + ($To + 0.5) * $box.Width / 62)
    # Absolute pointer coordinates are rounded by the virtual desktop. Check
    # the chart interval and row before pressing.
    $inCell = {
        param([int]$Index)
        $pos = [SidebarInput]::Position()
        [Math]::Floor(($pos.X - $box.Left) * 62 / $box.Width) -eq $Index -and
            [Math]::Abs($pos.Y - $y) -lt 3 -and [FixtureMessages]::HasForegroundInput($window)
    }
    try {
        # Wait for a stable pointer and verify the fixture owns each move.
        # Only positioning can repeat. A press or a drag is never retried.
        $motion = @{ last = $null; attempts = 0 }
        $null = Wait-Until 'pointer settles in requested cell' {
            if ($motion.attempts -and (& $inCell $From)) { return $true }
            $pos = [SidebarInput]::Position()
            if ($motion.last -eq "$($pos.X),$($pos.Y)" -and $motion.attempts -lt 3 -and
                [FixtureMessages]::HasForegroundInput($window)) {
                if (![SidebarInput]::MoveInWindow($window, $x, $y)) { throw 'Chart outside fixture' }
                $script:lastTarget = @($x, $y)
                $motion.attempts++
            }
            $motion.last = "$($pos.X),$($pos.Y)"
        } 4
    } catch {
        $pos = [SidebarInput]::Position()
        throw "$_ $Name ($x,$y), actual ($($pos.X),$($pos.Y)), bounds $box, DPI $([FixtureMessages]::GetDpiForWindow($window))"
    }
    $script:chartInfo = "$Name ($x,$y) -> $end, bounds $box, scale $scale"
    $preview = {
        param([int]$Column)
        $height = [int][Math]::Ceiling(5 * $scale)
        $sampleX = [int]($box.Left + ($Column + 0.5) * $box.Width / 62)
        $pixels = [CursorCellProbe]::TryReadVisiblePixels($window, $sampleX, [int]$box.Bottom - $height, 1, $height)
        foreach ($pixel in $pixels) {
            $color = [Drawing.Color]::FromArgb($pixel)
            if ($color.R -gt $color.B + 50 -and $color.G -gt $color.B + 15) { return $true }
        }
    }
    if (!(& $inCell $From) -or ![SidebarInput]::Left($true)) { throw 'Could not press the packet chart' }
    try {
        if ($From -ne $To) {
            $null = Wait-Until 'drag preview starts on the pressed bar' { & $preview $From } 4
            if (![SidebarInput]::MoveInWindow($window, $end, $y)) { throw 'Drag target outside fixture' }
            $script:lastTarget = @($end, $y)
            $null = Wait-Until 'drag reaches its endpoint' { & $inCell $To } 3
            $null = Wait-Until 'preview spans the middle of the drag' { & $preview ([int](($From + $To) / 2)) } 4
            if ((Get-Boundary 'Compared timeline range end') -cne '+0.032768 s') {
                throw 'Chart changed the committed selection before release'
            }
        }
    } finally { $null = [SidebarInput]::Left($false) }
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles', ('"' + $profiles + '"'), '--demo', '--cols', '94', '--rows', '24') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
$previous = [SidebarInput]::Position()
$lastTarget = $null
$chartInfo = 'Preparing comparison window'
$start = 'Compared timeline intervals'
$end = 'Compared timeline range end'
try {
    $window = Wait-AnalysisWindow
    Show-CursorWindow
    $null = [CursorCellProbe]::PositionDialog($window, 16, 16)
    $id = ((Control @('list-windows')).windows | Select-Object -First 1).window_id
    $null = Control @('open-diagnostic','--window',"$id",'--kind','packet-capture','--file',(Join-Path $State 'before.pcap'),'--compare-with',(Join-Path $State 'after.pcap'))
    Set-NativeExpansion 'Elapsed packet timeline' $true
    $null = Wait-Until 'range controls' { Find-Element $end $combo }
    $null = Wait-Until 'initial peak' { (Get-Boundary $end) -ceq '+0.032768 s' }
    Select-ChartRange 'After' 31 0
    $null = Wait-Until 'a reverse drag selects both recordings including missing coverage' {
        (Get-Boundary $start) -ceq '+0.000 to +0.032768 s' -and
        (Get-Boundary $end) -ceq '+1.048576 s' -and
        (Find-Element "Before interval${dot}2 packets${dot}116 captured bytes") -and
        (Find-Element "After interval${dot}2 packets${dot}116 captured bytes${dot}31 of 32 intervals with timestamped coverage")
    }
    Select-ChartRange 'Before' 30 30
    $null = Wait-Until 'click reduces the selection to a single interval' {
        (Get-Boundary $start) -ceq '+0.98304 to +1.015808 s' -and
        (Get-Boundary $end) -ceq '+1.015808 s' -and
        (Find-Element "After interval${dot}1 packets${dot}58 captured bytes")
    }
} catch {
    $labels = Get-NativeTextLabels | Where-Object { $_ -like '* interval *' }
    throw "$_ $chartInfo. Controls $(Get-Boundary $start) / $(Get-Boundary $end). Found: $($labels -join ' / ')"
} finally {
    $pos = [SidebarInput]::Position()
    if ($lastTarget -and [Math]::Abs($pos.X - $lastTarget[0]) -lt 3 -and [Math]::Abs($pos.Y - $lastTarget[1]) -lt 3) {
        $null = [SidebarInput]::SetPhysicalCursorPos($previous.X, $previous.Y)
    }
    Close-FixtureApp $app
}
