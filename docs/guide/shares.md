# Share Windows folders over SSH

[All guides](../README.md) · [CLI reference](../../CONTROL.md) · [w11term](../../README.md)

## Share a Windows folder with Linux

Connect to a saved SSH profile, open **More → SSH & profiles → Shared folders… → Add folder…**, and choose a local NTFS directory. Check the displayed SSH account, host and fingerprint. Enter a mount name and select **Save folder**. For example, sharing `C:\Projects\sprites` as `sprites` makes its files available at `~/windows/sprites` on Linux. New and existing folders default to **Read-only**.

Linux reports the Windows modification and access times for shared files and directories with whole-second precision. SSHFS may briefly cache these values after a Windows edit. [SFTP file attributes](https://datatracker.ietf.org/doc/html/draft-ietf-secsh-filexfer-02#section-5)

Select **Allow write access** when adding a folder to let programs running as that Linux account create, edit, rename and delete files in it. The saved row shows **Read/write**. To change access, choose **Forget**, then select the directory again. Writable selections exclude w11term’s private data directory and the active profile catalog.

Linux waits for Windows to commit each write. An interrupted upload can leave a partial file. If the connection drops after Windows commits a write but before the reply arrives, check the file after reconnecting. The new mount never replays pending writes. Editing file contents requires local NTFS with Windows transaction support. EFS-encrypted files and conflicting Windows opens can cause a write to fail. Renaming to an existing destination is refused. [Windows transactional file I/O](https://learn.microsoft.com/en-us/windows/win32/fileio/programming-considerations-for-transacted-fileio-)

Writable exports check the selected volume before writes, file growth, creation, and renames. They refuse operations projected to leave less than the smaller of 256 MiB and 5% of the volume free. Reads, deletions, and shrinking files are still available. Other Windows processes can change available space after the check.

**Unmount** stops the current export. **Mount** retries it. **Forget** revokes the saved permission. Reconnecting the same profile can remount its folders. A changed host key, account, profile identity or replaced Windows directory requires a new selection. Windows keeps the grants under `%LOCALAPPDATA%\w11term\folder-shares`. A copied profile carries only an opaque identifier. Drive roots, junctions, reparse points and multiply linked files are excluded.

**Mount on connect** is on by default for each saved folder. Clear it when adding a folder to mount it now and leave it unmounted on future connections. You can also change it on the saved row. The checkbox controls future connections. Use **Mount** or **Unmount** for the current one.

Older builds decline to load a grant file containing settings they do not recognize. Before switching back, forget writable grants and turn **Mount on connect** on for folders you want to keep in a build that predates that checkbox.

To stop sharing every folder for a profile, open **Settings**, edit the saved SSH profile and choose **Revoke all shared folders…**. Confirm the profile name. This works while the host is offline. Running exports for that profile refuse new reads and writes. Revocation waits for admitted writes to finish. Reconnecting leaves the folders unmounted until you select them again. Files already read or cached on Linux remain available there. Other profiles and open SSH shells keep working.

On a mounted row, **Copy POSIX shell path** puts its absolute path on the Windows clipboard as one shell argument, with quotes where needed. The row shows visible escapes for invisible formatting or control characters. **Open in SFTP drawer** lists the exact path over the originating pane’s SSH connection, including paths with characters that prevent shell copying. This works when the host exposes the mount at the same absolute path through SFTP, even if SFTP starts in another directory.

The remote account needs SSH exec channels, stock SSHFS 3, `fusermount3` 3.15 or newer, access to `/dev/fuse`, and ordinary Linux shell utilities including util-linux. Run `fusermount3 --version` on the host to check. Version 3.14 can leave an owner-only mount behind after SSHFS exits. w11term reports older helpers before creating the mount. The interactive SSH shell remains available. [SSHFS passive mode](https://github.com/libfuse/sshfs/blob/ba33bab77006cfb81cbd6ecc44a8fc2728d24793/sshfs.rst#L150-L154) · [libfuse owner-only unmount fix](https://github.com/libfuse/libfuse/blob/fuse-3.15.0/util/fusermount.c#L1164-L1201)
