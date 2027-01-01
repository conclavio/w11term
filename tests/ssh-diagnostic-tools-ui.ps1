param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
$fixture = [IO.File]::ReadAllText((Join-Path $State 'fixture-root'))
$missing = Join-Path $fixture 'missing-diagnostic-tool'
$inspection = Join-Path $fixture 'diagnostic-tool-inspection'
$wire = Join-Path $fixture 'keyboard-input.bin'
$copyCombined = 'Copy apt-get install strace sysstat'
$insertCombined = 'Insert apt-get install strace sysstat at SSH prompt'
$individual = 'Individual packages'
$copySysstat = 'Copy apt-get install sysstat'
$insertSysstat = 'Insert apt-get install sysstat at SSH prompt'
$copyStrace = 'Copy apt-get install strace'
$insertStrace = 'Insert apt-get install strace at SSH prompt'
$setup = 'Set up shell integration'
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

function Wait-ToolSuggestions([bool]$NeedsSetup, [switch]$Expanded, [int]$Found = 7) {
    $expected = if ($Expanded) { 'Expanded' } else { 'Collapsed' }
    $null = Wait-Until "combined install, individual packages $expected, shell setup notice = $NeedsSetup" {
        if (!(Find-Element "Ubuntu $([char]0xb7) $Found of 12 tools found") -or
            !(Find-Element $copyCombined $button).Current.IsEnabled -or
            !(Find-Element $insertCombined $button).Current.IsEnabled -or
            (Get-NativeExpander $individual).Current.ExpandCollapseState -ne $expected -or
            [bool](Find-Element $setup) -ne $NeedsSetup) { return }
        if (!$Expanded) {
            return !(Find-Element $copySysstat $button -Visible) -and
                !(Find-Element $copyStrace $button -Visible)
        }
        (Find-Element $copySysstat $button).Current.IsEnabled -and
            (Find-Element $insertSysstat $button).Current.IsEnabled -and
            (Find-Element $copyStrace $button).Current.IsEnabled -and
            (Find-Element $insertStrace $button).Current.IsEnabled
    }
}

function Test-NoInstallOffers {
    !(Get-NativeExpanderElement $individual) -and !(Find-Element $setup) -and
        !(Find-Element $copyCombined $button) -and !(Find-Element $insertCombined $button) -and
        !(Find-Element $copySysstat $button) -and !(Find-Element $insertSysstat $button) -and
        !(Find-Element $copyStrace $button) -and !(Find-Element $insertStrace $button)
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
    if (Test-Path -LiteralPath $inspection) {
        throw 'The diagnostics overview started a tool check without a request'
    }
    Invoke-Button $check
    Wait-ToolSuggestions $false
    Set-NativeExpansion $individual $true
    Wait-ToolSuggestions $false -Expanded
    $report = Control @('check-diagnostic-tools','--pane',"$remotePane")
    if ($report.pane -ne $remotePane -or !$report.connection_generation -or $report.distribution -cne 'Ubuntu' -or
        $report.available.Count -ne 7 -or ($report.missing -join ',') -cne 'strace,mpstat,pidstat,iostat,sar' -or
        ($report.install_commands -join ',') -cne 'apt-get install strace,apt-get install sysstat') {
        throw "Tool inventory does not match the CLI report: $($report | ConvertTo-Json -Compress)"
    }

    # A new probe would overwrite this marker and return an all-tools-present result.
    [IO.File]::WriteAllText($inspection, 'already checked')
    [IO.File]::WriteAllText($missing, '')
    [IO.File]::WriteAllText((Join-Path $fixture 'quiet-resize'), '')
    [IO.File]::WriteAllText($wire, '')
    $peer = (Control @('open-ssh-shell','--pane',"$remotePane",'--connection-generation',"$($report.connection_generation)",'--axis','columns','--activate')).pane
    Wait-Focus $peer
    Wait-Text $peer 'ready'
    Wait-ToolSuggestions $false -Expanded
    # The echo fixture provides no OSC 133 prompt. Insert must not send even a partial command.
    Invoke-Action $insertSysstat
    Wait-ToolSuggestions $true -Expanded
    $null = Control @('focus-pane','--pane',"$remotePane")
    Wait-Focus $remotePane
    Wait-ToolSuggestions $false -Expanded
    $null = Control @('focus-pane','--pane',"$peer")
    Wait-Focus $peer
    Wait-ToolSuggestions $true -Expanded

    $other = (Control @('open','--profile','palette-ssh','--activate')).pane
    Wait-Focus $other
    Wait-Text $other 'ready'
    $null = Wait-Until 'a separate login has no checked tools or insertion notice' {
        (Find-Element 'Check SSH tools').Current.IsEnabled -and (Test-NoInstallOffers) -and
            !(Get-NativeTextLabels | Where-Object { $_ -like '* of 12 tools found' })
    }
    if ([IO.FileInfo]::new($wire).Length -ne 0) { throw 'The rejected insertion sent SSH shell input' }
    if ([IO.File]::ReadAllText($inspection) -cne 'already checked') { throw 'Changing shells repeated the tool check' }
    $null = Control @('focus-pane','--pane',"$localPane")
    Wait-Focus $localPane
    $null = Wait-Until 'inventory hidden on the local shell' {
        !(Find-Element 'Check SSH tools') -and (Test-NoInstallOffers)
    }
    $null = Control @('close-pane','--pane',"$other")
    $null = Control @('close-pane','--pane',"$peer")
    $null = Control @('focus-pane','--pane',"$remotePane")
    Wait-Focus $remotePane
    Wait-ToolSuggestions $false -Expanded
    # A fresh inventory resets the expander even when it suggests the same packages.
    [IO.File]::WriteAllText($missing, 'strace mpstat sar')
    Invoke-Button (Wait-Until 'check again on the same host' { Find-Element 'Check SSH tools' })
    Wait-ToolSuggestions $false -Found 9
    [IO.File]::WriteAllText($missing, '')
    Invoke-Button (Wait-Until 'check after tools are available' { Find-Element 'Check SSH tools' })
    $null = Wait-Until 'tool inventory refresh' {
        (Find-Element "Ubuntu $([char]0xb7) 12 of 12 tools found") -and (Test-NoInstallOffers)
    }
    Invoke-Action 'Close diagnostics overview'

    [IO.File]::WriteAllText($missing, 'perf')
    Run-Palette 'CPU flame graph'
    Invoke-Action 'Capture from SSH'
    Set-Field 'Duration in seconds' '2'
    Set-Field 'Linux process ID' '42'
    Invoke-Action 'Review CPU profile'
    Assert-Help 'perf' 'apt-get install linux-tools-common "linux-tools-$(uname -r)"' -CheckPane
    $modern = Join-Path $fixture 'ubuntu-linux-perf'
    [IO.File]::WriteAllText($modern, '')
    [IO.File]::WriteAllText($missing, 'perf')
    $report = Control @('check-diagnostic-tools','--pane',"$remotePane")
    if ($report.distribution -cne 'Ubuntu' -or ($report.install_commands -join ',') -cne 'apt-get install linux-perf') {
        throw 'Unexpected perf advice for Ubuntu 26.04'
    }
    Invoke-Action 'Review CPU profile'
    Assert-Help 'perf' 'apt-get install linux-perf'
    [IO.File]::Delete($modern)
    $denied = Join-Path $fixture 'profile-denied'
    [IO.File]::WriteAllText($denied, '')
    Invoke-Action 'Review CPU profile'
    $null = Wait-Until 'perf installed but sampling denied before choosing a destination' {
        ((Get-NativeTextLabels) -match 'The host denied perf recording for this SSH account') -and
            !(Find-Element 'Copy perf install command' $button) -and
            !(Find-Element 'Record CPU profile' $button) -and
            !(Find-Element 'Save JSON report alongside capture')
    }
    [IO.File]::Delete($denied)
    Invoke-Action 'Review CPU profile'
    Wait-Ready 'perf' 'Record CPU profile'
    if ((Get-NativeTextLabels) -match 'The host denied perf recording') {
        throw 'The previous access error remained after a successful review'
    }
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
