use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CrewBot {
    Envoy,
    Vanguard,
    Nova,
    Sentinel,
    Orbit,
    Spark,
    Forge,
    Astro,
    Cipher,
    Prism,
    Bolt,
    Atlas,
    Spectre,
    Echo,
    Pixel,
    Titan,
    Gizmo,
    Flux,
    Zenith,
}

impl CrewBot {
    pub const ORDER: [Self; 19] = [
        Self::Envoy,
        Self::Vanguard,
        Self::Nova,
        Self::Sentinel,
        Self::Orbit,
        Self::Spark,
        Self::Forge,
        Self::Astro,
        Self::Cipher,
        Self::Prism,
        Self::Bolt,
        Self::Atlas,
        Self::Spectre,
        Self::Echo,
        Self::Pixel,
        Self::Titan,
        Self::Gizmo,
        Self::Flux,
        Self::Zenith,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Self::Envoy => "envoy",
            Self::Vanguard => "vanguard",
            Self::Nova => "nova",
            Self::Sentinel => "sentinel",
            Self::Orbit => "orbit",
            Self::Spark => "spark",
            Self::Forge => "forge",
            Self::Astro => "astro",
            Self::Cipher => "cipher",
            Self::Prism => "prism",
            Self::Bolt => "bolt",
            Self::Atlas => "atlas",
            Self::Spectre => "spectre",
            Self::Echo => "echo",
            Self::Pixel => "pixel",
            Self::Titan => "titan",
            Self::Gizmo => "gizmo",
            Self::Flux => "flux",
            Self::Zenith => "zenith",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ORDER.into_iter().find(|bot| bot.id() == id)
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Envoy => "Envoy",
            Self::Vanguard => "Vanguard",
            Self::Nova => "Nova",
            Self::Sentinel => "Sentinel",
            Self::Orbit => "Orbit",
            Self::Spark => "Spark",
            Self::Forge => "Forge",
            Self::Astro => "Astro",
            Self::Cipher => "Cipher",
            Self::Prism => "Prism",
            Self::Bolt => "Bolt",
            Self::Atlas => "Atlas",
            Self::Spectre => "Spectre",
            Self::Echo => "Echo",
            Self::Pixel => "Pixel",
            Self::Titan => "Titan",
            Self::Gizmo => "Gizmo",
            Self::Flux => "Flux",
            Self::Zenith => "Zenith",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PaletteColors {
    pub body: &'static str,
    pub shade: &'static str,
    pub highlight: &'static str,
    pub visor: &'static str,
    pub accent: &'static str,
}

const fn palette(
    body: &'static str,
    shade: &'static str,
    highlight: &'static str,
    accent: &'static str,
) -> PaletteColors {
    PaletteColors {
        body,
        shade,
        highlight,
        visor: "#151619",
        accent,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CrewPalette {
    Emerald,
    Indigo,
    Cyan,
    Tangerine,
    Violet,
    Rose,
    Teal,
    Sky,
    Lime,
    Coral,
}

impl CrewPalette {
    pub const ORDER: [Self; 10] = [
        Self::Emerald,
        Self::Indigo,
        Self::Cyan,
        Self::Tangerine,
        Self::Violet,
        Self::Rose,
        Self::Teal,
        Self::Sky,
        Self::Lime,
        Self::Coral,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Self::Emerald => "emerald",
            Self::Indigo => "indigo",
            Self::Cyan => "cyan",
            Self::Tangerine => "tangerine",
            Self::Violet => "violet",
            Self::Rose => "rose",
            Self::Teal => "teal",
            Self::Sky => "sky",
            Self::Lime => "lime",
            Self::Coral => "coral",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ORDER.into_iter().find(|palette| palette.id() == id)
    }

    pub fn from_accent(accent: &str) -> Option<Self> {
        Self::ORDER
            .into_iter()
            .find(|palette| palette.colors().accent.eq_ignore_ascii_case(accent))
    }

    pub const fn colors(self) -> PaletteColors {
        match self {
            Self::Emerald => palette("#3fb950", "#267a34", "#a7f3b5", "#3fb950"),
            Self::Indigo => palette("#7f8af2", "#515bc4", "#cfd4ff", "#8c95ee"),
            Self::Cyan => palette("#22d3ee", "#0e8ea3", "#b4f5ff", "#22d3ee"),
            Self::Tangerine => palette("#fb923c", "#bc5c15", "#fed7aa", "#fb923c"),
            Self::Violet => palette("#a78bfa", "#6f4ec9", "#e4d8ff", "#a78bfa"),
            Self::Rose => palette("#f472b6", "#b53f7d", "#fbcfe8", "#f472b6"),
            Self::Teal => palette("#2dd4bf", "#0f8c7d", "#b5f5ec", "#2dd4bf"),
            Self::Sky => palette("#60a5fa", "#2c68b8", "#cce3ff", "#60a5fa"),
            Self::Lime => palette("#a3e635", "#629416", "#e0f9b5", "#a3e635"),
            Self::Coral => palette("#f87171", "#b83c3c", "#fecaca", "#f87171"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct CrewIdentity {
    pub bot: CrewBot,
    pub palette: CrewPalette,
}

impl CrewIdentity {
    pub fn accent(self) -> &'static str {
        self.palette.colors().accent
    }
}

pub type CrewIdentities = HashMap<String, CrewIdentity>;

/// why: FNV-1a over UTF-16 units, so a thread gets the same robot as in the TypeScript app.
fn hash_string(prefix: &str, id: &str) -> u32 {
    prefix
        .encode_utf16()
        .chain(id.encode_utf16())
        .fold(2_166_136_261, |hash, unit| {
            (hash ^ u32::from(unit)).wrapping_mul(16_777_619)
        })
}

fn pick_unused<T: Copy + Eq + std::hash::Hash>(options: &[T], used: &HashSet<T>, hash: u32) -> T {
    let start = hash as usize % options.len();
    (0..options.len())
        .map(|step| options[(start + step) % options.len()])
        .find(|option| !used.contains(option))
        .unwrap_or(options[start])
}

/// why: identities in `previous` are kept so running bots never reshuffle when siblings spawn or retire.
pub fn resolve_crew_identities(task_ids: &[&str], previous: &CrewIdentities) -> CrewIdentities {
    let mut identities: CrewIdentities = task_ids
        .iter()
        .filter_map(|id| Some((id.to_string(), *previous.get(*id)?)))
        .collect();
    let mut used_bots: HashSet<_> = identities.values().map(|identity| identity.bot).collect();
    let mut used_palettes: HashSet<_> = identities
        .values()
        .map(|identity| identity.palette)
        .collect();
    for id in task_ids {
        if identities.contains_key(*id) {
            continue;
        }
        let bot = pick_unused(&CrewBot::ORDER, &used_bots, hash_string("crew-bot:", id));
        let palette = pick_unused(
            &CrewPalette::ORDER,
            &used_palettes,
            hash_string("crew-palette:", id),
        );
        used_bots.insert(bot);
        used_palettes.insert(palette);
        identities.insert(id.to_string(), CrewIdentity { bot, palette });
    }
    identities
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bots_and_palettes_are_found_by_id() {
        for bot in CrewBot::ORDER {
            assert_eq!(CrewBot::from_id(bot.id()), Some(bot));
            assert_eq!(bot.name().to_lowercase(), bot.id());
        }
        for palette in CrewPalette::ORDER {
            assert_eq!(CrewPalette::from_id(palette.id()), Some(palette));
            let accent = palette.colors().accent.to_uppercase();
            assert_eq!(CrewPalette::from_accent(&accent), Some(palette));
        }
        assert_eq!(CrewBot::from_id("roger"), None);
    }

    fn resolve(ids: &[&str]) -> CrewIdentities {
        resolve_crew_identities(ids, &CrewIdentities::new())
    }

    #[test]
    fn assigns_the_same_distinct_robots_as_the_typescript_app() {
        use CrewBot::*;
        use CrewPalette::*;
        let ids = ["t1", "t2", "t3", "t4", "t5", "t6"];
        let identities = resolve(&ids);
        assert_eq!(
            ids.map(|id| (identities[id].bot, identities[id].palette)),
            [
                (Bolt, Indigo),
                (Titan, Emerald),
                (Astro, Coral),
                (Spark, Lime),
                (Gizmo, Sky),
                (Nova, Teal),
            ]
        );
        let multibyte = resolve(&["otask_é😀"])["otask_é😀"];
        assert_eq!((multibyte.bot, multibyte.palette), (Astro, Tangerine));
    }

    #[test]
    fn keeps_identities_when_threads_spawn_or_finish() {
        let initial = resolve(&["task-a", "task-b"]);
        let spawned = resolve_crew_identities(&["task-a", "task-b", "task-c"], &initial);
        assert_eq!(spawned["task-a"], initial["task-a"]);
        assert_eq!(spawned["task-b"], initial["task-b"]);
        assert_ne!(spawned["task-c"].bot, initial["task-a"].bot);
        assert_ne!(spawned["task-c"].bot, initial["task-b"].bot);

        let retired = resolve_crew_identities(&["task-b", "task-c"], &spawned);
        assert_eq!(retired["task-b"], spawned["task-b"]);
        assert_eq!(retired["task-c"], spawned["task-c"]);
        assert!(!retired.contains_key("task-a"));
    }

    #[test]
    fn handles_more_threads_than_there_are_bots_and_palettes() {
        let ids: Vec<String> = (0..25).map(|index| format!("task-{index}")).collect();
        let identities = resolve(&ids.iter().map(String::as_str).collect::<Vec<_>>());
        assert_eq!(identities.len(), 25);
        let bots: HashSet<_> = identities.values().map(|identity| identity.bot).collect();
        assert_eq!(bots.len(), CrewBot::ORDER.len());
        for identity in identities.values() {
            let hex = identity.accent().strip_prefix('#').unwrap();
            assert!(hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit()));
        }
    }
}
