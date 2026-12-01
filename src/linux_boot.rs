pub(crate) fn valid_kernel_id(value: &str) -> bool {
    value.len() == 36
        && value.bytes().enumerate().all(|(i, b)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                b == b'-'
            } else {
                b.is_ascii_digit() || (b'a'..=b'f').contains(&b)
            }
        })
}

pub(crate) fn valid_boot_id(value: &str) -> bool {
    valid_kernel_id(value) && value.bytes().any(|byte| byte != b'0' && byte != b'-')
}
