#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rgb(pub u8, pub u8, pub u8);

/// An unmultiplied color; `a` 255 is opaque.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rgba {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Role {
    Canvas,
    Panel,
    Sidebar,
    Line,
    Ink,
    Muted,
    Accent,
    Marker,
    Selected,
    Good,
    Danger,
    ChromePlate,
    Popup,
    RowWash,
    RowBar,
    QualityFill(Option<f64>),
    QualityStroke(Option<f64>),
    PackageFill(Option<f64>),
    PackageStroke(Option<f64>),
    Coverage(Option<f64>),
    NoData,
    Relation,
    RelationHover,
    DependencyChain,
    Violation,
    ViolationHot,
    Indicator,
    PortFill,
    PortFillMarked,
    PortOutline,
    PortLink,
    ButtonHover,
    ButtonActive,
    SourceBg,
    SourceInk,
    SourceGutterBg,
    SourceGutter,
    SourceSelection,
    SourceComment,
    SourceString,
    SourceKeyword,
}

impl Role {
    /// The stable kebab-case name the scene frame writes.
    pub fn name(self) -> &'static str {
        match self {
            Role::Canvas => "canvas",
            Role::Panel => "panel",
            Role::Sidebar => "sidebar",
            Role::Line => "line",
            Role::Ink => "ink",
            Role::Muted => "muted",
            Role::Accent => "accent",
            Role::Marker => "marker",
            Role::Selected => "selected",
            Role::Good => "good",
            Role::Danger => "danger",
            Role::ChromePlate => "chrome-plate",
            Role::Popup => "popup",
            Role::RowWash => "row-wash",
            Role::RowBar => "row-bar",
            Role::QualityFill(_) => "quality-fill",
            Role::QualityStroke(_) => "quality-stroke",
            Role::PackageFill(_) => "package-fill",
            Role::PackageStroke(_) => "package-stroke",
            Role::Coverage(_) => "coverage",
            Role::NoData => "no-data",
            Role::Relation => "relation",
            Role::RelationHover => "relation-hover",
            Role::DependencyChain => "dependency-chain",
            Role::Violation => "violation",
            Role::ViolationHot => "violation-hot",
            Role::Indicator => "indicator",
            Role::PortFill => "port-fill",
            Role::PortFillMarked => "port-fill-marked",
            Role::PortOutline => "port-outline",
            Role::PortLink => "port-link",
            Role::ButtonHover => "button-hover",
            Role::ButtonActive => "button-active",
            Role::SourceBg => "source-bg",
            Role::SourceInk => "source-ink",
            Role::SourceGutterBg => "source-gutter-bg",
            Role::SourceGutter => "source-gutter",
            Role::SourceSelection => "source-selection",
            Role::SourceComment => "source-comment",
            Role::SourceString => "source-string",
            Role::SourceKeyword => "source-keyword",
        }
    }

    /// Every role, quality roles at one representative parameter; the
    /// frame schema lists exactly these names.
    pub const ALL: [Role; 41] = [
        Role::Canvas,
        Role::Panel,
        Role::Sidebar,
        Role::Line,
        Role::Ink,
        Role::Muted,
        Role::Accent,
        Role::Marker,
        Role::Selected,
        Role::Good,
        Role::Danger,
        Role::ChromePlate,
        Role::Popup,
        Role::RowWash,
        Role::RowBar,
        Role::QualityFill(None),
        Role::QualityStroke(None),
        Role::PackageFill(None),
        Role::PackageStroke(None),
        Role::Coverage(None),
        Role::NoData,
        Role::Relation,
        Role::RelationHover,
        Role::DependencyChain,
        Role::Violation,
        Role::ViolationHot,
        Role::Indicator,
        Role::PortFill,
        Role::PortFillMarked,
        Role::PortOutline,
        Role::PortLink,
        Role::ButtonHover,
        Role::ButtonActive,
        Role::SourceBg,
        Role::SourceInk,
        Role::SourceGutterBg,
        Role::SourceGutter,
        Role::SourceSelection,
        Role::SourceComment,
        Role::SourceString,
        Role::SourceKeyword,
    ];
}

pub fn rgba(role: Role) -> Rgba {
    let (Rgb(r, g, b), a) = match role {
        Role::Canvas => (CANVAS_BG, 255),
        Role::Panel => (PANEL, 255),
        Role::Sidebar => (SIDEBAR, 255),
        Role::Line => (LINE, 255),
        Role::Ink => (INK, 255),
        Role::Muted => (MUTED, 255),
        Role::Accent => (GOLD, 255),
        Role::Marker | Role::Selected | Role::RelationHover => (WHITE, 255),
        Role::Good => (GOOD, 255),
        Role::Danger => (VIOLATION_HOT, 255),
        Role::ChromePlate => (CANVAS_BG, ALPHA_CHROME_PLATE),
        Role::Popup => (POPUP_BG, ALPHA_POPUP),
        Role::RowWash => (GOLD, ALPHA_ROW_WASH),
        Role::RowBar => (GOLD, 255),
        Role::QualityFill(g) => (fill(g), 255),
        Role::QualityStroke(g) => (stroke(g), 255),
        Role::PackageFill(g) => (fill(g), ALPHA_PACKAGE_FILL),
        Role::PackageStroke(g) => (stroke(g), ALPHA_PACKAGE_STROKE),
        Role::Coverage(p) => (coverage(p), 255),
        Role::NoData => (BAND_RED, 255),
        Role::Relation => (EDGE, 255),
        Role::DependencyChain => (RELATED, 255),
        Role::Violation => (EDGE_VIOLATING, 255),
        Role::ViolationHot => (EDGE_VIOLATING_HOT, 255),
        Role::Indicator => (INDICATOR, 255),
        Role::PortFill => (PORT_FILL, 255),
        Role::PortFillMarked => (PORT_FILL_ON, 255),
        Role::PortOutline | Role::PortLink => (MUTED, 255),
        Role::ButtonHover => (BUTTON_HOVER, 255),
        Role::ButtonActive => (BUTTON_ACTIVE, 255),
        Role::SourceBg => (SOURCE_BG, 255),
        Role::SourceInk => (SOURCE_INK, 255),
        Role::SourceGutterBg => (SOURCE_GUTTER_BG, 255),
        Role::SourceGutter => (SOURCE_GUTTER, 255),
        Role::SourceSelection => (SOURCE_SELECTION, 255),
        Role::SourceComment => (SOURCE_COMMENT, 255),
        Role::SourceString => (SOURCE_STRING, 255),
        Role::SourceKeyword => (SOURCE_KEYWORD, 255),
    };
    Rgba { r, g, b, a }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RowMarker {
    pub wash: Role,
    pub bar: Role,
    pub bar_width: f32,
}

pub fn row_marker() -> RowMarker {
    RowMarker {
        wash: Role::RowWash,
        bar: Role::RowBar,
        bar_width: 3.0,
    }
}

pub mod fonts {
    pub const BODY: f32 = 18.0;
    pub const CANVAS: f32 = 16.0;
    pub const BADGE: f32 = 9.0;
    pub const LEVEL: f32 = 11.0;
    pub const MARKER: f32 = 12.0;
    pub const PORT: f32 = 10.0;
    pub const CHROME: f32 = 18.0;
}

pub mod radius {
    pub const CLASS: f32 = 4.0;
    pub const PACKAGE: f32 = 8.0;
    pub const PORT: f32 = 3.0;
    pub const ROW_WASH: f32 = 2.0;
}

pub mod widths {
    pub const CLASS: f32 = 2.5;
    pub const PACKAGE: f32 = 2.0;
    pub const SELECTED: f32 = 3.5;
    pub const EDGE: f32 = 1.6;
    pub const EDGE_VIOLATING: f32 = 2.4;
    pub const EDGE_VIOLATING_HOT: f32 = 3.2;
    pub const BAND: f32 = 2.0;
    pub const RULE: f32 = 1.0;
    pub const DOT: f32 = 1.0;
    pub const DASH: f32 = 6.0;
    pub const DASH_GAP: f32 = 4.0;
    pub const PORT: f32 = 1.0;
    pub const PORT_ON: f32 = 2.2;
    pub const PORT_LINK: f32 = 1.3;
}

pub const CANVAS_BG: Rgb = Rgb(22, 28, 32);
pub const PANEL: Rgb = Rgb(26, 36, 40);
pub const SIDEBAR: Rgb = Rgb(18, 22, 24);
pub const LINE: Rgb = Rgb(42, 61, 54);
pub const INK: Rgb = Rgb(236, 236, 228);
pub const WHITE: Rgb = Rgb(255, 255, 255);
pub const MUTED: Rgb = Rgb(157, 184, 168);
pub const GOLD: Rgb = Rgb(232, 196, 72);
pub const GOOD: Rgb = Rgb(95, 181, 138);
pub const VIOLATION: Rgb = Rgb(196, 42, 36);
pub const VIOLATION_HOT: Rgb = Rgb(255, 64, 48);
pub const WARN: Rgb = Rgb(224, 122, 74);
pub const BAND_RED: Rgb = Rgb(196, 42, 36);
pub const BAND_YELLOW: Rgb = Rgb(232, 196, 72);
pub const BAND_GREEN: Rgb = Rgb(95, 181, 138);
pub const EDGE: Rgb = Rgb(157, 184, 168);
pub const EDGE_VIOLATING: Rgb = Rgb(196, 42, 36);
pub const EDGE_VIOLATING_HOT: Rgb = Rgb(255, 64, 48);
pub const INDICATOR: Rgb = Rgb(157, 184, 168);
pub const RELATED: Rgb = Rgb(62, 152, 236);
pub const PORT_FILL: Rgb = Rgb(42, 56, 52);
pub const PORT_FILL_ON: Rgb = Rgb(74, 96, 78);
pub const POPUP_BG: Rgb = Rgb(18, 22, 24);
pub const BUTTON_HOVER: Rgb = Rgb(54, 76, 66);
pub const BUTTON_ACTIVE: Rgb = Rgb(66, 90, 76);
pub const SOURCE_BG: Rgb = PANEL;
pub const SOURCE_INK: Rgb = INK;
pub const SOURCE_GUTTER_BG: Rgb = SIDEBAR;
pub const SOURCE_GUTTER: Rgb = MUTED;
pub const SOURCE_SELECTION: Rgb = Rgb(38, 54, 70);
pub const SOURCE_COMMENT: Rgb = Rgb(120, 140, 130);
pub const SOURCE_STRING: Rgb = Rgb(230, 160, 110);
pub const SOURCE_KEYWORD: Rgb = Rgb(122, 162, 247);

pub const ALPHA_PACKAGE_FILL: u8 = 80;
pub const ALPHA_PACKAGE_STROKE: u8 = 170;
pub const ALPHA_DIMMED: u8 = 70;
pub const ALPHA_POPUP: u8 = 240;
pub const ALPHA_ROW_WASH: u8 = 32;
pub const ALPHA_CHROME_PLATE: u8 = 235;

fn mix(a: Rgb, b: Rgb, t: f64) -> Rgb {
    let channel = |x: u8, y: u8| (x as f64 + t * (y as f64 - x as f64) + 0.5).floor() as u8;
    Rgb(channel(a.0, b.0), channel(a.1, b.1), channel(a.2, b.2))
}

fn ramp(g: Option<f64>, none: Rgb, red: Rgb, mid: Rgb, green: Rgb) -> Rgb {
    match g {
        None => none,
        Some(g) if g <= 5.0 => mix(red, mid, g / 5.0),
        Some(g) => mix(mid, green, ((g - 5.0) / 5.0).min(1.0)),
    }
}

pub fn fill(grade: Option<f64>) -> Rgb {
    ramp(
        grade,
        Rgb(36, 52, 48),
        Rgb(74, 40, 24),
        Rgb(61, 58, 24),
        Rgb(30, 74, 56),
    )
}

pub fn stroke(grade: Option<f64>) -> Rgb {
    ramp(
        grade,
        Rgb(90, 110, 100),
        Rgb(224, 122, 74),
        Rgb(212, 192, 90),
        Rgb(95, 181, 138),
    )
}

pub fn coverage(p: Option<f64>) -> Rgb {
    match p {
        None => MUTED,
        Some(p) if p >= 0.8 => GOOD,
        Some(p) if p >= 0.5 => GOLD,
        _ => WARN,
    }
}
