//! One type declared once, implemented across its child modules.
mod draw;
mod input;

pub struct Hub {
    pub(crate) width: u32,
}
