use super::*;

const PROBE: &str = concat!(
    "# w11term-health-process-handle-path-v1\n",
    include_str!("../../health-process-identity.sh"),
    include_str!("../../health-process-handle-path.sh"),
);

pub struct HandleLocation {
    pub directory: String,
    pub name: Option<String>,
}

impl ProcessHandle {
    pub fn files_path(&self) -> Option<&str> {
        let path = str::from_utf8(&self.target).ok()?;
        let suffix = path.strip_prefix('/')?;
        (path == "/"
            || !path.chars().any(char::is_control)
                && suffix
                    .split('/')
                    .all(|part| !matches!(part, "" | "." | "..")))
        .then_some(path)
    }
}

impl Target {
    pub fn process_handle_location_blocking(
        self,
        (pid, started): (NonZeroU32, u64),
        handle: &ProcessHandle,
        boot_id: Option<&str>,
        cancel: oneshot::Receiver<()>,
    ) -> Result<HandleLocation> {
        let path = handle
            .files_path()
            .context("The descriptor has no navigable path")?;
        let argument = |value: Option<u64>| {
            triage::quote(&value.map(|number| number.to_string()).unwrap_or_default())
        };
        let command = format!(
            "/bin/sh -c {} w11term-health-process-handle-path {pid} {started} {} {} {} {} {}",
            triage::quote(PROBE),
            handle.number,
            triage::quote(path),
            triage::quote(boot_id.unwrap_or_default()),
            argument(handle.mount_id),
            argument(handle.inode),
        );
        let output = self.read_blocking(
            "SSH process handle path",
            command,
            Duration::from_secs(7),
            1024,
            cancel,
        )?;
        match output.as_slice() {
            b"directory\n" => Ok(HandleLocation {
                directory: path.to_owned(),
                name: None,
            }),
            b"file\n" => {
                let (directory, name) = path.rsplit_once('/').context("Missing handle parent")?;
                ensure!(!name.is_empty(), "Missing file name in handle path");
                let directory = if directory.is_empty() { "/" } else { directory };
                Ok(HandleLocation {
                    directory: directory.to_owned(),
                    name: Some(name.to_owned()),
                })
            }
            _ => anyhow::bail!("Invalid process handle path response"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_literal_absolute_paths_can_be_sent_to_files() {
        for (target, expected) in [
            (b"/".as_slice(), Some("/")),
            (
                b"/var/log/worker's note (deleted)",
                Some("/var/log/worker's note (deleted)"),
            ),
            (b"pipe:[42]", None),
            (b"/var//log", None),
            (b"/var/../log", None),
            (b"/var/./log", None),
            (b"/tmp/a\nb", None),
            (b"/tmp/a\xff", None),
        ] {
            let handle = ProcessHandle {
                number: 3,
                target: target.to_vec(),
                offset: None,
                flags: None,
                mount_id: None,
                inode: None,
                socket: None,
            };
            assert_eq!(handle.files_path(), expected);
        }
    }
}
