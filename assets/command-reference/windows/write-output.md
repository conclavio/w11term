# Write-Output

> Pass objects to the next command. At the end of a pipeline, PowerShell displays the result.
> See also: `Out-String`, `Measure-Object`, `ForEach-Object`.
> More information: <https://learn.microsoft.com/en-us/powershell/module/microsoft.powershell.utility/write-output?view=powershell-5.1>.

- Send a message through the success stream

`Write-Output 'Health check complete'`

- Sort several values as individual objects

`Write-Output 30, 10, 20 | Sort-Object`

- Pass an entire array as one object and count it

`Write-Output -NoEnumerate (1..8) | Measure-Object`
