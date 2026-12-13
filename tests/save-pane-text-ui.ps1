param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
Add-Type -Path (Join-Path $PSScriptRoot 'support/save-dialog.cs')
$env:W11TERM_TEST_COPY_FILE = Join-Path $State 'clipboard.txt'
$env:W11TERM_EXPORT_SMOKE_DIR = $State
$dot = ' ' + [char]0xb7 + ' '
$ellipsis = [char]0x2026
function Save-Text([IntPtr]$Dialog, [string]$Name, [string]$Subject) {
    $path = Join-Path $State $Name
    Enter-OpenDialogPath $Dialog $path
    $null = Wait-Until "confirm $Name" { [FixtureDialog]::ClickButton($Dialog, 1) }
    # The status button's accessible name omits the visual Dismiss suffix.
    $buttons = [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::ControlTypeProperty, $button)
    $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
    $null = Wait-Until "save $Subject" {
        $prefix = "Saved $Subject to "
        foreach ($item in $root.FindAll([System.Windows.Automation.TreeScope]::Descendants, $buttons)) {
            $label = $item.Current.Name
            if ($label.StartsWith($prefix, [StringComparison]::Ordinal) -and
                [FixtureDialog]::SameFile($path, $label.Substring($prefix.Length))) { return $true }
        }
    }
    [IO.File]::ReadAllText($path, [Text.UTF8Encoding]::new($false, $true))
}
$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh','--cols','108','--rows','24') -PassThru -WindowStyle Hidden -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'fixture control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $remote = (Control @('list')).sessions[0].id
    $null = Control @('wait-for-text','--pane',"$remote",'--timeout','15','ready-to-save')
    $document = Wait-Until 'terminal document' {
        Find-Element "Terminal$($dot)palette-ssh" ([System.Windows.Automation.ControlType]::Document)
    }
    $pattern = $document.GetCurrentPattern([System.Windows.Automation.TextPattern]::Pattern)
    $range = $pattern.DocumentRange.FindText('this-part', $false, $false)
    $range.Select()
    $null = Wait-Until 'selected subrange' { $pattern.GetSelection()[0].GetText(-1) -ceq 'this-part' }
    Run-Palette "Save selection as text$ellipsis"
    $selection = Save-Text (Wait-OwnedDialog 'Save selection as text') 'partial.txt' "selection from pane $remote"
    if ($selection -cne 'this-part') { throw 'Selection export included adjacent cells' }
    Run-PaletteAfterDialog 'Use visible pane text as reference'
    $null = Wait-Until 'reference pinned' { Find-Element "Pane text reference set$($dot)Pane $remote$($dot)palette-ssh" }
    Run-Palette "Save visible pane text$ellipsis"
    $dialog = Wait-OwnedDialog 'Save visible pane text'
    $cliPath = Join-Path $State 'cli-view.txt'
    $export = Control @('save-text','--pane',"$remote",'--viewport',$cliPath)
    $wire = [Text.Encoding]::ASCII.GetBytes([string][char]27 + '[2J' + [char]27 + '[Hafter-opening')
    $null = Control @('send-text','--pane',"$remote",'--no-paste','--base64',[Convert]::ToBase64String($wire))
    $null = Control @('wait-for-text','--pane',"$remote",'--timeout','15','after-opening')
    $text = Save-Text $dialog 'viewport.txt' "visible text from pane $remote"
    if ($text -cne [IO.File]::ReadAllText($cliPath) -or $export.bytes -ne [Text.Encoding]::UTF8.GetByteCount($text)) {
        throw 'Control pipe and native Save dialog produced different text'
    }
    if (!$text.Contains('left      right') -or !$text.Contains('ready-to-save') -or
        $text.Contains('secret') -or $text.Contains('outside-viewport') -or $text.Contains('after-opening')) {
        throw 'Viewport was not frozen at invocation or contained concealed or offscreen text'
    }
    Run-PaletteAfterDialog "Save pane text reference$ellipsis"
    $dialog = Wait-OwnedDialog 'Save pane text reference'
    $null = Wait-Until 'cancel reference export' { [FixtureDialog]::ClickButton($dialog, 2) }
    $null = Wait-Until 'picker closed' { !(Find-OwnedDialog 'Save pane text reference') }
    Run-PaletteAfterDialog "Save pane text reference$ellipsis"
    $reference = Save-Text (Wait-OwnedDialog 'Save pane text reference') 'baseline.txt' 'pane text reference'
    if ($reference -cne $text) { throw 'Cancellation or later terminal output changed the reference' }
    if (Test-Path -LiteralPath $env:W11TERM_TEST_COPY_FILE) { throw 'Saving terminal text wrote to the clipboard' }
} catch {
    throw ($_.Exception.Message + [Environment]::NewLine + $_.ScriptStackTrace +
        [Environment]::NewLine + ((Get-NativeTextLabels) -join ' | '))
} finally {
    Close-FixtureApp $app
}
