pub const VIEW_MODE_STORAGE_KEY: &str = "roger.repoNetworkViewMode";
pub const ORBIT_STYLE_STORAGE_KEY: &str = "roger.orbitStyle";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum OrbitStyle {
    #[default]
    Classic,
    Planets,
    PlanetsLight,
}

impl OrbitStyle {
    pub const ALL: [Self; 3] = [Self::Classic, Self::Planets, Self::PlanetsLight];

    pub fn label(self) -> &'static str {
        match self {
            Self::Classic => "Classic Orbit",
            Self::Planets => "2.5D Orbit",
            Self::PlanetsLight => "2.5D Light",
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            Self::Classic => "Roger with the working crew around him",
            Self::Planets => "Your repos as planets, with every thread",
            Self::PlanetsLight => "Smaller and calmer, only what needs you",
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Classic => "orbit",
            Self::Planets => "orbit25",
            Self::PlanetsLight => "orbit25light",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|style| style.as_str() == raw)
    }

    /// Style to restore from a stored view mode.
    pub fn from_stored(stored: Option<&str>) -> Self {
        stored.and_then(Self::parse).unwrap_or_default()
    }
}

/// The user's canvas setting, `orchestrator_canvas_mode`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum CanvasMode {
    #[default]
    Network,
    Orbit(OrbitStyle),
}

impl CanvasMode {
    pub fn from_setting(raw: &str) -> Self {
        OrbitStyle::parse(raw).map_or(Self::Network, Self::Orbit)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ViewMode {
    #[default]
    Board,
    Graph,
    Orbit(OrbitStyle),
}

impl ViewMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Board => "board",
            Self::Graph => "graph",
            Self::Orbit(style) => style.as_str(),
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "board" => Some(Self::Board),
            "graph" => Some(Self::Graph),
            raw => OrbitStyle::parse(raw).map(Self::Orbit),
        }
    }

    pub fn is_orbit(self) -> bool {
        matches!(self, Self::Orbit(_))
    }

    pub fn is_planets(self) -> bool {
        matches!(
            self,
            Self::Orbit(OrbitStyle::Planets | OrbitStyle::PlanetsLight)
        )
    }

    /// The last mode the user picked, else the canvas setting.
    pub fn initial(stored: Option<&str>, setting: CanvasMode) -> Self {
        stored
            .and_then(Self::parse)
            .unwrap_or_else(|| Self::Board.for_setting(setting))
    }

    /// Mode after the canvas setting changes; the network setting keeps an open board or graph.
    pub fn for_setting(self, setting: CanvasMode) -> Self {
        match setting {
            CanvasMode::Orbit(style) => Self::Orbit(style),
            CanvasMode::Network if self.is_orbit() => Self::Board,
            CanvasMode::Network => self,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GraphLod {
    Overview,
    Mid,
    Detail,
}

pub const LOD_OVERVIEW_THRESHOLD: f32 = 0.55;
pub const LOD_DETAIL_THRESHOLD: f32 = 1.15;
pub const LOD_HYSTERESIS: f32 = 0.03;

/// Level of detail for a zoom scale. `previous` adds hysteresis, so pinching across a boundary
/// does not flicker.
pub fn graph_lod(scale: f32, previous: Option<GraphLod>) -> GraphLod {
    let overview_below = match previous {
        Some(GraphLod::Overview) => LOD_OVERVIEW_THRESHOLD + LOD_HYSTERESIS,
        _ => LOD_OVERVIEW_THRESHOLD,
    };
    let detail_from = match previous {
        Some(GraphLod::Detail) => LOD_DETAIL_THRESHOLD - LOD_HYSTERESIS,
        _ => LOD_DETAIL_THRESHOLD,
    };
    if scale < overview_below {
        GraphLod::Overview
    } else if scale >= detail_from {
        GraphLod::Detail
    } else {
        GraphLod::Mid
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_canvas_setting_picks_the_view_and_keeps_board_or_graph() {
        let planets = ViewMode::Orbit(OrbitStyle::Planets);
        let network = CanvasMode::Network;
        assert_eq!(
            ViewMode::Graph.for_setting(CanvasMode::Orbit(OrbitStyle::Planets)),
            planets
        );
        assert_eq!(
            planets.for_setting(CanvasMode::Orbit(OrbitStyle::Classic)),
            ViewMode::Orbit(OrbitStyle::Classic)
        );
        assert_eq!(planets.for_setting(network), ViewMode::Board);
        assert_eq!(ViewMode::Graph.for_setting(network), ViewMode::Graph);
        assert_eq!(
            ViewMode::Orbit(OrbitStyle::PlanetsLight).for_setting(network),
            ViewMode::Board
        );
        assert_eq!(
            CanvasMode::from_setting("orbit25"),
            CanvasMode::Orbit(OrbitStyle::Planets)
        );
        assert_eq!(
            CanvasMode::from_setting("orbit25light"),
            CanvasMode::Orbit(OrbitStyle::PlanetsLight)
        );
        assert_eq!(CanvasMode::from_setting("something-else"), network);
        assert!(planets.is_orbit() && planets.is_planets());
        assert!(!ViewMode::Graph.is_orbit());
    }

    #[test]
    fn the_initial_mode_prefers_what_was_stored() {
        let network = CanvasMode::Network;
        assert_eq!(ViewMode::initial(None, network), ViewMode::Board);
        for mode in [
            ViewMode::Board,
            ViewMode::Graph,
            ViewMode::Orbit(OrbitStyle::Classic),
            ViewMode::Orbit(OrbitStyle::Planets),
        ] {
            assert_eq!(ViewMode::initial(Some(mode.as_str()), network), mode);
        }
        assert_eq!(
            ViewMode::initial(None, CanvasMode::Orbit(OrbitStyle::Planets)),
            ViewMode::Orbit(OrbitStyle::Planets)
        );
        assert_eq!(
            ViewMode::initial(Some("unexpected-value"), network),
            ViewMode::Board
        );
        assert_eq!(OrbitStyle::from_stored(None), OrbitStyle::Classic);
        assert_eq!(
            OrbitStyle::from_stored(Some("orbit25light")),
            OrbitStyle::PlanetsLight
        );
        assert_eq!(OrbitStyle::from_stored(Some("graph")), OrbitStyle::Classic);
    }

    #[test]
    fn lod_maps_tiers_with_hysteresis_across_boundaries() {
        use GraphLod::*;
        let (overview, detail, slack) =
            (LOD_OVERVIEW_THRESHOLD, LOD_DETAIL_THRESHOLD, LOD_HYSTERESIS);
        for (scale, previous, expected) in [
            (0.2, None, Overview),
            (overview - 0.01, None, Overview),
            (overview, None, Mid),
            (0.85, None, Mid),
            (detail - 0.01, None, Mid),
            (detail, None, Detail),
            (1.6, None, Detail),
            (overview + 0.01, Some(Overview), Overview),
            (overview + slack - 0.001, Some(Overview), Overview),
            (overview + slack, Some(Overview), Mid),
            (1.5, Some(Overview), Detail),
            (detail - 0.01, Some(Detail), Detail),
            (detail - slack, Some(Detail), Detail),
            (detail - slack - 0.001, Some(Detail), Mid),
            (0.3, Some(Detail), Overview),
            (overview - 0.001, Some(Mid), Overview),
            (detail, Some(Mid), Detail),
        ] {
            assert_eq!(graph_lod(scale, previous), expected, "{scale} {previous:?}");
        }
    }
}
