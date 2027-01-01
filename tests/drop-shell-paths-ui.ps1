param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')

$launcher = Join-Path $State 'wsl.exe'
$env:W11TERM_TEST_PANE_DROP = Join-Path $State 'drop.json'
Remove-Item Env:W11TERM_TEST_PASTE_FILE -ErrorAction SilentlyContinue
$realClipboard = $env:W11TERM_VERIFY_HOSTED_PASTE -ceq '1'
if ($realClipboard) {
    if ($env:GITHUB_ACTIONS -cne 'true' -or $env:RUNNER_ENVIRONMENT -cne 'github-hosted') {
        throw 'Real file clipboard testing requires a disposable GitHub-hosted runner'
    }
    Remove-Item Env:W11TERM_TEST_PASTE_FILE_LIST -ErrorAction SilentlyContinue
    Add-Type -AssemblyName System.Windows.Forms
} else {
    $env:W11TERM_TEST_PASTE_FILE_LIST = Join-Path $State 'clipboard-files.json'
}
function Set-FixturePaths([string[]]$Paths) {
    if ($realClipboard) {
        $files = [Collections.Specialized.StringCollection]::new()
        $files.AddRange($Paths)
        [Windows.Forms.Clipboard]::SetFileDropList($files)
        return
    }
    $json = ConvertTo-Json -InputObject $Paths -Compress
    [IO.File]::WriteAllText($env:W11TERM_TEST_PASTE_FILE_LIST, $json, [Text.UTF8Encoding]::new($false))
}
function Drop-Paths([int]$Pane, [string[]]$Paths) {
    [IO.File]::WriteAllText($env:W11TERM_TEST_PANE_DROP, (ConvertTo-Json -InputObject $Paths -Compress))
    $target = Wait-Until "file drop target for pane $Pane" { Find-Element "Drop paths on pane $Pane" $button }
    Invoke-Button $target
}
function Screen([int]$Pane) { (Control @('get-text','--pane',"$Pane")).text }

Add-Type -OutputAssembly $launcher -OutputType ConsoleApplication -TypeDefinition @'
using System;
using System.Text;
public static class WslFixture {
    public static int Main(string[] args) {
        Console.OutputEncoding = new UTF8Encoding(false);
        if (args.Length < 3 || args[0] != "--distribution" || args[1] != "DropLinux") return 2;
        if (args.Length == 6 && args[2] == "--exec" && args[3] == "/usr/bin/wslpath" &&
                args[4] == "-u" && args[5] == @"C:\a b\O'Brien") {
            Console.WriteLine("/custom/c/a b/O'Brien");
            return 0;
        }
        if (args.Length != 4 || args[2] != "--cd" || args[3] != "~") return 3;
        Console.WriteLine("wsl-drop-ready");
        string line;
        while ((line = Console.ReadLine()) != null) Console.WriteLine("wsl-drop=" + line);
        return 0;
    }
}
'@

$catalog = @{ profiles = @{
    'Drop PowerShell' = @{ backend = 'local'; executable = 'powershell.exe'; args = @('-NoProfile', '-NoLogo') }
    'Drop WSL' = @{ backend = 'local'; executable = $launcher; args = @('--distribution','DropLinux','--cd','~') }
} }
[IO.File]::WriteAllText($profiles, ($catalog | ConvertTo-Json -Depth 6))
$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--cols','140','--profile','"Drop PowerShell"') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $psPane = (Sessions | Where-Object label -eq 'Drop PowerShell').id
    Wait-Text $psPane 'PS '
    # A previous run's PSReadLine prediction can otherwise display the
    # expected paths before the clipboard or drop action has run.
    $show = 'ShowDrop' + [guid]::NewGuid().ToString('N').Substring(0,6)
    Type-Line 'if (Get-Module PSReadLine) { Set-PSReadLineOption -HistorySaveStyle SaveNothing }'
    Type-Line ('function ' + $show + ' { (''drop''+''-ps='')+([string]::Join(''|'', [string[]]$args)) }')
    Type-Line 'function prompt { ''> '' }'
    Type-Line "'ps-drop-' + 'ready'"
    Wait-Text $psPane 'ps-drop-ready'
    Type-Text "$show "
    Wait-Text $psPane "> $show"
    Run-Palette 'Split right with Drop WSL'
    $wslPane = Wait-Until 'WSL pane opened in the same tab' {
        (Sessions | Where-Object { $_.label -eq 'Drop WSL' -and $_.active }).id
    }
    Wait-Text $wslPane 'wsl-drop-ready'

    Drop-Paths $psPane @('C:\With space', ("C:\O'Brien" + [char]0x2019 + 's'))
    Wait-Focus $psPane
    Wait-Text $psPane "$show 'C:\With space'"
    if ((Screen $wslPane) -match 'With space') { throw 'The PowerShell drop reached the WSL pane' }
    if ((Screen $psPane).Contains('drop-ps=')) { throw 'PowerShell drop submitted the input' }
    Press-Key 13
    Wait-Text $psPane ("drop-ps=C:\With space|C:\O'Brien" + [char]0x2019 + 's')

    Set-FixturePaths @('C:\clip one', "D:\O'Neil")
    Type-Text "$show tag "
    Wait-Text $psPane "$show tag"
    Invoke-TabMenuAction 'Paste raw (no bracketed paste)' -Submenu 'Clipboard'
    Type-Text 'pasted '
    Wait-Text $psPane 'pasted'
    if ((Screen $psPane).Contains('clip one')) { throw 'Raw paste inserted file paths' }
    Invoke-TabMenuAction 'Paste' -Submenu 'Clipboard'
    Wait-Text $psPane "$show tag pasted 'C:\clip one' 'D:\O''Neil'"
    if ((Screen $psPane).Contains('drop-ps=tag|pasted')) { throw 'PowerShell paste submitted the input' }
    if ((Screen $wslPane).Contains('clip one')) { throw 'PowerShell paste reached WSL' }
    Press-Key 13
    Wait-Text $psPane "drop-ps=tag|pasted|C:\clip one|D:\O'Neil"

    Run-Palette 'Enable read-only pane input'
    $null = Wait-Until 'PowerShell drops disabled in read-only mode' {
        !(Find-Element "Drop paths on pane $psPane" $button)
    }

    Drop-Paths $wslPane @("C:\a b\O'Brien", '\\wsl.localhost\DropLinux\home\me')
    Wait-Focus $wslPane
    $quotedWsl = "'/custom/c/a b/O'\''Brien' '/home/me'"
    Wait-Text $wslPane $quotedWsl
    if ((Screen $wslPane).Contains('wsl-drop=')) { throw 'WSL drop submitted the input' }
    Press-Key 13
    Wait-Text $wslPane ("wsl-drop=" + $quotedWsl)

    Set-FixturePaths @("C:\a b\O'Brien", '\\wsl.localhost\DropLinux\home\clip two')
    Type-Text 'from-files '
    Wait-Text $wslPane 'from-files'
    Invoke-TabMenuAction 'Paste' -Submenu 'Clipboard'
    $quotedPaste = "from-files '/custom/c/a b/O'\''Brien' '/home/clip two'"
    Wait-Text $wslPane $quotedPaste
    if ((Screen $wslPane).Contains('wsl-drop=from-files')) { throw 'WSL paste submitted the input' }
    if ((Screen $psPane).Contains('clip two')) { throw 'WSL paste reached PowerShell' }
    Press-Key 13
    Wait-Text $wslPane ("wsl-drop=" + $quotedPaste)
} catch {
    if ($psPane) { Write-Output ("PowerShell screen:" + [Environment]::NewLine + (Screen $psPane)) }
    if ($wslPane) { Write-Output ("WSL screen:" + [Environment]::NewLine + (Screen $wslPane)) }
    throw
} finally {
    Close-FixtureApp $app
}
