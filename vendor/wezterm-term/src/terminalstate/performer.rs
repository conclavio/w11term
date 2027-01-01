use crate::terminal::{Alert, Progress};
use crate::terminalstate::column_edit::Index;
use crate::terminalstate::palette::Slot;
use crate::terminalstate::rendition::Rendition;
use crate::terminalstate::{
    default_color_map, CharSet, ConEmuDirectoryReports, MouseEncoding, PrimaryPrint, PrintedRun,
    TabStop, UnicodeVersionStackEntry, VscodeCommand,
};
use crate::{ClipboardSelection, Position, TerminalState, VisibleRowIndex, DCS, ST};
use finl_unicode::grapheme_clusters::Graphemes;
use log::{debug, error};
use num_traits::FromPrimitive;
use ordered_float::NotNan;
use std::fmt::Write;
use std::io::Write as _;
use std::ops::{Deref, DerefMut};
use termwiz::input::KeyboardEncoding;
use unicode_normalization::{is_nfc_quick, IsNormalized, UnicodeNormalization};
use url::Url;
use wezterm_bidi::ParagraphDirectionHint;
use wezterm_cell::{
    grapheme_column_width, is_white_space_grapheme, Cell, CellAttributes, FractionalTextScale,
    MulticellText, SemanticType,
};
use wezterm_escape_parser::csi::{
    CharacterPath, CsiParam, EraseInDisplay, Keyboard, KittyKeyboardFlags, KittyKeyboardMode,
};
use wezterm_escape_parser::osc::VscodeShellIntegration;
use wezterm_escape_parser::osc::{
    ChangeColorPair, ColorOrQuery, FinalTermSemanticPrompt, ITermProprietary,
    ITermUnicodeVersionOp, Selection,
};
use wezterm_escape_parser::{
    Action, ControlCode, DeviceControlMode, Esc, EscCode, OperatingSystemCommand, CSI,
};

/// A helper struct for implementing `vtparse::VTActor` while compartmentalizing
/// the terminal state and the embedding/host terminal interface
pub(crate) struct Performer<'a> {
    pub state: &'a mut TerminalState,
    print: String,
}

impl<'a> Deref for Performer<'a> {
    type Target = TerminalState;

    fn deref(&self) -> &TerminalState {
        self.state
    }
}

impl<'a> DerefMut for Performer<'a> {
    fn deref_mut(&mut self) -> &mut TerminalState {
        &mut self.state
    }
}

impl<'a> Drop for Performer<'a> {
    fn drop(&mut self) {
        self.flush_print();
    }
}

impl<'a> Performer<'a> {
    pub fn new(state: &'a mut TerminalState) -> Self {
        Self {
            state,
            print: String::new(),
        }
    }
}

impl TerminalState {
    /// Apply character set related remapping to the input glyph if required
    pub(super) fn remap_grapheme<'b>(&self, g: &'b str) -> &'b str {
        if (self.shift_out && self.g1_charset == CharSet::DecLineDrawing)
            || (!self.shift_out && self.g0_charset == CharSet::DecLineDrawing)
        {
            match g {
                "`" => "◆",
                "a" => "▒",
                "b" => "␉",
                "c" => "␌",
                "d" => "␍",
                "e" => "␊",
                "f" => "°",
                "g" => "±",
                "h" => "␤",
                "i" => "␋",
                "j" => "┘",
                "k" => "┐",
                "l" => "┌",
                "m" => "└",
                "n" => "┼",
                "o" => "⎺",
                "p" => "⎻",
                "q" => "─",
                "r" => "⎼",
                "s" => "⎽",
                "t" => "├",
                "u" => "┤",
                "v" => "┴",
                "w" => "┬",
                "x" => "│",
                "y" => "≤",
                "z" => "≥",
                "{" => "π",
                "|" => "≠",
                "}" => "£",
                "~" => "·",
                _ => g,
            }
        } else if (self.shift_out && self.g1_charset == CharSet::Uk)
            || (!self.shift_out && self.g0_charset == CharSet::Uk)
        {
            match g {
                "#" => "£",
                _ => g,
            }
        } else {
            g
        }
    }
}

impl Performer<'_> {
    fn flush_print(&mut self) {
        if self.print.is_empty() {
            return;
        }

        let mut p = std::mem::take(&mut self.print);
        let normalized: String;
        let text = if self.config.normalize_output_to_unicode_nfc()
            && is_nfc_quick(p.chars()) != IsNormalized::Yes
        {
            normalized = p.as_str().nfc().collect();
            normalized.as_str()
        } else {
            p.as_str()
        };
        self.print_cells(text, None, None, 1);
        std::mem::swap(&mut self.print, &mut p);
        self.print.clear();
    }

    fn print_cells(
        &mut self,
        text: &str,
        explicit_width: Option<usize>,
        fraction: Option<FractionalTextScale>,
        scale: u8,
    ) {
        if usize::from(scale) > self.screen().physical_rows {
            return;
        }
        let seqno = self.seqno;
        let row_geometry = |state: &TerminalState| {
            let scale = state.screen().line_width_scale(state.cursor.y);
            (
                scale > 1,
                state
                    .left_and_right_margins
                    .end
                    .min((state.screen().physical_cols / scale).max(1)),
            )
        };
        let (mut sized, mut right) = row_geometry(self.state);
        let track = self.track_primary_prints && !self.is_alt_screen_active();
        let observing = self.line_observer.is_some();
        let sized_text = explicit_width.is_some() || fraction.is_some() || scale > 1;
        let mut last_print = None;
        let mut text_run = explicit_width.map(|_| text);
        let mut graphemes = Graphemes::new(if explicit_width.is_some() { "" } else { text });
        'graphemes: while let Some(g) = text_run.take().or_else(|| graphemes.next()) {
            let g = if explicit_width.is_some() {
                g
            } else {
                self.remap_grapheme(g)
            };

            let mut print_width = explicit_width
                .unwrap_or_else(|| grapheme_column_width(g, Some(&self.unicode_version)));
            if explicit_width.is_none()
                && (print_width == 0 && !is_white_space_grapheme(g)
                    || matches!(g, "\u{fe0e}" | "\u{fe0f}"))
            {
                let x = self.cursor.x;
                let prior = if self.wrap_next {
                    Some(x)
                } else {
                    x.checked_sub(1)
                };
                if let Some(prior) = prior {
                    let y = self.cursor.y;
                    let screen = self.screen_mut();
                    if screen.append_multicell_text(y, prior, g, seqno) {
                        continue;
                    }
                    let index = screen.phys_row(y);
                    if screen
                        .line_mut(index)
                        .append_to_explicit_width(prior, g, seqno)
                    {
                        continue;
                    }
                }
            }
            if print_width == 0 {
                // We got a zero-width grapheme.

                // Relevant reading:
                // <https://github.com/wezterm/wezterm/issues/1422>
                // <https://github.com/wezterm/wezterm/issues/6637>
                // <https://github.com/harfbuzz/harfbuzz/issues/4279>
                // <https://www.unicode.org/faq/unsup_char.html#2>
                //
                // For White_Space we want to ensure that we display as a space.
                // Other non-printing, zero-width characters can be elided
                // to avoid presentation problems, but may introduce potential
                // weirdness elsewhere. For example, U+2068 is a BIDI control
                // character and will be elided by this logic. A consequence
                // of that is that when the user copies the surrounding text
                // from the terminal, that BIDI control will not be present.
                // We do not currently have a solution for that.
                if is_white_space_grapheme(g) {
                    // Ensure that White_Space shows as a space
                    print_width = 1;
                } else {
                    log::trace!("Eliding zero-width grapheme {:?}", g);
                    continue;
                }
            }

            let cell_width = print_width;
            print_width *= usize::from(scale);
            let left = self.left_and_right_margins.start.min(right - 1);
            if sized_text && print_width > right - left {
                continue;
            }
            if (sized || sized_text)
                && self.dec_auto_wrap
                && self.cursor.x > left
                && self.cursor.x.saturating_add(print_width) > right
            {
                self.wrap_next = true;
            }

            if self.wrap_next {
                self.wrap_print_line(sized);
                (sized, right) = row_geometry(self.state);
            }

            let mut x = if sized_text {
                if print_width > right - self.left_and_right_margins.start.min(right - 1) {
                    continue;
                }
                self.cursor.x.min(right - print_width)
            } else if sized {
                self.cursor.x.min(right - 1)
            } else {
                self.cursor.x
            };
            let mut y = self.cursor.y;
            while let Some(end) = self
                .screen()
                .multicell_continuation_end(y, x..x + print_width)
            {
                if end + print_width <= right {
                    x = end;
                    continue;
                }
                self.cursor.x = right - 1;
                let at_bottom = y == self.top_and_bottom_margins.end - 1;
                self.wrap_print_line(sized);
                if self.cursor.y <= y && !at_bottom {
                    continue 'graphemes;
                }
                y = self.cursor.y;
                (sized, right) = row_geometry(self.state);
                x = self.cursor.x;
                if x + print_width > right {
                    continue 'graphemes;
                }
            }
            self.cursor.x = x;
            if sized && print_width > right - x {
                // A wide grapheme cannot straddle the edge of a DEC-sized row.
                // After pre-wrapping this only occurs with wrap disabled or a one-cell row.
                continue;
            }

            let mut pen = self.pen.clone();
            if explicit_width.is_some() {
                pen.set_explicit_width(true);
            }
            if fraction.is_some() {
                pen.set_fractional_text_scale(fraction);
            }

            let block = MulticellText::new(g, cell_width, scale);
            if block.is_some() {
                let height = VisibleRowIndex::from(scale);
                let margins = self.top_and_bottom_margins.clone();
                if margins.contains(&y) && height <= margins.end - margins.start {
                    let excess = (y + height - margins.end).max(0);
                    if excess != 0 {
                        self.scroll_up(excess as usize);
                        y -= excess;
                        self.set_cursor_position_absolute(x, y);
                    }
                }
                if y + height > self.screen().physical_rows as VisibleRowIndex
                    || (margins.contains(&y) && y + height > margins.end)
                {
                    continue;
                }
            }

            let wrappable = x + print_width >= right;

            if self.insert {
                let margin = right;
                let screen = self.screen_mut();
                for _ in x..x + print_width as usize {
                    screen.insert_cell(x, y, margin, seqno);
                }
            }

            // Assign the cell
            log::trace!(
                "print x={} y={} print_width={} width={} cell={} {:?}",
                x,
                y,
                print_width,
                right,
                g,
                self.pen
            );
            if let Some(block) = block {
                if !self
                    .screen_mut()
                    .set_multicell_text(x, y, block, &pen, seqno)
                {
                    continue;
                }
            } else {
                self.screen_mut()
                    .set_cell_grapheme(x, y, g, print_width, pen, seqno);
            }
            if observing {
                let screen = self.screen();
                let row_epoch = screen.row_epoch();
                let row = screen.visible_row_to_stable_row(y);
                let end = x + print_width;
                match &mut self.printed_run {
                    Some(run)
                        if run.row_epoch == row_epoch
                            && ((row == run.last && x == run.end)
                                || (row == run.last + 1 && x == 0)) =>
                    {
                        run.last = row;
                        run.end = end;
                    }
                    _ => {
                        self.printed_run = Some(PrintedRun {
                            row_epoch,
                            first: row,
                            start: x,
                            last: row,
                            end,
                        });
                    }
                }
            }
            if track && g != " " {
                let screen = self.screen();
                last_print = Some(PrimaryPrint {
                    seqno,
                    row_epoch: screen.row_epoch(),
                    row: screen.visible_row_to_stable_row(y),
                    end_col: x + print_width,
                });
            }

            if !wrappable {
                self.cursor.x += print_width;
                self.wrap_next = false;
            } else {
                self.wrap_next = self.dec_auto_wrap;
                if sized_text {
                    self.cursor.x = right - 1;
                }
            }
        }

        if last_print.is_some() {
            self.last_primary_print = last_print;
        }
    }

    fn wrap_print_line(&mut self, sized: bool) {
        let seqno = self.seqno;
        // Since we're implicitly moving the cursor to the next
        // line, we need to tag the current position as wrapped
        // so that we can correctly reflow it if the window is
        // resized.
        {
            let y = self.cursor.y;
            let is_conpty = self.state.enable_conpty_quirks;
            let screen = self.screen_mut();
            let y = screen.phys_row(y);

            fn makes_sense_to_wrap(s: &str) -> bool {
                let len = s.len();
                match (len, s.chars().next()) {
                    (1, Some(c)) => c.is_alphanumeric() || c.is_ascii_punctuation(),
                    _ => true,
                }
            }

            let should_mark_wrapped = !is_conpty
                || screen
                    .line_mut(y)
                    .visible_cells()
                    .last()
                    .map(|cell| makes_sense_to_wrap(cell.str()))
                    .unwrap_or(false);
            if should_mark_wrapped && !sized {
                screen.line_mut(y).set_last_cell_was_wrapped(true, seqno);
            }
        }
        self.new_line(true);
    }

    fn kitty_text_size(&mut self, metadata: &[u8], payload: &[u8]) {
        let Ok(metadata) = std::str::from_utf8(metadata) else {
            return;
        };
        let Ok(text) = std::str::from_utf8(payload) else {
            return;
        };
        if text.is_empty() || text.len() > 4096 || text.chars().any(char::is_control) {
            return;
        }
        let mut width = 0;
        let mut scale = 1;
        let (mut numerator, mut denominator, mut horizontal, mut vertical) = (0, 0, 0, 0);
        for field in metadata.split(':').filter(|field| !field.is_empty()) {
            let Some((key, value)) = field.split_once('=') else {
                return;
            };
            let Ok(number) = value.parse::<u8>() else {
                return;
            };
            match key {
                "w" if number <= 7 => width = usize::from(number),
                "s" if (1..=7).contains(&number) => scale = number,
                "n" if number <= 15 => numerator = number,
                "d" if number <= 15 => denominator = number,
                "h" if number <= 2 => horizontal = number,
                "v" if number <= 2 => vertical = number,
                _ => return,
            }
        }
        if denominator != 0 && numerator >= denominator {
            return;
        }
        let fraction = FractionalTextScale::new(numerator, denominator, horizontal, vertical);
        self.print_cells(text, (width != 0).then_some(width), fraction, scale);
    }

    /// ConPTY, at the time of writing, does something horrible to rewrite
    /// `ESC k TITLE ST` into something completely different and out-of-order,
    /// and critically, removes the ST.
    /// The result is that our hack to accumulate the tmux title gets stuck
    /// in a mode where all printable output is accumulated for the title.
    /// To combat this, we pop_tmux_title_state when we're obviously moving
    /// to different escape sequence parsing states.
    /// <https://github.com/wezterm/wezterm/issues/2442>
    fn pop_tmux_title_state(&mut self) {
        if let Some(title) = self.accumulating_title.take() {
            log::debug!("ST never received for pending tmux title escape sequence: {title:?}");
        }
    }

    pub fn perform(&mut self, action: Action) {
        debug!("perform {:?}", action);
        if self.suppress_initial_title_change {
            match &action {
                Action::OperatingSystemCommand(osc) => match **osc {
                    OperatingSystemCommand::SetIconNameAndWindowTitle(_) => {
                        debug!("suppressed {:?}", osc);
                        self.suppress_initial_title_change = false;
                        return;
                    }
                    _ => {}
                },
                _ => {}
            }
        }
        match action {
            Action::Print(c) => self.print(c),
            Action::PrintString(s) => {
                for c in s.chars() {
                    self.print(c)
                }
            }
            Action::Control(code) => self.control(code),
            Action::DeviceControl(ctrl) => self.device_control(ctrl),
            Action::OperatingSystemCommand(osc) => self.osc_dispatch(*osc),
            Action::Esc(esc) => self.esc_dispatch(esc),
            Action::CSI(csi) => self.csi_dispatch(csi),
            Action::Sixel(sixel) => self.sixel(sixel),
            Action::XtGetTcap(names) => self.xt_get_tcap(names),
            Action::KittyImage(img) => {
                self.flush_print();
                if let Err(err) = self.kitty_img(*img) {
                    log::error!("kitty_img: {:#}", err);
                }
            }
        }
    }

    fn device_control(&mut self, ctrl: DeviceControlMode) {
        self.pop_tmux_title_state();
        match &ctrl {
            DeviceControlMode::ShortDeviceControl(s) => {
                match (s.byte, s.intermediates.as_slice()) {
                    (b't', &[b'$']) if s.params == [2] => self.tabs.restore(&s.data),
                    (b'q', &[b'$']) => {
                        // DECRQSS - Request Status String
                        // https://vt100.net/docs/vt510-rm/DECRQSS.html
                        // The response is described here:
                        // https://vt100.net/docs/vt510-rm/DECRPSS.html
                        // but note that *that* text has the validity value
                        // inverted; there's a note about this in the xterm
                        // ctlseqs docs.
                        match s.data.as_slice() {
                            b">4m" | b">4f" => {
                                let (level, csi_u) = self.xterm_other_keys();
                                let (value, suffix) = if s.data.ends_with(b"m") {
                                    (level, 'm')
                                } else {
                                    (u8::from(csi_u), 'f')
                                };
                                write!(self.writer, "{DCS}1$r>4;{value}{suffix}{ST}").ok();
                                self.writer.flush().ok();
                            }
                            b"m" => {
                                let params = Rendition::from(&self.pen).parameters();
                                write!(self.writer, "{DCS}1$r{params}m{ST}").ok();
                                self.writer.flush().ok();
                            }
                            b" q" => {
                                // DECSCUSR: the selector can be sent back to restore this style.
                                use wezterm_surface::CursorShape::*;
                                let style = match self.cursor.shape {
                                    Default => 0,
                                    BlinkingBlock => 1,
                                    SteadyBlock => 2,
                                    BlinkingUnderline => 3,
                                    SteadyUnderline => 4,
                                    BlinkingBar => 5,
                                    SteadyBar => 6,
                                };
                                write!(self.writer, "{DCS}1$r{style} q{ST}").ok();
                                self.writer.flush().ok();
                            }
                            b"\"q" => {
                                let protected = u8::from(self.pen.protected());
                                write!(self.writer, "{DCS}1$r{protected}\"q{ST}").ok();
                                self.writer.flush().ok();
                            }
                            b"*x" => {
                                let extent = self.attribute_extent;
                                write!(self.writer, "{DCS}1$r{extent}*x{ST}").ok();
                                self.writer.flush().ok();
                            }
                            &[b'"', b'p'] => {
                                // DECSCL - select conformance level
                                write!(self.writer, "{}1$r65;1\"p{}", DCS, ST).ok();
                                self.writer.flush().ok();
                            }
                            &[b'r'] => {
                                // DECSTBM - top and bottom margins
                                let margins = self.top_and_bottom_margins.clone();
                                write!(
                                    self.writer,
                                    "{}1$r{};{}r{}",
                                    DCS,
                                    margins.start + 1,
                                    margins.end,
                                    ST
                                )
                                .ok();
                                self.writer.flush().ok();
                            }
                            &[b's'] => {
                                // DECSLRM - left and right margins
                                let margins = self.left_and_right_margins.clone();
                                write!(
                                    self.writer,
                                    "{}1$r{};{}s{}",
                                    DCS,
                                    margins.start + 1,
                                    margins.end,
                                    ST
                                )
                                .ok();
                                self.writer.flush().ok();
                            }
                            _ => {
                                if self.config.log_unknown_escape_sequences() {
                                    log::warn!("unhandled DECRQSS {:?}", s);
                                }
                                // Reply that the request is invalid
                                write!(self.writer, "{}0$r{}", DCS, ST).ok();
                                self.writer.flush().ok();
                            }
                        }
                    }
                    _ => {
                        if self.config.log_unknown_escape_sequences() {
                            log::warn!("unhandled {:?}", s);
                        }
                    }
                }
            }
            _ => match self.device_control_handler.as_mut() {
                Some(handler) => handler.handle_device_control(ctrl),
                None => {
                    if self.config.log_unknown_escape_sequences() {
                        log::warn!("unhandled {:?}", ctrl);
                    }
                }
            },
        }
    }

    /// Draw a character to the screen
    fn print(&mut self, c: char) {
        // We buffer up the chars to increase the chances of correctly grouping graphemes into cells
        if let Some(title) = self.accumulating_title.as_mut() {
            const MAX_ACCUMULATING_TITLE_BYTES: usize = 4096;
            if title.len().saturating_add(c.len_utf8()) <= MAX_ACCUMULATING_TITLE_BYTES {
                title.push(c);
            }
        } else {
            self.print.push(c);
        }
    }

    fn control(&mut self, control: ControlCode) {
        let seqno = self.seqno;
        self.pop_tmux_title_state();
        self.flush_print();
        match control {
            ControlCode::LineFeed | ControlCode::VerticalTab | ControlCode::FormFeed => {
                self.finish_observed_line();
                if self.left_and_right_margins.contains(&self.cursor.x) {
                    self.new_line(false);
                } else {
                    // Do move down, but don't trigger a scroll when we're
                    // outside of the left/right margins
                    let old_y = self.cursor.y;
                    let y = if old_y == self.top_and_bottom_margins.end - 1 {
                        old_y
                    } else {
                        (old_y + 1).min(self.screen().physical_rows as i64 - 1)
                    };
                    self.screen_mut().dirty_line(old_y, seqno);
                    self.screen_mut().dirty_line(y, seqno);
                    self.cursor.y = y;
                    self.cursor.x = self.constrain_line_column(self.cursor.x, y);
                    self.wrap_next = false;
                }
                if self.newline_mode {
                    self.cursor.x = 0;
                    self.clear_semantic_attribute_due_to_movement();
                }
            }
            ControlCode::CarriageReturn => {
                if self.cursor.x >= self.left_and_right_margins.start {
                    self.cursor.x = self.left_and_right_margins.start;
                } else {
                    self.cursor.x = 0;
                }
                let y = self.cursor.y;
                self.wrap_next = false;
                self.clear_semantic_attribute_due_to_movement();
                self.screen_mut().dirty_line(y, seqno);
            }

            ControlCode::Backspace => {
                if self.reverse_wraparound_mode
                    && self.dec_auto_wrap
                    && self.cursor.x == self.left_and_right_margins.start
                    && self.cursor.y == self.top_and_bottom_margins.start
                {
                    // Backspace off the top-left wraps around to the bottom right
                    let x_pos = Position::Absolute(self.left_and_right_margins.end as i64 - 1);
                    let y_pos = Position::Absolute(self.top_and_bottom_margins.end - 1);
                    self.set_cursor_pos(&x_pos, &y_pos);
                } else if self.reverse_wraparound_mode
                    && self.dec_auto_wrap
                    && self.cursor.x <= self.left_and_right_margins.start
                {
                    // Backspace off the left wraps around to the prior line on the right
                    let x_pos = Position::Absolute(self.left_and_right_margins.end as i64 - 1);
                    let y_pos = Position::Relative(-1);
                    self.set_cursor_pos(&x_pos, &y_pos);
                } else if self.reverse_wraparound_mode
                    && self.dec_auto_wrap
                    && self.cursor.x
                        == self
                            .left_and_right_margins
                            .end
                            .min(self.screen().logical_cols(self.cursor.y))
                            - 1
                    && self.wrap_next
                {
                    // If the cursor is in the last column and a character was
                    // just output and reverse-wraparound is on then backspace
                    // by 1 cancels the pending wrap.
                    self.wrap_next = false;
                } else if self.cursor.x == self.left_and_right_margins.start {
                    // Respect the left margin and don't BS outside it
                } else {
                    self.set_cursor_pos(&Position::Relative(-1), &Position::Relative(0));
                }
            }
            ControlCode::HorizontalTab => self.c0_horizontal_tab(),
            ControlCode::HTS => self.c1_hts(),
            ControlCode::IND => self.c1_index(),
            ControlCode::NEL => self.c1_nel(),
            ControlCode::Bell => {
                if let Some(handler) = self.alert_handler.as_mut() {
                    handler.alert(Alert::Bell);
                } else {
                    log::info!("Ding! (this is the bell)");
                }
            }
            ControlCode::RI => self.c1_reverse_index(),

            // wezterm only supports UTF-8, so does not support the
            // DEC National Replacement Character Sets.  However, it does
            // support the DEC Special Graphics character set used by
            // numerous ncurses applications.  DEC Special Graphics can be
            // selected by ASCII Shift Out (0x0E, ^N) or by setting G0
            // via ESC ( 0 .
            ControlCode::ShiftIn => {
                self.shift_out = false;
            }
            ControlCode::ShiftOut => {
                self.shift_out = true;
            }

            ControlCode::Enquiry => {
                let response = self.config.enq_answerback();
                if response.len() > 0 {
                    write!(self.writer, "{}", response).ok();
                    self.writer.flush().ok();
                }
            }

            ControlCode::Null => {}

            _ => {
                if self.config.log_unknown_escape_sequences() {
                    log::warn!("unhandled ControlCode {:?}", control);
                }
            }
        }
    }

    fn csi_dispatch(&mut self, csi: CSI) {
        self.pop_tmux_title_state();
        self.flush_print();
        match csi {
            CSI::Sgr(sgr) => self.state.perform_csi_sgr(sgr),
            CSI::PushSgr(parameters) => self.state.sgr_stack.push(&parameters, &self.state.pen),
            CSI::PopSgr => self.state.sgr_stack.pop(&mut self.state.pen),
            CSI::PaletteStack(operation) => self.state.perform_palette_stack(operation),
            CSI::Cursor(wezterm_escape_parser::csi::Cursor::Left(n)) => {
                // We treat CUB (Cursor::Left) the same as Backspace as
                // that is what xterm does.
                // <https://github.com/wezterm/wezterm/issues/1273>
                let max_steps = if self.reverse_wraparound_mode {
                    self.screen()
                        .physical_cols
                        .saturating_mul(self.screen().physical_rows)
                } else {
                    self.screen().physical_cols
                };
                for _ in 0..(n as usize).min(max_steps) {
                    self.control(ControlCode::Backspace);
                }
            }
            CSI::Cursor(cursor) => self.state.perform_csi_cursor(cursor),
            CSI::Edit(edit) => self.state.perform_csi_edit(edit),
            CSI::Mode(mode) => self.state.perform_csi_mode(mode),
            CSI::Device(dev) => self.state.perform_device(*dev),
            CSI::Mouse(mouse) => error!("mouse report sent by app? {:?}", mouse),
            CSI::Window(window) => self.state.perform_csi_window(*window),
            CSI::SelectCharacterPath(CharacterPath::ImplementationDefault, _) => {
                self.state.bidi_hint.take();
            }
            CSI::SelectCharacterPath(CharacterPath::LeftToRightOrTopToBottom, _) => {
                self.state
                    .bidi_hint
                    .replace(ParagraphDirectionHint::LeftToRight);
            }
            CSI::SelectCharacterPath(CharacterPath::RightToLeftOrBottomToTop, _) => {
                self.state
                    .bidi_hint
                    .replace(ParagraphDirectionHint::RightToLeft);
            }
            CSI::Keyboard(Keyboard::SetKittyState { flags, mode }) => {
                if self.config.enable_kitty_keyboard() {
                    let current_flags = match self.screen().keyboard_stack.last() {
                        Some(KeyboardEncoding::Kitty(flags)) => *flags,
                        _ => KittyKeyboardFlags::NONE,
                    };
                    let flags = match mode {
                        KittyKeyboardMode::AssignAll => flags,
                        KittyKeyboardMode::SetSpecified => current_flags | flags,
                        KittyKeyboardMode::ClearSpecified => current_flags - flags,
                    };
                    self.screen_mut().keyboard_stack.pop();
                    self.screen_mut()
                        .keyboard_stack
                        .push(KeyboardEncoding::Kitty(flags));
                }
            }
            CSI::Keyboard(Keyboard::PushKittyState { flags, mode }) => {
                if self.config.enable_kitty_keyboard() {
                    let current_flags = match self.screen().keyboard_stack.last() {
                        Some(KeyboardEncoding::Kitty(flags)) => *flags,
                        _ => KittyKeyboardFlags::NONE,
                    };
                    let flags = match mode {
                        KittyKeyboardMode::AssignAll => flags,
                        KittyKeyboardMode::SetSpecified => current_flags | flags,
                        KittyKeyboardMode::ClearSpecified => current_flags - flags,
                    };
                    let screen = self.screen_mut();
                    screen.keyboard_stack.push(KeyboardEncoding::Kitty(flags));
                    if screen.keyboard_stack.len() > 128 {
                        screen.keyboard_stack.remove(0);
                    }
                }
            }
            CSI::Keyboard(Keyboard::PopKittyState(n)) => {
                let stack = &mut self.screen_mut().keyboard_stack;
                let keep = stack.len().saturating_sub(n as usize);
                stack.truncate(keep);
            }
            CSI::Keyboard(Keyboard::QueryKittySupport) => {
                if self.config.enable_kitty_keyboard() {
                    let flags = match self.screen().keyboard_stack.last() {
                        Some(KeyboardEncoding::Kitty(flags)) => *flags,
                        _ => KittyKeyboardFlags::NONE,
                    };
                    write!(self.writer, "\x1b[?{}u", flags.bits()).ok();
                    self.writer.flush().ok();
                }
            }
            CSI::Keyboard(Keyboard::ReportKittyState(_)) => {
                // This is a response to QueryKittySupport and it is invalid for us
                // to receive it. Just ignore it.
            }
            CSI::Unspecified(unspec)
                if unspec.control == 'n'
                    && !unspec.parameters_truncated
                    && unspec.params == [CsiParam::P(b'?'), CsiParam::Integer(996)] =>
            {
                let light = self.config.prefers_light_colors();
                TerminalState::write_color_scheme_report(&mut self.writer, light);
            }
            CSI::Unspecified(unspec) => {
                if self.config.log_unknown_escape_sequences() {
                    log::warn!("unknown unspecified CSI: {:?}", format!("{}", unspec));
                }
            }
        };
    }

    fn esc_dispatch(&mut self, esc: Esc) {
        let seqno = self.seqno;
        self.flush_print();
        if esc != Esc::Code(EscCode::StringTerminator) {
            self.pop_tmux_title_state();
        }
        match esc {
            Esc::Code(EscCode::StringTerminator) => {
                // String Terminator (ST); for the most part has nothing to do here, as its purpose is
                // handled implicitly through a state transition in the vtparse state tables.
                if let Some(title) = self.accumulating_title.take() {
                    self.osc_dispatch(OperatingSystemCommand::SetIconNameAndWindowTitle(title));
                }
            }
            Esc::Code(EscCode::TmuxTitle) => {
                self.accumulating_title.replace(String::new());
            }
            Esc::Code(EscCode::DecApplicationKeyPad) => {
                debug!("DECKPAM on");
                self.application_keypad = true;
            }
            Esc::Code(EscCode::DecNormalKeyPad) => {
                debug!("DECKPAM off");
                self.application_keypad = false;
            }
            Esc::Code(EscCode::ReverseIndex) => self.c1_reverse_index(),
            Esc::Code(EscCode::Index) => self.c1_index(),
            Esc::Code(EscCode::DecBackIndex) => self.horizontal_index(Index::Back),
            Esc::Code(EscCode::DecForwardIndex) => self.horizontal_index(Index::Forward),
            Esc::Code(EscCode::NextLine) => self.c1_nel(),
            Esc::Code(EscCode::HorizontalTabSet) => self.c1_hts(),
            Esc::Code(EscCode::DecLineDrawingG0) => {
                self.g0_charset = CharSet::DecLineDrawing;
            }
            Esc::Code(EscCode::AsciiCharacterSetG0) => {
                self.g0_charset = CharSet::Ascii;
            }
            Esc::Code(EscCode::UkCharacterSetG0) => {
                self.g0_charset = CharSet::Uk;
            }
            Esc::Code(EscCode::DecLineDrawingG1) => {
                self.g1_charset = CharSet::DecLineDrawing;
            }
            Esc::Code(EscCode::AsciiCharacterSetG1) => {
                self.g1_charset = CharSet::Ascii;
            }
            Esc::Code(EscCode::UkCharacterSetG1) => {
                self.g1_charset = CharSet::Uk;
            }
            Esc::Code(EscCode::DecSaveCursorPosition) => self.dec_save_cursor(),
            Esc::Code(EscCode::DecRestoreCursorPosition) => self.dec_restore_cursor(),

            Esc::Code(
                code @ (EscCode::DecDoubleHeightTopHalfLine
                | EscCode::DecDoubleHeightBottomHalfLine
                | EscCode::DecDoubleWidthLine
                | EscCode::DecSingleWidthLine),
            ) => {
                if self.left_and_right_margin_mode && code != EscCode::DecSingleWidthLine {
                    return;
                }
                let cols = self.screen.physical_cols;
                if code != EscCode::DecSingleWidthLine {
                    let y = self.cursor.y;
                    self.screen_mut()
                        .erase_multicell_text(y..y + 1, 0..cols, seqno);
                }
                let idx = self.screen.phys_row(self.cursor.y);
                let line = self.screen.line_mut(idx);
                match code {
                    EscCode::DecDoubleHeightTopHalfLine => line.set_double_height_top(seqno),
                    EscCode::DecDoubleHeightBottomHalfLine => line.set_double_height_bottom(seqno),
                    EscCode::DecDoubleWidthLine => line.set_double_width(seqno),
                    _ => {
                        if crate::screen::line_width_scale(line) > 1 {
                            crate::screen::clip_sized_line(line, cols, seqno);
                        }
                        line.set_single_width(seqno);
                    }
                }
                if crate::screen::line_width_scale(line) == 2 {
                    crate::screen::clip_sized_line(line, cols, seqno);
                    if line.last_cell_was_wrapped() {
                        line.set_last_cell_was_wrapped(false, seqno);
                    }
                }
                let (x, y) = (self.cursor.x, self.cursor.y);
                self.set_cursor_position_absolute(x, y);
            }

            Esc::Code(EscCode::DecScreenAlignmentDisplay) => {
                // This one is just to make vttest happy;
                // its original purpose was for aligning the CRT.
                // https://vt100.net/docs/vt510-rm/DECALN.html

                let screen = self.screen_mut();
                let col_range = 0..screen.physical_cols;
                for y in 0..screen.physical_rows as VisibleRowIndex {
                    let line_idx = screen.phys_row(y);
                    let line = screen.line_mut(line_idx);
                    line.resize(col_range.end, seqno);
                    line.fill_range(
                        col_range.clone(),
                        &Cell::new('E', CellAttributes::default()),
                        seqno,
                    );
                }

                self.top_and_bottom_margins = 0..self.screen().physical_rows as VisibleRowIndex;
                self.left_and_right_margins = 0..self.screen().physical_cols;
                self.cursor = Default::default();
            }

            // RIS resets a device to its initial state, i.e. the state it has after it is switched
            // on. This may imply, if applicable: remove tabulation stops, remove qualified areas,
            // reset graphic rendition, erase all positions, move active position to first
            // character position of first line.
            Esc::Code(EscCode::FullReset) => {
                self.application_cursor_guide = false;
                self.pointer_shapes = Default::default();
                if let Some(handler) = self.alert_handler.as_mut() {
                    handler.terminal_reset();
                }
                self.command_history = Default::default();
                self.capturing_shell_input = false;
                self.command_label = None;
                self.command_started = None;
                self.command_directory = None;
                self.vscode_command = VscodeCommand::Idle;
                self.current_dir = None;
                self.forget_iterm_reported_host();
                self.pen = Default::default();
                self.cursor = Default::default();
                self.wrap_next = false;
                self.clear_semantic_attribute_on_newline = false;
                self.insert = false;
                self.dec_auto_wrap = true;
                self.reverse_wraparound_mode = false;
                self.reverse_video_mode = false;
                self.dec_origin_mode = false;
                self.use_private_color_registers_for_each_graphic = false;
                self.color_map = default_color_map();
                self.application_cursor_keys = false;
                self.sixel_display_mode = false;
                self.dec_ansi_mode = false;
                self.application_keypad = false;
                self.bracketed_paste = false;
                self.focus_tracking = false;
                self.report_color_scheme_changes = false;
                self.clear_resize_subscription();
                self.mouse_tracking = false;
                self.mouse_encoding = MouseEncoding::X10;
                self.keyboard_encoding = KeyboardEncoding::Xterm;
                self.modify_other_keys = 0;
                self.format_other_keys_csi_u = false;
                self.sixel_scrolls_right = false;
                self.any_event_mouse = false;
                self.button_event_mouse = false;
                self.current_mouse_buttons.clear();
                self.cursor_visible = true;
                self.g0_charset = CharSet::Ascii;
                self.g1_charset = CharSet::Ascii;
                self.shift_out = false;
                self.newline_mode = false;
                self.tabs = TabStop::new(self.screen().physical_cols, 8);
                self.palette = Default::default();
                self.top_and_bottom_margins = 0..self.screen().physical_rows as VisibleRowIndex;
                self.left_and_right_margins = 0..self.screen().physical_cols;
                self.left_and_right_margin_mode = false;
                self.bidi_enabled.take();
                self.bidi_hint.take();
                self.unicode_version = self.config.unicode_version();
                self.unicode_version_stack.clear();
                self.suppress_initial_title_change = false;
                self.accumulating_title.take();
                self.saved_titles = Default::default();
                self.saved_private_modes = Default::default();
                self.attribute_extent = 0;
                self.title.from_application = false;
                self.end_synchronized_output();
                self.progress = Progress::default();
                self.progress_value = 0;
                self.program_statuses = Default::default();

                self.screen.full_reset();
                self.activate_screen(true);
                self.kitty_img = Default::default();
                self.erase_in_display(EraseInDisplay::EraseDisplay);
                self.activate_screen(false);
                self.kitty_img = Default::default();
                self.image_cache.clear();
                self.sixel_cache.clear();
                self.erase_in_display(EraseInDisplay::EraseScrollback);
                self.erase_in_display(EraseInDisplay::EraseDisplay);
                self.palette_did_change();
            }

            _ => {
                if self.config.log_unknown_escape_sequences() {
                    log::warn!("ESC: unhandled {:?}", esc);
                }
            }
        }
    }

    fn semantic_prompt(&mut self, marker: FinalTermSemanticPrompt, fresh_line: bool) {
        // Compare before begin_command_input moves the boundary to the cursor.
        // Discard the whole batch on any unrelated marker or rejected refresh.
        let pending = std::mem::take(&mut self.pending_input_redraws);
        let redraw = pending > 0
            && matches!(
                marker,
                FinalTermSemanticPrompt::MarkEndOfPromptAndStartOfInputUntilNextMarker
            )
            && self.at_shell_input_start();
        let primary = !self.is_alt_screen_active();
        let previous_command_id = self.next_command_id;
        let was_running = self.command_started.is_some();
        let had_output_start = !self.capturing_shell_input && self.screen.command_start.is_some();
        match &marker {
            FinalTermSemanticPrompt::FreshLine => self.fresh_line(),
            FinalTermSemanticPrompt::FreshLineAndStartPrompt { .. } => {
                self.retire_running_program_statuses();
                self.next_shell_prompt();
                if fresh_line {
                    self.fresh_line();
                }
                self.pen.set_semantic_type(SemanticType::Prompt);
            }
            FinalTermSemanticPrompt::StartPrompt(_) => {
                self.pen.set_semantic_type(SemanticType::Prompt);
            }
            FinalTermSemanticPrompt::MarkEndOfCommandWithFreshLine { .. } => {
                self.next_shell_prompt();
                self.fresh_line();
                self.pen.set_semantic_type(SemanticType::Prompt);
            }
            FinalTermSemanticPrompt::MarkEndOfPromptAndStartOfInputUntilNextMarker { .. } => {
                self.begin_command_input();
                self.pen.set_semantic_type(SemanticType::Input);
            }
            FinalTermSemanticPrompt::MarkEndOfPromptAndStartOfInputUntilEndOfLine { .. } => {
                self.begin_command_input();
                self.pen.set_semantic_type(SemanticType::Input);
                self.clear_semantic_attribute_on_newline = true;
            }
            FinalTermSemanticPrompt::MarkEndOfInputAndStartOfOutput { command, .. } => {
                self.begin_command_output(command.clone());
                self.pen.set_semantic_type(SemanticType::Output);
            }
            FinalTermSemanticPrompt::CommandStatus { status, .. } => {
                self.finish_command_output(*status)
            }
        }
        let state = &mut *self.state;
        if primary {
            let history = &state.command_history;
            if let Some(handler) = state.alert_handler.as_mut() {
                let completed = history
                    .back()
                    .filter(|command| command.id == previous_command_id)
                    .map(|command| crate::ShellCommandCompletion {
                        command,
                        had_output_start,
                    });
                let started = matches!(
                    marker,
                    FinalTermSemanticPrompt::MarkEndOfInputAndStartOfOutput { .. }
                )
                .then_some((state.next_command_id, state.command_label.as_deref()));
                if redraw && completed.is_none() && handler.refresh_shell_input() {
                    state.pending_input_redraws = pending - 1;
                } else {
                    handler.semantic_prompt(&marker, started, completed);
                }
                if let (false, Some((id, _)), Some(start)) =
                    (was_running, started, state.command_started)
                {
                    handler.shell_command_started(id, start.token, start.clock.unix_ms);
                }
            }
        }
    }

    fn vscode_shell_integration(&mut self, marker: VscodeShellIntegration) {
        use FinalTermSemanticPrompt::{
            CommandStatus, FreshLineAndStartPrompt, MarkEndOfInputAndStartOfOutput,
            MarkEndOfPromptAndStartOfInputUntilNextMarker,
        };
        if self.is_alt_screen_active() {
            return;
        }
        let marker = match marker {
            VscodeShellIntegration::PromptStart => {
                self.vscode_command = VscodeCommand::Idle;
                FreshLineAndStartPrompt {
                    aid: None,
                    cl: None,
                }
            }
            VscodeShellIntegration::PromptEnd => {
                if !matches!(self.vscode_command, VscodeCommand::Pending(_)) {
                    self.vscode_command = VscodeCommand::Pending(None);
                }
                MarkEndOfPromptAndStartOfInputUntilNextMarker
            }
            VscodeShellIntegration::CommandStart => {
                let command =
                    match std::mem::replace(&mut self.vscode_command, VscodeCommand::Running) {
                        VscodeCommand::Idle => None,
                        VscodeCommand::Pending(command) => command,
                        VscodeCommand::Running => return,
                    };
                if command.as_ref().is_some_and(|line| line.trim().is_empty()) {
                    self.vscode_command = VscodeCommand::Idle;
                    if self.capturing_shell_input {
                        self.next_shell_prompt();
                    }
                    return;
                }
                MarkEndOfInputAndStartOfOutput { aid: None, command }
            }
            VscodeShellIntegration::CommandFinished(status) => {
                let end = CommandStatus { aid: None, status };
                match std::mem::take(&mut self.vscode_command) {
                    VscodeCommand::Running => {}
                    // Some PowerShell setups report an exit code without a C marker.
                    VscodeCommand::Pending(command)
                        if status.is_some()
                            && !command.as_ref().is_some_and(|line| line.trim().is_empty()) =>
                    {
                        self.command_label = command.map(Into::into)
                    }
                    previous => {
                        if matches!(previous, VscodeCommand::Pending(_))
                            && self.capturing_shell_input
                        {
                            self.next_shell_prompt();
                        }
                        // A display reset or prompt redraw can discard the output capture
                        // before the shell's explicit command end reaches observers.
                        if let Some(handler) = self.alert_handler.as_mut() {
                            handler.semantic_prompt(&end, None, None);
                        }
                        return;
                    }
                }
                end
            }
            VscodeShellIntegration::CommandLine(command) => {
                if matches!(self.vscode_command, VscodeCommand::Running) {
                    if command.trim().is_empty() {
                        self.command_label = None;
                        self.command_started = None;
                        self.command_directory = None;
                        self.screen.command_start = None;
                        self.vscode_command = VscodeCommand::Idle;
                    } else {
                        self.command_label = Some(command.into());
                    }
                    let state = &mut *self.state;
                    if let Some(handler) = state.alert_handler.as_mut() {
                        handler.shell_command_line(
                            state.next_command_id,
                            state.command_label.as_deref(),
                        );
                    }
                } else {
                    self.vscode_command = VscodeCommand::Pending(Some(command));
                }
                return;
            }
            VscodeShellIntegration::WorkingDirectory(path) => {
                let report = if path.starts_with('/')
                    && !matches!(
                        self.conemu_directory_reports,
                        Some(ConEmuDirectoryReports::Drive)
                    )
                    && !path.starts_with("//")
                {
                    self.shell_posix_directory(&path)
                } else {
                    self.conemu_directory_reports
                        .and_then(|mode| conemu_directory_url(&path, mode))
                        .map(|url| {
                            let raw = url.as_str().into();
                            (url, raw)
                        })
                };
                self.forget_iterm_reported_host();
                self.set_reported_current_dir(report);
                return;
            }
        };
        self.semantic_prompt(marker, false);
    }

    fn osc_dispatch(&mut self, osc: OperatingSystemCommand) {
        self.pop_tmux_title_state();
        self.flush_print();
        match osc {
            OperatingSystemCommand::SetIconNameSun(title)
            | OperatingSystemCommand::SetIconName(title) => {
                if title.is_empty() {
                    self.icon_title = None;
                } else {
                    self.icon_title = Some(title);
                }
                let title = self.icon_title.clone();
                if let Some(handler) = self.alert_handler.as_mut() {
                    handler.alert(Alert::IconTitleChanged(title));
                }
            }
            OperatingSystemCommand::SetIconNameAndWindowTitle(title) => {
                self.icon_title.take();
                self.title.set_from_application(&title);
                if let Some(handler) = self.alert_handler.as_mut() {
                    handler.alert(Alert::WindowTitleChanged(title.clone()));
                    handler.alert(Alert::IconTitleChanged(Some(title)));
                }
            }

            OperatingSystemCommand::SetWindowTitleSun(title)
            | OperatingSystemCommand::SetWindowTitle(title) => {
                self.title.set_from_application(&title);
                if let Some(handler) = self.alert_handler.as_mut() {
                    handler.alert(Alert::WindowTitleChanged(title));
                }
            }
            OperatingSystemCommand::SetHyperlink(link) => {
                self.set_hyperlink(link);
            }
            OperatingSystemCommand::Unspecified(unspec) => {
                match unspec.as_slice() {
                    [selector, metadata, payload] if selector == b"66" => {
                        self.kitty_text_size(metadata, payload);
                        return;
                    }
                    [selector, body] if selector == b"22" => {
                        self.perform_pointer_shape(body);
                        return;
                    }
                    [selector] if selector == b"22" => {
                        self.perform_pointer_shape(b"");
                        return;
                    }
                    [selector, metadata, payload] if selector == b"99" => {
                        if let Some(handler) = self.alert_handler.as_mut() {
                            for reply in handler.kitty_notification(metadata, payload) {
                                self.writer.write_all(reply.as_bytes()).ok();
                            }
                            self.writer.flush().ok();
                        }
                        return;
                    }
                    _ => {}
                }
                if let [selector, body] = unspec.as_slice() {
                    if selector == b"21" {
                        self.perform_kitty_colors(body);
                        return;
                    }
                }
                if self.kitty_palette_stack(&unspec) {
                    return;
                }
                if unspec.first().is_some_and(|part| part == b"440") {
                    if let Some(handler) = self.alert_handler.as_mut() {
                        handler.alert(Alert::W11termOsc440(unspec));
                    }
                } else if unspec.first().is_some_and(|part| part == b"7501") {
                    if let [_, body] = unspec.as_slice() {
                        if body == b"?" {
                            self.writer.write_all(b"\x1b]7501;?\x1b\\").ok();
                            self.writer.flush().ok();
                        } else {
                            self.program_statuses.apply(body);
                        }
                    }
                } else if self.config.log_unknown_escape_sequences() {
                    let mut output = String::new();
                    write!(&mut output, "Unhandled OSC ").ok();

                    for item in unspec {
                        write!(&mut output, " {}", String::from_utf8_lossy(&item)).ok();
                    }
                    log::warn!("{}", output);
                }
            }

            OperatingSystemCommand::ClearSelection(selection) => {
                let selection = selection_to_selection(selection);
                self.set_clipboard_contents(selection, None).ok();
            }
            OperatingSystemCommand::QuerySelection(_) => {}
            OperatingSystemCommand::SetSelection(selection, selection_data) => {
                let selection = selection_to_selection(selection);
                match self.set_clipboard_contents(selection, Some(selection_data)) {
                    Ok(_) => (),
                    Err(err) => error!("failed to set clipboard in response to OSC 52: {:#?}", err),
                }
            }
            OperatingSystemCommand::ITermProprietary(iterm) => match iterm {
                ITermProprietary::HighlightCursorLine(show) => self.application_cursor_guide = show,
                ITermProprietary::RequestCellSize => {
                    let screen = self.screen();
                    let height = screen.physical_rows;
                    let width = screen.physical_cols;

                    let scale = if screen.dpi == 0 {
                        1.0
                    } else {
                        // w11term measures its Windows text grid in device-
                        // independent pixels. The wire scale converts those
                        // logical units back to physical pixels.
                        screen.dpi as f32 / 96.0
                    };
                    let width = (self.pixel_width as f32 / width as f32) / scale;
                    let height = (self.pixel_height as f32 / height as f32) / scale;

                    let response = OperatingSystemCommand::ITermProprietary(
                        ITermProprietary::ReportCellSize {
                            width_pixels: NotNan::new(width).unwrap(),
                            height_pixels: NotNan::new(height).unwrap(),
                            scale: if screen.dpi == 0 {
                                None
                            } else {
                                Some(NotNan::new(scale).unwrap())
                            },
                        },
                    );
                    write!(self.writer, "{}", response).ok();
                    self.writer.flush().ok();
                }
                ITermProprietary::File(image) => self.set_image(*image),
                ITermProprietary::RemoteHost(report) => self.iterm_remote_host(&report),
                ITermProprietary::CurrentDir(path) => self.iterm_current_dir(&path),
                ITermProprietary::SetUserVar { name, value } => {
                    const MAX_USER_VARS: usize = 128;
                    const MAX_USER_VAR_NAME_BYTES: usize = 256;
                    const MAX_USER_VAR_VALUE_BYTES: usize = 4096;
                    if name.len() <= MAX_USER_VAR_NAME_BYTES
                        && value.len() <= MAX_USER_VAR_VALUE_BYTES
                        && (self.user_vars.len() < MAX_USER_VARS
                            || self.user_vars.contains_key(&name))
                    {
                        self.user_vars.insert(name.clone(), value.clone());
                        if let Some(handler) = self.alert_handler.as_mut() {
                            handler.alert(Alert::SetUserVar { name, value });
                        }
                    }
                }
                ITermProprietary::UnicodeVersion(ITermUnicodeVersionOp::Set(n)) => {
                    self.unicode_version.version = n;
                }
                ITermProprietary::UnicodeVersion(ITermUnicodeVersionOp::Push(label)) => {
                    const MAX_UNICODE_VERSION_STACK: usize = 128;
                    const MAX_UNICODE_VERSION_LABEL_BYTES: usize = 256;
                    if label
                        .as_ref()
                        .map_or(false, |l| l.len() > MAX_UNICODE_VERSION_LABEL_BYTES)
                    {
                        return;
                    }
                    let vers = self.unicode_version.clone();
                    self.unicode_version_stack
                        .push(UnicodeVersionStackEntry { vers, label });
                    if self.unicode_version_stack.len() > MAX_UNICODE_VERSION_STACK {
                        self.unicode_version_stack.remove(0);
                    }
                }
                ITermProprietary::UnicodeVersion(ITermUnicodeVersionOp::Pop(None)) => {
                    if let Some(entry) = self.unicode_version_stack.pop() {
                        self.unicode_version = entry.vers;
                    }
                }
                ITermProprietary::UnicodeVersion(ITermUnicodeVersionOp::Pop(Some(label))) => {
                    while let Some(entry) = self.unicode_version_stack.pop() {
                        self.unicode_version = entry.vers;
                        if entry.label.as_deref() == Some(&label) {
                            break;
                        }
                    }
                }
                _ => {
                    if self.config.log_unknown_escape_sequences() {
                        log::warn!("unhandled iterm2: {:?}", iterm);
                    }
                }
            },

            OperatingSystemCommand::FinalTermSemanticPrompt(marker) => {
                if !self.is_alt_screen_active() {
                    self.vscode_command = VscodeCommand::Idle;
                }
                self.semantic_prompt(marker, true);
            }

            OperatingSystemCommand::VscodeShellIntegration(marker) => {
                self.vscode_shell_integration(marker);
            }

            OperatingSystemCommand::SystemNotification(message) => {
                if let Some(handler) = self.alert_handler.as_mut() {
                    handler.alert(Alert::ToastNotification {
                        title: None,
                        body: message,
                        focus: true,
                    });
                } else {
                    log::info!("Application sends SystemNotification: {}", message);
                }
            }
            OperatingSystemCommand::RxvtExtension(params) => {
                if let Some("notify") = params.get(0).map(String::as_str) {
                    let title = params.get(1);
                    let body = params.get(2);
                    let (title, body) = match (title.cloned(), body.cloned()) {
                        (Some(title), None) => (None, title),
                        (Some(title), Some(body)) => (Some(title), body),
                        _ => {
                            log::warn!("malformed rxvt notify escape: {:?}", params);
                            return;
                        }
                    };
                    if let Some(handler) = self.alert_handler.as_mut() {
                        handler.alert(Alert::ToastNotification {
                            title,
                            body,
                            focus: true,
                        });
                    }
                }
            }
            OperatingSystemCommand::CurrentWorkingDirectory(url) => {
                self.forget_iterm_reported_host();
                self.set_reported_current_dir(
                    Url::parse(&url).ok().map(|parsed| (parsed, url.into())),
                );
            }
            OperatingSystemCommand::ConEmuWorkingDirectory(path) => {
                if let Some(mode) = self.conemu_directory_reports {
                    self.set_reported_current_dir(conemu_directory_url(&path, mode).map(|url| {
                        let raw = url.as_str().into();
                        (url, raw)
                    }));
                }
            }
            OperatingSystemCommand::ChangeColorNumber(specs) => {
                log::trace!("ChangeColorNumber: {:?}", specs);
                let mut wrote = false;
                for pair in specs {
                    match pair.color {
                        ColorOrQuery::Query => {
                            let response =
                                OperatingSystemCommand::ChangeColorNumber(vec![ChangeColorPair {
                                    palette_index: pair.palette_index,
                                    color: ColorOrQuery::Color(
                                        self.palette().colors.0[pair.palette_index as usize],
                                    ),
                                }]);
                            write!(self.writer, "{}", response).ok();
                            self.writer.flush().ok();
                        }
                        ColorOrQuery::Color(color) => {
                            self.set_palette_slot(Slot::Indexed(pair.palette_index), color);
                            wrote = true;
                        }
                    }
                }
                if wrote {
                    self.palette_did_change();
                }
            }

            OperatingSystemCommand::ResetColors(colors) => {
                if colors.is_empty() {
                    self.reset_palette_slots((0..=u8::MAX).map(Slot::Indexed));
                } else {
                    self.reset_palette_slots(colors.into_iter().map(Slot::Indexed));
                }
            }

            OperatingSystemCommand::ChangeDynamicColors(first_color, colors) => {
                use wezterm_escape_parser::osc::DynamicColorNumber;
                let mut wrote = false;
                let numbers = first_color as u8..=u8::MAX;
                for (idx, color) in numbers.zip(colors) {
                    let Some(number) = DynamicColorNumber::from_u8(idx) else {
                        continue;
                    };
                    let Some(slot) = Slot::dynamic(number) else {
                        continue;
                    };
                    match color {
                        ColorOrQuery::Query => {
                            let value = *slot
                                .field(&mut self.palette())
                                .expect("legacy dynamic color slot");
                            let response = OperatingSystemCommand::ChangeDynamicColors(
                                number,
                                vec![ColorOrQuery::Color(value)],
                            );
                            write!(self.writer, "{}", response).ok();
                            self.writer.flush().ok();
                        }
                        ColorOrQuery::Color(value) => {
                            self.set_palette_slot(slot, value);
                            if slot == Slot::CursorBackground {
                                self.set_palette_slot(Slot::CursorBorder, value);
                            }
                            wrote = true;
                        }
                    }
                }
                if wrote {
                    self.palette_did_change();
                }
            }

            OperatingSystemCommand::ResetDynamicColor(number) => {
                use wezterm_escape_parser::osc::DynamicColorNumber;
                if let Some(slot) =
                    DynamicColorNumber::from_u8(number as u8).and_then(Slot::dynamic)
                {
                    let border = (slot == Slot::CursorBackground).then_some(Slot::CursorBorder);
                    self.reset_palette_slots(std::iter::once(slot).chain(border));
                }
            }
            OperatingSystemCommand::ConEmuProgress(prog) => {
                if self.program_statuses.seen_report {
                    return;
                }
                use wezterm_escape_parser::osc::Progress as TProg;
                let retained = if self.progress_value == 0 {
                    10
                } else {
                    self.progress_value
                };
                let prog = match prog {
                    TProg::None => Progress::None,
                    TProg::SetPercentage(p) => Progress::Percentage(p),
                    TProg::SetError(0) => Progress::Error(retained),
                    TProg::SetError(p) => Progress::Error(p),
                    TProg::SetIndeterminate => Progress::Indeterminate,
                    TProg::Paused(0) => Progress::Paused(retained),
                    TProg::Paused(p) => Progress::Paused(p),
                };
                self.progress_value = match prog {
                    Progress::None => 0,
                    Progress::Percentage(p) | Progress::Error(p) | Progress::Paused(p) => p,
                    Progress::Indeterminate => self.progress_value,
                };
                if prog != self.progress {
                    self.progress = prog;
                    if let Some(handler) = self.alert_handler.as_mut() {
                        handler.alert(Alert::Progress(prog));
                    }
                }
            }
        }
    }
}

fn selection_to_selection(sel: Selection) -> ClipboardSelection {
    match sel {
        Selection::CLIPBOARD => ClipboardSelection::Clipboard,
        Selection::PRIMARY => ClipboardSelection::PrimarySelection,
        // xterm will use a configurable selection in the NONE case
        Selection::NONE => ClipboardSelection::Clipboard,
        // otherwise we just use clipboard.  Could potentially
        // also use the same fallback configuration as NONE,
        // if/when we add it
        _ => ClipboardSelection::Clipboard,
    }
}
/// Convert a quoted or unquoted Windows directory report into a file URI. Push each
/// segment as literal text so percent signs and URL delimiters survive intact.
fn conemu_directory_url(payload: &str, mode: ConEmuDirectoryReports) -> Option<Url> {
    let path = payload
        .strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .unwrap_or(payload);
    if path.contains('"') || path.chars().any(char::is_control) {
        return None;
    }
    let (mut url, root, tail) = if matches!(path.as_bytes(), [drive, b':', b'\\' | b'/', ..] if drive.is_ascii_alphabetic())
    {
        (Url::parse("file:///").ok()?, &path[..2], &path[3..])
    } else if matches!(mode, ConEmuDirectoryReports::Wsl) {
        let unc = path
            .strip_prefix(r"\\")
            .or_else(|| path.strip_prefix("//"))?;
        let (host, share) = unc.split_once(['\\', '/'])?;
        if !(host.eq_ignore_ascii_case("wsl.localhost") || host.eq_ignore_ascii_case("wsl$")) {
            return None;
        }
        let (distribution, tail) = share.split_once(['\\', '/']).unwrap_or((share, ""));
        if distribution.is_empty() || matches!(distribution, "." | "..") {
            return None;
        }
        (
            Url::parse("file://wsl.localhost/").ok()?,
            distribution,
            tail,
        )
    } else {
        return None;
    };
    {
        let mut segments = url.path_segments_mut().ok()?;
        segments.clear().push(root);
        for part in tail.split(['\\', '/']) {
            if matches!(part, "." | "..") {
                return None;
            }
            segments.push(part);
        }
    }
    Some(url)
}
