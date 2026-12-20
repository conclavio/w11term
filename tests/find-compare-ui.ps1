[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/analysis.ps1')
$edit = [System.Windows.Automation.ControlType]::Edit
$value = [System.Windows.Automation.ValuePattern]::Pattern
$env:W11TERM_TEST_COPY_FILE = Join-Path $State 'clipboard-write'
$find = 'Find in scrollback'
$menu = 'Compare matching lines'
$compare = 'Compare with pane text reference'

function Wait-FindQuery([string]$Expected) {
    $null = Wait-Until 'return to the same scrollback query' {
        $field = Find-Element $find $edit
        $field -and $field.GetCurrentPattern($value).Current.Value -ceq $Expected
    }
}
function Send-Bytes([int]$Pane,[string]$Text) {
    $encoded = [Convert]::ToBase64String([Text.Encoding]::UTF8.GetBytes($Text))
    $null = Control @('send-text','--pane',"$Pane",'--no-paste','--base64',$encoded)
}
function Read-Differences {
    $item = Find-Element 'Text differences'
    if (!$item) { return '' }
    $item.GetCurrentPattern([System.Windows.Automation.TextPattern]::Pattern).DocumentRange.GetText(-1)
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh','--cols','120','--rows','30') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-AnalysisWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $pane = (Sessions | Where-Object label -eq 'palette-ssh').id
    Wait-Focus $pane
    Wait-Text $pane 'ssh-ready'
    Run-Palette 'Find in scrollback    Ctrl+Shift+F'
    Set-Field $find 'result='
    $null = Wait-Until 'both matching SSH rows' { Find-Element '2 / 2' }
    Invoke-NativeMenuAction 'Find copy options' 'Use as pane text reference' -Submenu $menu
    $null = Wait-Until 'pinned both SSH rows' {
        Find-Element ('2 / 2 ' + [char]0xb7 + ' Matching lines pinned')
    }
    Invoke-NativeMenuAction 'Find copy options' $compare -Submenu $menu
    $null = Wait-Until 'identical filtered lines' { Find-Element 'The captured text is identical.' }
    Click 'Close comparison'
    $null = Wait-Until 'back to SSH' { !(Find-Element 'Close comparison' $button) }
    Wait-FindQuery 'result='

    $local = (Control @('open','--profile','Palette PowerShell','--activate')).pane
    Wait-Focus $local
    $null = Control @('wait-for-text','--pane',"$local",'--timeout','15','PS ')
    # Keep the search term out of the echoed input.
    Send-Bytes $local ('function global:prompt { "PS fixture> " }; "result" + "=local-after"' + [char]13)
    $null = Control @('wait-for-text','--pane',"$local",'--regex','--timeout','15','result=local-after *\r?\nPS fixture>')
    Run-Palette 'Find in scrollback    Ctrl+Shift+F'
    Set-Field $find 'result='
    $null = Wait-Until 'only PowerShell output matches' { Find-Element '1 / 1' }
    Invoke-NativeMenuAction 'Find copy options' $compare -Submenu $menu
    $null = Wait-Until 'only the visible contents of all matching rows in the diff' {
        $text = Read-Differences
        $text.Contains('result=ssh-before') -and $text.Contains('result=ssh-end') -and
            $text.Contains('result=local-after') -and !$text.Contains('hidden-field') -and
            !$text.Contains('outside-filter') -and !$text.Contains('PS fixture') -and
            !(Find-Element 'Refresh current pane' $button)
    }
    Click 'Close comparison'
    $null = Wait-Until 'back to PowerShell' { !(Find-Element 'Close comparison' $button) }
    Wait-FindQuery 'result='

    $context = 'With context (2 lines each side)'
    Invoke-NativeMenuAction 'Find copy options' 'Use matches and context as reference' -Submenu $context
    $null = Wait-Until 'pinned the matching output with the PowerShell prompt' {
        Find-Element ('1 / 1 ' + [char]0xb7 + ' Matches and context pinned')
    }
    Invoke-NativeMenuAction 'Find copy options' 'Compare matches and context' -Submenu $context
    $null = Wait-Until 'identical PowerShell excerpts' { Find-Element 'The captured text is identical.' }
    Click 'Close comparison'
    $null = Wait-Until 'back to the PowerShell query' { !(Find-Element 'Close comparison' $button) }
    Wait-FindQuery 'result='

    $null = Control @('focus-pane','--pane',"$pane")
    Wait-Focus $pane
    Wait-FindQuery 'result='
    Invoke-NativeMenuAction 'Find copy options' 'Compare matches and context' -Submenu $context
    $null = Wait-Until 'both nearby excerpts, an omission marker and no concealed text' {
        $text = Read-Differences
        $text.Contains('result=ssh-before') -and $text.Contains('result=ssh-end') -and
            $text.Contains('outside-filter') -and $text.Contains('--') -and
            $text.Contains('result=local-after') -and $text.Contains('PS fixture') -and
            !$text.Contains('hidden-field') -and !(Find-Element 'Refresh current pane' $button)
    }
    Click 'Close comparison'
    $null = Wait-Until 'back to the SSH query' { !(Find-Element 'Close comparison' $button) }
    Wait-FindQuery 'result='
    if (Test-Path -LiteralPath $env:W11TERM_TEST_COPY_FILE) { throw 'Comparison changed the clipboard' }
} catch {
    throw "$($_.Exception.Message)$([char]10)$($_.ScriptStackTrace)"
} finally {
    Close-FixtureApp $app
}
