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
