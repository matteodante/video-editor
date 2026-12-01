//! The blend modes of a layer: FreeCut's list (`studio/src/types/blend-modes.ts`, MIT), by the index its compositor's
//! shader takes.

/// The blend modes, in the order of the index FreeCut's compositor shader takes (`BLEND_MODE_INDEX`).
pub const BLEND_MODES: [&str; 25] = [
    "normal",
    "dissolve",
    "darken",
    "multiply",
    "color-burn",
    "linear-burn",
    "lighten",
    "screen",
    "color-dodge",
    "linear-dodge",
    "overlay",
    "soft-light",
    "hard-light",
    "vivid-light",
    "linear-light",
    "pin-light",
    "hard-mix",
    "difference",
    "exclusion",
    "subtract",
    "divide",
    "hue",
    "saturation",
    "color",
    "luminosity",
];

/// The shader index of a blend mode's name, `None` for a name 0.1.11 does not have.
pub fn blend_index(name: &str) -> Option<u32> {
    BLEND_MODES
        .iter()
        .position(|m| *m == name)
        .map(|i| i as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_indices_are_freecuts() {
        assert_eq!(blend_index("normal"), Some(0));
        assert_eq!(blend_index("multiply"), Some(3));
        assert_eq!(blend_index("overlay"), Some(10));
        assert_eq!(blend_index("difference"), Some(17));
        assert_eq!(blend_index("luminosity"), Some(24));
        assert_eq!(blend_index("plus-lighter"), None);
    }
}
