use super::*;

/// The two ways a Portuguese word hides from a shell `grep -w`: inside a
/// snake_case identifier, where `_` is a word character, and inside a
/// camelCase one, where there is no boundary at all.
#[test]
fn words_splits_identifiers_a_word_boundary_match_would_miss() {
    assert!(words("let preco_medio = 2;").contains(&"preco".to_string()));
    assert!(words("let precoMedio = 2;").contains(&"preco".to_string()));
    assert!(words("fn erro_handler() {}").contains(&"erro".to_string()));
}

/// English words that merely start with a listed keyword must not match,
/// which is what splitting on word boundaries rather than on substrings
/// buys.
#[test]
fn words_does_not_split_inside_english_words() {
    assert!(!words("let error = compute();").contains(&"erro".to_string()));
    assert!(!words("a paragraph of prose").contains(&"para".to_string()));
}

/// `grep -i` does not case-fold multi-byte characters in this
/// environment, so an accented uppercase spelling is exactly what a shell
/// recipe loses. Rust folds it, and this pins the difference the guard
/// exists to close.
#[test]
fn words_folds_accented_uppercase() {
    assert!(words("panic!(\"PREÇO INVÁLIDO\")").contains(&"preço".to_string()));
    assert!(words("log::error!(\"NÃO CONECTOU\")").contains(&"não".to_string()));
}
