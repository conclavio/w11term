//! Match the displayed arguments locally while keeping their original argv indices.
use super::*;
use crate::app::command_palette::query::Query;

#[derive(Default, Clone)]
pub(super) struct Filter {
    pub(super) text: String,
    // None is the unfiltered sequence, even on hosts with thousands of arguments.
    matches: Option<Arc<[usize]>>,
}

impl Filter {
    pub(super) fn new(text: String, args: &[Vec<u8>]) -> Self {
        let query = text.trim();
        if query.is_empty() {
            return Self {
                text,
                matches: None,
            };
        }
        let hits: Vec<_> = if let Some(index) = query
            .strip_prefix('#')
            .filter(|x| !x.is_empty() && x.bytes().all(|c| c.is_ascii_digit()))
        {
            index
                .parse::<usize>()
                .ok()
                .filter(|i| *i < args.len())
                .into_iter()
                .collect()
        } else {
            let pattern = Query::names_and_details(query);
            args.iter()
                .enumerate()
                .filter_map(|(index, raw)| {
                    let value = printable(raw)
                        .map_or_else(|| raw.escape_ascii().to_string(), str::to_owned);
                    pattern
                        .rank_fields([(&value, &value.to_lowercase(), true)])
                        .map(|_| index)
                })
                .collect()
        };
        Self {
            text,
            matches: Some(hits.into()),
        }
    }

    pub(super) fn count(&self, total: usize) -> usize {
        self.matches.as_ref().map_or(total, |hits| hits.len())
    }

    pub(super) fn page_for(&self, index: usize, total: usize) -> Option<usize> {
        if index >= total {
            return None;
        }
        let position = match &self.matches {
            Some(hits) => hits.binary_search(&index).ok()?,
            None => index,
        };
        Some(position / PAGE)
    }

    pub(super) fn at(&self, offset: usize) -> usize {
        self.matches.as_ref().map_or(offset, |hits| hits[offset])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filtered_indices_keep_their_original_slots_and_reject_hidden_rows() {
        let mut args: Vec<_> = (0..PAGE * 4)
            .map(|i| format!("--port={i}").into_bytes())
            .collect();
        args[1] = b"--config=/etc/old".to_vec();
        args[PAGE + 3] = b"--config=/etc/app".to_vec();
        let filter = Filter::new("cfg !old".into(), &args);
        assert_eq!(filter.count(args.len()), 1);
        assert_eq!(filter.at(0), PAGE + 3);
        assert_eq!(filter.page_for(PAGE + 3, args.len()), Some(0));
        assert_eq!(filter.page_for(1, args.len()), None);
        let ports = Filter::new("port".into(), &args);
        assert_eq!(ports.count(args.len()), args.len() - 2);
        assert_eq!(ports.at(PAGE), PAGE + 1);
        assert_eq!(ports.page_for(PAGE + 1, args.len()), Some(1));
        assert_eq!(Filter::new(" ".into(), &args).count(args.len()), args.len());
    }

    #[test]
    fn index_search_handles_empty_arguments_invalid_bytes_and_out_of_range_numbers() {
        let args = vec![vec![], vec![255], b"file".to_vec()];
        for index in 0..args.len() {
            let pattern = Filter::new(format!("#{index}"), &args);
            assert_eq!(pattern.count(args.len()), 1);
            assert_eq!(pattern.at(0), index);
        }
        for absent in ["#3", "#1844674407370955161600", "missing"] {
            assert_eq!(Filter::new(absent.into(), &args).count(args.len()), 0);
        }
    }
}
