//! A screen loaded from its text, with no plugin folder on disk.

use super::*;

impl PluginPanel {
    /// Run `files` as the one screen, that of `id`.
    pub(crate) fn load(&mut self, id: &str, files: Vec<(String, String)>) {
        self.screens.retain(|s| s.id == id);
        if self.screens.is_empty() {
            self.screens.push(Screen::new(id.to_owned()));
        }
        if self.chosen.as_deref() != Some(id) {
            self.chosen = Some(id.to_owned());
        }
        self.refused = None;
        self.folders = vec![model::Button {
            id: id.to_owned(),
            name: id.to_owned(),
            glyph: String::new(),
            more: Vec::new(),
        }];
        if let Some(screen) = self.screens.iter_mut().find(|s| s.id == id) {
            screen.load(files);
        }
    }

    /// Go by `found`, with a read of the folders under way that never answers.
    pub(crate) fn hold_folders(&mut self, found: Folders) {
        let (held, asked) = channel();
        self.held = Some(held);
        self.shelf.found = Some(found);
        self.shelf.asked = Some(asked);
    }

    /// The chart in view is `chart`, as a frame would find.
    pub(crate) fn on_chart(&mut self, chart: Chart) {
        self.chart = chart;
    }

    /// Screens run on `engine` from here on.
    pub(crate) fn run_on(&mut self, engine: &'static dyn ScriptRuntime) {
        self.engine = Some(engine);
    }

    /// No screen owes an answer or waits to be asked.
    pub(crate) fn idle(&self) -> bool {
        self.waiting.is_empty() && self.screens.iter().all(Screen::idle)
    }

    /// The chart in view, as the last frame found it.
    pub(crate) fn chart(&self) -> Chart {
        self.chart.clone()
    }

    /// What the chosen screen's presses have had it remember.
    pub(crate) fn memo(&self) -> Value {
        self.chosen()
            .map_or(Value::Null, |screen| screen.memo.clone())
    }

    /// How many presses' calls wait for a frame of their tab.
    pub(crate) fn waiting(&self) -> usize {
        self.waiting.len()
    }

    /// The question each screen owes was asked `ago` earlier.
    pub(crate) fn age(&mut self, ago: Duration) {
        self.screens.iter_mut().for_each(|s| s.age(ago));
    }

    /// How many marks the chart in view was last given.
    pub(crate) fn marks_shown(&self) -> usize {
        self.marks.len()
    }
}

/// Hear what is in, as a frame does, on the chart set.
pub(crate) fn hear<H: PanelHand + ?Sized>(host: &mut H) {
    heard(host);
}

/// Hear and ask, as frames do, until no screen owes anything.
pub(crate) fn settle<H: PanelHand + ?Sized>(host: &mut H) {
    let until = Instant::now() + Duration::from_secs(20);
    loop {
        heard(host);
        let state = host.plugin_panel();
        state.send(Instant::now());
        if state.idle() {
            return;
        }
        assert!(Instant::now() < until, "a screen never answered");
        std::thread::sleep(Duration::from_millis(1));
    }
}
