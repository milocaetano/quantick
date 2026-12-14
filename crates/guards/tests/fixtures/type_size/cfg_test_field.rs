pub struct Tab {
    pub live: u8,
    #[cfg(test)]
    divider: Option<(u8, u8)>,
    #[cfg(test)]
    dividers: Vec<[u8; 4]>,
    #[cfg(test)]
    hook: Box<dyn Fn(u8, u8) -> Option<u8>>
}
impl Tab {
    fn live(&self) -> u8 { self.live }
}
pub struct Pane {
    #[cfg(test)]
    rect: (u8, u8),
}
pub struct Next;
impl Next {
}
pub enum Kind {
    Live,
    #[cfg(test)]
    Fake { a: u8, b: u8 },
}
pub enum Shape {
    A(#[cfg(test)] u8),
    B,
}
impl Shape {
}
pub struct Probe(ReportScroll, #[cfg(test)] u8);
impl Probe {
}
#[cfg(test)]
fn helper(a: u8, b: u8) -> u8 {
    a + b
}
#[cfg(test)]
mod tests {
    impl Tab {
    }
}
