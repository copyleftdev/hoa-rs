//! Resource limits (RFC-0012). Every decoder and executor takes its bounds from here; nothing
//! is unbounded. The Jev defaults restate `specs/jev/contract.toml` and a test binds them.

/// Bounds applied while decoding and validating one document.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ResourceLimits {
    /// Largest document, in bytes.
    pub max_bytes: usize,
    /// Deepest nesting of arrays and objects in the whole document; a top-level container is
    /// depth 1.
    pub max_depth: usize,
    /// Most members in one object or elements in one array.
    pub max_items: usize,
}

impl ResourceLimits {
    /// Jev System One documents: 32 MiB (pin jev-api-errors). Depth is the per-field nesting
    /// limit 64 plus the three levels above the deepest field it covers (request > questions >
    /// name > criteria), so no valid request is refused by it; `tools/ref/jev.py` `DOC_DEPTH`.
    /// Items are bounded by bytes alone, since every member costs at least one byte.
    pub const JEV_REQUEST: Self = Self {
        max_bytes: 33_554_432,
        max_depth: 67,
        max_items: 33_554_432,
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec_value(key: &str) -> usize {
        let spec = include_str!("../../../specs/jev/contract.toml");
        let line = spec.lines().find(|l| l.starts_with(key)).unwrap();
        line.split('=')
            .nth(1)
            .unwrap()
            .split('#')
            .next()
            .unwrap()
            .trim()
            .parse()
            .unwrap()
    }

    #[test]
    fn jev_defaults_equal_the_contract() {
        assert_eq!(
            ResourceLimits::JEV_REQUEST.max_bytes,
            spec_value("body_bytes_max ")
        );
        assert_eq!(
            ResourceLimits::JEV_REQUEST.max_depth,
            spec_value("nesting_max ") + 3
        );
    }
}
