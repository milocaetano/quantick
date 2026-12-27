//! The registered script panel opens a document of the real library.
use std::time::Instant;

use eframe::egui;
use quantick_stores::script_library::{ScriptEditorAction, ScriptLibrary, ScriptLibraryPort};

use crate::surfaces::{Surface, SurfaceEnv, SurfaceResponse};
use quantick_ui_model::script_editor::{Effect, Intent};

#[test]
fn script_library_extension_contract_preserves_existing_behavior() {
    let dir = crate::scratch::ScratchDir::new("script-contract");
    let mut library = ScriptLibrary::scan_dir(&dir);
    let id = library.entries()[0].name.clone();
    let original = ScriptLibraryPort::read(&library, &id).unwrap();
    assert_eq!(Some(Ok(original.source.clone())), library.read(0));
    assert!(original.read_only);
    assert!(ScriptLibraryPort::read(&library, "missing.js").is_err());
    assert!(!library.copy(&id, "copy.js").unwrap().read_only);
    assert!(library.save(&original).is_err());
    let mut surfaces = crate::surfaces::Surfaces::default();
    assert!(
        surfaces
            .script_editor
            .supports_pass(quantick_ui_model::Slot::Overlay)
    );
    assert_eq!(
        surfaces.script_editor.draw(
            &egui::Context::default(),
            &SurfaceEnv::quiet(Instant::now())
        ),
        SurfaceResponse::default()
    );
    let response = surfaces
        .script_editor
        .update(Intent::Action(ScriptEditorAction::Open { id }));
    let quantick_ui_model::HostEffect::ScriptEditor(mut effects) =
        response.model_effects.into_iter().next().unwrap()
    else {
        panic!("catalog effect")
    };
    let Effect::Dispatch { mut editor, action } = effects.pop().unwrap() else {
        panic!("dispatch")
    };
    let result = editor
        .dispatch(&mut library, action)
        .map_err(|error| quantick_ui_model::error::ModelError::host(error.to_string()));
    surfaces
        .script_editor
        .update(Intent::ActionSettled { editor, result });
    assert_eq!(
        surfaces.script_editor.model_state.editor().document,
        Some(original)
    );
    assert!(dir.join("copy.js").exists());
}
