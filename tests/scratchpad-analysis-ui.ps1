param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/analysis.ps1')
$edit = [System.Windows.Automation.ControlType]::Edit
$value = [System.Windows.Automation.ValuePattern]::Pattern
$env:W11TERM_OPENROUTER_FIXTURE_PORT = [IO.File]::ReadAllText((Join-Path $State 'port'))
$peer = [IO.File]::ReadAllText((Join-Path $State 'peer'))
$trace = Join-Path $peer 'scratchpad-exec'
$include = 'Include scratchpad results'
$send = 'Send reviewed request'

function Open-RunReview([int]$Index, [string]$Expected) {
    $run = Wait-Until 'only the two shell blocks offer Run beside Copy' {
        $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
        $name = [System.Windows.Automation.PropertyCondition]::new(
            [System.Windows.Automation.AutomationElement]::NameProperty, 'Run in scratchpad')
        $runs = @($root.FindAll([System.Windows.Automation.TreeScope]::Descendants, $name) |
            Where-Object { $_.Current.ControlType -eq $button })
        if ($runs.Count -eq 2 -and $runs[$Index].Current.IsEnabled -and
            (Find-Element 'Copy code block 1' $button) -and (Find-Element 'Copy code block 2' $button) -and
            (Find-Element 'Copy code block 3' $button)) { $runs[$Index] }
    }
    Invoke-Button $run
    $null = Wait-Until "review the selected command '$Expected' before execution" {
        (Read-AnalysisField 'Scratchpad command') -ceq $Expected -and
            (Find-Element 'Run on SSH' $button) -and (Find-Element 'Cancel' $button)
    }
}

function Send-Reviewed([int]$Index) {
    $null = Wait-Until 'explicit model approval is available' { Find-Element $send $button }
    [IO.File]::WriteAllText((Join-Path $State "approved-$Index"), '')
    Click $send
}

function Wait-CheckProgress([switch]$WithWarning) {
    $null = Wait-Until 'live check shows escaped output, byte counts and a running clock' {
        try {
            $labels = (Get-NativeTextLabels) -join ' '
            if (!$labels.Contains('stdout 18 B') -or !$labels.Contains('vmstat-private\u{1b}[0m') -or
                !$labels.Contains(' / 180 s') -or !(Find-Element 'Stop collecting' $button) -or
                (Find-Element $include $button) -or (Find-Element $send $button)) { return $false }
            if ($WithWarning) {
                return $labels.Contains('stderr 19 B') -and $labels.Contains('warning-private\u{202e}x') -and
                    $labels -match '\b[1-9][0-9]* s / 180 s\b' -and !$labels.Contains([char]0x202e) -and
                    !$labels.Contains([char]0x1b)
            }
            !$labels.Contains('warning-private')
        } catch {
            if (!(Test-RetiredNativeProvider $_)) { throw }
        }
    }
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles', ('"' + $profiles + '"'), '--profile', 'palette-ssh', '--cols', '150', '--rows', '40') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-AnalysisWindow
    $ssh = (Sessions | Where-Object label -eq 'palette-ssh').id
    $null = Control @('wait-ssh-connected','--pane',"$ssh",'--timeout','15')
    Run-Palette 'Linux performance triage'
    Click 'Run triage'
    Click ('Review report with OpenRouter' + [char]0x2026)
    Set-MaskedKey 'OpenRouter API key' 'router-only-key'
    Click 'Save OpenRouter key'
    $null = Wait-Until 'router key saved' { Find-Element 'OpenRouter API key saved' }
    Set-Field 'OpenRouter model ID' 'fixture/model'
    Set-Field 'Question or context (optional)' 'What should I check?'
    Click 'Review OpenRouter request'
    Send-Reviewed 0

    Open-RunReview 0 'uptime'
    Click 'Cancel'
    Open-RunReview 0 'uptime'
    Set-Field 'Scratchpad command' 'vmstat 1 5'
    if ([IO.File]::ReadAllText($trace)) { throw 'An unapproved command reached SSH' }
    [IO.File]::WriteAllText((Join-Path $peer 'sample-run'), '')
    Click 'Run on SSH'
    Wait-CheckProgress
    [IO.File]::WriteAllText((Join-Path $peer 'release-stderr'), '')
    Wait-CheckProgress -WithWarning
    Click 'Stop collecting'
    $null = Wait-Until 'stop releases the worker and discards provisional output' {
        (Find-Element 'Stopped collecting. The remote command may still be running.') -and
            !(Find-Element 'Stop collecting' $button) -and !(Find-Element 'Scratchpad') -and
            !((Get-NativeTextLabels) -like '*-private*')
    }
    [IO.File]::WriteAllText((Join-Path $peer 'release-late'), '')
    $null = Wait-Until 'the old command attempted to finish after stop' {
        [IO.File]::Exists((Join-Path $peer 'late-attempted'))
    }
    Open-RunReview 0 'uptime'
    Set-Field 'Scratchpad command' 'uptime -p'
    if ([IO.File]::ReadAllText($trace).Trim() -cne 'vmstat 1 5') { throw 'Expected only the stopped check' }
    [IO.File]::WriteAllText((Join-Path $peer 'first-run'), '')
    Click 'Run on SSH'
    $null = Wait-Until 'first result is local and can be included explicitly' {
        (Find-Element 'Scratchpad') -and (Find-Element '1 result') -and (Find-Element $include $button) -and
            !(Find-Element 'Scratchpad results' $edit) -and !(Find-Element $send $button)
    }
    Open-RunReview 1 'df -h'
    if (([IO.File]::ReadAllLines($trace) -join ',') -cne 'vmstat 1 5,uptime -p') { throw 'Unexpected SSH command history' }
    [IO.File]::WriteAllText((Join-Path $peer 'second-run'), '')
    Click 'Run on SSH'
    $null = Wait-Until 'both results await inclusion, including the nonzero exit' {
        $labels = Get-NativeTextLabels
        ($labels -like '*2 results*') -and ($labels -like '*Check 2*exit 7*') -and
            !(Find-Element 'Scratchpad results' $edit) -and
            !(Find-Element $send $button)
    }
    Set-Field 'Ask a follow-up' 'What do both results mean?'
    $null = Wait-Until 'the default attachment allowance is 256 KiB' {
        (Get-NativeTextLabels) -like '*bytes selected*256 KiB limit*'
    }
    $null = Select-NativeComboItem 'Input limit for this analysis' '512 KiB' -Close
    $null = Wait-Until 'the current review can use a larger allowance' {
        (Get-NativeTextLabels) -like '*bytes selected*512 KiB limit*'
    }
    Click $include
    $null = Wait-Until 'both commands, stdout, stderr and exit status are editable before sharing' {
        $text = Read-AnalysisField 'Scratchpad results'
        $text.Contains('uptime -p') -and $text.Contains('uptime-result') -and $text.Contains('df -h') -and
            $text.Contains('disk-result') -and $text.Contains('disk-warning') -and $text.Contains('exit 7') -and
            !$text.Contains('not a command') -and !$text.Contains('-private') -and
            !$text.Contains('vmstat 1 5') -and !(Find-Element $send $button)
    }
    Click 'Review follow-up'
    Send-Reviewed 1
    $null = Wait-Until 'combined evidence reached the model' { Find-Element 'Combined results reviewed' }
} finally {
    Close-FixtureApp $app
}
