[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/analysis.ps1')
$edit = [System.Windows.Automation.ControlType]::Edit
$value = [System.Windows.Automation.ValuePattern]::Pattern
$env:W11TERM_TEST_COPY_FILE = Join-Path $State 'clipboard-write'
$preview = 'OpenRouter request preview'
$find = 'Find in scrollback'
$env:W11TERM_OPENROUTER_FIXTURE_PORT = [IO.File]::ReadAllText((Join-Path $State 'port'))
$providerKey = 'sk-or-v1-w11term-fixture'
$follow = 'Ask a follow-up'
$send = 'Send reviewed request'

function Approve-Request([int]$Index) {
    $null = Wait-Until 'only the approved request can be sent' { Find-Element $send $button }
    [IO.File]::WriteAllText((Join-Path $State "approved-$Index"), '')
    Click $send
}

function Wait-Attachment([string]$Expected, [switch]$WithContext) {
    $remove = if ($WithContext) { 'Remove scrollback matches and context' } else { 'Remove scrollback matches' }
    $null = Wait-Until 'filtered draft replaces approval but keeps the question' {
        (Find-Element $remove $button) -and
            !(Find-Element $send $button) -and
            (Read-AnalysisField $follow) -ceq 'What changed?' -and
            ((Read-AnalysisField $preview) -replace '\r\n?', [char]10) -ceq $Expected
    }
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh','--cols','120','--rows','30') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-AnalysisWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $pane = (Sessions | Where-Object label -eq 'palette-ssh').id
    Wait-Focus $pane
    Wait-Text $pane 'find-ready'
    Run-Palette 'Find in scrollback    Ctrl+Shift+F'
    Set-Field $find 'start sample'
    $null = Wait-Until 'one selected match' { Find-Element '1 / 1' }
    Invoke-NativeMenuAction 'Find copy options' ('Explain current line with OpenRouter' + [char]0x2026)
    $null = Wait-Until 'single line only' { (Read-AnalysisField $preview) -ceq 'start sample' }
    Set-MaskedKey
    Click 'Save OpenRouter key'
    $null = Wait-Until 'saved fixture key' { Find-Element 'OpenRouter API key saved' }
    Set-Field 'OpenRouter model ID' 'fixture/model'
    Set-Field 'Question or context (optional)' 'What happened?'
    Click 'Review OpenRouter request'
    Approve-Request 0
    $null = Wait-Until 'the first response is available' { Find-Element 'First line reviewed' }
    Set-Field $follow 'What changed?'
    Click 'Review follow-up'
    $null = Wait-Until 'review ready before attaching a search result' { Find-Element $send $button }
    Click "Go to source pane $pane"
    Wait-Focus $pane
    Set-Field $find 'second'
    $null = Wait-Until 'found the new line' { Find-Element '1 / 1' }
    Invoke-NativeMenuAction 'Find copy options' 'Current line' -Submenu 'Attach to follow-up'
    $second = 'warn second ' + (' ' * 6) + ' end'
    Wait-Attachment $second
    Click 'Remove scrollback matches'
    $null = Wait-Until 'removed before choosing all lines' { !(Find-Element 'Remove scrollback matches' $button) }
    Click "Go to source pane $pane"
    Wait-Focus $pane
    Set-Field $find 'WARN'
    $null = Wait-Until 'three hits in two rows' {
        (Find-Element '1 / 3') -or (Find-Element '2 / 3') -or (Find-Element '3 / 3')
    }
    Invoke-NativeMenuAction 'Find copy options' 'All matching lines' -Submenu 'Attach to follow-up'
    Wait-Attachment ('WARN first WARN' + [char]10 + $second)
    Set-Field $preview ('WARN first WARN' + [char]13 + 'warn [redacted]')
    Click 'Review follow-up'
    Approve-Request 1
    $null = Wait-Until 'approved attachment reached the provider' { Find-Element 'More lines reviewed' }
    Set-Field $follow 'What changed?'
    Click 'Review follow-up'
    $null = Wait-Until 'review ready before adding surrounding text' { Find-Element $send $button }
    Click "Go to source pane $pane"
    Wait-Focus $pane
    Set-Field $find 'second'
    $null = Wait-Until 'selected one line for additional context' { Find-Element '1 / 1' }
    Invoke-NativeMenuAction 'Find copy options' 'Current line with context' -Submenu 'Attach to follow-up'
    $neighbors = 'WARN first WARN','not-for-the-model',$second,'private-note','find-ready' -join [char]10
    Wait-Attachment $neighbors -WithContext
    Click 'Remove scrollback matches and context'
    $null = Wait-Until 'context removed' { !(Find-Element 'Remove scrollback matches and context' $button) }
    Click "Go to source pane $pane"
    Wait-Focus $pane
    Set-Field $find 'WARN'
    $null = Wait-Until 'three hits for a single merged context' {
        (Find-Element '1 / 3') -or (Find-Element '2 / 3') -or (Find-Element '3 / 3')
    }
    Invoke-NativeMenuAction 'Find copy options' 'All matches with context' -Submenu 'Attach to follow-up'
    Wait-Attachment ('ready' + [char]10 + 'start sample' + [char]10 + $neighbors) -WithContext
    Set-Field $preview ('start sample' + [char]13 + 'WARN [edited]')
    Click 'Review follow-up'
    Approve-Request 2
    $null = Wait-Until 'approved context reached the provider' { Find-Element 'Nearby lines reviewed' }
    Set-Field $follow 'Which word changed?'
    Click 'Review follow-up'
    $null = Wait-Until 'fresh approval before selecting terminal text' { Find-Element $send $button }
    Click "Go to source pane $pane"
    Wait-Focus $pane
    Set-Field $find 'second'
    $null = Wait-Until 'one specific word' { Find-Element '1 / 1' }
    Invoke-NativeMenuAction 'Find copy options' 'Select match in copy mode'
    $null = Wait-Until 'selected terminal word' { Copy-ModeOpen }
    Press-Key 0x46 # f stages the selection and revokes the earlier approval.
    $null = Wait-Until 'selection only, pending question preserved and approval cleared' {
        (Find-Element 'Remove attached output' $button) -and
            (Read-AnalysisField $follow) -ceq 'Which word changed?' -and
            (Read-AnalysisField $preview) -ceq 'second' -and !(Find-Element $send $button)
    }
    if (Test-Path -LiteralPath $env:W11TERM_TEST_COPY_FILE) { throw 'Review wrote to clipboard' }
} catch {
    throw "$($_.Exception.Message)$([char]10)$($_.ScriptStackTrace)"
} finally {
    Close-FixtureApp $app
}
