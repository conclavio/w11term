use super::{
    ConversationEndpoints, Format, LocalCapture, SourceStamp, read_format,
    summary::{check_record_limit, ip, pcapng},
};
use crate::ssh::triage::packet_capture::ClassicPcap;
use anyhow::{Context, Result, ensure};
use serde::Serialize;
use std::{
    fs::File,
    io::{self, BufReader, BufWriter, Read, Seek, SeekFrom, Write},
    net::SocketAddr,
    ops::Range,
    path::{Path, PathBuf},
};

mod archive;
mod manifest;
mod selection;
pub use selection::ExcerptSelection;

pub struct CaptureExcerptPlan {
    source: PathBuf,
    stamp: SourceStamp,
    format: Format,
    time: Option<ExcerptTime>,
    endpoints: Option<ConversationEndpoints>,
}

#[derive(Clone)]
enum ExcerptTime {
    Elapsed(Range<i128>),
    Absolute(Range<i128>),
}

impl ExcerptTime {
    fn bounds(&self) -> &Range<i128> {
        match self {
            Self::Elapsed(bounds) | Self::Absolute(bounds) => bounds,
        }
    }
}

#[derive(Serialize)]
pub struct CaptureExcerpt {
    pub path: PathBuf,
    pub packets: u32,
}

pub struct CaptureExcerptPairPlan {
    plans: [CaptureExcerptPlan; 2],
    origins: [Option<i128>; 2],
    manifest: Option<manifest::Manifest>,
    clip_history: Vec<ExcerptSelection>,
}

#[derive(Serialize)]
pub struct CaptureExcerptPair {
    pub folder: PathBuf,
    pub excerpts: [CaptureExcerpt; 2],
}

const PAIR_SIDES: [&str; 2] = ["before", "after"];

impl CaptureExcerptPair {
    /// Locate the two captures in an exported pair, in comparison order.
    pub fn paths_in(folder: &Path) -> Result<[PathBuf; 2]> {
        ensure!(
            folder.is_absolute(),
            "Choose an absolute packet excerpt folder"
        );
        ensure!(
            folder
                .metadata()
                .context("Opening the packet excerpt folder")?
                .is_dir(),
            "Choose a directory containing a pair of packet excerpts"
        );
        let [before, after] = PAIR_SIDES;
        Ok([find_excerpt(folder, before)?, find_excerpt(folder, after)?])
    }

    /// Verify a pair's manifest before restoring its clocks. Older pairs open directly.
    pub fn open(paths: [PathBuf; 2]) -> Result<[LocalCapture; 2]> {
        Self::scan(paths, None)
    }

    pub(super) fn scan(
        paths: [PathBuf; 2],
        offsets: Option<Range<i128>>,
    ) -> Result<[LocalCapture; 2]> {
        let [before, after] = &paths;
        ensure!(
            before.is_absolute() && after.is_absolute(),
            "Choose absolute packet excerpt paths"
        );
        if let Some(folder) = before
            .parent()
            .filter(|folder| after.parent() == Some(folder))
            && let Some(manifest) =
                manifest::Manifest::read(folder).context("Reading the packet excerpt manifest")?
        {
            return manifest.scan(paths, offsets);
        }
        let [before, after] = paths;
        Ok([
            LocalCapture::scan(before, offsets.clone(), None, None)
                .context("Opening the before capture")?,
            LocalCapture::scan(after, offsets, None, None).context("Opening the after capture")?,
        ])
    }
}

fn find_excerpt(folder: &Path, side: &str) -> Result<PathBuf> {
    let mut found = None;
    for format in [Format::Pcap, Format::PcapNg] {
        let path = folder.join(format!("{side}.{}", format.extension()));
        let metadata = match path.metadata() {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error).with_context(|| format!("Reading {}", path.display())),
        };
        ensure!(
            metadata.is_file(),
            "Expected a capture file at {}",
            path.display()
        );
        ensure!(
            found.is_none(),
            "The excerpt folder contains both {side}.pcap and {side}.pcapng"
        );
        found = Some(path);
    }
    found.with_context(|| format!("The excerpt folder needs {side}.pcap or {side}.pcapng"))
}

impl CaptureExcerptPairPlan {
    pub(super) fn new(
        plans: [CaptureExcerptPlan; 2],
        origins: [Option<i128>; 2],
        clip_history: Vec<ExcerptSelection>,
    ) -> Self {
        Self {
            plans,
            origins,
            manifest: None,
            clip_history,
        }
    }

    /// Clip two captures on their own elapsed clocks, using a shared window or conversation.
    pub fn from_captures(
        [before, after]: [PathBuf; 2],
        endpoints: Option<ConversationEndpoints>,
        elapsed: Option<Range<i128>>,
    ) -> Result<Self> {
        ensure!(
            endpoints.is_some() || elapsed.is_some(),
            "Provide an elapsed interval or a conversation pair"
        );
        let time = elapsed.map(ExcerptTime::Elapsed);
        Ok(Self::new(
            [
                CaptureExcerptPlan::prepare(before, time.clone(), endpoints, None)
                    .context("Preparing the Before excerpt")?,
                CaptureExcerptPlan::prepare(after, time, endpoints, None)
                    .context("Preparing the After excerpt")?,
            ],
            [None; 2],
            Vec::new(),
        ))
    }

    /// Clip a portable pair, verifying its files and keeping its recorded clocks.
    pub fn from_folder(
        folder: &Path,
        endpoints: Option<ConversationEndpoints>,
        elapsed: Option<Range<i128>>,
    ) -> Result<Self> {
        let paths = CaptureExcerptPair::paths_in(folder)?;
        let mut plan = Self::from_captures(paths, endpoints, elapsed)?;
        plan.manifest =
            manifest::Manifest::read(folder).context("Reading the packet excerpt manifest")?;
        Ok(plan)
    }

    pub fn before_source(&self) -> &Path {
        self.plans[0].source()
    }

    pub fn save(self, parent: &Path) -> Result<CaptureExcerptPair> {
        publish_pair(parent, |stage, folder| {
            let mut excerpts = self.write_pair(stage)?;
            for excerpt in &mut excerpts {
                excerpt.path = published_capture_path(&excerpt.path, folder)?;
            }
            Ok(CaptureExcerptPair {
                folder: folder.to_owned(),
                excerpts,
            })
        })
    }

    fn write_pair(self, stage: &Path) -> Result<[CaptureExcerpt; 2]> {
        let names = std::array::from_fn::<_, 2, _>(|index| {
            format!("{}.{}", PAIR_SIDES[index], self.plans[index].extension())
        });
        let [before, after] = self.plans;
        let conversation = before.endpoints;
        let times = [before.time.clone(), after.time.clone()];
        let ([before_file, after_file], mut clip_history) = match self.manifest {
            Some(manifest) => {
                let (files, history) = manifest.into_parts();
                (files.map(Some), history)
            }
            None => ([None, None], self.clip_history),
        };
        let (before, before_origin) = before
            .save_with_empty(stage.join(&names[0]), true, self.origins[0], before_file)
            .context("Saving the Before excerpt")?;
        let (after, after_origin) = after
            .save_with_empty(stage.join(&names[1]), true, self.origins[1], after_file)
            .context("Saving the After excerpt")?;
        let origins = [before_origin, after_origin];
        clip_history.push(ExcerptSelection::new(conversation, times, origins));
        manifest::Manifest::save(stage, [&before.path, &after.path], origins, clip_history)
            .context("Saving the packet excerpt manifest")?;
        Ok([before, after])
    }
}

fn publish_pair<T>(parent: &Path, write: impl FnOnce(&Path, &Path) -> Result<T>) -> Result<T> {
    ensure!(parent.is_absolute(), "Choose an absolute export folder");
    const PREFIX: &str = ".w11term-packet-excerpts-";
    let stage = tempfile::Builder::new().prefix(PREFIX).tempdir_in(parent)?;
    let suffix = stage
        .path()
        .file_name()
        .and_then(std::ffi::OsStr::to_str)
        .and_then(|name| name.strip_prefix(PREFIX))
        .context("Naming the packet excerpt folder")?;
    let folder = parent.join(format!("packet-excerpts-{suffix}"));
    let prepared = write(stage.path(), &folder)?;
    crate::local_files::publish_new_directory(stage.path(), &folder)
        .with_context(|| format!("Publishing paired excerpts in {}", folder.display()))?;
    // The old staging name is free after the move. Disarm its cleanup.
    let _ = stage.keep();
    Ok(prepared)
}

fn published_capture_path(path: &Path, folder: &Path) -> Result<PathBuf> {
    Ok(folder.join(path.file_name().context("Naming a packet excerpt")?))
}

impl CaptureExcerptPlan {
    pub fn elapsed(source: PathBuf, bounds: Range<i128>) -> Result<Self> {
        Self::prepare(source, Some(ExcerptTime::Elapsed(bounds)), None, None)
    }

    pub fn conversation(
        source: PathBuf,
        endpoints: ConversationEndpoints,
        elapsed: Option<Range<i128>>,
    ) -> Result<Self> {
        Self::prepare(
            source,
            elapsed.map(ExcerptTime::Elapsed),
            Some(endpoints),
            None,
        )
    }

    pub(super) fn absolute(
        source: PathBuf,
        bounds: Range<i128>,
        expected: SourceStamp,
    ) -> Result<Self> {
        Self::prepare(
            source,
            Some(ExcerptTime::Absolute(bounds)),
            None,
            Some(expected),
        )
    }

    pub(super) fn conversation_absolute(
        source: PathBuf,
        endpoints: ConversationEndpoints,
        bounds: Option<Range<i128>>,
        expected: SourceStamp,
    ) -> Result<Self> {
        Self::prepare(
            source,
            bounds.map(ExcerptTime::Absolute),
            Some(endpoints),
            Some(expected),
        )
    }

    fn prepare(
        source: PathBuf,
        time: Option<ExcerptTime>,
        endpoints: Option<ConversationEndpoints>,
        expected: Option<SourceStamp>,
    ) -> Result<Self> {
        ensure!(
            source.is_absolute(),
            "Choose an absolute source capture path"
        );
        ensure!(
            time.as_ref().is_none_or(|time| !time.bounds().is_empty()),
            "Choose a nonempty capture interval"
        );
        if let Some(endpoints) = endpoints {
            validate_endpoints(endpoints)?;
        }
        let (mut file, stamp) = open_source(&source, expected)?;
        let format = read_format(&mut file, stamp.bytes)?;
        Ok(Self {
            source,
            stamp,
            format,
            time,
            endpoints,
        })
    }

    pub fn source(&self) -> &Path {
        &self.source
    }

    pub fn extension(&self) -> &'static str {
        self.format.extension()
    }

    pub fn save(self, destination: PathBuf) -> Result<CaptureExcerpt> {
        self.save_with_empty(destination, false, None, None)
            .map(|(excerpt, _)| excerpt)
    }

    fn save_with_empty(
        self,
        destination: PathBuf,
        allow_empty: bool,
        known_origin: Option<i128>,
        verified: Option<manifest::CaptureFile>,
    ) -> Result<(CaptureExcerpt, Option<i128>)> {
        ensure!(
            destination.is_absolute() && destination.file_name().is_some(),
            "Choose an absolute excerpt file path"
        );
        let (mut source, mut origin) = if let Some(verified) = verified {
            let (file, origin) = verified.open(&self.source)?;
            ensure!(
                self.stamp == SourceStamp::from(&file.metadata()?),
                "The source capture changed while preparing the excerpt"
            );
            (BufReader::with_capacity(64 * 1024, file), origin)
        } else {
            (open_source(&self.source, Some(self.stamp))?.0, known_origin)
        };
        let mut staged = tempfile::NamedTempFile::new_in(
            destination
                .parent()
                .context("Choose an excerpt directory")?,
        )?;
        let mut output = BufWriter::new(staged.as_file_mut());
        let selected = |timestamp: Option<i128>, packet: Option<&ip::Packet>| {
            // Record the origin before any filtering, including conversation-only exports.
            let elapsed = timestamp.map(|timestamp| timestamp - *origin.get_or_insert(timestamp));
            self.time.as_ref().is_none_or(|time| match time {
                ExcerptTime::Absolute(bounds) => {
                    timestamp.is_some_and(|timestamp| bounds.contains(&timestamp))
                }
                ExcerptTime::Elapsed(bounds) => {
                    elapsed.is_some_and(|elapsed| bounds.contains(&elapsed))
                }
            }) && self.endpoints.is_none_or(|endpoints| {
                packet.is_some_and(|packet| matches_pair(endpoints, packet))
            })
        };
        let packets = match self.format {
            Format::Pcap => write_classic(
                &mut source,
                self.stamp.bytes,
                &mut output,
                self.endpoints.is_some(),
                selected,
            ),
            Format::PcapNg => pcapng::write_excerpt(
                &mut source,
                self.stamp.bytes,
                &mut output,
                allow_empty,
                selected,
            ),
        }
        .context("Reading source packets for the excerpt")?;
        if allow_empty && matches!(self.time, Some(ExcerptTime::Elapsed(_))) {
            ensure!(
                origin.is_some(),
                "The capture needs a clock for an elapsed interval"
            );
        }
        ensure!(
            allow_empty || packets != 0,
            if self.endpoints.is_some() {
                "No packets match the selected conversation and time limits"
            } else {
                "No timestamped packets fall within the selected interval"
            }
        );
        ensure!(
            self.stamp == SourceStamp::from(&source.get_ref().metadata()?),
            "The source capture changed while saving the excerpt"
        );
        output.flush()?;
        drop(output);
        staged.as_file().sync_all()?;
        staged
            .persist_noclobber(&destination)
            .map_err(|error| error.error)
            .with_context(|| format!("Saving {}", destination.display()))?;
        Ok((
            CaptureExcerpt {
                path: destination,
                packets,
            },
            origin,
        ))
    }
}

impl Format {
    fn extension(&self) -> &'static str {
        match self {
            Self::Pcap => "pcap",
            Self::PcapNg => "pcapng",
        }
    }
}

impl LocalCapture {
    pub fn prepare_excerpt(&self, bounds: Range<i128>) -> Result<CaptureExcerptPlan> {
        CaptureExcerptPlan::absolute(self.path.clone(), bounds, self.source_stamp)
    }

    pub fn prepare_conversation_excerpt(
        &self,
        endpoints: ConversationEndpoints,
        bounds: Option<Range<i128>>,
    ) -> Result<CaptureExcerptPlan> {
        CaptureExcerptPlan::conversation_absolute(
            self.path.clone(),
            endpoints,
            bounds,
            self.source_stamp,
        )
    }
}

fn validate_endpoints(endpoints: ConversationEndpoints) -> Result<()> {
    let (a, b) = match endpoints {
        ConversationEndpoints::Ip { a, b } => (a, b),
        ConversationEndpoints::Transport { protocol, a, b } => {
            ensure!(
                matches!(protocol, 6 | 17),
                "Choose a TCP or UDP conversation"
            );
            ensure!(
                [a, b]
                    .into_iter()
                    .all(|address| !matches!(address, SocketAddr::V6(v6) if v6.scope_id() != 0)),
                "Use IPv6 addresses without interface scope identifiers"
            );
            (a.ip(), b.ip())
        }
    };
    ensure!(
        a.is_ipv4() == b.is_ipv4(),
        "Choose two addresses from the same IP version"
    );
    Ok(())
}

fn matches_pair(endpoints: ConversationEndpoints, packet: &ip::Packet) -> bool {
    let (source, destination) = packet.addresses;
    let both_directions = |a, b| packet.addresses == (a, b) || packet.addresses == (b, a);
    match endpoints {
        ConversationEndpoints::Ip { a, b } => both_directions(a, b),
        ConversationEndpoints::Transport { protocol, a, b } => {
            packet.protocol == Some(protocol)
                && packet.ports.is_some_and(|(src_port, dst_port)| {
                    let pair = (
                        SocketAddr::new(source, src_port),
                        SocketAddr::new(destination, dst_port),
                    );
                    pair == (a, b) || pair == (b, a)
                })
        }
    }
}

fn open_source(
    path: &Path,
    expected: Option<SourceStamp>,
) -> Result<(BufReader<File>, SourceStamp)> {
    let file = File::open(path).context("Opening the source capture")?;
    let metadata = file.metadata()?;
    ensure!(metadata.is_file(), "Choose a source capture file");
    let stamp = SourceStamp::from(&metadata);
    ensure!(
        expected.is_none_or(|expected| expected == stamp),
        "The source capture changed. Reopen it before saving an excerpt."
    );
    Ok((BufReader::with_capacity(64 * 1024, file), stamp))
}

fn write_classic(
    source: &mut (impl Read + Seek),
    bytes: u64,
    output: &mut impl Write,
    read_ip: bool,
    mut selected: impl FnMut(Option<i128>, Option<&ip::Packet>) -> bool,
) -> Result<u32> {
    let mut header = [0; 24];
    source.read_exact(&mut header)?;
    let format = ClassicPcap::parse(&header)?;
    output.write_all(&header)?;
    let mut remaining = bytes - header.len() as u64;
    let mut records = 0;
    let mut packets = 0;
    let mut prefix = [0; ip::PREFIX_BYTES];
    let prefix = if read_ip {
        &mut prefix[..]
    } else {
        &mut prefix[..0]
    };
    while remaining != 0 {
        check_record_limit(records)?;
        let start = bytes - remaining;
        let ([seconds, fraction, _, _], kept) =
            format.read_packet(source, &mut remaining, prefix)?;
        records += 1;
        let decoded = read_ip
            .then(|| ip::decode(format.link_type, &prefix[..kept]))
            .flatten();
        if selected(format.timestamp_ns(seconds, fraction), decoded.as_ref()) {
            source.seek(SeekFrom::Start(start))?;
            let length = bytes - remaining - start;
            let copied = io::copy(&mut (&mut *source).take(length), output)?;
            ensure!(copied == length, "The source packet was truncated");
            packets += 1;
        }
    }
    Ok(packets)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_only_unambiguous_capture_files_in_before_after_order() {
        let folder = tempfile::tempdir().unwrap();
        let before = folder.path().join("before.pcapng");
        let after = folder.path().join("after.pcap");
        let duplicate = folder.path().join("before.pcap");
        File::create(&before).unwrap();
        assert!(
            CaptureExcerptPair::paths_in(folder.path())
                .unwrap_err()
                .to_string()
                .contains("needs after.pcap")
        );
        File::create(&after).unwrap();
        File::create(folder.path().join("notes.txt")).unwrap();
        assert_eq!(
            CaptureExcerptPair::paths_in(folder.path()).unwrap(),
            [before.clone(), after.clone()]
        );
        assert!(CaptureExcerptPair::paths_in(&before).is_err());
        assert!(CaptureExcerptPair::paths_in(Path::new("relative")).is_err());

        File::create(&duplicate).unwrap();
        assert!(
            CaptureExcerptPair::paths_in(folder.path())
                .unwrap_err()
                .to_string()
                .contains("contains both before.pcap and before.pcapng")
        );
        std::fs::remove_file(duplicate).unwrap();
        std::fs::remove_file(&after).unwrap();
        std::fs::create_dir(&after).unwrap();
        assert!(
            CaptureExcerptPair::paths_in(folder.path())
                .unwrap_err()
                .to_string()
                .contains("Expected a capture file")
        );
    }
}
