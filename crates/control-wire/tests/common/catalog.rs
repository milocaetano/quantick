//! The public wire types declared by hand, each named once. A type that
//! `define_capability!` declares is absent: the macro runs these same checks
//! on it. `every_hand_declared_type_is_listed` fails while one is missing.
#![allow(dead_code)]

use quantick_control_wire as wire;
use serde_json::Value;

use super::common::{Choices, read_only, round_trip, schema_of, schema_only};

/// One public wire type and the checks it gets.
pub struct WireType {
    pub name: &'static str,
    pub check: fn(Choices),
    pub schema: fn() -> Value,
}

/// `check; module: Type Type; ..` as one entry a type.
macro_rules! entries {
    ($check:ident; $($module:ident: $($name:ident)+;)+) => {
        &[$($(WireType {
            name: concat!(stringify!($module), "::", stringify!($name)),
            check: $check::<wire::$module::$name>,
            schema: schema_of::<wire::$module::$name>,
        },)+)+]
    };
}

/// Types serde reads and writes.
const ROUND_TRIPS: &[WireType] = entries! {
    round_trip;
    alerts: DrawingSelector SpecInput EditInput RevisionInput RemoveManyInput;
    analysis: IndicatorsSnapshot TabIndicatorsSnapshot PaneIndicatorsSnapshot IndicatorSnapshot
        PlotSnapshot IndicatorInputSnapshot IndicatorFailureSnapshot DrawingsSnapshot
        TabDrawingsSnapshot PaneDrawingsSnapshot DrawingSnapshot DrawingOriginSnapshot
        DrawingAuthorSnapshot;
    appearance: AppearanceSnapshot;
    bubble_preset: ApplyInput ResetInput ApplyResult BubbleAssetSnapshot ListInput ListResult;
    bubble_save: SaveChangesInput SwitchedScreen SaveChangesResult;
    bubble_scale: BubbleScaleTarget;
    canvas: CanvasEdge CanvasCorner CanvasRectDto;
    chart: BarSpecDto ChartSnapshot ChartPaneSnapshot BarProgressSnapshot TradeScopeSnapshot
        TradeDisplaySnapshot ViewportSnapshot ChartCoverage VenueCandleState VenueCandleStatus
        BarStateDto BarSnapshot BarProvenance ChartWindowQuery ChartWindowRange ChartWindowPage
        ChartBarPage ChartWindowInput;
    chart_settings: ChartSettingsTarget ChartSettingsInput ChartSettingsResult;
    contract_roll: ContractRollInput ContractRollResult;
    deal_recording: DealRecordingInput DealRecordingSnapshot RecordedDaySnapshot
        DealRecordingResult;
    drawing_magnet: DrawingMagnetInput DrawingMagnetResult ObjectMagnetInput ObjectMagnetResult;
    drawing_position: PositionSetInput PositionSideDto PositionLook PositionSetResult DefaultAction
        PositionDefaultInput PositionDefaultResult;
    drawing_scope: ScopeName DrawingScopeInput DrawingScopeResult;
    evidence: EvidenceCaptureInput EvidenceReadInput EvidenceManifest EvidenceEnvironment
        EvidenceCoverage EvidenceGap EvidenceUnavailableField EvidenceScreenshot
        EvidenceControlRegion EvidenceDocument EvidenceImage EvidenceConfiguration
        EvidenceFeedConfiguration EvidenceMetaTraderConfiguration EvidencePaperConfiguration;
    health: HealthSnapshot FrameHealthSnapshot TabHealthSnapshot TradeGateSnapshot
        FeedIntegritySnapshot TapeHealthSnapshot IntakeLagSnapshot DrainTimeSnapshot
        LoadingTaskSnapshot PaneHealthSnapshot FlowDiagnosisSnapshot WorkerDutySnapshot
        FrameStageSnapshot IndicatorIssueSnapshot OrderflowHealthSnapshot;
    heatmap_look_set: HeatModelChoice;
    history: HistoryLoadInput HistoryLoadResult HistoryCancelInput HistoryCancelResult
        HistoryLoadSnapshot;
    home_tab: HomeShowInput HomeShowResult HomeLeaveInput HomeLeaveResult;
    indicator_picker: PickerAction PickerEntry;
    interaction: CursorSnapshot PointerSnapshot FlowCellSnapshot DrawingHitSnapshot
        SelectionSnapshot DrawingSelectionSnapshot PaperTradeSelectionSnapshot
        JournaledTradeSelectionSnapshot;
    journal_sessions: JournalSourceFilter JournalSessionsInput JournalExpandInput
        JournalSourcesInput JournalOpenedTrade JournalSessionFold JournalDeleteInput
        JournalPickInput JournalPickResult JournalSessionSnapshot JournalTaggedTrade
        JournalLedgerView JournalSessionsResult;
    layers: SetVisibilityInput;
    lock_script: WatchedLock LockInput LockFile Answer Fact Question QuestionKind Stop Position
        RestingOrder Day DayMoney Bars Candle Verdict Became;
    market_palette: MarketOpenInput MarketOpenResult MarketPaletteOpenInput MarketPaletteOpenResult
        CatalogRemoveInput CatalogRemoveResult CatalogAddInput CatalogAddResult MarketListInput
        MarketKind MarketListStatus MarketPluginMissing MarketListRow MarketListGroup MarketListResult;
    native_indicator: Target Value PlotStyle Operation EditInput SlotOp SlotSetInput ListInput
        Entry CatalogEntry ListResult EditResult;
    native_window: WindowState;
    notify: NotifyInput NotifyResult;
    opening_scale: OpeningScaleTarget;
    orderflow_settings: SettingsSection TabSettingsSnapshot;
    price_axis: PriceAxisMode;
    recovery: RecoveryInput RecoveryResult;
    scene: SceneReadInput SceneSnapshot ActiveSurfaceDto SceneControlSnapshot SceneRoleDto
        SceneOwnerSnapshot SceneOwnerKindDto SceneBoundsSnapshot;
    script: AttachInput AttachResult DetachInput DetachResult ScriptDiagnostic;
    script_alarms: ScriptAlarm AlarmSource;
    script_editor: EditorOperation LibraryEntry Document NumericValue NumericInput;
    session: ReplaySnapshot TabReplaySnapshot ReplaySessionSnapshot ReplayTraceSnapshot
        PaperSnapshot TabPaperSnapshot PaperPositionSnapshot PaperOrderSnapshot
        PaperClosedTradeSnapshot ClosedTradeOriginRow ClosedTradeOrigin;
    session_reports: ReportInput RateUsedWire UnconvertedWire MergedWire ReportOrigin ReportResult;
    settings_sections: SettingsSection SettingsSetInput SettingsResult;
    strategy_describe: Empty Revision Submit Save;
    tape_fold: TapeFold;
    tape_view: LaneWindowSnapshot TapeEndInput TapeWindowInput TapeViewSnapshot;
    tape_view_set: TapeView;
    tick_bubbles: TickBubblesSnapshot TickBubbleReferenceMode ViewportBubbleScaleSnapshot;
    time_axis: TimeAxisTarget TimeAxis;
    widget: WidgetInput WidgetState WidgetChip WidgetRead;
    window_surface: PanelName SectionName ToolboxEdge;
    workspace: TabTarget ApplyPresetInput MovePaneInput LayoutTabTarget SwitchLayoutTabInput
        LayoutTabSnapshot WorkspaceSnapshot WorkspaceColourDto WorkspaceColourRow WorkspaceTab
        WorkspacePane CanvasPaneKind CanvasPaneMode CanvasDimension CanvasPaneDto CanvasView
        CanvasSeamDto CanvasPlaceDto PhysicalPlacement NativeObservation MarketWindowSnapshot
        LayoutGroupDto LayoutPickerCell LayoutPickerResult;
    workspace_calls: SwitchEdits WorkspaceEntry;
    workspace_colour: ColourWarningDto WorkspaceColourPaletteInput PaletteSwatchDto
        WorkspaceColourPaletteResult WorkspaceColourPopoverInput WorkspaceColourPopoverResult;
    workspace_manage: WorkspaceDialog WorkspaceDialogOpenInput WorkspaceDialogOpenResult
        WorkspaceDeleteUndoInput WorkspaceDeleteUndoResult;
};

/// Types serde only reads.
const READ_ONLY: &[WireType] = entries! {
    read_only;
    alerts: ReadInput PageInput;
};

/// Types serde only writes.
const WRITE_ONLY: &[WireType] = entries! {
    schema_only;
    layers: LayerSnapshot PaneLayersSnapshot LayersSnapshot VisibilityResult;
    session_reports: ReportOutput;
    strategy_describe: Marker Turn Phase Status;
};

/// Every listed type.
pub fn types() -> impl Iterator<Item = &'static WireType> {
    ROUND_TRIPS.iter().chain(READ_ONLY).chain(WRITE_ONLY)
}
