//! Interactive placeholders shared by saved commands and offline examples.
use super::*;
use std::ops::Range;
use w11term::saved_commands::valid_command_text;

pub enum Action {
    FillText(usize, String),
    FillOption(usize, usize),
    ApplyFill(String),
    CancelFill,
}

const MAX_COMMAND_BYTES: usize = 4096;

#[derive(Clone)]
pub(super) struct Form {
    lines: Vec<Line>,
    fields: Vec<Field>,
}

#[derive(Clone)]
struct Line {
    source: String,
    spans: Vec<(Range<usize>, usize)>,
}

#[derive(Clone)]
struct Field {
    label: String,
    value: Value,
}

#[derive(Clone)]
enum Value {
    Text(String),
    Flag {
        short: String,
        long: String,
        use_long: bool,
    },
}

impl Value {
    fn from_label(label: &str) -> Self {
        if let Some(choices) = label
            .strip_prefix('[')
            .and_then(|text| text.strip_suffix(']'))
            && let Some((short, long)) = choices.split_once('|')
            && !short.trim().is_empty()
            && !long.trim().is_empty()
            && !long.contains('|')
        {
            return Self::Flag {
                short: short.into(),
                long: long.into(),
                use_long: true,
            };
        }
        Self::Text(label.into())
    }

    fn raw(&self) -> &str {
        match self {
            Self::Text(text) => text,
            Self::Flag {
                short,
                long,
                use_long,
            } => {
                if *use_long {
                    long
                } else {
                    short
                }
            }
        }
    }
}

fn unescape_braces(text: &str) -> String {
    text.replace(r"\{\{", "{{").replace(r"\}\}", "}}")
}

fn content_end(source: &[u8], mut offset: usize) -> Option<usize> {
    let mut braces = 0;
    while offset < source.len() {
        let rest = &source[offset..];
        if rest.starts_with(br"\{\{") || rest.starts_with(br"\}\}") {
            offset += 4;
            continue;
        }
        match rest[0] {
            b'{' => braces += 1,
            b'}' if braces != 0 => braces -= 1,
            b'}' if rest.starts_with(b"}}") => return Some(offset),
            _ => {}
        }
        offset += 1;
    }
    None
}

impl Form {
    pub(super) fn parse(source: &str) -> Option<Self> {
        Self::parse_lines([source])
    }

    pub(super) fn parse_lines<'a>(sources: impl IntoIterator<Item = &'a str>) -> Option<Self> {
        Self::parse_group(sources, |_| false)
    }

    pub(super) fn parse_group<'a>(
        sources: impl IntoIterator<Item = &'a str>,
        keep_literal: impl Fn(&str) -> bool,
    ) -> Option<Self> {
        let mut fields = Vec::new();
        let mut lines = Vec::new();
        for source in sources {
            if valid_command_text(source) {
                lines.push(Self::line(source, &mut fields));
            } else if keep_literal(source) {
                lines.push(Line {
                    source: source.into(),
                    spans: Vec::new(),
                });
            } else {
                return None;
            }
        }
        (!fields.is_empty()).then_some(Self { lines, fields })
    }

    fn line(source: &str, fields: &mut Vec<Field>) -> Line {
        let mut spans = Vec::new();
        let mut next = 0;
        while let Some(open) = source[next..].find("{{") {
            let open = next + open;
            next = open + 2;
            let Some(close) = content_end(source.as_bytes(), next) else {
                continue;
            };
            let label = &source[next..close];
            next = close + 2;
            if label.trim().is_empty() {
                continue;
            }
            let label = unescape_braces(label);
            let index = if let Some(index) = fields.iter().position(|field| field.label == label) {
                index
            } else {
                let index = fields.len();
                let value = Value::from_label(&label);
                fields.push(Field { label, value });
                index
            };
            spans.push((open..next, index));
        }
        Line {
            source: source.into(),
            spans,
        }
    }

    // A suggestion can fill an untouched field without replacing a manual value.
    pub(super) fn suggested_text_field(&self, name: &str) -> Option<(usize, bool)> {
        self.fields
            .iter()
            .enumerate()
            .find_map(|(index, field)| match &field.value {
                Value::Text(current) if field.label == name => Some((index, current == name)),
                _ => None,
            })
    }

    pub(super) fn set_text(&mut self, index: usize, text: String) {
        if let Some(Field {
            value: Value::Text(current),
            ..
        }) = self.fields.get_mut(index)
        {
            // Keep an over-limit value invalid even if its suffix is very large.
            *current = text.chars().take(MAX_COMMAND_BYTES + 1).collect();
        }
    }

    pub(super) fn set_option(&mut self, index: usize, choice: usize) {
        if let Some(Field {
            value: Value::Flag { use_long, .. },
            ..
        }) = self.fields.get_mut(index)
            && choice < 2
        {
            *use_long = choice == 1;
        }
    }

    pub(super) fn preview(&self) -> Option<String> {
        self.previews().map(|lines| lines.join("\n"))
    }

    pub(super) fn previews(&self) -> Option<Vec<String>> {
        self.lines.iter().map(|line| self.render(line)).collect()
    }

    fn render(&self, line: &Line) -> Option<String> {
        // Literal siblings in a group must survive byte for byte, including escaped braces.
        if line.spans.is_empty() {
            return Some(line.source.clone());
        }
        let mut result = String::with_capacity(line.source.len());
        let mut previous = 0;
        for (span, field) in &line.spans {
            result.push_str(&unescape_braces(&line.source[previous..span.start]));
            result.push_str(self.fields[*field].value.raw());
            if result.len() > MAX_COMMAND_BYTES {
                return None;
            }
            previous = span.end;
        }
        result.push_str(&unescape_braces(&line.source[previous..]));
        valid_command_text(&result).then_some(result)
    }

    fn first_text(&self) -> Option<usize> {
        self.fields
            .iter()
            .position(|field| matches!(field.value, Value::Text(_)))
    }

    pub(super) fn options_only(&self) -> bool {
        self.first_text().is_none()
    }

    pub(super) fn view(
        &self,
        text_field: &ElementRef<TextBox>,
        option_field: &ElementRef<ComboBox>,
        apply_label: &'static str,
        secondary: View,
        message: impl Fn(Action) -> Message + Clone + 'static,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let first_text = self.first_text();
        let mut rows: Vec<_> = self
            .fields
            .iter()
            .enumerate()
            .map(|(index, field)| {
                let message = message.clone();
                let editor = match &field.value {
                    Value::Text(text) => {
                        let mut input = TextBox::new()
                            .automation_name(format!("Value for {}", field.label))
                            .text(text)
                            .on_text_changed(
                                ctx.callback(move |text| message(Action::FillText(index, text))),
                            );
                        if first_text == Some(index) {
                            input = input.element_ref(text_field);
                        }
                        View::from(input)
                    }
                    Value::Flag {
                        short,
                        long,
                        use_long,
                    } => {
                        let mut input = ComboBox::new()
                            .automation_name(format!("Option {}", field.label))
                            .items_source([short.clone(), long.clone()])
                            .selected_index(usize::from(*use_long))
                            .on_selection_changed(ctx.callback(move |choice: Option<usize>| {
                                choice.map_or(Message::ControlIdle, |choice| {
                                    message(Action::FillOption(index, choice))
                                })
                            }));
                        if first_text.is_none() && index == 0 {
                            input = input.element_ref(option_field);
                        }
                        View::from(input)
                    }
                };
                KeyedView::new(
                    index,
                    StackPanel::new().spacing(4.0).children((
                        TextBlock::new()
                            .text(&field.label)
                            .text_wrapping(TextWrapping::Wrap),
                        editor,
                    )),
                )
            })
            .collect();
        let rendered = self.previews();
        let preview = rendered.as_ref().map(|checks| checks.join("\n"));
        let apply = message.clone();
        if let Some(checks) = rendered
            && checks.iter().any(|check| check.contains('\n'))
        {
            // Keep the check boundaries visible without adding labels to
            // selectable command text or to the values used for Apply.
            for (index, check) in checks.into_iter().enumerate() {
                let number = index + 1;
                let label = if check.contains('\n') {
                    format!("Check {number} · Multiline script unchanged")
                } else {
                    format!("Check {number}")
                };
                rows.push(KeyedView::new(
                    format!("check-preview-{number}"),
                    StackPanel::new().spacing(4.0).children((
                        TextBlock::new()
                            .text(label)
                            .font_weight(FontWeight::SEMI_BOLD),
                        TextBlock::new()
                            .text(check)
                            .is_text_selection_enabled(true)
                            .text_wrapping(TextWrapping::Wrap),
                    )),
                ));
            }
        } else {
            rows.extend([
                KeyedView::new(
                    "preview-label",
                    TextBlock::new().text(if self.lines.len() == 1 {
                        "Command preview"
                    } else {
                        "Check previews in run order"
                    }),
                ),
                KeyedView::new(
                    "preview",
                    TextBlock::new()
                        .automation_id("reference-command-preview")
                        .is_text_selection_enabled(true)
                        .text_wrapping(TextWrapping::Wrap)
                        .text(preview.as_deref().unwrap_or(
                            "Each filled command must fit on one line of up to 4,096 UTF-8 bytes.",
                        )),
                ),
            ]);
        }
        rows.push(KeyedView::new(
            "apply",
            StackPanel::new()
                .orientation(Orientation::Horizontal)
                .spacing(8.0)
                .children((
                    Button::new()
                        .is_enabled(preview.is_some())
                        .on_click(ctx.callback(move |_| {
                            preview
                                .clone()
                                .map_or(Message::ControlIdle, |text| apply(Action::ApplyFill(text)))
                        }))
                        .content(apply_label),
                    secondary,
                    Button::new()
                        .automation_name("Cancel placeholder values")
                        .on_click(ctx.callback(move |_| message(Action::CancelFill)))
                        .content("Cancel"),
                )),
        ));
        StackPanel::new().spacing(8.0).keyed_children(rows)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeated_values_and_flag_choices_preserve_the_rest_of_the_command() {
        let mut form =
            Form::parse(r#"tool {{[-S|--sort]}} "{{name}}" {{name}} {{[-S|--sort]}}"#).unwrap();
        assert_eq!(form.fields.len(), 2);
        assert_eq!(
            form.preview().as_deref(),
            Some(r#"tool --sort "name" name --sort"#)
        );
        form.set_option(0, 0);
        form.set_text(1, "{{literal}}".into());
        assert_eq!(
            form.preview().as_deref(),
            Some(r#"tool -S "{{literal}}" {{literal}} -S"#)
        );
    }

    #[test]
    fn a_group_shares_values_but_keeps_distinct_lines_and_byte_limits() {
        let mut form = Form::parse_lines([
            "status {{unit}}",
            "logs {{unit}} {{unit}}",
            r"echo \{\{literal\}\}",
        ])
        .unwrap();
        assert_eq!(form.fields.len(), 1);
        form.set_text(0, "web".into());
        assert_eq!(
            form.previews().unwrap(),
            ["status web", "logs web web", r"echo \{\{literal\}\}"]
        );
        form.set_text(0, "x".repeat(2048));
        assert!(form.previews().is_none());
        form.set_text(0, "one\ntwo".into());
        assert!(form.previews().is_none());
        assert!(Form::parse_lines(["status {{unit}}", "one\ntwo"]).is_none());
    }

    #[test]
    fn literal_and_nested_braces_follow_the_example_syntax() {
        let form = Form::parse(r"tool '\{\{.ID\}\}' {{stash@{0}}} \{{path}} {{clé}}").unwrap();
        assert_eq!(form.fields.len(), 3);
        assert_eq!(
            form.preview().as_deref(),
            Some(r"tool '{{.ID}}' stash@{0} \path clé")
        );
        let json = Form::parse(r#"tool '{{{"name":"bob"}}}' {{target}}"#).unwrap();
        assert_eq!(
            json.preview().as_deref(),
            Some(r#"tool '{"name":"bob"}' target"#)
        );
        assert!(Form::parse(r"tool '\{\{.ID\}\}'").is_none());
    }

    #[test]
    fn rejects_invalid_lines_including_a_repeated_value_beyond_the_byte_limit() {
        let mut form = Form::parse("tool {{value}} {{value}}").unwrap();
        form.set_text(0, "é".repeat(1200));
        assert!(form.preview().is_none());
        form.set_text(0, "line\nbreak".into());
        assert!(form.preview().is_none());
    }
}
