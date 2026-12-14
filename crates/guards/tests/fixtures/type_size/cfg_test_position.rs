pub struct Rail { a: u8 }
impl Rail {
    pub fn new() -> Self {
        Self {
            a: 1,
            #[cfg(test)]
            rect: None,
            #[cfg(test)]
            more: Vec::new()
        }
    }
}
pub struct Bar;
impl Bar {
    fn draw(&self) {
        paint(
            1,
            #[cfg(test)]
            &mut probe,
        );
        paint(2, #[cfg(test)] rects);
        let list = [1, #[cfg(test)] 2, 3];
        let make = || -> Last {
            #[cfg(test)]
            let t = 1;
            Last
        };
    }
}
fn paint(a: u8, #[cfg(test)] b: u8) {
    #[cfg(test)]
    let probe = 1;
}
macro_rules! surface {
    () => {
        pub struct Surfaces { #[cfg(test)] trace: u8 }
        impl Default for Surfaces {
            fn default() -> Self {
                Self { #[cfg(test)] trace: 0 }
            }
        }
        impl Surfaces {
        }
    };
}
pub struct Handler<F: Fn() -> u8> {
    #[cfg(test)]
    probe: u8,
    live: F,
}
impl<F> Handler<F> {
}
pub struct Last;
impl Last {
}
