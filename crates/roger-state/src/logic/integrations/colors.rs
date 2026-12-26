/// Colors are `0xRRGGBB`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Swatch {
    pub id: &'static str,
    pub color: u32,
    pub bubble_background: u32,
    pub button_background: u32,
    pub pill_background: u32,
    pub pill_text: u32,
    pub text_on_accent: u32,
    pub banner: RadialGradient,
}

/// A circle reaching the farthest corner. The center and stops are fractions.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RadialGradient {
    pub center: (f32, f32),
    pub stops: [(f32, u32); 3],
}

pub const BOT_SWATCHES: [Swatch; 11] = [
    Swatch {
        id: "white",
        color: 0xffffff,
        bubble_background: 0x303030,
        button_background: 0xe8e8e8,
        pill_background: 0xd8d8d8,
        pill_text: 0x141414,
        text_on_accent: 0x141414,
        banner: RadialGradient {
            center: (0.7, 0.35),
            stops: [(0.0, 0xf5f5f7), (0.55, 0xc8c8cc), (1.0, 0x9a9aa0)],
        },
    },
    Swatch {
        id: "brown",
        color: 0xa16b39,
        bubble_background: 0x8a5b30,
        button_background: 0x986335,
        pill_background: 0xc9a684,
        pill_text: 0x1b130b,
        text_on_accent: 0xffffff,
        banner: RadialGradient {
            center: (0.72, 0.3),
            stops: [(0.0, 0xf3dfcc), (0.48, 0xd4b89c), (1.0, 0xbfa185)],
        },
    },
    Swatch {
        id: "red",
        color: 0xfc2c3e,
        bubble_background: 0xcf2c36,
        button_background: 0xcf2d37,
        pill_background: 0xe87880,
        pill_text: 0xffffff,
        text_on_accent: 0xffffff,
        banner: RadialGradient {
            center: (0.72, 0.3),
            stops: [(0.0, 0xffd2d6), (0.5, 0xdf8d95), (1.0, 0xb8666e)],
        },
    },
    Swatch {
        id: "orange",
        color: 0xf9670e,
        bubble_background: 0xd4560b,
        button_background: 0xdb5b0d,
        pill_background: 0xe89b6a,
        pill_text: 0x1d0d03,
        text_on_accent: 0xffffff,
        banner: RadialGradient {
            center: (0.72, 0.3),
            stops: [(0.0, 0xffe0c7), (0.52, 0xe5a87a), (1.0, 0xc48456)],
        },
    },
    Swatch {
        id: "amber",
        color: 0xf69412,
        bubble_background: 0xcc7b0e,
        button_background: 0xd6820f,
        pill_background: 0xe8ba75,
        pill_text: 0x1d1202,
        text_on_accent: 0xffffff,
        banner: RadialGradient {
            center: (0.72, 0.3),
            stops: [(0.0, 0xffebc7), (0.52, 0xe4c082), (1.0, 0xc49e5e)],
        },
    },
    Swatch {
        id: "green",
        color: 0x14c370,
        bubble_background: 0x109c5a,
        button_background: 0x11a65f,
        pill_background: 0x7fd6ac,
        pill_text: 0x042214,
        text_on_accent: 0xffffff,
        banner: RadialGradient {
            center: (0.72, 0.3),
            stops: [(0.0, 0xccf5e0), (0.52, 0x86cfa9), (1.0, 0x63ab86)],
        },
    },
    Swatch {
        id: "teal",
        color: 0x13b8a3,
        bubble_background: 0x0f9483,
        button_background: 0x109e8c,
        pill_background: 0x7cd2c7,
        pill_text: 0x04201c,
        text_on_accent: 0xffffff,
        banner: RadialGradient {
            center: (0.72, 0.3),
            stops: [(0.0, 0xccf2ee), (0.52, 0x82c8c0), (1.0, 0x60a49c)],
        },
    },
    Swatch {
        id: "blue",
        color: 0x1884fc,
        bubble_background: 0x146ed4,
        button_background: 0x1676e3,
        pill_background: 0x83b8f5,
        pill_text: 0x04162b,
        text_on_accent: 0xffffff,
        banner: RadialGradient {
            center: (0.72, 0.3),
            stops: [(0.0, 0xcfe4ff), (0.52, 0x89b3e8), (1.0, 0x678ec2)],
        },
    },
    Swatch {
        id: "purple",
        color: 0x905afb,
        bubble_background: 0x7445d4,
        button_background: 0x7d4be0,
        pill_background: 0xbc9ef7,
        pill_text: 0x170a2e,
        text_on_accent: 0xffffff,
        banner: RadialGradient {
            center: (0.72, 0.3),
            stops: [(0.0, 0xe4d8ff), (0.52, 0xb098e6), (1.0, 0x8e76c4)],
        },
    },
    Swatch {
        id: "pink",
        color: 0xfb3499,
        bubble_background: 0xd1287e,
        button_background: 0xdb2b85,
        pill_background: 0xf08ec0,
        pill_text: 0x290518,
        text_on_accent: 0xffffff,
        banner: RadialGradient {
            center: (0.72, 0.3),
            stops: [(0.0, 0xffd4ea), (0.52, 0xe38eb8), (1.0, 0xc26d97)],
        },
    },
    Swatch {
        id: "gray",
        color: 0x777777,
        bubble_background: 0x525252,
        button_background: 0x636363,
        pill_background: 0xa6a6a6,
        pill_text: 0x141414,
        text_on_accent: 0xffffff,
        banner: RadialGradient {
            center: (0.72, 0.3),
            stops: [(0.0, 0xe0e0e0), (0.52, 0xababab), (1.0, 0x858585)],
        },
    },
];

const DEFAULT_SWATCH: usize = 2;
const GRAPHITE: &str = "#777777";
const BLUE: &str = "#1884fc";

pub fn swatch(hex: &str) -> &'static Swatch {
    let color = hex
        .strip_prefix('#')
        .filter(|digits| digits.len() == 6)
        .and_then(|digits| u32::from_str_radix(digits, 16).ok());
    BOT_SWATCHES
        .iter()
        .find(|swatch| Some(swatch.color) == color)
        .unwrap_or(&BOT_SWATCHES[DEFAULT_SWATCH])
}

/// The accent setting overrides the bot's own color.
pub fn effective_swatch(bot_color: &str, accent: &str) -> &'static Swatch {
    match accent {
        "Graphite" => swatch(GRAPHITE),
        "Blue" => swatch(BLUE),
        _ => swatch(bot_color),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_swatches_ignoring_case_and_falls_back_to_red() {
        assert_eq!(swatch("#A16B39").id, "brown");
        for unknown in ["", "#123456", "fc2c3e", "日本"] {
            assert_eq!(swatch(unknown).id, "red");
        }
    }

    #[test]
    fn the_accent_wins_over_the_bot_color() {
        assert_eq!(effective_swatch("#14c370", "Graphite").id, "gray");
        assert_eq!(effective_swatch("#14c370", "Blue").id, "blue");
        assert_eq!(effective_swatch("#14c370", "Multicolor").id, "green");
    }
}
