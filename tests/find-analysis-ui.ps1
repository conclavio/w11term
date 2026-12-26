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
$second = 'warn second ' + (' ' * 6) + ' end'

function Wait-MatchPreview([string]$Expected, [switch]$WithContext) {
    $heading = if ($WithContext) { 'Review matches and nearby lines for secrets before sharing' } else { 'Review matching scrollback lines for secrets before sharing' }
    $null = Wait-Until 'only selected visible lines in the editable draft' {
        $field = Find-Element $preview $edit
        $field -and $field.Current.IsEnabled -and
            ($field.GetCurrentPattern($value).Current.Value -replace '\r\n?', [char]10) -ceq $Expected -and
            (Find-Element $heading) -and
            !(Find-Element 'Send reviewed request' $button)
    }
    if (Test-Path -LiteralPath $env:W11TERM_TEST_COPY_FILE) { throw 'Review changed the clipboard' }
}

function Wait-FindQuery([string]$Expected) {
    $null = Wait-Until 'return to the same scrollback query' {
        $field = Find-Element $find $edit
        $field -and $field.GetCurrentPattern($value).Current.Value -ceq $Expected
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
    Set-Field $find 'second'
    $null = Wait-Until 'one selected match' { Find-Element '1 / 1' }
    Invoke-NativeMenuAction 'Find copy options' ('Explain current line with OpenRouter' + [char]0x2026)
    Wait-MatchPreview $second
    Set-Field $preview 'manually redacted'
    Click "Go to source pane $pane"
    Wait-Focus $pane
    Wait-FindQuery 'second'
    Set-Field $find 'WARN'
    $null = Wait-Until 'three hits in two rows' { Find-Element '3 / 3' }
    Invoke-NativeMenuAction 'Find copy options' ('Explain all matching lines with OpenRouter' + [char]0x2026)
    Wait-MatchPreview ('warn first WARN' + [char]10 + $second)
    Click "Go to source pane $pane"
    Wait-Focus $pane
    Wait-FindQuery 'WARN'
    $context = 'With context (2 lines each side)'
    $current = 'other private rows','other private rows',$second,'private-neighbor','find-ready' -join [char]10
    Invoke-NativeMenuAction 'Find copy options' ('Explain current line with context' + [char]0x2026) -Submenu $context
    Wait-MatchPreview $current -WithContext
    Set-Field $preview 'edited draft only'
    Click "Go to source pane $pane"
    Wait-Focus $pane
    Wait-FindQuery 'WARN'
    $all = 'prior sample A','prior sample B','warn first WARN','other private rows','other private rows','--',$current -join [char]10
    Invoke-NativeMenuAction 'Find copy options' ('Explain all matches with context' + [char]0x2026) -Submenu $context
    Wait-MatchPreview $all -WithContext
    Click "Go to source pane $pane"
    Wait-Focus $pane
    Wait-FindQuery 'WARN'
    Set-Field $find 'second'
    $null = Wait-Until 'found the private line' { Find-Element '1 / 1' }
    Invoke-NativeMenuAction 'Find copy options' 'Select match in copy mode'
    $null = Wait-Until 'activated selected match' { Copy-ModeOpen }
    Press-Key 0x46 # f without a conversation must leave the selection alone.
    $null = Wait-Until 'no existing reply' { (Get-NativeTextLabels) -like 'Copy mode*No available follow-up*' }
    # Word end and analysis queue together. The attachment must include the
    # final word and mask the concealed string between the two words.
    Press-Key 0x45
    Press-Key 0x41
    $null = Wait-Until 'only the adjusted selection in a new editable draft' {
        (Read-AnalysisField $preview) -ceq ('second ' + (' ' * 6) + ' end') -and
            !(Find-Element 'Send reviewed request' $button)
    }
    if (Test-Path -LiteralPath $env:W11TERM_TEST_COPY_FILE) { throw 'Selection review copied text' }
} catch {
    throw "$($_.Exception.Message)$([char]10)$($_.ScriptStackTrace)"
} finally {
    Close-FixtureApp $app
}
