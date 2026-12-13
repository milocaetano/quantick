//! A type whose only declaration a lexer cannot see: a macro writes it.
// struct Ghost;
const NOTE: &str = "struct Ghost;";

make_ghost!(Ghost);

#[cfg(test)]
struct Ghost;

impl Ghost {
    fn appear(&self) {}
}
