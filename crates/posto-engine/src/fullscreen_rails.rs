//! The fullscreen editor's side panels (`App.css`, `.fullscreen-sidebar-rail`):
//! files float over the editor's left edge and media over its right, and
//! narrow windows only show them on demand.

/// Below this width the gaps beside the editor's column can't hold a panel,
/// so the "Show sidebars" button goes and each panel only shows from its
/// edge (`max-width: 79.99rem`).
pub const COMPACT_WIDTH: f32 = 1280.;
/// Below this the window is narrower than the editor's 760px column, and the
/// edges give half their width back to it (`max-width: 47.5rem`).
pub const NARROW_WIDTH: f32 = 760.;
/// Where the panels sit, beside the editor's 760px column.
const COLUMN: f32 = 760.;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RailSide {
    /// Files, on the left.
    Files,
    /// The media library, on the right.
    Media,
}

/// How one edge looks for the window's width and what's going on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RailLayout {
    /// The edge isn't there at all.
    pub hidden: bool,
    /// The panel is out.
    pub shown: bool,
    /// The panel takes the whole area below the header, without its frame.
    pub fills: bool,
    /// Width of the edge that reveals the panel while it's in.
    pub edge: f32,
    /// Width of the floating panel.
    pub panel: f32,
}

/// Whether the header shows "Show sidebars".
pub fn sidebars_toggle_shown(width: f32) -> bool {
    width >= COMPACT_WIDTH
}

/// `toggled` is the "Show sidebars" setting, `revealed` whether the pointer
/// or the keyboard is in the edge, `no_file` whether nothing is open.
pub fn rail_layout(
    width: f32,
    side: RailSide,
    toggled: bool,
    revealed: bool,
    no_file: bool,
) -> RailLayout {
    let compact = width < COMPACT_WIDTH;
    // With nothing open, files are the way to a file, so they stay.
    let pinned = no_file && side == RailSide::Files;
    RailLayout {
        hidden: compact && no_file && side == RailSide::Media,
        shown: pinned || revealed || (toggled && !compact),
        fills: compact && pinned,
        edge: if width <= NARROW_WIDTH { 50. } else { 100. },
        panel: ((width - COLUMN) / 2. - 24.).clamp(236., 320.),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wide_windows_show_panels_while_toggled_on() {
        let files = |toggled, revealed, no_file| {
            rail_layout(1440., RailSide::Files, toggled, revealed, no_file)
        };
        assert!(sidebars_toggle_shown(1440.));
        assert!(files(true, false, false).shown);
        assert!(!files(false, false, false).shown);
        assert!(files(false, true, false).shown);
        // With nothing open the files panel stays, in its frame.
        let pinned = files(false, false, true);
        assert!(pinned.shown && !pinned.fills);
        assert_eq!(pinned.edge, 100.);
        assert_eq!(pinned.panel, 316.);
        assert!(!rail_layout(1440., RailSide::Media, false, false, true).hidden);
    }

    #[test]
    fn compact_windows_show_panels_only_from_their_edge() {
        assert!(!sidebars_toggle_shown(1279.));
        let media =
            |toggled, revealed| rail_layout(1279., RailSide::Media, toggled, revealed, false);
        assert!(!media(true, false).shown);
        assert!(media(true, true).shown);
        assert_eq!(media(false, false).panel, 236.);
        // Nothing open: files take the whole area and media goes.
        let files = rail_layout(1000., RailSide::Files, false, false, true);
        assert!(files.shown && files.fills);
        assert!(rail_layout(1000., RailSide::Media, true, true, true).hidden);
    }

    #[test]
    fn narrow_windows_have_thinner_edges() {
        assert_eq!(
            rail_layout(760., RailSide::Files, false, false, false).edge,
            50.
        );
        assert_eq!(
            rail_layout(761., RailSide::Files, false, false, false).edge,
            100.
        );
    }
}
