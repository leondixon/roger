use crate::QuadInstance;
use roger_core::Color;
use std::collections::HashSet;
use std::sync::LazyLock;

pub const ROBOT_WORKING_BEAT: u32 = 16;
pub const ROBOT_STARTING_STEPS: u32 = 22;
pub const IDLE_BLINK_PERIOD: u32 = 56;
pub const IDLE_LIFT_PERIOD: u32 = 64;
pub const NEEDS_YOU_PERIOD: u32 = 18;
pub const FAILED_BLINK_PERIOD: u32 = 33;
pub const ROGER_NOD_STEPS: [i32; 14] = [0, 1, 1, 0, 1, 1, 0, 0, 0, 0, 0, 0, 0, 0];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RobotFaceState {
    Idle,
    Starting,
    Working,
    NeedsYou,
    Review,
    Done,
    Failed,
    Asleep,
    RogerThat,
}

impl From<roger_core::RobotFace> for RobotFaceState {
    fn from(face: roger_core::RobotFace) -> Self {
        match face {
            roger_core::RobotFace::Idle => Self::Idle,
            roger_core::RobotFace::Starting => Self::Starting,
            roger_core::RobotFace::Working => Self::Working,
            roger_core::RobotFace::NeedsYou => Self::NeedsYou,
            roger_core::RobotFace::Review => Self::Review,
            roger_core::RobotFace::Done => Self::Done,
            roger_core::RobotFace::Failed => Self::Failed,
            roger_core::RobotFace::Asleep => Self::Asleep,
            roger_core::RobotFace::RogerThat => Self::RogerThat,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FaceInk {
    B,
    M,
    H,
    V,
}

#[derive(Debug, Clone, Copy)]
pub struct RobotPalette {
    pub b: Color,
    pub m: Color,
    pub h: Color,
    pub v: Color,
}

const fn rgb8(r: u8, g: u8, b: u8) -> Color {
    Color::rgb(r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0)
}

const VISOR: Color = rgb8(0x15, 0x16, 0x19);

pub const ROGER_FACE_PALETTE: RobotPalette = RobotPalette {
    b: rgb8(0xd4, 0x9a, 0x24),
    m: rgb8(0xa8, 0x72, 0x1c),
    h: rgb8(0xea, 0xd2, 0x92),
    v: VISOR,
};

pub const CREW_FACE_PALETTES: [RobotPalette; 10] = [
    RobotPalette {
        b: rgb8(0x3f, 0xb9, 0x50),
        m: rgb8(0x26, 0x7a, 0x34),
        h: rgb8(0xa7, 0xf3, 0xb5),
        v: VISOR,
    },
    RobotPalette {
        b: rgb8(0x7f, 0x8a, 0xf2),
        m: rgb8(0x51, 0x5b, 0xc4),
        h: rgb8(0xcf, 0xd4, 0xff),
        v: VISOR,
    },
    RobotPalette {
        b: rgb8(0x22, 0xd3, 0xee),
        m: rgb8(0x0e, 0x8e, 0xa3),
        h: rgb8(0xb4, 0xf5, 0xff),
        v: VISOR,
    },
    RobotPalette {
        b: rgb8(0xfb, 0x92, 0x3c),
        m: rgb8(0xbc, 0x5c, 0x15),
        h: rgb8(0xfe, 0xd7, 0xaa),
        v: VISOR,
    },
    RobotPalette {
        b: rgb8(0xa7, 0x8b, 0xfa),
        m: rgb8(0x6f, 0x4e, 0xc9),
        h: rgb8(0xe4, 0xd8, 0xff),
        v: VISOR,
    },
    RobotPalette {
        b: rgb8(0xf4, 0x72, 0xb6),
        m: rgb8(0xb5, 0x3f, 0x7d),
        h: rgb8(0xfb, 0xcf, 0xe8),
        v: VISOR,
    },
    RobotPalette {
        b: rgb8(0x2d, 0xd4, 0xbf),
        m: rgb8(0x0f, 0x8c, 0x7d),
        h: rgb8(0xb5, 0xf5, 0xec),
        v: VISOR,
    },
    RobotPalette {
        b: rgb8(0x60, 0xa5, 0xfa),
        m: rgb8(0x2c, 0x68, 0xb8),
        h: rgb8(0xcc, 0xe3, 0xff),
        v: VISOR,
    },
    RobotPalette {
        b: rgb8(0xa3, 0xe6, 0x35),
        m: rgb8(0x62, 0x94, 0x16),
        h: rgb8(0xe0, 0xf9, 0xb5),
        v: VISOR,
    },
    RobotPalette {
        b: rgb8(0xf8, 0x71, 0x71),
        m: rgb8(0xb8, 0x3c, 0x3c),
        h: rgb8(0xfe, 0xca, 0xca),
        v: VISOR,
    },
];

pub fn crew_face_palette(idx: u8) -> RobotPalette {
    CREW_FACE_PALETTES[usize::from(idx) % CREW_FACE_PALETTES.len()]
}

pub const ROGER_ORBIT_ROWS: [&str; 16] = [
    "................",
    ".......HH.......",
    ".......HH.......",
    "................",
    ".....BBBBBB.....",
    "....BBBBBBBB....",
    "...BBBBBBBBBB...",
    "...BVVVVVVVVB...",
    ".B.BVHHVVHHVB.B.",
    ".B.BVHHVVHHVB.B.",
    ".M.BVVVVVVVVB.M.",
    "...BBBBBBBBBB...",
    "...BBBBBBBBBB...",
    "....BBBBBBBB....",
    ".....MMMMMM.....",
    "................",
];

const ROGER_JOY: &[(u8, u8)] = &[(5, 8), (4, 9), (6, 9), (10, 8), (11, 9), (9, 9)];

const CREW_ROWS: [[&str; 16]; 19] = [
    [
        "................",
        ".......HH.......",
        ".......BB.......",
        "................",
        "....BBBBBBBB....",
        "...BBBBBBBBBB...",
        "..BBBBBBBBBBBB..",
        "..BVVVVVVVVVVB..",
        "..BVHHHHHHHHVB..",
        "..BVVVVVVVVVVB..",
        "..BBBBBBBBBBBB..",
        "...BBBBBBBBBB...",
        "................",
        "....MM....MM....",
        "................",
        "................",
    ],
    [
        "................",
        "......MMMM......",
        ".....MMMMMM.....",
        "................",
        "....BBBBBBBB....",
        "...BBBBBBBBBB...",
        "...BBBBBBBBBB...",
        "...BVVVVVVVVB...",
        ".B.BVHHVVHHVB.B.",
        ".B.BVVVVVVVVB.B.",
        ".B.BBBBBBBBBB.B.",
        ".M.BBBBBBBBBB.M.",
        "...BBBVVVVBBB...",
        "....BBBBBBBB....",
        ".....MMMMMM.....",
        "................",
    ],
    [
        "................",
        "................",
        "................",
        "..BBBB....BBBB..",
        ".BVVVVB..BVVVVB.",
        ".BVHHVB..BVHHVB.",
        ".BVHHVB..BVHHVB.",
        ".BVVVVB..BVVVVB.",
        "..BBBB....BBBB..",
        "................",
        "...BBBBBBBBBB...",
        "...BVVVVVVVVB...",
        "....BBBBBBBB....",
        ".....MMMMMM.....",
        "................",
        "................",
    ],
    [
        "................",
        "................",
        "......BBBB......",
        "................",
        "....BBBBBBBB....",
        "..BBBBBBBBBBBB..",
        ".BBBBBBBBBBBBBB.",
        ".BVVVVBBBBVVVVB.",
        ".BVHHVBBBBVHHVB.",
        ".BVVVVBBBBVVVVB.",
        ".BBBBBBBBBBBBBB.",
        "..BBBBBBBBBBBB..",
        "....MMMMMMMM....",
        "................",
        "................",
        "................",
    ],
    [
        "................",
        "................",
        "................",
        ".....BBBBBB.....",
        "....BBBBBBBB....",
        "...BBBBBBBBBB...",
        "...BVVVVVVVVB...",
        "...BVHHHHHHVB...",
        "...BVVVVVVVVB...",
        ".M.BBBBBBBBBB.M.",
        ".MM.BBBBBBBB.MM.",
        "..MMMMMMMMMMMM..",
        "....BBBBBBBB....",
        ".....BBBBBB.....",
        "................",
        "................",
    ],
    [
        "................",
        "...B........B...",
        "..BHB......BHB..",
        "...B........B...",
        "................",
        "....BBBBBBBB....",
        "...BBBBBBBBBB...",
        "...BVVVVVVVVB...",
        "...BVHHVVHHVB...",
        "...BVVVVVVVVB...",
        "...BBBBBBBBBB...",
        "...BBBBBBBBBB...",
        "....BBBBBBBB....",
        ".....MMMMMM.....",
        "................",
        "................",
    ],
    [
        "................",
        "....HH....HH....",
        "....MM....MM....",
        "................",
        "...BBBBBBBBBB...",
        "..BBBBBBBBBBBB..",
        "..BVVVVBBVVVVB..",
        "..BVHHVBBVHHVB..",
        "..BVHHVBBVHHVB..",
        "..BVVVVBBVVVVB..",
        "..BBBBBBBBBBBB..",
        "..BVBVBVVBVBVB..",
        "..BBBBBBBBBBBB..",
        "...MMMMMMMMMM...",
        "................",
        "................",
    ],
    [
        "................",
        ".......BB.......",
        "................",
        ".....BBBBBB.....",
        "...BBBBBBBBBB...",
        "...BVVVVVVVVB...",
        "..BVVVVVVVVVVB..",
        "..BVHHVVVVHHVB..",
        "..BVHHVVVVHHVB..",
        "..BVVVVVVVVVVB..",
        "...BVVVVVVVVB...",
        "...BBBBBBBBBB...",
        "................",
        "....BBBBBBBB....",
        ".....MMMMMM.....",
        "................",
    ],
    [
        "................",
        ".......BB.......",
        "................",
        "......BBBB......",
        ".....BBBBBB.....",
        "....BBBBBBBB....",
        "...BBBBBBBBBB...",
        "..BVVVBBBBVVVB..",
        "..BVHHVBBVHHVB..",
        "..BBVVBBBBVVBB..",
        "...BBBBBBBBBB...",
        "....BBBBBBBB....",
        ".....BBBBBB.....",
        "......MMMM......",
        "................",
        "................",
    ],
    [
        "................",
        "......BBBB......",
        ".....BVVVVB.....",
        ".....BVHHVB.....",
        ".....BVVVVB.....",
        "......BBBB......",
        "................",
        "....BBBBBBBB....",
        "..BBBBBBBBBBBB..",
        "..BVVVVBBVVVVB..",
        "..BVHHVBBVHHVB..",
        "..BVVVVBBVVVVB..",
        "..BBBBBBBBBBBB..",
        "...MMMMMMMMMM...",
        "................",
        "................",
    ],
    [
        "................",
        "......BBBB......",
        "................",
        ".....BBBBBB.....",
        "...BBBBBBBBBB...",
        "...BBMMMMMMBB...",
        "...BMVVVVVVMB...",
        ".B.BMVHHHHVMB.B.",
        ".B.BMVHHHHVMB.B.",
        ".M.BMVVVVVVMB.M.",
        "...BBMMMMMMBB...",
        "...BBBBBBBBBB...",
        "....BBBBBBBB....",
        ".....MMMMMM.....",
        "................",
        "................",
    ],
    [
        "................",
        "................",
        "................",
        ".....BBBBBB.....",
        "...BBBBBBBBBB...",
        "..BBMMMMMMMMBB..",
        "..BMVVVVVVVVMB..",
        "..BMVHHVVHHVMB..",
        "..BMVHHVVHHVMB..",
        "..BMVVVVVVVVMB..",
        "..BBMMMMMMMMBB..",
        "...BBBBBBBBBB...",
        ".....BBBBBB.....",
        "................",
        "....MMMMMMMM....",
        "................",
    ],
    [
        "................",
        "................",
        ".....BBBBBB.....",
        "...BBBBBBBBBB...",
        "..BBBBBBBBBBBB..",
        "..BVVVVVVVVVVB..",
        "..BVHHVVVVHHVB..",
        "..BVHHVVVVHHVB..",
        "..BVVVVVVVVVVB..",
        "..BVVVHHHHVVVB..",
        "..BBBBBBBBBBBB..",
        "..BBBBBBBBBBBB..",
        "..BB.BB..BB.BB..",
        "................",
        ".....MM..MM.....",
        "................",
    ],
    [
        "................",
        ".......BB.......",
        "................",
        ".....BBBBBB.....",
        "....BBBBBBBB....",
        "..B.BBBBBBBB.B..",
        ".B..BVVVVVVB..B.",
        ".B..BVHVVHVB..B.",
        ".B..BVHVVHVB..B.",
        ".B..BVVVVVVB..B.",
        "..B.BBBBBBBB.B..",
        "....BBBBBBBB....",
        "....BBBBBBBB....",
        ".....MMMMMM.....",
        "................",
        "................",
    ],
    [
        "................",
        "................",
        "....B......B....",
        "................",
        "...BBBBBBBBBB...",
        "..BBBBBBBBBBBB..",
        "..BVVVVVVVVVVB..",
        "..BVHHVVVVHHVB..",
        "..BVVVVVVVVVVB..",
        "..BBBBBBBBBBBB..",
        "..BBHBBHHBBHBB..",
        "..BBBBBBBBBBBB..",
        "...BBBBBBBBBB...",
        "....MMMMMMMM....",
        "................",
        "................",
    ],
    [
        "................",
        "...BB......BB...",
        "..BB........BB..",
        "................",
        "...BBBBBBBBBB...",
        ".BBBBBBBBBBBBBB.",
        ".BMMMMBBBBMMMMB.",
        ".BVHHVBBBBVHHVB.",
        ".BVVVVBBBBVVVVB.",
        ".BBBBBBBBBBBBBB.",
        ".BBBBBBBBBBBBBB.",
        "..BBBVVVVVVBBB..",
        "..BBBBBBBBBBBB..",
        "...MMMMMMMMMM...",
        "................",
        "................",
    ],
    [
        "................",
        "....BBBBBBBB....",
        "...B........B...",
        "................",
        "...BBBBBBBBBB...",
        "..BBBBBBBBBBBB..",
        "..BVVVBBBBVVVB..",
        "..BVHVBBBBVHVB..",
        "..BVVVBBBBVVVB..",
        "..BBBBBBBBBBBB..",
        "..BBBVVVVVVBBB..",
        "..BBBBBBBBBBBB..",
        "...BBBBBBBBBB...",
        "...MM......MM...",
        "................",
        "................",
    ],
    [
        "................",
        "................",
        "..BBBB....BBBB..",
        ".BVHHVB..BVHHVB.",
        ".BVVVVB..BVVVVB.",
        "..BBBB....BBBB..",
        "................",
        "....BBBBBBBB....",
        "..BBBBBBBBBBBB..",
        "..BBBBBBBBBBBB..",
        "..BBVBBBBBBVBB..",
        "..BBBVVVVVVBBB..",
        "...BBBBBBBBBB...",
        "....MMMMMMMM....",
        "................",
        "................",
    ],
    [
        "................",
        ".....BBBBBB.....",
        "....B......B....",
        ".....BBBBBB.....",
        "................",
        ".....BBBBBB.....",
        "...BBBBBBBBBB...",
        "..BVVVVVVVVVVB..",
        "..BVHHVVVVHHVB..",
        "..BVVVVVVVVVVB..",
        "..BBBBBBBBBBBB..",
        "..BBBBBBBBBBBB..",
        "...BBBBBBBBBB...",
        ".....MMMMMM.....",
        "................",
        "................",
    ],
];

const CREW_JOY: [&[(u8, u8)]; 19] = [
    &[(5, 7), (4, 8), (6, 8), (10, 7), (11, 8), (9, 8)],
    &[(5, 7), (4, 8), (6, 8), (10, 7), (11, 8), (9, 8)],
    &[(3, 5), (4, 5), (2, 6), (5, 6), (12, 5), (11, 5), (13, 6), (10, 6)],
    &[(3, 7), (4, 7), (2, 8), (5, 8), (12, 7), (11, 7), (13, 8), (10, 8)],
    &[(5, 7), (4, 8), (6, 8), (10, 7), (11, 8), (9, 8)],
    &[(5, 8), (4, 9), (6, 9), (10, 8), (11, 9), (9, 9)],
    &[(4, 7), (5, 7), (3, 8), (6, 8), (11, 7), (10, 7), (12, 8), (9, 8)],
    &[(4, 7), (3, 8), (5, 8), (11, 7), (12, 8), (10, 8)],
    &[(4, 7), (3, 8), (5, 8), (11, 7), (12, 8), (10, 8)],
    &[(4, 10), (5, 10), (3, 11), (6, 11), (11, 10), (10, 10), (12, 11), (9, 11)],
    &[(6, 7), (7, 7), (5, 8), (9, 7), (8, 7), (10, 8)],
    &[(5, 7), (4, 8), (6, 8), (10, 7), (11, 8), (9, 8)],
    &[(4, 6), (3, 7), (5, 7), (11, 6), (12, 7), (10, 7)],
    &[(6, 7), (5, 8), (7, 8), (9, 7), (10, 8), (8, 8)],
    &[(4, 7), (3, 8), (5, 8), (11, 7), (12, 8), (10, 8)],
    &[(3, 7), (4, 7), (2, 8), (5, 8), (12, 7), (11, 7), (13, 8), (10, 8)],
    &[(4, 7), (3, 8), (5, 8), (11, 7), (12, 8), (10, 8)],
    &[(3, 3), (4, 3), (2, 4), (5, 4), (12, 3), (11, 3), (13, 4), (10, 4)],
    &[(4, 8), (3, 9), (5, 9), (11, 8), (12, 9), (10, 9)],
];

const SIDES: [i32; 4] = [-1, 1, -16, 16];
const AROUND: [i32; 8] = [-1, 1, -16, 16, -17, -15, 15, 17];

struct LoosePart {
    cells: HashSet<usize>,
    has_glass: bool,
    lift: bool,
}

struct VisorFace {
    glass: HashSet<usize>,
    eyes: Vec<usize>,
    lowest_eyes: Vec<usize>,
    scan_row_y: usize,
    scan_xs: Vec<usize>,
    alert_eyes: Vec<usize>,
}

struct FaceMeta {
    index: u32,
    cells: Vec<(usize, FaceInk)>,
    grid: [Option<FaceInk>; 256],
    loose: Vec<LoosePart>,
    faces: Vec<VisorFace>,
    joy_keys: Vec<usize>,
    center_offset_y: f32,
}

fn flood(keys: impl IntoIterator<Item = usize>, reach: &[i32]) -> Vec<Vec<usize>> {
    let mut left: HashSet<usize> = keys.into_iter().collect();
    let mut groups = Vec::new();
    let mut ordered: Vec<usize> = left.iter().copied().collect();
    ordered.sort_unstable();
    for seed in ordered {
        if !left.remove(&seed) {
            continue;
        }
        let mut group = Vec::new();
        let mut stack = vec![seed];
        while let Some(k) = stack.pop() {
            group.push(k);
            let kx = (k & 15) as i32;
            for &d in reach {
                let n = k as i32 + d;
                if !(0..256).contains(&n) {
                    continue;
                }
                let nu = n as usize;
                let nx = (nu & 15) as i32;
                if (nx - kx).abs() < 2 && left.remove(&nu) {
                    stack.push(nu);
                }
            }
        }
        groups.push(group);
    }
    groups
}

fn build_meta(index: u32, is_roger: bool, is_spectre: bool, rows: &[&str; 16], joy: &[(u8, u8)]) -> FaceMeta {
    let mut grid = [None; 256];
    let mut cells = Vec::with_capacity(128);
    for (y, row) in rows.iter().enumerate() {
        for (x, ch) in row.bytes().enumerate() {
            let ink = match ch {
                b'B' => Some(FaceInk::B),
                b'M' => Some(FaceInk::M),
                b'H' => Some(FaceInk::H),
                b'V' => Some(FaceInk::V),
                _ => None,
            };
            if let Some(ink) = ink {
                let k = y * 16 + x;
                grid[k] = Some(ink);
                cells.push((k, ink));
            }
        }
    }

    let mut parts = flood(cells.iter().map(|&(k, _)| k), &AROUND);
    parts.sort_by_key(|a| std::cmp::Reverse(a.len()));
    let body: HashSet<usize> = parts.first().cloned().unwrap_or_default().into_iter().collect();
    let loose: Vec<LoosePart> = parts
        .into_iter()
        .skip(1)
        .map(|group| {
            let has_glass = group.iter().any(|&k| grid[k] == Some(FaceInk::V));
            let lift = !is_roger
                && group.iter().all(|&k| {
                    AROUND.iter().all(|&d| {
                        let up = k as i32 - 16 + d;
                        !(0..256).contains(&up) || !body.contains(&(up as usize))
                    })
                });
            LoosePart {
                cells: group.into_iter().collect(),
                has_glass,
                lift,
            }
        })
        .collect();

    let glass_keys = cells
        .iter()
        .filter_map(|&(k, ink)| matches!(ink, FaceInk::V | FaceInk::H).then_some(k));
    let glass_regions = flood(glass_keys, &SIDES);
    let joy_keys: Vec<usize> = joy
        .iter()
        .map(|&(x, y)| usize::from(y) * 16 + usize::from(x))
        .collect();
    let joy_set: HashSet<usize> = joy_keys.iter().copied().collect();

    let faces: Vec<VisorFace> = glass_regions
        .into_iter()
        .filter(|g| {
            g.iter().any(|&k| grid[k] == Some(FaceInk::V))
                && g.iter().any(|&k| grid[k] == Some(FaceInk::H))
                && g.iter().any(|k| joy_set.contains(k))
        })
        .map(|g| {
            let glass: HashSet<usize> = g.iter().copied().collect();
            // why: Spectre's lower grin shares the visor region and must stay fixed when eyes animate.
            let eyes: Vec<usize> = g
                .iter()
                .copied()
                .filter(|&k| grid[k] == Some(FaceInk::H) && !(is_spectre && (k >> 4) >= 9))
                .collect();
            let lowest_eyes: Vec<usize> = eyes
                .iter()
                .copied()
                .filter(|&k| !eyes.contains(&(k + 16)))
                .collect();
            let scan_row_y = eyes.iter().map(|&k| k >> 4).max().unwrap_or(0);
            let mut scan_xs: Vec<usize> = glass
                .iter()
                .copied()
                .filter(|&k| (k >> 4) == scan_row_y)
                .map(|k| k & 15)
                .collect();
            scan_xs.sort_unstable();
            let up: Vec<usize> = eyes
                .iter()
                .copied()
                .filter_map(|k| k.checked_sub(16))
                .filter(|k| glass.contains(k) && !eyes.contains(k))
                .collect();
            let mut alert_eyes = eyes.clone();
            if !up.is_empty() {
                alert_eyes.extend(up);
            } else {
                alert_eyes.extend(eyes.iter().map(|&k| k + 16));
            }
            VisorFace {
                glass,
                eyes,
                lowest_eyes,
                scan_row_y,
                scan_xs,
                alert_eyes,
            }
        })
        .collect();

    let top = cells.iter().map(|&(k, _)| k >> 4).min().unwrap_or(0);
    let bottom = cells.iter().map(|&(k, _)| (k >> 4) + 1).max().unwrap_or(16);
    let center_offset_y = (top + bottom) as f32 * 0.5 - 8.0;

    FaceMeta {
        index,
        cells,
        grid,
        loose,
        faces,
        joy_keys,
        center_offset_y,
    }
}

static ROGER_META: LazyLock<FaceMeta> =
    LazyLock::new(|| build_meta(0, true, false, &ROGER_ORBIT_ROWS, ROGER_JOY));

static CREW_META: LazyLock<Vec<FaceMeta>> = LazyLock::new(|| {
    CREW_ROWS
        .iter()
        .enumerate()
        .map(|(i, rows)| build_meta(i as u32 + 1, false, i == 12, rows, CREW_JOY[i]))
        .collect()
});

fn mix_color(a: Color, b: Color, k: f32) -> Color {
    let t = k.clamp(0.0, 1.0);
    Color::rgba(
        a.r + (b.r - a.r) * t,
        a.g + (b.g - a.g) * t,
        a.b + (b.b - a.b) * t,
        a.a + (b.a - a.a) * t,
    )
}

pub fn resolve_robot_inks(palette: RobotPalette, state: RobotFaceState, calm: bool) -> RobotPalette {
    let mut b = palette.b;
    let mut m = palette.m;
    let mut h = palette.h;
    let v = palette.v;
    let gray = rgb8(0x5c, 0x61, 0x6b);
    match state {
        RobotFaceState::Asleep => {
            b = mix_color(b, gray, 0.62);
            m = mix_color(m, gray, 0.62);
            h = mix_color(h, gray, 0.62);
        }
        RobotFaceState::Failed => {
            b = mix_color(b, rgb8(0x33, 0x33, 0x38), 0.50);
            m = mix_color(m, rgb8(0x26, 0x26, 0x2b), 0.40);
            h = rgb8(0xff, 0x52, 0x4d);
        }
        _ if calm => {
            b = mix_color(b, gray, 0.28);
            m = mix_color(m, gray, 0.28);
            h = mix_color(h, gray, 0.28);
        }
        _ => {}
    }
    RobotPalette { b, m, h, v }
}

fn effective_tick(meta: &FaceMeta, state: RobotFaceState, tick: u32, reduced: bool) -> u32 {
    if reduced {
        return match state {
            RobotFaceState::Working => ROBOT_WORKING_BEAT / 4,
            RobotFaceState::RogerThat => 6,
            RobotFaceState::Starting => ROBOT_STARTING_STEPS,
            _ => 0,
        };
    }
    match state {
        RobotFaceState::Working | RobotFaceState::RogerThat | RobotFaceState::Starting => tick,
        _ => tick.saturating_add(meta.index * 3),
    }
}

fn sweep_progress(t: u32) -> f32 {
    let half = ROBOT_WORKING_BEAT / 2;
    let step = t % ROBOT_WORKING_BEAT;
    let dist = if step > half {
        ROBOT_WORKING_BEAT - step
    } else {
        step
    };
    dist as f32 / half as f32
}

#[allow(clippy::too_many_arguments)]
pub fn emit_orbit_roger(
    out: &mut Vec<QuadInstance>,
    clip_rect: [f32; 4],
    origin_x: f32,
    origin_y: f32,
    size: f32,
    state: RobotFaceState,
    tick: u32,
    reduced: bool,
    alpha: f32,
) {
    emit_roger_sprite(
        out, clip_rect, origin_x, origin_y, size, state, tick, false, reduced, alpha,
    );
}

#[allow(clippy::too_many_arguments)]
pub fn emit_roger_sprite(
    out: &mut Vec<QuadInstance>,
    clip_rect: [f32; 4],
    origin_x: f32,
    origin_y: f32,
    size: f32,
    state: RobotFaceState,
    tick: u32,
    centered: bool,
    reduced: bool,
    alpha: f32,
) {
    emit_meta_sprite(
        out,
        clip_rect,
        origin_x,
        origin_y,
        size,
        &ROGER_META,
        ROGER_FACE_PALETTE,
        state,
        tick,
        false,
        centered,
        reduced,
        None,
        alpha,
    );
}

#[allow(clippy::too_many_arguments)]
pub fn emit_orbit_crew_bot(
    out: &mut Vec<QuadInstance>,
    clip_rect: [f32; 4],
    origin_x: f32,
    origin_y: f32,
    size: f32,
    bot_idx: u8,
    palette_idx: u8,
    state: RobotFaceState,
    tick: u32,
    calm: bool,
    reduced: bool,
    build_step: Option<u8>,
    alpha: f32,
) {
    let meta = &CREW_META[usize::from(bot_idx) % CREW_META.len()];
    let pal = crew_face_palette(palette_idx);
    emit_meta_sprite(
        out,
        clip_rect,
        origin_x,
        origin_y,
        size,
        meta,
        pal,
        state,
        tick,
        calm,
        false,
        reduced,
        build_step,
        alpha,
    );
}

#[allow(clippy::too_many_arguments)]
pub fn emit_crew_sprite(
    out: &mut Vec<QuadInstance>,
    clip_rect: [f32; 4],
    origin_x: f32,
    origin_y: f32,
    size: f32,
    bot_idx: u8,
    palette_idx: u8,
    state: RobotFaceState,
    tick: u32,
    calm: bool,
    centered: bool,
    reduced: bool,
    alpha: f32,
) {
    let meta = &CREW_META[usize::from(bot_idx) % CREW_META.len()];
    let pal = crew_face_palette(palette_idx);
    emit_meta_sprite(
        out,
        clip_rect,
        origin_x,
        origin_y,
        size,
        meta,
        pal,
        state,
        tick,
        calm,
        centered,
        reduced,
        None,
        alpha,
    );
}

#[allow(clippy::too_many_arguments)]
fn emit_meta_sprite(
    out: &mut Vec<QuadInstance>,
    clip_rect: [f32; 4],
    origin_x: f32,
    origin_y: f32,
    size: f32,
    meta: &FaceMeta,
    palette: RobotPalette,
    state: RobotFaceState,
    tick: u32,
    calm: bool,
    centered: bool,
    reduced: bool,
    build_step: Option<u8>,
    alpha: f32,
) {
    if size <= 0.0 || alpha <= 0.001 {
        return;
    }
    let inks = resolve_robot_inks(palette, state, calm);
    let t = effective_tick(meta, state, tick, reduced);
    let mut cells = meta.grid;

    for face in &meta.faces {
        let mut show = |keys: &[usize]| {
            for &k in &face.eyes {
                cells[k] = Some(FaceInk::V);
            }
            for &k in keys {
                if face.glass.contains(&k) {
                    cells[k] = Some(FaceInk::H);
                }
            }
        };
        match state {
            RobotFaceState::RogerThat => {
                let step = (t as usize).min(ROGER_NOD_STEPS.len() - 1);
                if ROGER_NOD_STEPS[step] != 0 {
                    show(&face.lowest_eyes);
                } else if step > 5 {
                    show(&meta.joy_keys);
                } else {
                    show(&face.eyes);
                }
            }
            RobotFaceState::Working => {
                let width = if face.scan_xs.len() > 6 { 3 } else { 2 };
                let span = face.scan_xs.len().saturating_sub(width);
                let from = (sweep_progress(t) * span as f32).round() as usize;
                let end = (from + width).min(face.scan_xs.len());
                let mut buf = [0usize; 3];
                let mut len = 0usize;
                for &x in &face.scan_xs[from..end] {
                    buf[len] = face.scan_row_y * 16 + x;
                    len += 1;
                }
                show(&buf[..len]);
            }
            RobotFaceState::NeedsYou if t % NEEDS_YOU_PERIOD < (NEEDS_YOU_PERIOD * 2) / 3 => {
                show(&face.alert_eyes);
            }
            RobotFaceState::Done => {
                show(&meta.joy_keys);
            }
            RobotFaceState::Asleep => {
                for &k in &face.eyes {
                    cells[k] = Some(FaceInk::V);
                }
                for &k in &face.lowest_eyes {
                    cells[k] = Some(FaceInk::M);
                }
            }
            RobotFaceState::Failed
                if !reduced && t % FAILED_BLINK_PERIOD > FAILED_BLINK_PERIOD - 3 =>
            {
                show(&[]);
            }
            RobotFaceState::Idle | RobotFaceState::Review
                if !reduced && t % IDLE_BLINK_PERIOD == IDLE_BLINK_PERIOD - 1 =>
            {
                let tall_eyes = face.eyes.iter().any(|&k| face.eyes.contains(&(k + 16)));
                if tall_eyes {
                    show(&face.lowest_eyes);
                } else {
                    show(&[]);
                }
            }
            _ => {}
        }
    }

    let built: i32 = if state == RobotFaceState::Starting {
        match build_step {
            Some(step) => i32::from(step),
            None if reduced => 99,
            None => (t % ROBOT_STARTING_STEPS) as i32,
        }
    } else {
        99
    };
    let nod_dy = if state == RobotFaceState::RogerThat && !reduced {
        ROGER_NOD_STEPS[(t as usize).min(ROGER_NOD_STEPS.len() - 1)]
    } else {
        0
    };

    let mut out_rows: [[Option<FaceInk>; 16]; 18] = [[None; 16]; 18];
    let mut row_used = [false; 18];
    for &(k, _) in &meta.cells {
        let Some(base_ink) = cells[k] else {
            continue;
        };
        let x = k & 15;
        let y = (k >> 4) as i32;
        let part = meta.loose.iter().find(|l| l.cells.contains(&k));
        let mut dy = if part.is_some() { 0 } else { nod_dy };
        let mut ink = base_ink;

        if let Some(p) = part {
            if p.lift && !reduced {
                if matches!(state, RobotFaceState::Idle | RobotFaceState::Review)
                    && t % IDLE_LIFT_PERIOD >= IDLE_LIFT_PERIOD / 2
                {
                    dy -= 1;
                }
                if state == RobotFaceState::Working
                    && t % ROBOT_WORKING_BEAT < ROBOT_WORKING_BEAT / 2
                {
                    dy -= 1;
                }
                if state == RobotFaceState::NeedsYou
                    && t % NEEDS_YOU_PERIOD < (NEEDS_YOU_PERIOD * 2) / 3
                {
                    dy -= 1;
                }
            }
            if !p.has_glass
                && !reduced
                && state == RobotFaceState::Working
                && base_ink == FaceInk::B
                && t % ROBOT_WORKING_BEAT < ROBOT_WORKING_BEAT / 2
            {
                ink = FaceInk::H;
            }
        }

        let cutoff = 15 - built;
        let (target_y, final_ink) = if y == cutoff {
            (y, Some(FaceInk::H))
        } else if y < cutoff {
            let is_edge = SIDES.iter().any(|&d| {
                let n = k as i32 + d;
                !(0..256).contains(&n) || meta.grid[n as usize].is_none()
            });
            (y, is_edge.then_some(FaceInk::M))
        } else {
            (y + dy, Some(ink))
        };
        if let Some(final_ink) = final_ink {
            let slot = target_y + 1;
            if (0..18).contains(&slot) {
                let idx = slot as usize;
                out_rows[idx][x] = Some(final_ink);
                row_used[idx] = true;
            }
        }
    }

    let color_of = |ink: FaceInk| -> [f32; 4] {
        let c = match ink {
            FaceInk::B => inks.b,
            FaceInk::M => inks.m,
            FaceInk::H => inks.h,
            FaceInk::V => inks.v,
        };
        [c.r, c.g, c.b, c.a * alpha]
    };

    let y_shift = if centered { -meta.center_offset_y } else { 0.0 };
    for (idx, row) in out_rows.iter().enumerate() {
        if !row_used[idx] {
            continue;
        }
        let y = idx as i32 - 1;
        let y0 = origin_y + ((y as f32 + y_shift) * size / 16.0).round();
        let y1 = origin_y + (((y + 1) as f32 + y_shift) * size / 16.0).round();
        let h = y1 - y0;
        if h <= 0.0 {
            continue;
        }
        let mut x = 0usize;
        while x < 16 {
            let Some(ink) = row[x] else {
                x += 1;
                continue;
            };
            let start = x;
            x += 1;
            while x < 16 && row[x] == Some(ink) {
                x += 1;
            }
            let x0 = origin_x + (start as f32 * size / 16.0).round();
            let x1 = origin_x + (x as f32 * size / 16.0).round();
            let w = x1 - x0;
            if w > 0.0 {
                out.push(QuadInstance {
                    bounds: [x0, y0, w, h],
                    clip_rect,
                    corner_radii: [0.0; 4],
                    bg_color: color_of(ink),
                    border_color: [0.0; 4],
                    params: [0.0, 0.0, 4.0, 0.0],
                    uv_rect: [0.0; 4],
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roger_that_nod_shifts_body_while_keeping_antenna_fixed_and_smiles() {
        let clip = [0.0, 0.0, 200.0, 200.0];
        let mut rest = Vec::new();
        emit_orbit_roger(&mut rest, clip, 0.0, 0.0, 80.0, RobotFaceState::Idle, 0, true, 1.0);
        let mut dip = Vec::new();
        emit_orbit_roger(&mut dip, clip, 0.0, 0.0, 80.0, RobotFaceState::RogerThat, 1, false, 1.0);
        let mut smile = Vec::new();
        emit_orbit_roger(&mut smile, clip, 0.0, 0.0, 80.0, RobotFaceState::RogerThat, 8, false, 1.0);

        assert!(!rest.is_empty());
        assert!(!dip.is_empty());
        assert!(!smile.is_empty());

        let rest_top_y = rest.iter().map(|q| q.bounds[1]).fold(f32::INFINITY, f32::min);
        let dip_top_y = dip.iter().map(|q| q.bounds[1]).fold(f32::INFINITY, f32::min);
        assert_eq!(rest_top_y, dip_top_y);

        let rest_bot_y = rest.iter().map(|q| q.bounds[1] + q.bounds[3]).fold(0.0_f32, f32::max);
        let dip_bot_y = dip.iter().map(|q| q.bounds[1] + q.bounds[3]).fold(0.0_f32, f32::max);
        assert!(dip_bot_y > rest_bot_y);

        let rest_bounds: Vec<[f32; 4]> = rest.iter().map(|q| q.bounds).collect();
        let smile_bounds: Vec<[f32; 4]> = smile.iter().map(|q| q.bounds).collect();
        assert_ne!(rest_bounds, smile_bounds);
    }

    #[test]
    fn starting_scanline_builds_from_bottom_and_all_crew_render() {
        let clip = [0.0, 0.0, 200.0, 200.0];
        let mut early = Vec::new();
        emit_orbit_crew_bot(
            &mut early,
            clip,
            0.0,
            0.0,
            48.0,
            0,
            0,
            RobotFaceState::Starting,
            0,
            false,
            false,
            Some(2),
            1.0,
        );
        let mut done = Vec::new();
        emit_orbit_crew_bot(
            &mut done,
            clip,
            0.0,
            0.0,
            48.0,
            0,
            0,
            RobotFaceState::Starting,
            0,
            false,
            false,
            Some(16),
            1.0,
        );
        assert!(!early.is_empty());
        assert_ne!(early.len(), done.len());

        for bot_idx in 0..CREW_ROWS.len() as u8 {
            let mut quads = Vec::new();
            emit_orbit_crew_bot(
                &mut quads,
                clip,
                0.0,
                0.0,
                48.0,
                bot_idx,
                bot_idx,
                RobotFaceState::Working,
                3,
                false,
                false,
                None,
                1.0,
            );
            assert!(!quads.is_empty(), "crew bot {bot_idx} produced no quads");
        }
    }
}
