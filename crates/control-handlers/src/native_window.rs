//! Native presentation requests through a headless host port.
use crate::JournalAccess;
use crate::call::{Call, CallCx, CallSpec, dock_call};
use crate::market_windows::NativeWindowHost;
use quantick_control::{error::ControlError, registry::RegistryError};
use quantick_control_host::actions::ActionRegistry;
use quantick_control_wire::native_window::{WINDOW_STATE, WindowInput, WindowResult};
use quantick_operability::{Mapping, Source, UiBehaviour};

pub fn register<H: NativeWindowHost + ?Sized, A: JournalAccess>(
    registry: &mut ActionRegistry<H, A>,
) -> Result<(), RegistryError> {
    dock_call::<WindowInput, H, A>(registry)
}

impl<H: NativeWindowHost + ?Sized> Call<H> for WindowInput {
    type Input = Self;
    type Answer = WindowResult;
    const SPEC: CallSpec = CallSpec::untraced(WINDOW_STATE);

    fn run<A: JournalAccess>(
        input: Self,
        host: &mut H,
        _: &mut CallCx<'_, A>,
    ) -> Result<WindowResult, ControlError> {
        let window_id = host.request_targeted_native_window(input)?;
        Ok(WindowResult {
            requested: input.state,
            window_id: Some(window_id),
        })
    }
}

/// UI behaviours this module performs; joined into the matrix by the manifest's `ui: BEHAVIOURS`.
pub const BEHAVIOURS: &[UiBehaviour] = &[
    UiBehaviour {
        id: "layout.window.state.set",
        title: "Set native window presentation",
        reach: "title-strip minimize and maximize controls; double-click free title-strip space",
        keys: &[(
            Source::Authored,
            "native title-strip minimize/maximize buttons and free-space double-click",
        )],
        mapping: Mapping::Capabilities(&["layout.window.state.set"]),
    },
    UiBehaviour {
        id: "window.snap",
        title: "Snap the native window",
        reach: "Windows+Left/Right and the operating system's native window snapping",
        keys: &[(Source::Authored, "native Windows snapping")],
        mapping: Mapping::Excluded {
            class: quantick_operability::ExclusionClass::UiOnlyByDecision,
            reason: "Windows snapping remains an OS gesture; layout.window.placement.set requests an explicit bounded rectangle and does not invoke shell snapping",
        },
    },
    UiBehaviour {
        id: "app.exit",
        title: "Close the application",
        reach: "the window's own close button",
        keys: &[(Source::Authored, "native window close button")],
        mapping: Mapping::Excluded {
            class: quantick_operability::ExclusionClass::Authority,
            reason: "`docs/control-plane/observer-threat-model.md` section 6 refuses starting or \
             stopping Quantick, a terminal, a broker or any other process. A capability that \
             closes the final window would end every other capability's session; layout.window.close instead preserves tabs in a sibling and refuses final-window exit",
        },
    },
];
