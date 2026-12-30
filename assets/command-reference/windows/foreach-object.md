# ForEach-Object

> Transform each incoming object. Inside a script block, $_ refers to the current item.
> See also: `Where-Object`, `Select-Object`, `Measure-Object`.
> More information: <https://learn.microsoft.com/en-us/powershell/module/microsoft.powershell.core/foreach-object?view=powershell-5.1>.

- Convert the sizes of local files to rounded kilobytes

`Get-ChildItem -File | ForEach-Object { [math]::Round($_.Length / 1KB, 1) }`

- Extract service display names using the property shortcut

`Get-Service | ForEach-Object -MemberName DisplayName`

- Print a short label for each process

`Get-Process | ForEach-Object { '{0}  {1}' -f $_.Id, $_.ProcessName }`
