use super::*;

impl Reader {
    fn summary(&self) -> String {
        let log = &self.source.snapshot;
        let mut summary = if log.len() == 1 {
            "1 retained line".to_owned()
        } else {
            format!("{} retained lines", log.len())
        };
        if log.first == 1 {
            summary.push_str("  ·  1 earlier line omitted");
        } else if log.first > 1 {
            summary.push_str(&format!("  ·  {} earlier lines omitted", log.first));
        }
        if log.shortened {
            summary.push_str("  ·  Some lines shortened or omitted");
        }
        if let Some(index) = log.index()
            && index.long_lines > 0
        {
            summary.push_str(&format!(
                "  ·  Search skips {} lines over 64 KiB",
                index.long_lines
            ));
        }
        summary
    }

    fn range(&self) -> String {
        if matches!(self.travel, Some(Travel::Back | Travel::Forward)) {
            return "Restoring location…".into();
        }
        if matches!(self.travel, Some(Travel::Visit)) {
            return if self.match_input().is_some() {
                "Finding match…"
            } else if self.time_input() {
                "Finding timestamp…"
            } else {
                "Finding line…"
            }
            .into();
        }
        if self.pending.is_some() {
            return if self.query.text.is_empty()
                || self.page.filter.is_some() && self.delay.is_none()
            {
                "Reading log…".into()
            } else {
                "Filtering snapshot…".into()
            };
        }
        let total = self.total();
        if self.error.is_some() || total == 0 {
            return String::new();
        }
        let start = self.page.first;
        if let Some(context) = &self.page.context {
            let number = self.source.snapshot.first + context.line + 1;
            return format!("Match {} of {total} · Line {number}", start + 1);
        }
        let end = start + self.page.rows.len();
        if let Some(line) = self.page.destination {
            let dropped = self.source.snapshot.first;
            return format!(
                "Line {} · Showing {}–{} of {}",
                dropped + line + 1,
                dropped + start + 1,
                dropped + end,
                dropped + total
            );
        }
        if self.page.filter.is_some() && end == start + 1 {
            format!("Match {end} of {total}")
        } else if self.page.filter.is_some() {
            format!("Matches {}–{end} of {total}", start + 1)
        } else if end == start + 1 {
            let dropped = self.source.snapshot.first;
            format!("Line {} of {}", dropped + end, dropped + total)
        } else {
            let dropped = self.source.snapshot.first;
            format!(
                "Lines {}–{} of {}",
                dropped + start + 1,
                dropped + end,
                dropped + total
            )
        }
    }

    fn log_view(&self, ctx: &ViewContext<Self>) -> View {
        if self.error.is_some() || self.page.rows.is_empty() {
            return TextBlock::new()
                .text(self.error.as_deref().unwrap_or(if self.live.following() {
                    "Waiting for live log entries…"
                } else {
                    "No matching lines"
                }))
                .foreground(if self.error.is_some() {
                    Color::rgb(255, 157, 161)
                } else {
                    Color::rgb(183, 197, 211)
                })
                .text_wrapping(TextWrapping::Wrap)
                .horizontal_alignment(HorizontalAlignment::Center)
                .vertical_alignment(VerticalAlignment::Center)
                .into();
        }
        let dropped = self.source.snapshot.first;
        let rows = self
            .page
            .rows
            .iter()
            .map(|row| (dropped + row.line, &row.text, row.highlight.clone()));
        let times = self
            .reference
            .map(|r| r.column(&self.page.rows))
            .unwrap_or_default();
        let text = log_text::numbered_lines(
            &self.source.title,
            "ssh-inventory-log",
            rows,
            self.page
                .context
                .as_ref()
                .map(|c| c.line)
                .or(self.focus)
                .map(|line| dropped + line),
            Some(ctx.callback(Edit::OpenLine)),
            &times,
        )
        .font_size(14.0)
        .text_wrapping(if self.wrap {
            TextWrapping::Wrap
        } else {
            TextWrapping::NoWrap
        });
        let content = if self.live.available() || self.live.ended() {
            // Keep the text in the same scroll container when pausing.
            let end = if self.live.following() || self.live.ended() {
                Grid::new()
                    .element_ref(&self.live.end)
                    .height(1.0)
                    .width(1.0)
                    .horizontal_alignment(HorizontalAlignment::Left)
                    .into()
            } else {
                View::empty()
            };
            StackPanel::new().children((text, end))
        } else {
            text.into()
        };
        ScrollViewer::new()
            .horizontal_scroll_bar_visibility(if self.wrap {
                ScrollBarVisibility::Disabled
            } else {
                ScrollBarVisibility::Auto
            })
            .vertical_scroll_bar_visibility(ScrollBarVisibility::Auto)
            .content(content)
    }

    pub(super) fn reader_view(&self, ctx: &mut ViewContext<Self>) -> View {
        let following = self.live.following();
        let mode = if following { "Live" } else { "Snapshot" };
        if let Some(title) = &self.keys.bootstrap {
            ctx.window_title(title.as_str());
            let sender = ctx.sender();
            ctx.use_effect("bind log reader", (), move || {
                sender.send(Edit::BindNavigation);
                None
            });
        } else {
            ctx.window_title(format!("w11term · {} · {mode}", self.source.title));
        }
        if let Some(binding) = &self.keys.navigation {
            binding.enable(
                self.detail.is_some() || (self.pending.is_none() && self.history.can_back()),
                self.pending.is_none() && self.history.can_forward(),
            );
        }
        ctx.window_visuals(
            WindowVisuals::new()
                .client_size(1000.0, 640.0)
                .theme(WindowTheme::Dark)
                .constraints(WindowConstraints {
                    min_width: Some(620.0),
                    min_height: Some(340.0),
                    ..Default::default()
                }),
        );
        if let Some(entry) = &self.detail {
            let target = self.reviews.iter().find_map(|link| link.follow_up());
            return entry.view(&self.keys, self.reference, target, ctx);
        }
        let context = self.page.context.is_some();
        let toggle =
            if self.page.filter.is_some() && !self.page.rows.is_empty() && self.error.is_none() {
                let (name, label, tip) = if context {
                    (
                        "Back to matches",
                        "Back to matches",
                        "Return to the filtered page (Esc)",
                    )
                } else {
                    (
                        "Show match context",
                        "Show context",
                        "Read around the first match on this page (F3)",
                    )
                };
                Button::new()
                    .grid_column(2)
                    .vertical_alignment(VerticalAlignment::Center)
                    .automation_name(name)
                    .is_enabled(self.ready())
                    .on_click(ctx.callback(|_| Edit::ToggleContext))
                    .content(
                        TextBlock::new()
                            .text(label)
                            .tooltip_with(title_tools::below(tip)),
                    )
            } else {
                View::empty()
            };
        let restore = |label: &'static str, glyph, travel, available| {
            title_tools::button(label)
                .is_enabled(self.pending.is_none() && available)
                .on_click(ctx.callback(move |_| Edit::Restore(travel)))
                .content(
                    FontIcon::new()
                        .glyph(glyph)
                        .tooltip_with(title_tools::below(label)),
                )
        };
        let follow = if self.live.available() {
            let (name, glyph, tip) = if following {
                (
                    "Pause reader",
                    "\u{e769}",
                    "Pause reader and keep the sidebar following",
                )
            } else {
                (
                    "Follow sidebar",
                    "\u{e768}",
                    "Follow all lines from this sidebar stream · Clears search and navigation history and jumps to the latest line",
                )
            };
            title_tools::button(name)
                .on_click(ctx.callback(move |_| Edit::SetFollow(!following)))
                .content(
                    FontIcon::new()
                        .glyph(glyph)
                        .tooltip_with(title_tools::below(tip)),
                )
        } else {
            View::empty()
        };
        let header = Grid::new()
            .columns([
                GridLength::Auto,
                GridLength::STAR,
                GridLength::Auto,
                GridLength::Auto,
            ])
            .column_spacing(8.0)
            .children((
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .vertical_alignment(VerticalAlignment::Center)
                    .children((
                        restore(
                            "Back to previous log location",
                            "\u{e72b}",
                            Travel::Back,
                            self.history.can_back(),
                        ),
                        restore(
                            "Forward to next log location",
                            "\u{e72a}",
                            Travel::Forward,
                            self.history.can_forward(),
                        ),
                        follow,
                    )),
                StackPanel::new().grid_column(1).spacing(2.0).children((
                    TextBlock::new()
                        .text(&self.source.title)
                        .font_size(18.0)
                        .font_weight(FontWeight::SEMI_BOLD)
                        .text_trimming(TextTrimming::CharacterEllipsis)
                        .tooltip_with(title_tools::below(self.source.title.clone())),
                    caption(&self.summary()),
                    if self.live.ended() {
                        caption("Sidebar follow ended").into()
                    } else {
                        View::empty()
                    },
                )),
                toggle,
                self.copy_controls(ctx),
            ));
        let filter = Grid::new()
            .grid_row(1)
            .columns([GridLength::STAR, GridLength::Auto, GridLength::Auto])
            .column_spacing(4.0)
            .children((
                TextBox::new()
                    .element_ref(&self.keys.filter)
                    .automation_name("Filter log snapshot")
                    .placeholder_text("Filter all lines… (Ctrl+F)")
                    .text(&self.query.text)
                    .min_width(0.0)
                    .on_text_changed(ctx.callback(Edit::Filter)),
                self.library
                    .button(1, ctx, Edit::Library)
                    .tooltip_with(title_tools::below("Saved searches")),
                StackPanel::new()
                    .grid_column(2)
                    .orientation(Orientation::Horizontal)
                    .spacing(8.0)
                    .children((
                        self.gap_menu(ctx),
                        CheckBox::new()
                            .min_width(0.0)
                            .is_checked(self.query.match_case)
                            .on_is_checked_changed(ctx.callback(Edit::MatchCase))
                            .content("Match case"),
                        CheckBox::new()
                            .min_width(0.0)
                            .is_checked(self.query.regex)
                            .on_is_checked_changed(ctx.callback(Edit::Regex))
                            .content("Regex"),
                        CheckBox::new()
                            .min_width(0.0)
                            .is_checked(self.query.whole_word)
                            .on_is_checked_changed(ctx.callback(Edit::WholeWord))
                            .content("Whole word"),
                        CheckBox::new()
                            .min_width(0.0)
                            .is_checked(self.wrap)
                            .on_is_checked_changed(ctx.callback(Edit::Wrap))
                            .content("Wrap lines"),
                    )),
            ));
        let page = Border::new()
            .background(Color::rgb(14, 16, 20))
            .border_brush(Color::rgb(55, 60, 68))
            .border_thickness(1.0)
            .corner_radius(7.0)
            .padding(10.0)
            // A fresh scroll viewport on a page change, even for equal-sized pages.
            .content(Grid::new().keyed_children([KeyedView::new(
                format!("page-{}", self.revision),
                self.log_view(ctx),
            )]));
        let saved = self
            .library
            .panel(&self.query, ctx, Edit::Library)
            .map_or_else(View::empty, |panel| {
                ScrollViewer::new()
                    .grid_column(1)
                    .width(306.0)
                    .content(panel)
            });
        let body = Grid::new()
            .grid_row(2)
            .columns([GridLength::STAR, GridLength::Auto])
            .column_spacing(if self.library.is_open() { 8.0 } else { 0.0 })
            .children((page, saved));
        let first = self.page.first;
        let total = self.total();
        let (step_size, names) = if context {
            (
                1,
                ["First match", "Previous match", "Next match", "Last match"],
            )
        } else {
            (
                PAGE,
                ["First page", "Previous page", "Next page", "Last page"],
            )
        };
        let prev = self.ready() && first > 0;
        let next = self.ready() && first + step_size < total;
        let step = |label: &'static str, glyph, target, enabled| {
            title_tools::button(label)
                .is_enabled(enabled)
                .on_click(ctx.callback(move |_| Edit::Page(target)))
                .content(
                    FontIcon::new()
                        .glyph(glyph)
                        .tooltip_with(title_tools::below(label)),
                )
        };
        let footer = Grid::new()
            .grid_row(3)
            .rows([GridLength::Auto, GridLength::Auto, GridLength::Auto])
            .columns([GridLength::Auto, GridLength::STAR, GridLength::Auto])
            .column_spacing(12.0)
            .children((
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .children((
                        step(names[0], "\u{e892}", 0, prev),
                        step(names[1], "\u{e76b}", first.saturating_sub(step_size), prev),
                        step(names[2], "\u{e76c}", first + step_size, next),
                        step(names[3], "\u{e893}", total.saturating_sub(step_size), next),
                    )),
                TextBlock::new()
                    .grid_column(1)
                    .vertical_alignment(VerticalAlignment::Center)
                    .text(self.range())
                    .font_size(13.0)
                    .foreground(Color::rgb(189, 201, 215))
                    .text_wrapping(TextWrapping::Wrap),
                StackPanel::new()
                    .grid_column(2)
                    .orientation(Orientation::Horizontal)
                    .spacing(6.0)
                    .children((
                        TextBox::new()
                            .element_ref(&self.keys.destination)
                            .automation_name("Log line number or timestamp")
                            .placeholder_text(if self.page.filter.is_some() {
                                "Line, time or #match"
                            } else {
                                "Line or time (Ctrl+G)"
                            })
                            .min_width(0.0)
                            .width(192.0)
                            .text(&self.jump)
                            .on_text_changed(ctx.callback(Edit::Destination))
                            .tooltip_with(title_tools::below("Ctrl+G to enter a line number, Windows local time (YYYY-MM-DD HH:MM), or a timestamp with an offset. Use #25 for the 25th matching line. Ctrl+Enter jumps.")),
                        Button::new()
                            .is_enabled(self.pending.is_none() && !self.jump.trim().is_empty())
                            .on_click(ctx.callback(|_| Edit::Jump))
                            .content(if self.match_input().is_some() { "Go to match" } else if self.time_input() { "Go to time" } else { "Go to line" }),
                    )),
                if let Some(notice) = &self.notice {
                    TextBlock::new()
                        .grid_row(1)
                        .grid_column_span(3)
                        .text(notice)
                        .font_size(13.0)
                        .foreground(Color::rgb(189, 201, 215))
                        .text_wrapping(TextWrapping::Wrap)
                        .into()
                } else {
                    View::empty()
                },
                if let Some(reference) = self.reference {
                    reference.controls(self, ctx)
                } else {
                    View::empty()
                },
            ));
        // WindowTheme colors the WinUI controls. The detached HWND has a
        // white client surface, so paint the full root including its gutters.
        Border::new()
            .background(Color::rgb(29, 31, 35))
            .padding(14.0)
            .content(
                Grid::new()
                    .key_accelerators(self.keys.accelerators(ctx))
                    .rows([
                        GridLength::Auto,
                        GridLength::Auto,
                        GridLength::STAR,
                        GridLength::Auto,
                    ])
                    .row_spacing(10.0)
                    .children((header, filter, body, footer)),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn single_retained_entry_keeps_its_original_line_number() {
        let reader = Reader::new(
            Document::new(Snapshot::from_recent(RecentLogSnapshot {
                text: "Started the worker".to_owned(),
                dropped: 1,
                shortened: false,
            }))
            .popout_source("Service journal".into())
            .unwrap(),
        );
        assert_eq!(
            reader.summary(),
            "1 retained line  ·  1 earlier line omitted"
        );
        assert_eq!(reader.range(), "Line 2 of 2");
    }
}
