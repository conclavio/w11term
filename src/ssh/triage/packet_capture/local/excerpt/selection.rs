use super::{ConversationEndpoints, ExcerptTime, validate_endpoints};
use anyhow::{Result, ensure};
use serde::{Deserialize, Deserializer, Serialize, Serializer, de::Error};
use std::fmt;

#[derive(Clone, Serialize, Deserialize)]
pub struct ExcerptSelection {
    #[serde(skip_serializing_if = "Option::is_none")]
    conversation: Option<ConversationEndpoints>,
    #[serde(skip_serializing_if = "Option::is_none")]
    before: Option<ClipInterval>,
    #[serde(skip_serializing_if = "Option::is_none")]
    after: Option<ClipInterval>,
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
struct ClipInterval {
    clock: Clock,
    #[serde(serialize_with = "serialize_ns", deserialize_with = "deserialize_ns")]
    start_ns: i128,
    #[serde(serialize_with = "serialize_ns", deserialize_with = "deserialize_ns")]
    end_ns: i128,
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Clock {
    Elapsed,
    Unix,
}

impl ExcerptSelection {
    pub(in crate::ssh::triage::packet_capture::local) fn swap_sides(&mut self) {
        std::mem::swap(&mut self.before, &mut self.after);
    }

    pub(super) fn new(
        conversation: Option<ConversationEndpoints>,
        times: [Option<ExcerptTime>; 2],
        origins: [Option<i128>; 2],
    ) -> Self {
        let [before, after] = times;
        Self {
            conversation,
            before: before.map(|time| ClipInterval::new(time, origins[0])),
            after: after.map(|time| ClipInterval::new(time, origins[1])),
        }
    }

    pub(super) fn validate(&self) -> Result<()> {
        ensure!(
            self.conversation.is_some() || self.before.is_some() || self.after.is_some(),
            "An excerpt clip needs a conversation or an interval"
        );
        if let Some(conversation) = self.conversation {
            validate_endpoints(conversation)?;
        }
        ensure!(
            [self.before, self.after]
                .into_iter()
                .flatten()
                .all(|range| range.start_ns < range.end_ns),
            "An excerpt clip interval must have a start before its end"
        );
        Ok(())
    }
}

impl ClipInterval {
    fn new(time: ExcerptTime, origin: Option<i128>) -> Self {
        let bounds = time.bounds();
        let (clock, start_ns, end_ns) = match time {
            ExcerptTime::Elapsed(_) => (Clock::Elapsed, bounds.start, bounds.end),
            ExcerptTime::Absolute(_) => {
                let elapsed = origin.and_then(|origin| {
                    Some((
                        bounds.start.checked_sub(origin)?,
                        bounds.end.checked_sub(origin)?,
                    ))
                });
                match elapsed {
                    Some((start, end)) => (Clock::Elapsed, start, end),
                    None => (Clock::Unix, bounds.start, bounds.end),
                }
            }
        };
        Self {
            clock,
            start_ns,
            end_ns,
        }
    }
}

impl fmt::Display for ExcerptSelection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut criteria = Vec::new();
        if let Some(conversation) = self.conversation {
            criteria.push(format!("Conversation · {conversation}"));
        }
        if let Some(before) = self
            .before
            .filter(|before| self.after == Some(*before) && before.clock == Clock::Elapsed)
        {
            criteria.push(before.to_string());
        } else {
            if let Some(before) = self.before {
                criteria.push(format!("Before {before}"));
            }
            if let Some(after) = self.after {
                criteria.push(format!("After {after}"));
            }
        }
        f.write_str(&criteria.join(" · "))
    }
}

impl fmt::Display for ClipInterval {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.clock {
            Clock::Elapsed => write!(f, "Elapsed {:+} to {:+} ns", self.start_ns, self.end_ns),
            Clock::Unix => write!(f, "Unix interval {} to {} ns", self.start_ns, self.end_ns),
        }
    }
}

fn serialize_ns<S: Serializer>(value: &i128, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.collect_str(value)
}

fn deserialize_ns<'de, D: Deserializer<'de>>(deserializer: D) -> Result<i128, D::Error> {
    String::deserialize(deserializer)?
        .parse()
        .map_err(D::Error::custom)
}
