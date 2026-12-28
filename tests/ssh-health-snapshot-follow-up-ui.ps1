param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/analysis.ps1')
. (Join-Path $PSScriptRoot 'support/inspection-logs.ps1')

$edit = [System.Windows.Automation.ControlType]::Edit
$value = [System.Windows.Automation.ValuePattern]::Pattern
$providerKey = 'sk-or-v1-w11term-fixture'
$env:W11TERM_OPENROUTER_FIXTURE_PORT = [IO.File]::ReadAllText((Join-Path $State 'port'))
$fixture = [IO.File]::ReadAllText((Join-Path $State 'fixture-root'))
$dot = ' ' + [char]0xb7 + ' '
$preview = 'OpenRouter request preview'
$review = 'Review service snapshot with OpenRouter' + [char]0x2026
$unit = "Canonical unit$($dot)worker@canonical.service"
$question = 'What changed in this reading?'

function Update-ServiceReading([string]$Name, [int]$Restarts) {
    $lines = @(
        "Id=$Name", "Names=$Name worker@demo.service", 'LoadState=loaded', 'ActiveState=failed',
        'Result=exit-code', 'StatusText=secret-marker', "NRestarts=$Restarts", 'MemoryCurrent=1048576'
    )
    [IO.File]::WriteAllLines((Join-Path $fixture 'service-details-output'), [string[]]$lines)
    Click 'Refresh service details'
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-AnalysisWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $pane = (Control @('list')).sessions[0].id
    $null = Control @('wait-ssh-connected','--pane',"$pane",'--timeout','15')
    Invoke-NativeMenuAction 'Tab menu' 'SSH Health'
    Click 'Systemd services'
    Click 'Inspect service worker@demo.service'
    Click $review
    if (!(Read-AnalysisField $preview).Contains('NRestarts=1')) { throw 'Missing first service measurement' }
    Set-MaskedKey
    Click 'Save OpenRouter key'
    $null = Wait-Until 'fixture key saved' { Find-Element 'OpenRouter API key saved' }
    Set-Field 'OpenRouter model ID' 'fixture/model'
    Set-Field 'Question or context (optional)' 'Is this service healthy?'
    Click 'Review OpenRouter request'
    $null = Wait-Until 'review of first snapshot' { Find-Element 'Send reviewed request' $button }
    [IO.File]::WriteAllText((Join-Path $State 'approved-0'), 'yes')
    Click 'Send reviewed request'
    $null = Wait-Until 'first snapshot reply' { Find-Element 'Initial service received' }
    Set-Field 'Ask a follow-up' $question
    Click 'Review follow-up'
    $null = Wait-Until 'a plain follow-up has a review' { Find-Element 'Send reviewed request' $button }
    Click 'Go back in active view'
    Wait-Focus $pane
    $null = Wait-Until 'unchanged service still has the original review' {
        (Find-Element $unit) -and (Find-Element 'Return to snapshot review' $button)
    }
    Click 'Use inspection as baseline'
    $null = Wait-Until 'first measurement pinned' { Find-Element 'Clear inspection baseline' $button }
    if (Find-Element 'Service journal between inspections' $button) { throw 'One sample has no interval' }
    # A failed refresh must not become the comparison baseline.
    $mode = Join-Path $fixture 'service-details-mode'
    [IO.File]::WriteAllText($mode, 'different')
    Click 'Refresh service details'
    $null = Wait-Until 'refused unit retains a labeled prior result' {
        (Get-NativeTextLabels | Where-Object { $_.Contains('Previous result') }) -and
            !(Get-NativeExpander 'Changes since last inspection') -and
            !(Get-NativeExpander 'Changes since pinned inspection') -and
            !(Find-Element 'Service journal between inspections' $button) -and
            !(Find-Element 'Use inspection as baseline' $button)
    }
    [IO.File]::WriteAllText($mode, 'ok')
    Update-ServiceReading 'worker@canonical.service' 2
    $arrow = ' ' + [char]0x2192 + ' '
    Set-NativeExpansion 'Changes since pinned inspection' $true
    $null = Wait-Until 'first successful refresh keeps the pin' {
        ((Get-NativeTextLabels) -join ' ').Contains("Restarts$($dot)1$($arrow)2 (+1)")
    }
    Set-NativeExpansion 'Changes since pinned inspection' $false
    Update-ServiceReading 'worker@canonical.service' 4
    Set-NativeExpansion 'Changes since pinned inspection' $true
    $null = Wait-Until 'the baseline survives multiple successful refreshes' {
        $rows = (Get-NativeTextLabels) -join ' '
        $rows.Contains("State$($dot)active$($arrow)failed") -and
            $rows.Contains("Restarts$($dot)1$($arrow)4 (+3)") -and
            $rows.Contains("Memory$($dot)Unavailable$($arrow)1.0 MiB")
    }
    Test-InspectionLog service 'worker@canonical.service'
    Click 'Clear inspection baseline'
    Set-NativeExpansion 'Changes since last inspection' $true
    $null = Wait-Until 'clearing the pin immediately restores the previous successful reading' {
        $rows = (Get-NativeTextLabels) -join ' '
        $rows.Contains("Restarts$($dot)2$($arrow)4 (+2)") -and
            !$rows.Contains("State$($dot)active$($arrow)failed")
    }
    Test-InspectionLog service 'worker@canonical.service'
    Invoke-NativeMenuAction 'Review updated snapshot' 'Attach snapshot to follow-up'
    $null = Wait-Until 'the new reading preserves the question and clears the old approval' {
        $text = Read-AnalysisField $preview
        $text.Contains('NRestarts=4') -and $text.Contains('MemoryCurrent=1048576') -and
            $text -notmatch 'worker@|secret-marker|NRestarts=1' -and
            (Read-AnalysisField 'Ask a follow-up') -ceq $question -and
            !(Find-Element 'Send reviewed request' $button) -and
            !(Find-Element 'Attach latest command output' $button) -and
            (Find-Element 'Remove Health snapshot' $button)
    }
    Set-Field $preview 'ActiveState=failed NRestarts=4'
    Click 'Review follow-up'
    $null = Wait-Until 'edited snapshot ready to send' { Find-Element 'Send reviewed request' $button }
    [IO.File]::WriteAllText((Join-Path $State 'approved-1'), 'yes')
    Click 'Send reviewed request'
    $null = Wait-Until 'the provider got both readings' { Find-Element 'Service comparison received' }
    Click 'Go back in active view'
    Wait-Focus $pane
    $null = Wait-Until 'Back returns to the updated reading' {
        (Find-Element $unit) -and (Find-Element 'Return to snapshot review' $button)
    }
    Set-NativeExpansion 'Changes since last inspection' $true
    Click ('Review comparison' + [char]0x2026)
    $null = Wait-Until 'separate comparison of the last two readings with no identifiers' {
        $text = Read-AnalysisField $preview
        $text.Contains("Before$($dot)Previous inspection") -and
            $text.Contains("After$($dot)Current inspection") -and
            $text.Contains('NRestarts=2') -and $text.Contains('NRestarts=4') -and
            $text -notmatch 'NRestarts=1|secret-marker|worker@|palette-ssh|MainPID=' -and
            !(Find-Element 'Send reviewed request' $button)
    }
    Set-Field $preview 'Before NRestarts=2 After NRestarts=4'
    Set-Field 'Question or context (optional)' 'Compare these restarts.'
    Click 'Review OpenRouter request'
    $null = Wait-Until 'review of edited comparison' { Find-Element 'Send reviewed request' $button }
    [IO.File]::WriteAllText((Join-Path $State 'approved-2'), 'yes')
    Click 'Send reviewed request'
    $null = Wait-Until 'the provider got only the edited pair' { Find-Element 'Inspection pair received' }
    Set-Field 'Ask a follow-up' 'Has the restart count settled?'
    Click 'Go back in active view'
    Wait-Focus $pane
    Set-NativeExpansion 'Changes since last inspection' $true
    $null = Wait-Until 'only the comparison can return to the current conversation' {
        (Find-Element $review $button) -and (Find-Element 'Return to comparison review' $button) -and
            !(Find-Element 'Return to snapshot review' $button)
    }
    Update-ServiceReading 'worker@canonical.service' 5
    $null = Wait-Until 'the new measurement is ready' {
        ((Get-NativeTextLabels) -join ' ').Contains("Automatic restarts$($dot)5")
    }
    Set-NativeExpansion 'Changes since last inspection' $true
    Invoke-NativeMenuAction 'Review updated comparison' 'Attach comparison to follow-up'
    $null = Wait-Until 'the comparison follow-up is editable and needs approval' {
        $text = Read-AnalysisField $preview
        $text.Contains('NRestarts=4') -and $text.Contains('NRestarts=5') -and
            $text -notmatch 'NRestarts=2|secret-marker|worker@' -and
            (Read-AnalysisField 'Ask a follow-up') -ceq 'Has the restart count settled?' -and
            (Find-Element 'Remove Health comparison' $button) -and !(Find-Element 'Send reviewed request' $button)
    }
    Set-Field $preview 'Before NRestarts=4 After NRestarts=5'
    Click 'Review follow-up'
    $null = Wait-Until 'review of the edited follow-up pair' { Find-Element 'Send reviewed request' $button }
    [IO.File]::WriteAllText((Join-Path $State 'approved-3'), 'yes')
    Click 'Send reviewed request'
    $null = Wait-Until 'comparison thread received the approved attachment' { Find-Element 'Updated pair received' }
    Set-Field 'Ask a follow-up' 'Could this log explain the restart?'
    Click 'Review follow-up'
    $null = Wait-Until 'review without the log' { Find-Element 'Send reviewed request' $button }
    Click 'Go back in active view'
    Wait-Focus $pane
    Set-NativeExpansion 'Changes since last inspection' $true
    Test-InspectionLog service 'worker@canonical.service' {
        Click 'Attach log line 1 to comparison review'
        $null = Wait-Until 'only the exact pair receives a numbered draft with the existing question' {
            $draft = Read-AnalysisField $preview
            $draft.Contains("Health log 1$($dot)Systemd unit journal") -and
                $draft.Contains('inspection interval entry') -and $draft.Contains('latest entry') -and
                $draft -notmatch 'secret-marker|worker@|palette-ssh' -and
                (Read-AnalysisField 'Ask a follow-up') -ceq 'Could this log explain the restart?' -and
                (Find-Element 'Back to inspection log' $button) -and
                !(Find-Element 'Attach latest command output' $button) -and
                !(Find-Element 'Send reviewed request' $button)
        }
        Click ('Redact text' + [char]0x2026)
        Set-Field 'Text to redact' 'worker'
        Click 'Replace all'
        $null = Wait-Until 'the original message is masked before calculating offsets' {
            (Read-AnalysisField $preview).Contains('[redacted]: inspection interval entry')
        }
        $masked = Read-AnalysisField $preview
        Click 'Use time offsets'
        $null = Wait-Until 'offsets for both readings preserve the redaction' {
            $draft = Read-AnalysisField $preview
            $draft.Contains('1: [Before ') -and $draft.Contains(', After ') -and
                $draft.Contains('[redacted]: inspection interval entry') -and
                $draft -notmatch '\d{4}-\d{2}-\d{2}|worker' -and !(Find-Element 'Use time offsets' $button)
        }
        Click 'Undo redaction'
        $null = Wait-Until 'undo restores only the previously edited excerpt' {
            (Read-AnalysisField $preview) -ceq $masked
        }
        Click 'Review follow-up'
        $null = Wait-Until 'ready for approval with timestamps' { Find-Element 'Send reviewed request' $button }
        Click ('Redact text' + [char]0x2026)
        Click 'Use time offsets'
        $null = Wait-Until 'converting timestamps revokes previous approval' {
            (Read-AnalysisField $preview).Contains('1: [Before ') -and !(Find-Element 'Send reviewed request' $button)
        }
        Invoke-Button (Get-ScrollableMenuAction 'Trim log context' 'Keep line 1 only' -VisibleItem)
        $null = Wait-Until 'only the selected row remains' {
            $draft = Read-AnalysisField $preview
            $draft.Contains('Page excerpt, line 1.') -and !$draft.Contains('latest entry')
        }
        Click 'Review follow-up'
        $null = Wait-Until 'trimmed log reviewed' { Find-Element 'Send reviewed request' $button }
        [IO.File]::WriteAllText((Join-Path $State 'approved-4'), 'yes')
        Click 'Send reviewed request'
        $null = Wait-Until 'received cited log answer' { Find-Element 'Attach log line 1 to follow-up' $button }
        Set-NativeExpansion 'Cited evidence' $true
        $null = Wait-Until 'a citation to the omitted line cannot become a link' {
            (Find-Element 'Inspect log line 1' $button) -and !(Find-Element 'Inspect log line 2' $button)
        }
        Set-Field 'Log line number' '2'
        Click 'Go to line'
        $null = Wait-Until 'local log navigation beside the comparison' { Find-Element 'Showing line 2' }
        Click 'Inspect log line 1'
        $null = Wait-Until 'jump to the precise reviewed entry' { Find-Element 'Showing line 1' }
        Click 'Go back in active view'
        Wait-Focus $pane
        $null = Wait-Until 'Back restores the inspection log selection' {
            (Find-Element 'Showing line 1') -and (Find-Element 'Back to service details' $button)
        }
    }
    Click 'Use inspection as baseline'
    $null = Wait-Until 'pin before changing alias' { Find-Element 'Clear inspection baseline' $button }
    Update-ServiceReading 'worker@replacement.service' 7
    $null = Wait-Until 'the same alias resolving to a different unit requires a new review' {
        (Find-Element "Canonical unit$($dot)worker@replacement.service") -and
            (Find-Element "Canonical service changed$($dot)Comparison reset") -and
            !(Find-Element 'Service journal between inspections' $button) -and
            (Find-Element 'Use inspection as baseline' $button) -and
            !(Find-Element 'Clear inspection baseline' $button) -and
            !(Get-NativeExpander 'Changes since last inspection') -and
            (Find-Element $review $button) -and !(Find-Element 'Review updated snapshot' $button)
    }
} finally {
    Close-FixtureApp $app
}
