use crate::app::{
    command_palette::{CommandId, Row, query::Query},
    diagnostics::safe_text,
};
use w11term::ssh::health::log_snapshot::{
    archive::Side,
    bookmarks::{Catalog, Store, Target},
};

fn side_label(side: Side) -> &'static str {
    match side {
        Side::Before => "Before",
        Side::After => "After",
    }
}

pub struct Lookup {
    catalog: Catalog,
    warning: Option<String>,
}

impl Lookup {
    pub(in crate::app) fn load() -> anyhow::Result<Self> {
        let catalog = Store::user()?.catalog()?;
        let warning = (catalog.unreadable > 0).then(|| {
            let count = catalog.unreadable;
            if count == 1 {
                "One bookmark file could not be read.".into()
            } else {
                format!("{count} bookmark files could not be read.")
            }
        });
        Ok(Self { catalog, warning })
    }

    pub(in crate::app) fn warning(&self) -> Option<&str> {
        self.warning.as_deref()
    }

    pub(in crate::app) fn rows(&self, query: &str) -> Vec<Row> {
        let pattern = Query::names_and_details(query);
        let mut matches = Vec::new();
        for snapshot in &self.catalog.snapshots {
            let source = &snapshot.source;
            let path = source.path.to_string_lossy();
            let name = source
                .path
                .file_name()
                .map_or_else(|| path.clone(), |name| name.to_string_lossy());
            for (&line, label) in &snapshot.entries {
                let number = line.to_string();
                if let Some(rank) = pattern.rank_text_fields(
                    [
                        (label.as_str(), true),
                        (name.as_ref(), true),
                        (source.endpoint.as_str(), false),
                        (source.name.as_str(), false),
                        (path.as_ref(), false),
                        (source.side.map_or("", side_label), false),
                        (number.as_str(), false),
                    ]
                    .into_iter(),
                ) {
                    matches.push((rank, snapshot, line, label));
                }
            }
        }
        matches.sort_by_key(|(rank, ..)| *rank);
        matches
            .into_iter()
            .map(|(_, snapshot, line, label)| {
                let source = &snapshot.source;
                let name = source.path.file_name().unwrap_or(source.path.as_os_str());
                let side = source
                    .side
                    .map_or_else(String::new, |side| format!(" · {}", side_label(side)));
                Row {
                    id: CommandId::OpenSavedLogBookmark(Target {
                        digest: snapshot.digest,
                        path: source.path.clone(),
                        side: source.side,
                        line,
                    }),
                    label: safe_text(label),
                    chord: format!(
                        "{}{side} · {} · Line {line}",
                        safe_text(&name.to_string_lossy()),
                        safe_text(&source.endpoint)
                    ),
                    enabled: true,
                }
            })
            .collect()
    }
}
