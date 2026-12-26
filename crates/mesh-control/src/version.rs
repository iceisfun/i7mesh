//! Which build this is. The release workflow sets `I7MESH_BUILD` to the number of its run while it
//! compiles; a build without it is a development build and never updates itself.

use std::sync::OnceLock;

/// The number of the release build, `None` in a development build.
pub const BUILD: Option<u32> = match option_env!("I7MESH_BUILD") {
    Some(text) => Some(number(text)),
    None => None,
};

/// Runs in the compiler: a release with a broken number is not built at all.
const fn number(text: &str) -> u32 {
    let digits = text.as_bytes();
    assert!(!digits.is_empty() && digits.len() <= 9 && digits[0] != b'0', "I7MESH_BUILD must be a number from 1 to 999999999");
    let (mut i, mut n) = (0, 0);
    while i < digits.len() {
        assert!(digits[i].is_ascii_digit(), "I7MESH_BUILD must be a number");
        n = n * 10 + (digits[i] - b'0') as u32;
        i += 1;
    }
    n
}

/// `0.1.57` in a release, `0.1.0-dev` in a development build.
pub fn version() -> &'static str {
    static TEXT: OnceLock<String> = OnceLock::new();
    TEXT.get_or_init(|| match BUILD {
        Some(n) => format!("{}.{}.{n}", env!("CARGO_PKG_VERSION_MAJOR"), env!("CARGO_PKG_VERSION_MINOR")),
        None => format!("{}-dev", env!("CARGO_PKG_VERSION")),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers() {
        assert_eq!((number("1"), number("999999999")), (1, 999_999_999));
        assert_eq!(BUILD.is_none(), version().ends_with("-dev"));
        for bad in ["", "0", "07", "1a", "-1", "1234567890"] {
            assert!(std::panic::catch_unwind(|| number(bad)).is_err(), "{bad}");
        }
    }
}
