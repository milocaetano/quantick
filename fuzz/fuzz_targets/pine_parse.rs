#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let Ok(source) = std::str::from_utf8(data) else {
        return;
    };

    if let Ok(lexed) = quantick_pine::lexer::lex(source) {
        let _ = quantick_pine::parser::parse(&lexed.tokens);
    }

    if let Err(errors) = quantick_pine::compile(source, "fuzz") {
        let _ = quantick_pine::render_errors(&errors, "fuzz.pine", source);
    }

    let _ = quantick_pine::validate(source, "fuzz");
});
