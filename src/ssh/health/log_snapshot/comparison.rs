use super::{
    Header, Scope, archive, docker_verdict,
    file::{open_read_only, open_snapshot_file, reopen_snapshot_source},
    grouping,
    text::{LINE_LIMIT, Query, read_line, split_timestamp},
};
use crate::{sftp::TransferCancel, ssh::health::diagnostic_scratch};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    borrow::Cow,
    cmp::Reverse,
    collections::{BTreeMap, BinaryHeap},
    fs::File,
    io::{BufRead, BufReader, BufWriter, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::Arc,
};
use tempfile::{NamedTempFile, TempDir, TempPath};
mod check;
mod json;
mod live;
mod sequence;
pub use super::docker_verdict::RecordedDockerVerdict;
pub use check::{CheckReport, Limits};
pub use json::JsonRows;
pub use live::{CaptureRequest, CaptureSource, CaptureWatches};
pub(crate) use live::{save_journal_archive, save_live_archive};
pub use sequence::{
    FirstDifference, SequenceEntry, SequenceSide, StepChange, StepSpan, StepTiming,
};

const SORT_BYTES: usize = 8 * 1024 * 1024;
const SORT_GROUPS: usize = 32_768;
const MERGE_FILES: usize = 16;
const INDEX_STRIDE: usize = 128;

#[derive(Clone, Copy, Default, Eq, PartialEq)]
pub enum Sort {
    #[default]
    Message,
    Largest,
    Timing,
    Last,
}

impl Sort {
    pub const ALL: [Self; 3] = [Self::Message, Self::Largest, Self::Last];

    pub fn label(self) -> &'static str {
        match self {
            Self::Message => "Message text",
            Self::Largest => "Largest change first",
            Self::Timing => "Largest timing shift first",
            Self::Last => "Last occurrence first",
        }
    }

    pub fn label_for(self, group: Group) -> &'static str {
        if self == Self::Largest && group == Group::Timing {
            return Self::Timing.label();
        }
        self.label()
    }

    fn order(self, group: Group, swapped: bool) -> Order {
        match self {
            Self::Message => Order::Message,
            Self::Largest if group == Group::Timing => Order::Timing,
            Self::Largest => Order::Largest,
            Self::Timing => Order::Timing,
            Self::Last => Order::Last {
                after: usize::from(!swapped),
            },
        }
    }
}

// Freeze the source order for the full sort, including every external merge.
#[derive(Clone, Copy, Eq, PartialEq)]
enum Order {
    Message,
    Largest,
    Timing,
    Last { after: usize },
}

impl Order {
    fn priority(self, counts: &Counts) -> Reverse<(bool, u64)> {
        let [before, after] = counts.count;
        let value = match self {
            Self::Message => 0,
            Self::Largest => before.abs_diff(after) as u64,
            Self::Timing => counts
                .first_timing([0, 1])
                .map_or(0, |timing| timing.delta_ms().unsigned_abs()),
            Self::Last { after } => {
                // Line numbers from separate files cannot be compared directly.
                // Missing messages follow every After entry in reverse Before order.
                let line = counts.last[after];
                return if line == 0 {
                    Reverse((false, counts.last[1 - after] as u64))
                } else {
                    Reverse((true, line as u64))
                };
            }
        };
        Reverse((true, value))
    }
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub enum Category {
    New,
    Missing,
    Frequency,
}

impl Category {
    pub const ALL: [Self; 3] = [Self::New, Self::Missing, Self::Frequency];

    pub fn label(self) -> &'static str {
        match self {
            Self::New => "New messages",
            Self::Missing => "Missing messages",
            Self::Frequency => "Frequency changes",
        }
    }

    fn row_label(self) -> &'static str {
        match self {
            Self::New => "New message",
            Self::Missing => "Missing message",
            Self::Frequency => "Frequency changed",
        }
    }

    fn index(self) -> usize {
        match self {
            Self::New => 0,
            Self::Missing => 1,
            Self::Frequency => 2,
        }
    }

    pub fn swapped(self) -> Self {
        match self {
            Self::New => Self::Missing,
            Self::Missing => Self::New,
            Self::Frequency => Self::Frequency,
        }
    }
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub enum Group {
    All,
    Category(Category),
    Timing,
}

impl Group {
    const CHOICES: [Self; 5] = [
        Self::All,
        Self::Category(Category::New),
        Self::Category(Category::Missing),
        Self::Category(Category::Frequency),
        Self::Timing,
    ];

    pub fn choices(timing: bool) -> &'static [Self] {
        &Self::CHOICES[..Self::CHOICES.len() - usize::from(!timing)]
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::All => "All changes",
            Self::Category(category) => category.label(),
            Self::Timing => "First-entry timing changes",
        }
    }

    pub fn swapped(self) -> Self {
        match self {
            Self::All => Self::All,
            Self::Category(category) => Self::Category(category.swapped()),
            Self::Timing => Self::Timing,
        }
    }
}

#[derive(Default, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
pub struct Counts {
    pub count: [usize; 2],
    pub first: [usize; 2],
    pub last: [usize; 2],
    #[serde(default, skip_serializing_if = "no_elapsed")]
    elapsed_ms: [Option<i64>; 2],
}

fn no_elapsed(values: &[Option<i64>; 2]) -> bool {
    *values == [None; 2]
}

pub struct FirstTiming {
    pub before_ms: i64,
    pub after_ms: i64,
}

impl FirstTiming {
    pub fn delta_ms(&self) -> i64 {
        self.after_ms - self.before_ms
    }
}

#[derive(Serialize)]
struct LineNumbers {
    before_line: Option<usize>,
    after_line: Option<usize>,
    before_last_line: Option<usize>,
    after_last_line: Option<usize>,
}

impl Counts {
    fn line_numbers(&self, sides: [usize; 2]) -> LineNumbers {
        let ordered =
            |lines: [usize; 2]| sides.map(|side| (lines[side] != 0).then_some(lines[side]));
        let [before_line, after_line] = ordered(self.first);
        let [before_last_line, after_last_line] = ordered(self.last);
        LineNumbers {
            before_line,
            after_line,
            before_last_line,
            after_last_line,
        }
    }

    fn record(&mut self, side: usize, line: usize, elapsed_ms: Option<i64>) {
        self.count[side] += 1;
        self.last[side] = line;
        if self.first[side] == 0 {
            self.first[side] = line;
            self.elapsed_ms[side] = elapsed_ms;
        }
    }

    fn merge(&mut self, other: Self) {
        for side in 0..2 {
            self.count[side] += other.count[side];
            self.last[side] = self.last[side].max(other.last[side]);
            if self.first[side] == 0
                || other.first[side] != 0 && other.first[side] < self.first[side]
            {
                self.first[side] = other.first[side];
                self.elapsed_ms[side] = other.elapsed_ms[side];
            }
        }
    }

    pub fn first_timing(&self, sides: [usize; 2]) -> Option<FirstTiming> {
        let [before_ms, after_ms] = sides.map(|side| self.elapsed_ms[side]);
        Some(FirstTiming {
            before_ms: before_ms?,
            after_ms: after_ms?,
        })
    }

    fn category(&self) -> Option<Category> {
        match self.count {
            [0, _] => Some(Category::New),
            [_, 0] => Some(Category::Missing),
            [before, after] if before != after => Some(Category::Frequency),
            _ => None,
        }
    }
}

#[derive(Serialize, Deserialize)]
pub struct Row {
    pub message: String,
    pub occurrences: Counts,
}

impl Row {
    pub fn category(&self, swapped: bool) -> Option<Category> {
        let category = self.occurrences.category()?;
        Some(if swapped {
            category.swapped()
        } else {
            category
        })
    }

    pub fn change_label(&self, swapped: bool) -> Option<&'static str> {
        self.category(swapped).map(Category::row_label)
    }
}

pub struct Capture {
    pub path: PathBuf,
    pub file: Arc<File>,
    pub header: Header,
    pub compared: usize,
    pub skipped: usize,
}

impl Capture {
    pub fn name(&self) -> String {
        archive::snapshot_name(&self.path)
    }
}

pub struct Comparison {
    pub captures: [Capture; 2],
    pub unchanged: usize,
    pub grouping: Option<String>,
    tables: [Arc<Table>; 3],
    timing: Option<Arc<Table>>,
    temporary: Option<Arc<TemporarySnapshots>>,
}

struct TemporarySnapshots {
    archive: Option<PathBuf>,
    watches: Option<SourceWatches>,
    _directory: TempDir,
}

enum SourceWatches {
    Archived([PathBuf; 2]),
    Captured(std::result::Result<[PathBuf; 2], String>),
}

struct Input {
    path: PathBuf,
    file: File,
    header: Header,
}

impl Input {
    fn open(path: PathBuf) -> Result<Self> {
        let (file, header) = open_snapshot_file(&path)?;
        Ok(Self { path, file, header })
    }

    fn reopen(capture: &Capture) -> Result<Self> {
        Ok(Self {
            path: capture.path.clone(),
            file: reopen_snapshot_source(&capture.file)?,
            header: capture.header.clone(),
        })
    }
}

impl Comparison {
    pub fn docker_peak_verdict(&self) -> Option<RecordedDockerVerdict<'_>> {
        docker_verdict::recorded_verdict(self.captures.each_ref().map(|capture| &capture.header))
    }

    pub fn open(paths: [PathBuf; 2], cancel: &TransferCancel) -> Result<Self> {
        Self::open_grouped(paths, None, cancel)
    }

    pub fn open_grouped(
        paths: [PathBuf; 2],
        pattern: Option<String>,
        cancel: &TransferCancel,
    ) -> Result<Self> {
        Self::compare(paths, pattern, cancel, SORT_GROUPS)
    }

    pub fn open_archive(path: PathBuf, cancel: &TransferCancel) -> Result<Self> {
        let file = open_read_only(&path).context("Opening the SSH log comparison file")?;
        let archive::Contents {
            names,
            files,
            directory,
            grouping,
            watches,
        } = archive::extract(file, cancel)?;
        let mut model = Self::compare(files, grouping, cancel, SORT_GROUPS)?;
        for (capture, name) in model.captures.iter_mut().zip(names) {
            // The pinned handles refer to the extracted copies. Display the
            // saved source names instead of the temporary filesystem paths.
            capture.path = PathBuf::from(name);
        }
        model.temporary = Some(Arc::new(TemporarySnapshots {
            archive: Some(path),
            watches: watches.map(SourceWatches::Archived),
            _directory: directory,
        }));
        Ok(model)
    }

    pub fn regroup(&self, pattern: Option<String>, cancel: &TransferCancel) -> Result<Self> {
        let [before, after] = &self.captures;
        let mut model = Self::build(
            [Input::reopen(before)?, Input::reopen(after)?],
            pattern,
            cancel,
            SORT_GROUPS,
        )?;
        model.temporary = self.temporary.clone();
        Ok(model)
    }

    pub fn archive_path(&self) -> Option<&Path> {
        self.temporary.as_ref()?.archive.as_deref()
    }

    pub fn source_watch_file(&self, index: usize) -> Option<&Path> {
        self.archived_watches()?.get(index).map(PathBuf::as_path)
    }

    pub fn write_archive(&self, output: &mut impl Write, order: [usize; 2]) -> Result<()> {
        self.write_archive_with_watches(output, order, self.archived_watches())
    }

    pub fn can_save_with_source_watches(&self) -> bool {
        self.captured_watches()
            .is_some_and(std::result::Result::is_ok)
    }

    pub fn source_watch_error(&self) -> Option<&str> {
        self.captured_watches()?.as_ref().err().map(String::as_str)
    }

    pub fn write_archive_with_source_watches(
        &self,
        output: &mut impl Write,
        order: [usize; 2],
    ) -> Result<()> {
        let watches = self
            .captured_watches()
            .context("The comparison has no captured source watches")?
            .as_ref()
            .map_err(|error| anyhow::anyhow!("{error}"))?;
        self.write_archive_with_watches(output, order, Some(watches))
    }

    fn archived_watches(&self) -> Option<&[PathBuf; 2]> {
        match self.temporary.as_ref()?.watches.as_ref()? {
            SourceWatches::Archived(paths) => Some(paths),
            SourceWatches::Captured(_) => None,
        }
    }

    fn captured_watches(&self) -> Option<&std::result::Result<[PathBuf; 2], String>> {
        match self.temporary.as_ref()?.watches.as_ref()? {
            SourceWatches::Archived(_) => None,
            SourceWatches::Captured(result) => Some(result),
        }
    }

    fn write_archive_with_watches(
        &self,
        output: &mut impl Write,
        order: [usize; 2],
        watches: Option<&[PathBuf; 2]>,
    ) -> Result<()> {
        let [before, after] = order.map(|side| &self.captures[side]);
        archive::write_with_watches(
            output,
            [
                (before.name(), reopen_snapshot_source(&before.file)?),
                (after.name(), reopen_snapshot_source(&after.file)?),
            ],
            self.grouping.as_deref(),
            watches.map(|paths| order.map(|side| paths[side].as_path())),
        )
    }

    fn compare(
        paths: [PathBuf; 2],
        pattern: Option<String>,
        cancel: &TransferCancel,
        groups: usize,
    ) -> Result<Self> {
        let [before, after] = paths;
        Self::build(
            [
                Input::open(before).context("Reading the Before log")?,
                Input::open(after).context("Reading the After log")?,
            ],
            pattern,
            cancel,
            groups,
        )
    }

    fn build(
        inputs: [Input; 2],
        pattern: Option<String>,
        cancel: &TransferCancel,
        groups: usize,
    ) -> Result<Self> {
        let [before, after] = inputs;
        let regex = pattern.as_deref().map(grouping::compile).transpose()?;
        let mut sorter = Sorter::default();
        let before = sorter
            .read(before, 0, groups, regex.as_ref(), None, cancel)
            .context("Reading the Before log")?;
        let after = sorter
            .read(after, 1, groups, regex.as_ref(), None, cancel)
            .context("Reading the After log")?;
        let mut tables = [
            TableWriter::new()?,
            TableWriter::new()?,
            TableWriter::new()?,
        ];
        let mut timing = [&before, &after]
            .into_iter()
            .all(|capture| matches!(capture.header.scope, Scope::Range(_)))
            .then(TableWriter::new)
            .transpose()?;
        let mut unchanged = 0;
        sorter.finish(cancel, |row| {
            if let Some(category) = row.occurrences.category() {
                tables[category.index()].push(&row)?;
            } else {
                unchanged += 1;
            }
            if let Some(table) = &mut timing
                && row
                    .occurrences
                    .first_timing([0, 1])
                    .is_some_and(|timing| timing.delta_ms() != 0)
            {
                table.push(&row)?;
            }
            Ok(())
        })?;
        let [new, missing, frequency] = tables;
        Ok(Self {
            captures: [before, after],
            unchanged,
            grouping: pattern,
            tables: [
                Arc::new(new.finish()?),
                Arc::new(missing.finish()?),
                Arc::new(frequency.finish()?),
            ],
            timing: timing.map(TableWriter::finish).transpose()?.map(Arc::new),
            temporary: None,
        })
    }

    pub fn table(&self, category: Category) -> &Arc<Table> {
        &self.tables[category.index()]
    }

    pub fn timing_table(&self) -> Option<&Arc<Table>> {
        self.timing.as_ref()
    }

    pub fn view_table(
        &self,
        group: Group,
        sort: Sort,
        filter: &Query,
        swapped: bool,
        cancel: &TransferCancel,
    ) -> Result<Arc<Table>> {
        let group = if swapped { group.swapped() } else { group };
        let pattern = (!filter.text.is_empty())
            .then(|| filter.compile().context("Invalid message filter"))
            .transpose()?;
        self.matching_table(group, sort.order(group, swapped), pattern.as_ref(), cancel)
    }

    fn matching_table(
        &self,
        group: Group,
        sort: Order,
        pattern: Option<&regex::Regex>,
        cancel: &TransferCancel,
    ) -> Result<Arc<Table>> {
        let table = match group {
            Group::All => {
                let paths: [&Path; 3] = self.tables.each_ref().map(|table| table.path.as_ref());
                return materialize_rows(sort, pattern, cancel, |emit| {
                    merge(&paths, Order::Message, cancel, emit)
                })
                .map(Arc::new);
            }
            Group::Category(category) => self.table(category),
            Group::Timing => self
                .timing_table()
                .context("First-entry timing needs capture windows on both logs")?,
        };
        if sort == Order::Message && pattern.is_none() {
            return Ok(table.clone());
        }
        materialize_rows(sort, pattern, cancel, |emit| table.visit(cancel, emit)).map(Arc::new)
    }
}

#[derive(Default)]
struct Sorter {
    keys: BTreeMap<String, Counts>,
    bytes: usize,
    runs: Vec<TempPath>,
}

impl Sorter {
    fn read(
        &mut self,
        source: Input,
        side: usize,
        groups: usize,
        grouping: Option<&regex::Regex>,
        filter: Option<&regex::Regex>,
        cancel: &TransferCancel,
    ) -> Result<Capture> {
        check_cancel(cancel)?;
        let Input {
            path,
            mut file,
            header,
        } = source;
        file.seek(SeekFrom::Start(header.body_offset))?;
        let mut input = BufReader::new(file);
        let mut line = Vec::new();
        let mut compared = 0;
        let mut skipped = 0;
        let mut number = header.dropped;
        let bounds = match header.scope {
            Scope::Range(range) => Some(range.bounds()),
            _ => None,
        };
        while !input.fill_buf()?.is_empty() {
            number = number
                .checked_add(1)
                .context("Log line number is out of range")?;
            if read_line(&mut input, &mut line, LINE_LIMIT, cancel)? {
                skipped += 1;
                continue;
            }
            compared += 1;
            let decoded = String::from_utf8_lossy(&line);
            let (message, stamp) = message_key(&decoded, grouping);
            if filter.is_some_and(|pattern| !pattern.is_match(&message)) {
                continue;
            }
            let elapsed = bounds.zip(stamp).and_then(|((from, until), stamp)| {
                let stamp = stamp.to_utc();
                (stamp >= from && stamp < until).then(|| (stamp - from).num_milliseconds())
            });
            if let Some(counts) = self.keys.get_mut(message.as_ref()) {
                counts.record(side, number, elapsed);
            } else {
                let mut counts = Counts::default();
                counts.record(side, number, elapsed);
                self.bytes += message.len();
                self.keys.insert(message.into_owned(), counts);
                if self.keys.len() >= groups || self.bytes >= SORT_BYTES {
                    self.spill()?;
                }
            }
        }
        Ok(Capture {
            path,
            file: Arc::new(input.into_inner()),
            header,
            compared,
            skipped,
        })
    }

    fn spill(&mut self) -> Result<()> {
        if self.keys.is_empty() {
            return Ok(());
        }
        let mut output = BufWriter::new(diagnostic_scratch::named_tempfile()?);
        for (message, occurrences) in std::mem::take(&mut self.keys) {
            write_row(
                &mut output,
                &Row {
                    message,
                    occurrences,
                },
            )?;
        }
        self.runs.push(finish_file(output)?);
        self.bytes = 0;
        Ok(())
    }

    fn finish(
        mut self,
        cancel: &TransferCancel,
        mut emit: impl FnMut(Row) -> Result<()>,
    ) -> Result<()> {
        if self.runs.is_empty() {
            for (message, occurrences) in self.keys {
                check_cancel(cancel)?;
                emit(Row {
                    message,
                    occurrences,
                })?;
            }
            return Ok(());
        }
        self.spill()?;
        merge_runs(self.runs, Order::Message, cancel, emit)
    }
}

/// Use original snapshot text for both the comparison and source navigation.
pub fn message_key<'a>(
    line: &'a str,
    grouping: Option<&regex::Regex>,
) -> (Cow<'a, str>, Option<chrono::DateTime<chrono::FixedOffset>>) {
    let (message, stamp) = split_timestamp(line);
    let key = grouping.map_or(Cow::Borrowed(message), |pattern| {
        grouping::mask(message, pattern)
    });
    (key, stamp)
}

struct RankedRows {
    sort: Order,
    rows: Vec<Row>,
    bytes: usize,
    runs: Vec<TempPath>,
}

impl RankedRows {
    fn new(sort: Order) -> Self {
        Self {
            sort,
            rows: Vec::new(),
            bytes: 0,
            runs: Vec::new(),
        }
    }

    fn push(&mut self, row: Row, groups: usize) -> Result<()> {
        self.bytes += row.message.len();
        self.rows.push(row);
        if self.rows.len() >= groups || self.bytes >= SORT_BYTES {
            self.spill()?;
        }
        Ok(())
    }

    fn sort(&mut self) {
        self.rows.sort_unstable_by(|a, b| {
            self.sort
                .priority(&a.occurrences)
                .cmp(&self.sort.priority(&b.occurrences))
                .then_with(|| a.message.cmp(&b.message))
        });
    }

    fn spill(&mut self) -> Result<()> {
        if self.rows.is_empty() {
            return Ok(());
        }
        self.sort();
        let mut output = BufWriter::new(diagnostic_scratch::named_tempfile()?);
        for row in self.rows.drain(..) {
            write_row(&mut output, &row)?;
        }
        self.runs.push(finish_file(output)?);
        self.bytes = 0;
        Ok(())
    }

    fn finish(
        mut self,
        cancel: &TransferCancel,
        mut emit: impl FnMut(Row) -> Result<()>,
    ) -> Result<()> {
        if self.runs.is_empty() {
            self.sort();
            for row in self.rows {
                check_cancel(cancel)?;
                emit(row)?;
            }
            return Ok(());
        }
        self.spill()?;
        merge_runs(self.runs, self.sort, cancel, emit)
    }
}

fn merge_runs(
    mut runs: Vec<TempPath>,
    sort: Order,
    cancel: &TransferCancel,
    emit: impl FnMut(Row) -> Result<()>,
) -> Result<()> {
    // Merge groups in passes to limit open files and hold one row per run.
    while runs.len() > MERGE_FILES {
        let mut remaining = runs.into_iter();
        runs = Vec::new();
        loop {
            let group: Vec<_> = remaining.by_ref().take(MERGE_FILES).collect();
            if group.is_empty() {
                break;
            }
            let mut output = BufWriter::new(diagnostic_scratch::named_tempfile()?);
            merge(&group, sort, cancel, |row| {
                write_row(&mut output, &row).map(|_| ())
            })?;
            runs.push(finish_file(output)?);
        }
    }
    merge(&runs, sort, cancel, emit)
}

fn merge(
    runs: &[impl AsRef<Path>],
    sort: Order,
    cancel: &TransferCancel,
    mut emit: impl FnMut(Row) -> Result<()>,
) -> Result<()> {
    let mut inputs: Vec<_> = runs
        .iter()
        .map(|path| File::open(path).map(BufReader::new))
        .collect::<std::io::Result<_>>()?;
    let mut head = BinaryHeap::new();
    let mut buffer = String::new();
    let entry = |index, row: Row| {
        Reverse((
            sort.priority(&row.occurrences),
            row.message,
            index,
            row.occurrences,
        ))
    };
    for (index, input) in inputs.iter_mut().enumerate() {
        if let Some(row) = read_row(input, &mut buffer)? {
            head.push(entry(index, row));
        }
    }
    let mut group: Option<Row> = None;
    while let Some(Reverse((_, message, index, counts))) = head.pop() {
        check_cancel(cancel)?;
        match &mut group {
            Some(row) if sort == Order::Message && row.message == message => {
                row.occurrences.merge(counts)
            }
            _ => {
                if let Some(row) = group.replace(Row {
                    message,
                    occurrences: counts,
                }) {
                    emit(row)?;
                }
            }
        }
        if let Some(row) = read_row(&mut inputs[index], &mut buffer)? {
            head.push(entry(index, row));
        }
    }
    if let Some(row) = group {
        emit(row)?;
    }
    Ok(())
}

pub struct Table {
    path: TempPath,
    checkpoints: Vec<u64>,
    pub len: usize,
}

impl Table {
    pub fn page(&self, first: usize, size: usize, cancel: &TransferCancel) -> Result<Vec<Row>> {
        if first >= self.len {
            return Ok(Vec::new());
        }
        let mut input = BufReader::new(File::open(&self.path)?);
        input.seek(SeekFrom::Start(self.checkpoints[first / INDEX_STRIDE]))?;
        let mut buffer = String::new();
        let mut rows = Vec::new();
        for index in first / INDEX_STRIDE * INDEX_STRIDE..(first + size).min(self.len) {
            check_cancel(cancel)?;
            let row = read_row(&mut input, &mut buffer)?.context("A comparison row is missing")?;
            if index >= first {
                rows.push(row);
            }
        }
        Ok(rows)
    }

    pub fn visit(
        &self,
        cancel: &TransferCancel,
        mut visit: impl FnMut(Row) -> Result<()>,
    ) -> Result<()> {
        let mut input = BufReader::new(File::open(&self.path)?);
        let mut buffer = String::new();
        for _ in 0..self.len {
            check_cancel(cancel)?;
            visit(read_row(&mut input, &mut buffer)?.context("A comparison row is missing")?)?;
        }
        Ok(())
    }
}

fn materialize_rows(
    sort: Order,
    pattern: Option<&regex::Regex>,
    cancel: &TransferCancel,
    scan: impl FnOnce(&mut dyn FnMut(Row) -> Result<()>) -> Result<()>,
) -> Result<Table> {
    let mut output = TableWriter::new()?;
    let mut ranked = RankedRows::new(sort);
    scan(&mut |row| {
        if pattern.is_none_or(|pattern| pattern.is_match(&row.message)) {
            match sort {
                Order::Message => output.push(&row)?,
                _ => ranked.push(row, SORT_GROUPS)?,
            }
        }
        Ok(())
    })?;
    if sort != Order::Message {
        ranked.finish(cancel, |row| output.push(&row))?;
    }
    output.finish()
}

struct TableWriter {
    output: BufWriter<NamedTempFile>,
    checkpoints: Vec<u64>,
    len: usize,
    bytes: u64,
}

impl TableWriter {
    fn new() -> Result<Self> {
        Ok(Self {
            output: BufWriter::new(diagnostic_scratch::named_tempfile()?),
            checkpoints: Vec::new(),
            len: 0,
            bytes: 0,
        })
    }

    fn push(&mut self, row: &Row) -> Result<()> {
        if self.len.is_multiple_of(INDEX_STRIDE) {
            self.checkpoints.push(self.bytes);
        }
        self.bytes += write_row(&mut self.output, row)?;
        self.len += 1;
        Ok(())
    }

    fn finish(self) -> Result<Table> {
        Ok(Table {
            path: finish_file(self.output)?,
            checkpoints: self.checkpoints,
            len: self.len,
        })
    }
}

fn finish_file(output: BufWriter<NamedTempFile>) -> Result<TempPath> {
    Ok(output
        .into_inner()
        .map_err(|err| err.into_error())?
        .into_temp_path())
}

fn write_row(output: &mut impl Write, row: &Row) -> Result<u64> {
    let bytes = serde_json::to_vec(row)?;
    output.write_all(&bytes)?;
    output.write_all(b"\n")?;
    Ok(bytes.len() as u64 + 1)
}

fn read_row(input: &mut impl BufRead, buffer: &mut String) -> Result<Option<Row>> {
    buffer.clear();
    if input.read_line(buffer)? == 0 {
        return Ok(None);
    }
    serde_json::from_str(buffer)
        .map(Some)
        .context("Reading a log comparison row")
}

fn check_cancel(cancel: &TransferCancel) -> Result<()> {
    ensure!(!cancel.is_cancelled(), "SSH log comparison was canceled");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::{
        Clock, DOCKER_EVENTS_SOURCE_PREFIX, DOCKER_LOGS_SOURCE_PREFIX, DockerSampleContext,
        DockerSampleKind, MAGIC,
    };
    use super::*;
    use crate::ssh::health::{JournalSeverity, LogRange, saved::docker_usage::Sort as DockerSort};
    use chrono::DateTime;

    #[test]
    fn archive_and_json_keep_the_sample_context_with_its_side() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let paths = ["before.txt", "after.txt"].map(|file| directory.path().join(file));
        let sampled_at = [
            DateTime::parse_from_rfc3339("2026-11-01T01:30:05.240889001-07:00")?.to_utc(),
            DateTime::parse_from_rfc3339("2026-11-01T01:30:06.125-08:00")?.to_utc(),
        ];
        let samples = [
            DockerSampleContext::new(
                "/private/base.json",
                DockerSampleKind::Trend,
                10,
                sampled_at[0],
                DockerSort::Cpu,
                None,
            )?,
            DockerSampleContext::new(
                r"C:\secret\after.json",
                DockerSampleKind::ObservedPeak,
                25,
                sampled_at[1],
                DockerSort::Memory,
                Some(64 * 1024 * 1024),
            )?,
        ];
        let ids = ["a".repeat(64), "b".repeat(64)];
        let prefixes = [DOCKER_LOGS_SOURCE_PREFIX, DOCKER_EVENTS_SOURCE_PREFIX];
        for (side, path) in paths.iter().enumerate() {
            let id = &ids[side];
            let header = Header {
                endpoint: "ops@example:22".into(),
                source: format!("{}{id}", prefixes[side]),
                container_id: Some(id.clone()),
                severity: JournalSeverity::All,
                boot: None,
                watch_round: None,
                docker_sample: Some(samples[side].clone()),
                scope: Scope::Range(LogRange::around_sample(sampled_at[side]).unwrap()),
                clock: Clock::Original,
                dropped: 0,
                shortened: false,
                body_offset: 0,
            };
            let mut file = File::create(path)?;
            writeln!(file, "{MAGIC}")?;
            header.write_metadata(&mut file, header.clock.label())?;
            writeln!(file, "\n{} start", sampled_at[side].to_rfc3339())?;
        }
        let cancel = TransferCancel::default();
        let comparison = Comparison::open(paths, &cancel)?;
        let path = directory.path().join("saved.w11logs");
        comparison.write_archive(&mut File::create(&path)?, [1, 0])?;
        let archived = Comparison::open_archive(path, &cancel)?;
        for (capture, sample) in archived.captures.iter().zip(samples.iter().rev()) {
            assert_eq!(capture.header.docker_sample.as_ref(), Some(sample));
        }
        let mut report = Vec::new();
        archived.write_json(&mut report, false, JsonRows::All)?;
        let report: serde_json::Value = serde_json::from_slice(&report)?;
        let before = &report["metadata"]["before"];
        let after = &report["metadata"]["after"];
        assert_eq!(before["container_id"].as_str(), Some(ids[1].as_str()));
        assert_eq!(after["container_id"].as_str(), Some(ids[0].as_str()));
        assert_eq!(
            before["docker_sample"],
            serde_json::json!({
                "kind": "observed_peak", "metric": "memory_used", "recording_name": "after.json",
                "offset_seconds": 25, "sampled_at": "2026-11-01T09:30:06.125Z", "value": 67108864,
            })
        );
        assert_eq!(
            after["docker_sample"],
            serde_json::json!({
                "kind": "trend", "metric": "cpu", "recording_name": "base.json",
                "offset_seconds": 10, "sampled_at": "2026-11-01T08:30:05.240889001Z",
            })
        );
        Ok(())
    }

    #[test]
    fn recent_journal_comparison_uses_original_line_numbers_after_omissions() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let paths = ["before.txt", "after.txt"].map(|file| directory.path().join(file));
        let metadata = format!(
            "{MAGIC}\nSSH test@example:22\nSystem journal\nRecent entries\nOriginal log timestamps\n"
        );
        std::fs::write(&paths[0], format!("{metadata}\nshared entry\n"))?;
        let omitted_tail = super::super::OMITTED_JOURNAL_TAIL;
        std::fs::write(
            &paths[1],
            format!(
                "{metadata}12 earlier journal lines omitted\n{omitted_tail}\n\nshared entry\nnew entry\n"
            ),
        )?;

        let cancel = TransferCancel::default();
        let comparison = Comparison::compare(paths, None, &cancel, 4)?;
        let after = &comparison.captures[1];
        assert_eq!(after.compared, 2);
        assert_eq!(after.header.dropped, 12);
        assert!(after.header.shortened);
        let rows = comparison.table(Category::New).page(0, 1, &cancel)?;
        assert_eq!(rows[0].message, "new entry");
        assert_eq!(rows[0].occurrences.first, [0, 14]);
        Ok(())
    }

    #[test]
    fn combines_counts_and_first_lines_across_many_spills_and_pages() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let paths = ["before.txt", "after.txt"].map(|file| directory.path().join(file));
        let [before, after] = &paths;
        let mut first = BufWriter::new(File::create(before)?);
        let mut second = BufWriter::new(File::create(after)?);
        write!(
            first,
            "{MAGIC}\nSSH one@example:22\nSystem journal\nRetained live output\nOriginal log timestamps\n2 earlier live lines dropped\nSome live lines were shortened\n\n"
        )?;
        write!(
            second,
            "{MAGIC}\nSSH two@example:22\nSystem journal\nRecent entries\nLog timestamps in Windows local time\n\n"
        )?;
        writeln!(first, "2026-07-01T00:05:00.1Z repeated")?;
        writeln!(first, "gone")?;
        writeln!(second, "2026-06-30T17:05:03-07:00 repeated")?;
        for n in 0..150 {
            writeln!(second, "new message {n:03}")?;
        }
        writeln!(second, "2026-06-30T17:05:04-0700 repeated")?;
        writeln!(first, "2026-07-01T00:05:00.1Z unchanged")?;
        writeln!(second, "[2026-06-30 17:05:00-07:00] unchanged")?;
        writeln!(first, "{}", "x".repeat(LINE_LIMIT + 1))?;
        first.flush()?;
        second.flush()?;
        drop((first, second));

        let cancel = TransferCancel::default();
        let comparison = Comparison::compare(paths, None, &cancel, 4)?;
        assert_eq!(comparison.captures[0].compared, 3);
        assert_eq!(comparison.captures[0].skipped, 1);
        assert_eq!(comparison.captures[0].header.dropped, 2);
        assert_eq!(comparison.captures[1].compared, 153);
        assert_eq!(comparison.unchanged, 1);
        let new = comparison.table(Category::New);
        let scratch = diagnostic_scratch::tempdir()?;
        let new_path: &Path = new.path.as_ref();
        let new_path = new_path.to_owned();
        assert_eq!(new_path.parent(), scratch.path().parent());
        assert_eq!(new.len, 150);
        let page = new.page(127, 3, &cancel)?;
        assert_eq!(page[0].message, "new message 127");
        assert_eq!(page[2].message, "new message 129");
        assert_eq!(page[2].occurrences.first, [0, 131]);
        assert_eq!(page[2].occurrences.last, [0, 131]);
        let gone = comparison.table(Category::Missing).page(0, 1, &cancel)?;
        assert_eq!(gone[0].message, "gone");
        assert_eq!(gone[0].occurrences.first, [4, 0]);
        assert_eq!(gone[0].occurrences.last, [4, 0]);
        let repeat = comparison.table(Category::Frequency).page(0, 1, &cancel)?;
        assert_eq!(repeat[0].message, "repeated");
        assert_eq!(repeat[0].occurrences.count, [1, 2]);
        assert_eq!(repeat[0].occurrences.first, [3, 1]);
        assert_eq!(repeat[0].occurrences.last, [3, 152]);
        let pattern = regex::Regex::new(r"^new message 14[89]$")?;
        let group = Group::Category(Category::New);
        let filtered = comparison.matching_table(group, Order::Message, Some(&pattern), &cancel)?;
        assert_eq!(filtered.len, 2);
        assert_eq!(filtered.page(1, 1, &cancel)?[0].message, "new message 149");
        let ranked = comparison.matching_table(group, Order::Largest, Some(&pattern), &cancel)?;
        assert_eq!(ranked.len, 2);
        assert_eq!(ranked.page(0, 1, &cancel)?[0].message, "new message 148");
        let literal = regex::Regex::new("(?i)MESSAGE 149")?;
        let filtered = comparison.matching_table(group, Order::Message, Some(&literal), &cancel)?;
        assert_eq!(filtered.len, 1);
        assert_eq!(filtered.page(0, 1, &cancel)?[0].message, "new message 149");
        let all = comparison.matching_table(Group::All, Order::Message, None, &cancel)?;
        assert_eq!(all.len, 152);
        assert_eq!(all.page(0, 1, &cancel)?[0].message, "gone");
        assert_eq!(all.page(151, 1, &cancel)?[0].message, "repeated");
        let pattern = regex::Regex::new(r"^(gone|repeated|new message 149)$")?;
        let filtered =
            comparison.matching_table(Group::All, Order::Largest, Some(&pattern), &cancel)?;
        let rows = filtered.page(0, 10, &cancel)?;
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].change_label(false), Some("Missing message"));
        assert_eq!(rows[0].change_label(true), Some("New message"));
        assert_eq!(rows[1].message, "new message 149");
        assert_eq!(rows[2].change_label(true), Some("Frequency changed"));
        let by_last = |swapped| {
            comparison.view_table(Group::All, Sort::Last, &Query::default(), swapped, &cancel)
        };
        let latest = by_last(false)?;
        assert_eq!(latest.page(0, 1, &cancel)?[0].message, "repeated");
        assert_eq!(latest.page(129, 1, &cancel)?[0].message, "new message 021");
        assert_eq!(latest.page(151, 1, &cancel)?[0].message, "gone");
        let swapped = by_last(true)?;
        let head = swapped.page(0, 3, &cancel)?;
        assert_eq!(head[0].message, "gone");
        assert_eq!(head[1].message, "repeated");
        assert_eq!(head[2].message, "new message 149");
        assert_eq!(swapped.page(151, 1, &cancel)?[0].message, "new message 000");
        cancel.cancel();
        assert!(new.page(0, 1, &cancel).is_err());
        drop(comparison);
        assert!(!new_path.try_exists()?);
        Ok(())
    }

    #[test]
    fn merging_earlier_runs_keeps_both_ends_and_the_first_timestamp() {
        let mut later = Counts::default();
        later.record(0, 42, Some(5));
        later.record(1, 50, Some(8));
        let mut earlier = Counts::default();
        earlier.record(0, 3, None);
        earlier.record(0, 18, Some(7));
        later.merge(earlier);
        assert_eq!(later.first, [3, 50]);
        assert_eq!(later.last, [42, 50]);
        assert_eq!(later.elapsed_ms, [None, Some(8)]);
    }

    #[test]
    fn timing_keeps_the_first_original_line_when_groups_spill() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let paths = ["before.txt", "after.txt"].map(|name| directory.path().join(name));
        let source = |body| {
            format!(
                "{MAGIC}\nSSH host:22\nSystem journal\nFrom 2026-07-01T00:00:00Z · Before 2026-07-01T00:01:00Z\nOriginal log timestamps\n\n{body}"
            )
        };
        std::fs::write(
            &paths[0],
            source(concat!(
                "missing stamp\n",
                "2026-07-01T00:00:01.200Z repeated\n",
                "2026-07-01T00:00:09Z missing stamp\n",
                "2026-07-01T00:00:10Z repeated\n",
            )),
        )?;
        std::fs::write(
            &paths[1],
            source(concat!(
                "2026-07-01T00:00:03.500Z repeated\n",
                "2026-07-01T00:00:08Z missing stamp\n",
            )),
        )?;
        let cancel = TransferCancel::default();
        let model = Comparison::compare(paths, None, &cancel, 1)?;
        let table = model.timing_table().unwrap();
        assert_eq!(table.len, 1);
        let row = table.page(0, 1, &cancel)?.pop().unwrap();
        assert_eq!(row.message, "repeated");
        assert_eq!(row.occurrences.first, [2, 1]);
        assert_eq!(row.occurrences.last, [4, 1]);
        let timing = row.occurrences.first_timing([0, 1]).unwrap();
        assert_eq!(timing.before_ms, 1200);
        assert_eq!(timing.after_ms, 3500);
        assert_eq!(timing.delta_ms(), 2300);
        Ok(())
    }

    #[test]
    fn latest_entries_survive_multi_pass_merges_without_mixing_source_offsets() -> Result<()> {
        let mut ranking = RankedRows::new(Sort::Last.order(Group::All, false));
        for n in 1..=100 {
            let mut occurrences = Counts::default();
            occurrences.record(0, 1000 + n, None);
            if n % 2 == 0 {
                occurrences.record(1, n, None);
            }
            ranking.push(
                Row {
                    message: n.to_string(),
                    occurrences,
                },
                3,
            )?;
        }
        assert!(ranking.runs.len() > MERGE_FILES);
        let mut result = Vec::new();
        ranking.finish(&TransferCancel::default(), |row| {
            result.push(row.message);
            Ok(())
        })?;
        let expected = (1..=50)
            .rev()
            .map(|n| (n * 2).to_string())
            .chain((1..=50).rev().map(|n| (n * 2 - 1).to_string()))
            .collect::<Vec<_>>();
        assert_eq!(result, expected);
        Ok(())
    }

    #[test]
    fn ranks_absolute_changes_across_spills_with_message_ties() -> Result<()> {
        let cancel = TransferCancel::default();
        let mut ranking = RankedRows::new(Order::Largest);
        for index in (0..173).rev() {
            let occurrences = [1, 2 + index % 11];
            ranking.push(
                Row {
                    message: format!("message {index:03}"),
                    occurrences: Counts {
                        count: if index % 2 == 0 {
                            occurrences
                        } else {
                            [occurrences[1], occurrences[0]]
                        },
                        first: [index + 1, index + 2],
                        ..Counts::default()
                    },
                },
                4,
            )?;
        }
        assert!(ranking.runs.len() > MERGE_FILES);
        let mut result = TableWriter::new()?;
        ranking.finish(&cancel, |row| result.push(&row))?;
        let result = result.finish()?;
        let mut expected: Vec<_> = (0..173).collect();
        expected.sort_by_key(|index| (Reverse(index % 11), *index));
        assert_eq!(result.len, expected.len());
        let mut index = 0;
        result.visit(&cancel, |row| {
            assert_eq!(row.message, format!("message {:03}", expected[index]));
            assert_eq!(
                row.occurrences.first,
                [expected[index] + 1, expected[index] + 2]
            );
            index += 1;
            Ok(())
        })?;
        let page = result.page(INDEX_STRIDE + 1, 2, &cancel)?;
        assert_eq!(
            page[0].message,
            format!("message {:03}", expected[INDEX_STRIDE + 1])
        );
        Ok(())
    }
}
