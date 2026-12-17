param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
$fixture = [IO.File]::ReadAllText((Join-Path $State 'fixture-root'))
$missing = Join-Path $fixture 'missing-diagnostic-tool'
$edit = [System.Windows.Automation.ControlType]::Edit
$value = [System.Windows.Automation.ValuePattern]::Pattern

function Invoke-Action([string]$Name) {
    Invoke-Button (Wait-Until "enabled '$Name'" {
        $item = Find-Element $Name $button
        if ($item -and $item.Current.IsEnabled) { $item }
    })
}

function Set-Field([string]$Name, [string]$Text) {
    $field = Wait-Until "editable '$Name'" { Find-Element $Name $edit }
    $field.GetCurrentPattern($value).SetValue($Text)
    $null = Wait-Until "updated '$Name'" {
        (Find-Element $Name $edit).GetCurrentPattern($value).Current.Value -ceq $Text
    }
}

function Assert-Help([string]$Tool, [string]$Command, [switch]$CheckPane) {
    # Check the exact suggested command without touching the system clipboard.
    $copy = "Copy $Tool install command"
    $null = Wait-Until "copyable $Tool advice for Ubuntu root" {
        (Find-Element $copy $button).Current.IsEnabled -and
            ((Get-NativeTextLabels) -split '\r?\n') -ccontains $Command
    }
    if ($CheckPane) {
        $null = Control @('focus-pane','--pane',"$localPane")
        Wait-Focus $localPane
        $null = Wait-Until "$Tool advice is hidden on the local pane" {
            !(Find-Element $copy $button) -and
                ((Get-NativeTextLabels) -split '\r?\n') -cnotcontains $Command
        }
        $null = Control @('focus-pane','--pane',"$remotePane")
        Wait-Focus $remotePane
    }
    [IO.File]::WriteAllText($missing, '')
}

function Wait-Ready([string]$Tool, [string]$Action) {
    $null = Wait-Until "retry succeeds without stale $Tool advice" {
        (Find-Element $Action $button).Current.IsEnabled -and !(Find-Element "Copy $Tool install command" $button)
    }
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','"Palette PowerShell"') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $localPane = (Control @('list')).sessions[0].id
    $remotePane = (Control @('open','--profile','palette-ssh','--activate')).pane
    Wait-Focus $remotePane
    $null = Control @('wait-ssh-connected','--pane',"$remotePane",'--timeout','15')

    [IO.File]::WriteAllText($missing, 'mpstat sar pidstat iostat strace')
    Run-Palette 'Diagnostics overview'
    $check = Wait-Until 'on-demand diagnostic tool check' { Find-Element 'Check SSH tools' }
    if (Test-Path -LiteralPath (Join-Path $fixture 'diagnostic-tool-inspection')) {
        throw 'The diagnostics overview started a tool check without a request'
    }
    Invoke-Button $check
    $copySysstat = 'Copy apt-get install sysstat'
    $null = Wait-Until 'grouped tool suggestions' {
        (Find-Element $copySysstat $button) -and (Find-Element 'Copy apt-get install strace' $button)
    }
    $report = Control @('check-diagnostic-tools','--pane',"$remotePane")
    if ($report.pane -ne $remotePane -or !$report.connection_generation -or $report.distribution -cne 'Ubuntu' -or
        $report.available.Count -ne 7 -or ($report.missing -join ',') -cne 'strace,mpstat,pidstat,iostat,sar' -or
        ($report.install_commands -join ',') -cne 'apt-get install strace,apt-get install sysstat') {
        throw "Tool inventory does not match the CLI report: $($report | ConvertTo-Json -Compress)"
    }
    $null = Control @('focus-pane','--pane',"$localPane")
    Wait-Focus $localPane
    $null = Wait-Until 'inventory hidden on the local shell' {
        !(Find-Element $copySysstat) -and !(Find-Element 'Check SSH tools')
    }
    [IO.File]::WriteAllText($missing, '')
    $null = Control @('focus-pane','--pane',"$remotePane")
    Wait-Focus $remotePane
    Invoke-Button (Wait-Until 'check again on the same host' { Find-Element 'Check SSH tools' })
    $null = Wait-Until 'tool inventory refresh' {
        (Find-Element "Ubuntu $([char]0xb7) 12 of 12 tools found") -and !(Find-Element $copySysstat)
    }
    Invoke-Action 'Close diagnostics overview'

    [IO.File]::WriteAllText($missing, 'perf')
    Run-Palette 'CPU flame graph'
    Invoke-Action 'Capture from SSH'
    Set-Field 'Duration in seconds' '2'
    Set-Field 'Linux process ID' '42'
    Invoke-Action 'Review CPU profile'
    Assert-Help 'perf' 'apt-get install linux-tools-common "linux-tools-$(uname -r)"' -CheckPane
    Invoke-Action 'Review CPU profile'
    Wait-Ready 'perf' 'Record CPU profile'
    Invoke-Action 'Close CPU flame graph'

    [IO.File]::WriteAllText($missing, 'tcpdump')
    Run-Palette 'Packet capture'
    Assert-Help 'tcpdump' 'apt-get install tcpdump' -CheckPane
    Invoke-Action 'List capture interfaces'
    Wait-Ready 'tcpdump' 'Review packet capture'
    # A package can disappear between interface discovery and review.
    [IO.File]::WriteAllText($missing, 'tcpdump')
    Invoke-Action 'Review packet capture'
    Assert-Help 'tcpdump' 'apt-get install tcpdump'
    Invoke-Action 'Review packet capture'
    Wait-Ready 'tcpdump' ('Capture and save' + [char]0x2026)
    Invoke-Action 'Close packet capture'

    [IO.File]::WriteAllText($missing, 'strace')
    Run-Palette 'Syscall trace viewer'
    Invoke-Action ('Capture over SSH' + [char]0x2026)
    Set-Field 'Linux executable' '/bin/sh'
    Invoke-Action 'Review syscall capture'
    Assert-Help 'strace' 'apt-get install strace'
    Invoke-Action 'Review syscall capture'
    Wait-Ready 'strace' ('Trace and save' + [char]0x2026)
} catch {
    throw "$_ at $($_.ScriptStackTrace)"
} finally {
    Close-FixtureApp $app
}
