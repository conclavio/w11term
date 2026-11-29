[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/ssh-log-follow.ps1')

$fixture = [IO.File]::ReadAllText((Join-Path $State 'fixture-root'))
$trace = Join-Path $fixture 'docker-trace'
$mode = Join-Path $fixture 'docker-mode'
$release = Join-Path $fixture 'docker-release'
$followTrace = Join-Path $fixture 'live-log-trace'
$followOutput = Join-Path $fixture 'live-log-output'

function Click-Docker([string]$Name) {
    Invoke-Button (Wait-Until "enabled '$Name'" {
        $item = Find-Element $Name $button -Visible
        if ($item -and $item.Current.IsEnabled) { $item }
    })
}

function Assert-LiveShell([string]$Marker) {
    $encoded = [Convert]::ToBase64String([Text.Encoding]::ASCII.GetBytes("`r`n$Marker`r`n"))
    $null = Control @('send-text','--pane',"$remote",'--no-paste','--base64',$encoded)
    $null = Control @('wait-for-text','--pane',"$remote",'--timeout','3',$Marker)
}

function Get-ContainerLogDocument {
    $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
    $id = [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::AutomationIdProperty, 'ssh-inventory-log')
    $element = $root.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $id)
    $pattern = $null
    if ($element -and $element.TryGetCurrentPattern([System.Windows.Automation.TextPattern]::Pattern, [ref]$pattern)) {
        @{ Element = $element; Text = $pattern.DocumentRange.GetText(-1) }
    }
}

function Get-ContainerLog {
    (Get-ContainerLogDocument).Text
}

function Has-BothStreams {
    $text = Get-ContainerLog
    if (!$text) { return $false }
    $first = $text.IndexOf('first docker stdout')
    $middle = $text.IndexOf('middle docker stderr')
    $last = $text.IndexOf('last docker stdout')
    return $first -ge 0 -and $middle -gt $first -and $last -gt $middle
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $remote = (Control @('list')).sessions[0].id
    $null = Control @('wait-ssh-connected','--pane',"$remote",'--timeout','15')
    Invoke-Button (Get-NativeMenuAction 'Tab menu' 'SSH Health')
    Click-Docker 'Docker containers'
    $null = Wait-Until 'Docker inventory is waiting for the peer' {
        Get-Content -LiteralPath $trace | Where-Object { $_ -like '*docker container ls *' } | Select-Object -First 1
    }
    Assert-LiveShell 'shell-before-docker-list/'
    [IO.File]::WriteAllText($mode, 'ok')
    [IO.File]::WriteAllText($release, '')
    $null = Wait-Until 'running and stopped containers are both listed' {
        (Find-Element '2 of 2 containers') -and (Find-Element 'Logs for web-shadow' $button)
    }
    $field = Wait-Until 'Docker filter' { Find-Element 'Filter Docker containers' }
    $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('nginx restarting')
    $null = Wait-Until 'container filter combines image and state' { Find-Element '1 of 2 containers' }
    Click-Docker 'Logs for web'
    $null = Wait-Until 'stdout and stderr appear in SSH arrival order' { Has-BothStreams }
    $winter = Local-LogTimestamp '2026-01-01T00:05:00Z' '.001020300'
    $summer = Local-LogTimestamp '2026-07-01T00:05:00Z' '.000000010'
    $null = Wait-Until 'Docker logs preserve precision in both Windows seasonal offsets' {
        $text = Get-ContainerLog
        $text -and $text.Contains("$winter first docker stdout") -and $text.Contains("$summer middle docker stderr")
    }
    $id = [IO.File]::ReadAllText((Join-Path $fixture 'docker-id'))
    $null = Wait-Until 'full selected container ID is visible' { Find-Element "ID $id" }
    $query = Wait-Until 'container log search field' { Find-Element 'Find in container logs' }
    $value = [System.Windows.Automation.ValuePattern]::Pattern
    $toggle = [System.Windows.Automation.TogglePattern]::Pattern
    $clockName = 'Windows local timestamps'
    $checkBoxType = [System.Windows.Automation.ControlType]::CheckBox
    $dot = ' ' + [char]0xb7 + ' '
    $query.GetCurrentPattern($value).SetValue($winter)
    Click-Docker 'Find'
    $timeMatch = "Match 1 of 1${dot}line 1"
    $null = Wait-Until 'Find uses the displayed Windows timestamp' { Find-Element $timeMatch }
    (Find-Element $clockName $checkBoxType).GetCurrentPattern($toggle).Toggle()
    $null = Wait-Until 'the source timestamp returns and the stale match clears' {
        $text = Get-ContainerLog
        $text -and $text.Contains('2026-01-01T00:05:00.001020300Z first docker stdout') -and
            !(Find-Element $timeMatch)
    }
    (Find-Element $clockName $checkBoxType).GetCurrentPattern($toggle).Toggle()
    $query = Wait-Until 'container log search after switching the timestamp format' { Find-Element 'Find in container logs' }
    $query.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('docker (stdout|stderr)$')
    $regex = Wait-Until 'log regex toggle' { Find-Element 'Regex' ([System.Windows.Automation.ControlType]::CheckBox) }
    $regex.GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern).Toggle()
    Click-Docker 'Find'
    $null = Wait-Until 'regex searches both streams in one snapshot' { Find-Element "Match 1 of 3${dot}line 1" }
    Click-Docker 'Next match'
    $stderrMatch = "Match 2 of 3${dot}line 2"
    $null = Wait-Until 'next match reaches the stderr line' { Find-Element $stderrMatch }
    [IO.File]::WriteAllText($mode, 'daemon-denied')
    Click-Docker 'Refresh container logs'
    $null = Wait-Until 'daemon error is visible and prior logs are retained' {
        $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
        $condition = [System.Windows.Automation.PropertyCondition]::new(
            [System.Windows.Automation.AutomationElement]::ControlTypeProperty,
            [System.Windows.Automation.ControlType]::Text)
        $names = @($root.FindAll([System.Windows.Automation.TreeScope]::Descendants, $condition) |
            ForEach-Object { $_.Current.Name })
        ($names -like '*daemon permission denied*') -and (Find-Element $stderrMatch) -and (Has-BothStreams)
    }
    Assert-LiveShell 'shell-after-docker-log-denial/'
    Click-Docker 'Back to containers'
    $null = Wait-Until 'the same filter returns from logs' { Find-Element '1 of 2 containers' }
    Click-Docker 'Back to Health'
    $null = Wait-Until 'systemd remains accessible from Health' { Find-Element 'Systemd services' $button }
    [IO.File]::WriteAllText($mode, 'ok')
    Click-Docker 'Docker containers'
    $null = Wait-Until 'Docker inventory reopened for follow' { Find-Element 'Logs for web' $button }
    Click-Docker 'Logs for web'
    $null = Wait-Until 'reopened container snapshot' { Has-BothStreams }
    Click-Docker 'Follow log'
    $channel = Wait-LiveLogChannel $followTrace 1
    $liveStamp = Local-LogTimestamp '2026-07-01T00:06:00Z' '.000000010'
    $null = Wait-Until 'both Docker streams appear in follow mode' {
        $text = Get-ContainerLog
        $text -and $text.Contains("$liveStamp docker follow stdout") -and $text.Contains('docker follow stderr')
    }
    $burst = (1..2200 | ForEach-Object { "docker volume line $_" }) -join "`n"
    [IO.File]::AppendAllText($followOutput, "$burst`n")
    Assert-LiveShell 'shell-during-docker-follow/'
    $null = Wait-Until 'bounded live viewer scrolls to the newest lines' {
        $log = Get-ContainerLogDocument
        if ($log -and (Find-Element 'Older lines dropped from the live buffer')) {
            $scroll = Find-NativeVerticalScroll $log.Element
            $log.Text.Contains('docker volume line 2200') -and $scroll -and $scroll.Current.VerticalScrollPercent -ge 99.5
        }
    }
    $local = (Control @('open','--profile','Palette PowerShell','--activate')).pane
    $null = Wait-Until 'PowerShell becomes the active pane' { (Sessions | Where-Object id -eq $local).active }
    Wait-LiveLogClose $followTrace $channel
    if (Find-Element 'Container logs') { throw 'The old container log survived switching to PowerShell' }
    Click-Docker 'Close SSH Health'
} catch {
    throw "$($_.Exception.Message)$([char]10)$($_.ScriptStackTrace)"
} finally {
    Close-FixtureApp $app
}
