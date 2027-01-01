param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/ssh-log-follow.ps1')
. (Join-Path $PSScriptRoot 'support/log-snapshot.ps1')
Add-Type -Path (Join-Path $PSScriptRoot 'support/save-dialog.cs')
$env:W11TERM_TEST_COPY_FILE = Join-Path $State 'clipboard.txt'
$env:W11TERM_EXPORT_SMOKE_DIR = $State
$keymap.shortcuts.copy_pane_text = 'F13'
$keymap.shortcuts.copy_pane_text_markdown = 'F14'
[IO.File]::WriteAllText($env:W11TERM_SETTINGS_PATH, ($keymap | ConvertTo-Json))
$dot = ' ' + [char]0xb7 + ' '
$ellipsis = [char]0x2026
function Test-PaneReader([switch]$Selection) {
    Run-Palette 'Open pane text in reader'
    $expected = if ($Selection) { 'this-part' } else { 'ready-to-save' }
    $reader = Wait-LogSnapshot 'Pane text' $expected
    $hwnd = [IntPtr]$reader.Current.NativeWindowHandle
    try {
        $body = Read-DisplayedHealthLog $hwnd
        if ($Selection) {
            if ($body -cnotmatch '^\s*1\s+this-part\s*$') { throw 'Reader included cells outside the selection' }
        } else {
            if (!$body.Contains('left      right') -or $body -match 'secret|outside-viewport') {
                throw 'Reader lost concealed cell width or exposed concealed or offscreen text'
            }
            # Release the next SSH output without sending input or activating the terminal.
            [IO.File]::Delete([IO.File]::ReadAllText((Join-Path $State 'reader-gate')))
            Wait-Text $remote 'after-reader'
            Set-ReaderFilter 'choose-this-part'
            $null = Wait-Until 'reader search isolates a single line' {
                (Find-ReaderItem 'Match 1 of 1') -and
                    (Read-DisplayedHealthLog $hwnd) -cmatch '^\s*\d+\s+choose-this-part\s*$'
            }
            Set-ReaderFilter ''
            $null = Wait-Until 'clearing the filter restores the frozen viewport' {
                (Read-DisplayedHealthLog $hwnd) -ceq $body
            }
        }
        if (Test-Path -LiteralPath $env:W11TERM_TEST_COPY_FILE) { throw 'Opening or searching the reader copied text' }
    } finally {
        $reader.GetCurrentPattern([System.Windows.Automation.WindowPattern]::Pattern).Close()
    }
    $null = Wait-Until 'pane reader closed' { [FixtureMessages]::WindowRoot($hwnd) -eq [IntPtr]::Zero }
}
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
    Test-PaneReader
    Run-Palette 'Copy visible pane text    F13' -Enter
    $copied = Wait-Until 'copy visible SSH text' { Read-ClipboardFixture }
    if (!$copied.Contains('left      right') -or $copied.Contains('secret')) {
        throw 'Copy visible pane text exposed concealed cells or lost their width'
    }
    [IO.File]::Move($env:W11TERM_TEST_COPY_FILE, (Join-Path $State 'initial-copy.txt'))
    $document = Wait-Until 'terminal document' {
        Find-Element "Terminal$($dot)palette-ssh" ([System.Windows.Automation.ControlType]::Document)
    }
    $pattern = $document.GetCurrentPattern([System.Windows.Automation.TextPattern]::Pattern)
    $range = $pattern.DocumentRange.FindText('this-part', $false, $false)
    $range.Select()
    $null = Wait-Until 'selected subrange' { $pattern.GetSelection()[0].GetText(-1) -ceq 'this-part' }
    # Copy the full viewport without replacing the selection that Save uses below.
    Press-Key 0x7c # F13
    $null = Wait-Until 'plain viewport shortcut ignores the selected range' { (Read-ClipboardFixture) -ceq $copied }
    Run-Palette 'Copy visible pane text as Markdown    F14'
    $fenced = @('```text', $copied.Replace("`r`n", "`n"), '```', '') -join "`n"
    $null = Wait-Until 'one fenced viewport with concealed cells left blank' { (Read-ClipboardFixture) -ceq $fenced }
    [IO.File]::Move($env:W11TERM_TEST_COPY_FILE, (Join-Path $State 'viewport.md'))
    Test-PaneReader -Selection
    Run-Palette "Save selection as text$ellipsis"
    $selection = Save-Text (Wait-OwnedDialog 'Save selection as text') 'partial.txt' "selection from pane $remote"
    if ($selection -cne 'this-part') { throw 'Selection export included adjacent cells' }
    Run-PaletteAfterDialog 'Use visible pane text as reference'
    $null = Wait-Until 'reference pinned' { Find-Element "Pane text reference set$($dot)Pane $remote$($dot)palette-ssh" }
    $baseline = Join-Path $State 'expected output.txt'
    $response = Join-Path $State 'wait.json'
    [IO.File]::WriteAllText($baseline, 'after-opening', [Text.UTF8Encoding]::new($false))
    $arguments = @('--pid',"$($app.Id)",'compare-pane-text','--pane',"$remote",'--against-file',('"' + $baseline + '"'),'--wait','15')
    $waiting = Start-Process -FilePath $Cli -ArgumentList $arguments -WindowStyle Hidden -PassThru -RedirectStandardOutput $response
    if ($waiting.WaitForExit(250)) { throw "The wait returned before the pane changed: $([IO.File]::ReadAllText($response))" }
    Run-Palette "Save visible pane text$ellipsis"
    $dialog = Wait-OwnedDialog 'Save visible pane text'
    $cliPath = Join-Path $State 'cli-view.txt'
    $export = Control @('save-text','--pane',"$remote",'--viewport',$cliPath)
    $wire = [Text.Encoding]::ASCII.GetBytes([string][char]27 + '[2J' + [char]27 + '[Hafter-opening')
    $null = Control @('send-text','--pane',"$remote",'--no-paste','--base64',[Convert]::ToBase64String($wire))
    $null = Control @('wait-for-text','--pane',"$remote",'--timeout','15','after-opening')
    if (!$waiting.WaitForExit(18000)) { throw 'The wait did not finish when the SSH peer echoed the expected text' }
    $match = [IO.File]::ReadAllText($response) | ConvertFrom-Json
    if (!$match.ok -or !$match.result.matches -or $match.result.wait.timed_out -or
        $match.result.wait.frames_checked -lt 2 -or $match.result.after.generation -le $export.generation) {
        throw "The wait must wake on a new matching frame: $([IO.File]::ReadAllText($response))"
    }
    $text = Save-Text $dialog 'viewport.txt' "visible text from pane $remote"
    if ($copied -cne $text) { throw 'Copy and Save disagree about visible pane text' }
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
    if ($waiting) { $waiting.Dispose() }
}
