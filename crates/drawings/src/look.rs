//! Where a mark's look comes from. A factory-look mark ([`Drawing::look`]
//! `Theme`) wears its tool's factory ink for its pane's ground, re-dressed
//! when the theme or canvas moves or it arrives from elsewhere: a pure
//! function of tool and palette, never the saved defaults. An edit of its look
//! makes it `Explicit`, and nothing repaints it again.

use quantick_appearance::{Inheritance, PaneCanvas, ResolvedTheme};

use crate::defaults::palette_on;
use crate::{Drawing, Drawings, PresetHost, ToolCatalog};

/// The palette a pane's factory-look marks were last dressed from, and the
/// theme revision it was read at; see [`Drawings::follow_ground`].
#[derive(Debug, Clone)]
pub(crate) struct GroundInk {
    theme: u64,
    palette: Option<ResolvedTheme>,
}

impl<T> Drawing<T> {
    /// Whether it keeps the factory look rather than a saved or edited one.
    #[must_use]
    pub fn follows_ground(&self) -> bool {
        self.look == Inheritance::Theme
    }

    /// Whether `other` looks the same: style and the payload's preset look. A
    /// note's words are content, not look.
    fn same_look(&self, other: &Self) -> bool {
        self.style == other.style && self.payload.same_look(other.payload.as_ref())
    }

    /// Make the look the trader's, for good, when this edit of `before` changed it.
    pub(crate) fn own_look_edit(&mut self, before: &Self) {
        if before.look == Inheritance::Explicit || !self.same_look(before) {
            self.look = Inheritance::Explicit;
        }
    }
}

impl<T> Drawings<T> {
    /// An empty store whose marks will sit on `canvas`, so what it places or
    /// saves before its first [`Self::follow_ground`] reads the right ground.
    #[must_use]
    pub fn on_canvas(canvas: PaneCanvas) -> Self {
        Self {
            canvas,
            ..Self::default()
        }
    }
}

impl<T: ToolCatalog> Drawings<T> {
    /// The canvas this pane's marks were last resolved on
    /// ([`Self::follow_ground`]); defaults read their ground from it.
    #[must_use]
    pub fn canvas(&self) -> PaneCanvas {
        self.canvas
    }

    /// This pane's saved defaults, read and written through `host`.
    #[must_use]
    pub fn preset_context<H>(&self, host: H) -> crate::PresetContext<H> {
        crate::PresetContext::new(host, self.canvas)
    }

    /// The palette of this pane's ground from the last [`Self::follow_ground`],
    /// for its marks' theme tokens; `None` before the first call.
    #[must_use]
    pub fn palette(&self) -> Option<&ResolvedTheme> {
        self.ground_ink.as_ref()?.palette.as_ref()
    }

    /// Once per frame: dress the factory-look marks in the ink of `canvas` (the
    /// painted canvas) if it or `host`'s theme moved. Answers whether it did.
    pub fn follow_ground(&mut self, host: &dyn PresetHost, canvas: PaneCanvas) -> bool {
        let theme = host.theme_revision();
        let same = self
            .ground_ink
            .as_ref()
            .is_some_and(|ink| ink.theme == theme);
        if same && self.canvas == canvas {
            return false;
        }
        let palette = palette_on(host.theme(), canvas).0.cloned();
        self.canvas = canvas;
        self.ground_ink = Some(GroundInk { theme, palette });
        self.wear_ground();
        true
    }

    /// Dress the factory-look marks in `pane`'s ground when it moved since the
    /// last call, so lent marks wear its ink. Answers whether it did.
    pub fn follow_ground_of(&mut self, pane: &Self) -> bool {
        let theme = |ink: Option<&GroundInk>| ink.map(|ink| ink.theme);
        let same = theme(self.ground_ink.as_ref()) == theme(pane.ground_ink.as_ref());
        if same && self.canvas == pane.canvas {
            return false;
        }
        self.canvas = pane.canvas;
        self.ground_ink.clone_from(&pane.ground_ink);
        self.wear_ground();
        true
    }

    /// Put the factory ink of the last [`Self::follow_ground`] on every
    /// factory-look mark. Never an edit: history and gesture baseline move with
    /// the live marks (no undo brings back the other ink); revision stays.
    pub(crate) fn wear_ground(&mut self) {
        let Some(ink) = self.ground_ink.take() else {
            return;
        };
        let palette = ink.palette.as_ref();
        self.each_copy(|items| {
            for drawing in items.iter_mut() {
                if drawing.look != Inheritance::Theme {
                    continue;
                }
                // Only what the theme decides; config is never re-imported.
                drawing.style = drawing.tool.themed_style(palette);
                if let Some(palette) = palette {
                    drawing.payload.apply_theme_defaults(palette);
                }
            }
        });
        self.ground_ink = Some(ink);
    }
}

#[cfg(test)]
#[path = "look_tests.rs"]
mod tests;
