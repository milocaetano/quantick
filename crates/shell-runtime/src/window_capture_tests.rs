//! The child-viewport capture mailbox: bounded, targeted and revocable
//! before any GPU readback.

use quantick_control_wire::evidence::ScreenshotPixels;

use super::*;

fn raw(window: WireU64, size: [u32; 2], scale: f32) -> RawScreenshot {
    RawScreenshot {
        window_id: Some(window),
        source_window_id: Some(window),
        width_px: size[0],
        height_px: size[1],
        pixels_per_point: scale,
        rgba: ScreenshotPixels::new(move || vec![255; (size[0] * size[1] * 4) as usize]),
    }
}

#[test]
fn render_mailbox_is_bounded_targeted_and_revocable_before_gpu_readback() {
    let mut frames = WindowFrames::<(), ()>::default();
    let window = WireU64::new(9);
    let ticket = frames.arm(window, ());
    let (sender, receiver) = crossbeam_channel::bounded(1);
    let capture = ChildCapture {
        window,
        ticket,
        sender,
    };
    capture.publish([2, 3], || Some(raw(window, [2, 3], 1.5)));
    capture.publish([2, 3], || panic!("full mailbox must not read pixels"));
    let frame = receiver.try_recv().unwrap();
    assert_eq!(frame.window, window);
    assert_eq!(frame.raw.pixels_per_point, 1.5);
    assert_eq!((frame.raw.width_px, frame.raw.height_px), (2, 3));
    frames.clear();
    capture.publish([2, 3], || panic!("revoked paint must not read pixels"));
    assert!(receiver.is_empty());
    let capture = ChildCapture {
        window,
        ticket: frames.arm(window, ()),
        sender: capture.sender,
    };
    capture.publish([u32::MAX, u32::MAX], || {
        panic!("oversized framebuffer must not allocate")
    });
    assert!(receiver.is_empty());
}
