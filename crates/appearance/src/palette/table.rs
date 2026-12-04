//! The theme tokens, one row each: a new token is one row here plus its value
//! in every bundled theme (`themes/*.toml`). Each row is `Name => "key"`, and
//! `[mode]` marks a token an older document takes from its own mode's bundled
//! theme instead of the fallback (`ThemeDocument::resolve_with`).

macro_rules! tokens {
    (@mode mode) => { true };
    (@mode) => { false };
    ($($(#[$doc:meta])* $name:ident => $key:literal $([$mode:ident])?,)*) => {
        /// Stable configuration keys. Order is stable and forms the indexed render palette.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
        #[repr(usize)]
        pub enum Token {
            $($(#[$doc])* $name,)*
        }

        impl Token {
            /// Every token in table order, which is also its `as usize` index.
            pub const ALL: [Self; [$($key),*].len()] = [$(Self::$name),*];

            pub const fn key(self) -> &'static str {
                match self {
                    $(Self::$name => $key,)*
                }
            }

            /// Whether an older document takes this token from its own mode's
            /// bundled theme. Both bundled themes write every one, so resolving
            /// Light for [`ResolvedTheme::bundled`](crate::ResolvedTheme::bundled)
            /// never asks its own lock again.
            pub(crate) const fn is_mode(self) -> bool {
                match self {
                    $(Self::$name => tokens!(@mode $($mode)?),)*
                }
            }
        }
    };
}

tokens! {
    FlowSurface => "flow_surface",
    FlowDivider => "flow_divider",
    FlowInk => "flow_ink",
    FlowKeyDown => "flow_key_down",
    FlowKeyDownShade => "flow_key_down_shade",
    FlowKeyDownRim => "flow_key_down_rim",
    FlowKeyDownInk => "flow_key_down_ink",
    FlowKeyUpTop => "flow_key_up_top",
    FlowKeyUpBottom => "flow_key_up_bottom",
    FlowKeyUpLip => "flow_key_up_lip",
    FlowKeyUpEdge => "flow_key_up_edge",
    FlowKeyUpShadow => "flow_key_up_shadow",
    FlowKeyUpInk => "flow_key_up_ink",
    FlowBandRule => "flow_band_rule",

    TradeSelectionHalo => "trade_selection_halo",
    CandlePreviewBackground => "candle_preview_background",
    CandlePreviewBid => "candle_preview_bid",
    CandlePreviewAsk => "candle_preview_ask",
    CandlePreviewBuy => "candle_preview_buy",
    CandlePreviewSell => "candle_preview_sell",
    RetainedTapeShade => "retained_tape_shade",
    TextShadow => "text_shadow",
    ReplayError => "replay_error",
    ReplayInset => "replay_inset",
    ReplayWell => "replay_well",
    ErrorText => "error_text",
    ActionInk => "action_ink",
    ModalScrim => "modal_scrim",
    WidgetOpenBorder => "widget_open_border",
    WidgetActiveBorder => "widget_active_border",
    WidgetNoninteractive => "widget_noninteractive",
    WidgetShadow => "widget_shadow",
    WidgetCursor => "widget_cursor",
    WidgetError => "widget_error",
    WidgetWarn => "widget_warn",
    WidgetCode => "widget_code",
    DrawingReadoutPlate => "drawing_readout_plate",
    DrawingSelectionHalo => "drawing_selection_halo",
    Canvas => "canvas",
    Chrome => "chrome",
    Inset => "inset",
    Control => "control",
    Border => "border",
    TextPrimary => "text_primary",
    TextMuted => "text_muted",
    TextFaint => "text_faint",
    Buy => "buy",
    Sell => "sell",
    Poc => "poc",
    Accent => "accent",
    Amber => "amber",
    PaneMark => "pane_mark",
    PaneAction => "pane_action",
    Off => "off",
    CapsuleFill => "capsule_fill",
    CapsuleBorder => "capsule_border",
    CapsuleShadow => "capsule_shadow",
    BareHover => "bare_hover",
    SeamLine => "seam_line",
    DayRule => "day_rule",
    SeamLabel => "seam_label",
    Warn => "warn",
    Rec => "rec",
    GapLine => "gap_line",
    GapLabel => "gap_label",
    TagBg => "tag_bg",
    TextSupport => "text_support",
    ChipInk => "chip_ink",
    Casing => "casing",
    DrawViolet => "draw_violet",
    DrawCyan => "draw_cyan",
    FloatShadow => "float_shadow",
    CandleBullOutline => "candle_bull_outline",
    CandleBearOutline => "candle_bear_outline",
    CandleWick => "candle_wick",
    BuyInk => "buy_ink",
    SellInk => "sell_ink",
    LoadingTitle => "loading_title",
    LoadingMeta => "loading_meta",
    LoadingFaint => "loading_faint",
    LoadingBorder => "loading_border",
    FootprintProfile => "footprint_profile",
    FootprintBevelHighlight => "footprint_bevel_highlight",
    FootprintBevelShadow => "footprint_bevel_shadow",
    CrosshairInk => "crosshair_ink",
    FootprintTotalInk => "footprint_total_ink",
    LoadingLogoLow => "loading_logo_low",
    LoadingLogoHigh => "loading_logo_high",
    FlowBuy => "flow_buy",
    FlowSell => "flow_sell",
    TapePath => "tape_path",
    TapeLabel => "tape_label",
    QuantityShadow => "quantity_shadow",
    DrawingDefault => "drawing_default",
    DrawingBuy => "drawing_buy",
    DrawingSell => "drawing_sell",
    DrawingVwap => "drawing_vwap",
    DrawingProfile => "drawing_profile",
    ChartGrid => "chart_grid",
    TabStrip => "tab_strip" [mode],
    /// The capsule's layout miniature: a neutral grey, never the accent.
    CapsuleMiniature => "capsule_miniature" [mode],
    /// An icon press resting while it cannot act (Manage's pencil and trash).
    RestingIcon => "resting_icon" [mode],
    /// Key hints beside a dialog's buttons, 4.5:1 on its blocks.
    KeyHint => "key_hint" [mode],
    Brand => "brand" [mode],
    ReplayInk => "replay_ink" [mode],
    ToolbarSheet => "toolbar_sheet" [mode],
    TabIdleFill => "tab_idle_fill" [mode],
    TabIdleOutline => "tab_idle_outline" [mode],
    TabBand => "tab_band" [mode],
    HomeGlow => "home_glow" [mode],
    /// The open tab's day change, up and down: the mock's gain and loss
    /// (`docs/label/tabs-final`), apart from the ladder's buy and sell inks.
    TabChangeUp => "tab_change_up" [mode],
    TabChangeDown => "tab_change_down" [mode],
    /// Ink of a light theme's axis labels. Dark writes its axes in `text_muted`.
    AxisInk => "axis_ink" [mode],
    /// A light theme's rule between the plot and the price axis; transparent
    /// draws none. Dark rules its axes in the chart grid's own colour.
    PriceAxisRule => "price_axis_rule" [mode],
    /// A light theme's rule along the top of the time axis.
    TimeAxisRule => "time_axis_rule" [mode],
    /// The chart's plot and axes. A document that leaves it out uses its own
    /// `canvas`, which every other surface keeps reading.
    ChartCanvas => "chart_canvas",
    /// A light theme's last-price chip over a rising bar. Dark's chip wears
    /// the candle's own outline colour.
    LastPriceUp => "last_price_up" [mode],
    /// A light theme's last-price chip over a falling bar.
    LastPriceDown => "last_price_down" [mode],
    /// The filled replay key: the REPLAY badge, the chosen speed and a replay
    /// dialog's primary action. Dark's is its amber.
    ReplayPlate => "replay_plate" [mode],
    /// Words on [`Token::ReplayPlate`].
    ReplayPlateInk => "replay_plate_ink" [mode],
    /// The plate a light theme lays under the chart's order and position
    /// labels, and under the report's drawdown chip.
    OrderPlate => "order_plate" [mode],
    /// Words on [`Token::OrderPlate`].
    OrderPlateInk => "order_plate_ink" [mode],
    /// A gain written on a dark plate in a light theme.
    PlateGain => "plate_gain" [mode],
    /// A loss written on a dark plate in a light theme.
    PlateLoss => "plate_loss" [mode],
    /// The fill under a hovered control or row. Dark's is its border.
    HoverFill => "hover_fill" [mode],
    /// The edge of a framed control at rest; Dark's is transparent.
    ControlEdge => "control_edge" [mode],
    /// The connection screen's action (`Reconnect`): Dark keeps it in the
    /// loading meta grey, a light theme writes it in its primary ink.
    ConnectionAction => "connection_action" [mode],
    /// A light theme's loss on its pale panels. Its `sell_ink` is the sell
    /// side's ink, near-black like its sell candles, so a loss reads this
    /// separate red. A dark theme writes losses in `sell`; Dark's value
    /// mirrors it.
    LossInk => "loss_ink" [mode],
    /// A light theme's gain on a dark surface such as its slate flow pane.
    /// A dark theme writes gains in `buy`; Dark's value mirrors it.
    BrightGainInk => "bright_gain_ink" [mode],
    /// A light theme's loss on a dark surface. Dark's value mirrors `sell`.
    BrightLossInk => "bright_loss_ink" [mode],
    /// The trade ledger's day card, one step off the panel; its trade
    /// rows wear it too.
    LedgerCard => "ledger_card" [mode],
    /// The day card's one-pixel border.
    LedgerCardEdge => "ledger_card_edge" [mode],
    /// A session's box inside its day card.
    LedgerSession => "ledger_session" [mode],
    /// The session box's one-pixel border.
    LedgerSessionEdge => "ledger_session_edge" [mode],
    /// The selected trade row.
    LedgerSelection => "ledger_selection" [mode],
    /// The order-flow pane's band, under its mark and keys: its own fill, apart
    /// from `flow_surface`, which also paints the side headers and the axis strip.
    FlowBand => "flow_band",
    /// A band key's dot while its side is shown.
    FlowKeyLitDot => "flow_key_lit_dot",
    /// A band key's dot while its side is not shown.
    FlowKeyUnlitDot => "flow_key_unlit_dot",
    /// A band key's word while its side is not shown.
    FlowKeyUnlitInk => "flow_key_unlit_ink",
    /// The band's settings gear at rest.
    FlowGearInk => "flow_gear_ink",
    /// The band's light bulb while the flow pane's lights are on; at rest it
    /// wears the gear's ink.
    FlowBulbLit => "flow_bulb_lit",
    /// A light chart's price-axis chip, filled, under a buy or take-profit
    /// level whose tag wears the paper plate (`paper::level_chip`); its
    /// digits are `chip_ink`. Dark's value mirrors `buy`.
    PaperTagGain => "paper_tag_gain" [mode],
    /// The same chip under a sell or stop-loss level. Dark's mirrors `sell`.
    PaperTagLoss => "paper_tag_loss" [mode],
    /// The edge of a light chart's measurement readout (`paper::paper_readout`).
    /// Dark draws none; its value is transparent.
    ReadoutEdge => "readout_edge" [mode],
    /// A settings panel's or dock's ground, under its blocks.
    PanelGround => "panel_ground" [mode],
    /// The full-bleed title plate across a panel's top.
    PanelPlate => "panel_plate" [mode],
    /// Words on the title plate and on a section's band.
    PanelPlateInk => "panel_plate_ink" [mode],
    /// A section's block, and a trade's card, on the panel ground.
    PanelBlock => "panel_block" [mode],
    /// A block's one-pixel border, and the rule under the filter bar.
    PanelBlockEdge => "panel_block_edge" [mode],
    /// A section header's band, and the ledger's date row.
    PanelBand => "panel_band" [mode],
    /// A section header's state words on its band.
    PanelBandState => "panel_band_state" [mode],
    /// A subgroup's uppercase caption inside a block.
    PanelCaption => "panel_caption" [mode],
    /// The one-pixel rule under a subgroup caption.
    PanelCaptionRule => "panel_caption_rule" [mode],
    /// The full-bleed footer plate: health, reset and totals.
    PanelFooter => "panel_footer" [mode],
    /// Words on the footer plate, and the ledger's bold session captions.
    PanelStrongInk => "panel_strong_ink" [mode],
    /// The ledger's full-bleed filter bar.
    PanelFilterBar => "panel_filter_bar" [mode],
    /// The ledger's Live session row.
    PanelLiveRow => "panel_live_row" [mode],
    /// A losing trade card's left stripe.
    PanelStripeLoss => "panel_stripe_loss" [mode],
    /// A gain on the panels' grey plates, the footer and a lit session row,
    /// where Light's buy ink falls short of 4.5:1.
    PanelGainInk => "panel_gain_ink" [mode],
    /// A folded pane's rail: the band over its whole 8 px.
    RailBand => "rail_band" [mode],
    /// The one-pixel edge along each long side of the rail.
    RailEdge => "rail_edge" [mode],
    /// The grip centred on the rail.
    RailGrip => "rail_grip" [mode],
    /// The band while the pointer is on the rail's hit area.
    RailBandHover => "rail_band_hover" [mode],
    /// The edges while the pointer is on the rail's hit area.
    RailEdgeHover => "rail_edge_hover" [mode],
    /// The grip while the pointer is on the rail's hit area.
    RailGripHover => "rail_grip_hover" [mode],
}
