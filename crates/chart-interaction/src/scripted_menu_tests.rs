use super::*;
#[test]
fn registered_paths_are_finite_and_unknown_tokens_do_nothing() {
    for (token, path) in ScriptedMenu::ALL {
        assert_eq!(ScriptedMenu::from_token(&token.to_uppercase()), Some(path));
        let mut steps = Vec::new();
        let mut current = Some(path);
        while let Some(menu) = current {
            steps.push(menu.target());
            current = menu.next();
        }
        assert!(steps.len() <= 4);
    }
    assert_eq!(ScriptedMenu::from_token("theme-sepia"), None);
    assert_eq!(ScriptedMenu::from_token("file"), None, "no such menu");
    let mut light = ScriptedMenu::from_token("theme-light").unwrap();
    assert_eq!(light.ready(), None);
    assert_eq!(light.ready(), None);
    assert!(light.ready().is_some());
    let mut steps = Vec::new();
    let mut current = Some(light);
    while let Some(menu) = current {
        steps.push(menu.target());
        current = menu.next();
    }
    assert_eq!(steps, ["Window", "Settings", "Theme", "Light"]);
}
