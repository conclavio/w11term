use std::{ffi::OsStr, os::windows::ffi::OsStrExt};

// Quote a Windows argv element using CommandLineToArgvW's backslash rules.
pub fn push_quoted(line: &mut Vec<u16>, arg: &OsStr) {
    let quote = u16::from(b'"');
    let slash = u16::from(b'\\');
    line.push(quote);
    let mut slashes = 0;
    for c in arg.encode_wide() {
        if c == slash {
            slashes += 1;
            continue;
        }
        line.extend(std::iter::repeat_n(
            slash,
            if c == quote { slashes * 2 + 1 } else { slashes },
        ));
        slashes = 0;
        line.push(c);
    }
    line.extend(std::iter::repeat_n(slash, slashes * 2));
    line.push(quote);
}
