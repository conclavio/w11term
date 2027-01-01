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
