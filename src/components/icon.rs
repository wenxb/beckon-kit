use gpui::{
    App, IntoElement, Refineable, RenderOnce, SharedString, StyleRefinement, Styled, Window, px,
    svg,
};
use std::{
    collections::{HashMap, hash_map::DefaultHasher},
    hash::{Hash, Hasher},
    sync::{Arc, LazyLock, RwLock},
};

macro_rules! lucide_catalog {
    ($($name:ident => $file:literal),+ $(,)?) => {
        /// Curated Lucide/Feather names, independent of any host asset registry.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum IconName { $($name),+ }

        impl IconName {
            pub const ALL: &'static [Self] = &[$(Self::$name),+];

            pub const fn as_str(self) -> &'static str {
                match self { $(Self::$name => $file),+ }
            }

            pub const fn svg(self) -> &'static [u8] {
                match self {
                    $(Self::$name => include_bytes!(concat!("../../assets/lucide/", $file, ".svg"))),+
                }
            }
        }
    };
}

lucide_catalog! {
    Component => "component",
    PanelsTopLeft => "panels-top-left",
    Layers => "layers",
    AppWindow => "app-window",
    Palette => "palette",
    Shapes => "shapes",
    Check => "check",
    X => "x",
    Minus => "minus",
    Square => "square",
    Plus => "plus",
    Search => "search",
    Copy => "copy",
    ChevronLeft => "chevron-left",
    ChevronRight => "chevron-right",
    ChevronDown => "chevron-down",
    ChevronUp => "chevron-up",
    CircleCheck => "circle-check",
    Info => "info",
    TriangleAlert => "triangle-alert",
    CircleX => "circle-x",
    Sun => "sun",
    Moon => "moon",
    Settings2 => "settings-2",
    ExternalLink => "external-link",
    PanelLeft => "panel-left",
    RotateCcw => "rotate-ccw",
    Github => "github",
    Settings => "settings",
    Calculator => "calculator",
    Terminal => "terminal",
    Globe => "globe",
    SlidersHorizontal => "sliders-horizontal",
    Keyboard => "keyboard",
    Blocks => "blocks",
    ArrowLeft => "arrow-left",
    ArrowUpRight => "arrow-up-right",
    BookOpen => "book-open",
    Sparkles => "sparkles",
    LayoutGrid => "layout-grid",
}

type StaticSvgEntry = (Arc<[u8]>, SharedString);
type StaticSvgMap = HashMap<(usize, usize), StaticSvgEntry>;

fn build_static_svg_entry(bytes: &'static [u8]) -> StaticSvgEntry {
    let key = (bytes.as_ptr() as usize, bytes.len());
    let mut hasher = DefaultHasher::new();
    bytes.hash(&mut hasher);
    let cache_key = SharedString::from(format!(
        "__static_svg__{:x}_{}_{:x}",
        key.0,
        key.1,
        hasher.finish()
    ));
    (Arc::<[u8]>::from(bytes), cache_key)
}

fn cached_named_svg(name: IconName) -> StaticSvgEntry {
    static NAMED: LazyLock<Vec<StaticSvgEntry>> = LazyLock::new(|| {
        IconName::ALL
            .iter()
            .map(|&name| build_static_svg_entry(name.svg()))
            .collect()
    });
    NAMED[name as usize].clone()
}

fn cached_static_svg(bytes: &'static [u8]) -> StaticSvgEntry {
    static CACHE: LazyLock<RwLock<StaticSvgMap>> = LazyLock::new(|| RwLock::new(HashMap::new()));
    let key = (bytes.as_ptr() as usize, bytes.len());
    if let Some(found) = CACHE.read().unwrap_or_else(|e| e.into_inner()).get(&key) {
        return found.clone();
    }
    let entry = build_static_svg_entry(bytes);
    CACHE
        .write()
        .unwrap_or_else(|e| e.into_inner())
        .entry(key)
        .or_insert_with(|| entry.clone())
        .clone()
}

#[derive(Clone)]
enum Source {
    Named(IconName),
    Static(&'static [u8]),
    Data(Arc<[u8]>),
    Path(SharedString),
}

/// A decorative 16px icon inheriting text color. Its parent owns the accessible label.
#[derive(Clone, IntoElement)]
pub struct Icon {
    source: Source,
    style: StyleRefinement,
}

impl Icon {
    pub fn new(name: IconName) -> Self {
        Self::from_source(Source::Named(name))
    }

    /// Zero-allocation cached static SVG bytes (`include_bytes!`).
    pub fn from_static(bytes: &'static [u8]) -> Self {
        Self::from_source(Source::Static(bytes))
    }

    /// Owned bytes for a custom monochrome SVG; clones share the source.
    pub fn data(bytes: &[u8]) -> Self {
        Self::from_source(Source::Data(Arc::from(bytes)))
    }

    /// A path supplied by the host's GPUI AssetSource, not a filesystem path.
    pub fn path(path: impl Into<SharedString>) -> Self {
        Self::from_source(Source::Path(path.into()))
    }

    fn from_source(source: Source) -> Self {
        Self {
            source,
            style: StyleRefinement::default(),
        }
    }
}

impl Styled for Icon {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for Icon {
    fn render(self, window: &mut Window, _: &mut App) -> impl IntoElement {
        let mut element = match self.source {
            Source::Named(name) => {
                let (data, cache_key) = cached_named_svg(name);
                svg().shared_data(data, cache_key)
            }
            Source::Static(bytes) => {
                let (data, cache_key) = cached_static_svg(bytes);
                svg().shared_data(data, cache_key)
            }
            Source::Data(bytes) => svg().data(&bytes),
            Source::Path(path) => svg().path(path),
        }
        .size(px(16.0))
        .flex_shrink_0()
        // GPUI's SVG painter needs an explicit color, unlike text elements.
        .text_color(window.text_style().color);
        element.style().refine(&self.style);
        element
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn static_svg_cache_reuses_arc_and_key_across_calls() {
        let (a_data, a_key) = cached_static_svg(IconName::Search.svg());
        let (b_data, b_key) = cached_static_svg(IconName::Search.svg());
        assert!(Arc::ptr_eq(&a_data, &b_data));
        assert_eq!(a_key, b_key);
    }
}
