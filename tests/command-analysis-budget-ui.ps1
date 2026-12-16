param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/analysis.ps1')
$edit = [System.Windows.Automation.ControlType]::Edit
$value = [System.Windows.Automation.ValuePattern]::Pattern
$providerKey = 'sk-or-v1-w11term-fixture'
$env:W11TERM_OPENROUTER_FIXTURE_PORT = [IO.File]::ReadAllText((Join-Path $State 'port'))
$peer = [IO.File]::ReadAllText((Join-Path $State 'peer'))
$preview = 'OpenRouter request preview'
$limit = 'Input limit for this analysis'
$question = 'Question or context (optional)'
$promptText = 'Which interval failed?'
$command = 'first-check --private-argument'
$middle = '181: interval=180'
$tail = '362: capture-end private-row'
$review = 'Review OpenRouter request'
$send = 'Send reviewed request'

function Get-PreviewBytes([string]$Text) {
    # WinUI can expose CR or CRLF for a single line break in the request.
    [Text.Encoding]::UTF8.GetByteCount(($Text -replace '\r\n?', [char]10))
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh','--cols','120','--rows','30') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-AnalysisWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $pane = (Sessions | Where-Object label -eq 'palette-ssh').id
    Wait-Focus $pane
    Wait-Text $pane 'first-ready'
    Run-Palette 'Explain last command output with OpenRouter' -Enter
    $original = Wait-Until 'the completed command starts with all numbered output and no arguments' {
        $text = Read-AnalysisField $preview
        if ($text.Contains('exit 23') -and $text.Contains('1: capture-start') -and
            $text.Contains($middle) -and $text.Contains($tail) -and !$text.Contains('private-argument')) { $text }
    }
    Set-MaskedKey
    Click 'Save OpenRouter key'
    $null = Wait-Until 'protected provider key saved' { Find-Element 'OpenRouter API key saved' }
    Set-Field 'OpenRouter model ID' 'fixture/model'
    Set-Field $question $promptText
    $null = Select-NativeComboItem $limit '16 KiB' -Close
    $null = Wait-Until 'the smaller limit preserves the ends of the original output' {
        $text = Read-AnalysisField $preview
        $text.Contains('output omitted') -and !$text.Contains($middle) -and
            $text.Contains('1: capture-start') -and $text.Contains($tail)
    }
    Click 'Include command line'
    $null = Wait-Until 'the quoted command and excerpt together still fit in 16 KiB' {
        $text = Read-AnalysisField $preview
        $text.Contains($command) -and $text.Contains('output omitted') -and $text.Contains($tail) -and
            (Get-PreviewBytes $text) -le 16KB -and (Read-AnalysisField $question) -ceq $promptText
    }
    Click $review
    $null = Wait-Until 'short excerpt reviewed' { Find-Element $send $button }
    [IO.File]::Delete((Join-Path $peer 'hold-shell-output'))
    Wait-Text $pane 'later-ready'
    $null = Select-NativeComboItem $limit '64 KiB' -Close
    $null = Wait-Until 'a larger limit invalidates review and expands the same command despite new output' {
        $text = Read-AnalysisField $preview
        $bytes = Get-PreviewBytes $text
        !(Find-Element $send $button) -and $bytes -gt 16KB -and $bytes -le 64KB -and
            $text.Contains($command) -and $text.Contains($middle) -and $text.Contains($tail) -and
            $text -notmatch 'next-check|newer success|output omitted' -and (Read-AnalysisField $question) -ceq $promptText
    }
    Click 'Remove command line'
    $null = Wait-Until 'removing the arguments restores the entire original draft' {
        (Read-AnalysisField $preview) -ceq $original
    }
    Click ('Redact text' + [char]0x2026)
    Set-Field 'Text to redact' 'private-row'
    $null = Wait-Until 'the input limit cannot change the preview during a pending redaction' {
        $box = Find-Element $limit ([System.Windows.Automation.ControlType]::ComboBox)
        $box -and !$box.Current.IsEnabled -and
            ((Get-NativeTextLabels) -like '*before changing the input limit*')
    }
    Click 'Replace all'
    $null = Wait-Until 'the private row was redacted and the input limit is available again' {
        $box = Find-Element $limit ([System.Windows.Automation.ControlType]::ComboBox)
        $box -and $box.Current.IsEnabled -and (Read-AnalysisField $preview).Contains('362: capture-end [redacted]')
    }
    Click 'Done redacting'
    $redacted = Read-AnalysisField $preview
    Click $review
    $null = Wait-Until 'redacted review ready' { Find-Element $send $button }
    $null = Select-NativeComboItem $limit '256 KiB' -Close
    $null = Wait-Until 'resizing a redacted draft revokes approval and keeps the exact edits' {
        !(Find-Element $send $button) -and (Read-AnalysisField $preview) -ceq $redacted -and
            (Read-AnalysisField $question) -ceq $promptText
    }
    Click $review
    $null = Wait-Until 'updated review ready' { Find-Element $send $button }
    [IO.File]::WriteAllText((Join-Path $State 'approved-0'), 'yes')
    Click $send
    $null = Wait-Until 'only the final review reached the provider' { Find-Element 'Reviewed original capture' }
} finally { Close-FixtureApp $app }
