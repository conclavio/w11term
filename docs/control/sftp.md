# SFTP operations and transfers

[CLI reference](../../CONTROL.md) · [Guides](../README.md) · [w11term](../../README.md)

- [SFTP](#sftp)
  - [Control drawer transfers](#control-drawer-transfers)
- [Run SFTP operations](#run-sftp-operations)

## SFTP

SFTP is available through a pane's **existing authenticated SSH connection**, on a separate, lazily opened subsystem channel. It never starts a local shell, opens a second SSH login, or changes window/tab focus. A server must offer the `sftp` subsystem; a rejected subsystem leaves the terminal usable. Remote paths are evaluated by the server, independently of the shell's current directory. Use `realpath .` to discover the SFTP working directory, and prefer absolute remote paths in scripts.

### Control drawer transfers

```powershell
$active = & $ctl --pid 12345 sftp list-transfers | ConvertFrom-Json
$active.result.transfers
& $ctl --pid 12345 sftp list-transfers --pane 7
& $ctl --pid 12345 sftp cancel-transfer $active.result.transfers[0].transfer_id
& $ctl --pid 12345 sftp wait-transfer $active.result.transfers[0].transfer_id --timeout 30
```

`list-transfers` samples active drawer transfers across the selected process.
Each row has `transfer_id`, `pane`, `window_id`, `tab_id`, `label`, `operation`,
`state`, `remote`, `progress`, and `batch`. Operations are `prepare-upload`,
`upload-file`, `upload-folder`, `download-file`, and `download-folder`.
A transfer is `preparing`, `running`, or `cancelling`. When available,
`progress` has `bytes`, the estimated `total`,
and the number of completed `files`. A multi-item batch has one-based `item`
and `total` in `batch`. Progress and batch data can be `null`.

Pass the exact `transfer_id` from the same process to `cancel-transfer`. The ID
stays with the batch across items and pane moves. An accepted cancellation
returns `cancelling`, `already-cancelling`, or `cancelled-before-start` in
`result.state`. An in-flight transfer may still need to close its remote
handle. A finished transfer or one from an earlier connection on a live pane
fails with a stale ID error. A closed pane returns an unknown-pane error.
The commands leave the selected pane and window focus alone.

`wait-transfer` takes the same ID and waits for that transfer's final journal
result, or returns it immediately if retained. The reply's `result` contains
`pane`, `sequence`, `timestamp_ms`, and `transfer` with the same fields as the
`sftp-transfer` event data. Inspect `outcome` for `completed`, `cancelled`,
`failed`, or `interrupted`. Any recorded outcome is a successful wait.
The default timeout is 30 seconds. The transfer keeps running if the wait times
out. A closed pane or an unknown or evicted ID returns an error.

Direct pipe clients send
`{"verb":"list-sftp-transfers","pane":7}` or
`{"verb":"cancel-sftp-transfer","transfer_id":"7:2:11"}`. To wait, send
`{"verb":"wait-sftp-transfer","transfer_id":"7:2:11","timeout_seconds":30}`.

## Run SFTP operations

```powershell
& $ctl --pid 12345 sftp --pane $pane info
& $ctl --pid 12345 sftp --pane $pane ls /var/log
& $ctl --pid 12345 sftp --pane $pane get /tmp/output.bin .\output.bin
& $ctl --pid 12345 sftp --pane $pane get /tmp/output.bin .\output.bin --sha256 $expectedDigest
& $ctl --pid 12345 sftp --pane $pane get-dir /tmp/diagnostics .\incident-042
& $ctl --pid 12345 sftp --pane $pane put .\input.bin /tmp/input.bin
& $ctl --pid 12345 sftp --pane $pane put-dir .\cockpit /tmp/cockpit-v2
& $ctl --pid 12345 sftp --pane $pane mkdir /tmp/work --permissions 0750
& $ctl --pid 12345 sftp --pane $pane rename /tmp/input.bin /tmp/work/input.bin
& $ctl --pid 12345 sftp --pane $pane stat /tmp/work/input.bin
& $ctl --pid 12345 sftp --pane $pane remove_file /tmp/work/input.bin
& $ctl --pid 12345 sftp --pane $pane remove_dir /tmp/work

$directory = & $ctl --pid 12345 sftp --pane $pane opendir /var/log | ConvertFrom-Json
$handle = $directory.result.sftp.handle
do {
    $page = & $ctl --pid 12345 sftp --pane $pane readdir --handle $handle | ConvertFrom-Json
    if (-not $page.ok) { throw $page.error }
    $page.result.sftp.entries
} until ($page.result.sftp.eof)
& $ctl --pid 12345 sftp --pane $pane close --handle $handle
```

`get` and `put` stream binary files in bounded chunks inside the GUI; file contents do not pass through JSON or the clipboard. Local paths resolve in the CLI caller's working directory, including when the GUI started elsewhere. The destination parent must exist. Both commands refuse to replace existing destinations unless `--overwrite` is given. A download publishes a temporary file atomically only after the transfer and remote close succeed. An upload writes directly to the remote destination; failures, timeouts, or disconnects can leave partial remote files, including a truncated previous file with `--overwrite`. Success acknowledges SFTP writes and close; use `fsync` on an open handle when server-side durability is required.

A folder download builds a temporary tree in the destination’s parent directory.
After all reads and closes succeed, it publishes the tree under the requested
name. The command refuses an existing destination, including an empty directory.
It copies regular files and directories and counts skipped symbolic links and
special entries. A Windows filename collision ends the operation. Traversal
allows 32 levels below the root, 65,536 returned directory entries and 8 MiB of
entry-name bytes across the transfer. The server can change files during a
download. The result reflects the files read during the transfer.

A folder upload creates the requested remote directory and requires its parent
to exist. The destination can have a different name from the source folder.
`remote` preserves the requested path. Once the server resolves the parent,
`resolved_remote` gives the absolute destination used by the transfer.
An existing destination, including an empty directory, stops the transfer.
Empty directories and empty files are copied. Windows reparse points such as
junctions inside the tree are counted as skipped. A reparse point supplied as
the source root is rejected. Interruption after remote creation can leave a
partial tree. The reply identifies the destination so you can inspect it before
retrying. A file counts as complete once the server acknowledges all writes
and the final close. An upload allows 32 directory levels below the root,
65,536 entries, and 8 MiB of entry names. w11term reads each file in chunks
and checks its length against the size reported when it opened the file.

The command surface covers SFTP v3:

| Commands | Arguments / result |
| --- | --- |
| `info` | Negotiated version, advertised extensions, open-handle count, read/write chunk limits |
| `get REMOTE LOCAL --sha256 HEX` | Verify a single-file download against 64 hexadecimal digits before publishing the local file. A mismatch preserves any existing destination. Success adds `sha256` to `result.sftp`. Direct pipe clients set `expected_sha256` on the `get` operation. |
| `get REMOTE LOCAL --sha256 HEX --resume` | Keep an interrupted download in a `.w11term-download-*.part` file beside `LOCAL`. Repeat with the same local path and digest on any live connection to continue. Success includes `resumed_from`, the byte offset used for the first remote read. The whole file is verified before publication. A digest mismatch discards the partial file. Direct pipe clients set `resume: true` alongside `expected_sha256`. |
| `sha256 PATH [--max-bytes N]` | Hash a regular remote file over SFTP without creating a local copy. Returns lowercase hexadecimal `sha256` and the number of `bytes` hashed in `result.sftp`. A limit violation, interruption, or observed modification aborts the operation without returning a digest. Direct pipe clients send `{"op":"sha256","path":"PATH","max_bytes":N}` and may omit `max_bytes`. |
| `put LOCAL REMOTE --atomic [--overwrite]` | Stage a single file next to its destination before publishing it. Replacing a regular file requires both `--overwrite` and `posix-rename@openssh.com`. Success returns `atomic: true`. Direct pipe clients set `atomic: true` on the `put` operation. |
| `get-dir REMOTE NEW_LOCAL_DIRECTORY` | Recursively download a directory into the exact local path. Its parent must exist. The final rename retries Windows sharing errors within the transfer deadline. If publication still fails and the completed tree can be verified, the error includes its staging path. Success returns `files`, `directories` (including the root), `skipped`, and `bytes_transferred`. |
| `get … --preserve-mtime`, `get-dir … --preserve-mtime` | Keep the SFTP server’s reported modification time on the staged file or tree before publishing it. File downloads use handle metadata, and folder downloads include files and directories with a reported time. Entries without a time keep their local write time. Direct pipe clients set `preserve_mtime: true`. |
| `put-dir LOCAL NEW_REMOTE_DIRECTORY` | Recursively upload to the exact remote path. Success returns `files`, `directories` (including the root), `skipped`, and `bytes_transferred`. |
| `put … --preserve-times`, `put-dir … --preserve-times` | Send the source regular file’s access and modification times after its data. Atomic uploads apply the timestamps before publishing. A timestamp error fails the transfer. A direct file or folder upload may already have written remote data. Direct pipe clients set `preserve_times: true`. |
| `ls [PATH]` | Collect directory entries (default `.`); maximum 8 MiB JSON, then use paged reads |
| `find ROOT [QUERY] [--regex] [--match-case] [--kind TYPE]` | Search filenames recursively with a pattern up to 256 bytes. The default is a case-insensitive literal. `--regex` uses Rust regex syntax, and `--match-case` enables case-sensitive matching. `--kind` keeps entries of type `file`, `directory`, or `symlink`. You can omit the query with `--kind`. Returns the canonical `root`, `matches` with `parent`, `name` and a known `kind`, scan counts, and `truncated` and `cancelled` flags. A search examines up to 128 folders, 16,384 entries, 200 matches and 24 nested levels, with a 4096-byte path limit. Direct pipe clients send `{"op":"find","path":"ROOT","query":"QUERY"}` with optional fields `regex`, `match_case`, and `kind`. Use an empty query for a type-only request. |
| `opendir PATH`, `readdir --handle ID`, `close --handle ID` | Persistent opaque handle, one server page at a time, explicit `eof` |
| `open PATH [--flags FLAGS]` | Comma-separated `read,write,append,create,truncate,exclusive`; default `read`; returns handle |
| `read --handle ID [--offset N] [--length N]` | Default offset 0, length 32768; returns `data_base64`, `bytes_read`, `eof`. Short reads are possible; EOF requires the server's EOF response |
| `write --handle ID [--offset N] --base64 DATA` | Binary bytes at an explicit offset (default 0), returns `bytes_written` |
| `stat PATH`, `lstat PATH`, `fstat --handle ID` | `attrs` containing size, ownership, Unix permissions/type, and timestamps as reported by the server |
| `setstat PATH`, `fsetstat --handle ID` | Attributes: `--size N`, `--uid N --gid N`, `--permissions OCTAL`, `--atime UNIX_SECONDS --mtime UNIX_SECONDS` |
| `mkdir PATH [ATTRIBUTES]` | Same attributes as setstat; no automatic parent creation |
| `rename FROM TO` | Standard v3 rename semantics; no implicit delete/overwrite fallback |
| `remove-file PATH`, `remove-dir PATH` | File/symlink removal or empty-directory removal; no recursive deletion |
| `realpath PATH`, `readlink PATH` | Server-provided names in `entries` |
| `symlink TARGET LINK [--spec-order]` | OpenSSH wire order by default; use `--spec-order` for strict original-draft servers |
| `hardlink FROM TO`, `fsync --handle ID`, `statvfs PATH`, `limits`, `expand-path PATH` | Corresponding OpenSSH extensions, only when the required version is advertised |

Underscore command aliases such as `remove_file` and `remove_dir` are accepted by the CLI. `--` ends option parsing for paths beginning with `--`. Reads and writes are limited to the negotiated chunk size (at most 32768 bytes); `info` reports the actual limit. `get`/`put` have no whole-file size cap. Metadata pairs (`uid`/`gid`, `atime`/`mtime`) must be supplied together. Symlink ordering follows [OpenSSH's documented interoperability convention](https://github.com/openssh/openssh-portable/blob/master/PROTOCOL).

Resumable downloads require a destination volume that supports Windows file ownership and access controls. Resumed files retain the checkpoint's protected Windows permissions for your account and SYSTEM when published. An older checkpoint with other permissions, or a checkpoint larger than the remote file's reported size, is kept for inspection. To start over, choose a different local filename or repeat the verified download without `--resume`.

Handles belong to one pane, survive separate CLI invocations, and must be closed explicitly. At most 128 explicit handles may be held per pane (the server can impose a lower limit). After five minutes without SFTP requests, the subsystem closes and all handles expire. Pane closure, channel failure, and operation timeout also invalidate handles. A later command can open a fresh subsystem on the same authenticated SSH connection; failed mutations are never retried automatically. SFTP operations serialize per pane through a bounded queue while terminal input/output continues independently.

SFTP operations default to a **600-second total deadline**, including queue time; `--timeout SECONDS` accepts 1–3600. Individual server packets also have a ten-second response deadline. The CLI allows five extra seconds for the JSON reply. A timeout means the operation may have completed or partially modified its destination; inspect before retrying. Closing the CLI alone does not guarantee cancellation; closing the pane cancels its SFTP worker.

Direct pipe requests use a nested operation. All local transfer paths must be absolute. Operation names/fields match the table above, except `get`/`put` use `remote`, `local`, `overwrite`; `read` uses `len`; `write` uses `data_base64`; attributes use an `attrs` object with decimal numeric values; and `symlink` uses `target`, `path`, optional `spec_order`. `open.flags` is an array of strings.

```json
{"verb":"sftp","pane":1,"timeout_seconds":600,"operation":{"op":"get","remote":"/tmp/output.bin","local":"C:\\tests\\output.bin","overwrite":false}}
{"verb":"sftp","pane":1,"operation":{"op":"get-dir","remote":"/tmp/diagnostics","local":"C:\\tests\\incident-042"}}
{"verb":"sftp","pane":1,"operation":{"op":"put-dir","local":"C:\\Projects\\cockpit","remote":"/tmp/cockpit-v2"}}
{"verb":"sftp","pane":1,"operation":{"op":"mkdir","path":"/tmp/work","attrs":{"permissions":488}}}
{"verb":"sftp","pane":1,"operation":{"op":"open","path":"/tmp/output.bin","flags":["read"]}}
{"verb":"sftp","pane":1,"operation":{"op":"read","handle":7,"offset":0,"len":32768}}
{"version":1,"ok":true,"result":{"pane":1,"sftp":{"handle":7,"directory":false}}}
```

SFTP replies use the same `ok` / `error` envelope and exit status as other commands, with results under `result.sftp`. Non-SSH panes and unavailable/closed connections fail clearly.
