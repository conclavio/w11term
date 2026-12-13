use super::*;
use w11term::sftp::TEXT_PREVIEW_MAX_BYTES;

pub(super) fn allows_text(file: &Snapshot) -> bool {
    file.hash_only().is_some() && file.bytes() <= TEXT_PREVIEW_MAX_BYTES as u64
}

impl Report {
    pub(super) fn hash_pair_status(&self, pair: [usize; 2]) -> Result<(), &'static str> {
        if !pair
            .iter()
            .all(|&row| self.snapshot(row).is_some_and(allows_text))
        {
            return Err("Text limit · 256 KiB");
        }
        if self.rows[pair[0]] == self.rows[pair[1]] {
            return Err("Same version");
        }
        Ok(())
    }

    pub(super) fn can_read_pair(&self, pair: [usize; 2]) -> bool {
        self.pair == Some(pair) && !self.verify.pending() && self.hash_pair_status(pair).is_ok()
    }
}

pub(super) struct Pair {
    pub(super) hosts: [Offer; 2],
    pub(super) files: [Snapshot; 2],
    pub(super) path: String,
}

impl Pair {
    fn check(&self, result: &Report, row: usize) -> Result<(String, Arc<str>), String> {
        let name = approval_text(&self.hosts[row].name);
        let expected = &self.files[row];
        let text = result.rows[row]
            .as_ref()
            .map_err(|error| format!("{name} · {error}"))?;
        let actual = &result.versions[*text];
        if actual.bytes() != expected.bytes() || actual.sha256() != expected.sha256() {
            return Err(format!(
                "{name} · File changed since the SHA-256 check. Choose Compare again to refresh."
            ));
        }
        let label = format!("{name} · {}", approval_text(&self.path));
        Ok((label, actual.text().ok_or("No text returned")?))
    }

    fn read(self, readers: [Reader; 2], cancel: TransferCancel) -> Result<TextPair, String> {
        let readers = readers.into_iter().map(Ok).collect();
        let result = read_group(readers, self.path.clone(), Mode::Text, cancel)?;
        Ok([self.check(&result, 0)?, self.check(&result, 1)?])
    }
}

impl TerminalApp {
    pub(super) fn group_file_reader(
        &self,
        host: &Offer,
        selected: &BTreeSet<u64>,
    ) -> Result<Reader, &'static str> {
        let expected = host.generation.ok_or("Unavailable at review")?;
        if !selected.contains(&host.pane) {
            return Err("No longer selected and shown");
        }
        let (session, generation) = self
            .group_transfer_connection(host.pane, Direction::Download)
            .filter(|(_, generation)| *generation == expected)
            .ok_or("SSH connection changed")?;
        Ok(Reader {
            generation,
            input: session.input.clone(),
        })
    }

    pub(super) fn read_verified_pair(
        &mut self,
        id: TabId,
        revision: u64,
        pair: Pair,
        cancel: TransferCancel,
        ctx: &ComponentContext<Self>,
    ) {
        let roster = self.host_group_targets();
        let Some(page) = self.host_group_mut(id) else {
            return;
        };
        let selected = page.selected_shown(&roster);
        let ready = move |result| message(id, revision, Action::Verified(result));
        let readers = pair.hosts.each_ref().map(|host| {
            self.group_file_reader(host, &selected)
                .map_err(|error| format!("{} · {error}", approval_text(&host.name)))
        });
        ctx.spawn_background_with_rejection(
            move |stop| {
                if stop.is_cancelled() || cancel.is_cancelled() {
                    return ready(Err("Cancelled".into()));
                }
                let [left, right] = readers;
                // Only submit SFTP work when both reviewed connections are still eligible.
                ready(match (left, right) {
                    (Ok(left), Ok(right)) => pair.read([left, right], cancel),
                    (Err(error), _) | (_, Err(error)) => Err(error),
                })
            },
            ready(Err("Could not start text comparison.".into())),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hash(text: &str) -> Snapshot {
        Snapshot::Hash {
            bytes: text.len() as u64,
            digest: capture::text_digest(text).into(),
        }
    }

    #[test]
    fn only_offer_a_read_for_two_distinct_bounded_hashes() {
        let mut report = Report::from_reads(vec![Ok(hash("a")), Ok(hash("b")), Ok(hash("a"))]);
        assert!(report.can_read_pair([0, 1]));
        assert!(!report.can_read_pair([1, 0]));
        report.select(1, 2);
        assert!(!report.can_read_pair([0, 2]));
        let mut file = hash("a");
        if let Snapshot::Hash { bytes, .. } = &mut file {
            *bytes = TEXT_PREVIEW_MAX_BYTES as u64;
        }
        assert!(allows_text(&file));
        if let Snapshot::Hash { bytes, .. } = &mut file {
            *bytes += 1;
        }
        assert!(!allows_text(&file));
        assert!(!allows_text(&Snapshot::from("text")));
    }

    #[test]
    fn a_same_length_replacement_or_missing_file_cannot_appear_in_the_diff() {
        let pair = Pair {
            hosts: [1, 2].map(|pane| Offer {
                pane,
                generation: Some(4),
                name: format!("Host {pane}"),
                address: format!("a@host{pane}:22"),
            }),
            files: [hash("a\r\n"), hash("b\n")],
            path: "/etc/example".into(),
        };
        let reads = Report::from_reads(vec![Ok("a\r\n".into()), Ok("c\n".into())]);
        assert_eq!(pair.check(&reads, 0).unwrap().1.as_ref(), "a\r\n");
        assert!(pair.check(&reads, 1).unwrap_err().contains("File changed"));
        let reads = Report::from_reads(vec![Ok("a\n".into()), Err("unreadable".into())]);
        assert!(pair.check(&reads, 0).is_err());
        assert!(pair.check(&reads, 1).unwrap_err().contains("unreadable"));
    }
}
