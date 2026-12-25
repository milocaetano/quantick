//! The test-only models the catalog's probe rows dock. Each invocation defines
//! its own types, so a row that routed another row's effects would not compile.

/// An item that adds what it is told to while it is shown.
macro_rules! probe_model {
    () => {
        #[derive(Default)]
        pub struct State {
            pub visible: bool,
            pub value: u64,
        }
        pub enum Intent {
            Show(bool),
            Add(u64),
        }
        #[derive(Debug, Default, PartialEq)]
        pub struct Effects(pub Option<u64>);
        pub struct Model;
        impl crate::Model for Model {
            type State = State;
            type Intent = Intent;
            type Effects = Effects;
            fn update(state: &mut State, intent: Intent) -> Effects {
                match intent {
                    Intent::Show(visible) => {
                        state.visible = visible;
                        Effects(None)
                    }
                    Intent::Add(value) if state.visible => {
                        state.value += value;
                        Effects(Some(state.value))
                    }
                    Intent::Add(_) => Effects(None),
                }
            }
        }
    };
}

/// An item with cached presentation observations only.
macro_rules! borrowed_model {
    () => {
        #[derive(Default)]
        pub struct State {
            pub enabled: bool,
            pub observed: Option<bool>,
        }
        pub enum Intent {
            Enable,
            Observe(bool),
            Clear,
        }
        #[derive(Debug, PartialEq)]
        pub struct Effects(pub Option<(bool, &'static str)>);
        pub struct Model;
        impl crate::Model for Model {
            type State = State;
            type Intent = Intent;
            type Effects = Effects;
            fn update(state: &mut State, intent: Intent) -> Effects {
                match intent {
                    Intent::Enable => state.enabled = true,
                    Intent::Clear => state.observed = None,
                    Intent::Observe(value) => {
                        state.observed = Some(value);
                        return Effects(Some((value, "session")));
                    }
                }
                Effects(None)
            }
        }
    };
}
