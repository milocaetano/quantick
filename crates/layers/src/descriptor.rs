//! The layer descriptor vocabulary, the registry that validates it and the
//! block reasons policy reports.
use crate::builtins::{self, OrderflowSwitch};

pub use crate::constants::{MAX_LAYER_ID_BYTES, MAX_LAYER_LABEL_BYTES, MAX_LAYERS};

/// The authority that already owns a requested visibility value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum LayerSource {
    Local,
    Orderflow(OrderflowSwitch),
    Footprint,
    /// The horizontal price grid, kept in the chart style.
    Grid,
    /// The vertical time grid, kept in the chart style.
    TimeGrid,
    Drawings,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum LayerScope {
    Pane,
    FlowPane,
    Window,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Persistence {
    /// The chart-layers file, shared by every market.
    Layers,
    /// The order-flow look, saved per asset with its bubble settings while
    /// that asset's "Save changes for this asset" is on.
    OrderflowPreset,
    /// The chart's appearance, saved with its style: a fresh chart takes its
    /// theme's answer until the trader switches it.
    ChartStyle,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Requirement {
    None,
    Book,
    Volume,
    BookOrVolume,
}

/// Data shared by menu, state transitions, persistence and control discovery.
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct LayerDescriptor {
    pub id: &'static str,
    pub label: &'static str,
    pub hint: &'static str,
    pub source: LayerSource,
    pub scope: LayerScope,
    pub persistence: Persistence,
    pub requirement: Requirement,
    pub on_tape: bool,
    pub needs_tape: bool,
    pub needs_depth: bool,
    pub capture_gates_visibility: bool,
    pub default_on: bool,
    pub projection_demand: bool,
}

/// A registered identity, including extension identities; never a closed enum.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct ChartLayer(pub &'static LayerDescriptor);

impl ChartLayer {
    /// The built-in layers in menu order, as many as the one list names.
    pub const ALL: [Self; builtins::ALL.len()] = {
        let mut all = [builtins::ALL[0]; builtins::ALL.len()];
        let mut index = 0;
        while index < all.len() {
            all[index] = builtins::ALL[index];
            index += 1;
        }
        all
    };
    pub const fn id(self) -> &'static str {
        self.0.id
    }
    pub const fn label(self) -> &'static str {
        self.0.label
    }
    pub const fn hint(self) -> &'static str {
        self.0.hint
    }
    pub const fn on_tape(self) -> bool {
        self.0.on_tape
    }
    pub const fn persisted(self) -> bool {
        matches!(self.0.persistence, Persistence::Layers)
    }
    pub fn from_id(id: &str) -> Option<Self> {
        LayerRegistry::default().resolve(id)
    }
}

/// Registration assigns compact positions internally; extensions supply stable IDs only.
#[derive(Debug, Clone)]
pub struct LayerRegistry {
    layers: std::sync::Arc<[ChartLayer]>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RegistrationError {
    TooManyLayers,
    DuplicateId,
    InvalidId,
    InvalidLabel,
}
impl Default for LayerRegistry {
    #[expect(
        clippy::expect_used,
        reason = "the built-in catalog is a constant that its own tests validate"
    )]
    fn default() -> Self {
        static BUILTINS: std::sync::OnceLock<LayerRegistry> = std::sync::OnceLock::new();
        BUILTINS
            .get_or_init(|| Self::new(ChartLayer::ALL).expect("valid built-in layer catalog"))
            .clone()
    }
}
impl LayerRegistry {
    pub fn new(layers: impl IntoIterator<Item = ChartLayer>) -> Result<Self, RegistrationError> {
        let layers: Vec<_> = layers.into_iter().collect();
        if layers.len() > MAX_LAYERS {
            return Err(RegistrationError::TooManyLayers);
        }
        for (index, layer) in layers.iter().enumerate() {
            if layer.id().is_empty()
                || layer.id().len() > MAX_LAYER_ID_BYTES
                || !layer
                    .id()
                    .bytes()
                    .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
            {
                return Err(RegistrationError::InvalidId);
            }
            if layer.label().trim().is_empty()
                || layer.label().len() > MAX_LAYER_LABEL_BYTES
                || layer.label().chars().any(char::is_control)
            {
                return Err(RegistrationError::InvalidLabel);
            }
            if layers[..index].iter().any(|other| other.id() == layer.id()) {
                return Err(RegistrationError::DuplicateId);
            }
        }
        Ok(Self {
            layers: layers.into(),
        })
    }
    pub fn layers(&self) -> &[ChartLayer] {
        &self.layers
    }
    pub fn resolve(&self, id: &str) -> Option<ChartLayer> {
        self.layers.iter().copied().find(|layer| layer.id() == id)
    }
    pub fn bit(&self, layer: ChartLayer) -> Option<u32> {
        self.layers
            .iter()
            .position(|registered| *registered == layer)
            .map(|index| 1u32 << index)
    }
    pub fn contains(&self, layer: ChartLayer) -> bool {
        self.bit(layer).is_some()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LayerBlock {
    /// The stable wire code. Never the sentence below: a client made to parse
    /// prose breaks the day it is reworded, and translating the interface
    /// would break every such client at once.
    pub code: &'static str,
    /// What the disabled control tells a human.
    pub explanation: &'static str,
}

impl LayerBlock {
    pub const fn new(code: &'static str, explanation: &'static str) -> Self {
        Self { code, explanation }
    }
}

/// Stable availability reasons, named
/// once so UI and control consumers cannot assign different codes.
pub mod blocks {
    use super::LayerBlock;

    pub const WRONG_PANE: LayerBlock = LayerBlock::new(
        "the_order_flow_layers_are_drawn_on_the_flow_pane",
        "the order-flow layers are drawn on the flow pane",
    );
    pub const TAPE_OFF: LayerBlock = LayerBlock::new(
        "the_tape_is_off",
        "the tape is off — the Tape switch on the pane's header puts it back, \
         and this layer is waiting exactly as it was left",
    );
    pub const TAPE_ONLY_CANDLES: LayerBlock = LayerBlock::new(
        "candle_layer_hidden_in_tape_only",
        "this trail layer is hidden while the pane shows only the tape",
    );
    pub const TAPE_ONLY_DRAWS_NATIVE_TAPE: LayerBlock = LayerBlock::new(
        "tape_only_always_draws_the_native_tape",
        "tape only always draws the native tape; switch tape only off to choose it here",
    );
    pub const NATIVE_TAPE_NEEDS_VOLUME_DOTS: LayerBlock = LayerBlock::new(
        "native_tape_needs_volume_dots",
        "the native tape draws every print as a volume dot at its own time and price; \
         switch volume dots on and the tape beside the candles becomes the native tape",
    );
    pub const VOLUME_DOTS_ALWAYS_ON: LayerBlock = LayerBlock::new(
        "volume_dots_are_always_on",
        "aggression bubbles are always drawn as volume dots; they cannot be switched off",
    );

    /// Why the layer `id` cannot be switched off, for one that stays on: no
    /// menu offers its row and `layers.visibility.set` refuses `false`.
    #[must_use]
    pub fn held_on(id: &str) -> Option<LayerBlock> {
        (id == crate::ChartLayer::BubbleOverlapMerge.id()).then_some(VOLUME_DOTS_ALWAYS_ON)
    }
    pub const NO_BOOK: LayerBlock = LayerBlock::new(
        "source_captures_no_order_book",
        "order-book capture is not available for this source",
    );
    pub const NO_TRADED_VOLUME: LayerBlock = LayerBlock::new(
        "source_prints_no_traded_volume",
        "this source quotes prices but prints no traded volume",
    );
    pub const NO_BOOK_AND_NO_VOLUME: LayerBlock = LayerBlock::new(
        "source_publishes_neither_book_nor_traded_volume",
        "this source publishes neither an order book nor traded volume, \
         so the strip would have nothing to draw",
    );
    pub const DEPTH_MAP_HIDDEN: LayerBlock = LayerBlock::new(
        "the_depth_map_it_reports_on_is_hidden",
        "the badge reports on the depth map, which is hidden",
    );
}
