//! Places skin elements in a window.
//!
//! The model, checked against PotPlayer screenshots of BlackSpace:
//!
//! * Children are placed in document order. `Align='Top'`, `Bottom`, `Left`
//!   and `Right` dock to the matching edge of the space that is still free
//!   and take it away from later siblings; `Client` takes what is left.
//!   Document order matters: in BlackSpace the playlist (docked right before
//!   the bottom bar) runs down to the window border, and the bottom bar only
//!   spans the video.
//! * Undocked children use `Left`, `Top`, `Width`, `Height` relative to the
//!   parent. Negative `Left`/`Top` count from the right/bottom edge.
//!   `Width`/`Height` of zero or less put the right/bottom edge at that
//!   distance from the parent's right/bottom edge (`Width='-100'` ends 100
//!   pixels before it). `HoriCenter`/`VertCenter` centre the element and use
//!   `Left`/`Top` as an offset from the centre.
//! * `AutoSize` (Default.dsf, WindowFrame): a `Label` is as wide as its
//!   text ([`text_widths`], measured by the shell's fonts, else estimated;
//!   `MaxAutoSize` caps it), and another element as wide as its visible
//!   children side by side: those without `Align` or `Left` follow each
//!   other from its left edge (the codec boxes: a space, the text, a
//!   space).
//! * `ConstSize` overrides `Width` (or `Height`) of docked elements.
//! * The playlist docked right (`Contain='CMD_PLAYLIST_TOGGLE'`) takes the
//!   width its divider (`IsSplitter`, the same slot) was dragged to
//!   ([`UiState::list_width`]): at least the divider's `MinSplitterSizeRB`
//!   less the divider, and at most what leaves `MinSplitterSizeLT` beside it. With RVP's
//!   `RvpKeepLeft='1'` on the divider the window gets no narrower than that
//!   while the playlist shows.
//!   `OffsetLeft`, `OffsetTop`, `OffsetWidth`, `OffsetHeight` adjust the final
//!   rectangle without changing the free space.
//! * Hidden elements take no space: paired commands (Play/Pause,
//!   Maximize/Restore), `State` conditions, `Contain` slots,
//!   `AutoVisible` (the command's value, `UiState::auto_value`),
//!   `VisParentMinWidth`, `VisParentMinHeight`, `VisParentMaxWidth` and
//!   `VisParentMaxHeight` (kmp1's small buttons in a narrow window and its
//!   labelled ones in a wide one). `VisMinLeft`, `VisMinWidth` and
//!   `VisMinHeight` hide an element after it is placed (its space is
//!   taken): left of that place, or narrower or lower than that. Controls
//!   of Daum's pop-up windows (`CMD_POPUP_WINDOW`, BlackSpace's audio
//!   skin's "screen partition" button) are hidden as their slots are
//!   (goal P's host session: PotPlayer shows neither).
//! * An attached playlist fills the `Contain='CMD_PLAYLIST_TOGGLE'` slot with
//!   the `CMD_PLAYLIST_HOLDER` part of `PlaylistSkinArea`; the playlist
//!   window's own frame is not drawn. A playlist slot inside that part
//!   stays empty: the playlist does not hold itself. It begins below the
//!   slot's own row of tabs when that has one for the playlist
//!   (`CMD_PLAYLIST_TAB_SELECT`; Default, `WindowFrame`, `TabList`).
//! * An area's parts lie in its `<Control>`; the `<Logo>` section (M14)
//!   holds them directly. An element with an `Image` attribute of its own
//!   draws from that picture, and so do its children (Default.dsf's logo
//!   parts); the others draw from their area's.
//! * Every rectangle's edges stay within `limits::COORDINATE` of the
//!   window's corner, whatever numbers the skin gives: far beyond any
//!   screen, and small enough that sums of coordinates stay exact.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::sync::OnceLock;

use crate::error::SkinError;
use crate::geometry::Rect;
use crate::limits;
use crate::markup::{Attrs, Element};
use crate::paint::FontSpec;
use crate::skin::Skin;
use crate::state::{DataModel, UiState};

/// Measures a text's width in pixels in a font: the shell gives Qt's
/// ([`set_text_measure`]), which draws the texts.
pub type MeasureText = fn(&FontSpec, &str) -> i32;

static MEASURE: OnceLock<MeasureText> = OnceLock::new();

/// The text measure `AutoSize` uses from now on (once; later calls are
/// ignored).
pub fn set_text_measure(measure: MeasureText) {
    let _ = MEASURE.set(measure);
}

/// A text's width in `font`: the shell's measure, or without one (tests,
/// before the window's fonts exist) half the font's size and a tenth per
/// character.
#[must_use]
pub fn text_width(font: &FontSpec, text: &str) -> i32 {
    if let Some(measure) = MEASURE.get() {
        return measure(font, text);
    }
    // Character counts and font sizes are small.
    #[allow(clippy::cast_precision_loss, clippy::cast_possible_truncation)]
    let width = (text.chars().count() as f32 * font.size_px * 0.6).round() as i32;
    width
}

/// The widths of `area`'s `AutoSize` labels by element ID, from their
/// texts now ([`UiState::text_widths`]).
#[must_use]
pub fn text_widths(
    skin: &Skin,
    area: &str,
    state: &UiState,
    data: &DataModel,
) -> BTreeMap<usize, i32> {
    let mut widths = BTreeMap::new();
    let Some(area) = skin.area(area) else {
        return widths;
    };
    area.walk(&mut |element| {
        if element.is("Label") && element.attrs.flag("AutoSize") {
            let width = crate::paint::label_text(skin, &element.attrs, state, data)
                .map_or(0, |text| {
                    text_width(&crate::paint::label_font(&element.attrs), &text)
                });
            widths.insert(element.id, width);
        }
    });
    widths
}

/// The kinds of controls the layout places.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Static,
    Button,
    Label,
    PicLabel,
    Image,
    Slider,
    /// `Visual`: the audio's spectrum as bars (M14).
    Visual,
    /// `RvpGraph`: the equalizer's response curve (M9, classic skins).
    Graph,
    /// `Layout`: an invisible spacer.
    Spacer,
}

impl Kind {
    fn of(element: &Element) -> Option<Self> {
        const KINDS: [(&str, Kind); 9] = [
            ("Static", Kind::Static),
            ("Button", Kind::Button),
            ("Label", Kind::Label),
            ("PicLabel", Kind::PicLabel),
            ("Image", Kind::Image),
            ("Slider", Kind::Slider),
            ("Visual", Kind::Visual),
            ("RvpGraph", Kind::Graph),
            ("Layout", Kind::Spacer),
        ];
        KINDS
            .iter()
            .find(|(name, _)| element.is(name))
            .map(|(_, kind)| *kind)
    }
}

/// Docking mode of an element.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Align {
    None,
    Top,
    Bottom,
    Left,
    Right,
    Client,
}

impl Align {
    fn read(attrs: &Attrs) -> Self {
        match attrs.get("Align").map(str::trim) {
            Some(value) if value.eq_ignore_ascii_case("Top") => Self::Top,
            Some(value) if value.eq_ignore_ascii_case("Bottom") => Self::Bottom,
            Some(value) if value.eq_ignore_ascii_case("Left") => Self::Left,
            Some(value) if value.eq_ignore_ascii_case("Right") => Self::Right,
            Some(value) if value.eq_ignore_ascii_case("Client") => Self::Client,
            _ => Self::None,
        }
    }
}

/// One placed element.
#[derive(Debug, Clone)]
pub struct Node<'a> {
    pub element: &'a Element,
    pub kind: Kind,
    /// Rectangle in window coordinates.
    pub rect: Rect,
    /// `rect` clipped by every ancestor.
    pub clip: Rect,
    /// Index of the parent node, if any.
    pub parent: Option<usize>,
    pub depth: usize,
    /// Atlas image of the skin area the element belongs to.
    pub atlas: &'a str,
    /// The skin area the element belongs to.
    pub area: &'a Element,
}

impl Node<'_> {
    /// The `CmdID` of the element, if set.
    #[must_use]
    pub fn command(&self) -> Option<&str> {
        self.element
            .attrs
            .get("CmdID")
            .filter(|cmd| !cmd.is_empty())
    }

    /// The `Contain` slot name of the element, if set.
    #[must_use]
    pub fn slot(&self) -> Option<&str> {
        self.element
            .attrs
            .get("Contain")
            .filter(|slot| !slot.is_empty())
    }
}

/// All visible elements of one skin area at one window size, in drawing
/// order (parents before children, earlier siblings first).
#[derive(Debug, Clone)]
pub struct Layout<'a> {
    pub width: i32,
    pub height: i32,
    pub nodes: Vec<Node<'a>>,
}

impl<'a> Layout<'a> {
    /// Whether the node is the divider of the playlist docked right.
    #[must_use]
    pub fn is_list_divider(&self, node: usize) -> bool {
        self.list_divider().is_some_and(|divider| {
            self.nodes
                .get(node)
                .is_some_and(|node| std::ptr::eq(node, divider))
        })
    }

    /// Whether the docked playlist has a divider.
    #[must_use]
    pub fn has_list_divider(&self) -> bool {
        self.list_divider().is_some()
    }

    fn docked_list(&self) -> Option<&Node<'a>> {
        self.nodes.iter().find(|node| {
            holds_list(node.element) && Align::read(&node.element.attrs) == Align::Right
        })
    }

    fn list_divider(&self) -> Option<&Node<'a>> {
        let list = self.docked_list()?;
        self.nodes
            .iter()
            .find(|node| node.parent == list.parent && divides(node.element, list.element))
    }

    /// The docked playlist's width as it is laid out.
    #[must_use]
    pub fn list_width(&self) -> Option<i32> {
        self.docked_list().map(|list| list.rect.w)
    }

    /// The width that puts the divider's left edge at `x`
    /// ([`UiState::list_width`]; the next layout keeps it within the
    /// skin's limits).
    #[must_use]
    pub fn list_width_at(&self, x: i32) -> Option<i32> {
        let (list, divider) = (self.docked_list()?, self.list_divider()?);
        Some((list.rect.right() - divider.rect.w - x).max(1))
    }

    /// How much narrower the docked playlist gets with the window: a width
    /// of the user's own gives way down to the skin's least.
    #[must_use]
    pub fn list_gives(&self, state: &UiState) -> i32 {
        match (self.docked_list(), self.list_divider()) {
            (Some(list), Some(divider)) if state.list_width.is_some() => {
                (list.rect.w - list_least(divider.element)).max(0)
            }
            _ => 0,
        }
    }

    /// The window's least width while the playlist is docked, for a skin
    /// that asks to keep the room beside it (`RvpKeepLeft`).
    #[must_use]
    pub fn least_width(&self, state: &UiState) -> Option<i32> {
        let (list, divider) = (self.docked_list()?, self.list_divider()?);
        let attrs = &divider.element.attrs;
        if !attrs.flag("RvpKeepLeft") {
            return None;
        }
        // What the frame takes beside the two and the divider between them.
        let frame = self
            .nodes
            .iter()
            .filter(|node| {
                node.parent == divider.parent
                    && matches!(Align::read(&node.element.attrs), Align::Left | Align::Right)
                    && !holds_list(node.element)
            })
            .map(|node| i64::from(node.element.attrs.int_or("Width", 0).max(0)))
            .sum::<i64>();
        let list = if state.list_width.is_some() {
            list_least(divider.element)
        } else {
            skins_width(list.element, divider.element)
        };
        Some(bound(
            frame + i64::from(list.max(0)) + i64::from(attrs.int_or("MinSplitterSizeLT", 0).max(0)),
        ))
    }
}

impl Layout<'_> {
    /// The rectangle of the first visible slot with this `Contain` name.
    #[must_use]
    pub fn slot(&self, name: &str) -> Option<Rect> {
        self.nodes
            .iter()
            .find(|node| node.slot() == Some(name))
            .map(|node| node.rect)
    }

    /// The first visible node bound to `command`.
    #[must_use]
    pub fn find_command(&self, command: &str) -> Option<&Node<'_>> {
        self.nodes
            .iter()
            .find(|node| node.command() == Some(command))
    }

    /// A stable text listing of the layout, one node per line, for
    /// geometry snapshots.
    #[must_use]
    pub fn dump(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "window {}x{}", self.width, self.height);
        for node in &self.nodes {
            let label = node.command().or_else(|| node.slot()).unwrap_or("-");
            let _ = writeln!(
                out,
                "{:indent$}{} {} {}",
                "",
                node.element.name,
                label,
                node.rect,
                indent = node.depth * 2
            );
        }
        out
    }
}

/// Lays out the skin area `area_name` (for example `MainSkinArea`) in a
/// window of `width` x `height` pixels.
///
/// # Errors
/// Fails when the skin has no such area.
pub fn layout<'a>(
    skin: &'a Skin,
    area_name: &str,
    width: i32,
    height: i32,
    state: &UiState,
) -> Result<Layout<'a>, SkinError> {
    let area = skin
        .area(area_name)
        .ok_or_else(|| SkinError::MissingArea(area_name.to_owned()))?;
    let mut builder = Builder {
        skin,
        state,
        nodes: Vec::new(),
        attaching: false,
    };
    let window = bounded(0, 0, i64::from(width), i64::from(height));
    let parts = area.child("Control").unwrap_or(area);
    builder.children(parts, window, window, None, 0, skin.area_atlas(area), area);
    Ok(Layout {
        width,
        height,
        nodes: builder.nodes,
    })
}

struct Builder<'a, 's> {
    skin: &'a Skin,
    state: &'s UiState,
    nodes: Vec<Node<'a>>,
    /// The attached playlist's parts are being placed: a playlist slot
    /// among them would hold them again, without end.
    attaching: bool,
}

impl<'a> Builder<'a, '_> {
    #[allow(clippy::too_many_arguments)]
    fn children(
        &mut self,
        container: &'a Element,
        rect: Rect,
        clip: Rect,
        parent: Option<usize>,
        depth: usize,
        atlas: &'a str,
        area: &'a Element,
    ) {
        let mut free = rect;
        // An `AutoSize` box's loose children follow each other.
        let flow = container.attrs.flag("AutoSize");
        for child in &container.children {
            if child.is("Control") {
                self.children(child, rect, clip, parent, depth, atlas, area);
                continue;
            }
            let Some(kind) = Kind::of(child) else {
                continue;
            };
            if !self.visible(child, rect) {
                continue;
            }
            let fitted = Fitted {
                width: self
                    .auto_width(child, rect)
                    .or_else(|| self.list_width(container, child, free)),
                left: flow && Align::read(&child.attrs) == Align::None && !child.attrs.has("Left"),
            };
            let placed = place(&child.attrs, rect, &mut free, fitted);
            if let Some(min_left) = child.attrs.int("VisMinLeft")
                && placed.x - rect.x < min_left
            {
                continue;
            }
            if child
                .attrs
                .int("VisMinWidth")
                .is_some_and(|min| placed.w < min)
                || child
                    .attrs
                    .int("VisMinHeight")
                    .is_some_and(|min| placed.h < min)
            {
                continue;
            }
            let node_clip = placed.intersect(&clip);
            let atlas = child
                .attrs
                .get("Image")
                .filter(|image| !image.trim().is_empty())
                .unwrap_or(atlas);
            let index = self.nodes.len();
            self.nodes.push(Node {
                element: child,
                kind,
                rect: placed,
                clip: node_clip,
                parent,
                depth,
                atlas,
                area,
            });
            // The playlist goes into the container; the splitter next to it
            // shares the slot name.
            if holds_list(child) && !self.attaching {
                self.attaching = true;
                let list = self.below_own_tabs(child, placed);
                self.attached_playlist(list, node_clip, index, depth + 1);
                self.attaching = false;
            }
            // VLC's panels (M9) are boxes for placing, not clips: their
            // children may lie outside them (`RvpNoClip`).
            let child_clip = if child.attrs.flag("RvpNoClip") {
                clip
            } else {
                node_clip
            };
            self.children(
                child,
                placed,
                child_clip,
                Some(index),
                depth + 1,
                atlas,
                area,
            );
        }
    }

    /// The part of the playlist's slot below the skin's own row of tabs
    /// (Playlist, Chat, Browser). A row without a playlist tab
    /// (BlackSpace's) takes no room.
    fn below_own_tabs(&self, slot: &Element, rect: Rect) -> Rect {
        let mut free = rect;
        for row in &slot.children {
            let mut has_tab = false;
            row.walk(&mut |element| {
                has_tab |= element.attrs.get("CmdID") == Some("CMD_PLAYLIST_TAB_SELECT");
            });
            if has_tab
                && Kind::of(row).is_some()
                && Align::read(&row.attrs) == Align::Top
                && self.visible(row, rect)
            {
                place(&row.attrs, rect, &mut free, Fitted::default());
            }
        }
        free
    }

    fn attached_playlist(&mut self, rect: Rect, clip: Rect, parent: usize, depth: usize) {
        let Some(area) = self.skin.area("PlaylistSkinArea") else {
            return;
        };
        let Some(holder) = area.find("Control").and_then(|control| {
            let mut found = None;
            control.walk(&mut |element| {
                if found.is_none() && element.attrs.get("Contain") == Some("CMD_PLAYLIST_HOLDER") {
                    found = Some(element);
                }
            });
            found
        }) else {
            return;
        };
        let atlas = self.skin.area_atlas(area);
        let index = self.nodes.len();
        self.nodes.push(Node {
            element: holder,
            kind: Kind::Static,
            rect,
            clip,
            parent: Some(parent),
            depth,
            atlas,
            area,
        });
        self.children(holder, rect, clip, Some(index), depth + 1, atlas, area);
    }

    /// The docked playlist's width where its divider was dragged to, with
    /// `free` left of the window; a skin that gives the list no width of
    /// its own leaves it the divider's least.
    fn list_width(&self, container: &Element, child: &Element, free: Rect) -> Option<i32> {
        if !holds_list(child) || Align::read(&child.attrs) != Align::Right {
            return None;
        }
        let divider = container
            .children
            .iter()
            .find(|other| divides(other, child))?;
        let own = skins_width(child, divider);
        let wanted = match self.state.list_width {
            Some(wanted) => wanted,
            None if own
                != child
                    .attrs
                    .int_or("ConstSize", child.attrs.int_or("Width", 0)) =>
            {
                own
            }
            None => return None,
        };
        let size = |name: &str| i64::from(divider.attrs.int_or(name, 0).max(0));
        let room = i64::from(free.w) - size("Width") - size("MinSplitterSizeLT");
        let least = i64::from(list_least(divider));
        Some(bound(i64::from(wanted).min(room).max(least)))
    }

    /// An `AutoSize` element's width: a label's text, another element's
    /// visible children side by side; `MaxAutoSize` caps it.
    fn auto_width(&self, element: &Element, parent: Rect) -> Option<i32> {
        if !element.attrs.flag("AutoSize") {
            return None;
        }
        let width = if element.is("Label") {
            self.state
                .text_widths
                .get(&element.id)
                .copied()
                .unwrap_or_else(|| element.attrs.int_or("Width", 0))
        } else {
            element
                .children
                .iter()
                .filter(|child| Kind::of(child).is_some() && self.visible(child, parent))
                .map(|child| {
                    self.auto_width(child, parent)
                        .unwrap_or_else(|| child.attrs.int_or("Width", 0).max(0))
                })
                .fold(0_i32, i32::saturating_add)
        };
        Some(
            match element.attrs.int("MaxAutoSize").filter(|max| *max > 0) {
                Some(max) => width.min(max),
                None => width,
            },
        )
    }

    fn visible(&self, element: &Element, parent: Rect) -> bool {
        let attrs = &element.attrs;
        if let Some(command) = attrs.get("CmdID")
            && !self.state.command_visible(command)
        {
            return false;
        }
        if let Some(slot) = attrs.get("Contain").filter(|slot| !slot.is_empty())
            && !self.state.slot_visible(slot)
        {
            return false;
        }
        if let Some(states) = attrs
            .get("State")
            .filter(|states| !states.trim().is_empty())
        {
            let any = states.split_whitespace().any(|name| {
                if name == "CMD_PAGE_CONTROL" {
                    attrs.int_or("PageIndex", 0) == self.state.current_page
                } else {
                    self.state.flag(name)
                }
            });
            if !any {
                return false;
            }
        }
        if let Some(auto) = attrs.int("AutoVisible").filter(|auto| *auto != 0)
            && self.state.auto_value(attrs.get("CmdID").unwrap_or("")) != auto
        {
            return false;
        }
        let size = |name: &str| attrs.int(name);
        !(size("VisParentMinWidth").is_some_and(|min| parent.w < min)
            || size("VisParentMinHeight").is_some_and(|min| parent.h < min)
            || size("VisParentMaxWidth").is_some_and(|max| parent.w > max)
            || size("VisParentMaxHeight").is_some_and(|max| parent.h > max))
    }
}

/// Whether a slot shows and hides with the attached playlist: PotPlayer's
/// skins name it one way or the other.
#[must_use]
pub fn is_list_slot(slot: &str) -> bool {
    matches!(
        slot,
        "CMD_PLAYLIST_TOGGLE" | "CMD_CHAT_PLAYLIST_BROADCAST_TOGGLE"
    )
}

/// Whether the attached playlist goes into this element.
fn holds_list(element: &Element) -> bool {
    element.attrs.get("Contain").is_some_and(is_list_slot) && !element.attrs.flag("IsSplitter")
}

/// Whether `element` is the divider beside `list`: they share the slot.
fn divides(element: &Element, list: &Element) -> bool {
    element.attrs.flag("IsSplitter")
        && holds_list(list)
        && element.attrs.get("Contain") == list.attrs.get("Contain")
}

/// The least width a divider leaves the list: `MinSplitterSizeRB` counts
/// the divider too (measured on PotPlayer with its own skins: 314 beside a
/// divider of 3 for 317, 295 beside one of 5 for 300).
fn list_least(divider: &Element) -> i32 {
    let size = |name: &str| i64::from(divider.attrs.int_or(name, 0).max(0));
    bound((size("MinSplitterSizeRB") - size("Width")).max(0))
}

/// The width the skin gives the list; one without `ConstSize` that is
/// narrower than the divider allows has that least (PotPlayer's own
/// default skin: `Width='1'`).
fn skins_width(list: &Element, divider: &Element) -> i32 {
    list.attrs
        .int("ConstSize")
        .unwrap_or_else(|| list.attrs.int_or("Width", 0).max(list_least(divider)))
}

/// What `AutoSize` changes in an element's placement.
#[derive(Clone, Copy, Default)]
struct Fitted {
    /// The width it takes instead of `Width`.
    width: Option<i32>,
    /// Docked left as if `Align='Left'` (a loose child of an `AutoSize`
    /// box).
    left: bool,
}

/// A coordinate kept within [`limits::COORDINATE`] of the window's corner.
fn bound(value: i64) -> i32 {
    let limit = i64::from(limits::COORDINATE);
    i32::try_from(value.clamp(-limit, limit)).unwrap_or(0)
}

/// The rectangle at (`x`, `y`) of `w` x `h` pixels, each of its edges
/// bounded; a negative size is none.
fn bounded(x: i64, y: i64, w: i64, h: i64) -> Rect {
    let (left, top) = (bound(x), bound(y));
    let right = bound(x.saturating_add(w.max(0)));
    let bottom = bound(y.saturating_add(h.max(0)));
    Rect::new(left, top, right - left, bottom - top)
}

/// Computes the rectangle of one element and updates the free space.
/// The skin's numbers are added as 64-bit values, which hold any few of
/// them, and the result is bounded once.
fn place(attrs: &Attrs, parent: Rect, free: &mut Rect, fitted: Fitted) -> Rect {
    let width = fitted.width.unwrap_or_else(|| attrs.int_or("Width", 0));
    let docked_width = fitted
        .width
        .or_else(|| attrs.int("ConstSize"))
        .unwrap_or(width);
    let docked_height = attrs
        .int("ConstSize")
        .unwrap_or_else(|| attrs.int_or("Height", 0));
    let align = match Align::read(attrs) {
        Align::None if fitted.left => Align::Left,
        align => align,
    };
    let wide = |rect: Rect| {
        (
            i64::from(rect.x),
            i64::from(rect.y),
            i64::from(rect.w),
            i64::from(rect.h),
        )
    };
    let (x, y, w, h) = match align {
        Align::Top => {
            let h = docked_height.clamp(0, free.h);
            let rect = Rect::new(free.x, free.y, free.w, h);
            *free = Rect::new(free.x, free.y + h, free.w, free.h - h);
            wide(rect)
        }
        Align::Bottom => {
            let h = docked_height.clamp(0, free.h);
            let rect = Rect::new(free.x, free.bottom() - h, free.w, h);
            *free = Rect::new(free.x, free.y, free.w, free.h - h);
            wide(rect)
        }
        Align::Left => {
            let w = docked_width.clamp(0, free.w);
            let rect = Rect::new(free.x, free.y, w, free.h);
            *free = Rect::new(free.x + w, free.y, free.w - w, free.h);
            wide(rect)
        }
        Align::Right => {
            let w = docked_width.clamp(0, free.w);
            let rect = Rect::new(free.right() - w, free.y, w, free.h);
            *free = Rect::new(free.x, free.y, free.w - w, free.h);
            wide(rect)
        }
        Align::Client => wide(*free),
        Align::None => {
            let (x, w) = axis(
                attrs.int_or("Left", 0),
                width,
                parent.w,
                attrs.flag("HoriCenter"),
            );
            let (y, h) = axis(
                attrs.int_or("Top", 0),
                attrs.int_or("Height", 0),
                parent.h,
                attrs.flag("VertCenter"),
            );
            // VLC's corners (M9): an edge tied to the parent's far edge,
            // at a signed distance from it, even outside the parent.
            let (x, w) = far(attrs, "RvpLeftFar", "RvpRightFar", parent.w, x, w);
            let (y, h) = far(attrs, "RvpTopFar", "RvpBottomFar", parent.h, y, h);
            // A size below zero is none, before the offsets as after.
            (
                i64::from(parent.x) + x,
                i64::from(parent.y) + y,
                w.max(0),
                h.max(0),
            )
        }
    };
    let offset = |name: &str| i64::from(attrs.int_or(name, 0));
    bounded(
        x + offset("OffsetLeft"),
        y + offset("OffsetTop"),
        w + offset("OffsetWidth"),
        h + offset("OffsetHeight"),
    )
}

/// One axis with VLC's far edges (`RvpLeftFar` and the like): the start
/// or end at that signed distance from the parent's far edge.
fn far(
    attrs: &crate::markup::Attrs,
    start: &str,
    end: &str,
    parent: i32,
    offset: i64,
    size: i64,
) -> (i64, i64) {
    let parent = i64::from(parent);
    let begin = attrs
        .int(start)
        .map_or(offset, |distance| parent + i64::from(distance));
    let finish = attrs
        .int(end)
        .map_or(begin + size, |distance| parent + i64::from(distance));
    if attrs.has(start) || attrs.has(end) {
        (begin, (finish - begin).max(0))
    } else {
        (offset, size)
    }
}

/// Resolves one axis of an undocked element: returns (offset, size).
fn axis(start: i32, size: i32, parent: i32, centered: bool) -> (i64, i64) {
    let (start, size, parent) = (i64::from(start), i64::from(size), i64::from(parent));
    let offset = if centered && size > 0 {
        (parent - size) / 2 + start
    } else if start < 0 {
        parent + start
    } else {
        start
    };
    let size = if size > 0 {
        size
    } else {
        parent + size - offset
    };
    (offset, size)
}

#[cfg(test)]
mod tests {
    use super::axis;

    #[test]
    fn negative_coordinates_count_from_the_far_edge() {
        assert_eq!(axis(-100, 30, 1000, false), (900, 30));
        assert_eq!(axis(70, -100, 1000, false), (70, 830));
        assert_eq!(axis(7, -127, 1000, false), (7, 866));
        assert_eq!(axis(0, 0, 1000, false), (0, 1000));
        assert_eq!(axis(-54, 35, 1000, true), (428, 35));
    }
}
