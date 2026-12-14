param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/analysis.ps1')
$edit = [System.Windows.Automation.ControlType]::Edit
$value = [System.Windows.Automation.ValuePattern]::Pattern
$env:W11TERM_OPENROUTER_FIXTURE_PORT = [IO.File]::ReadAllText((Join-Path $State 'port'))
$env:W11TERM_TEST_COPY_FILE = Join-Path $State 'clipboard-write'
$providerKey = 'sk-or-v1-w11term-fixture'
$preview = 'OpenRouter request preview'
$analyze = 'Review process memory with OpenRouter' + [char]0x2026
$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh','--cols','120','--rows','32') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-AnalysisWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $windowId = ((Control @('list-windows')).windows | Select-Object -First 1).window_id
    $pane = (Sessions | Where-Object label -eq 'palette-ssh').id
    Wait-Focus $pane
    $null = Control @('wait-ssh-connected','--pane',"$pane",'--timeout','15')
    Invoke-NativeMenuAction 'Tab menu' 'SSH Health'
    Click 'Processes'
    Click 'Inspect PID 42'
    $null = Wait-Until 'private process details' { Find-Element '/usr/bin/worker' }
    Click 'Inspect process memory'
    $null = Wait-Until 'the local view shows the group path' { Find-Element '/system.slice/test-worker.service' }
    Click $analyze
    $null = Wait-Until 'memory preview is editable without approval' {
        (Read-AnalysisField $preview).Contains('Resident (RSS) = 4194304') -and
            !(Find-Element 'Send reviewed request' $button)
    }
    Set-MaskedKey
    Click 'Save OpenRouter key'
    $null = Wait-Until 'saved fixture key' { Find-Element 'OpenRouter API key saved' }
    Set-Field 'OpenRouter model ID' 'fixture/model'
    Set-Field $preview ((Read-AnalysisField $preview).TrimEnd() + ' edited before approval')
    Set-Field 'Question or context (optional)' 'Which limit matters?'
    Click 'Review OpenRouter request'
    $null = Wait-Until 'explicit approval available' { Find-Element 'Send reviewed request' $button }
    [IO.File]::WriteAllText((Join-Path $State 'approved-0'), '')
    Click 'Send reviewed request'
    $null = Wait-Until 'memory reply has no inherited SSH target' {
        (Find-Element 'Memory answer received') -and (Find-Element 'Link SSH pane' $button)
    }
    $file = Join-Path $State 'private-report.json'
    $null = Control @('open-diagnostic','--window',"$windowId",'--kind','health-process-memory','--file',$file)
    $null = Wait-Until 'saved sample' { Find-Element 'Saved SSH process memory' }
    Click $analyze
    $null = Wait-Until 'saved report preserves stale status and zero without identifiers' {
        $text = Read-AnalysisField $preview
        $text.Contains('Stale reading') -and $text.Contains('Resident (RSS) = 524288') -and
            $text.Contains('(PSS) = 0') -and $text.Contains('Cgroup v2 unavailable') -and
            $text -notmatch 'private-|91827|51923|2025-04-05|4194304' -and
            !(Find-Element 'Send reviewed request' $button)
    }
    $other = Join-Path $State 'private-second.json'
    $null = Control @('open-diagnostic','--window',"$windowId",'--kind','health-process-memory','--file',$file,'--compare-with',$other)
    $null = Wait-Until 'memory comparison' { Find-Element 'SSH process memory comparison' }
    (Wait-CheckBox 'Changes only' Off).Toggle()
    $null = Wait-CheckBox 'Changes only' On
    Click 'Swap Before and After memory reports'
    $null = Wait-Until 'swapped comparison' {
        (Get-NativeTextLabels) -like 'Before 1.0 MiB*After 512.0 KiB*'
    }
    Click ('Review memory comparison with OpenRouter' + [char]0x2026)
    $null = Wait-Until 'comparison respects swapped sides and the filter without paths or identifiers' {
        $text = Read-AnalysisField $preview
        $text.Contains('Different endpoint') -and $text.Contains('After is stale') -and
            $text.Contains('After minus Before = -15000 ms') -and $text.Contains('Changes only') -and
            $text.Contains('VmRSS = 1048576 B') -and $text.Contains('524288 B (-524288 B)') -and
            $text.Contains('Pss = unknown') -and $text -notmatch 'private-|other-host|17773|91827|VmSwap|2025-' -and
            !(Find-Element 'Send reviewed request' $button)
    }
    Click 'Review OpenRouter request'
    Set-NativeExpansion 'Instructions to the model' $true
    $null = Wait-Until 'comparison has its own review instructions' {
        (Find-Element 'Send reviewed request' $button) -and
            ((Get-NativeTextLabels) -like '*Compare the Before and After Linux process memory samples*')
    }
    $recording = Join-Path $State 'private-history.json'
    $null = Control @('open-diagnostic','--window',"$windowId",'--kind','health-process-memory-history','--file',$recording)
    $null = Wait-Until 'recorded memory analysis starts at the peak' {
        (Find-Element 'Saved SSH process memory history') -and (Find-Element '8.0 MiB')
    }
    $timeline = 'Review memory recording with OpenRouter' + [char]0x2026
    $dot = ' ' + [char]0xb7 + ' '
    Select-NativeComboItem 'Process memory history sample' "+5 s${dot}No reading" -Close
    $null = Wait-Until 'a gap cannot be submitted as the selected measurement' {
        (Find-Element 'No reading was recorded for this sample.') -and !(Find-Element $timeline $button)
    }
    Select-NativeComboItem 'Process memory history sample' "+0 s${dot}RSS 4.0 MiB" -Close
    Click $timeline
    $null = Wait-Until 'selected detail travels with all scheduled rows and the missing interval' {
        $text = Read-AnalysisField $preview
        $text.Contains('Selected sample at +0 s') -and $text.Contains('+5 s | Missing sample') -and
            $text.Contains('+10 s | 8388608 | ? | 0 | G2') -and
            $text.Contains('+0 s | 4194304 | 1572864 | 0 | G1') -and
            $text.Contains('Resident (RSS) = 4194304') -and
            $text -notmatch 'private-|other-host|17773|91827|2025-|test-worker|system.slice|Resident \(RSS\) = 8388608' -and
            !(Find-Element 'Send reviewed request' $button)
    }
    if (Test-Path -LiteralPath $env:W11TERM_TEST_COPY_FILE) { throw 'Review wrote to clipboard' }
} finally {
    Close-FixtureApp $app
}
