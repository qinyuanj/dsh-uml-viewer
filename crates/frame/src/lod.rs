#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Tier {
    Blocks = 0,
    Frames = 1,
    Full = 2,
}

pub const FRAMES_ZOOM: f64 = 0.15;
pub const FULL_ZOOM: f64 = 0.4;
pub const DECIMATE_PX: f64 = 8.0;
pub const MIN_TEXT_PX: f32 = 5.0;

pub fn tier(zoom: f64) -> Tier {
    if zoom < FRAMES_ZOOM {
        Tier::Blocks
    } else if zoom < FULL_ZOOM {
        Tier::Frames
    } else {
        Tier::Full
    }
}
