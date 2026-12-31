param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/analysis.ps1')
$edit = [System.Windows.Automation.ControlType]::Edit
$value = [System.Windows.Automation.ValuePattern]::Pattern
$env:W11TERM_OPENROUTER_FIXTURE_PORT = [IO.File]::ReadAllText((Join-Path $State 'port'))
$env:W11TERM_TEST_COPY_FILE = Join-Path $State 'clipboard-write'
$providerKey = 'sk-or-v1-w11term-fixture'
$pages = Join-Path $env:W11TERM_DATA_DIR 'command-reference/pages/windows'
$null = [IO.Directory]::CreateDirectory($pages)
[IO.File]::WriteAllText((Join-Path $pages 'private-page.md'), @'
# Private process notes
> local-only
- Find a running task
`Get-Process -Name original`
- Other example
`Write-Output neighbor-example`
'@)
function Read-Edit([string]$Label) {
    (Read-AnalysisField $Label).Replace("`r`n","`n").Replace("`r","`n")
}
$preview = 'OpenRouter request preview'
$line = 'Get-Process -Name secret-name'
$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles', ('"' + $profiles + '"'), '--demo', '--cols', '120', '--rows', '32') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-AnalysisWindow
    Invoke-TabMenuAction 'Command reference'
    Set-Field 'Search command reference' 'private-page'
    $null = Wait-Until 'private manual loaded' { Find-Element 'Private process notes' }
    Click 'Edit example 1'
    Set-Field 'Edit command example' $line
    Click 'Ask about example'
    $null = Wait-Until 'only the current line and platform are prepared in a detached analysis' {
        (Read-Edit $preview) -ceq "Windows manual example`n$line" -and
            !(Find-Element 'Send reviewed request' $button) -and !(Find-Element 'Search command reference' $edit)
    }
    Set-MaskedKey
    Click 'Save OpenRouter key'
    $null = Wait-Until 'saved fixture key' { Find-Element 'OpenRouter API key saved' }
    Set-Field 'OpenRouter model ID' 'fixture/model'
    Click ('Redact text' + [char]0x2026)
    Set-Field 'Text to redact' 'secret-name'
    Click 'Replace all'
    $null = Wait-Until 'only the analysis copy is redacted' { (Read-Edit $preview).EndsWith('Get-Process -Name [redacted]') }
    Click 'Done redacting'
    Set-Field 'Question or context (optional)' 'How is the name matched?'
    Click 'Review OpenRouter request'
    $null = Wait-Until 'review explains the source' {
        ((Get-NativeTextLabels) -like '*unexecuted command*') -and (Find-Element 'Send reviewed request' $button)
    }
    [IO.File]::WriteAllText((Join-Path $State 'approved-0'), '')
    Click 'Send reviewed request'
    $null = Wait-Until 'manual reply leaves the shell unlinked' {
        (Find-Element 'Manual explanation received') -and (Find-Element 'Link terminal pane' $button)
    }
    Set-Field 'Ask a follow-up' 'What changes with this variant?'
    Click 'Review follow-up'
    $null = Wait-Until 'the previous follow-up is ready to send' { Find-Element 'Send reviewed request' $button }
    Invoke-TabMenuAction 'Command reference'
    $null = Wait-Until 'opening the manual again preserves the original example edit' {
        (Read-Edit 'Edit command example') -ceq $line
    }
    $variant = 'Get-Process -Id $PID'
    Set-Field 'Edit command example' $variant
    Click 'Attach example'
    $null = Wait-Until 'attaching preserves the question and revokes the earlier approval' {
        (Read-Edit $preview) -ceq "Windows manual example`n$variant" -and
            (Read-Edit 'Ask a follow-up') -ceq 'What changes with this variant?' -and
            !(Find-Element 'Send reviewed request' $button)
    }
    Invoke-TabMenuAction 'Command reference'
    $null = Wait-Until 'the active attachment cannot be replaced' {
        (Find-Element 'Cancel edit' $button) -and !(Find-Element 'Attach example' $button)
    }
    Click 'Close command reference'
    Click 'Remove manual example'
    $null = Wait-Until 'removing the attachment preserves the question' {
        !(Find-Element $preview $edit) -and (Read-Edit 'Ask a follow-up') -ceq 'What changes with this variant?'
    }
    Invoke-TabMenuAction 'Command reference'
    Click 'Attach example'
    Click 'Review follow-up'
    $null = Wait-Until 'second review identifies the example separately' {
        (Find-Element 'Send reviewed request' $button) -and
            ((Get-NativeTextLabels) -like '*Quoted example from an offline command manual*')
    }
    [IO.File]::WriteAllText((Join-Path $State 'approved-1'), '')
    Click 'Send reviewed request'
    $null = Wait-Until 'comparison response with a shell suggestion' {
        (Find-Element 'Look up whoami manual' $button) -and (Find-Element 'Link terminal pane' $button)
    }

    $demo = (Sessions | Select-Object -First 1).id
    # The reply includes a shell suggestion. Linking PowerShell can only stage output.
    $neighbor = (Control @('open','--profile','Palette PowerShell')).pane
    Wait-Text $neighbor 'PS '
    $reading = 'Write-Output ("PowerShell-reading-" + (6 * 7))'
    $encoded = [Convert]::ToBase64String([Text.Encoding]::UTF8.GetBytes($reading + [char]13))
    $null = Control @('send-text','--pane',"$neighbor",'--no-paste','--base64',$encoded)
    Wait-Text $neighbor 'PowerShell-reading-42'
    $allow = 'Allow reviewed command insertion'
    Set-Field 'Ask a follow-up' 'Check the local reading'
    Click 'Review follow-up'
    $null = Wait-Until 'review before linking PowerShell' { Find-Element 'Send reviewed request' $button }
    Click 'Link terminal pane'
    (Wait-CheckBox 'Local shells' Off).Toggle()
    $null = Wait-CheckBox 'Local shells' On
    Set-Field 'Find local pane' 'PowerShell'
    Click "Choose local pane $neighbor"
    $null = Wait-Until 'PowerShell confirmation offers no insertion permission' {
        (Find-Element 'Link for follow-ups' $button) -and
            !(Find-Element $allow ([System.Windows.Automation.ControlType]::CheckBox))
    }
    Click 'Link for follow-ups'
    $null = Wait-Until 'the local link keeps the draft without approving or attaching anything' {
        (Find-Element "Go to linked local pane $neighbor" $button) -and
            !(Find-Element 'Review command' $button) -and !(Find-Element 'Run in scratchpad' $button) -and
            !(Find-Element $preview $edit) -and !(Find-Element 'Send reviewed request' $button) -and
            (Read-AnalysisField 'Ask a follow-up') -ceq 'Check the local reading'
    }
    Click 'Attach latest command output'
    $null = Wait-Until 'only the completed PowerShell output is staged for review' {
        $field = Find-Element $preview $edit
        if ($field) {
            $text = $field.GetCurrentPattern($value).Current.Value
            $text.Contains('PowerShell-reading-42') -and $text -notmatch 'Write-Output|Get-Process|neighbor-example' -and
                (Find-Element 'Include command line' $button) -and !(Find-Element 'Send reviewed request' $button) -and
                !(Find-Element 'Unlink local pane' $button).Current.IsEnabled
        }
    }
    Click 'Remove attached output'
    Click 'Unlink local pane'
    $null = Wait-Until 'unlink leaves the local result out of the draft' {
        (Find-Element 'Link terminal pane' $button) -and !(Find-Element $preview $edit) -and
            !(Find-Element 'Attach latest command output' $button) -and
            (Read-AnalysisField 'Ask a follow-up') -ceq 'Check the local reading'
    }
    $null = Control @('focus-pane','--pane',"$demo")
    Wait-Focus $demo
    Press-Key 0x76
    $command = 'Explain visible pane with OpenRouter'
    Set-Field 'Search commands' $command
    Invoke-PaletteResult $command
    Set-Field $preview 'Sample terminal evidence'
    Set-Field 'Question or context (optional)' 'How can I check the result?'
    Invoke-TabMenuAction 'Command reference'
    Click 'Attach example'
    $null = Wait-Until 'the same example can be attached to a first terminal question' {
        (Read-Edit $preview) -ceq "Windows manual example`n$variant" -and (Find-Element 'Edit terminal text' $button)
    }
    Click 'Edit terminal text'
    $null = Wait-Until 'the original evidence and question stay independent' {
        (Read-Edit $preview) -ceq 'Sample terminal evidence' -and
            (Read-Edit 'Question or context (optional)') -ceq 'How can I check the result?'
    }
    Click 'Remove manual example'
    if (Test-Path -LiteralPath $env:W11TERM_TEST_COPY_FILE) { throw 'Manual review wrote to the clipboard' }
} finally {
    Close-FixtureApp $app
}
