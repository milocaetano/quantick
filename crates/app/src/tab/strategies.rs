//! The test reads of the strategies armed on a tab's panes; the per-print
//! evaluation is [`quantick_ui_model::pane_strategies`].

#[cfg(test)]
impl super::Tab {
    /// The instances riding the pane on `side`; the pane must have held one.
    pub(crate) fn anchors_on(
        &self,
        side: crate::pane::PaneSide,
    ) -> &crate::strategy_anchors::StrategyAnchors {
        (self.core.market.strategies.anchors(self.pane(side).id))
            .expect("the pane has held a strategy")
    }

    /// The strategies of the pane on `side`.
    pub(crate) fn strategies_on(
        &mut self,
        side: crate::pane::PaneSide,
    ) -> &mut crate::strategy_anchors::PaneStrategies {
        let id = self.pane(side).id;
        self.core.market.strategies.pane_mut(id)
    }
}
