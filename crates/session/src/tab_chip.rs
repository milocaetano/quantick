//! The tab chip's pure decisions: where each part of a market tab's face sits
//! and what its × slot shows. The strip paints; nothing here knows a pixel it
//! did not get.
//!
//! A tab reads `(W) WINZ26 [MT5] 172455 +0.41% ×`: the asset's icon, the
//! symbol, in its workspace's colour on the active tab only, the venue's
//! short code in an outlined tag, only when the feed is not healthy and live
//! its mark and "Replay" on a recording, then the last price and the day's
//! change. The tab hugs that content: no fixed width, no stretch gap. As the
//! strip fills, the closed tabs squeeze ([`Squeeze`]).

/// Where the face, its icon first, starts at every stage: past the corner mark
/// (`quantick_appearance::tab_strip::WORKSPACE_CORNER_PT`).
pub const TEXT_LEFT_PT: f32 = 17.0;
/// Between the symbol, the tag and the feed's mark.
pub const PART_GAP_PT: f32 = 7.0;
/// Between the mark and "Replay".
pub const WORD_GAP_PT: f32 = 3.0;
/// Air after the last part, before the close target.
pub const PADDING_RIGHT_PT: f32 = 2.0;
/// The venue tag: the code's padding either side.
pub const TAG_PADDING_PT: f32 = 4.0;
/// The widest the venue's code runs inside its tag: a code longer than four
/// capitals is clipped there, never widening the tab.
pub const TAG_CODE_MAX_PT: f32 = 30.0;
/// The feed's mark: a dot, a diamond, a triangle or a ring this wide a radius.
pub const MARK_RADIUS_PT: f32 = 3.0;
/// The text sizes of the symbol, the venue's code and "Replay".
pub const SYMBOL_TEXT_PT: f32 = 13.0;
pub const TAG_TEXT_PT: f32 = 9.5;
pub const WORD_TEXT_PT: f32 = 12.0;
/// Between the venue tag (or the feed's state) and the price.
pub const VALUE_GAP_PT: f32 = 9.0;
/// Between the price and the day's change.
pub const CHANGE_GAP_PT: f32 = 6.0;
/// On a squeezed tab's lower line: between the icon and the tag, and the tag
/// and the change (the mock's 3 px).
pub const SMALL_GAP_PT: f32 = 3.0;
pub const LOW_GAP_PT: f32 = 3.0;
/// How far a stacked line's middle sits above or below the tab's middle.
pub const STACK_DY_PT: f32 = 6.5;
/// How far the icon sits above, and the tag below, the middle at the last
/// squeeze.
pub const ICON_OVER_DY_PT: f32 = 6.0;
/// The icon's glyph, as a share of its disc.
pub const ICON_GLYPH_SHARE: f32 = 0.62;
/// How much taller the venue tag stands than its code's text size.
pub const TAG_RISE_PT: f32 = 3.5;

/// The sizes a stage writes a tab's parts in, in points.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StageSizes {
    /// The icon disc's diameter.
    pub icon: f32,
    pub symbol: f32,
    pub tag: f32,
    /// The code's air either side inside its tag.
    pub tag_padding: f32,
    pub price: f32,
    pub change: f32,
}

/// How far the closed tabs are squeezed: the open tab always reads on one
/// line, the closed ones give up first the line, then the price, then the
/// symbol (the trader's pick, option C, `docs/label/tabs-final`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Squeeze {
    /// Icon, symbol, venue, price and change on one line.
    OneLine,
    /// Symbol over icon and venue; price over change.
    Stacked,
    /// Symbol over icon, venue and change; no price.
    NoPrice,
    /// The icon over the venue alone.
    IconOverVenue,
}

/// The least strip room per tab each stage needs, in points: a strip with
/// less per tab squeezes one stage further. Set from the faces the mock's
/// symbols take beside the open tab and the labelled Home, closed tabs
/// reserving no room for a close target ([`CloseTarget`]): at a 1,918-point
/// window a stage is named only for counts whose faces fit: 6 on one line,
/// 10 stacked, 14 without a price, 26 icon over venue (`quantick-ui-model`'s
/// `the_mocks_stages_fit_a_1918_point_window`). [`Squeeze::fitting`]
/// covers longer faces.
pub const ONE_LINE_ROOM_PT: f32 = 250.0;
pub const STACKED_ROOM_PT: f32 = 150.0;
pub const NO_PRICE_ROOM_PT: f32 = 110.0;

impl Squeeze {
    /// The stage `tabs` market tabs take on a strip `strip_width` points wide.
    #[must_use]
    pub fn of_strip(tabs: usize, strip_width: f32) -> Self {
        let room = strip_width / tabs.max(1) as f32;
        if room >= ONE_LINE_ROOM_PT {
            Self::OneLine
        } else if room >= STACKED_ROOM_PT {
            Self::Stacked
        } else if room >= NO_PRICE_ROOM_PT {
            Self::NoPrice
        } else {
            Self::IconOverVenue
        }
    }

    /// The first stage from this one on at which the tabs' faces fit `room`:
    /// `needed(stage)` is the width they take at a stage, as measured. The
    /// count's guess can be short for long symbols or prices; the last
    /// squeeze stands when none fits, and the overflow takes the rest.
    #[must_use]
    pub fn fitting(self, room: f32, mut needed: impl FnMut(Self) -> f32) -> Self {
        let mut stage = self;
        while needed(stage) > room
            && let Some(next) = stage.next()
        {
            stage = next;
        }
        stage
    }

    const fn next(self) -> Option<Self> {
        match self {
            Self::OneLine => Some(Self::Stacked),
            Self::Stacked => Some(Self::NoPrice),
            Self::NoPrice => Some(Self::IconOverVenue),
            Self::IconOverVenue => None,
        }
    }

    /// The stage one tab wears: the open one never squeezes.
    #[must_use]
    pub const fn for_tab(self, open: bool) -> Self {
        if open { Self::OneLine } else { self }
    }

    /// The sizes this stage writes in: one line at full size, the stacked
    /// stages smaller so two lines fit the tab.
    #[must_use]
    pub const fn sizes(self) -> StageSizes {
        match self {
            Self::OneLine => StageSizes {
                icon: 16.0,
                symbol: SYMBOL_TEXT_PT,
                tag: TAG_TEXT_PT,
                tag_padding: TAG_PADDING_PT,
                price: 12.0,
                change: 11.0,
            },
            Self::Stacked | Self::NoPrice => StageSizes {
                icon: 10.0,
                symbol: 11.5,
                tag: 8.0,
                tag_padding: 3.0,
                price: 11.0,
                change: 10.0,
            },
            Self::IconOverVenue => StageSizes {
                icon: 13.0,
                symbol: 11.5,
                tag: 7.5,
                tag_padding: 2.0,
                price: 11.0,
                change: 10.0,
            },
        }
    }

    const fn shows_price(self) -> bool {
        matches!(self, Self::OneLine | Self::Stacked)
    }

    const fn shows_symbol(self) -> bool {
        !matches!(self, Self::IconOverVenue)
    }

    /// The stage's name on the control plane's scene.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::OneLine => "one_line",
            Self::Stacked => "stacked",
            Self::NoPrice => "no_price",
            Self::IconOverVenue => "icon_over_venue",
        }
    }
}

/// What a tab's face is measured from: a change to any of it measures again.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FaceSource<'a> {
    pub symbol: &'a str,
    pub code: &'a str,
    /// The feed wears a mark, and "Replay" on a recording.
    pub marked: bool,
    pub word: Option<&'static str>,
    /// The last price and the day's change, as written.
    pub price: Option<&'a str>,
    pub change: Option<&'a str>,
    /// The stage this tab wears ([`Squeeze::for_tab`]).
    pub stage: Squeeze,
    /// Physical pixels per point: text measures apart at another scale.
    pub scale: f32,
}

/// Each tab's face at each stage it was asked for, laid out once and kept
/// while what it was measured from holds, so the strip lays out no text a
/// frame for a tab only to learn its width, and none at all for a tab the
/// overflow hides.
///
/// The price and the change are kept by their shape — their length, sign
/// and separators, their digits as one class — and measured with every
/// digit at the widest, so an ordinary tick neither measures again nor
/// moves the tab's neighbours and × target.
#[derive(Debug, Default)]
pub struct FaceCache {
    faces: std::collections::BTreeMap<(u64, Squeeze), (Measured, FaceLayout)>,
}

#[derive(Debug)]
struct Measured {
    symbol: String,
    code: String,
    marked: bool,
    word: Option<&'static str>,
    price: Option<String>,
    change: Option<String>,
    scale: u32,
}

impl Measured {
    fn of(source: &FaceSource<'_>) -> Self {
        Self {
            symbol: source.symbol.to_owned(),
            code: source.code.to_owned(),
            marked: source.marked,
            word: source.word,
            price: source.price.map(str::to_owned),
            change: source.change.map(str::to_owned),
            scale: source.scale.to_bits(),
        }
    }

    fn holds(&self, source: &FaceSource<'_>) -> bool {
        (self.symbol == source.symbol && self.code == source.code)
            && (self.marked, self.word) == (source.marked, source.word)
            && same_shape(self.price.as_deref(), source.price)
            && same_shape(self.change.as_deref(), source.change)
            && self.scale == source.scale.to_bits()
    }
}

/// Whether two values have one shape: both missing, or the same text but
/// for which digit stands where.
fn same_shape(kept: Option<&str>, now: Option<&str>) -> bool {
    match (kept, now) {
        (Some(kept), Some(now)) => {
            kept.len() == now.len()
                && (kept.chars().zip(now.chars()))
                    .all(|(a, b)| a == b || (a.is_ascii_digit() && b.is_ascii_digit()))
        }
        (kept, now) => kept.is_none() && now.is_none(),
    }
}

/// `text`'s width at `pt` with every digit written as the widest digit.
fn shape_width(text: &str, pt: f32, width: &impl Fn(&str, f32) -> f32) -> f32 {
    let digit = |d: char| width(d.encode_utf8(&mut [0; 4]), pt);
    let widest = ('0'..='9').max_by(|a, b| digit(*a).total_cmp(&digit(*b)));
    let widest = widest.unwrap_or('0');
    let shaped: String = (text.chars())
        .map(|c| if c.is_ascii_digit() { widest } else { c })
        .collect();
    width(&shaped, pt)
}

impl FaceCache {
    /// Tab `id`'s face at `source`'s stage: the kept one while `source`
    /// holds, else laid out from `width`, the width of a text at a size in
    /// points, and kept.
    pub fn layout(
        &mut self,
        id: u64,
        source: &FaceSource<'_>,
        width: impl Fn(&str, f32) -> f32,
    ) -> FaceLayout {
        if let Some((measured, layout)) = self.faces.get(&(id, source.stage))
            && measured.holds(source)
        {
            return *layout;
        }
        let (stage, sizes) = (source.stage, source.stage.sizes());
        fn shown(text: Option<&str>, on: bool) -> Option<&str> {
            text.filter(|_| on)
        }
        let layout = lay_face(FaceParts {
            symbol: shown(Some(source.symbol), stage.shows_symbol())
                .map_or(0.0, |symbol| width(symbol, sizes.symbol)),
            code: width(source.code, sizes.tag),
            marked: source.marked,
            word: shown(source.word, stage == Squeeze::OneLine)
                .map(|word| width(word, WORD_TEXT_PT)),
            price: shown(source.price, stage.shows_price())
                .map(|price| shape_width(price, sizes.price, &width)),
            change: shown(source.change, stage.shows_symbol())
                .map(|change| shape_width(change, sizes.change, &width)),
            stage,
        });
        let kept = (Measured::of(source), layout);
        self.faces.insert((id, stage), kept);
        layout
    }

    /// Forget every tab but `ids`, the ones on the strip.
    pub fn keep(&mut self, ids: impl IntoIterator<Item = u64>) {
        let ids: Vec<u64> = ids.into_iter().collect();
        self.faces.retain(|(id, _), _| ids.contains(id));
    }
}

/// The parts of one tab's face as the painter measured them, in points, at
/// its stage's sizes; a part the stage does not show is not measured.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FaceParts {
    pub symbol: f32,
    pub code: f32,
    /// The feed wears a mark: it is not healthy and live.
    pub marked: bool,
    /// "Replay", on a recording, on one line only.
    pub word: Option<f32>,
    pub price: Option<f32>,
    pub change: Option<f32>,
    pub stage: Squeeze,
}

/// Where one part sits: its left edge from the tab's (an icon's: its
/// centre), its middle's offset below the tab's middle, and its size.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Spot {
    pub x: f32,
    pub dy: f32,
    pub pt: f32,
}

impl Spot {
    /// The same spot `dx` points further right.
    #[must_use]
    pub fn right(self, dx: f32) -> Self {
        Self {
            x: self.x + dx,
            ..self
        }
    }
}

/// Where each part sits, and the width the tab hugs, its close target aside.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FaceLayout {
    /// The icon's disc: its centre, its diameter as `pt`.
    pub icon: Spot,
    /// `None` at the last squeeze.
    pub symbol: Option<Spot>,
    /// The tag's left edge and the code's size, as `pt`.
    pub tag: Spot,
    pub tag_width: f32,
    /// The code: its stage's padding inside the tag.
    pub code: Spot,
    /// The mark's centre, on the tab's middle, and "Replay" after it.
    pub mark: Option<f32>,
    pub word: Option<Spot>,
    pub price: Option<Spot>,
    pub change: Option<Spot>,
    pub width: f32,
}

impl FaceLayout {
    /// Half the venue tag's height: its code's size and the tag's rise.
    #[must_use]
    pub fn tag_half_height(&self) -> f32 {
        (self.tag.pt + TAG_RISE_PT) / 2.0
    }
}

/// Lay one tab's face out left to right at its stage.
#[must_use]
pub fn lay_face(parts: FaceParts) -> FaceLayout {
    let sizes = parts.stage.sizes();
    let tag_width = parts.code.min(TAG_CODE_MAX_PT) + 2.0 * sizes.tag_padding;
    let at = |x: f32, dy: f32, pt: f32| Spot { x, dy, pt };
    let (left, up, down) = (TEXT_LEFT_PT, -STACK_DY_PT, STACK_DY_PT);
    let quiet = FaceParts {
        word: None,
        ..parts
    };
    match parts.stage {
        Squeeze::OneLine => {
            let symbol = left + sizes.icon + PART_GAP_PT;
            let tag = symbol + parts.symbol + PART_GAP_PT;
            let (mut end, mark, word) = feed_state(tag + tag_width, parts);
            let price = parts.price.map(|width| {
                let x = end + VALUE_GAP_PT;
                end = x + width;
                at(x, 0.0, sizes.price)
            });
            let gap = [VALUE_GAP_PT, CHANGE_GAP_PT][usize::from(price.is_some())];
            let change = parts.change.map(|width| {
                let x = end + gap;
                end = x + width;
                at(x, 0.0, sizes.change)
            });
            FaceLayout {
                icon: at(left + sizes.icon / 2.0, 0.0, sizes.icon),
                symbol: Some(at(symbol, 0.0, sizes.symbol)),
                tag: at(tag, 0.0, sizes.tag),
                tag_width,
                code: at(tag + sizes.tag_padding, 0.0, sizes.tag),
                mark,
                word,
                price,
                change,
                width: end + PADDING_RIGHT_PT,
            }
        }
        Squeeze::Stacked | Squeeze::NoPrice => {
            let tag = left + sizes.icon + SMALL_GAP_PT;
            let mut low = tag + tag_width;
            let low_change = (parts.stage == Squeeze::NoPrice)
                .then_some(parts.change)
                .flatten()
                .map(|width| {
                    let x = low + LOW_GAP_PT;
                    low = x + width;
                    at(x, down, sizes.change)
                });
            let mut end = (left + parts.symbol).max(low);
            let (price, change) = match (parts.stage, parts.price.or(parts.change)) {
                (Squeeze::Stacked, Some(_)) => {
                    let column = parts.price.unwrap_or(0.0).max(parts.change.unwrap_or(0.0));
                    end += VALUE_GAP_PT + column;
                    let right = |width: f32, dy: f32, pt: f32| at(end - width, dy, pt);
                    let price = parts.price.map(|width| right(width, up, sizes.price));
                    (
                        price,
                        parts.change.map(|width| right(width, down, sizes.change)),
                    )
                }
                _ => (None, low_change),
            };
            let (end, mark, _) = feed_state(end, quiet);
            FaceLayout {
                icon: at(left + sizes.icon / 2.0, down, sizes.icon),
                symbol: Some(at(left, up, sizes.symbol)),
                tag: at(tag, down, sizes.tag),
                tag_width,
                code: at(tag + sizes.tag_padding, down, sizes.tag),
                mark,
                word: None,
                price,
                change,
                width: end + PADDING_RIGHT_PT,
            }
        }
        Squeeze::IconOverVenue => {
            let column = sizes.icon.max(tag_width);
            let tag = left + (column - tag_width) / 2.0;
            let (end, mark, _) = feed_state(left + column, quiet);
            FaceLayout {
                icon: at(left + column / 2.0, -ICON_OVER_DY_PT, sizes.icon),
                symbol: None,
                tag: at(tag, ICON_OVER_DY_PT, sizes.tag),
                tag_width,
                code: at(tag + sizes.tag_padding, ICON_OVER_DY_PT, sizes.tag),
                mark,
                word: None,
                price: None,
                change: None,
                width: end + PADDING_RIGHT_PT,
            }
        }
    }
}

/// The feed's mark and "Replay" after `end`, and where the face ends then.
fn feed_state(mut end: f32, parts: FaceParts) -> (f32, Option<f32>, Option<Spot>) {
    let mark = parts.marked.then_some(end + PART_GAP_PT + MARK_RADIUS_PT);
    if let Some(mark) = mark {
        end = mark + MARK_RADIUS_PT;
    }
    let word = parts.word.map(|width| {
        let at = end
            + if mark.is_some() {
                WORD_GAP_PT
            } else {
                PART_GAP_PT
            };
        end = at + width;
        Spot {
            x: at,
            dy: 0.0,
            pt: WORD_TEXT_PT,
        }
    });
    (end, mark, word)
}

/// The close target's width, in points.
pub const CLOSE_TARGET_PT: f32 = 24.0;

/// Where a tab's close target sits. As in the mock, only the open tab keeps
/// room for its ×: a closed tab's × covers its face's end while hovered, and
/// at the last squeeze, too narrow to keep a close apart from the tab, it has
/// none.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloseTarget {
    /// Beside the face, its room reserved.
    Beside,
    /// Over the face's end, no room of its own.
    Over,
    None,
}

impl CloseTarget {
    /// The target of a tab, `open` or not, wearing `stage`.
    #[must_use]
    pub const fn of(open: bool, stage: Squeeze) -> Self {
        match (open, stage) {
            (true, _) => Self::Beside,
            (false, Squeeze::IconOverVenue) => Self::None,
            (false, _) => Self::Over,
        }
    }

    /// The room the target adds beside the face.
    #[must_use]
    pub const fn reserve(self) -> f32 {
        match self {
            Self::Beside => CLOSE_TARGET_PT,
            Self::Over | Self::None => 0.0,
        }
    }

    /// The × on the active chip or under the pointer; elsewhere, and on a
    /// tab with no target, nothing. No chip wears an edited mark: that is the
    /// status bar cell's.
    #[must_use]
    pub fn slot(self, active: bool, hovered: bool) -> CloseSlot {
        if (active || hovered) && !matches!(self, Self::None) {
            CloseSlot::Close
        } else {
            CloseSlot::Empty
        }
    }

    /// The glyph the target shows: none where there is no target.
    #[must_use]
    pub const fn glyph(self) -> &'static str {
        match self {
            Self::Beside | Self::Over => "\u{00d7}",
            Self::None => "",
        }
    }

    /// The target's own width, at the tab's right end.
    #[must_use]
    pub const fn width(self) -> f32 {
        match self {
            Self::Beside | Self::Over => CLOSE_TARGET_PT,
            Self::None => 0.0,
        }
    }
}

/// What the slot right of a chip shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloseSlot {
    /// The close button.
    Close,
    /// Nothing, the target still reserved.
    Empty,
}

#[cfg(test)]
#[path = "tab_chip_tests.rs"]
mod tab_chip_tests;
